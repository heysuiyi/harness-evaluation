use crate::{AppError, Result, hash, id, now};
use crate::{AppState, validation};
use serde_json::{Value, json};
use sqlx::Row;
use std::time::Duration;

pub(crate) fn is_model_connector(connector: &Value) -> bool {
    matches!(
        connector["type"].as_str(),
        Some("private_http" | "openai_oauth")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn pre_send_guard_observes_cancellation_after_authorization_wait_for_all_owners() {
        let dir = tempfile::tempdir().unwrap();
        let state = AppState::open(dir.path()).await.unwrap();
        for kind in ["session", "evaluation"] {
            let mut owner = json!({"id":kind,"status":"running","created_at":now()});
            state.put(kind, &owner).await.unwrap();
            let request = json!({"_owner_kind":kind,"_owner_id":kind});
            state.check_model_request_active(&request).await.unwrap();
            owner["status"] = json!("cancelled");
            state.put(kind, &owner).await.unwrap();
            assert_eq!(
                state
                    .check_model_request_active(&request)
                    .await
                    .unwrap_err()
                    .1,
                "owner_cancelled"
            );
        }
        let run = json!({"id":"child","status":"running","optimization_session_id":null});
        sqlx::query("INSERT INTO runs(id,status,body,request_hash,cancel_requested,created_at) VALUES('child','running',?,'fixture',0,?)")
            .bind(run.to_string()).bind(now()).execute(&state.db).await.unwrap();
        let request = json!({"run_id":"child"});
        state.check_model_request_active(&request).await.unwrap();
        sqlx::query("UPDATE runs SET cancel_requested=1 WHERE id='child'")
            .execute(&state.db)
            .await
            .unwrap();
        assert_eq!(
            state
                .check_model_request_active(&request)
                .await
                .unwrap_err()
                .1,
            "owner_cancelled"
        );
        sqlx::query("UPDATE runs SET cancel_requested=0,body=json_set(body,'$.optimization_session_id','session') WHERE id='child'").execute(&state.db).await.unwrap();
        assert_eq!(
            state
                .check_model_request_active(&request)
                .await
                .unwrap_err()
                .1,
            "owner_cancelled"
        );
        assert!(state.check_model_request_active(&json!({})).await.is_err());
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM attempts")
                .fetch_one(&state.db)
                .await
                .unwrap(),
            0
        );
    }
}

async fn owner_cancelled<'e, E>(owner_kind: &str, owner_id: &str, executor: E) -> Result<bool>
where
    E: sqlx::Executor<'e, Database = sqlx::Sqlite>,
{
    match owner_kind {
        "run" => {
            let row = sqlx::query("SELECT r.status,r.cancel_requested,json_extract(r.body,'$.optimization_session_id') AS parent_id,json_extract(s.body,'$.status') AS parent_status FROM runs r LEFT JOIN entities s ON s.kind='session' AND s.id=json_extract(r.body,'$.optimization_session_id') WHERE r.id=?").bind(owner_id)
                .fetch_optional(executor).await?.ok_or_else(AppError::missing)?;
            Ok(row.get::<i64, _>("cancel_requested") != 0
                || crate::runner::terminal(&row.get::<String, _>("status"))
                || (row.get::<Option<String>, _>("parent_id").is_some()
                    && row.get::<Option<String>, _>("parent_status").as_deref() != Some("running")))
        }
        "session" | "evaluation" => {
            let body =
                sqlx::query_scalar::<_, String>("SELECT body FROM entities WHERE kind=? AND id=?")
                    .bind(owner_kind)
                    .bind(owner_id)
                    .fetch_optional(executor)
                    .await?
                    .ok_or_else(AppError::missing)?;
            let state: Value = serde_json::from_str(&body)
                .map_err(|_| AppError::bad("corrupt_owner", "任务状态无效"))?;
            Ok(
                ["completed", "failed", "cancelled", "cancelling", "stopping"]
                    .contains(&state["status"].as_str().unwrap_or("")),
            )
        }
        _ => Err(AppError::bad("invalid_control_owner", "模型调用归属非法")),
    }
}

