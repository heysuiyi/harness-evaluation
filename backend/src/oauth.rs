use crate::{AppError, Result};
use axum::{
    Router,
    extract::{RawQuery, State},
    http::{StatusCode, header},
    response::{Html, IntoResponse, Response},
    routing::get,
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use chrono::Utc;
use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode, decode_header, jwk::JwkSet};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    io::Write,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::sync::{Mutex, Notify};

const ISSUER: &str = "https://auth.openai.com";
const RESOURCE: &str = "https://api.openai.com/v1";
const SCOPE: &str = "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct";
const LOGIN_SECONDS: i64 = 600;
const MAX_RESPONSE_BYTES: usize = 1024 * 1024;

// This record never enters SQLite, API responses, tracing, or execution manifests.
#[derive(Clone, Serialize, Deserialize)]
struct Registration {
    client_id: String,
    subject: String,
    email: Option<String>,
    scopes: Vec<String>,
    access_token: Option<String>,
    refresh_token: Option<String>,
    id_token: Option<String>,
    expires_at: i64,
    earliest_refresh_at: i64,
    #[serde(default)]
    refresh_pending: bool,
}

impl Registration {
    fn account_id(&self) -> String {
        format!(
            "openai:{:x}",
            Sha256::digest(format!("{ISSUER}\0{}\0{}", self.client_id, self.subject))
        )
    }

    fn clear_tokens(&mut self) {
        self.access_token = None;
        self.refresh_token = None;
        self.id_token = None;
        self.expires_at = 0;
        self.earliest_refresh_at = 0;
        self.refresh_pending = false;
    }

