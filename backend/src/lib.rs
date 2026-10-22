#![recursion_limit = "256"]
mod api;
mod connectors;
mod credentials;
mod data_workspace;
mod document_import;
mod evaluation;
mod experiment_groups;
#[cfg(test)]
mod experiment_groups_tests;
mod oauth;
mod openai;
mod optimization;
mod prompts;
mod runner;
mod request_records;
pub mod script_runtime;
mod strategies;
mod task_data;
mod task_optimization;
mod validation;
mod workflow_http;

use axum::{
    Json, Router,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use chrono::Utc;
use fs2::FileExt;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use sqlx::{
    Row, SqlitePool,
    sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions},
};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tower_http::{
    services::{ServeDir, ServeFile},
    trace::TraceLayer,
};

#[derive(Clone)]
pub struct AppState {
    pub db: SqlitePool,
    pub data_dir: Arc<PathBuf>,
    pub client: reqwest::Client,
    pub wake: Arc<tokio::sync::Notify>,
    pub(crate) oauth: Arc<oauth::OAuthManager>,
    pub(crate) model_limits: connectors::ModelLimits,
    _lock: Arc<std::fs::File>,
}

#[derive(Debug)]
pub struct AppError(pub StatusCode, pub String, pub String);
impl std::fmt::Display for AppError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.1, self.2)
    }
}
impl std::error::Error for AppError {}
impl AppError {
    pub fn bad(code: &str, message: impl Into<String>) -> Self {
        Self(
            StatusCode::UNPROCESSABLE_ENTITY,
            code.into(),
            message.into(),
        )
    }
    pub fn missing() -> Self {
        Self(
            StatusCode::NOT_FOUND,
            "not_found".into(),
            "资源不存在".into(),
        )
    }
    pub fn conflict(code: &str, message: &str) -> Self {
        Self(StatusCode::CONFLICT, code.into(), message.into())
    }
}
impl From<sqlx::Error> for AppError {
    fn from(e: sqlx::Error) -> Self {
        tracing::error!(error = %e, "database operation failed");
        Self(
            StatusCode::INTERNAL_SERVER_ERROR,
            "storage_error".into(),
            "持久化操作失败".into(),
        )
    }
}
impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"error":{"code":self.1,"message":self.2,"field_errors":{},"request_id":id()}}))).into_response()
    }
}
pub type Result<T> = std::result::Result<T, AppError>;
pub fn now() -> String {
    Utc::now().to_rfc3339()
}
pub fn id() -> String {
    uuid::Uuid::new_v4().to_string()
}
pub fn hash(v: &Value) -> String {
    format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(v).unwrap_or_default())
    )
}
pub fn text(v: &Value) -> String {
    v.as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| v.to_string())
}

