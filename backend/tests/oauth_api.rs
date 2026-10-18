use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode},
};
use harness_evaluation::{AppState, now, router};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

async fn call(app: Router, method: &str, path: &str, body: Value) -> (StatusCode, Value) {
    let response = app
        .oneshot(
            Request::builder()
                .method(method)
                .uri(format!("/api/v1{path}"))
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap())
}

#[tokio::test]
async fn oauth_routes_create_cancel_and_replace_isolated_attempts_without_credentials() {
    let dir = tempfile::tempdir().unwrap();
    let state = AppState::open(dir.path()).await.unwrap();
    let app = router(state.clone(), dir.path());
    let (status, initial) = call(app.clone(), "GET", "/openai/oauth", Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(initial["status"], "disconnected");
    assert!(initial["account"].is_null());
    let (status, login) = call(app.clone(), "POST", "/openai/oauth/login", json!({})).await;
    assert_eq!(status, StatusCode::OK);
    let url = reqwest::Url::parse(login["auth_url"].as_str().unwrap()).unwrap();
    assert_eq!(
        url.origin().ascii_serialization(),
        "https://auth.openai.com"
    );
    assert_eq!(url.path(), "/api/accounts/authorize");
    let query: std::collections::HashMap<_, _> = url.query_pairs().into_owned().collect();
    assert_eq!(query["client_id"], "dynamic_agent_client");
    assert_eq!(query["code_challenge_method"], "S256");
    assert_eq!(query["resource"], "https://api.openai.com/v1");
    assert!(
        query["scope"]
            .split_whitespace()
            .any(|s| s == "chatgpt.tokens.use.direct")
    );
    assert!(query["state"].len() >= 32 && query["nonce"].len() >= 32);
    assert!(!query.contains_key("code_verifier") && !query.contains_key("id_token_hint"));
    let redirect = reqwest::Url::parse(&query["redirect_uri"]).unwrap();
    assert_eq!(redirect.host_str(), Some("127.0.0.1"));
    assert_eq!(redirect.path(), "/auth/callback");
    let (status, cancelled) = call(
        app.clone(),
        "POST",
        &format!(
            "/openai/oauth/login/{}/cancel",
            login["login_id"].as_str().unwrap()
        ),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(!cancelled.to_string().contains("code_verifier"));
    let (_, next) = call(app.clone(), "POST", "/openai/oauth/login", json!({})).await;
    let next_url = reqwest::Url::parse(next["auth_url"].as_str().unwrap()).unwrap();
    let next_query: std::collections::HashMap<_, _> = next_url.query_pairs().into_owned().collect();
    assert_ne!(login["login_id"], next["login_id"]);
    assert_ne!(query["state"], next_query["state"]);
    assert_eq!(query["ext_agent_host_id"], next_query["ext_agent_host_id"]);
    let (_, state_view) = call(app.clone(), "GET", "/openai/oauth", Value::Null).await;
    for secret in [
        "code_verifier",
        "access_token",
        "refresh_token",
        "id_token",
        "auth_url",
    ] {
        assert!(
            !state_view.to_string().contains(secret),
            "public status contains {secret}"
        );
    }
    let (status, _) = call(app, "POST", "/openai/oauth/logout", json!({})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM entities WHERE kind='connector' AND json_extract(body,'$.type')='openai_oauth'")
        .fetch_one(&state.db).await.unwrap(), 0);
}

#[tokio::test]
async fn oauth_connector_requires_bound_account_and_rejects_secret_or_endpoint_fields() {
    let dir = tempfile::tempdir().unwrap();
    let state = AppState::open(dir.path()).await.unwrap();
    let app = router(state.clone(), dir.path());
    let base =
        json!({"type":"openai_oauth","name":"test","account_id":"absent","model":"test-model"});
    let (status, error) = call(
        app.clone(),
        "POST",
        "/projects/local/connectors",
        base.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["error"]["code"], "openai_account_required");
    for key in [
        "endpoint",
        "secret_env",
        "access_token",
        "refresh_token",
        "id_token",
        "api_key",
    ] {
        let mut body = base.clone();
        body[key] = json!("test-secret-marker");
        let (status, error) = call(app.clone(), "POST", "/projects/local/connectors", body).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(error["error"]["code"], "unexpected_oauth_credentials");
        assert!(!error.to_string().contains("test-secret-marker"));
    }
    let (status, _) = call(app, "GET", "/openai/models?account_id=absent", Value::Null).await;
    assert!(!status.is_success());
    assert!(
        state
            .list("connector")
            .await
            .unwrap()
            .iter()
            .all(|c| c["type"] != "openai_oauth")
    );
}

#[tokio::test]
async fn oauth_mutations_reject_form_requests() {
    let dir = tempfile::tempdir().unwrap();
    let app = router(AppState::open(dir.path()).await.unwrap(), dir.path());
    for path in [
        "/openai/oauth/login",
        "/openai/oauth/logout",
        "/openai/oauth/login/absent/cancel",
    ] {
        let response = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1{path}"))
                    .header("content-type", "application/x-www-form-urlencoded")
                    .body(Body::from("x=1"))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::UNSUPPORTED_MEDIA_TYPE);
    }
}

#[tokio::test]
async fn oauth_inflight_business_attempt_is_not_replayed_after_restart() {
    let dir = tempfile::tempdir().unwrap();
    let state = AppState::open(dir.path()).await.unwrap();
    let run = json!({"id":"oauth-recovery","status":"running","revision":0,"created_at":now(),"total":1,"processed":0,"succeeded":0,"failed":0,
        "samples":[{"sample_id":"sample","status":"pending","nodes":[]}],"manifest":{"connector":{"type":"openai_oauth","account_id":"frozen-account","model":"test-model"}},"metrics":[]});
    sqlx::query("INSERT INTO runs(id,status,body,request_hash,cancel_requested,created_at) VALUES('oauth-recovery','running',?,'fixture',0,?)")
        .bind(run.to_string()).bind(now()).execute(&state.db).await.unwrap();
    sqlx::query("INSERT INTO attempts(id,run_id,sample_id,node_id,attempt_no,status,body) VALUES('unknown-oauth','oauth-recovery','sample','agent',1,'running',?)")
        .bind(json!({"id":"unknown-oauth","status":"running","error":null}).to_string()).execute(&state.db).await.unwrap();
    state.recover().await.unwrap();
    let recovered = state.run("oauth-recovery").await.unwrap();
    assert_eq!(recovered["status"], "failed");
    assert!(
        recovered["error"]
            .as_str()
            .unwrap()
            .contains("outcome_unknown")
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM attempts WHERE run_id='oauth-recovery'")
            .fetch_one(&state.db)
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT status FROM attempts WHERE id='unknown-oauth'")
            .fetch_one(&state.db)
            .await
            .unwrap(),
        "outcome_unknown"
    );
}
