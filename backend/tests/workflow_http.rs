use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode},
    response::IntoResponse,
    routing::any,
};
use harness_evaluation::{AppState, now, router};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tower::ServiceExt;

async fn api(app: Router, path: &str, body: Value) -> (StatusCode, Value) {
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
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap())
}

async fn server() -> (String, Arc<AtomicUsize>, tokio::task::JoinHandle<()>) {
    let calls = Arc::new(AtomicUsize::new(0));
    let observed = calls.clone();
    let app = Router::new().route("/{*path}", any(move |request: Request<Body>| {
        let observed = observed.clone();
        async move {
            observed.fetch_add(1, Ordering::SeqCst);
            let path = request.uri().path().to_owned();
            if path == "/slow" { tokio::time::sleep(Duration::from_millis(350)).await; }
            if path == "/large" { return (StatusCode::OK, "x".repeat(2 * 1024 * 1024 + 1)).into_response(); }
            let method = request.method().to_string();
            let query = request.uri().query().unwrap_or("").to_owned();
            let header = request.headers().get("x-trace").and_then(|v| v.to_str().ok()).unwrap_or("").to_owned();
            let bytes = to_bytes(request.into_body(), 3 * 1024 * 1024).await.unwrap();
            let body: Value = serde_json::from_slice(&bytes).unwrap_or_else(|_| json!(String::from_utf8_lossy(&bytes)));
            let status = if path == "/bad" { StatusCode::INTERNAL_SERVER_ERROR } else { StatusCode::OK };
            let mut response = json!({"id":7,"output":"good","method":method,"query":query,"trace":header,"received":body});
            if path == "/mixed-ok" { response["result"] = json!("good"); }
            (status, axum::Json(response)).into_response()
        }
    }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (url, calls, task)
}

async fn setup_run(
    state: &AppState,
    nodes: Value,
    edges: Value,
    output_node: &str,
    articles: &[&str],
) -> Value {
    let samples: Vec<Value> = articles.iter().enumerate().map(|(i, article)| json!({"id":format!("s{i}"),"input":{"article":article},"target":{"keywords":["good"],"private":"MUST_NOT_ENTER_EXECUTOR"},"split":"optimization","group_key":format!("s{i}")})).collect();
    state
        .put(
            "snapshot",
            &json!({"id":"http-snapshot","samples":samples,"created_at":now()}),
        )
        .await
        .unwrap();
    state.put("workflow_version", &json!({"id":"http-workflow","nodes":nodes,"edges":edges,"output_node":output_node,"created_at":now()})).await.unwrap();
    state
        .new_run(
            json!({"snapshot_id":"http-snapshot","workflow_version_id":"http-workflow"}),
            None,
            None,
        )
        .await
        .unwrap()
}

async fn finished(state: &AppState, run: &Value) -> Value {
    for _ in 0..500 {
        let current = state.run(run["id"].as_str().unwrap()).await.unwrap();
        if ["completed", "failed", "cancelled"].contains(&current["status"].as_str().unwrap_or(""))
        {
            return current;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("run did not finish");
}

#[tokio::test]
async fn mixed_http_agent_flow_renders_upstream_fields_and_counts_missing_fields_as_sample_failures()
 {
    let dir = tempfile::tempdir().unwrap();
    let state = AppState::open(dir.path()).await.unwrap();
    let (url, calls, server) = server().await;
    state.put("connector", &json!({"id":"mixed-agent","type":"private_http","endpoint":format!("{url}/agent"),"response_path":"output","timeout_ms":1000,"accepts_prompt":true,"created_at":now()})).await.unwrap();
    state.put("prompt_version", &json!({"id":"nested-prompt","prompt_id":"summary","content":"处理 {{article.body.result}}","created_at":now()})).await.unwrap();
    let samples: Vec<Value> = ["mixed-ok", "mixed-missing"].iter().enumerate().map(|(i, article)| {
        json!({"id":format!("s{i}"),"input":{"article":article},"target":{"keywords":["good"],"private":"MUST_NOT_ENTER_EXECUTOR"},"split":"optimization","group_key":format!("s{i}")})
    }).collect();
    state
        .put(
            "snapshot",
            &json!({"id":"mixed-snapshot","samples":samples,"created_at":now()}),
        )
        .await
        .unwrap();
    state.put("workflow_version", &json!({"id":"mixed-workflow","nodes":[
        {"id":"request","type":"http","url":format!("{url}/{{{{sample.input.article}}}}")},
        {"id":"agent","type":"agent","operation":"summary","prompt_id":"summary","input_from":"request"},
        {"id":"validate","type":"script","operation":"validate","input_from":"agent"}
    ],"edges":[["request","agent"],["agent","validate"]],"output_node":"validate","created_at":now()})).await.unwrap();
    let run = state.new_run(json!({"snapshot_id":"mixed-snapshot","workflow_version_id":"mixed-workflow","prompt_version_id":"nested-prompt","connector_id":"mixed-agent"}),None,None).await.unwrap();
    let complete = finished(&state, &run).await;
    assert_eq!(complete["status"], "completed", "{complete}");
    assert_eq!(complete["processed"], 2);
    assert_eq!(complete["succeeded"], 1);
    assert_eq!(complete["failed"], 1);
    assert_eq!(complete["score"], 50.0);
    let successful_agent = &complete["samples"][0]["nodes"][1];
    assert_eq!(successful_agent["status"], "succeeded");
    assert_eq!(
        successful_agent["attempts"][0]["artifacts"][0]["raw_response"]["received"]["prompt"],
        "处理 good"
    );
    let failed_agent = &complete["samples"][1]["nodes"][1];
    assert_eq!(failed_agent["status"], "failed");
    assert!(
        failed_agent["error"]
            .as_str()
            .unwrap()
            .contains("missing_variable")
    );
    assert!(failed_agent["attempts"].as_array().unwrap().is_empty());
    assert_eq!(complete["samples"][1]["nodes"][2]["status"], "skipped");
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    for sample in complete["samples"].as_array().unwrap() {
        assert!(
            !sample["nodes"]
                .to_string()
                .contains("MUST_NOT_ENTER_EXECUTOR")
        );
    }
    server.abort();
}

#[tokio::test]
async fn request_debug_preserves_json_types_and_encodes_query_values() {
    let dir = tempfile::tempdir().unwrap();
    let state = AppState::open(dir.path()).await.unwrap();
    let app = router(state, dir.path());
    let (url, _, server) = server().await;
    let (status, result) = api(app, "/projects/local/http-requests/test", json!({"node":{"id":"request","type":"http","method":"PATCH","url":format!("{url}/echo"),"query":{"q":"{{sample.input.article}}"},"headers":{"x-trace":"trace-{{input.id}}"},"body":{"data":"{{ input.data }}","id":"{{nodes.first.output.id}}"}},"input":{"id":3,"data":[true,2]},"sample_input":{"article":"a & 中文"},"outputs":{"first":{"id":7}}})).await;
    assert_eq!(status, StatusCode::OK);
    assert!(result["error"].is_null(), "{result}");
    assert_eq!(result["response"]["status"], 200);
    assert_eq!(
        result["output"]["body"]["received"],
        json!({"data":[true,2],"id":7})
    );
    assert_eq!(result["output"]["body"]["trace"], "trace-3");
    assert!(
        result["output"]["body"]["query"]
            .as_str()
            .unwrap()
            .contains("%26")
    );
    assert_eq!(result["output"]["body"]["method"], "PATCH");
    server.abort();
}

#[tokio::test]
async fn debug_rejects_literal_credentials_bad_methods_target_access_and_retries() {
    let dir = tempfile::tempdir().unwrap();
    let state = AppState::open(dir.path()).await.unwrap();
    let app = router(state, dir.path());
    for change in [
        json!({"headers":{"Authorization":"secret"}}),
        json!({"headers":{"Cookie":"secret"}}),
        json!({"headers":{"X-API-Key":"secret"}}),
        json!({"url":"file:///private"}),
        json!({"method":"CONNECT"}),
        json!({"max_attempts":2}),
        json!({"body":"{{sample.target.private}}"}),
    ] {
        let mut node =
            json!({"id":"request","type":"http","method":"GET","url":"http://127.0.0.1:9/"});
        node.as_object_mut()
            .unwrap()
            .extend(change.as_object().unwrap().clone());
        let (status, _) = api(
            app.clone(),
            "/projects/local/http-requests/test",
            json!({"node":node}),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{change}");
    }
}

#[tokio::test]
async fn http_script_http_pipeline_uses_frozen_data_without_a_model_connector() {
    let dir = tempfile::tempdir().unwrap();
    let state = AppState::open(dir.path()).await.unwrap();
    let (url, calls, server) = server().await;
    let run = setup_run(&state, json!([
        {"id":"first","type":"http","method":"POST","url":format!("{url}/slow"),"body":{"article":"{{sample.input.article}}"}},
        {"id":"transform","type":"script","operation":"rhai","input_from":"first","code":"#{ id: input.body.id, article: sample.input.article, count: nodes.first.output.body.id + 1 }"},
        {"id":"save","type":"http","method":"PUT","url":format!("{url}/echo"),"input_from":"transform","body":"{{input}}","response_path":"body.received"}
    ]), json!([["first","transform"],["transform","save"]]), "save", &["good"]).await;
    state
        .put(
            "snapshot",
            &json!({"id":"http-snapshot","samples":[],"created_at":now()}),
        )
        .await
        .unwrap();
    state
        .put(
            "workflow_version",
            &json!({"id":"http-workflow","nodes":[],"created_at":now()}),
        )
        .await
        .unwrap();
    let complete = finished(&state, &run).await;
    assert_eq!(complete["status"], "completed", "{complete}");
    assert_eq!(complete["succeeded"], 1, "{complete}");
    assert_eq!(
        complete["samples"][0]["output"],
        json!({"id":7,"article":"good","count":8})
    );
    assert!(complete["prompt_version_id"].is_null());
    assert!(complete["connector_id"].is_null());
    assert_eq!(complete["cost_state"], "unknown");
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    let attempts = &complete["samples"][0]["nodes"][1]["attempts"];
    assert!(!attempts.to_string().contains("MUST_NOT_ENTER_EXECUTOR"));
    server.abort();
}

#[tokio::test]
async fn http_failures_stay_in_the_denominator_and_skip_successors() {
    let dir = tempfile::tempdir().unwrap();
    let state = AppState::open(dir.path()).await.unwrap();
    let (url, calls, server) = server().await;
    let run = setup_run(&state, json!([
        {"id":"request","type":"http","url":format!("{url}/{{{{sample.input.article}}}}"),"response_path":"body.output"},
        {"id":"validate","type":"script","operation":"validate","input_from":"request"}
    ]), json!([["request","validate"]]), "validate", &["ok","bad"]).await;
    let complete = finished(&state, &run).await;
    assert_eq!(complete["status"], "completed");
    assert_eq!(complete["succeeded"], 1);
    assert_eq!(complete["failed"], 1);
    assert_eq!(complete["score"], 50.0);
    assert_eq!(complete["samples"][1]["nodes"][1]["status"], "skipped");
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    server.abort();
}

#[tokio::test]
async fn cancellation_stops_http_successors_after_an_inflight_response() {
    let dir = tempfile::tempdir().unwrap();
    let state = AppState::open(dir.path()).await.unwrap();
    let (url, calls, server) = server().await;
    let run = setup_run(
        &state,
        json!([
            {"id":"first","type":"http","url":format!("{url}/slow")},
            {"id":"second","type":"http","url":format!("{url}/echo"),"input_from":"first"}
        ]),
        json!([["first", "second"]]),
        "second",
        &["good"],
    )
    .await;
    for _ in 0..100 {
        if calls.load(Ordering::SeqCst) == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    state
        .request_cancel(run["id"].as_str().unwrap())
        .await
        .unwrap();
    let complete = finished(&state, &run).await;
    assert_eq!(complete["status"], "cancelled");
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(complete["samples"][0]["nodes"][1]["status"], "cancelled");
    server.abort();
}

#[tokio::test]
async fn recovery_does_not_resend_http_attempts_with_a_replay_manifest_connector() {
    for attempt_status in ["running", "succeeded"] {
        let dir = tempfile::tempdir().unwrap();
        let state = AppState::open(dir.path()).await.unwrap();
        let run = json!({"id":"uncertain","status":"running","revision":0,"total":1,"succeeded":0,"samples":[{"sample_id":"s","status":"running","nodes":[]}],"manifest":{"connector":{"type":"replay"},"workflow":{"nodes":[{"id":"request","type":"http","url":"http://127.0.0.1:9"}]}},"created_at":now()});
        sqlx::query("INSERT INTO runs(id,status,body,request_hash,created_at) VALUES('uncertain','running',?,'fixture',?)").bind(run.to_string()).bind(now()).execute(&state.db).await.unwrap();
        sqlx::query("INSERT INTO attempts(id,run_id,sample_id,node_id,attempt_no,status,body) VALUES('attempt','uncertain','s','request',1,?,?)").bind(attempt_status).bind(json!({"id":"attempt","status":attempt_status}).to_string()).execute(&state.db).await.unwrap();
        state.recover().await.unwrap();
        let recovered = state.run("uncertain").await.unwrap();
        assert_eq!(recovered["status"], "failed");
        assert!(
            recovered["error"]
                .as_str()
                .unwrap()
                .starts_with("outcome_unknown")
        );
        assert_eq!(
            recovered["samples"][0]["nodes"][0]["attempts"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
    }
}

#[tokio::test]
async fn rhai_rejects_target_file_eval_and_infinite_execution() {
    for code in [
        "sample.target.private",
        "read_file(\"private\")",
        "import \"private\" as secret; secret",
        "eval(\"40+2\")",
        "loop {}",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let state = AppState::open(dir.path()).await.unwrap();
        let run = setup_run(
            &state,
            json!([{"id":"script","type":"script","operation":"rhai","code":code}]),
            json!([]),
            "script",
            &["good"],
        )
        .await;
        let complete = finished(&state, &run).await;
        assert_eq!(complete["status"], "completed", "{complete}");
        assert_eq!(complete["failed"], 1, "{code}: {complete}");
        let error = complete["samples"][0]["nodes"][0]["error"]
            .as_str()
            .unwrap();
        assert!(error.contains("script_"), "{error}");
        assert!(!error.contains("MUST_NOT_ENTER_EXECUTOR"));
    }
}

#[tokio::test]
async fn oversized_responses_timeouts_and_missing_selection_are_reported_without_retries() {
    let dir = tempfile::tempdir().unwrap();
    let state = AppState::open(dir.path()).await.unwrap();
    let (url, calls, server) = server().await;
    for (path, timeout, selection, expected) in [
        ("large", 1000, "", "http_response_too_large"),
        ("slow", 100, "", "http_timeout"),
        ("echo", 1000, "body.missing", "http_response_path"),
    ] {
        let result = state.test_http_request(json!({"node":{"id":"request","type":"http","url":format!("{url}/{path}"),"timeout_ms":timeout,"response_path":selection}})).await.unwrap();
        assert!(
            result["error"].as_str().unwrap().contains(expected),
            "{result}"
        );
    }
    assert_eq!(calls.load(Ordering::SeqCst), 3);
    server.abort();
}

#[tokio::test]
async fn workflow_rejects_templates_referencing_disconnected_nodes() {
    let dir = tempfile::tempdir().unwrap();
    let state = AppState::open(dir.path()).await.unwrap();
    let app = router(state, dir.path());
    let (status, body) = api(app, "/workflows/summary/versions", json!({"nodes":[{"id":"a","type":"http","url":"http://127.0.0.1:9"},{"id":"b","type":"http","url":"http://127.0.0.1:9","body":"{{nodes.a.output}}"}],"edges":[],"output_node":"b"})).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(body["error"]["code"], "binding_edge_mismatch");
}
