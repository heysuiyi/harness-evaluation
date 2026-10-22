use crate::validation::required;
use crate::{AppError, AppState, Result, hash, id, now, validation};
use axum::{
    Json,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{
        IntoResponse, Response, Sse,
        sse::{Event, KeepAlive},
    },
};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::Row;
use std::{convert::Infallible, time::Duration};

fn project(project: &str) -> Result<()> {
    if project == "local" {
        Ok(())
    } else {
        Err(AppError::missing())
    }
}
fn summary(mut value: Value) -> Value {
    if value["manifest"].is_object() {
        value["sample_scope"] = value["manifest"]
            .get("sample_scope")
            .cloned()
            .unwrap_or_else(|| json!("all"));
        let nodes = value["manifest"]["workflow"]["nodes"].as_array();
        value["prompt_optimizable"] = json!(
            value["manifest"]["connector"]["accepts_prompt"] == true
                && nodes.is_some_and(|nodes| nodes.iter().any(|n| n["type"] == "agent")
                    && nodes.iter().all(|n| n["type"] != "http"))
        );
    }
    for key in ["samples", "benchmarks", "manifest", "metrics"] {
        value.as_object_mut().unwrap().remove(key);
    }
    value
}

pub(crate) fn session_view(mut value: Value) -> Value {
    for key in [
        "frozen_manifest",
        "execution_samples",
        "test_samples",
        "optimizer_connector",
        "controller_token",
        "preparation",
    ] {
        value.as_object_mut().unwrap().remove(key);
    }
    value
}

pub async fn health() -> Json<Value> {
    Json(
        json!({"status":"ok","version":env!("CARGO_PKG_VERSION"),"capabilities":{"automatic_candidate_generation":true,"model_scoring":true,"reevaluation":true,"automatic_activation":false,"replay":true,"private_http":true,"openai_oauth":true,"document_import":true,"http_workflow":true,"rhai_script":true}}),
    )
}

fn oauth_response(value: Value) -> Response {
    ([(header::CACHE_CONTROL, "no-store")], Json(value)).into_response()
}

pub async fn oauth_status(State(s): State<AppState>) -> Response {
    oauth_response(s.oauth.status().await)
}

pub async fn oauth_login(State(s): State<AppState>, Json(_body): Json<Value>) -> Result<Response> {
    Ok(oauth_response(s.oauth.start_login().await?))
}

pub async fn oauth_cancel(
    State(s): State<AppState>,
    Path(key): Path<String>,
    Json(_body): Json<Value>,
) -> Result<Response> {
    Ok(oauth_response(s.oauth.cancel_login(&key).await?))
}

pub async fn oauth_logout(State(s): State<AppState>, Json(_body): Json<Value>) -> Result<Response> {
    Ok(oauth_response(s.oauth.logout().await?))
}

#[derive(Deserialize)]
pub struct ModelQuery {
    account_id: String,
}

pub async fn oauth_models(
    State(s): State<AppState>,
    Query(query): Query<ModelQuery>,
) -> Result<Response> {
    Ok(oauth_response(s.openai_models(&query.account_id).await?))
}
pub async fn projects(State(s): State<AppState>) -> Result<Json<Vec<Value>>> {
    Ok(Json(s.list("project").await?))
}
pub async fn overview(State(s): State<AppState>, Path(p): Path<String>) -> Result<Json<Value>> {
    project(&p)?;
    let datasets = s.list("dataset").await?;
    let runs = all_runs(&s).await?;
    let prompts = s.list("prompt").await?;
    Ok(Json(
        json!({"dataset_count":datasets.len(),"sample_count":datasets.iter().map(|d|d["sample_count"].as_u64().unwrap_or(0)).sum::<u64>(),"run_count":runs.len(),"active_runs":runs.iter().filter(|r|!crate::runner::terminal(r["status"].as_str().unwrap_or(""))).count(),"prompt_count":prompts.len(),"latest_score":runs.iter().find(|r|r["status"]=="completed").map(|r|r["score"].clone()).unwrap_or(Value::Null),"recent_runs":runs.into_iter().take(8).map(summary).collect::<Vec<_>>()}),
    ))
}
pub async fn datasets(
    State(s): State<AppState>,
    Path(p): Path<String>,
) -> Result<Json<Vec<Value>>> {
    project(&p)?;
    Ok(Json(
        s.list("dataset").await?.into_iter().map(summary).collect(),
    ))
}
pub async fn create_dataset(
    State(s): State<AppState>,
    Path(p): Path<String>,
    Json(body): Json<Value>,
) -> Result<(StatusCode, Json<Value>)> {
    project(&p)?;
    let name = required(&body, "name")?.trim();
    if name.len() > 200 {
        return Err(AppError::bad("name", "分组名称不能超过 200 字节"));
    }
    let value = json!({"id":id(),"name":name,"revision":0,"sample_count":0,"samples":[],"created_at":now()});
    s.put("dataset", &value).await?;
    Ok((StatusCode::CREATED, Json(summary(value))))
}