    fn public(&self) -> Value {
        json!({"id":self.account_id(),"email":self.email,"scopes":self.scopes})
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Vault {
    version: u32,
    host_id: String,
    registration: Option<Registration>,
}

#[derive(Clone)]
struct Login {
    id: String,
    status: &'static str,
    expires_at: i64,
    error: Option<String>,
}

impl Login {
    fn public(&self) -> Value {
        json!({"id":self.id,"status":self.status,"expires_at":public_time(self.expires_at),"error":self.error})
    }
}

#[derive(Clone)]
struct Pending {
    login_id: String,
    state: String,
    nonce: String,
    verifier: String,
    redirect_uri: String,
    client_id: Option<String>,
    subject: Option<String>,
    cancel: Arc<Notify>,
    expires_at: i64,
}

struct Inner {
    vault: Vault,
    login: Option<Login>,
    pending: Option<Pending>,
    auth_error: Option<String>,
    retry_client: Option<(String, i64)>,
}

impl Inner {
    fn public(&self) -> Value {
        let connected = self
            .vault
            .registration
            .as_ref()
            .is_some_and(|v| v.access_token.is_some());
        let pending = self
            .login
            .as_ref()
            .is_some_and(|v| matches!(v.status, "pending" | "verifying"));
        let status = if pending {
            "pending"
        } else if self.auth_error.is_some() {
            "error"
        } else if connected {
            "connected"
        } else {
            "disconnected"
        };
        json!({"status":status,"account":self.vault.registration.as_ref().filter(|r| r.access_token.is_some()).map(Registration::public),"login":self.login.as_ref().map(Login::public),"error":self.auth_error})
    }
}

#[derive(Clone)]
struct Discovery {
    jwks_uri: String,
    revocation_endpoint: String,
}

struct CachedKeys {
    keys: JwkSet,
    fetched_at: i64,
}

/// Native public-client OAuth. Production destinations are fixed to the OpenAI issuer.
pub struct OAuthManager {
    inner: Mutex<Inner>,
    refresh_gate: Mutex<()>,
    discovery: Mutex<Option<Discovery>>,
    keys: Mutex<Option<CachedKeys>>,
    file: PathBuf,
    client: reqwest::Client,
    #[cfg(test)]
    test_origin: Option<String>,
}

impl OAuthManager {
    pub fn new(data_dir: &Path) -> Result<Arc<Self>> {
        let directory = data_dir.join(".credentials");
        secure_directory(&directory)?;
        let file = directory.join("openai-oauth.bin");
        let mut vault = if file.exists() {
            let encrypted = std::fs::read(&file).map_err(|_| storage_error())?;
            let bytes = unprotect(&encrypted)?;
            let vault: Vault = serde_json::from_slice(&bytes).map_err(|_| storage_error())?;
            if vault.version != 1 || vault.host_id.is_empty() {
                return Err(storage_error());
            }
            vault
        } else {
            let vault = Vault {
                version: 1,
                host_id: format!("urn:uuid:{}", crate::id()),
                registration: None,
            };
            write_vault(&file, &vault)?;
            vault
        };
        let interrupted_refresh = vault
            .registration
            .as_ref()
            .is_some_and(|r| r.refresh_pending);
        if interrupted_refresh {
            if let Some(registration) = vault.registration.as_mut() {
                registration.clear_tokens();
            }
            write_vault(&file, &vault)?;
        }
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|_| auth_error("oauth_configuration", "无法初始化 OAuth 网络客户端"))?;
        Ok(Arc::new(Self {
            inner: Mutex::new(Inner {
                vault,
                login: None,
                pending: None,
                auth_error: interrupted_refresh.then(|| "OpenAI 授权刷新中断，请重新登录".into()),
                retry_client: None,
            }),
            refresh_gate: Mutex::new(()),
            discovery: Mutex::new(None),
            keys: Mutex::new(None),
            file,
            client,
            #[cfg(test)]
            test_origin: None,
        }))
    }

    fn origin(&self) -> &str {
        #[cfg(test)]
        if let Some(origin) = &self.test_origin {
            return origin;
        }
        ISSUER
    }

    fn endpoint(&self, path: &str) -> String {
        format!("{}{path}", self.origin())
    }

    pub async fn status(&self) -> Value {
        self.inner.lock().await.public()
    }

    pub async fn start_login(self: &Arc<Self>) -> Result<Value> {
        // Acquire the socket before exposing the URL, and never accept a client supplied redirect.
        let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .map_err(|_| auth_error("oauth_callback", "无法启动本机 OAuth 回调监听"))?;
        let port = listener
            .local_addr()
            .map_err(|_| auth_error("oauth_callback", "无法读取 OAuth 回调端口"))?
            .port();
        let mut inner = self.inner.lock().await;
        if let Some(old) = inner.pending.take() {
            old.cancel.notify_one();
        }
        let expires_at = Utc::now().timestamp() + LOGIN_SECONDS;
        let registration = inner.vault.registration.as_ref();
        let pending = Pending {
            login_id: crate::id(),
            state: random_value(),
            nonce: random_value(),
            verifier: random_value(),
            redirect_uri: format!("http://127.0.0.1:{port}/auth/callback"),
            client_id: registration.map(|r| r.client_id.clone()).or_else(|| {
                inner
                    .retry_client
                    .as_ref()
                    .filter(|(_, expiry)| *expiry > Utc::now().timestamp())
                    .map(|(client, _)| client.clone())
            }),
            subject: registration.map(|r| r.subject.clone()),
            cancel: Arc::new(Notify::new()),
            expires_at,
        };
        let mut url = reqwest::Url::parse(&self.endpoint("/api/accounts/authorize"))
            .map_err(|_| auth_error("oauth_configuration", "OAuth 地址无效"))?;
        {
            let mut query = url.query_pairs_mut();
            query
                .append_pair(
                    "client_id",
                    pending
                        .client_id
                        .as_deref()
                        .unwrap_or("dynamic_agent_client"),
                )
                .append_pair("ext_agent_host_id", &inner.vault.host_id)
                .append_pair("response_type", "code")
                .append_pair("redirect_uri", &pending.redirect_uri)
                .append_pair("scope", SCOPE)
                .append_pair("resource", RESOURCE)
                .append_pair("state", &pending.state)
                .append_pair("nonce", &pending.nonce)
                .append_pair("code_challenge_method", "S256")
                .append_pair(
                    "code_challenge",
                    &URL_SAFE_NO_PAD.encode(Sha256::digest(pending.verifier.as_bytes())),
                );
            if pending.client_id.is_none() {
                query.append_pair("agent_name_hint", "Harness Evaluation");
            }
            if let Some(email) = registration.and_then(|r| r.email.as_deref()) {
                query.append_pair("login_hint", email);
            }
            // Retained ID tokens deliberately never enter a browser-visible URL.
        }
        inner.login = Some(Login {
            id: pending.login_id.clone(),
            status: "pending",
            expires_at,
            error: None,
        });
        inner.pending = Some(pending.clone());
        drop(inner);
        let callback_state = CallbackState {
            manager: self.clone(),
            login_id: pending.login_id.clone(),
        };
        let router = Router::new()
            .route("/auth/callback", get(callback))
            .with_state(callback_state);
        let manager = self.clone();
        let login_id = pending.login_id.clone();
        let response_login_id = pending.login_id.clone();
        tokio::spawn(async move {
            let shutdown = async move {
                tokio::select! {
                    _ = pending.cancel.notified() => {},
                    _ = tokio::time::sleep(Duration::from_secs(LOGIN_SECONDS as u64)) => {
                        manager.fail_login(&login_id, "expired", "OAuth 登录已过期，请重新登录").await;
                    }
                }
            };
            // No TraceLayer: callback query strings contain authorization codes.
            let _ = axum::serve(listener, router)
                .with_graceful_shutdown(shutdown)
                .await;
        });
        Ok(
            json!({"login_id":response_login_id,"auth_url":url.as_str(),"status":"pending","expires_at":public_time(expires_at)}),
        )
    }

    pub async fn cancel_login(&self, login_id: &str) -> Result<Value> {
        let mut inner = self.inner.lock().await;
        if !inner
            .login
            .as_ref()
            .is_some_and(|login| login.id == login_id)
        {
            return Err(AppError::missing());
        }
        if let Some(pending) = inner.pending.take() {
            pending.cancel.notify_one();
        }
        if let Some(login) = inner.login.as_mut() {
            if matches!(login.status, "pending" | "verifying") {
                login.status = "cancelled";
                login.error = None;
            }
        }
        Ok(inner.public())
    }

    async fn fail_login(&self, login_id: &str, status: &'static str, message: &str) {
        let mut inner = self.inner.lock().await;
        if inner
            .login
            .as_ref()
            .is_some_and(|l| l.id == login_id && matches!(l.status, "pending" | "verifying"))
        {
            if let Some(pending) = inner.pending.take() {
                pending.cancel.notify_one();
            }
            if let Some(login) = inner.login.as_mut() {
                login.status = status;
                login.error = Some(message.into());
            }
        }
    }

    async fn complete_callback(&self, login_id: &str, query: Option<String>) -> Result<()> {
        // Take the one-use transaction before any network operation; malformed callbacks consume it too.
        let pending = {
            let mut inner = self.inner.lock().await;
            if !inner
                .login
                .as_ref()
                .is_some_and(|l| l.id == login_id && l.status == "pending")
            {
                return Err(auth_error("oauth_callback", "OAuth 登录已结束，请重新登录"));
            }
            let pending = inner
                .pending
                .take()
                .ok_or_else(|| auth_error("oauth_callback", "OAuth 登录已结束，请重新登录"))?;
            if let Some(login) = inner.login.as_mut() {
                login.status = "verifying";
            }
            pending
        };
        let result = self.exchange_callback(&pending, query).await;
        if let Err(error) = &result {
            self.fail_login(login_id, "error", &error.2).await;
        }
        pending.cancel.notify_one();
        result
    }

    async fn exchange_callback(&self, pending: &Pending, query: Option<String>) -> Result<()> {
        let values = parse_callback(query.as_deref())?;
        if pending.expires_at <= Utc::now().timestamp()
            || values.get("state") != Some(&pending.state)
        {
            return Err(auth_error("oauth_state", "OAuth 状态校验失败，请重新登录"));
        }
        if values.contains_key("error") {
            return Err(auth_error(
                "oauth_denied",
                "OAuth 授权未完成，请重新登录并授权",
            ));
        }
        let code = values
            .get("code")
            .filter(|v| !v.is_empty())
            .ok_or_else(|| auth_error("oauth_code", "OAuth 回调缺少授权码，请重新登录"))?;
        let client_id = issued_client_id(
            pending.client_id.as_deref(),
            values.get("client_id").map(String::as_str),
        )?;
        let tokens = self
            .token_request(&[
                ("grant_type", "authorization_code"),
                ("client_id", &client_id),
                ("code", code),
                ("code_verifier", &pending.verifier),
                ("redirect_uri", &pending.redirect_uri),
                ("resource", RESOURCE),
            ])
            .await;
        let tokens = match tokens {
            Ok(tokens) => tokens,
            Err(error) => {
                if pending.client_id.is_none() && error.1 == "oauth_invalid_grant" {
                    let mut inner = self.inner.lock().await;
                    if inner.login.as_ref().is_some_and(|login| {
                        login.id == pending.login_id && login.status == "verifying"
                    }) {
                        // A retry hint is separate from the verified identity and active account.
                        inner.retry_client = Some((client_id, pending.expires_at));
                    }
                }
                return Err(error);
            }
        };
        let claims = self
            .verify_identity(
                required_string(&tokens, "id_token")?,
                &client_id,
                Some(&pending.nonce),
            )
            .await?;
        if pending
            .subject
            .as_deref()
            .is_some_and(|subject| subject != claims.sub)
        {
            return Err(auth_error("oauth_identity", "OAuth 帐号与原注册帐号不一致"));
        }
        let registration = registration_from_tokens(&tokens, client_id, claims, None)?;
        let _gate = self.refresh_gate.lock().await;
        let mut inner = self.inner.lock().await;
        if !inner.login.as_ref().is_some_and(|l| {
            l.id == pending.login_id
                && l.status == "verifying"
                && l.expires_at > Utc::now().timestamp()
        }) {
            return Err(auth_error("oauth_cancelled", "OAuth 登录已取消或过期"));
        }
        let mut vault = inner.vault.clone();
        vault.registration = Some(registration);
        write_vault(&self.file, &vault)?;
        inner.vault = vault;
        inner.auth_error = None;
        inner.retry_client = None;
        if let Some(login) = inner.login.as_mut() {
            login.status = "completed";
            login.error = None;
        }
        Ok(())
    }

    pub async fn access_token(self: &Arc<Self>, account_id: &str) -> Result<String> {
        let manager = self.clone();
        let account_id = account_id.to_owned();
        // A caller timeout must not cancel a rotating-token exchange between receipt and persistence.
        tokio::spawn(async move { manager.access_token_inner(&account_id).await })
            .await
            .map_err(|_| {
                auth_error(
                    "oauth_reauthentication_required",
                    "OpenAI 授权刷新中断，请重新登录",
                )
            })?
    }

    async fn access_token_inner(&self, account_id: &str) -> Result<String> {
        let _gate = self.refresh_gate.lock().await;
        let registration = {
            let mut inner = self.inner.lock().await;
            let registration = inner
                .vault
                .registration
                .as_ref()
                .filter(|r| r.account_id() == account_id && r.access_token.is_some())
                .cloned()
                .ok_or_else(|| auth_error("oauth_account", "连接器绑定的 OpenAI 帐号未登录"))?;
            if inner.auth_error.is_some() {
                return Err(auth_error(
                    "oauth_reauthentication_required",
                    "OpenAI 授权已失效，请重新登录",
                ));
            }
            if registration.refresh_pending {
                let mut vault = inner.vault.clone();
                if let Some(registration) = vault.registration.as_mut() {
                    registration.clear_tokens();
                }
                inner.vault = vault.clone();
                inner.auth_error = Some("OpenAI 授权刷新中断，请重新登录".into());
                write_vault(&self.file, &vault)?;
                return Err(auth_error(
                    "oauth_reauthentication_required",
                    "OpenAI 授权刷新中断，请重新登录",
                ));
            }
            let now = Utc::now().timestamp();
            if now < (registration.expires_at - 60).max(registration.earliest_refresh_at) {
                return Ok(registration.access_token.clone().unwrap());
            }
            registration
        };
        {
            let mut inner = self.inner.lock().await;
            let mut vault = inner.vault.clone();
            if let Some(registration) = vault.registration.as_mut() {
                registration.refresh_pending = true;
            }
            // Recovery treats an interrupted request as outcome-unknown instead of resending an old refresh token.
            write_vault(&self.file, &vault)?;
            inner.vault = vault;
        }
        let refreshed = self.refresh(&registration).await;
        match refreshed {
            Ok(refreshed) => {
                let access = refreshed.access_token.clone().unwrap();
                let mut inner = self.inner.lock().await;
                let mut vault = inner.vault.clone();
                vault.registration = Some(refreshed);
                if let Err(error) = write_vault(&self.file, &vault) {
                    if let Some(registration) = inner.vault.registration.as_mut() {
                        registration.clear_tokens();
                    }
                    inner.auth_error = Some("OpenAI 授权刷新无法持久化，请重新登录".into());
                    return Err(error);
                }
                inner.vault = vault;
                Ok(access)
            }
            Err(_) => {
                let mut inner = self.inner.lock().await;
                let mut vault = inner.vault.clone();
                if let Some(registration) = vault.registration.as_mut() {
                    registration.clear_tokens();
                }
                inner.vault = vault.clone();
                inner.auth_error = Some("OpenAI 授权刷新失败，请重新登录".into());
                // Network errors may have consumed the rotating token too; never retry it.
                write_vault(&self.file, &vault)?;
                Err(auth_error(
                    "oauth_reauthentication_required",
                    "OpenAI 授权刷新失败，请重新登录",
                ))
            }
        }
    }

    async fn refresh(&self, registration: &Registration) -> Result<Registration> {
        let refresh_token = registration.refresh_token.as_deref().ok_or_else(|| {
            auth_error(
                "oauth_reauthentication_required",
                "OpenAI 授权已过期，请重新登录",
            )
        })?;
        let tokens = self
            .token_request(&[
                ("grant_type", "refresh_token"),
                ("client_id", &registration.client_id),
                ("refresh_token", refresh_token),
                ("resource", RESOURCE),
            ])
            .await?;
        let claims = if let Some(id_token) = tokens.get("id_token").and_then(Value::as_str) {
            let claims = self
                .verify_identity(id_token, &registration.client_id, None)
                .await?;
            if claims.sub != registration.subject {
                return Err(auth_error(
                    "oauth_reauthentication_required",
                    "OpenAI 刷新返回的帐号不一致，请重新登录",
                ));
            }
            claims
        } else {
            Claims {
                sub: registration.subject.clone(),
                nonce: None,
                email: registration.email.clone(),
                iat: Utc::now().timestamp(),
                exp: Utc::now().timestamp() + 3600,
            }
        };
        registration_from_tokens(
            &tokens,
            registration.client_id.clone(),
            claims,
            Some(registration),
        )
    }

    pub async fn logout(&self) -> Result<Value> {
        let _gate = self.refresh_gate.lock().await;
        let previous = {
            let mut inner = self.inner.lock().await;
            if let Some(pending) = inner.pending.take() {
                pending.cancel.notify_one();
            }
            if let Some(login) = inner.login.as_mut() {
                if matches!(login.status, "pending" | "verifying") {
                    login.status = "cancelled";
                }
            }
            let previous = inner.vault.registration.clone();
            let mut vault = inner.vault.clone();
            if let Some(registration) = vault.registration.as_mut() {
                registration.clear_tokens();
            }
            write_vault(&self.file, &vault)?;
            inner.vault = vault;
            inner.auth_error = None;
            inner.retry_client = None;
            previous
        };
        let confirmed = if let Some(registration) = previous.filter(|r| r.refresh_token.is_some()) {
            match self.discovery().await {
                Ok(discovery) => {
                    let response = self
                        .client
                        .post(&discovery.revocation_endpoint)
                        .form(&[
                            ("token", registration.refresh_token.as_deref().unwrap()),
                            ("token_type_hint", "refresh_token"),
                            ("client_id", registration.client_id.as_str()),
                        ])
                        .send()
                        .await;
                    response.is_ok_and(|r| r.status() == StatusCode::OK)
                }
                Err(_) => false,
            }
        } else {
            true
        };
        let mut status = self.status().await;
        status["revocation_confirmed"] = json!(confirmed);
        if !confirmed {
            status["warning"] = json!("本地已退出；远端撤销未确认，可在 ChatGPT 设置中断开授权");
        }
        Ok(status)
    }

    async fn token_request(&self, fields: &[(&str, &str)]) -> Result<Value> {
        let response = self
            .client
            .post(self.endpoint("/api/accounts/oauth/token"))
            .header(header::ACCEPT, "application/json")
            .form(fields)
            .send()
            .await
            .map_err(|_| auth_error("oauth_network", "无法连接 OpenAI 授权服务，请重试"))?;
        let status = response.status();
        let value = bounded_json(response).await?;
        if !status.is_success() {
            if value.get("error").and_then(Value::as_str) == Some("invalid_grant") {
                return Err(auth_error(
                    "oauth_invalid_grant",
                    "OpenAI 授权码或凭证已失效，请重新登录",
                ));
            }
            if value
                .get("error")
                .and_then(Value::as_str)
                .is_some_and(|e| matches!(e, "invalid_token" | "unauthorized_client"))
                || matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN)
            {
                return Err(auth_error(
                    "oauth_reauthentication_required",
                    "OpenAI 授权已失效，请重新登录",
                ));
            }
            return Err(auth_error(
                "oauth_token",
                "OpenAI 授权交换失败，请重新登录或稍后重试",
            ));
        }
        Ok(value)
    }