impl AppState {
    pub(crate) async fn check_model_request_active(&self, request: &Value) -> Result<()> {
        let (kind, owner) = match (
            request["_owner_kind"].as_str(),
            request["_owner_id"].as_str(),
        ) {
            (Some(kind), Some(owner)) => (kind, owner),
            _ => (
                "run",
                request["run_id"]
                    .as_str()
                    .ok_or_else(|| AppError::bad("missing_model_owner", "模型调用缺少任务归属"))?,
            ),
        };
        if owner_cancelled(kind, owner, &self.db).await? {
            return Err(AppError::conflict(
                "owner_cancelled",
                "任务已终止，未发出新调用",
            ));
        }
        Ok(())
    }

    pub(crate) async fn check_connector_account(&self, connector: &Value) -> Result<()> {
        if connector["type"] == "openai_oauth" {
            let status = self.oauth.status().await;
            if status["account"].is_null() || status["account"]["id"] != connector["account_id"] {
                return Err(AppError::conflict(
                    "openai_account_required",
                    "请登录连接器绑定的 ChatGPT 账户",
                ));
            }
        }
        Ok(())
    }

    pub(crate) async fn invoke_model(
        &self,
        connector: &Value,
        request: &Value,
    ) -> (Value, Value, Option<String>, bool) {
        match connector["type"].as_str() {
            Some("private_http") => self.invoke_http(connector, request).await,
            Some("openai_oauth") => self.invoke_openai(connector, request).await,
            _ => (
                Value::Null,
                Value::Null,
                Some("unsupported_model_connector".into()),
                false,
            ),
        }
    }

    pub(crate) async fn controlled_call(
        &self,
        owner_kind: &str,
        owner_id: &str,
        role: &str,
        connector: &Value,
        request: &Value,
    ) -> Result<Value> {
        if !is_model_connector(connector) {
            return Err(AppError::bad(
                "unsupported_control_connector",
                "评分与候选生成需要模型连接器",
            ));
        }
        let key = request["idempotency_key"]
            .as_str()
            .filter(|k| !k.is_empty() && k.len() <= 300)
            .ok_or_else(|| AppError::bad("missing_idempotency_key", "控制调用缺少幂等键"))?;
        let request_hash = hash(&serde_json::json!([connector, request]));
        let mut tx = self.db.begin_with("BEGIN IMMEDIATE").await?;
        if let Some(row) = sqlx::query("SELECT id,status,request_hash,body FROM control_calls WHERE owner_kind=? AND owner_id=? AND role=? AND request_key=?")
            .bind(owner_kind).bind(owner_id).bind(role).bind(key).fetch_optional(&mut *tx).await? {
            if row.get::<String,_>("request_hash") != request_hash {
                return Err(AppError::conflict("control_request_conflict", "相同控制调用幂等键对应不同内容"));
            }
            let mut body: Value = serde_json::from_str(row.get("body")).unwrap();
            if row.get::<String,_>("status") == "running" {
                body["error"] = json!("outcome_unknown: 控制调用已发出，不能重复请求");
                body["output"] = Value::Null;
                body["retryable"] = json!(false);
            }
            tx.commit().await?;
            return Ok(body);
        }
        let cancelled = owner_cancelled(owner_kind, owner_id, &mut *tx).await?;
        if cancelled {
            return Err(AppError::conflict(
                "owner_cancelled",
                "任务已终止，未发出新调用",
            ));
        }
        let call_id = id();
        let external_key = format!(
            "control:{}",
            hash(&json!([owner_kind, owner_id, role, key]))
        );
        let mut body = json!({"call_id":call_id,"status":"running","role":role,"request_key":key,"request":request,
            "connector":connector,"external_idempotency_key":external_key,"output":null,"raw":null,"error":null,"retryable":false,"cost":null,"usage":null,
            "created_at":now(),"finished_at":null});
        sqlx::query("INSERT INTO control_calls(id,owner_kind,owner_id,role,status,request_key,request_hash,body,created_at) VALUES(?,?,?,?,'running',?,?,?,?)")
            .bind(&call_id).bind(owner_kind).bind(owner_id).bind(role).bind(key).bind(request_hash).bind(body.to_string()).bind(now())
            .execute(&mut *tx).await?;
        tx.commit().await?;
        let mut wire_request = request.clone();
        wire_request["idempotency_key"] = json!(external_key);
        if connector["type"] == "openai_oauth" {
            wire_request["_owner_kind"] = json!(owner_kind);
            wire_request["_owner_id"] = json!(owner_id);
        }
        let (output, raw, error, retryable) = self.invoke_model(connector, &wire_request).await;
        body["status"] = json!(if error
            .as_ref()
            .is_some_and(|e| e.contains("outcome_unknown"))
        {
            "outcome_unknown"
        } else if error.is_some() {
            "failed"
        } else {
            "succeeded"
        });
        body["output"] = output;
        body["usage"] = raw
            .get("usage")
            .filter(|v| v.is_object())
            .cloned()
            .unwrap_or(Value::Null);
        body["raw"] = raw;
        body["error"] = json!(error);
        body["retryable"] = json!(retryable);
        body["finished_at"] = json!(now());
        sqlx::query("UPDATE control_calls SET status=?,body=? WHERE id=? AND status='running'")
            .bind(body["status"].as_str())
            .bind(body.to_string())
            .bind(call_id)
            .execute(&self.db)
            .await?;
        Ok(body)
    }