pub async fn import_dataset(
    State(s): State<AppState>,
    Path(p): Path<String>,
    Json(body): Json<Value>,
) -> Result<(StatusCode, Json<Value>)> {
    project(&p)?;
    let name = required(&body, "name")?.to_owned();
    let samples = crate::data_workspace::parse_inputs(body).await?;
    let value = json!({"id":id(),"name":name,"revision":1,"sample_count":samples.len(),"samples":samples,"created_at":now()});
    s.put("dataset", &value).await?;
    Ok((StatusCode::CREATED, Json(summary(value))))
}
pub async fn dataset(State(s): State<AppState>, Path(key): Path<String>) -> Result<Json<Value>> {
    let mut value = match s.entity("dataset", &key).await {
        Ok(value) => value,
        Err(error)
            if key == crate::data_workspace::UNGROUPED_ID && error.0 == StatusCode::NOT_FOUND =>
        {
            crate::data_workspace::empty_ungrouped()
        }
        Err(error) => return Err(error),
    };
    if value.get("revision").is_none() {
        value["revision"] = json!(0);
    }
    value["snapshots"] = json!(
        s.list("snapshot")
            .await?
            .into_iter()
            .filter(|v| v["dataset_id"] == key)
            .map(summary)
            .collect::<Vec<_>>()
    );
    Ok(Json(value))
}
pub async fn snapshot(
    State(s): State<AppState>,
    Path(key): Path<String>,
) -> Result<(StatusCode, Json<Value>)> {
    let dataset = s.entity("dataset", &key).await?;
    let value = json!({"id":id(),"dataset_id":key,"sample_count":dataset["sample_count"],"hash":hash(&dataset["samples"]),"samples":dataset["samples"],"created_at":now()});
    s.put("snapshot", &value).await?;
    Ok((StatusCode::CREATED, Json(summary(value))))
}

pub(crate) async fn prompt_detail(s: &AppState, key: &str) -> Result<Value> {
    let mut value = s.entity("prompt", key).await?;
    let mut versions: Vec<_> = s
        .list("prompt_version")
        .await?
        .into_iter()
        .filter(|v| v["prompt_id"] == key)
        .collect();
    versions.sort_by_key(|v| std::cmp::Reverse(v["number"].as_u64().unwrap_or(0)));
    value["versions"] = json!(versions);
    let rows =
        sqlx::query("SELECT body FROM activations WHERE prompt_id=? ORDER BY created_at DESC")
            .bind(key)
            .fetch_all(&s.db)
            .await?;
    value["activations"] = json!(
        rows.into_iter()
            .map(|r| serde_json::from_str::<Value>(r.get("body")).unwrap())
            .collect::<Vec<_>>()
    );
    Ok(value)
}
pub async fn prompts(State(s): State<AppState>, Path(p): Path<String>) -> Result<Json<Vec<Value>>> {
    project(&p)?;
    let mut values = Vec::new();
    for prompt in s.list("prompt").await? {
        values.push(prompt_detail(&s, prompt["id"].as_str().unwrap()).await?);
    }
    Ok(Json(values))
}
pub async fn create_prompt(
    State(s): State<AppState>,
    Path(p): Path<String>,
    Json(body): Json<Value>,
) -> Result<(StatusCode, Json<Value>)> {
    project(&p)?;
    Ok((StatusCode::CREATED, Json(s.create_prompt(&body).await?)))
}
pub async fn prompt_version(
    State(s): State<AppState>,
    Path(key): Path<String>,
    Json(body): Json<Value>,
) -> Result<(StatusCode, Json<Value>)> {
    s.guard_resource_write("prompt", &key, &body).await?;
    Ok((
        StatusCode::CREATED,
        Json(s.create_prompt_version(&key, &body, "manual").await?),
    ))
}
pub async fn activate(
    State(s): State<AppState>,
    Path(key): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<Value>> {
    s.guard_resource_write("prompt", &key, &body).await?;
    let target = required(&body, "version_id")?;
    let expected = required(&body, "expected_current_version_id")?;
    let reason = required(&body, "reason")?;
    if s.entity("prompt_version", target).await?["prompt_id"] != key {
        return Err(AppError::bad("version_mismatch", "版本不属于当前提示词"));
    }
    let mut tx = s.db.begin_with("BEGIN IMMEDIATE").await?;
    let current = sqlx::query("SELECT body FROM entities WHERE kind='prompt' AND id=?")
        .bind(&key)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(AppError::missing)?;
    let mut prompt: Value = serde_json::from_str(current.get("body")).unwrap();
    if prompt["current_version_id"] != expected {
        return Err(AppError::conflict(
            "activation_conflict",
            "当前版本已改变，请重新读取后比较",
        ));
    }
    prompt["current_version_id"] = json!(target);
    let activation = json!({"id":id(),"prompt_id":key,"from_version":expected,"to_version":target,"reason":reason,"actor":"local_user","created_at":now()});
    sqlx::query("UPDATE entities SET body=? WHERE kind='prompt' AND id=? AND json_extract(body,'$.current_version_id')=?").bind(prompt.to_string()).bind(&key).bind(expected).execute(&mut *tx).await?;
    sqlx::query("INSERT INTO activations(id,prompt_id,body,created_at) VALUES(?,?,?,?)")
        .bind(activation["id"].as_str())
        .bind(&key)
        .bind(activation.to_string())
        .bind(now())
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Json(prompt_detail(&s, &key).await?))
}

