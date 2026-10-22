use axum::{Json, Router, routing::post};
use harness_evaluation::{AppState, hash, now};
use serde_json::{Value, json};
use sqlx::Row;
use std::{
    collections::BTreeSet,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::Notify;

struct Fixture {
    _dir: tempfile::TempDir,
    state: AppState,
    requests: Arc<Mutex<Vec<Value>>>,
    body: Value,
    server: tokio::task::JoinHandle<()>,
    entered: Arc<Notify>,
    release: Arc<Notify>,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.server.abort();
    }
}

impl Fixture {
    async fn new(structured: bool, seed: bool, few_shot: bool, pause_proposal: bool) -> Self {
        let requests = Arc::new(Mutex::new(Vec::new()));
        let entered = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        let (captured, signal, unblock) = (requests.clone(), entered.clone(), release.clone());
        let app=Router::new().route("/model",post(move |Json(body):Json<Value>| {
            let (captured,signal,unblock)=(captured.clone(),signal.clone(),unblock.clone());
            async move {
                captured.lock().unwrap().push(body.clone());
                let output=match body["operation"].as_str().unwrap_or("") {
                    "initialize_prompt"=>json!({"content":"baseline {{input}}","change_reason":"fixture initialization"}),
                    "propose_prompt"=>{
                        if pause_proposal {signal.notify_one();unblock.notified().await;}
                        if few_shot {json!({"candidates":[{"content":body["input"]["current_prompt"]["content"],"change_reason":"fixture example selection","example_ids":["o1"]}]})}
                        else {json!({"candidates":[{"content":"improved {{input}}","change_reason":"fixture repair"}]})}
                    }
                    "generate"=>{
                        let prompt=body["prompt"].as_str().unwrap_or("");
                        let good=prompt.contains("improved") || (few_shot && prompt.contains("PRIVATE_REF_o1"));
                        let answer=if good {format!("PRIVATE_REF_{}",body["sample_id"].as_str().unwrap())}else{"wrong".into()};
                        if structured {json!({"answer":answer})}else{json!(answer)}
                    }
                    "judge"=>{
                        if body["input"]["candidate_output"]=="PRIVATE_REF_v1" {
                            tokio::time::sleep(Duration::from_millis(300)).await;
                        }
                        json!({"metrics":[{"id":"quality","score":if body["input"]["candidate_output"]=="wrong" {0}else{1},"reason":"fixture","evidence":["fixture output"]}]})
                    }
                    other=>panic!("unexpected fixture operation {other}"),
                };
                Json(json!({"output":output,"model":"fixture-model"}))
            }
        }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}/model", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let dir = tempfile::tempdir().unwrap();
        let state = AppState::open(dir.path()).await.unwrap();
        state.put("connector",&json!({"id":"model","type":"private_http","endpoint":endpoint,"response_path":"output","timeout_ms":10000,"accepts_prompt":true,"pools":["target","optimizer"],"created_at":now()})).await.unwrap();
        let mut samples = Vec::new();
        for (sample, split, group) in [
            ("o1", "optimization", "same-group"),
            ("o1b", "optimization", "same-group"),
            ("o2", "optimization", "o2"),
            ("v1", "validation", "v1"),
            ("v2", "validation", "v2"),
            ("t1", "test", "t1"),
            ("t2", "test", "t2"),
        ] {
            let marker = match split {
                "validation" => "VALIDATION_INPUT_SECRET",
                "test" => "TEST_INPUT_SECRET",
                _ => "OPTIMIZATION_INPUT",
            };
            let text = format!("{marker}_{sample}");
            let input = if structured {
                json!({"payload":{"article":text,"count":7},"enabled":true})
            } else {
                json!({"article":text})
            };
            samples.push(json!({"id":sample,"split":split,"group_key":group,"input":input,"target":{"answer":format!("PRIVATE_REF_{sample}")},"metadata":{"slice":"fixture"}}));
        }
        state.put("snapshot",&json!({"id":"snapshot","dataset_id":"dataset","samples":samples,"hash":hash(&json!(samples)),"created_at":now()})).await.unwrap();
        let suite=state.create_evaluation_suite(json!({"schema_version":2,"name":"exact fixture","metrics":[{"id":"answer","kind":"exact_match","weight":1.0,"output_pointer":if structured {"/answer"}else{""},"reference_pointer":"/answer"}]})).await.unwrap();
        let mut body = json!({"mode":"automatic","snapshot_id":"snapshot","objective":"提取答案","evaluation_suite_id":suite["id"],"target_connector_id":"model","optimizer_connector_id":"model","max_rounds":1,"patience":1,"max_calls":200,"min_improvement":1.0,"validation_repeats":2,"test_repeats":2,"strategy":{"mode":"fixed","operators":[if few_shot {"few_shot"}else{"local_repair"}],"max_candidates":1}});
        if structured {
            body["output_schema"] = json!({"type":"object","required":["answer"],"properties":{"answer":{"type":"string"}},"additionalProperties":false});
        }
        if seed {
            state.put("prompt",&json!({"id":"seed","name":"seed","current_version_id":"seed-v1","created_at":now()})).await.unwrap();
            state.put("prompt_version",&json!({"id":"seed-v1","prompt_id":"seed","number":1,"content":"baseline {{input}}","variables":["input"],"parent_id":null,"created_at":now()})).await.unwrap();
            body["initial_prompt_version_id"] = json!("seed-v1");
        }
        Self {
            _dir: dir,
            state,
            requests,
            body,
            server,
            entered,
            release,
        }
    }
    async fn start(&self) -> Value {
        self.state
            .new_session(self.body.clone(), None)
            .await
            .unwrap()
    }
    async fn finished(&self, id: &str) -> Value {
        for _ in 0..1000 {
            let value = self.state.entity("session", id).await.unwrap();
            if value["status"] != "running" {
                return value;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!(
            "session timed out: {}",
            self.state.entity("session", id).await.unwrap()
        );
    }
}

#[tokio::test]
async fn group_session_owns_generated_resources_and_keeps_frozen_history() {
    use axum::{body::Body, http::Request};
    use http_body_util::BodyExt;
    use tower::ServiceExt;
    let mut fixture = Fixture::new(false, true, false, false).await;
    let app = harness_evaluation::router(fixture.state.clone(), fixture._dir.path());
    async fn post(app: Router, path: &str, body: Value) -> Value {
        let response = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri(format!("/api/v1{path}"))
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string()))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert!(response.status().is_success());
        serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes()).unwrap()
    }
    let group = post(
        app.clone(),
        "/experiment-groups",
        json!({"name":"owned experiment"}),
    )
    .await;
    let group_id = group["id"].as_str().unwrap();
    let prompt = post(
        app.clone(),
        &format!("/experiment-groups/{group_id}/prompts"),
        json!({"name":"owned prompt","content":"baseline {{input}}","change_reason":"initial"}),
    )
    .await;
    let suite=fixture.state.create_evaluation_suite(json!({"experiment_group_id":group_id,"schema_version":2,"name":"owned suite","metrics":[{"id":"answer","kind":"exact_match","weight":1.0,"output_pointer":"","reference_pointer":"/answer"}]})).await.unwrap();
    let mut snapshot = fixture.state.entity("snapshot", "snapshot").await.unwrap();
    snapshot["dataset_id"] = group["dataset_id"].clone();
    fixture.state.put("snapshot", &snapshot).await.unwrap();
    fixture.body["experiment_group_id"] = json!(group_id);
    fixture.body["evaluation_suite_id"] = suite["id"].clone();
    fixture.body["initial_prompt_version_id"] = prompt["current_version_id"].clone();
    fixture.body.as_object_mut().unwrap().remove("objective");
    let start = fixture.start().await;
    let session = fixture.finished(start["id"].as_str().unwrap()).await;
    assert_eq!(session["status"], "completed", "{session}");
    for (kind, key) in [
        ("session", session["id"].as_str().unwrap()),
        (
            "workflow",
            session["frozen_manifest"]["workflow"]["workflow_id"]
                .as_str()
                .unwrap(),
        ),
        (
            "task_contract",
            session["task_contract"]["id"].as_str().unwrap(),
        ),
        (
            "strategy_version",
            session["strategy"]["id"].as_str().unwrap(),
        ),
    ] {
        let owner:String=sqlx::query_scalar("SELECT group_id FROM group_resources WHERE kind=? AND resource_id=? AND access='owned'").bind(kind).bind(key).fetch_one(&fixture.state.db).await.unwrap();
        assert_eq!(owner, group_id);
    }
    post(app,&format!("/experiment-groups/{group_id}/workspace"),json!({"expected_revision":0,"draft":{"dataset_id":group["dataset_id"],"initial_prompt_text":"next experiment"},"settings":{}})).await;
    assert_eq!(
        fixture
            .state
            .entity("session", session["id"].as_str().unwrap())
            .await
            .unwrap(),
        session
    );
    assert_eq!(
        fixture.state.entity("snapshot", "snapshot").await.unwrap(),
        snapshot
    );
}