    async fn discovery(&self) -> Result<Discovery> {
        let mut cache = self.discovery.lock().await;
        if let Some(discovery) = &*cache {
            return Ok(discovery.clone());
        }
        let response = self
            .client
            .get(self.endpoint("/.well-known/openid-configuration"))
            .send()
            .await
            .map_err(|_| auth_error("oauth_discovery", "无法读取 OpenAI 授权配置"))?;
        if !response.status().is_success() {
            return Err(auth_error("oauth_discovery", "无法读取 OpenAI 授权配置"));
        }
        let value = bounded_json(response).await?;
        if value.get("issuer").and_then(Value::as_str) != Some(self.origin()) {
            return Err(auth_error("oauth_discovery", "OpenAI 授权配置校验失败"));
        }
        let jwks_uri = required_string(&value, "jwks_uri")?;
        let revocation_endpoint = required_string(&value, "revocation_endpoint")?;
        if !self.trusted_destination(jwks_uri) || !self.trusted_destination(revocation_endpoint) {
            return Err(auth_error("oauth_discovery", "OpenAI 授权配置地址不受信任"));
        }
        let discovery = Discovery {
            jwks_uri: jwks_uri.into(),
            revocation_endpoint: revocation_endpoint.into(),
        };
        *cache = Some(discovery.clone());
        Ok(discovery)
    }