pub async fn test_http_request(
    State(s): State<AppState>,
    Path(p): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<Value>> {
    project(&p)?;
    Ok(Json(s.test_http_request(body).await?))
}

pub async fn workflows(
    State(s): State<AppState>,
    Path(p): Path<String>,
) -> Result<Json<Vec<Value>>> {
    project(&p)?;
    let mut values = s.list("workflow").await?;
    let versions = s.list("workflow_version").await?;
    for value in &mut values {
        let mut owned: Vec<_> = versions
            .iter()
            .filter(|v| v["workflow_id"] == value["id"])
            .cloned()
            .collect();
        owned.sort_by_key(|v| std::cmp::Reverse(v["number"].as_u64().unwrap_or(0)));
        value["versions"] = json!(owned);
    }
    Ok(Json(values))
}
pub async fn workflow_version(
    State(s): State<AppState>,
    Path(key): Path<String>,
    Json(body): Json<Value>,
) -> Result<(StatusCode, Json<Value>)> {
    s.guard_resource_write("workflow", &key, &body).await?;
    s.entity("workflow", &key).await?;
    let output = validate_workflow_body(&s, &body).await?;
    let mut tx = s.db.begin_with("BEGIN IMMEDIATE").await?;
    let number=sqlx::query_scalar::<_,i64>("SELECT COALESCE(MAX(json_extract(body,'$.number')),0)+1 FROM entities WHERE kind='workflow_version' AND json_extract(body,'$.workflow_id')=?").bind(&key).fetch_one(&mut *tx).await?;
    let value = json!({"id":id(),"number":number,"workflow_id":key,"nodes":body["nodes"],"edges":body["edges"],"output_node":output,"hash":hash(&body),"created_at":now()});
    sqlx::query("INSERT INTO entities(id,kind,body,created_at) VALUES(?,'workflow_version',?,?)")
        .bind(value["id"].as_str())
        .bind(value.to_string())
        .bind(now())
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(value)))
}

async fn validate_workflow_body<'a>(s: &AppState, body: &'a Value) -> Result<&'a str> {
    let output = required(body, "output_node")?;
    validation::workflow(&body["nodes"], &body["edges"], output)?;
    for node in body["nodes"].as_array().unwrap() {
        if let Some(prompt) = node["prompt_id"].as_str() {
            s.entity("prompt", prompt).await?;
            if let Some(group) = body["experiment_group_id"].as_str() {
                s.require_resource(group, "prompt", prompt).await?;
            }
        }
    }
    Ok(output)
}

