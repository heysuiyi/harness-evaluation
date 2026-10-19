use crate::{AppError, AppState, Result, evaluation, hash, id, now, text, validation};
use serde_json::{Value, json};
use sqlx::Row;
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

pub fn terminal(status: &str) -> bool {
    ["completed", "failed", "cancelled"].contains(&status)
}

impl AppState {
    pub async fn new_run(
        &self,
        body: Value,
        key: Option<&str>,
        frozen: Option<Value>,
    ) -> Result<Value> {
        let request_hash = hash(&body);
        if let Some(key) = key {
            if key.len() > 200 || key.is_empty() {
                return Err(AppError::bad(
                    "invalid_idempotency_key",
                    "幂等键须为 1–200 字节",
                ));
            }
            if let Some(row) =
                sqlx::query("SELECT body,request_hash FROM runs WHERE idempotency_key=?")
                    .bind(key)
                    .fetch_optional(&self.db)
                    .await?
            {
                if row.get::<String, _>("request_hash") != request_hash {
                    return Err(AppError::conflict(
                        "idempotency_conflict",
                        "相同幂等键对应不同请求",
                    ));
                }
                return Ok(serde_json::from_str(row.get("body")).unwrap());
            }
        }
        let field = |k: &str| {
            body[k]
                .as_str()
                .ok_or_else(|| AppError::bad("missing_field", format!("缺少 {k}")))
        };
        let snapshot = self.entity("snapshot", field("snapshot_id")?).await?;
        let workflow = self
            .entity("workflow_version", field("workflow_version_id")?)
            .await?;
        let has_agents = workflow["nodes"]
            .as_array()
            .is_some_and(|nodes| nodes.iter().any(|n| n["type"] == "agent"));
        let selected = if has_agents {
            self.entity("prompt_version", field("prompt_version_id")?)
                .await?
        } else {
            Value::Null
        };
        let connector = if has_agents {
            self.entity("connector", field("connector_id")?).await?
        } else {
            self.entity("connector", "replay").await?
        };
        let suite = self
            .evaluation_suite(body["evaluation_suite_id"].as_str().unwrap_or("rules-v1"))
            .await?;
        let order = validation::workflow(
            &workflow["nodes"],
            &workflow["edges"],
            workflow["output_node"].as_str().unwrap_or(""),
        )?;
        let mut prompts = serde_json::Map::new();
        for node in workflow["nodes"].as_array().unwrap() {
            if node["type"] == "agent" {
                if let Some(prompt_id) = node["prompt_id"].as_str() {
                    let version = if selected["prompt_id"] == prompt_id {
                        selected.clone()
                    } else {
                        let p = self.entity("prompt", prompt_id).await?;
                        self.entity("prompt_version", p["current_version_id"].as_str().unwrap())
                            .await?
                    };
                    prompts.insert(node["id"].as_str().unwrap().to_owned(), version);
                } else {
                    prompts.insert(node["id"].as_str().unwrap().to_owned(), selected.clone());
                }
            }
        }
        let mut manifest=frozen.unwrap_or_else(||json!({"schema_version":1,"snapshot":snapshot,"workflow":workflow,"connector":connector,"prompts":prompts,"evaluation_suite":suite,"execution_order":order,"engine_version":env!("CARGO_PKG_VERSION"),"created_at":now()}));
        // Candidate validation supplies the entire frozen baseline manifest, then replaces only its target prompt.
        if body["kind"] == "candidate" {
            for (_, version) in manifest["prompts"].as_object_mut().unwrap() {
                if version["prompt_id"] == selected["prompt_id"] {
                    *version = selected.clone();
                }
            }
        }
        if manifest.get("execution_samples").is_none() {
            manifest["execution_samples"] = manifest["snapshot"]["samples"].clone();
        }
        if manifest["evaluation_suite"]["schema_version"] == 2
            && manifest["evaluation_suite"]["applicability"].is_null()
        {
            manifest["evaluation_suite"] = evaluation::freeze_applicability(
                &manifest["evaluation_suite"],
                manifest["execution_samples"].as_array().unwrap(),
            )?;
        }
        let samples = manifest["execution_samples"].as_array().unwrap();
        for sample in samples {
            for node in manifest["workflow"]["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|node| node["type"] == "agent" && node["input_from"].as_str().is_none())
            {
                if let Some(version) = manifest["prompts"].get(node["id"].as_str().unwrap()) {
                    crate::task_optimization::render_task_prompt(
                        version,
                        &sample["input"],
                        sample,
                        &manifest["task_contract"],
                    )?;
                }
            }
        }
        let frozen_connector = manifest["connector"].clone();
        if has_agents {
            if crate::connectors::is_model_connector(&frozen_connector) {
                self.validate_connector_role(&frozen_connector, "target")?;
            }
            self.check_connector_account(&frozen_connector).await?;
        }
        if evaluation::uses_judge(&manifest["evaluation_suite"]) {
            self.validate_connector_role(
                &manifest["evaluation_suite"]["judge"]["connector"],
                "judge",
            )?;
            self.check_connector_account(&manifest["evaluation_suite"]["judge"]["connector"])
                .await?;
        }
        if matches!(
            frozen_connector["type"].as_str(),
            Some("private_http" | "chat_completions")
        ) {
            if let Some(env) = frozen_connector["secret_env"].as_str() {
                if std::env::var(env).ok().is_none_or(|s| s.is_empty()) {
                    return Err(AppError::bad(
                        "missing_secret",
                        "连接器所引用的后端环境变量未配置",
                    ));
                }
            }
        }
        for node in manifest["workflow"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|n| n["type"] == "http")
        {
            if let Some(env) = node["secret_env"].as_str() {
                if std::env::var(env).ok().is_none_or(|s| s.is_empty()) {
                    return Err(AppError::bad(
                        "missing_secret",
                        "请求所引用的后端环境变量未配置",
                    ));
                }
            }
        }
        let sample_results:Vec<_>=samples.iter().map(|sample|json!({"sample_id":sample["id"],"split":sample["split"],"group_key":sample["group_key"],"metadata":sample["metadata"],"status":"pending","input":sample["input"],"target":sample["target"],"output":null,"score":null,"nodes":[],"metrics":[],"error":null,"repeat_block_id":manifest["observation_plan"]["repeat_block_id"].as_str().unwrap_or("legacy"),"generation_repeat_id":manifest["observation_plan"]["generation_repeat_id"].as_u64().unwrap_or(0)})).collect();
        let mut run = json!({"id":id(),"kind":body["kind"].as_str().unwrap_or("evaluation"),"status":"queued","snapshot_id":body["snapshot_id"],"workflow_version_id":body["workflow_version_id"],"prompt_version_id":body["prompt_version_id"],"connector_id":body["connector_id"],"total":sample_results.len(),"processed":0,"succeeded":0,"failed":0,"score":null,"cost":null,"created_at":now(),"finished_at":null,"revision":0,"event_cursor":0,"samples":sample_results,"metrics":[],"manifest":manifest,"error":null});
        run["evaluation_suite_id"] = run["manifest"]["evaluation_suite"]["id"].clone();
        run["sample_scope"] = run["manifest"]
            .get("sample_scope")
            .cloned()
            .unwrap_or_else(|| json!("all"));
        let uses_judge = evaluation::uses_judge(&run["manifest"]["evaluation_suite"]);
        let uses_http = run["manifest"]["workflow"]["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["type"] == "http");
        run["cost_state"] = json!(if frozen_connector["type"] == "replay"
            && !uses_judge
            && !uses_http
        {
            "not_applicable"
        } else {
            "unknown"
        });
        run["optimization_session_id"] = body
            .get("optimization_session_id")
            .cloned()
            .unwrap_or(Value::Null);
        let mut tx = self.db.begin_with("BEGIN IMMEDIATE").await?;
        if let Some(key) = key {
            if let Some(row) =
                sqlx::query("SELECT body,request_hash FROM runs WHERE idempotency_key=?")
                    .bind(key)
                    .fetch_optional(&mut *tx)
                    .await?
            {
                if row.get::<String, _>("request_hash") != request_hash {
                    return Err(AppError::conflict(
                        "idempotency_conflict",
                        "相同幂等键对应不同请求",
                    ));
                }
                return Ok(serde_json::from_str(row.get("body")).unwrap());
            }
        }
        if let Some(session_id) = body["optimization_session_id"].as_str() {
            let owner_json = sqlx::query_scalar::<_, String>(
                "SELECT body FROM entities WHERE kind='session' AND id=?",
            )
            .bind(session_id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(AppError::missing)?;
            let mut owner: Value = serde_json::from_str(&owner_json).unwrap();
            if owner["mode"] != "automatic" || owner["status"] != "running" {
                return Err(AppError::conflict(
                    "owner_cancelled",
                    "优化会话已终止，未创建新运行",
                ));
            }
            if !owner["run_ids"].is_array() {
                owner["run_ids"] = json!([]);
            }
            owner["run_ids"]
                .as_array_mut()
                .unwrap()
                .push(run["id"].clone());
            sqlx::query("UPDATE entities SET body=json_set(body,'$.run_ids',json(?)) WHERE kind='session' AND id=?")
                .bind(owner["run_ids"].to_string()).bind(session_id).execute(&mut *tx).await?;
        }
        sqlx::query("INSERT INTO runs(id,status,body,request_hash,idempotency_key,created_at) VALUES(?,'queued',?,?,?,?)").bind(run["id"].as_str()).bind(run.to_string()).bind(request_hash).bind(key).bind(now()).execute(&mut *tx).await?;
        tx.commit().await?;
        self.save_run_event(&mut run, "run_created", json!({}))
            .await?;
        self.spawn_run(run["id"].as_str().unwrap().to_owned());
        Ok(run)
    }

    fn spawn_run(&self, key: String) {
        let state = self.clone();
        tokio::spawn(async move {
            if let Err(error) = state.execute_run(&key).await {
                tracing::error!(run_id=%key,error=%error,"run execution failed");
                if let Ok(mut run) = state.run(&key).await {
                    run["status"] = json!("failed");
                    run["error"] = json!(error.1);
                    run["finished_at"] = json!(now());
                    let _ = state
                        .save_run_event(&mut run, "run_failed", json!({}))
                        .await;
                    let _ = state.finish_sessions(&key).await;
                }
            }
        });
    }

    pub async fn request_cancel(&self, key: &str) -> Result<Value> {
        let mut tx = self.db.begin_with("BEGIN IMMEDIATE").await?;
        let row = sqlx::query("SELECT body FROM runs WHERE id=?")
            .bind(key)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(AppError::missing)?;
        let mut run: Value = serde_json::from_str(row.get("body")).unwrap();
        if terminal(run["status"].as_str().unwrap_or("")) || run["status"] == "cancelling" {
            return Ok(run);
        }
        run["status"] = json!("cancelling");
        run["revision"] = json!(run["revision"].as_u64().unwrap_or(0) + 1);
        let payload = json!({"run_id":key,"revision":run["revision"],"status":"cancelling","processed":run["processed"],"total":run["total"],"succeeded":run["succeeded"],"failed":run["failed"]});
        let cursor = sqlx::query(
            "INSERT INTO events(run_id,type,payload,created_at) VALUES(?,'cancel_requested',?,?)",
        )
        .bind(key)
        .bind(payload.to_string())
        .bind(now())
        .execute(&mut *tx)
        .await?
        .last_insert_rowid();
        run["event_cursor"] = json!(cursor);
        sqlx::query("UPDATE runs SET cancel_requested=1,status='cancelling',body=? WHERE id=?")
            .bind(run.to_string())
            .bind(key)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        self.wake.notify_waiters();
        Ok(run)
    }
    pub(crate) async fn cancelled(&self, key: &str) -> Result<bool> {
        let row = sqlx::query("SELECT r.cancel_requested,json_extract(r.body,'$.optimization_session_id') AS parent_id,json_extract(s.body,'$.status') AS parent_status FROM runs r LEFT JOIN entities s ON s.kind='session' AND s.id=json_extract(r.body,'$.optimization_session_id') WHERE r.id=?")
            .bind(key).fetch_one(&self.db).await?;
        Ok(row.get::<i64, _>("cancel_requested") != 0
            || (row.get::<Option<String>, _>("parent_id").is_some()
                && row.get::<Option<String>, _>("parent_status").as_deref() != Some("running")))
    }

    pub async fn recover(&self) -> Result<()> {
        self.recover_control_calls().await?;
        self.recover_evaluations().await?;
        // A process can stop after the session's cancellation commits but before its
        // children receive cancellation. Reconcile those flags before any worker resumes.
        for session in self
            .list("session")
            .await?
            .into_iter()
            .filter(|s| s["status"] == "cancelled")
        {
            let mut child_ids: Vec<String> = session["run_ids"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect();
            if let Some(child) = session["candidate_run_id"].as_str() {
                child_ids.push(child.to_owned());
            }
            if let Some(child) = session["final_test_run_id"].as_str() {
                child_ids.push(child.to_owned());
            }
            child_ids.sort();
            child_ids.dedup();
            for child in child_ids {
                self.request_cancel(&child).await?;
            }
        }
        for mut session in self.list("session").await?.into_iter().filter(|s| {
            s["mode"] != "automatic"
                && s["candidate_run_id"].is_null()
                && ["validating", "cancelled"].contains(&s["status"].as_str().unwrap_or(""))
        }) {
            let lookup = format!("session:{}", session["id"].as_str().unwrap());
            let existing =
                sqlx::query_scalar::<_, String>("SELECT id FROM runs WHERE idempotency_key=?")
                    .bind(lookup)
                    .fetch_optional(&self.db)
                    .await?;
            if let Some(run_id) = existing {
                session["candidate_run_id"] = json!(run_id);
                if session["status"] == "cancelled" {
                    self.request_cancel(&run_id).await?;
                }
            } else {
                session["status"] = json!("failed");
                session["decision"] = json!("unavailable");
                session["decision_reason"] =
                    json!("session_interrupted: 会话创建时服务中断，未发起新调用");
                session["calls_reserved"] = json!(0);
            }
            self.put("session", &session).await?;
        }
        let rows=sqlx::query("SELECT id,body FROM runs WHERE status NOT IN ('completed','failed','cancelled') ORDER BY created_at").fetch_all(&self.db).await?;
        for row in rows {
            let key: String = row.get("id");
            let mut run: Value = serde_json::from_str(row.get("body")).unwrap();
            let attempts = sqlx::query("SELECT id,status,node_id FROM attempts WHERE run_id=?")
                .bind(&key)
                .fetch_all(&self.db)
                .await?;
            let accepted: Vec<String> = run["samples"]
                .as_array()
                .unwrap()
                .iter()
                .flat_map(|s| s["nodes"].as_array().unwrap())
                .flat_map(|n| n["attempts"].as_array().unwrap())
                .filter_map(|a| a["id"].as_str().map(str::to_owned))
                .collect();
            let workflow_nodes = run["manifest"]["workflow"]["nodes"].as_array();
            let external_nodes: Vec<&str> = workflow_nodes
                .into_iter()
                .flatten()
                .filter(|n| {
                    n["type"] == "http"
                        || (n["type"] == "agent"
                            && crate::connectors::is_model_connector(&run["manifest"]["connector"]))
                })
                .filter_map(|n| n["id"].as_str())
                .collect();
            // An incomplete historical manifest cannot establish that replay is safe.
            let uncertain = workflow_nodes.is_none()
                || attempts.iter().any(|a| {
                    external_nodes.contains(&a.get::<String, _>("node_id").as_str())
                        && (a.get::<String, _>("status") == "running"
                            || !accepted.contains(&a.get::<String, _>("id")))
                });
            if uncertain {
                sqlx::query("UPDATE attempts SET status='outcome_unknown',body=json_set(body,'$.status','outcome_unknown','$.error','outcome_unknown') WHERE run_id=? AND status='running'").bind(&key).execute(&self.db).await?;
                run["status"] = json!("failed");
                run["error"] = json!("outcome_unknown: 服务重启时外部请求仍在途，未重新发送");
                run["finished_at"] = json!(now());
                for sample in run["samples"].as_array_mut().unwrap() {
                    if sample["status"] != "succeeded" && sample["status"] != "failed" {
                        sample["status"] = json!("failed");
                        sample["error"] = json!("outcome_unknown");
                        sample["score"] = json!(0);
                    }
                }
                run["processed"] = run["total"].clone();
                run["failed"] =
                    json!(run["total"].as_u64().unwrap() - run["succeeded"].as_u64().unwrap());
                self.attach_attempts(&mut run).await?;
                self.save_run_event(&mut run, "run_recovered_unknown", json!({}))
                    .await?;
                self.finish_sessions(&key).await?;
            } else {
                if run["manifest"]["connector"]["type"] == "replay" {
                    sqlx::query("UPDATE attempts SET status='interrupted',body=json_set(body,'$.status','interrupted') WHERE run_id=? AND status='running'").bind(&key).execute(&self.db).await?;
                }
                self.spawn_run(key);
            }
        }
        let completed =
            sqlx::query("SELECT id FROM runs WHERE status IN ('completed','failed','cancelled')")
                .fetch_all(&self.db)
                .await?;
        for row in completed {
            self.finish_sessions(&row.get::<String, _>("id")).await?;
        }
        self.recover_optimizations().await?;
        Ok(())
    }

    async fn attach_attempts(&self, run: &mut Value) -> Result<()> {
        let rows = sqlx::query(
            "SELECT body,sample_id,node_id FROM attempts WHERE run_id=? ORDER BY attempt_no",
        )
        .bind(run["id"].as_str())
        .fetch_all(&self.db)
        .await?;
        for row in rows {
            let sample_id: String = row.get("sample_id");
            let node_id: String = row.get("node_id");
            let attempt: Value = serde_json::from_str(row.get("body")).unwrap();
            if let Some(sample) = run["samples"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|s| s["sample_id"] == sample_id)
            {
                let nodes = sample["nodes"].as_array_mut().unwrap();
                if let Some(node) = nodes.iter_mut().find(|n| n["node_id"] == node_id) {
                    let attempts = node["attempts"].as_array_mut().unwrap();
                    if !attempts.iter().any(|a| a["id"] == attempt["id"]) {
                        attempts.push(attempt);
                    }
                } else {
                    nodes.push(json!({"node_id":node_id,"status":"failed","output":null,"error":"outcome_unknown","duration_ms":0,"attempts":[attempt]}));
                }
            }
        }
        Ok(())
    }

    async fn execute_run(&self, key: &str) -> Result<()> {
        let mut run = self.run(key).await?;
        if terminal(run["status"].as_str().unwrap_or("")) {
            return Ok(());
        }
        let manifest = run["manifest"].clone();
        let workflow = &manifest["workflow"];
        let connector = &manifest["connector"];
        run["status"] = json!("running");
        self.save_run_event(&mut run, "run_started", json!({}))
            .await?;
        for index in 0..run["samples"].as_array().unwrap().len() {
            if self.cancelled(key).await? {
                break;
            }
            if ["succeeded", "failed"]
                .contains(&run["samples"][index]["status"].as_str().unwrap_or(""))
            {
                continue;
            }
            let source = &manifest["execution_samples"][index];
            let sample_id = source["id"].as_str().unwrap();
            run["samples"][index]["status"] = json!("running");
            self.save_run_event(&mut run, "sample_started", json!({}))
                .await?;
            let mut outputs = HashMap::<String, Value>::new();
            let mut states = HashMap::<String, String>::new();
            for existing in run["samples"][index]["nodes"].as_array().unwrap() {
                if ["succeeded", "failed", "skipped"]
                    .contains(&existing["status"].as_str().unwrap_or(""))
                {
                    outputs.insert(
                        existing["node_id"].as_str().unwrap().to_owned(),
                        existing["output"].clone(),
                    );
                    states.insert(
                        existing["node_id"].as_str().unwrap().to_owned(),
                        existing["status"].as_str().unwrap().to_owned(),
                    );
                }
            }
            for node_id in manifest["execution_order"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(Value::as_str)
            {
                if states.contains_key(node_id) {
                    continue;
                }
                if self.cancelled(key).await? {
                    break;
                }
                let node = workflow["nodes"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|n| n["id"] == node_id)
                    .unwrap();
                let dependencies: Vec<_> = workflow["edges"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|e| e[1] == node_id)
                    .filter_map(|e| e[0].as_str())
                    .collect();
                let failed_upstream = dependencies
                    .iter()
                    .any(|d| states.get(*d).is_none_or(|s| s != "succeeded"));
                let mut result = json!({"node_id":node_id,"status":"pending","output":null,"error":null,"duration_ms":0,"attempts":[]});
                if failed_upstream {
                    result["status"] = json!("skipped");
                    result["error"] = json!("required_upstream_failed");
                } else {
                    let input = if let Some(from) = node["input_from"].as_str() {
                        let value = outputs.get(from).cloned().unwrap_or(Value::Null);
                        if node["type"] == "http" || node["operation"] == "rhai" {
                            value
                        } else {
                            json!({"article":value})
                        }
                    } else {
                        source["input"].clone()
                    };
                    let ancestors = crate::workflow_http::ancestors(workflow, node_id);
                    let upstream: HashMap<String, Value> = outputs
                        .iter()
                        .filter(|(id, _)| ancestors.contains(*id))
                        .map(|(id, value)| (id.clone(), value.clone()))
                        .collect();
                    let context =
                        crate::workflow_http::context(input.clone(), &source["input"], &upstream);
                    let max_attempts = node["max_attempts"].as_u64().unwrap_or(1);
                    for retry in 0..max_attempts {
                        if self.cancelled(key).await? {
                            result["status"] = json!("cancelled");
                            break;
                        }
                        let number=sqlx::query_scalar::<_,i64>("SELECT COALESCE(MAX(attempt_no),0)+1 FROM attempts WHERE run_id=? AND sample_id=? AND node_id=?").bind(key).bind(sample_id).bind(node_id).fetch_one(&self.db).await?;
                        let attempt_id = id();
                        let attempt_key = format!("{key}:{sample_id}:{node_id}:{number}");
                        let prompt = match manifest["prompts"]
                            .get(node_id)
                            .map(|p| {
                                crate::task_optimization::render_task_prompt(
                                    p,
                                    &input,
                                    source,
                                    &manifest["task_contract"],
                                )
                            })
                            .transpose()
                        {
                            Ok(prompt) => prompt,
                            Err(error) => {
                                result["status"] = json!("failed");
                                result["error"] =
                                    json!(format!("prompt_render: {}: {}", error.1, error.2));
                                break;
                            }
                        };
                        let effective_prompt_hash = hash(&json!(prompt));
                        let execution_config_hash =
                            manifest["observation_plan"]["execution_config_hash"]
                                .as_str()
                                .map(str::to_owned)
                                .unwrap_or_else(|| {
                                    hash(&json!([connector, node, manifest["engine_version"]]))
                                });
                        let observation_id = hash(
                            &json!({"session":run["optimization_session_id"].as_str().unwrap_or(key),
                            "candidate_version":manifest["prompts"][node_id]["id"],"sample_id":sample_id,"split":source["split"],
                            "repeat_block_id":manifest["observation_plan"]["repeat_block_id"].as_str().unwrap_or("legacy"),
                            "generation_repeat_id":manifest["observation_plan"]["generation_repeat_id"].as_u64().unwrap_or(0),
                            "execution_config_hash":execution_config_hash,"effective_prompt_hash":effective_prompt_hash,"node_id":node_id}),
                        );
                        result["generation_observation_id"] = json!(observation_id);
                        result["effective_prompt_hash"] = json!(effective_prompt_hash);
                        let request = json!({"run_id":key,"sample_id":sample_id,"node_id":node_id,"attempt_id":attempt_id,"input":input,"prompt":prompt,"operation":node["operation"],"idempotency_key":attempt_key,"context":context});
                        let mut attempt = json!({"id":attempt_id,"attempt_no":number,"idempotency_key":attempt_key,"status":"running","started_at":now(),"finished_at":null,"input":input,"duration_ms":0,"usage":null,"cost":null,"error":null,"artifacts":[]});
                        attempt["generation_observation_id"] = json!(observation_id);
                        attempt["effective_prompt"] = json!(prompt);
                        attempt["effective_prompt_hash"] = json!(effective_prompt_hash);
                        attempt["execution_config_hash"] = json!(execution_config_hash);
                        attempt["repeat_block_id"] = json!(
                            manifest["observation_plan"]["repeat_block_id"]
                                .as_str()
                                .unwrap_or("legacy")
                        );
                        attempt["generation_repeat_id"] = json!(
                            manifest["observation_plan"]["generation_repeat_id"]
                                .as_u64()
                                .unwrap_or(0)
                        );
                        sqlx::query("INSERT INTO attempts(id,run_id,sample_id,node_id,attempt_no,status,body) VALUES(?,?,?,?,?,'running',?)").bind(&attempt_id).bind(key).bind(sample_id).bind(node_id).bind(number).bind(attempt.to_string()).execute(&self.db).await?;
                        let clock = Instant::now();
                        let outcome = self.call(node, connector, &request).await;
                        let duration = clock.elapsed().as_millis() as u64;
                        attempt["duration_ms"] = json!(duration);
                        attempt["finished_at"] = json!(now());
                        let (output, raw, error, retryable) = outcome;
                        attempt["returned_model"] = raw
                            .pointer("/response/model")
                            .or(raw.get("model"))
                            .cloned()
                            .unwrap_or(Value::Null);
                        attempt["usage"] = raw
                            .get("usage")
                            .filter(|v| v.is_object())
                            .cloned()
                            .unwrap_or(Value::Null);
                        attempt["status"] = json!(if error.is_none() {
                            "succeeded"
                        } else {
                            "failed"
                        });
                        attempt["error"] = json!(error);
                        let execution_type = if node["type"] == "http" {
                            json!("http_request")
                        } else if node["operation"] == "rhai" {
                            json!("rhai")
                        } else {
                            connector["type"].clone()
                        };
                        let artifact = json!({"id":id(),"raw_response":raw,"standardized_output":output,"hash":hash(&json!([raw,output])),"kind":"node_response","provenance":{"run_id":key,"sample_id":sample_id,"node_id":node_id,"attempt_id":attempt_id,"connector_type":execution_type}});
                        let artifact_path = self
                            .data_dir
                            .join("artifacts")
                            .join(format!("{attempt_id}.json"));
                        tokio::fs::write(artifact_path, serde_json::to_vec(&artifact).unwrap())
                            .await
                            .map_err(|_| AppError::bad("artifact_write", "节点产物写入失败"))?;
                        attempt["artifacts"] = json!([artifact]);
                        sqlx::query(
                            "UPDATE attempts SET status=?,body=? WHERE id=? AND status='running'",
                        )
                        .bind(attempt["status"].as_str())
                        .bind(attempt.to_string())
                        .bind(&attempt_id)
                        .execute(&self.db)
                        .await?;
                        result["attempts"].as_array_mut().unwrap().push(attempt);
                        result["duration_ms"] =
                            json!(result["duration_ms"].as_u64().unwrap_or(0) + duration);
                        result["output"] = output;
                        result["error"] = json!(error);
                        result["status"] = json!(if error.is_none() {
                            "succeeded"
                        } else {
                            "failed"
                        });
                        if error.is_none() || !retryable || retry + 1 >= max_attempts {
                            break;
                        }
                        tokio::time::sleep(Duration::from_millis(100 * (retry + 1))).await;
                    }
                }
                states.insert(
                    node_id.to_owned(),
                    result["status"].as_str().unwrap_or("failed").to_owned(),
                );
                outputs.insert(node_id.to_owned(), result["output"].clone());
                let nodes = run["samples"][index]["nodes"].as_array_mut().unwrap();
                nodes.retain(|n| n["node_id"] != node_id);
                nodes.push(result);
                self.save_run_event(&mut run, "node_finished", json!({}))
                    .await?;
            }
            if self.cancelled(key).await? {
                break;
            }
            let success = states.len() == workflow["nodes"].as_array().unwrap().len()
                && states.values().all(|s| s == "succeeded");
            let output = outputs
                .get(workflow["output_node"].as_str().unwrap())
                .cloned()
                .unwrap_or(Value::Null);
            let mut assessment_source = source.clone();
            if let Some(requirements) = manifest["dataset_analyses"]
                [source["split"].as_str().unwrap_or("")]["requirements"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|item| item["sample_id"] == source["id"])
            {
                assessment_source["requirements"] = requirements["items"].clone();
            }
            let execution_error = run["samples"][index]["nodes"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|node| node["error"].as_str())
                .collect::<Vec<_>>()
                .join("; ");
            assessment_source["execution_status"] =
                json!(if success { "succeeded" } else { "failed" });
            assessment_source["execution_error"] = if success {
                Value::Null
            } else {
                json!(execution_error)
            };
            if let Some(output_node) = run["samples"][index]["nodes"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|node| node["node_id"] == workflow["output_node"])
            {
                for field in ["generation_observation_id", "effective_prompt_hash"] {
                    assessment_source[field] = output_node[field].clone();
                }
            }
            assessment_source["repeat_block_id"] = run["samples"][index]["repeat_block_id"].clone();
            assessment_source["generation_repeat_id"] =
                run["samples"][index]["generation_repeat_id"].clone();
            let assessment = match self
                .evaluate_sample(
                    "run",
                    key,
                    &assessment_source,
                    &output,
                    success,
                    &manifest["evaluation_suite"],
                )
                .await
            {
                Ok(value) => value,
                Err(_) if self.cancelled(key).await? => break,
                Err(error) => return Err(error),
            };
            if self.cancelled(key).await? {
                break;
            }
            let sample = &mut run["samples"][index];
            sample["output"] = output;
            sample["status"] = json!(if success { "succeeded" } else { "failed" });
            for field in [
                "metrics",
                "score",
                "evidence",
                "evaluation_error",
                "hard_gates_passed",
            ] {
                sample[field] = assessment[field].clone();
            }
            for field in [
                "execution_status",
                "execution_error",
                "generation_observation_id",
                "effective_prompt_hash",
            ] {
                sample[field] = assessment_source[field].clone();
            }
            sample["error"] = if success {
                Value::Null
            } else {
                assessment_source["execution_error"].clone()
            };
            run["processed"] = json!(run["processed"].as_u64().unwrap_or(0) + 1);
            let counter = if success { "succeeded" } else { "failed" };
            run[counter] = json!(run[counter].as_u64().unwrap_or(0) + 1);
            self.save_run_event(&mut run, "sample_finished", json!({}))
                .await?;
        }
        if self.cancelled(key).await? {
            run["status"] = json!("cancelled");
            for sample in run["samples"].as_array_mut().unwrap() {
                if !["succeeded", "failed"].contains(&sample["status"].as_str().unwrap_or("")) {
                    sample["status"] = json!("cancelled");
                    sample["error"] = json!("user_cancelled");
                    for node in workflow["nodes"].as_array().unwrap() {
                        if !sample["nodes"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .any(|n| n["node_id"] == node["id"])
                        {
                            sample["nodes"].as_array_mut().unwrap().push(json!({"node_id":node["id"],"status":"cancelled","output":null,"error":"user_cancelled","duration_ms":0,"attempts":[]}));
                        }
                    }
                }
            }
        } else {
            run["status"] = json!("evaluating");
            self.save_run_event(&mut run, "evaluation_started", json!({}))
                .await?;
            evaluation::aggregate(&mut run);
            run["status"] = json!("completed");
        }
        run["finished_at"] = json!(now());
        self.save_run_event(&mut run, "run_finished", json!({}))
            .await?;
        self.finish_sessions(key).await?;
        Ok(())
    }

    async fn call(
        &self,
        node: &Value,
        connector: &Value,
        request: &Value,
    ) -> (Value, Value, Option<String>, bool) {
        if node["type"] == "http" {
            return self
                .execute_http(node, &request["context"], request["run_id"].as_str())
                .await;
        }
        if node["type"] == "script" && node["operation"] == "rhai" {
            if let Some(run_id) = request["run_id"].as_str() {
                if self.cancelled(run_id).await.unwrap_or(true) {
                    return (
                        Value::Null,
                        json!({}),
                        Some("owner_cancelled".into()),
                        false,
                    );
                }
            }
            return crate::script_runtime::execute(node, &request["context"]).await;
        }
        let article = text(&request["input"]["article"]);
        let operation = node["operation"].as_str().unwrap_or("summary");
        if node["type"] == "script" {
            let output = match operation {
                "clean_text" => json!(article.split_whitespace().collect::<Vec<_>>().join(" ")),
                "validate" => {
                    if article.trim().is_empty() {
                        return (
                            Value::Null,
                            json!({"valid":false}),
                            Some("invalid_output: empty text".into()),
                            false,
                        );
                    } else {
                        json!(article)
                    }
                }
                _ => Value::Null,
            };
            return (
                output.clone(),
                json!({"processor":operation,"output":output}),
                None,
                false,
            );
        }
        if connector["type"] == "replay" {
            let cleaned = article.trim();
            let output = if operation == "outline" {
                cleaned
                    .split(['。', '！', '？', '\n'])
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .take(4)
                    .enumerate()
                    .map(|(i, s)| format!("{}. {}", i + 1, s.chars().take(60).collect::<String>()))
                    .collect::<Vec<_>>()
                    .join("\n")
            } else {
                cleaned.chars().take(200).collect()
            };
            return (
                json!(output),
                json!({"connector":"replay","processor_version":"replay-v1","output":output,"model_called":false}),
                None,
                false,
            );
        }
        self.invoke_model(connector, request).await
    }
}