    fn trusted_destination(&self, destination: &str) -> bool {
        let Ok(url) = reqwest::Url::parse(destination) else {
            return false;
        };
        let Ok(origin) = reqwest::Url::parse(self.origin()) else {
            return false;
        };
        url.origin() == origin.origin()
            && url.username().is_empty()
            && url.password().is_none()
            && url.fragment().is_none()
            && url.query().is_none()
    }

    async fn verify_identity(
        &self,
        token: &str,
        client_id: &str,
        nonce: Option<&str>,
    ) -> Result<Claims> {
        let header = decode_header(token).map_err(|_| identity_error())?;
        if header.alg != Algorithm::RS256 {
            return Err(identity_error());
        }
        let kid = header
            .kid
            .filter(|v| !v.is_empty())
            .ok_or_else(identity_error)?;
        let mut keys = self.keys.lock().await;
        let fresh = keys.as_ref().is_some_and(|cache| {
            cache.fetched_at > Utc::now().timestamp() - 3600 && cache.keys.find(&kid).is_some()
        });
        if !fresh {
            let discovery = self.discovery().await?;
            let response = self
                .client
                .get(&discovery.jwks_uri)
                .send()
                .await
                .map_err(|_| identity_error())?;
            if !response.status().is_success() {
                return Err(identity_error());
            }
            let jwks: JwkSet = serde_json::from_value(bounded_json(response).await?)
                .map_err(|_| identity_error())?;
            *keys = Some(CachedKeys {
                keys: jwks,
                fetched_at: Utc::now().timestamp(),
            });
        }
        let jwk = keys
            .as_ref()
            .and_then(|cache| cache.keys.find(&kid))
            .ok_or_else(identity_error)?;
        use jsonwebtoken::jwk::{KeyAlgorithm, KeyOperations, PublicKeyUse};
        if jwk
            .common
            .public_key_use
            .as_ref()
            .is_some_and(|usage| *usage != PublicKeyUse::Signature)
            || jwk
                .common
                .key_algorithm
                .is_some_and(|algorithm| algorithm != KeyAlgorithm::RS256)
            || jwk
                .common
                .key_operations
                .as_ref()
                .is_some_and(|operations| !operations.contains(&KeyOperations::Verify))
        {
            return Err(identity_error());
        }
        let key = DecodingKey::from_jwk(jwk).map_err(|_| identity_error())?;
        let mut validation = Validation::new(Algorithm::RS256);
        validation.set_audience(&[client_id]);
        validation.set_issuer(&[self.origin()]);
        validation.set_required_spec_claims(&["sub", "exp", "iat", "iss", "aud"]);
        validation.leeway = 5;
        validation.validate_nbf = true;
        let claims = decode::<Claims>(token, &key, &validation)
            .map_err(|_| identity_error())?
            .claims;
        if claims.sub.is_empty()
            || claims.iat > Utc::now().timestamp() + 5
            || claims.exp <= claims.iat
            || nonce.is_some_and(|n| claims.nonce.as_deref() != Some(n))
        {
            return Err(identity_error());
        }
        Ok(claims)
    }
}

#[derive(Clone)]
struct CallbackState {
    manager: Arc<OAuthManager>,
    login_id: String,
}

async fn callback(State(state): State<CallbackState>, RawQuery(query): RawQuery) -> Response {
    let result = state
        .manager
        .complete_callback(&state.login_id, query)
        .await;
    let (status, message) = if result.is_ok() {
        (StatusCode::OK, "登录完成，可关闭此窗口。")
    } else {
        (StatusCode::BAD_REQUEST, "登录失败，请返回应用重新登录。")
    };
    (status, [(header::CACHE_CONTROL, "no-store"), (header::CONTENT_SECURITY_POLICY, "default-src 'none'; frame-ancestors 'none'"), (header::REFERRER_POLICY, "no-referrer")], Html(format!("<!doctype html><html lang=\"zh-CN\"><meta charset=\"utf-8\"><title>OpenAI OAuth</title><p>{message}</p></html>"))).into_response()
}

#[derive(Clone, Deserialize)]
struct Claims {
    sub: String,
    nonce: Option<String>,
    email: Option<String>,
    iat: i64,
    exp: i64,
}

fn registration_from_tokens(
    tokens: &Value,
    client_id: String,
    claims: Claims,
    previous: Option<&Registration>,
) -> Result<Registration> {
    let access = required_string(tokens, "access_token")?;
    if !tokens
        .get("token_type")
        .and_then(Value::as_str)
        .is_some_and(|v| v.eq_ignore_ascii_case("Bearer"))
    {
        return Err(auth_error("oauth_token", "OAuth 令牌类型无效"));
    }
    let scopes: Vec<String> = match tokens.get("scope").and_then(Value::as_str) {
        Some(scope) => scope.split_whitespace().map(str::to_owned).collect(),
        None => previous
            .map(|v| v.scopes.clone())
            .ok_or_else(|| auth_error("oauth_scope", "OAuth 授权缺少模型调用权限"))?,
    };
    if !["chatgpt.tokens.use.direct", "resource.invoke"]
        .iter()
        .all(|required| scopes.iter().any(|v| v == required))
    {
        return Err(auth_error(
            "oauth_scope",
            "OAuth 授权缺少模型调用权限，请重新授权",
        ));
    }
    let lifetime = tokens
        .get("expires_in")
        .and_then(Value::as_i64)
        .filter(|v| *v > 0 && *v <= 86400)
        .ok_or_else(|| auth_error("oauth_token", "OAuth 令牌有效期无效"))?;
    let now = Utc::now().timestamp();
    let earliest_refresh_at = tokens
        .get("earliest_refresh_at")
        .and_then(|v| {
            v.as_i64().or_else(|| {
                v.as_str().and_then(|s| {
                    chrono::DateTime::parse_from_rfc3339(s)
                        .ok()
                        .map(|d| d.timestamp())
                })
            })
        })
        .unwrap_or(now);
    if earliest_refresh_at >= now + lifetime {
        return Err(auth_error("oauth_token", "OAuth 刷新时间无效"));
    }
    let refresh = tokens
        .get("refresh_token")
        .and_then(Value::as_str)
        .filter(|v| !v.is_empty());
    // This flow explicitly requests renewable access; never keep a stale rotating refresh token.
    if refresh.is_none() {
        return Err(auth_error(
            "oauth_reauthentication_required",
            "OAuth 授权未返回刷新令牌，请重新登录",
        ));
    }
    Ok(Registration {
        client_id,
        subject: claims.sub,
        email: claims
            .email
            .or_else(|| previous.and_then(|v| v.email.clone())),
        scopes,
        access_token: Some(access.into()),
        refresh_token: refresh.map(str::to_owned),
        id_token: tokens
            .get("id_token")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .or_else(|| previous.and_then(|v| v.id_token.clone())),
        expires_at: now + lifetime,
        earliest_refresh_at,
        refresh_pending: false,
    })
}