#[tokio::test]
async fn article_and_json_with_and_without_seed_complete_without_optimizer_holdout_access() {
    for (structured, seed) in [(false, false), (false, true), (true, false), (true, true)] {
        let fixture = Fixture::new(structured, seed, false, false).await;
        let preview = fixture
            .state
            .preview_task_session(&fixture.body)
            .await
            .unwrap();
        assert_eq!(preview["ready"], true);
        assert!(fixture.requests.lock().unwrap().is_empty());
        let start = fixture.start().await;
        let session = fixture.finished(start["id"].as_str().unwrap()).await;
        assert_eq!(session["status"], "completed", "{session}");
        assert_eq!(session["final_test_passed"], true, "{session}");
        assert_eq!(session["independent_test_status"], "completed");
        assert_eq!(session["baseline_optimization"]["score"], 0.0);
        assert_eq!(session["final_evaluation"]["score"], 100.0);
        let calls = fixture.requests.lock().unwrap().clone();
        assert_eq!(
            calls
                .iter()
                .filter(|r| r["operation"] == "initialize_prompt")
                .count(),
            usize::from(!seed)
        );
        for request in calls.iter().filter(|r| {
            ["initialize_prompt", "propose_prompt"].contains(&r["operation"].as_str().unwrap_or(""))
        }) {
            let serialized = request.to_string();
            for marker in [
                "VALIDATION_INPUT_SECRET",
                "TEST_INPUT_SECRET",
                "PRIVATE_REF_v",
                "PRIVATE_REF_t",
            ] {
                assert!(!serialized.contains(marker), "optimizer saw {marker}");
            }
        }
        for request in calls.iter().filter(|r| r["operation"] == "generate") {
            assert!(!request["input"].to_string().contains("PRIVATE_REF_"));
        }
        assert_eq!(session["calls_used"].as_u64().unwrap(), calls.len() as u64);
        assert!(calls.len() as u64 <= preview["budget"]["total_upper_bound"].as_u64().unwrap());
        let mut ids = BTreeSet::new();
        for run_id in session["run_ids"].as_array().unwrap() {
            let run = fixture.state.run(run_id.as_str().unwrap()).await.unwrap();
            for sample in run["samples"].as_array().unwrap() {
                assert_eq!(sample["metadata"]["slice"], "fixture");
                assert!(
                    ids.insert(
                        sample["generation_observation_id"]
                            .as_str()
                            .unwrap()
                            .to_owned()
                    ),
                    "repeat observation identity reused"
                );
                let attempt = &sample["nodes"][0]["attempts"][0];
                assert_eq!(
                    attempt["generation_observation_id"],
                    sample["generation_observation_id"]
                );
                assert_eq!(attempt["returned_model"], "fixture-model");
                assert!(!attempt["effective_prompt"].as_str().unwrap().is_empty());
            }
        }
        assert_eq!(
            fixture
                .state
                .entity("prompt", session["prompt_id"].as_str().unwrap())
                .await
                .unwrap()["current_version_id"],
            session["original_version_id"]
        );
    }
}