impl AppState {
    pub async fn open(data_dir: &Path) -> Result<Self> {
        tokio::fs::create_dir_all(data_dir.join("artifacts"))
            .await
            .map_err(|_| AppError::bad("storage_path", "无法创建数据目录"))?;
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(data_dir.join("server.lock"))
            .map_err(|_| AppError::bad("storage_path", "无法打开进程锁"))?;
        lock.try_lock_exclusive()
            .map_err(|_| AppError::conflict("instance_running", "数据目录已被另一服务进程使用"))?;
        let options = SqliteConnectOptions::new()
            .filename(data_dir.join("harness.sqlite3"))
            .create_if_missing(true)
            .journal_mode(SqliteJournalMode::Wal)
            .foreign_keys(true)
            .busy_timeout(Duration::from_secs(10));
        let db = SqlitePoolOptions::new()
            .max_connections(5)
            .connect_with(options)
            .await?;
        sqlx::raw_sql(include_str!("../migrations/0001_initial.sql"))
            .execute(&db)
            .await?;
        sqlx::raw_sql(include_str!("../migrations/0002_control_calls.sql"))
            .execute(&db)
            .await?;
        let state = Self {
            db,
            data_dir: Arc::new(data_dir.to_owned()),
            client: reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .unwrap(),
            wake: Arc::new(tokio::sync::Notify::new()),
            oauth: oauth::OAuthManager::new(data_dir)?,
            model_limits: Default::default(),
            _lock: Arc::new(lock),
        };
        state.seed().await?;
        match state.entity("evaluation_suite", "rules-v1").await {
            Ok(_) => {}
            Err(error) if error.0 == StatusCode::NOT_FOUND => {
                state
                    .put("evaluation_suite", &evaluation::default_suite())
                    .await?
            }
            Err(error) => return Err(error),
        }
        experiment_groups::migrate(&state).await?;
        Ok(state)
    }
    pub async fn entity(&self, kind: &str, entity_id: &str) -> Result<Value> {
        let row = sqlx::query("SELECT body FROM entities WHERE id=? AND kind=?")
            .bind(entity_id)
            .bind(kind)
            .fetch_optional(&self.db)
            .await?
            .ok_or_else(AppError::missing)?;
        serde_json::from_str(row.get::<&str, _>("body"))
            .map_err(|_| AppError::bad("corrupt_data", "数据内容无法解析"))
    }
    pub async fn list(&self, kind: &str) -> Result<Vec<Value>> {
        let rows =
            sqlx::query("SELECT body FROM entities WHERE kind=? ORDER BY created_at DESC,id")
                .bind(kind)
                .fetch_all(&self.db)
                .await?;
        Ok(rows
            .iter()
            .filter_map(|r| serde_json::from_str(r.get::<&str, _>("body")).ok())
            .collect())
    }
    pub async fn put(&self, kind: &str, value: &Value) -> Result<()> {
        sqlx::query("INSERT INTO entities(id,kind,body,created_at) VALUES(?,?,?,?) ON CONFLICT(kind,id) DO UPDATE SET body=excluded.body")
            .bind(value["id"].as_str().unwrap()).bind(kind).bind(value.to_string()).bind(value["created_at"].as_str().unwrap_or(&now())).execute(&self.db).await?;
        Ok(())
    }
    pub async fn run(&self, run_id: &str) -> Result<Value> {
        let row = sqlx::query("SELECT body FROM runs WHERE id=?")
            .bind(run_id)
            .fetch_optional(&self.db)
            .await?
            .ok_or_else(AppError::missing)?;
        Ok(serde_json::from_str(row.get("body")).unwrap())
    }
    pub async fn save_run_event(
        &self,
        run: &mut Value,
        event_type: &str,
        _payload: Value,
    ) -> Result<()> {
        run["updated_at"] = json!(now());
        let mut tx = self.db.begin_with("BEGIN IMMEDIATE").await?;
        let current=sqlx::query("SELECT cancel_requested,json_extract(body,'$.revision') AS revision FROM runs WHERE id=?").bind(run["id"].as_str()).fetch_one(&mut *tx).await?;
        run["revision"] = json!(current.get::<i64, _>("revision") + 1);
        if current.get::<i64, _>("cancel_requested") != 0 {
            if run["status"] == "completed" {
                run["status"] = json!("cancelled");
            } else if !runner::terminal(run["status"].as_str().unwrap_or("")) {
                run["status"] = json!("cancelling");
            }
        }
        let event_payload = json!({"run_id":run["id"],"revision":run["revision"],"status":run["status"],"processed":run["processed"],"total":run["total"],"succeeded":run["succeeded"],"failed":run["failed"],"type":event_type,"created_at":now()});
        let event_id =
            sqlx::query("INSERT INTO events(run_id,type,payload,created_at) VALUES(?,?,?,?)")
                .bind(run["id"].as_str())
                .bind(event_type)
                .bind(event_payload.to_string())
                .bind(now())
                .execute(&mut *tx)
                .await?
                .last_insert_rowid();
        run["event_cursor"] = json!(event_id);
        sqlx::query("UPDATE runs SET body=?,status=? WHERE id=?")
            .bind(run.to_string())
            .bind(run["status"].as_str())
            .bind(run["id"].as_str())
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        self.wake.notify_waiters();
        Ok(())
    }
    async fn seed(&self) -> Result<()> {
        if !self.list("project").await?.is_empty() {
            return Ok(());
        }
        self.put(
            "project",
            &json!({"id":"local","name":"Local","created_at":now()}),
        )
        .await?;
        self.put("connector", &json!({"id":"replay","name":"Replay","type":"replay","version_id":"replay-v1","accepts_prompt":false,"cost_state":"not_applicable","created_at":now()})).await?;
        let content = "根据文章生成简明摘要。\n{{article}}";
        let version = json!({"id":"prompt-v1","number":1,"prompt_id":"summary","parent_id":null,"content":content,"variables":["article"],"hash":hash(&json!(content)),"origin":"manual","change_reason":"初始版本","created_at":now()});
        self.put("prompt_version", &version).await?;
        self.put("prompt", &json!({"id":"summary","name":"摘要","current_version_id":"prompt-v1","created_at":now()})).await?;
        let nodes = json!([{"id":"clean","type":"script","operation":"clean_text"},{"id":"generate","type":"agent","operation":"summary","prompt_id":"summary","input_from":"clean"}]);
        let edges = json!([["clean", "generate"]]);
        let workflow = json!({"id":"workflow-v1","number":1,"workflow_id":"summary","nodes":nodes,"edges":edges,"output_node":"generate","hash":hash(&json!([nodes,edges])),"created_at":now()});
        self.put("workflow_version", &workflow).await?;
        self.put(
            "workflow",
            &json!({"id":"summary","name":"清洗 → 摘要","created_at":now()}),
        )
        .await?;
        Ok(())
    }
}