fn parse_callback(query: Option<&str>) -> Result<HashMap<String, String>> {
    let query = query
        .filter(|v| v.len() <= 32768)
        .ok_or_else(|| auth_error("oauth_callback", "OAuth 回调无效"))?;
    let mut fields = HashMap::new();
    for (key, value) in reqwest::Url::parse(&format!("http://127.0.0.1/auth/callback?{query}"))
        .map_err(|_| identity_error())?
        .query_pairs()
    {
        if fields
            .insert(key.into_owned(), value.into_owned())
            .is_some()
        {
            return Err(auth_error("oauth_callback", "OAuth 回调包含重复字段"));
        }
    }
    Ok(fields)
}

fn issued_client_id(expected: Option<&str>, returned: Option<&str>) -> Result<String> {
    let client = match (expected, returned) {
        (Some(expected), Some(returned)) if expected == returned => expected,
        (Some(expected), None) => expected,
        (None, Some(returned)) => returned,
        _ => {
            return Err(auth_error(
                "oauth_client",
                "OAuth 注册客户端不匹配，请重新登录",
            ));
        }
    };
    if client == "dynamic_agent_client"
        || client.is_empty()
        || client.len() > 512
        || !client
            .bytes()
            .all(|v| v.is_ascii_alphanumeric() || matches!(v, b'_' | b'-' | b'.'))
    {
        return Err(auth_error("oauth_client", "OAuth 回调缺少有效注册客户端"));
    }
    Ok(client.into())
}

fn required_string<'a>(value: &'a Value, field: &str) -> Result<&'a str> {
    value
        .get(field)
        .and_then(Value::as_str)
        .filter(|v| !v.is_empty() && v.len() <= 131072)
        .ok_or_else(|| auth_error("oauth_token", "OpenAI 授权响应字段无效"))
}

async fn bounded_json(mut response: reqwest::Response) -> Result<Value> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| auth_error("oauth_network", "OpenAI 授权响应读取失败"))?
    {
        if bytes.len() + chunk.len() > MAX_RESPONSE_BYTES {
            return Err(auth_error("oauth_response", "OpenAI 授权响应超出大小限制"));
        }
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes)
        .map_err(|_| auth_error("oauth_response", "OpenAI 授权响应格式无效"))
}

fn random_value() -> String {
    format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}
fn public_time(timestamp: i64) -> String {
    chrono::DateTime::from_timestamp(timestamp, 0)
        .unwrap()
        .to_rfc3339()
}
fn identity_error() -> AppError {
    auth_error("oauth_identity", "OpenAI 身份校验失败，请重新登录")
}
fn auth_error(code: &str, message: &str) -> AppError {
    AppError(StatusCode::BAD_GATEWAY, code.into(), message.into())
}
fn storage_error() -> AppError {
    AppError(
        StatusCode::INTERNAL_SERVER_ERROR,
        "oauth_storage".into(),
        "无法读写受保护的 OAuth 凭证".into(),
    )
}

fn secure_directory(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(path)
            .map_err(|_| storage_error())?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
            .map_err(|_| storage_error())?;
    }
    #[cfg(not(unix))]
    std::fs::create_dir_all(path).map_err(|_| storage_error())?;
    Ok(())
}

fn write_vault(path: &Path, vault: &Vault) -> Result<()> {
    let bytes = serde_json::to_vec(vault).map_err(|_| storage_error())?;
    let protected = protect(&bytes)?;
    let mut temporary = tempfile::NamedTempFile::new_in(path.parent().ok_or_else(storage_error)?)
        .map_err(|_| storage_error())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        temporary
            .as_file()
            .set_permissions(std::fs::Permissions::from_mode(0o600))
            .map_err(|_| storage_error())?;
    }
    temporary
        .write_all(&protected)
        .map_err(|_| storage_error())?;
    temporary
        .as_file()
        .sync_all()
        .map_err(|_| storage_error())?;
    temporary.persist(path).map_err(|_| storage_error())?;
    Ok(())
}

#[cfg(windows)]
fn protect(bytes: &[u8]) -> Result<Vec<u8>> {
    dpapi(bytes, false)
}
#[cfg(windows)]
fn unprotect(bytes: &[u8]) -> Result<Vec<u8>> {
    dpapi(bytes, true)
}