#[tokio::test]
async fn few_shot_excludes_the_entire_current_source_group() {
    let fixture = Fixture::new(false, true, true, false).await;
    let start = fixture.start().await;
    let session = fixture.finished(start["id"].as_str().unwrap()).await;
    assert_eq!(session["status"], "completed", "{session}");
    assert_eq!(session["rounds"][0]["decision"], "selected", "{session}");
    let requests = fixture.requests.lock().unwrap().clone();
    let mut included = false;
    for request in requests.iter().filter(|r| r["operation"] == "generate") {
        let prompt = request["prompt"].as_str().unwrap();
        if ["o1", "o1b"].contains(&request["sample_id"].as_str().unwrap()) {
            assert!(!prompt.contains("PRIVATE_REF_o1"));
        }
        if request["sample_id"] == "o2" && prompt.contains("PRIVATE_REF_o1") {
            included = true;
        }
        assert!(!prompt.contains("PRIVATE_REF_v1") && !prompt.contains("PRIVATE_REF_t1"));
    }
    assert!(
        included,
        "selected optimization demonstration was not rendered"
    );
}

#[tokio::test]
async fn cancelled_proposal_never_schedules_candidate_runs() {
    let fixture = Fixture::new(false, true, false, true).await;
    let start = fixture.start().await;
    let key = start["id"].as_str().unwrap();
    tokio::time::timeout(Duration::from_secs(5), fixture.entered.notified())
        .await
        .unwrap();
    let count = fixture.requests.lock().unwrap().len();
    fixture
        .state
        .cancel_optimization_session(key)
        .await
        .unwrap();
    fixture.release.notify_one();
    for _ in 0..100 {
        let pending = sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM control_calls WHERE owner_id=? AND status='running'",
        )
        .bind(key)
        .fetch_one(&fixture.state.db)
        .await
        .unwrap();
        if pending == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let session = fixture.state.entity("session", key).await.unwrap();
    assert_eq!(session["status"], "cancelled");
    assert_eq!(fixture.requests.lock().unwrap().len(), count);
    assert!(session["candidate_run_id"].is_null());
}

