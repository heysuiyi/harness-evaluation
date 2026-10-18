use axum::{Json, Router, routing::post};
use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use harness_evaluation::{AppState, router};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tower::ServiceExt;

async fn request(
    app: &Router,
    method: &str,
    path: &str,
    body: Value,
    key: Option<&str>,
) -> (StatusCode, Value) {
    let mut req = Request::builder()
        .method(method)
        .uri(format!("/api/v1{path}"))
        .header("content-type", "application/json");
    if let Some(key) = key {
        req = req.header("Idempotency-Key", key);
    }
    let response = app
        .clone()
        .oneshot(req.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap())
}

struct Fixture {
    _dir: tempfile::TempDir,
    state: AppState,
    app: Router,
    requests: Arc<Mutex<Vec<Value>>>,
    server: tokio::task::JoinHandle<()>,
    baseline: Value,
    connector: Value,
    fail_final_test: Arc<AtomicBool>,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.server.abort();
    }
}

impl Fixture {
    async fn new(invalid_candidate: bool, proposal_delay_ms: u64) -> Self {
        let requests = Arc::new(Mutex::new(Vec::<Value>::new()));
        let captured = requests.clone();
        let fail_final_test = Arc::new(AtomicBool::new(false));
        let failure = fail_final_test.clone();
        let stub = Router::new().route("/agent",post(move |Json(body): Json<Value>| {
            let captured = captured.clone();
            let failure = failure.clone();
            async move {
                let number = {
                    let mut requests = captured.lock().unwrap(); requests.push(body.clone());
                    requests.iter().filter(|r| r["operation"] == "propose_prompt").count()
                };
                if body["operation"] == "propose_prompt" {
                    tokio::time::sleep(Duration::from_millis(proposal_delay_ms)).await;
                    Json(json!({"output":{"content":if invalid_candidate {format!("improved {number} {{{{missing}}}}") }else{format!("improved {number} {{{{article}}}}")},"change_reason":"本地契约测试"}}))
                } else if body["operation"] == "judge" {
                    Json(json!({"output":{"score":if body["input"]["candidate_output"] == "good" {5}else{3},"reason":"契约测试评分","evidence":["输出"]}}))
                } else {
                    if body["input"]["article"] == "TEST_INPUT_SECRET" && body["prompt"].as_str().unwrap_or("").contains("improved") {
                        tokio::time::sleep(Duration::from_millis(100)).await;
                        if failure.load(Ordering::SeqCst) { return Json(json!({"output":""})); }
                    }
                    Json(json!({"output":if body["prompt"].as_str().unwrap_or("").contains("improved") {"good"} else {"baseline"}}))
                }
            }
        }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, stub).await.unwrap();
        });
        let dir = tempfile::tempdir().unwrap();
        let state = AppState::open(dir.path()).await.unwrap();
        let app = router(state.clone(), dir.path());
        let (_,connector) = request(&app,"POST","/projects/local/connectors",json!({"name":"local stub","type":"private_http","endpoint":format!("http://{address}/agent")}),None).await;
        let samples: Vec<_> = [("o","optimization","OPTIMIZATION_INPUT","OPTIMIZATION_REFERENCE"),("v","validation","VALIDATION_INPUT_SECRET","VALIDATION_REFERENCE_SECRET"),("t","test","TEST_INPUT_SECRET","TEST_REFERENCE_SECRET")].into_iter().map(|(id,split,input,reference)|json!({"id":id,"input":{"article":input},"target":{"keywords":["good"],"summary":reference},"split":split,"group_key":id})).collect();
        let (_,dataset) = request(&app,"POST","/projects/local/dataset-imports",json!({"name":"optimization fixture","jsonl":samples.iter().map(Value::to_string).collect::<Vec<_>>().join("\n")}),None).await;
        let (_, snapshot) = request(
            &app,
            "POST",
            &format!("/datasets/{}/snapshots", dataset["id"].as_str().unwrap()),
            json!({}),
            None,
        )
        .await;
        let run = state.new_run(json!({"snapshot_id":snapshot["id"],"workflow_version_id":"workflow-v1","prompt_version_id":"prompt-v1","connector_id":connector["id"]}),None,None).await.unwrap();
        let baseline = wait_run(&state, run["id"].as_str().unwrap()).await;
        assert_eq!(baseline["score"], 50.0);
        Self {
            _dir: dir,
            state,
            app,
            requests,
            server,
            baseline,
            connector,
            fail_final_test,
        }
    }
    fn body(&self) -> Value {
        json!({"mode":"automatic","baseline_run_id":self.baseline["id"],"optimizer_connector_id":self.connector["id"],"max_rounds":3,"max_calls":10,"min_improvement":1,"patience":1})
    }
    async fn start(&self, body: Value, key: Option<&str>) -> Value {
        let (status, session) = request(
            &self.app,
            "POST",
            "/projects/local/optimization-sessions",
            body,
            key,
        )
        .await;
        assert_eq!(status, StatusCode::ACCEPTED, "{session}");
        session
    }
}