#[cfg(windows)]
fn dpapi(bytes: &[u8], decrypt: bool) -> Result<Vec<u8>> {
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{
            CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
        },
    };
    if bytes.len() > u32::MAX as usize {
        return Err(storage_error());
    }
    let input = CRYPT_INTEGER_BLOB {
        cbData: bytes.len() as u32,
        pbData: bytes.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    // DPAPI uses the current Windows user, with no UI and no machine-wide decryption flag.
    let success = unsafe {
        if decrypt {
            CryptUnprotectData(
                &input,
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptProtectData(
                &input,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        }
    };
    if success == 0 {
        return Err(storage_error());
    }
    let result =
        unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec() };
    unsafe {
        LocalFree(output.pbData.cast());
    }
    Ok(result)
}

#[cfg(unix)]
fn protect(bytes: &[u8]) -> Result<Vec<u8>> {
    Ok(bytes.to_vec())
}
#[cfg(unix)]
fn unprotect(bytes: &[u8]) -> Result<Vec<u8>> {
    Ok(bytes.to_vec())
}

#[cfg(not(any(unix, windows)))]
fn protect(_: &[u8]) -> Result<Vec<u8>> {
    Err(storage_error())
}
#[cfg(not(any(unix, windows)))]
fn unprotect(_: &[u8]) -> Result<Vec<u8>> {
    Err(storage_error())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Form, Json, routing::post};
    use jsonwebtoken::{EncodingKey, Header, encode};
    use std::sync::atomic::{AtomicUsize, Ordering};

    const TEST_KEY: &[u8] = include_bytes!("../tests/fixtures/oauth-test-private.pem");
    const TEST_JWKS: &str = include_str!("../tests/fixtures/oauth-test-jwks.json");

    struct MockState {
        response: Mutex<Value>,
        requests: Mutex<Vec<HashMap<String, String>>>,
        delay_ms: AtomicUsize,
        revocation_status: AtomicUsize,
    }

    struct MockServer {
        origin: String,
        shared: Arc<MockState>,
        task: tokio::task::JoinHandle<()>,
    }

    impl Drop for MockServer {
        fn drop(&mut self) {
            self.task.abort();
        }
    }

    impl MockServer {
        async fn start() -> Self {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let origin = format!("http://{}", listener.local_addr().unwrap());
            let discovery_origin = origin.clone();
            let shared = Arc::new(MockState {
                response: Mutex::new(json!({"error":"invalid_grant"})),
                requests: Mutex::new(Vec::new()),
                delay_ms: AtomicUsize::new(0),
                revocation_status: AtomicUsize::new(200),
            });
            let router = Router::new()
                .route("/.well-known/openid-configuration", get(move || {
                    let origin = discovery_origin.clone();
                    async move { Json(json!({"issuer":origin,"jwks_uri":format!("{origin}/jwks"),"revocation_endpoint":format!("{origin}/revoke")})) }
                }))
                .route("/jwks", get(|| async { Json(serde_json::from_str::<Value>(TEST_JWKS).unwrap()) }))
                .route("/api/accounts/oauth/token", post(|State(state):State<Arc<MockState>>, Form(fields):Form<HashMap<String,String>>| async move {
                    state.requests.lock().await.push(fields);
                    tokio::time::sleep(Duration::from_millis(state.delay_ms.load(Ordering::SeqCst) as u64)).await;
                    let response = state.response.lock().await.clone();
                    (if response.get("error").is_some() {StatusCode::BAD_REQUEST} else {StatusCode::OK}, Json(response))
                }))
                .route("/revoke", post(|State(state):State<Arc<MockState>>| async move {
                    StatusCode::from_u16(state.revocation_status.load(Ordering::SeqCst) as u16).unwrap()
                }))
                .with_state(shared.clone());
            let task = tokio::spawn(async move {
                axum::serve(listener, router).await.unwrap();
            });
            Self {
                origin,
                shared,
                task,
            }
        }

        fn manager(&self, directory: &Path) -> Arc<OAuthManager> {
            let mut manager = OAuthManager::new(directory).unwrap();
            Arc::get_mut(&mut manager).unwrap().test_origin = Some(self.origin.clone());
            manager
        }

        fn signed(&self, overrides: Value) -> String {
            let now = Utc::now().timestamp();
            let mut claims = json!({"iss":self.origin,"aud":"oaiapp_test","sub":"subject-test","email":"test@example.invalid","nonce":"test-nonce","iat":now,"exp":now+3600});
            for (key, value) in overrides.as_object().unwrap() {
                if value.is_null() {
                    claims.as_object_mut().unwrap().remove(key);
                } else {
                    claims[key] = value.clone();
                }
            }
            let mut header = Header::new(Algorithm::RS256);
            header.kid = Some("oauth-test-key".into());
            encode(
                &header,
                &claims,
                &EncodingKey::from_rsa_pem(TEST_KEY).unwrap(),
            )
            .unwrap()
        }

        async fn prepare_tokens(&self, overrides: Value) {
            let mut response = json!({"access_token":"access-secret-test","refresh_token":"refresh-secret-test-rotated","id_token":self.signed(json!({})),"scope":SCOPE,"token_type":"Bearer","expires_in":3600});
            for (key, value) in overrides.as_object().unwrap() {
                if value.is_null() {
                    response.as_object_mut().unwrap().remove(key);
                } else {
                    response[key] = value.clone();
                }
            }
            *self.shared.response.lock().await = response;
        }
    }

    async fn seed_registration(manager: &OAuthManager, expires_at: i64) -> String {
        let mut inner = manager.inner.lock().await;
        let registration = Registration {
            client_id: "oaiapp_test".into(),
            subject: "subject-test".into(),
            email: Some("test@example.invalid".into()),
            scopes: SCOPE.split_whitespace().map(str::to_owned).collect(),
            access_token: Some("old-access-secret".into()),
            refresh_token: Some("old-refresh-secret".into()),
            id_token: Some("retained-id-secret".into()),
            expires_at,
            earliest_refresh_at: 0,
            refresh_pending: false,
        };
        let account = registration.account_id();
        inner.vault.registration = Some(registration);
        write_vault(&manager.file, &inner.vault).unwrap();
        account
    }

    fn callback_query(state: &str, client_id: Option<&str>) -> String {
        let mut url = reqwest::Url::parse("http://127.0.0.1/auth/callback").unwrap();
        url.query_pairs_mut()
            .append_pair("code", "one-use-test-code")
            .append_pair("state", state);
        if let Some(client_id) = client_id {
            url.query_pairs_mut().append_pair("client_id", client_id);
        }
        url.query().unwrap().to_owned()
    }

    #[test]
    fn callback_rejects_duplicate_fields_and_unissued_or_changed_clients() {
        assert!(parse_callback(Some("state=a&state=b&code=c")).is_err());
        assert!(issued_client_id(None, None).is_err());
        assert!(issued_client_id(None, Some("dynamic_agent_client")).is_err());
        assert!(issued_client_id(Some("oaiapp_old"), Some("oaiapp_other")).is_err());
        assert_eq!(
            issued_client_id(Some("oaiapp_old"), None).unwrap(),
            "oaiapp_old"
        );
    }

    #[tokio::test]
    async fn login_uses_fresh_pkce_loopback_and_protected_store_without_secrets_in_status() {
        let directory = tempfile::tempdir().unwrap();
        let manager = OAuthManager::new(directory.path()).unwrap();
        let host = manager.inner.lock().await.vault.host_id.clone();
        let first = manager.start_login().await.unwrap();
        let url = reqwest::Url::parse(first["auth_url"].as_str().unwrap()).unwrap();
        let fields: HashMap<_, _> = url
            .query_pairs()
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect();
        assert_eq!(url.origin().ascii_serialization(), ISSUER);
        assert_eq!(fields["client_id"], "dynamic_agent_client");
        assert_eq!(fields["ext_agent_host_id"], host);
        assert_eq!(fields["resource"], RESOURCE);
        assert_eq!(fields["code_challenge_method"], "S256");
        assert!(!fields.contains_key("id_token_hint"));
        let callback = reqwest::Url::parse(&fields["redirect_uri"]).unwrap();
        assert_eq!(callback.host_str(), Some("127.0.0.1"));
        assert_eq!(callback.path(), "/auth/callback");
        let verifier = manager
            .inner
            .lock()
            .await
            .pending
            .as_ref()
            .unwrap()
            .verifier
            .clone();
        assert_eq!(
            fields["code_challenge"],
            URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
        );
        assert!(!manager.status().await.to_string().contains(&verifier));
        assert!(!manager.status().await.to_string().contains("auth_url"));
        assert!(
            chrono::DateTime::parse_from_rfc3339(first["expires_at"].as_str().unwrap()).is_ok()
        );
        let second = manager.start_login().await.unwrap();
        assert_ne!(first["login_id"], second["login_id"]);
        assert_ne!(first["auth_url"], second["auth_url"]);
        manager
            .cancel_login(second["login_id"].as_str().unwrap())
            .await
            .unwrap();
        let reopened = OAuthManager::new(directory.path()).unwrap();
        assert_eq!(reopened.inner.lock().await.vault.host_id, host);
        #[cfg(windows)]
        assert!(
            !std::fs::read(&manager.file)
                .unwrap()
                .windows(7)
                .any(|w| w == b"host_id")
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&manager.file)
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
        }
    }

    #[tokio::test]
    async fn fresh_registration_validates_and_exchanges_exact_redirect_with_issued_client() {
        let server = MockServer::start().await;
        let directory = tempfile::tempdir().unwrap();
        let manager = server.manager(directory.path());
        let login = manager.start_login().await.unwrap();
        let pending = manager.inner.lock().await.pending.clone().unwrap();
        server
            .prepare_tokens(json!({"id_token":server.signed(json!({"nonce":pending.nonce}))}))
            .await;
        let callback_url = format!(
            "{}?{}",
            pending.redirect_uri,
            callback_query(&pending.state, Some("oaiapp_test"))
        );
        let response = reqwest::get(callback_url).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        let status = manager.status().await;
        assert_eq!(status["status"], "connected");
        assert_eq!(status["login"]["status"], "completed");
        assert_eq!(status["login"]["id"], login["login_id"]);
        assert!(!status.to_string().contains("secret"));
        let requests = server.shared.requests.lock().await;
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0]["client_id"], "oaiapp_test");
        assert_eq!(requests[0]["redirect_uri"], pending.redirect_uri);
        assert_eq!(requests[0]["code_verifier"], pending.verifier);
        assert_eq!(requests[0]["resource"], RESOURCE);
        drop(requests);
        assert!(
            manager
                .complete_callback(
                    &pending.login_id,
                    Some(callback_query(&pending.state, Some("oaiapp_test")))
                )
                .await
                .is_err()
        );
        assert_eq!(server.shared.requests.lock().await.len(), 1);
    }

    #[tokio::test]
    async fn state_failure_expiry_and_cancel_never_exchange_or_replace_active_account() {
        let server = MockServer::start().await;
        let directory = tempfile::tempdir().unwrap();
        let manager = server.manager(directory.path());
        let account = seed_registration(&manager, Utc::now().timestamp() + 3600).await;
        for mode in ["state", "expired", "cancelled", "denied", "changed_client"] {
            let login = manager.start_login().await.unwrap();
            let mut pending = manager.inner.lock().await.pending.clone().unwrap();
            let query = match mode {
                "state" => callback_query("wrong-state", None),
                "expired" => {
                    pending.expires_at = Utc::now().timestamp() - 1;
                    manager.inner.lock().await.pending = Some(pending.clone());
                    callback_query(&pending.state, None)
                }
                "cancelled" => {
                    manager
                        .cancel_login(login["login_id"].as_str().unwrap())
                        .await
                        .unwrap();
                    callback_query(&pending.state, None)
                }
                "denied" => format!("state={}&error=access_denied", pending.state),
                _ => callback_query(&pending.state, Some("oaiapp_other")),
            };
            assert!(
                manager
                    .complete_callback(&pending.login_id, Some(query))
                    .await
                    .is_err()
            );
            assert_eq!(manager.status().await["account"]["id"], account);
            assert_eq!(
                manager.access_token(&account).await.unwrap(),
                "old-access-secret"
            );
        }
        assert_eq!(server.shared.requests.lock().await.len(), 0);
    }

    #[tokio::test]
    async fn identity_requires_signature_issuer_audience_expiry_nonce_and_subject() {
        let server = MockServer::start().await;
        let directory = tempfile::tempdir().unwrap();
        let manager = server.manager(directory.path());
        assert!(
            manager
                .verify_identity(&server.signed(json!({})), "oaiapp_test", Some("test-nonce"))
                .await
                .is_ok()
        );
        for overrides in [
            json!({"iss":"https://attacker.invalid"}),
            json!({"iss":null}),
            json!({"aud":"oaiapp_other"}),
            json!({"aud":null}),
            json!({"exp":Utc::now().timestamp()-60}),
            json!({"sub":""}),
            json!({"nonce":"wrong"}),
            json!({"nonce":null}),
            json!({"iat":Utc::now().timestamp()+60}),
        ] {
            assert!(
                manager
                    .verify_identity(
                        &server.signed(overrides.clone()),
                        "oaiapp_test",
                        Some("test-nonce")
                    )
                    .await
                    .is_err(),
                "accepted invalid claims {overrides}"
            );
        }
        let signed = server.signed(json!({}));
        let mut parts: Vec<String> = signed.split('.').map(str::to_owned).collect();
        parts[2].replace_range(0..2, "AA");
        assert!(
            manager
                .verify_identity(&parts.join("."), "oaiapp_test", Some("test-nonce"))
                .await
                .is_err()
        );
        let forged = encode(&Header::new(Algorithm::HS256), &json!({"iss":server.origin,"aud":"oaiapp_test","sub":"subject-test","exp":Utc::now().timestamp()+3600}), &EncodingKey::from_secret(b"test-only")).unwrap();
        assert!(
            manager
                .verify_identity(&forged, "oaiapp_test", None)
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn missing_plan_permission_or_returning_subject_does_not_replace_credentials() {
        let server = MockServer::start().await;
        let directory = tempfile::tempdir().unwrap();
        let manager = server.manager(directory.path());
        let account = seed_registration(&manager, Utc::now().timestamp() + 3600).await;
        for mode in ["scope", "subject"] {
            manager.start_login().await.unwrap();
            let pending = manager.inner.lock().await.pending.clone().unwrap();
            let token = server.signed(json!({"nonce":pending.nonce,"sub":if mode=="subject" {"other-subject"} else {"subject-test"}}));
            server.prepare_tokens(json!({"id_token":token,"scope":if mode=="scope" {"openid profile email"} else {SCOPE}})).await;
            assert!(
                manager
                    .complete_callback(
                        &pending.login_id,
                        Some(callback_query(&pending.state, None))
                    )
                    .await
                    .is_err()
            );
            assert_eq!(
                manager.access_token(&account).await.unwrap(),
                "old-access-secret"
            );
        }
    }

    #[tokio::test]
    async fn refresh_is_single_flight_rotates_atomically_and_survives_caller_cancellation() {
        let server = MockServer::start().await;
        let directory = tempfile::tempdir().unwrap();
        let manager = server.manager(directory.path());
        let account = seed_registration(&manager, Utc::now().timestamp() - 1).await;
        server
            .prepare_tokens(
                json!({"access_token":"new-access-secret","refresh_token":"new-refresh-secret"}),
            )
            .await;
        server.shared.delay_ms.store(120, Ordering::SeqCst);
        let caller_manager = manager.clone();
        let caller_account = account.clone();
        let caller =
            tokio::spawn(async move { caller_manager.access_token(&caller_account).await });
        while server.shared.requests.lock().await.is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        caller.abort();
        let (second, third) = tokio::join!(
            manager.access_token(&account),
            manager.access_token(&account)
        );
        assert_eq!(second.unwrap(), "new-access-secret");
        assert_eq!(third.unwrap(), "new-access-secret");
        let requests = server.shared.requests.lock().await;
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0]["grant_type"], "refresh_token");
        assert_eq!(requests[0]["refresh_token"], "old-refresh-secret");
        assert_eq!(requests[0]["client_id"], "oaiapp_test");
        assert!(!requests[0].contains_key("scope"));
        drop(requests);
        let restored = server.manager(directory.path());
        assert_eq!(
            restored.access_token(&account).await.unwrap(),
            "new-access-secret"
        );
        assert_eq!(
            restored
                .inner
                .lock()
                .await
                .vault
                .registration
                .as_ref()
                .unwrap()
                .refresh_token
                .as_deref(),
            Some("new-refresh-secret")
        );
        assert!(restored.access_token("different-account").await.is_err());
    }

    #[tokio::test]
    async fn interrupted_or_failed_refresh_never_resends_old_rotating_token() {
        let server = MockServer::start().await;
        let directory = tempfile::tempdir().unwrap();
        let manager = server.manager(directory.path());
        let account = seed_registration(&manager, Utc::now().timestamp() - 1).await;
        assert!(manager.access_token(&account).await.is_err());
        assert!(manager.access_token(&account).await.is_err());
        assert_eq!(server.shared.requests.lock().await.len(), 1);
        assert_eq!(manager.status().await["status"], "error");
        assert!(manager.status().await["account"].is_null());
        seed_registration(&manager, Utc::now().timestamp() - 1).await;
        {
            let mut inner = manager.inner.lock().await;
            inner.vault.registration.as_mut().unwrap().refresh_pending = true;
            write_vault(&manager.file, &inner.vault).unwrap();
        }
        let restored = server.manager(directory.path());
        assert!(restored.access_token(&account).await.is_err());
        assert_eq!(server.shared.requests.lock().await.len(), 1);
    }

    #[tokio::test]
    async fn logout_clears_tokens_retains_mapping_and_reports_unconfirmed_revocation() {
        let server = MockServer::start().await;
        let directory = tempfile::tempdir().unwrap();
        let manager = server.manager(directory.path());
        let account = seed_registration(&manager, Utc::now().timestamp() + 3600).await;
        server.shared.revocation_status.store(503, Ordering::SeqCst);
        let result = manager.logout().await.unwrap();
        assert_eq!(result["status"], "disconnected");
        assert_eq!(result["revocation_confirmed"], false);
        assert!(result["account"].is_null());
        assert!(
            result["warning"]
                .as_str()
                .unwrap()
                .contains("远端撤销未确认")
        );
        assert!(manager.access_token(&account).await.is_err());
        let registration = manager
            .inner
            .lock()
            .await
            .vault
            .registration
            .clone()
            .unwrap();
        assert_eq!(registration.client_id, "oaiapp_test");
        assert_eq!(registration.subject, "subject-test");
        assert!(
            registration.access_token.is_none()
                && registration.refresh_token.is_none()
                && registration.id_token.is_none()
        );
        let login = manager.start_login().await.unwrap();
        let url = reqwest::Url::parse(login["auth_url"].as_str().unwrap()).unwrap();
        let fields: HashMap<_, _> = url.query_pairs().collect();
        assert_eq!(fields["client_id"], "oaiapp_test");
        assert!(!fields.contains_key("agent_name_hint"));
        assert!(!fields.contains_key("id_token_hint"));
        manager
            .cancel_login(login["login_id"].as_str().unwrap())
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn network_unknown_refresh_is_not_retried_with_old_token() {
        use tokio::io::AsyncReadExt;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::new(AtomicUsize::new(0));
        let seen = requests.clone();
        let task = tokio::spawn(async move {
            loop {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut bytes = [0_u8; 4096];
                let _ = socket.read(&mut bytes).await;
                seen.fetch_add(1, Ordering::SeqCst);
                // The token service received a request but the connection dies before any response.
                drop(socket);
            }
        });
        let directory = tempfile::tempdir().unwrap();
        let mut manager = OAuthManager::new(directory.path()).unwrap();
        Arc::get_mut(&mut manager).unwrap().test_origin = Some(origin);
        let account = seed_registration(&manager, Utc::now().timestamp() - 1).await;
        assert!(manager.access_token(&account).await.is_err());
        assert!(manager.access_token(&account).await.is_err());
        assert_eq!(requests.load(Ordering::SeqCst), 1);
        assert!(manager.status().await["account"].is_null());
        task.abort();
    }

    #[test]
    fn discovery_destinations_must_stay_on_fixed_https_issuer() {
        let directory = tempfile::tempdir().unwrap();
        let manager = OAuthManager::new(directory.path()).unwrap();
        assert!(manager.trusted_destination("https://auth.openai.com/.well-known/jwks.json"));
        for url in [
            "http://auth.openai.com/jwks",
            "https://auth.openai.com.attacker.invalid/jwks",
            "https://attacker.invalid/jwks",
            "https://user@auth.openai.com/jwks",
            "https://auth.openai.com/jwks?token=x",
            "https://auth.openai.com/jwks#fragment",
        ] {
            assert!(!manager.trusted_destination(url), "trusted {url}");
        }
    }

    #[tokio::test]
    async fn in_process_interrupted_refresh_fails_closed_without_resending() {
        let server = MockServer::start().await;
        let directory = tempfile::tempdir().unwrap();
        let manager = server.manager(directory.path());
        let account = seed_registration(&manager, Utc::now().timestamp() + 3600).await;
        {
            let mut inner = manager.inner.lock().await;
            inner.vault.registration.as_mut().unwrap().refresh_pending = true;
            write_vault(&manager.file, &inner.vault).unwrap();
        }
        assert!(manager.access_token(&account).await.is_err());
        assert!(manager.access_token(&account).await.is_err());
        assert!(manager.status().await["account"].is_null());
        assert!(server.shared.requests.lock().await.is_empty());
    }

    #[tokio::test]
    async fn initial_invalid_grant_reuses_issued_client_with_fresh_transaction() {
        let server = MockServer::start().await;
        let directory = tempfile::tempdir().unwrap();
        let manager = server.manager(directory.path());
        manager.start_login().await.unwrap();
        let first = manager.inner.lock().await.pending.clone().unwrap();
        assert!(
            manager
                .complete_callback(
                    &first.login_id,
                    Some(callback_query(&first.state, Some("oaiapp_test")))
                )
                .await
                .is_err()
        );
        assert!(manager.status().await["account"].is_null());
        let retry = manager.start_login().await.unwrap();
        let url = reqwest::Url::parse(retry["auth_url"].as_str().unwrap()).unwrap();
        let fields: HashMap<_, _> = url.query_pairs().collect();
        assert_eq!(fields["client_id"], "oaiapp_test");
        assert!(!fields.contains_key("agent_name_hint"));
        let pending = manager.inner.lock().await.pending.clone().unwrap();
        assert_ne!(pending.state, first.state);
        assert_ne!(pending.nonce, first.nonce);
        assert_ne!(pending.verifier, first.verifier);
        server
            .prepare_tokens(json!({"id_token":server.signed(json!({"nonce":pending.nonce}))}))
            .await;
        manager
            .complete_callback(
                &pending.login_id,
                Some(callback_query(&pending.state, None)),
            )
            .await
            .unwrap();
        assert_eq!(manager.status().await["status"], "connected");
        assert_eq!(server.shared.requests.lock().await.len(), 2);
    }
}