pub async fn create_workflow(
    State(s): State<AppState>,
    Path(p): Path<String>,
    Json(body): Json<Value>,
) -> Result<(StatusCode, Json<Value>)> {
    project(&p)?;
    let name = required(&body, "name")?;
    if name.len() > 200 {
        return Err(AppError::bad("invalid_name", "工作流名称不能超过 200 字节"));
    }
    let output = validate_workflow_body(&s, &body).await?;
    if let Some(group) = body["experiment_group_id"].as_str() {
        s.group(group).await?;
    }
    let config = json!({"nodes":body["nodes"],"edges":body["edges"],"output_node":output});
    let mut workflow = json!({"id":id(),"name":name,"created_at":now()});
    let version = json!({"id":id(),"number":1,"workflow_id":workflow["id"],"nodes":config["nodes"],"edges":config["edges"],"output_node":output,"hash":hash(&config),"created_at":now()});
    let mut tx = s.db.begin_with("BEGIN IMMEDIATE").await?;
    for (kind, value) in [("workflow", &workflow), ("workflow_version", &version)] {
        sqlx::query("INSERT INTO entities(id,kind,body,created_at) VALUES(?,?,?,?)")
            .bind(value["id"].as_str())
            .bind(kind)
            .bind(value.to_string())
            .bind(value["created_at"].as_str())
            .execute(&mut *tx)
            .await?;
    }
    if let Some(group) = body["experiment_group_id"].as_str() {
        crate::experiment_groups::own(&mut tx, group, "workflow", workflow["id"].as_str().unwrap())
            .await?;
    }
    tx.commit().await?;
    workflow["versions"] = json!([version]);
    Ok((StatusCode::CREATED, Json(workflow)))
}
pub async fn connectors(
    State(s): State<AppState>,
    Path(p): Path<String>,
) -> Result<Json<Vec<Value>>> {
    project(&p)?;
    Ok(Json(s.list("connector").await?))
}
pub async fn connector(
    State(s): State<AppState>,
    Path(p): Path<String>,
    Json(body): Json<Value>,
) -> Result<(StatusCode, Json<Value>)> {
    project(&p)?;
    if let Some(models) = body.get("models") {
        let models = models
            .as_array()
            .filter(|items| !items.is_empty() && items.len() <= 1000)
            .ok_or_else(|| AppError::bad("invalid_models", "模型列表须包含 1–1000 项"))?;
        if !matches!(
            body["type"].as_str(),
            Some("chat_completions" | "openai_oauth")
        ) {
            return Err(AppError::bad("connector_type", "此类型不支持模型目录导入"));
        }
        let mut values = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut credential = Value::Null;
        let credential_group = id();
        for model in models {
            let model = model
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| AppError::bad("invalid_model", "模型 ID 无效"))?;
            if !seen.insert(model) {
                continue;
            }
            let mut input = body.clone();
            input["name"] = json!(model);
            input["model"] = json!(model);
            if !credential.is_null() {
                input.as_object_mut().unwrap().remove("api_key");
            }
            let mut value = build_connector(&s, &input).await?;
            value["credential_group_id"] = json!(credential_group);
            if credential.is_null() {
                credential = value["secret_ref"].clone();
            }
            if !credential.is_null() {
                value["secret_ref"] = credential.clone();
            }
            values.push(value);
        }
        let mut tx = s.db.begin_with("BEGIN IMMEDIATE").await?;
        for value in &values {
            sqlx::query("INSERT INTO entities(id,kind,body,created_at) VALUES(?,'connector',?,?)")
                .bind(value["id"].as_str())
                .bind(value.to_string())
                .bind(value["created_at"].as_str())
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        return Ok((StatusCode::CREATED, Json(json!(values))));
    }
    let value = build_connector(&s, &body).await?;
    s.put("connector", &value).await?;
    Ok((StatusCode::CREATED, Json(value)))
}

