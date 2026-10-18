use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode},
};
use harness_evaluation::{AppState, router};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

async fn request(
    app: Router,
    method: &str,
    path: &str,
    body: Value,
    key: Option<&str>,
) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .method(method)
        .uri(format!("/api/v1{path}"))
        .header("content-type", "application/json");
    if let Some(key) = key {
        request = request.header("Idempotency-Key", key);
    }
    let response = app
        .oneshot(request.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap())
}
async fn setup() -> (tempfile::TempDir, AppState, Router) {
    let dir = tempfile::tempdir().unwrap();
    let state = AppState::open(dir.path()).await.unwrap();
    let app = router(state.clone(), dir.path());
    (dir, state, app)
}
fn sample(id: &str, split: &str, group: &str) -> Value {
    json!({"id":id,"input":{"article":"太阳能电池把光能转化为电能。"},"target":{"keywords":["太阳能","电能"]},"split":split,"group_key":group})
}

#[tokio::test]
async fn imports_reject_whole_batch_on_group_leakage_and_duplicate_ids() {
    let (_dir, _state, app) = setup().await;
    for samples in [
        vec![
            sample("a", "optimization", "same"),
            sample("b", "test", "same"),
        ],
        vec![
            sample("a", "optimization", "a"),
            sample("a", "optimization", "a"),
        ],
    ] {
        let body = json!({"name":"invalid","jsonl":samples.iter().map(Value::to_string).collect::<Vec<_>>().join("\n")});
        assert_eq!(
            request(
                app.clone(),
                "POST",
                "/projects/local/dataset-imports",
                body,
                None
            )
            .await
            .0,
            StatusCode::UNPROCESSABLE_ENTITY
        );
    }
    assert_eq!(
        request(app, "GET", "/projects/local/datasets", Value::Null, None)
            .await
            .1,
        json!([])
    );
}

