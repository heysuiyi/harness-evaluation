//! Experiment identity and resource ownership. Historical JSON is never rewritten.
use crate::{AppError, AppState, Result, api, data_workspace, id, now};
use axum::{
    Json,
    extract::{Path, Query, State},
    http::HeaderMap,
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};
use sqlx::{Row, Sqlite, Transaction};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) async fn own(
    tx: &mut Transaction<'_, Sqlite>,
    group: &str,
    kind: &str,
    resource: &str,
) -> Result<()> {
    sqlx::query("INSERT INTO group_resources(kind,resource_id,group_id,access) VALUES(?,?,?,'owned') ON CONFLICT(kind,resource_id,group_id) DO NOTHING")
        .bind(kind).bind(resource).bind(group).execute(&mut **tx).await?;
    Ok(())
}

async fn insert_group(
    tx: &mut Transaction<'_, Sqlite>,
    group: &str,
    dataset: &Value,
    draft: Value,
    settings: Value,
) -> Result<()> {
    sqlx::query("INSERT INTO experiment_groups(id,name,dataset_id,created_at) VALUES(?,?,?,?)")
        .bind(group)
        .bind(dataset["name"].as_str().unwrap_or("实验组"))
        .bind(dataset["id"].as_str())
        .bind(now())
        .execute(&mut **tx)
        .await?;
    sqlx::query("INSERT INTO group_workspaces(group_id,draft,settings,updated_at) VALUES(?,?,?,?)")
        .bind(group)
        .bind(draft.to_string())
        .bind(settings.to_string())
        .bind(now())
        .execute(&mut **tx)
        .await?;
    own(tx, group, "dataset", dataset["id"].as_str().unwrap()).await
}

fn snapshot_id(value: &Value) -> Option<&str> {
    [
        "/snapshot_id",
        "/frozen_manifest/snapshot/id",
        "/manifest/snapshot/id",
        "/analysis/dataset_snapshot_id",
        "/baseline_versions/snapshot_id",
        "/dataset_snapshot_id",
    ]
    .iter()
    .find_map(|p| value.pointer(p).and_then(Value::as_str))
}

fn referenced_resources(value: &Value) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    for (kind, paths) in [
        (
            "prompt_version",
            vec![
                "/initial_prompt_version_id",
                "/original_version_id",
                "/prompt_version_id",
                "/candidate_version_id",
                "/incumbent_version_id",
                "/baseline_versions/prompt_version_id",
            ],
        ),
        ("prompt", vec!["/prompt_id"]),
        (
            "evaluation_suite",
            vec![
                "/evaluation_suite_id",
                "/frozen_manifest/evaluation_suite/id",
                "/manifest/evaluation_suite/id",
                "/baseline_versions/evaluation_suite/id",
                "/task_contract/evaluation_suite_id",
                "/suite/id",
            ],
        ),
        (
            "workflow_version",
            vec![
                "/workflow_version_id",
                "/frozen_manifest/workflow/id",
                "/manifest/workflow/id",
                "/baseline_versions/workflow_version_id",
            ],
        ),
    ] {
        for path in paths {
            if let Some(key) = value
                .pointer(path)
                .and_then(Value::as_str)
                .filter(|v| !v.is_empty())
            {
                out.push((kind, key.to_owned()));
            }
        }
    }
    for path in ["/manifest/prompts", "/frozen_manifest/prompts"] {
        if let Some(prompts) = value.pointer(path).and_then(Value::as_object) {
            for prompt in prompts.values() {
                if let Some(key) = prompt["id"].as_str() {
                    out.push(("prompt_version", key.into()));
                }
            }
        }
    }
    out
}