    pub(crate) async fn recover_control_calls(&self) -> Result<()> {
        sqlx::query("UPDATE control_calls SET status='outcome_unknown',body=json_set(body,'$.status','outcome_unknown','$.error','outcome_unknown: 服务在控制调用完成前重启，未重新发送','$.retryable',json('false')) WHERE status='running'")
            .execute(&self.db).await?;
        Ok(())
    }

    pub(crate) async fn invoke_http(
        &self,
        connector: &Value,
        request: &Value,
    ) -> (Value, Value, Option<String>, bool) {
        let endpoint = connector["endpoint"].as_str().unwrap_or("");
        let mut http = self
            .client
            .post(endpoint)
            .timeout(Duration::from_millis(
                connector["timeout_ms"].as_u64().unwrap_or(30_000),
            ))
            .header(
                "Idempotency-Key",
                request["idempotency_key"].as_str().unwrap(),
            )
            .json(request);
        if let Some(env) = connector["secret_env"].as_str() {
            match std::env::var(env) {
                Ok(secret) => http = http.bearer_auth(secret),
                Err(_) => {
                    return (
                        Value::Null,
                        Value::Null,
                        Some("missing_secret".into()),
                        false,
                    );
                }
            }
        }
        match http.send().await {
            Ok(mut response) => {
                let status = response.status();
                if response.content_length().is_some_and(|n| n > 2_000_000) {
                    return (
                        Value::Null,
                        Value::Null,
                        Some("response_too_large".into()),
                        false,
                    );
                }
                let mut bytes = Vec::new();
                loop {
                    match response.chunk().await {
                        Ok(Some(chunk)) => {
                            if bytes.len() + chunk.len() > 2_000_000 {
                                return (
                                    Value::Null,
                                    Value::Null,
                                    Some("response_too_large".into()),
                                    false,
                                );
                            }
                            bytes.extend_from_slice(&chunk);
                        }
                        Ok(None) => break,
                        Err(_) => {
                            return (
                                Value::Null,
                                Value::Null,
                                Some("outcome_unknown: response body unavailable".into()),
                                false,
                            );
                        }
                    }
                }
                let raw = serde_json::from_slice::<Value>(&bytes).unwrap_or_else(|_| {
                    json!(
                        String::from_utf8_lossy(&bytes)
                            .chars()
                            .take(20_000)
                            .collect::<String>()
                    )
                });
                if !status.is_success() {
                    return (
                        Value::Null,
                        raw,
                        Some(format!("http_{}", status.as_u16())),
                        [429, 502, 503, 504].contains(&status.as_u16()),
                    );
                }
                match validation::field(
                    &raw,
                    connector["response_path"].as_str().unwrap_or("output"),
                ) {
                    Some(output)
                        if output.is_string() || output.is_object() || output.is_array() =>
                    {
                        (output.clone(), raw, None, false)
                    }
                    _ => (
                        Value::Null,
                        raw,
                        Some("invalid_output: response_path missing or unsupported output".into()),
                        false,
                    ),
                }
            }
            Err(error) => (
                Value::Null,
                Value::Null,
                Some(
                    if error.is_connect() {
                        "connection_failed"
                    } else {
                        "outcome_unknown: request timed out or connection interrupted"
                    }
                    .into(),
                ),
                false,
            ),
        }
    }
}