#[tokio::test]
async fn recovered_uncertain_control_call_is_not_reissued() {
    let fixture = Fixture::new(false, true, false, false).await;
    let start = fixture.start().await;
    let key = start["id"].as_str().unwrap();
    let completed = fixture.finished(key).await;
    assert_eq!(completed["status"], "completed", "{completed}");
    // Simulate the durable state at a crash: proposal was sent, no terminal result.
    let row =
        sqlx::query("SELECT id,body FROM control_calls WHERE owner_id=? AND role='optimizer'")
            .bind(key)
            .fetch_one(&fixture.state.db)
            .await
            .unwrap();
    let mut call: Value = serde_json::from_str(row.get("body")).unwrap();
    call["status"] = json!("running");
    call["output"] = Value::Null;
    call["error"] = Value::Null;
    sqlx::query("UPDATE control_calls SET status='running',body=? WHERE id=?")
        .bind(call.to_string())
        .bind(row.get::<String, _>("id"))
        .execute(&fixture.state.db)
        .await
        .unwrap();
    let mut session = completed.clone();
    session["status"] = json!("running");
    session["stage"] = json!("proposing");
    session["rounds"] = json!([]);
    session["rounds_used"] = json!(0);
    session["incumbent_version_id"] = session["original_version_id"].clone();
    session["incumbent_optimization"] = session["baseline_optimization"].clone();
    fixture.state.put("session", &session).await.unwrap();
    let count = fixture.requests.lock().unwrap().len();
    fixture.state.recover().await.unwrap();
    let recovered = fixture.finished(key).await;
    assert_eq!(recovered["status"], "outcome_unknown", "{recovered}");
    assert_eq!(fixture.requests.lock().unwrap().len(), count);
}

#[tokio::test]
async fn uncertain_judge_stops_before_incumbent_validation_or_next_repeat() {
    let mut fixture = Fixture::new(false, true, false, false).await;
    let mut judge = fixture.state.entity("connector", "model").await.unwrap();
    judge["id"] = json!("judge");
    judge["timeout_ms"] = json!(100);
    fixture.state.put("connector", &judge).await.unwrap();
    let suite=fixture.state.create_evaluation_suite(json!({"schema_version":2,"name":"judge timeout fixture",
        "judge":{"connector_id":"judge","prompt":"fixture"},
        "metrics":[{"id":"quality","kind":"semantic","weight":1.0,"rubric":"fixture quality","score_min":0,"score_max":1}]})).await.unwrap();
    fixture.body["evaluation_suite_id"] = suite["id"].clone();
    let start = fixture.start().await;
    let key = start["id"].as_str().unwrap();
    let session = fixture.finished(key).await;
    assert_eq!(session["status"], "outcome_unknown", "{session}");
    let mut validations = Vec::new();
    for id in session["run_ids"].as_array().unwrap() {
        let run = fixture.state.run(id.as_str().unwrap()).await.unwrap();
        let block = run["manifest"]["observation_plan"]["repeat_block_id"]
            .as_str()
            .unwrap();
        assert_ne!(block, "final:test");
        if block == "round:1:validation" {
            validations.push(run);
        }
    }
    assert_eq!(
        validations.len(),
        1,
        "unknown judge must stop before second repeat or incumbent"
    );
    assert_eq!(
        validations[0]["prompt_version_id"],
        session["candidate_version_id"]
    );
    assert!(
        validations[0]["samples"][0]["evaluation_error"]
            .as_str()
            .unwrap()
            .contains("outcome_unknown")
    );
}