pub(crate) async fn migrate(s: &AppState) -> Result<()> {
    let exists: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='group_migrations'",
    )
    .fetch_one(&s.db)
    .await?;
    if exists > 0
        && sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM group_migrations WHERE id='experiment-groups-v1'",
        )
        .fetch_one(&s.db)
        .await?
            > 0
    {
        return Ok(());
    }
    // VACUUM INTO produces a consistent SQLite backup, including committed WAL data.
    let backup = s
        .data_dir
        .join(format!("before-experiment-groups-{}.sqlite3", id()));
    sqlx::query("VACUUM INTO ?")
        .bind(backup.to_string_lossy().as_ref())
        .execute(&s.db)
        .await?;
    let mut tx = s.db.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::raw_sql(include_str!("../migrations/0003_experiment_groups.sql"))
        .execute(&mut *tx)
        .await?;
    let rows = sqlx::query("SELECT kind,id,body FROM entities")
        .fetch_all(&mut *tx)
        .await?;
    let mut entities = BTreeMap::new();
    for row in rows {
        let value: Value = serde_json::from_str(row.get("body"))
            .map_err(|_| AppError::bad("corrupt_data", "迁移遇到无效记录"))?;
        entities.insert(
            (row.get::<String, _>("kind"), row.get::<String, _>("id")),
            value,
        );
    }
    let legacy = entities
        .get(&("workspace".into(), "local".into()))
        .cloned()
        .unwrap_or(json!({}));
    let mut datasets: Vec<Value> = entities
        .iter()
        .filter(|((kind, _), _)| kind == "dataset")
        .map(|(_, v)| v.clone())
        .collect();
    if legacy["draft"]["dataset_id"] == "local-ungrouped"
        && !datasets.iter().any(|v| v["id"] == "local-ungrouped")
    {
        let dataset = data_workspace::empty_ungrouped();
        data_workspace::put_entity(&mut tx, "dataset", &dataset).await?;
        datasets.push(dataset);
    }
    let mut dataset_groups = BTreeMap::new();
    let mut refs: BTreeMap<(String, String), BTreeSet<String>> = BTreeMap::new();
    for dataset in &datasets {
        let dataset_id = dataset["id"].as_str().unwrap();
        let group = format!("group-{dataset_id}");
        let selected = legacy["draft"]["dataset_id"] == dataset_id;
        let draft = if selected {
            legacy["draft"].clone()
        } else {
            json!({"dataset_id":dataset_id,"dataset_revision":dataset["revision"].as_u64().unwrap_or(0)})
        };
        let settings = if selected && legacy["settings"].is_object() {
            legacy["settings"].clone()
        } else {
            json!({})
        };
        insert_group(&mut tx, &group, dataset, draft.clone(), settings).await?;
        dataset_groups.insert(dataset_id.to_owned(), group.clone());
        for (kind, key) in referenced_resources(&draft) {
            refs.entry((kind.into(), key))
                .or_default()
                .insert(group.clone());
        }
    }
    let snapshot_groups: BTreeMap<String, String> = entities
        .iter()
        .filter_map(|((kind, key), value)| {
            if kind != "snapshot" {
                return None;
            }
            dataset_groups
                .get(value["dataset_id"].as_str()?)
                .map(|g| (key.clone(), g.clone()))
        })
        .collect();
    let mut histories: Vec<(String, String, Value)> = entities
        .iter()
        .filter(|((kind, _), _)| {
            ["session", "evaluation", "dataset_analysis"].contains(&kind.as_str())
        })
        .map(|((kind, key), v)| (kind.clone(), key.clone(), v.clone()))
        .collect();
    for row in sqlx::query("SELECT id,body FROM runs")
        .fetch_all(&mut *tx)
        .await?
    {
        histories.push((
            "run".into(),
            row.get("id"),
            serde_json::from_str(row.get("body"))
                .map_err(|_| AppError::bad("corrupt_data", "运行记录无法解析"))?,
        ));
    }
    let run_groups: BTreeMap<String,String> = histories.iter().filter(|(kind,_,_)|kind == "run").filter_map(|(_,key,value)| {
        snapshot_id(value).and_then(|snapshot|snapshot_groups.get(snapshot)).map(|group|(key.clone(),group.clone()))
    }).collect();
    let mut unresolved = Vec::new();
    for (kind, key, value) in histories {
        if let Some(group) = snapshot_id(&value).and_then(|key| snapshot_groups.get(key)).or_else(||value["source_run_id"].as_str().and_then(|key|run_groups.get(key))) {
            refs.entry((kind, key)).or_default().insert(group.clone());
            for (kind, key) in referenced_resources(&value) {
                refs.entry((kind.into(), key))
                    .or_default()
                    .insert(group.clone());
            }
        } else {
            unresolved.push(json!({"kind":kind,"id":key}));
        }
    }
    // A version belongs to its prompt; migrate all references before deciding ownership.
    let versions: Vec<_> = refs
        .iter()
        .filter(|((kind, _), _)| kind == "prompt_version" || kind == "workflow_version")
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    for ((kind, key), groups) in versions {
        let parent_kind = if kind == "prompt_version" {
            "prompt"
        } else {
            "workflow"
        };
        if let Some(parent) = entities
            .get(&(kind, key))
            .and_then(|v| v[format!("{parent_kind}_id")].as_str())
        {
            refs.entry((parent_kind.into(), parent.into()))
                .or_default()
                .extend(groups);
        }
    }
    for ((kind, key), groups) in &refs {
        if kind != "run" && !entities.contains_key(&(kind.clone(), key.clone())) {
            unresolved.push(json!({"kind":kind,"id":key}));
            continue;
        }
        if kind == "prompt_version" || kind == "workflow_version" {
            continue;
        }
        for group in groups {
            sqlx::query(
                "INSERT INTO group_resources(kind,resource_id,group_id,access) VALUES(?,?,?,?)",
            )
            .bind(kind)
            .bind(key)
            .bind(group)
            .bind(if groups.len() == 1 {
                "owned"
            } else {
                "historical"
            })
            .execute(&mut *tx)
            .await?;
        }
    }
    for ((kind, key), _) in &entities {
        if ["prompt", "evaluation_suite", "workflow"].contains(&kind.as_str())
            && !refs.contains_key(&(kind.clone(), key.clone()))
        {
            unresolved.push(json!({"kind":kind,"id":key}));
        }
    }
    let mut cleared_references = Vec::new();
    // The old project workspace could display a previous group's session. Keep the
    // original workspace intact, but never import a foreign pointer into a group.
    for (dataset, group) in &dataset_groups {
        if legacy["draft"]["dataset_id"] != dataset.as_str() {
            continue;
        }
        let mut draft = legacy["draft"].clone();
        if let Some(version) = draft["initial_prompt_version_id"]
            .as_str()
            .and_then(|key| entities.get(&("prompt_version".into(), key.into())))
        {
            if let Some(prompt) = version["prompt_id"].as_str() {
                if refs
                    .get(&("prompt".into(), prompt.into()))
                    .is_some_and(|groups| groups.len() > 1)
                {
                    draft["standards_confirmed"] = json!(false);
                }
            }
        }
        for field in ["snapshot_id", "session_id"] {
            if let Some(key) = draft[field].as_str().filter(|v| !v.is_empty()) {
                let matches = if field == "snapshot_id" {
                    snapshot_groups.get(key) == Some(group)
                } else {
                    refs.get(&("session".into(), key.into()))
                        .is_some_and(|groups| groups.contains(group))
                };
                if !matches {
                    cleared_references
                        .push(json!({"group_id":group,"field":field,"previous_id":key}));
                    draft[field] = json!("");
                    draft["standards_confirmed"] = json!(false);
                }
            }
        }
        sqlx::query("UPDATE group_workspaces SET draft=? WHERE group_id=?")
            .bind(draft.to_string())
            .bind(group)
            .execute(&mut *tx)
            .await?;
    }
    let report = json!({"groups":datasets.len(),"unassigned":unresolved,"cleared_draft_references":cleared_references,"backup":backup.file_name().unwrap().to_string_lossy(),"legacy_workspace_preserved":true});
    sqlx::query(
        "INSERT INTO group_migrations(id,report,created_at) VALUES('experiment-groups-v1',?,?)",
    )
    .bind(report.to_string())
    .bind(now())
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