async fn build_connector(s: &AppState, body: &Value) -> Result<Value> {
    if body["type"] == "openai_oauth" {
        crate::connectors::validate_model_parameters(&body)?;
        let name = required(&body, "name")?;
        let model = required(&body, "model")?;
        let account_id = required(&body, "account_id")?;
        if name.len() > 200
            || model.len() > 200
            || !model
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':' | '/'))
        {
            return Err(AppError::bad(
                "invalid_model_connector",
                "名称或模型标识无效",
            ));
        }
        if [
            "endpoint",
            "secret_env",
            "access_token",
            "refresh_token",
            "id_token",
            "api_key",
        ]
        .iter()
        .any(|key| body.get(*key).is_some())
        {
            return Err(AppError::bad(
                "unexpected_oauth_credentials",
                "OAuth 连接器不接受端点或凭证字段",
            ));
        }
        let timeout = body
            .get("timeout_ms")
            .map(Value::as_u64)
            .unwrap_or(Some(3_600_000))
            .filter(|n| (100..=3_600_000).contains(n))
            .ok_or_else(|| AppError::bad("invalid_timeout", "timeout_ms 范围为 100–3600000"))?;
        let mut value = json!({"id":id(),"version_id":id(),"name":name,"type":"openai_oauth","account_id":account_id,"model":model,"timeout_ms":timeout,"accepts_prompt":true,"created_at":now()});
        copy_connector_options(&body, &mut value)?;
        s.check_connector_account(&value).await?;
        return Ok(value);
    }
    if !matches!(
        body["type"].as_str(),
        Some("private_http" | "chat_completions")
    ) {
        return Err(AppError::bad("connector_type", "不支持此连接器类型"));
    }
    crate::connectors::validate_model_parameters(&body)?;
    if ["secret_ref", "access_token", "secret"]
        .iter()
        .any(|key| body.get(*key).is_some())
    {
        return Err(AppError::bad(
            "unexpected_credentials",
            "密钥只能通过后端环境变量配置",
        ));
    }
    let api_key = crate::credentials::input_key(&body)?;
    let endpoint = required(&body, "endpoint")?;
    let name = required(&body, "name")?;
    crate::connectors::validate_http_endpoint(endpoint)?;
    let response_path = body["response_path"].as_str().unwrap_or("output");
    if !response_path
        .split('.')
        .all(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
    {
        return Err(AppError::bad(
            "invalid_response_path",
            "response_path 仅支持点分字段访问",
        ));
    }
    let timeout = body["timeout_ms"].as_u64().unwrap_or(3_600_000);
    if !(100..=3_600_000).contains(&timeout) {
        return Err(AppError::bad(
            "invalid_timeout",
            "timeout_ms 范围为 100–3600000",
        ));
    }
    let secret = body.get("secret_env").cloned().unwrap_or(Value::Null);
    if !secret.is_null() && !secret.is_string() {
        return Err(AppError::bad(
            "invalid_secret_ref",
            "secret_env 须为环境变量名称或 null",
        ));
    }
    if secret
        .as_str()
        .is_some_and(|s| s.is_empty() || !s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
    {
        return Err(AppError::bad(
            "invalid_secret_ref",
            "secret_env 仅支持环境变量名称",
        ));
    }
    let mut value = json!({"id":id(),"version_id":id(),"name":name,"type":"private_http","endpoint":endpoint,"response_path":response_path,"secret_env":secret,"timeout_ms":timeout,"accepts_prompt":true,"created_at":now()});
    if body["type"] == "chat_completions" {
        let model = required(&body, "model")?;
        let provider = required(&body, "provider")?;
        if model.len() > 200
            || name.len() > 200
            || !matches!(provider, "deepseek" | "qwen" | "custom")
        {
            return Err(AppError::bad(
                "invalid_model_connector",
                "服务商、名称或模型标识无效",
            ));
        }
        value["type"] = json!("chat_completions");
        value["model"] = json!(model);
        value["provider"] = json!(provider);
        value.as_object_mut().unwrap().remove("response_path");
    }
    copy_connector_options(&body, &mut value)?;
    if let Some(key) = api_key {
        value["secret_ref"] = json!(s.save_model_key(endpoint, &key)?);
    }
    Ok(value)
}

async fn all_runs(s: &AppState) -> Result<Vec<Value>> {
    Ok(
        sqlx::query("SELECT body FROM runs ORDER BY created_at DESC")
            .fetch_all(&s.db)
            .await?
            .into_iter()
            .map(|r| serde_json::from_str(r.get("body")).unwrap())
            .collect(),
    )
}
pub async fn runs(State(s): State<AppState>, Path(p): Path<String>) -> Result<Json<Vec<Value>>> {
    project(&p)?;
    Ok(Json(all_runs(&s).await?.into_iter().map(summary).collect()))
}
pub async fn create_run(
    State(s): State<AppState>,
    Path(p): Path<String>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<(StatusCode, Json<Value>)> {
    project(&p)?;
    let key = headers.get("Idempotency-Key").and_then(|h| h.to_str().ok());
    let value = s.new_run(body, key, None).await?;
    Ok((StatusCode::ACCEPTED, Json(summary(value))))
}
pub async fn run(State(s): State<AppState>, Path(key): Path<String>) -> Result<Json<Value>> {
    Ok(Json(s.run(&key).await?))
}
pub async fn cancel_run(State(s): State<AppState>, Path(key): Path<String>) -> Result<Json<Value>> {
    Ok(Json(summary(s.request_cancel(&key).await?)))
}
pub async fn report(State(s): State<AppState>, Path(key): Path<String>) -> Result<Response> {
    let run = s.run(&key).await?;
    Ok((
        [(
            "content-disposition",
            format!("attachment; filename=\"report-{key}.json\""),
        )],
        Json(run),
    )
        .into_response())
}

#[derive(Deserialize)]
pub struct Cursor {
    cursor: Option<i64>,
}
pub async fn events(
    State(s): State<AppState>,
    Path(key): Path<String>,
    Query(query): Query<Cursor>,
    headers: HeaderMap,
) -> Result<impl IntoResponse> {
    s.run(&key).await?;
    let mut cursor = headers
        .get("Last-Event-ID")
        .and_then(|h| h.to_str().ok())
        .and_then(|h| h.parse().ok())
        .or(query.cursor)
        .unwrap_or(0);
    if cursor < 0 {
        return Err(AppError::bad("invalid_cursor", "事件游标不能小于0"));
    }
    let maximum =
        sqlx::query_scalar::<_, i64>("SELECT COALESCE(MAX(id),0) FROM events WHERE run_id=?")
            .bind(&key)
            .fetch_one(&s.db)
            .await?;
    if cursor > maximum {
        return Err(AppError::conflict(
            "cursor_reset",
            "游标超出当前事件范围，请重新读取运行快照",
        ));
    }
    let stream = async_stream::stream! {
        loop {
            let notified=s.wake.notified();
            let rows=sqlx::query("SELECT id,payload FROM events WHERE run_id=? AND id>? ORDER BY id LIMIT 100").bind(&key).bind(cursor).fetch_all(&s.db).await;
            match rows {
                Ok(rows)=>{ let count=rows.len();for row in rows { cursor=row.get("id");yield Ok::<Event,Infallible>(Event::default().event("run").id(cursor.to_string()).data(row.get::<String,_>("payload"))); }if count==100 { continue; } },
                Err(_)=>break,
            }
            if let Ok(run)=s.run(&key).await { if crate::runner::terminal(run["status"].as_str().unwrap_or("")) && cursor>=run["event_cursor"].as_i64().unwrap_or(0) {break;} }
            tokio::select! { _=notified=>{}, _=tokio::time::sleep(Duration::from_secs(2))=>{} }
        }
    };
    Ok(Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(10))))
}