#[tokio::test]
async fn missing_frozen_oauth_account_waits_before_new_call_and_refuses_other_identity() {
    let fixture = Fixture::new(false, true, false, false).await;
    let start = fixture.start().await;
    let key = start["id"].as_str().unwrap();
    let mut session = fixture.finished(key).await;
    session["status"] = json!("running");
    session["stage"] = json!("proposing");
    session["rounds"] = json!([]);
    session["rounds_used"] = json!(0);
    session["incumbent_version_id"] = session["original_version_id"].clone();
    session["incumbent_optimization"] = session["baseline_optimization"].clone();
    session["roles"]["optimizer"] = json!({"id":"frozen-oauth","type":"openai_oauth","account_id":"required-account","model":"fixture","pools":["optimizer"]});
    fixture.state.put("session", &session).await.unwrap();
    let count = fixture.requests.lock().unwrap().len();
    fixture.state.recover_optimizations().await.unwrap();
    let waiting = fixture.finished(key).await;
    assert_eq!(waiting["status"], "waiting_auth", "{waiting}");
    assert_eq!(waiting["stage"], "proposing");
    assert_eq!(waiting["resume_policy"], "preflight_only");
    assert_eq!(fixture.requests.lock().unwrap().len(), count);
    let error=fixture.state.resume_task_session(key,&json!({"expected_revision":waiting["revision"],"preparation_hash":waiting["preparation_hash"]})).await.unwrap_err();
    assert_eq!(error.1, "openai_account_required");
    assert_eq!(
        fixture.state.entity("session", key).await.unwrap()["status"],
        "waiting_auth"
    );
}

#[tokio::test]
async fn resume_checks_revision_budget_and_unknown_judge_ledger() {
    let fixture = Fixture::new(false, true, false, false).await;
    let start = fixture.start().await;
    let key = start["id"].as_str().unwrap();
    let mut session = fixture.finished(key).await;
    session["status"] = json!("waiting_auth");
    session["stage"] = json!("proposing");
    fixture.state.put("session", &session).await.unwrap();
    let request = json!({"expected_revision":session["revision"],"preparation_hash":session["preparation_hash"]});
    let bad = fixture
        .state
        .resume_task_session(
            key,
            &json!({"expected_revision":999999,"preparation_hash":session["preparation_hash"]}),
        )
        .await
        .unwrap_err();
    assert_eq!(bad.1, "revision_conflict");
    session["max_calls"] = session["calls_used"].clone();
    fixture.state.put("session", &session).await.unwrap();
    assert_eq!(
        fixture
            .state
            .resume_task_session(key, &request)
            .await
            .unwrap_err()
            .1,
        "budget_exhausted"
    );
    session["max_calls"] = json!(200);
    fixture.state.put("session", &session).await.unwrap();
    sqlx::query("INSERT INTO control_calls(id,owner_kind,owner_id,role,status,request_key,request_hash,body,created_at) VALUES('unknown-judge','run',?,'judge','outcome_unknown','fixture','fixture','{}',?)")
        .bind(session["run_ids"][0].as_str()).bind(now()).execute(&fixture.state.db).await.unwrap();
    assert_eq!(
        fixture
            .state
            .resume_task_session(key, &request)
            .await
            .unwrap_err()
            .1,
        "outcome_unknown"
    );
    assert_eq!(
        fixture.state.entity("session", key).await.unwrap()["status"],
        "waiting_auth"
    );
}