impl AppState {
    pub(crate) async fn group(&self, key: &str) -> Result<Value> {
        let row = sqlx::query("SELECT * FROM experiment_groups WHERE id=?")
            .bind(key)
            .fetch_optional(&self.db)
            .await?
            .ok_or_else(AppError::missing)?;
        Ok(
            json!({"id":row.get::<String,_>("id"),"name":row.get::<String,_>("name"),"dataset_id":row.get::<String,_>("dataset_id"),"created_at":row.get::<String,_>("created_at")}),
        )
    }
    pub(crate) async fn resource_access(&self, group: &str, kind: &str, key: &str) -> Result<bool> {
        if kind == "evaluation_suite" && key == "rules-v1" {
            return Ok(true);
        }
        let mut kind = kind.to_owned();
        let mut key = key.to_owned();
        // Derive child ownership from the immutable parent, never from current UI state.
        for _ in 0..4 {
            if sqlx::query_scalar::<_,i64>("SELECT COUNT(*) FROM group_resources WHERE group_id=? AND kind=? AND resource_id=?")
                .bind(group).bind(&kind).bind(&key).fetch_one(&self.db).await? > 0 { return Ok(true); }
            if sqlx::query_scalar::<_, i64>(
                "SELECT COUNT(*) FROM group_resources WHERE kind=? AND resource_id=?",
            )
            .bind(&kind)
            .bind(&key)
            .fetch_one(&self.db)
            .await?
                > 0
            {
                return Ok(false);
            }
            let value = if kind == "run" {
                self.run(&key).await
            } else {
                self.entity(&kind, &key).await
            };
            let value = match value {
                Ok(v) => v,
                Err(e) if e.0 == axum::http::StatusCode::NOT_FOUND => return Ok(false),
                Err(e) => return Err(e),
            };
            let parent = match kind.as_str() {
                "snapshot" => value["dataset_id"].as_str().map(|v| ("dataset", v)),
                "prompt_version" => value["prompt_id"].as_str().map(|v| ("prompt", v)),
                "workflow_version" => value["workflow_id"].as_str().map(|v| ("workflow", v)),
                "evaluation" => value["source_run_id"].as_str().map(|v| ("run",v)),
                "session" | "run" | "dataset_analysis" => {
                    snapshot_id(&value).map(|v| ("snapshot", v))
                }
                _ => None,
            };
            let Some((parent_kind, parent_id)) = parent else {
                return Ok(false);
            };
            kind = parent_kind.into();
            key = parent_id.into();
        }
        Ok(false)
    }
    pub(crate) async fn require_resource(&self, group: &str, kind: &str, key: &str) -> Result<()> {
        if !self.resource_access(group, kind, key).await? {
            return Err(AppError::bad(
                "group_resource_mismatch",
                format!("{kind} 不属于当前实验组"),
            ));
        }
        Ok(())
    }
    pub(crate) async fn require_owned(&self, group: &str, kind: &str, key: &str) -> Result<()> {
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM group_resources WHERE group_id=? AND kind=? AND resource_id=? AND access='owned'")
            .bind(group).bind(kind).bind(key).fetch_one(&self.db).await?;
        if count == 0 {
            return Err(AppError::bad(
                "historical_resource_readonly",
                "历史共享资源只读，请先复制到当前实验组",
            ));
        }
        Ok(())
    }
    pub(crate) async fn guard_resource_write(
        &self,
        kind: &str,
        key: &str,
        body: &Value,
    ) -> Result<()> {
        let assigned: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM group_resources WHERE kind=? AND resource_id=?",
        )
        .bind(kind)
        .bind(key)
        .fetch_one(&self.db)
        .await?;
        if assigned == 0 {
            return Ok(());
        } // Legacy unassigned resources remain accessible.
        let group = body["experiment_group_id"]
            .as_str()
            .ok_or_else(|| AppError::bad("group_required", "修改组内资源必须指定实验组"))?;
        self.require_owned(group, kind, key).await
    }
    pub(crate) async fn put_group_resource(
        &self,
        kind: &str,
        value: &Value,
        body: &Value,
    ) -> Result<()> {
        let Some(group) = body.get("experiment_group_id") else {
            return self.put(kind, value).await;
        };
        let group = group
            .as_str()
            .ok_or_else(|| AppError::bad("invalid_group", "实验组 ID 须为字符串"))?;
        self.group(group).await?;
        let mut tx = self.db.begin_with("BEGIN IMMEDIATE").await?;
        data_workspace::put_entity(&mut tx, kind, value).await?;
        own(&mut tx, group, kind, value["id"].as_str().unwrap()).await?;
        tx.commit().await?;
        Ok(())
    }
    pub(crate) async fn validate_group_request(&self, body: &Value) -> Result<()> {
        if let Some(group) = body.get("experiment_group_id") {
            let group = group
                .as_str()
                .ok_or_else(|| AppError::bad("invalid_group", "实验组 ID 须为字符串"))?;
            self.group(group).await?;
            for (field, kind) in [
                ("snapshot_id", "snapshot"),
                ("initial_prompt_version_id", "prompt_version"),
                ("prompt_version_id", "prompt_version"),
                ("workflow_version_id", "workflow_version"),
                ("evaluation_suite_id", "evaluation_suite"),
                ("baseline_run_id", "run"),
                ("candidate_version_id", "prompt_version"),
                ("task_contract_id", "task_contract"),
                ("strategy_version_id", "strategy_version"),
            ] {
                if let Some(key) = body[field].as_str().filter(|v| !v.is_empty()) {
                    self.require_resource(group, kind, key).await?;
                }
            }
        }
        Ok(())
    }
}