async fn wait_run(state: &AppState, id: &str) -> Value {
    for _ in 0..500 {
        let run = state.run(id).await.unwrap();
        if ["completed", "cancelled", "failed"].contains(&run["status"].as_str().unwrap()) {
            return run;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("run timeout");
}

async fn wait_session(state: &AppState, id: &str) -> Value {
    for _ in 0..500 {
        let session = state.entity("session", id).await.unwrap();
        if ["completed", "cancelled", "failed"].contains(&session["status"].as_str().unwrap()) {
            return session;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!(
        "session timeout: {}",
        state.entity("session", id).await.unwrap()
    );
}

#[tokio::test]
async fn automatic_rounds_keep_holdouts_private_and_require_manual_activation() {
    let fixture = Fixture::new(false, 0).await;
    let session = fixture.start(fixture.body(), Some("auto-idempotent")).await;
    let repeated = fixture.start(fixture.body(), Some("auto-idempotent")).await;
    assert_eq!(session["id"], repeated["id"]);
    let session = wait_session(&fixture.state, session["id"].as_str().unwrap()).await;
    assert_eq!(session["status"], "completed", "{session}");
    assert_eq!(session["stop_reason"], "patience");
    assert_eq!(session["rounds_used"], 2);
    assert_eq!(session["rounds"][0]["decision"], "selected");
    assert_eq!(session["rounds"][1]["decision"], "rejected");
    assert_eq!(session["calls_used"], 7);
    assert_eq!(session["calls_reserved"], 0);
    assert_eq!(session["decision"], "review_required");
    assert_eq!(session["automatic_activation"], false);
    assert!(session["cost"].is_null());
    assert_eq!(
        fixture.state.entity("prompt", "summary").await.unwrap()["current_version_id"],
        "prompt-v1"
    );
    let final_test = fixture
        .state
        .run(session["final_test_run_id"].as_str().unwrap())
        .await
        .unwrap();
    assert_eq!(final_test["samples"].as_array().unwrap().len(), 1);
    assert_eq!(final_test["samples"][0]["split"], "test");
    for round in session["rounds"].as_array().unwrap() {
        let candidate = fixture
            .state
            .run(round["candidate_run_id"].as_str().unwrap())
            .await
            .unwrap();
        assert!(
            candidate["samples"]
                .as_array()
                .unwrap()
                .iter()
                .all(|s| s["split"] != "test")
        );
        assert_eq!(
            candidate["manifest"]["evaluation_suite"],
            fixture.baseline["manifest"]["evaluation_suite"]
        );
    }
    let captured = fixture.requests.lock().unwrap();
    let proposals: Vec<_> = captured
        .iter()
        .filter(|r| r["operation"] == "propose_prompt")
        .collect();
    assert_eq!(proposals.len(), 2);
    for proposal in proposals {
        let request = proposal.to_string();
        assert!(
            !request.contains("VALIDATION_INPUT_SECRET")
                && !request.contains("VALIDATION_REFERENCE_SECRET")
        );
        assert!(
            !request.contains("TEST_INPUT_SECRET") && !request.contains("TEST_REFERENCE_SECRET")
        );
        assert_eq!(proposal["input"]["feedback"].as_array().unwrap().len(), 1);
    }
}

#[tokio::test]
async fn invalid_proposals_consume_budget_without_creating_versions_or_runs() {
    let fixture = Fixture::new(true, 0).await;
    let session = fixture.start(fixture.body(), None).await;
    let session = wait_session(&fixture.state, session["id"].as_str().unwrap()).await;
    assert_eq!(session["stop_reason"], "patience");
    assert_eq!(session["rounds"][0]["decision"], "rejected");
    assert!(session["rounds"][0]["candidate_version_id"].is_null());
    assert_eq!(session["calls_used"], 2); // One proposal and independent test of incumbent.
    assert_eq!(fixture.state.list("prompt_version").await.unwrap().len(), 1);
    assert_eq!(session["decision"], "rejected");
}

#[tokio::test]
async fn automatic_stop_conditions_preserve_final_test_budget() {
    for (condition, expected, rounds) in [
        ("target", "target_score", 1),
        ("budget", "budget_exhausted", 1),
        ("rounds", "max_rounds", 1),
    ] {
        let fixture = Fixture::new(false, 0).await;
        let mut body = fixture.body();
        match condition {
            "target" => body["target_score"] = json!(99),
            "budget" => body["max_calls"] = json!(4),
            _ => {
                body["max_rounds"] = json!(1);
                body["patience"] = json!(1);
            }
        }
        let session = fixture.start(body, None).await;
        let session = wait_session(&fixture.state, session["id"].as_str().unwrap()).await;
        assert_eq!(session["stop_reason"], expected, "{session}");
        assert_eq!(session["rounds_used"], rounds);
        assert_eq!(session["calls_used"], 4);
        assert_eq!(session["independent_test_status"], "completed");
    }
}

#[tokio::test]
async fn cancellation_settles_inflight_proposal_and_stops_new_calls() {
    let fixture = Fixture::new(false, 150).await;
    let session = fixture.start(fixture.body(), None).await;
    let id = session["id"].as_str().unwrap();
    for _ in 0..100 {
        if fixture
            .requests
            .lock()
            .unwrap()
            .iter()
            .any(|r| r["operation"] == "propose_prompt")
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    fixture.state.cancel_optimization_session(id).await.unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    let cancelled = fixture.state.entity("session", id).await.unwrap();
    assert_eq!(cancelled["status"], "cancelled");
    assert_eq!(cancelled["calls_used"], 1);
    assert_eq!(cancelled["calls_reserved"], 0);
    assert_eq!(fixture.state.list("prompt_version").await.unwrap().len(), 1);
    assert_eq!(fixture.requests.lock().unwrap().len(), 4); // Three baseline calls plus proposal.
}

#[tokio::test]
async fn recovery_does_not_resend_an_unknown_proposal() {
    let fixture = Fixture::new(false, 150).await;
    // A persisted stopped worker with a request sent before the interruption.
    let submitted = fixture.start(fixture.body(), None).await;
    let id = submitted["id"].as_str().unwrap().to_owned();
    for _ in 0..100 {
        if fixture
            .requests
            .lock()
            .unwrap()
            .iter()
            .any(|r| r["operation"] == "propose_prompt")
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    fixture
        .state
        .cancel_optimization_session(&id)
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(200)).await;
    // API responses are display DTOs; recovery edits the complete durable controller state.
    let mut session = fixture.state.entity("session", &id).await.unwrap();
    assert!(session["optimizer_connector"].is_object());
    assert!(session["controller_token"].is_string());
    session["status"] = json!("running");
    session["stage"] = json!("proposing");
    session["stop_reason"] = Value::Null;
    session["rounds_used"] = json!(1);
    session["rounds"] = json!([{"number":1,"status":"proposing"}]);
    fixture.state.put("session", &session).await.unwrap();
    let request_key = format!("session:{id}:round:1:proposal");
    sqlx::query("UPDATE control_calls SET status='outcome_unknown',body=json_set(body,'$.status','outcome_unknown','$.output',json('null'),'$.error','outcome_unknown: interrupted') WHERE owner_kind='session' AND owner_id=? AND request_key=?")
        .bind(&id).bind(&request_key).execute(&fixture.state.db).await.unwrap();
    let before = fixture.requests.lock().unwrap().len();
    fixture.state.recover_optimizations().await.unwrap();
    let stopped = wait_session(&fixture.state, &id).await;
    assert_eq!(stopped["status"], "failed");
    assert_eq!(stopped["stop_reason"], "outcome_unknown");
    assert_eq!(stopped["calls_used"], 1);
    assert_eq!(fixture.requests.lock().unwrap().len(), before);
}

#[tokio::test]
async fn automatic_budget_includes_every_business_and_judge_call() {
    let fixture = Fixture::new(false, 0).await;
    let suite = fixture.state.create_evaluation_suite(json!({"name":"local judge","weights":{"model_score":1.0},"judge":{"connector_id":fixture.connector["id"],"prompt":"按输出质量评分","score_min":1,"score_max":5}})).await.unwrap();
    let baseline = fixture.state.new_run(json!({"snapshot_id":fixture.baseline["snapshot_id"],"workflow_version_id":"workflow-v1","prompt_version_id":"prompt-v1","connector_id":fixture.connector["id"],"evaluation_suite_id":suite["id"]}),None,None).await.unwrap();
    let baseline = wait_run(&fixture.state, baseline["id"].as_str().unwrap()).await;
    assert_eq!(baseline["evaluation_validity"], "valid");
    let mut body = fixture.body();
    body["baseline_run_id"] = baseline["id"].clone();
    body["max_calls"] = json!(4);
    let (status, error) = request(
        &fixture.app,
        "POST",
        "/projects/local/optimization-sessions",
        body.clone(),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(error["error"]["code"], "budget_exhausted");
    body["max_calls"] = json!(7);
    body["max_rounds"] = json!(1);
    let session = fixture.start(body, None).await;
    let session = wait_session(&fixture.state, session["id"].as_str().unwrap()).await;
    assert_eq!(session["decision"], "review_required", "{session}");
    assert_eq!(session["round_call_reservation"], 5);
    assert_eq!(session["final_test_call_reservation"], 2);
    assert_eq!(session["calls_used"], 7);
    let requests = fixture.requests.lock().unwrap();
    assert_eq!(
        requests
            .iter()
            .filter(|r| r["operation"] == "judge")
            .count(),
        6
    ); // Three baseline and three session samples.
}

#[tokio::test]
async fn recovery_reuses_accepted_candidate_and_final_test_runs() {
    let fixture = Fixture::new(false, 0).await;
    let mut body = fixture.body();
    body["max_rounds"] = json!(1);
    body["max_calls"] = json!(4);
    let session = fixture.start(body, None).await;
    let mut completed = wait_session(&fixture.state, session["id"].as_str().unwrap()).await;
    // Restore the persisted controller stage before accepting its already completed run.
    tokio::time::sleep(Duration::from_millis(40)).await;
    completed["status"] = json!("running");
    completed["stage"] = json!("validating");
    completed["stop_reason"] = Value::Null;
    completed["rounds"][0]["status"] = json!("validating");
    completed["incumbent_version_id"] = json!("prompt-v1");
    completed["incumbent_run_id"] = fixture.baseline["id"].clone();
    fixture.state.put("session", &completed).await.unwrap();
    let before = fixture.requests.lock().unwrap().len();
    fixture.state.recover_optimizations().await.unwrap();
    let recovered = wait_session(&fixture.state, session["id"].as_str().unwrap()).await;
    assert_eq!(recovered["status"], "completed");
    assert_eq!(recovered["decision"], "review_required");
    assert_eq!(recovered["calls_used"], 4);
    assert_eq!(fixture.requests.lock().unwrap().len(), before);
}

#[tokio::test]
async fn final_test_cancellation_clears_reservation_and_settles_issued_calls() {
    let fixture = Fixture::new(false, 0).await;
    let mut body = fixture.body();
    body["max_rounds"] = json!(1);
    body["max_calls"] = json!(4);
    let session = fixture.start(body, None).await;
    let session_id = session["id"].as_str().unwrap();
    let mut issued_test = false;
    for _ in 0..200 {
        issued_test = fixture.requests.lock().unwrap().iter().any(|r| {
            r["input"]["article"] == "TEST_INPUT_SECRET"
                && r["prompt"].as_str().unwrap_or("").contains("improved")
        });
        if issued_test {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert!(issued_test);
    let cancelled = fixture
        .state
        .cancel_optimization_session(session_id)
        .await
        .unwrap();
    assert_eq!(cancelled["status"], "cancelled");
    assert_eq!(cancelled["calls_reserved"], 0);
    tokio::time::sleep(Duration::from_millis(150)).await;
    let settled = fixture.state.entity("session", session_id).await.unwrap();
    assert_eq!(settled["status"], "cancelled");
    assert_eq!(settled["calls_used"], 4);
    assert_eq!(settled["calls_reserved"], 0);
    assert_eq!(
        fixture.state.entity("prompt", "summary").await.unwrap()["current_version_id"],
        "prompt-v1"
    );
}

#[tokio::test]
async fn final_test_regression_blocks_review_and_does_not_restart_proposals() {
    let fixture = Fixture::new(false, 0).await;
    fixture.fail_final_test.store(true, Ordering::SeqCst);
    let mut body = fixture.body();
    body["max_rounds"] = json!(1);
    body["max_calls"] = json!(4);
    let session = fixture.start(body, None).await;
    let session = wait_session(&fixture.state, session["id"].as_str().unwrap()).await;
    assert_eq!(session["rounds"][0]["decision"], "selected");
    assert_eq!(session["independent_test_status"], "completed");
    assert_eq!(session["final_test_passed"], false);
    assert_eq!(session["decision"], "unavailable");
    assert_eq!(
        fixture
            .requests
            .lock()
            .unwrap()
            .iter()
            .filter(|r| r["operation"] == "propose_prompt")
            .count(),
        1
    );
    assert_eq!(
        fixture.state.entity("prompt", "summary").await.unwrap()["current_version_id"],
        "prompt-v1"
    );
}

#[tokio::test]
async fn http_workflows_cannot_be_implicitly_replayed_by_prompt_optimization() {
    let fixture = Fixture::new(false, 0).await;
    let mut baseline = fixture.baseline.clone();
    baseline["manifest"]["workflow"]["nodes"]
        .as_array_mut()
        .unwrap()
        .push(json!({"id":"external_action","type":"http","method":"POST","url":"http://127.0.0.1/action"}));
    sqlx::query("UPDATE runs SET body=? WHERE id=?")
        .bind(baseline.to_string())
        .bind(baseline["id"].as_str())
        .execute(&fixture.state.db)
        .await
        .unwrap();
    let before = fixture.requests.lock().unwrap().len();
    for mode in ["automatic", "manual"] {
        let mut body = fixture.body();
        body["mode"] = json!(mode);
        body["candidate_version_id"] = json!("unused-candidate");
        let (status, error) = request(
            &fixture.app,
            "POST",
            "/projects/local/optimization-sessions",
            body,
            None,
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(error["error"]["code"], "workflow_not_optimizable");
    }
    assert_eq!(fixture.requests.lock().unwrap().len(), before);
    assert!(fixture.state.list("session").await.unwrap().is_empty());
}