pub async fn sessions(
    State(s): State<AppState>,
    Path(p): Path<String>,
) -> Result<Json<Vec<Value>>> {
    project(&p)?;
    Ok(Json(
        s.list("session")
            .await?
            .into_iter()
            .map(session_view)
            .collect(),
    ))
}
pub async fn session(State(s): State<AppState>, Path(key): Path<String>) -> Result<Json<Value>> {
    Ok(Json(session_view(s.entity("session", &key).await?)))
}
pub async fn create_session(
    State(s): State<AppState>,
    Path(p): Path<String>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<(StatusCode, Json<Value>)> {
    project(&p)?;
    let value = s
        .new_session(
            body,
            headers.get("Idempotency-Key").and_then(|h| h.to_str().ok()),
        )
        .await?;
    Ok((StatusCode::ACCEPTED, Json(session_view(value))))
}
pub async fn cancel_session(
    State(s): State<AppState>,
    Path(key): Path<String>,
) -> Result<Json<Value>> {
    Ok(Json(session_view(
        s.cancel_optimization_session(&key).await?,
    )))
}

pub async fn evaluation_suites(
    State(s): State<AppState>,
    Path(p): Path<String>,
) -> Result<Json<Vec<Value>>> {
    project(&p)?;
    Ok(Json(s.list("evaluation_suite").await?))
}

pub async fn create_evaluation_suite(
    State(s): State<AppState>,
    Path(p): Path<String>,
    Json(body): Json<Value>,
) -> Result<(StatusCode, Json<Value>)> {
    project(&p)?;
    Ok((
        StatusCode::CREATED,
        Json(s.create_evaluation_suite(body).await?),
    ))
}

pub async fn evaluations(
    State(s): State<AppState>,
    Path(run_id): Path<String>,
) -> Result<Json<Vec<Value>>> {
    s.run(&run_id).await?;
    Ok(Json(
        s.list("evaluation")
            .await?
            .into_iter()
            .filter(|item| item["source_run_id"] == run_id)
            .map(summary)
            .collect(),
    ))
}

pub async fn create_evaluation(
    State(s): State<AppState>,
    Path(run_id): Path<String>,
    headers: HeaderMap,
    Json(mut body): Json<Value>,
) -> Result<(StatusCode, Json<Value>)> {
    if let Some(key) = headers.get("Idempotency-Key").and_then(|v| v.to_str().ok()) {
        if !body.is_object() {
            return Err(AppError::bad("invalid_request", "重评配置须为对象"));
        }
        body["_idempotency_key"] = json!(key);
    }
    Ok((
        StatusCode::ACCEPTED,
        Json(s.start_reevaluation(&run_id, body).await?),
    ))
}

pub async fn evaluation(State(s): State<AppState>, Path(key): Path<String>) -> Result<Json<Value>> {
    Ok(Json(s.entity("evaluation", &key).await?))
}

pub async fn cancel_evaluation(
    State(s): State<AppState>,
    Path(key): Path<String>,
) -> Result<Json<Value>> {
    Ok(Json(s.cancel_evaluation(&key).await?))
}

fn copy_connector_options(body: &Value, value: &mut Value) -> Result<()> {
    for key in ["pools", "parameters", "limits"] {
        if let Some(option) = body.get(key) {
            value[key] = option.clone();
        }
    }
    crate::connectors::validate_connector_options(value)
}

pub async fn connector_capabilities(
    State(s): State<AppState>,
    Path(key): Path<String>,
) -> Result<Json<Value>> {
    Ok(Json(crate::connectors::connector_capabilities(
        &s.entity("connector", &key).await?,
    )))
}
pub async fn preview_session(
    State(s): State<AppState>,
    Path(p): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<Value>> {
    project(&p)?;
    Ok(Json(s.preview_task_session(&body).await?))
}
pub async fn task_contracts(
    State(s): State<AppState>,
    Path(p): Path<String>,
) -> Result<Json<Vec<Value>>> {
    project(&p)?;
    Ok(Json(s.list("task_contract").await?))
}
pub async fn create_task_contract(
    State(s): State<AppState>,
    Path(p): Path<String>,
    Json(body): Json<Value>,
) -> Result<(StatusCode, Json<Value>)> {
    project(&p)?;
    Ok((
        StatusCode::CREATED,
        Json(s.create_task_contract(body).await?),
    ))
}
pub async fn create_analysis(
    State(s): State<AppState>,
    Path(key): Path<String>,
    Json(mut body): Json<Value>,
) -> Result<(StatusCode, Json<Value>)> {
    if !body.is_object() {
        return Err(AppError::bad("invalid_body", "分析配置须为对象"));
    }
    body["dataset_snapshot_id"] = json!(key);
    Ok((StatusCode::CREATED, Json(s.analyze_dataset(body).await?)))
}
pub async fn dataset_analysis(
    State(s): State<AppState>,
    Path(key): Path<String>,
) -> Result<Json<Value>> {
    Ok(Json(s.entity("dataset_analysis", &key).await?))
}
pub async fn strategy_versions(
    State(s): State<AppState>,
    Path(p): Path<String>,
) -> Result<Json<Vec<Value>>> {
    project(&p)?;
    Ok(Json(s.list("strategy_version").await?))
}
pub async fn create_strategy_version(
    State(s): State<AppState>,
    Path(p): Path<String>,
    Json(body): Json<Value>,
) -> Result<(StatusCode, Json<Value>)> {
    project(&p)?;
    let mut strategy = crate::strategies::normalize(&body)?;
    strategy["id"] = json!(id());
    strategy["created_at"] = json!(now());
    s.put("strategy_version", &strategy).await?;
    Ok((StatusCode::CREATED, Json(strategy)))
}
pub async fn resume_session(
    State(s): State<AppState>,
    Path(key): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<Value>> {
    Ok(Json(session_view(
        s.resume_task_session(&key, &body).await?,
    )))
}

pub async fn connector_models(
    State(s): State<AppState>,
    Json(body): Json<Value>,
) -> Result<Json<Value>> {
    let mut input = body.clone();
    if let Some(key) = body["connector_id"].as_str() {
        let saved = s.entity("connector", key).await?;
        input.as_object_mut().unwrap().remove("connector_id");
        if body.get("api_key").is_none() {
            if saved["endpoint"] != body["endpoint"] {
                return Err(AppError::bad(
                    "credential_endpoint_changed",
                    "修改 API 地址后须重新填写密钥",
                ));
            }
            if let Some(secret) = s.model_key(&saved)? {
                input["api_key"] = json!(secret);
            }
        }
    }
    Ok(Json(s.chat_models(&input).await?))
}

pub async fn update_connector(
    State(s): State<AppState>,
    Path(key): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<Value>> {
    let old = s.entity("connector", &key).await?;
    let expected = required(&body, "expected_version_id")?;
    if old["version_id"] != expected {
        return Err(AppError::conflict(
            "connector_conflict",
            "配置已被修改，请重新打开后编辑",
        ));
    }
    if let Some(enabled) = body.get("enabled") {
        if !enabled.is_boolean()
            || body
                .as_object()
                .unwrap()
                .keys()
                .any(|key| !matches!(key.as_str(), "enabled" | "expected_version_id"))
        {
            return Err(AppError::bad(
                "invalid_model_availability",
                "模型启用状态无效",
            ));
        }
        let mut value = old.clone();
        value["enabled"] = enabled.clone();
        value["version_id"] = json!(id());
        let changed = sqlx::query("UPDATE entities SET body=? WHERE kind='connector' AND id=? AND json_extract(body,'$.version_id')=?")
            .bind(value.to_string()).bind(&key).bind(expected).execute(&s.db).await?;
        if changed.rows_affected() != 1 {
            return Err(AppError::conflict(
                "connector_conflict",
                "配置已被修改，请刷新列表",
            ));
        }
        return Ok(Json(value));
    }
    if old["type"] == "replay" || old["type"] != body["type"] {
        return Err(AppError::bad("connector_type", "不能修改连接器类型"));
    }
    if old["type"] == "openai_oauth" && old["account_id"] != body["account_id"] {
        return Err(AppError::bad(
            "oauth_account_changed",
            "请连接原账户后修改此模型配置",
        ));
    }
    let mut input = body.clone();
    if body.get("api_key").is_none() && old["secret_env"].is_string() {
        input["secret_env"] = old["secret_env"].clone();
    }
    if body.get("api_key").is_none()
        && old["secret_ref"].is_string()
        && old["endpoint"] != body["endpoint"]
    {
        return Err(AppError::bad(
            "credential_endpoint_changed",
            "修改 API 地址后须重新填写密钥",
        ));
    }
    let mut value = build_connector(&s, &input).await?;
    value["id"] = old["id"].clone();
    value["created_at"] = old["created_at"].clone();
    if let Some(group) = old.get("credential_group_id") {
        value["credential_group_id"] = if old["endpoint"] == value["endpoint"] {
            group.clone()
        } else {
            json!(id())
        };
    }
    if let Some(enabled) = old.get("enabled") {
        value["enabled"] = enabled.clone();
    }
    if body.get("api_key").is_none() && old["secret_ref"].is_string() {
        value["secret_ref"] = old["secret_ref"].clone();
    }
    let mut tx = s.db.begin_with("BEGIN IMMEDIATE").await?;
    let changed = sqlx::query("UPDATE entities SET body=? WHERE kind='connector' AND id=? AND json_extract(body,'$.version_id')=?")
        .bind(value.to_string()).bind(&key).bind(expected).execute(&mut *tx).await?;
    if changed.rows_affected() != 1 {
        return Err(AppError::conflict(
            "connector_conflict",
            "配置已被修改，请重新打开后编辑",
        ));
    }
    // Models imported together share a credential. Rotate their current versions
    // atomically; frozen run manifests continue to reference their original key.
    if body.get("api_key").is_some()
        && (old["secret_ref"].is_string() || old["credential_group_id"].is_string())
        && old["endpoint"] == value["endpoint"]
    {
        let siblings = sqlx::query_scalar::<_, String>("SELECT body FROM entities WHERE kind='connector' AND id<>? AND (json_extract(body,'$.secret_ref')=? OR json_extract(body,'$.credential_group_id')=?) AND json_extract(body,'$.endpoint')=?")
            .bind(&key).bind(old["secret_ref"].as_str()).bind(old["credential_group_id"].as_str()).bind(old["endpoint"].as_str())
            .fetch_all(&mut *tx).await?;
        for sibling in siblings {
            let mut sibling: Value = serde_json::from_str(&sibling).unwrap();
            sibling["secret_ref"] = value["secret_ref"].clone();
            sibling.as_object_mut().unwrap().remove("secret_env");
            sibling["version_id"] = json!(id());
            sqlx::query("UPDATE entities SET body=? WHERE kind='connector' AND id=?")
                .bind(sibling.to_string())
                .bind(sibling["id"].as_str())
                .execute(&mut *tx)
                .await?;
        }
    }
    tx.commit().await?;
    Ok(Json(value))
}