pub async fn list(State(s): State<AppState>) -> Result<Json<Vec<Value>>> {
    let keys: Vec<String> =
        sqlx::query_scalar("SELECT id FROM experiment_groups ORDER BY created_at,id")
            .fetch_all(&s.db)
            .await?;
    let mut groups = Vec::new();
    for key in keys {
        groups.push(s.group(&key).await?);
    }
    Ok(Json(groups))
}
pub async fn migration_report(State(s): State<AppState>) -> Result<Json<Value>> {
    let report: String =
        sqlx::query_scalar("SELECT report FROM group_migrations WHERE id='experiment-groups-v1'")
            .fetch_one(&s.db)
            .await?;
    Ok(Json(serde_json::from_str(&report).map_err(|_| {
        AppError::bad("corrupt_data", "迁移报告无法解析")
    })?))
}
pub async fn create(State(s): State<AppState>, Json(body): Json<Value>) -> Result<Json<Value>> {
    let name = body["name"]
        .as_str()
        .map(str::trim)
        .filter(|v| !v.is_empty() && v.chars().count() <= 200)
        .ok_or_else(|| AppError::bad("invalid_name", "名称须为 1–200 字符"))?;
    let dataset = json!({"id":id(),"name":name,"revision":0,"samples":[],"sample_count":0,"created_at":now()});
    let group = id();
    let mut tx = s.db.begin_with("BEGIN IMMEDIATE").await?;
    data_workspace::put_entity(&mut tx, "dataset", &dataset).await?;
    insert_group(
        &mut tx,
        &group,
        &dataset,
        json!({"dataset_id":dataset["id"],"dataset_revision":0}),
        json!({}),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(s.group(&group).await?))
}
pub async fn workspace(
    State(s): State<AppState>,
    Path(group): Path<String>,
) -> Result<Json<Value>> {
    let row = sqlx::query("SELECT * FROM group_workspaces WHERE group_id=?")
        .bind(&group)
        .fetch_optional(&s.db)
        .await?
        .ok_or_else(AppError::missing)?;
    Ok(Json(
        json!({"id":group,"revision":row.get::<i64,_>("revision"),"draft":serde_json::from_str::<Value>(row.get("draft")).map_err(|_|AppError::bad("corrupt_data","草稿无法解析"))?,"settings":serde_json::from_str::<Value>(row.get("settings")).map_err(|_|AppError::bad("corrupt_data","设置无法解析"))?}),
    ))
}
pub async fn save_workspace(
    State(s): State<AppState>,
    Path(group): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<Value>> {
    let expected = body["expected_revision"]
        .as_u64()
        .filter(|v| *v < i64::MAX as u64)
        .ok_or_else(|| AppError::bad("expected_revision", "缺少有效版本号"))?;
    let definition = s.group(&group).await?;
    for field in ["draft", "settings"] {
        if !body[field].is_object() || body[field].to_string().len() > 256_000 {
            return Err(AppError::bad(
                "workspace_object",
                "草稿与设置须为不超过 256 KB 的对象",
            ));
        }
        data_workspace::validate_workspace_value(&body[field], 0)?;
    }
    let draft = &body["draft"];
    if draft["dataset_id"] != definition["dataset_id"] {
        return Err(AppError::bad(
            "group_dataset_mismatch",
            "实验组的数据集不可通过草稿更换",
        ));
    }
    for (field, kind) in [
        ("snapshot_id", "snapshot"),
        ("initial_prompt_version_id", "prompt_version"),
        ("evaluation_suite_id", "evaluation_suite"),
        ("session_id", "session"),
    ] {
        match draft.get(field) {
            None | Some(Value::Null) => {}
            Some(Value::String(key)) if key.is_empty() => {}
            Some(Value::String(key)) => s.require_resource(&group, kind, key).await?,
            _ => {
                return Err(AppError::bad(
                    "invalid_reference",
                    format!("{field} 须为资源 ID"),
                ));
            }
        }
    }
    let result=sqlx::query("UPDATE group_workspaces SET revision=revision+1,draft=?,settings=?,updated_at=? WHERE group_id=? AND revision=? RETURNING revision")
        .bind(draft.to_string()).bind(body["settings"].to_string()).bind(now()).bind(&group).bind(expected as i64).fetch_optional(&s.db).await?;
    let row = result
        .ok_or_else(|| AppError::conflict("revision_conflict", "实验组草稿已更新，请重新载入"))?;
    Ok(Json(
        json!({"id":group,"revision":row.get::<i64,_>("revision"),"draft":draft,"settings":body["settings"]}),
    ))
}
pub async fn resources(
    State(s): State<AppState>,
    Path((group, collection)): Path<(String, String)>,
) -> Result<Json<Vec<Value>>> {
    s.group(&group).await?;
    let kind = collection_kind(&collection)?;
    let source = match kind {
        "run" => api::runs(State(s.clone()), Path("local".into())).await?.0,
        "workflow" => {
            api::workflows(State(s.clone()), Path("local".into()))
                .await?
                .0
        }
        _ => s.list(kind).await?,
    };
    let mut values = Vec::new();
    for value in source {
        let key = value["id"].as_str().unwrap();
        if s.resource_access(&group, kind, key).await? {
            let mut value = match kind {
                "prompt" => api::prompt_detail(&s, key).await?,
                "session" => api::session_view(value),
                _ => value,
            };
            if kind == "prompt" {
                value["group_access"] = json!(if s
                    .require_owned(&group, kind, value["id"].as_str().unwrap())
                    .await
                    .is_ok()
                {
                    "owned"
                } else {
                    "historical"
                });
            }
            values.push(value);
        }
    }
    Ok(Json(values))
}

fn collection_kind(collection: &str) -> Result<&'static str> {
    Ok(match collection {
        "prompts" => "prompt",
        "evaluation-suites" => "evaluation_suite",
        "optimization-sessions" => "session",
        "datasets" => "dataset",
        "runs" => "run",
        "workflows" => "workflow",
        _ => return Err(AppError::missing()),
    })
}
pub async fn create_resource(
    State(s): State<AppState>,
    Path((group, collection)): Path<(String, String)>,
    headers: HeaderMap,
    Json(mut body): Json<Value>,
) -> Result<Json<Value>> {
    s.group(&group).await?;
    if !body.is_object() {
        return Err(AppError::bad("invalid_body", "请求须为对象"));
    }
    body["experiment_group_id"] = json!(group);
    s.validate_group_request(&body).await?;
    let value = match collection.as_str() {
        "prompts" => {
            if let Some(source) = body["source_version_id"].as_str() {
                s.require_resource(&group, "prompt_version", source).await?;
                let version = s.entity("prompt_version", source).await?;
                body["content"] = version["content"].clone();
                body["change_reason"] = json!("复制历史版本到实验组");
                for field in ["blocks", "examples"] {
                    if let Some(value) = version.get(field) {
                        body[field] = value.clone();
                    }
                }
            }
            s.create_prompt(&body).await?
        }
        "evaluation-suites" => s.create_evaluation_suite(body).await?,
        "optimization-sessions" => {
            if let Some(key) = body["initial_prompt_version_id"].as_str() {
                let version = s.entity("prompt_version", key).await?;
                s.require_owned(&group, "prompt", version["prompt_id"].as_str().unwrap())
                    .await?;
            }
            if let Some(key) = body["baseline_run_id"].as_str() {
                let run = s.run(key).await?;
                let version = s
                    .entity(
                        "prompt_version",
                        run["prompt_version_id"]
                            .as_str()
                            .ok_or_else(AppError::missing)?,
                    )
                    .await?;
                s.require_owned(&group, "prompt", version["prompt_id"].as_str().unwrap())
                    .await?;
            }
            api::session_view(
                s.new_session(
                    body,
                    headers.get("Idempotency-Key").and_then(|v| v.to_str().ok()),
                )
                .await?,
            )
        }
        "runs" => {
            api::create_run(State(s), Path("local".into()), headers, Json(body))
                .await?
                .1
                .0
        }
        "workflows" => {
            api::create_workflow(State(s), Path("local".into()), Json(body))
                .await?
                .1
                .0
        }
        _ => return Err(AppError::missing()),
    };
    Ok(Json(value))
}
pub async fn preview(
    State(s): State<AppState>,
    Path(group): Path<String>,
    Json(mut body): Json<Value>,
) -> Result<Json<Value>> {
    if !body.is_object() {
        return Err(AppError::bad("invalid_body", "请求须为对象"));
    }
    body["experiment_group_id"] = json!(group);
    Ok(Json(s.preview_task_session(&body).await?))
}
pub async fn detail(
    State(s): State<AppState>,
    Path((group, collection, key)): Path<(String, String, String)>,
) -> Result<Json<Value>> {
    s.group(&group).await?;
    s.require_resource(&group, collection_kind(&collection)?, &key)
        .await?;
    match collection.as_str() {
        "datasets" => api::dataset(State(s), Path(key)).await,
        "optimization-sessions" => api::session(State(s), Path(key)).await,
        "runs" => api::run(State(s), Path(key)).await,
        _ => Err(AppError::missing()),
    }
}
pub async fn action(
    State(s): State<AppState>,
    Path((group, collection, key, action)): Path<(String, String, String, String)>,
    Json(mut body): Json<Value>,
) -> Result<Json<Value>> {
    s.group(&group).await?;
    let kind = collection_kind(&collection)?;
    s.require_resource(&group, kind, &key).await?;
    if !body.is_object() {
        return Err(AppError::bad("invalid_body", "请求须为对象"));
    }
    body["experiment_group_id"] = json!(group);
    match (collection.as_str(), action.as_str()) {
        ("datasets", "imports") => {
            data_workspace::append_inputs(State(s), Path(key), Json(body)).await
        }
        ("datasets", "references") => {
            data_workspace::pair_references(State(s), Path(key), Json(body)).await
        }
        ("datasets", "prepare") => Ok(data_workspace::prepare(State(s), Path(key), Json(body))
            .await?
            .1),
        ("datasets", "snapshots") => Ok(api::snapshot(State(s), Path(key)).await?.1),
        ("prompts", "versions") => {
            s.require_owned(&group, kind, &key).await?;
            Ok(api::prompt_version(State(s), Path(key), Json(body))
                .await?
                .1)
        }
        ("prompts", "activations") => {
            s.require_owned(&group, kind, &key).await?;
            api::activate(State(s), Path(key), Json(body)).await
        }
        ("optimization-sessions", "cancel") => api::cancel_session(State(s), Path(key)).await,
        ("optimization-sessions", "resume") => {
            api::resume_session(State(s), Path(key), Json(body)).await
        }
        ("runs", "cancel") => api::cancel_run(State(s), Path(key)).await,
        ("workflows", "versions") => {
            s.require_owned(&group, kind, &key).await?;
            Ok(api::workflow_version(State(s), Path(key), Json(body))
                .await?
                .1)
        }
        _ => Err(AppError::missing()),
    }
}


pub async fn read_action(State(s): State<AppState>, Path((group,collection,key,action)): Path<(String,String,String,String)>, Query(query): Query<api::Cursor>, headers: HeaderMap) -> Result<Response> {
    s.group(&group).await?;
    s.require_resource(&group,collection_kind(&collection)?,&key).await?;
    match (collection.as_str(),action.as_str()) {
        ("runs","report")=>api::report(State(s),Path(key)).await,
        ("runs","events")=>Ok(api::events(State(s),Path(key),Query(query),headers).await?.into_response()),
        _=>Err(AppError::missing()),
    }
}