#[tokio::test]
async fn activation_compare_and_swap_allows_only_one_concurrent_writer() {
    let (_dir, _state, app) = setup().await;
    let mut versions = Vec::new();
    for content in ["保留事实 {{article}}", "压缩文章 {{article}}"] {
        let (status, version) = request(
            app.clone(),
            "POST",
            "/prompts/summary/versions",
            json!({"content":content,"change_reason":"test"}),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
        versions.push(version);
    }
    let activate = |v: &Value| json!({"version_id":v["id"],"expected_current_version_id":"prompt-v1","reason":"concurrent test"});
    let (a, b) = tokio::join!(
        request(
            app.clone(),
            "POST",
            "/prompts/summary/activations",
            activate(&versions[0]),
            None
        ),
        request(
            app,
            "POST",
            "/prompts/summary/activations",
            activate(&versions[1]),
            None
        )
    );
    let mut statuses = vec![a.0.as_u16(), b.0.as_u16()];
    statuses.sort();
    assert_eq!(statuses, vec![200, 409]);
}

#[tokio::test]
async fn templates_treat_inserted_content_as_data() {
    let (_dir, _state, app) = setup().await;
    let (status, _) = request(
        app.clone(),
        "POST",
        "/prompts/summary/versions",
        json!({"content":"{{article","change_reason":"test"}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, _) = request(
        app,
        "POST",
        "/prompts/summary/versions",
        json!({"content":"{{article}}","change_reason":"test"}),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
}

#[tokio::test]
async fn dag_rejects_cycles_and_unbound_input_references() {
    let (_dir, _state, app) = setup().await;
    let nodes = json!([{"id":"a","type":"script","operation":"clean_text"},{"id":"b","type":"agent","operation":"summary","input_from":"a"}]);
    for edges in [json!([["a", "b"], ["b", "a"]]), json!([])] {
        assert_eq!(
            request(
                app.clone(),
                "POST",
                "/workflows/summary/versions",
                json!({"nodes":nodes,"edges":edges,"output_node":"b"}),
                None
            )
            .await
            .0,
            StatusCode::UNPROCESSABLE_ENTITY
        );
    }
}

#[tokio::test]
async fn run_submission_is_idempotent_and_frozen() {
    let (_dir, state, app) = setup().await;
    let (_status, dataset) = request(
        app.clone(),
        "POST",
        "/projects/local/dataset-imports",
        json!({"name":"test","jsonl":sample("s","optimization","s").to_string()}),
        None,
    )
    .await;
    let (_status, snapshot) = request(
        app.clone(),
        "POST",
        &format!("/datasets/{}/snapshots", dataset["id"].as_str().unwrap()),
        json!({}),
        None,
    )
    .await;
    let body = json!({"snapshot_id":snapshot["id"],"workflow_version_id":"workflow-v1","prompt_version_id":"prompt-v1","connector_id":"replay"});
    let (first, second) = tokio::join!(
        request(
            app.clone(),
            "POST",
            "/projects/local/runs",
            body.clone(),
            Some("same")
        ),
        request(
            app.clone(),
            "POST",
            "/projects/local/runs",
            body.clone(),
            Some("same")
        )
    );
    assert_eq!(first.0, StatusCode::ACCEPTED);
    assert_eq!(first.1["id"], second.1["id"]);
    let mut changed = body;
    changed["kind"] = json!("other");
    assert_eq!(
        request(
            app.clone(),
            "POST",
            "/projects/local/runs",
            changed,
            Some("same")
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    let key = first.1["id"].as_str().unwrap();
    for _ in 0..100 {
        if state.run(key).await.unwrap()["status"] == "completed" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let completed = state.run(key).await.unwrap();
    assert_eq!(completed["status"], "completed");
    assert_eq!(completed["score"], 100.0);
    assert_eq!(completed["metrics"][0]["denominator"], 1);
    assert_eq!(completed["manifest"]["snapshot"]["hash"], snapshot["hash"]);
    let listed = request(app, "GET", "/projects/local/runs", Value::Null, None)
        .await
        .1;
    assert!(listed[0].get("manifest").is_none());
    assert!(listed[0].get("samples").is_none());
}

#[tokio::test]
async fn same_database_refuses_a_second_process_lock() {
    let (dir, _state, _app) = setup().await;
    match AppState::open(dir.path()).await {
        Err(error) => assert_eq!(error.1, "instance_running"),
        Ok(_) => panic!("second database owner was accepted"),
    }
}

#[tokio::test]
async fn unknown_api_methods_return_json() {
    let (_dir, _state, app) = setup().await;
    for method in ["GET", "POST", "DELETE", "PATCH", "PUT"] {
        let (status, error) = request(app.clone(), method, "/missing", json!({}), None).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert_eq!(error["error"]["code"], "not_found");
    }
}

async fn completed_replay_run(state: &AppState, app: &Router) -> Value {
    let (_, dataset) = request(
        app.clone(),
        "POST",
        "/projects/local/dataset-imports",
        json!({"name":"recovery","jsonl":sample("s","optimization","s").to_string()}),
        None,
    )
    .await;
    let (_, snapshot) = request(
        app.clone(),
        "POST",
        &format!("/datasets/{}/snapshots", dataset["id"].as_str().unwrap()),
        json!({}),
        None,
    )
    .await;
    let (_,run)=request(app.clone(),"POST","/projects/local/runs",json!({"snapshot_id":snapshot["id"],"workflow_version_id":"workflow-v1","prompt_version_id":"prompt-v1","connector_id":"replay"}),None).await;
    for _ in 0..100 {
        let current = state.run(run["id"].as_str().unwrap()).await.unwrap();
        if current["status"] == "completed" {
            return current;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("run did not complete")
}

#[tokio::test]
async fn recovery_does_not_repeat_an_accepted_failed_external_node() {
    let (_dir, state, app) = setup().await;
    let mut run = completed_replay_run(&state, &app).await;
    let key = run["id"].as_str().unwrap().to_owned();
    run["status"] = json!("running");
    run["processed"] = json!(0);
    run["succeeded"] = json!(0);
    run["failed"] = json!(0);
    run["samples"][0]["status"] = json!("running");
    run["samples"][0]["nodes"][1]["status"] = json!("failed");
    run["samples"][0]["nodes"][1]["error"] = json!("http_401");
    run["samples"][0]["nodes"][1]["output"] = Value::Null;
    run["manifest"]["connector"] =
        json!({"id":"external","type":"private_http","endpoint":"http://127.0.0.1:9/agent"});
    sqlx::query("UPDATE runs SET status='running',body=? WHERE id=?")
        .bind(run.to_string())
        .bind(&key)
        .execute(&state.db)
        .await
        .unwrap();
    state.recover().await.unwrap();
    for _ in 0..100 {
        if state.run(&key).await.unwrap()["status"] == "completed" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let result = state.run(&key).await.unwrap();
    assert_eq!(result["status"], "completed");
    assert_eq!(result["failed"], 1);
    assert_eq!(result["score"], 0.0);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM attempts WHERE run_id=?")
            .bind(&key)
            .fetch_one(&state.db)
            .await
            .unwrap(),
        2
    );
}

#[tokio::test]
async fn recovery_marks_unaccepted_successful_external_attempt_unknown() {
    let (_dir, state, app) = setup().await;
    let mut run = completed_replay_run(&state, &app).await;
    let key = run["id"].as_str().unwrap().to_owned();
    run["status"] = json!("running");
    run["samples"][0]["status"] = json!("running");
    run["samples"][0]["nodes"].as_array_mut().unwrap().pop();
    run["manifest"]["connector"] =
        json!({"id":"external","type":"private_http","endpoint":"http://127.0.0.1:9/agent"});
    sqlx::query("UPDATE runs SET status='running',body=? WHERE id=?")
        .bind(run.to_string())
        .bind(&key)
        .execute(&state.db)
        .await
        .unwrap();
    state.recover().await.unwrap();
    let result = state.run(&key).await.unwrap();
    assert_eq!(result["status"], "failed");
    assert!(
        result["error"]
            .as_str()
            .unwrap()
            .contains("outcome_unknown")
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM attempts WHERE run_id=?")
            .bind(&key)
            .fetch_one(&state.db)
            .await
            .unwrap(),
        2
    );
}