pub fn router(state: AppState, static_dir: &Path) -> Router {
    let api_routes = Router::new()
        .route(
            "/experiment-group-migration",
            get(experiment_groups::migration_report),
        )
        .route("/experiment-groups/{group}/requests", get(request_records::list))
        .route("/experiment-groups/{group}/requests/{key}", get(request_records::detail))
        .route(
            "/experiment-groups",
            get(experiment_groups::list).post(experiment_groups::create),
        )
        .route(
            "/experiment-groups/{group}/workspace",
            get(experiment_groups::workspace).post(experiment_groups::save_workspace),
        )
        .route(
            "/experiment-groups/{group}/{collection}",
            get(experiment_groups::resources).post(experiment_groups::create_resource),
        )
        .route(
            "/experiment-groups/{group}/{collection}/{key}",
            get(experiment_groups::detail),
        )
        .route(
            "/experiment-groups/{group}/{collection}/{key}/{action}",
            get(experiment_groups::read_action).post(experiment_groups::action),
        )
        .route(
            "/experiment-groups/{group}/optimization-sessions/preview",
            post(experiment_groups::preview),
        )
        .route("/health", get(api::health))
        .route("/openai/oauth", get(api::oauth_status))
        .route("/openai/oauth/login", post(api::oauth_login))
        .route("/openai/oauth/login/{id}/cancel", post(api::oauth_cancel))
        .route("/openai/oauth/logout", post(api::oauth_logout))
        .route("/openai/models", get(api::oauth_models))
        .route("/connectors/models", post(api::connector_models))
        .route("/connectors/{id}", post(api::update_connector))
        .route("/projects", get(api::projects))
        .route("/projects/{project}/overview", get(api::overview))
        .route(
            "/projects/{project}/workspace",
            get(data_workspace::workspace).post(data_workspace::save_workspace),
        )
        .route(
            "/projects/{project}/datasets",
            get(api::datasets).post(api::create_dataset),
        )
        .route(
            "/projects/{project}/dataset-imports",
            post(api::import_dataset),
        )
        .route("/datasets/{id}", get(api::dataset))
        .route("/datasets/{id}/snapshots", post(api::snapshot))
        .route("/datasets/{id}/move", post(data_workspace::move_item))
        .route(
            "/datasets/{id}/imports",
            post(data_workspace::append_inputs),
        )
        .route(
            "/datasets/{id}/references",
            post(data_workspace::pair_references),
        )
        .route("/datasets/{id}/prepare", post(data_workspace::prepare))
        .route(
            "/projects/{project}/prompts",
            get(api::prompts).post(api::create_prompt),
        )
        .route("/prompts/{id}/versions", post(api::prompt_version))
        .route("/prompts/{id}/activations", post(api::activate))
        .route(
            "/projects/{project}/workflows",
            get(api::workflows).post(api::create_workflow),
        )
        .route(
            "/projects/{project}/http-requests/test",
            post(api::test_http_request),
        )
        .route(
            "/projects/{project}/evaluation-suites",
            get(api::evaluation_suites).post(api::create_evaluation_suite),
        )
        .route("/workflows/{id}/versions", post(api::workflow_version))
        .route(
            "/projects/{project}/connectors",
            get(api::connectors).post(api::connector),
        )
        .route(
            "/projects/{project}/runs",
            get(api::runs).post(api::create_run),
        )
        .route("/runs/{id}", get(api::run))
        .route("/runs/{id}/cancel", post(api::cancel_run))
        .route("/runs/{id}/events", get(api::events))
        .route("/runs/{id}/report", get(api::report))
        .route(
            "/runs/{id}/evaluations",
            get(api::evaluations).post(api::create_evaluation),
        )
        .route("/evaluations/{id}", get(api::evaluation))
        .route("/evaluations/{id}/cancel", post(api::cancel_evaluation))
        .route(
            "/projects/{project}/optimization-sessions",
            get(api::sessions).post(api::create_session),
        )
        .route("/optimization-sessions/{id}", get(api::session))
        .route(
            "/projects/{project}/optimization-sessions/preview",
            post(api::preview_session),
        )
        .route(
            "/projects/{project}/task-contracts",
            get(api::task_contracts).post(api::create_task_contract),
        )
        .route(
            "/projects/{project}/strategy-versions",
            get(api::strategy_versions).post(api::create_strategy_version),
        )
        .route("/snapshots/{id}/analyses", post(api::create_analysis))
        .route("/dataset-analyses/{id}", get(api::dataset_analysis))
        .route(
            "/connectors/{id}/capabilities",
            get(api::connector_capabilities),
        )
        .route(
            "/optimization-sessions/{id}/resume",
            post(api::resume_session),
        )
        .route(
            "/optimization-sessions/{id}/cancel",
            post(api::cancel_session),
        )
        .fallback(|| async { AppError::missing() });
    Router::new()
        .nest("/api/v1", api_routes)
        .route("/api", axum::routing::any(|| async { AppError::missing() }))
        .route(
            "/api/{*path}",
            axum::routing::any(|| async { AppError::missing() }),
        )
        .fallback_service(
            ServeDir::new(static_dir).fallback(ServeFile::new(static_dir.join("index.html"))),
        )
        .layer(axum::extract::DefaultBodyLimit::max(10 * 1024 * 1024))
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}
