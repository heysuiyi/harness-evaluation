use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use harness_evaluation::{AppState, router};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

async fn request(app: Router, method: &str, path: &str, body: Value) -> (StatusCode, Value) {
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
async fn setup() -> (tempfile::TempDir, AppState, Router) {
    let dir = tempfile::tempdir().unwrap();
    let state = AppState::open(dir.path()).await.unwrap();
    let app = router(state.clone(), dir.path());
    (dir, state, app)
}
async fn dataset(app: &Router, samples: Value) -> Value {
    let (status, value) = request(
        app.clone(),
        "POST",
        "/projects/local/dataset-imports",
        json!({"name":"inputs", "jsonl":samples.to_string()}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{value}");
    value
}
fn inputs(count: usize) -> Value {
    json!(
        (0..count)
            .map(|i| json!({"id":format!("s{i}"),"input":{"value":i}}))
            .collect::<Vec<_>>()
    )
}
fn path(dataset: &Value, action: &str) -> String {
    format!("/datasets/{}/{action}", dataset["id"].as_str().unwrap())
}

#[tokio::test]
async fn ungrouped_import_and_moves_preserve_snapshots_and_check_both_revisions() {
    let (_dir, state, app) = setup().await;
    let (status, empty) = request(app.clone(), "GET", "/datasets/local-ungrouped", json!({})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(empty["samples"], json!([]));
    assert_eq!(state.list("dataset").await.unwrap().len(), 0);
    let (status, imported) = request(
        app.clone(),
        "POST",
        "/datasets/local-ungrouped/imports",
        json!({"expected_revision":0,"content_kind":"input","jsonl":inputs(3).to_string()}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(imported["name"], "未分组");
    let (status, prepared) = request(
        app.clone(),
        "POST",
        "/datasets/local-ungrouped/prepare",
        json!({"expected_revision":1,"split_mode":"auto"}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let snapshot_id = prepared["snapshot"]["id"].as_str().unwrap();
    let frozen = state.entity("snapshot", snapshot_id).await.unwrap();
    let (_, group) = request(
        app.clone(),
        "POST",
        "/projects/local/datasets",
        json!({"name":"整理组"}),
    )
    .await;
    let group_id = group["id"].as_str().unwrap();
    let mut movement = json!({"expected_revision":2,"destination_id":group_id,"destination_revision":1,"content_kind":"input","item_id":"s0"});
    let (status, _) = request(
        app.clone(),
        "POST",
        "/datasets/local-ungrouped/move",
        movement.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(
        state.entity("dataset", "local-ungrouped").await.unwrap()["sample_count"],
        3
    );
    movement["destination_revision"] = json!(0);
    let (status, moved) = request(
        app.clone(),
        "POST",
        "/datasets/local-ungrouped/move",
        movement.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(moved["sample_count"], 2);
    assert!(moved["prepared_snapshot_id"].is_null());
    let target = state.entity("dataset", group_id).await.unwrap();
    assert_eq!(target["sample_count"], 1);
    assert_eq!(
        target["samples"][0],
        frozen["samples"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["id"] == "s0")
            .unwrap()
            .clone()
    );
    assert_eq!(state.entity("snapshot", snapshot_id).await.unwrap(), frozen);
    let (status, _) = request(
        app.clone(),
        "POST",
        "/datasets/local-ungrouped/move",
        movement,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);

}

#[tokio::test]
async fn removed_benchmark_routes_reject_without_mutating_dataset() {
    let (_dir, state, app) = setup().await;
    let (status, group) = request(app.clone(), "POST", "/projects/local/datasets", json!({"name":"样本组"})).await;
    assert_eq!(status, StatusCode::CREATED);
    assert!(group.get("benchmarks").is_none());
    let key = group["id"].as_str().unwrap();
    let before = state.entity("dataset", key).await.unwrap();
    for operation in ["imports", "move"] {
        let body = json!({"content_kind":"benchmark","expected_revision":0,"destination_id":"local-ungrouped","destination_revision":0,"item_id":"b0","jsonl":json!({"input":{"article":"unpaired"}}).to_string()});
        let (status, _) = request(app.clone(), "POST", &path(&group, operation), body).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(state.entity("dataset", key).await.unwrap(), before);
    }
    let (status, imported) = request(app.clone(), "POST", &path(&group, "imports"), json!({"expected_revision":0,"content_kind":"input","jsonl":inputs(3).to_string()})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(imported["sample_count"], 3);
    let (status, _) = request(app.clone(), "POST", &path(&group, "imports"), json!({"expected_revision":0,"content_kind":"input","jsonl":inputs(3).to_string()})).await;
    assert_eq!(status, StatusCode::CONFLICT);
}

#[tokio::test]
async fn input_only_import_prepare_and_later_reference_edits_keep_snapshot_frozen() {
    let (_dir, state, app) = setup().await;
    let d = dataset(
        &app,
        json!([{"input":{"value":1}}, {"input":{"value":2}}, {"input":{"value":3}}]),
    )
    .await;
    assert_eq!(d["revision"], 1);
    let (status, prepared) = request(
        app.clone(),
        "POST",
        &path(&d, "prepare"),
        json!({"expected_revision":1,"split_mode":"auto"}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{prepared}");
    assert_eq!(prepared["snapshot"]["dataset_revision"], 2);
    assert_eq!(
        prepared["snapshot"]["warnings"].as_array().unwrap().len(),
        2
    );
    let frozen_id = prepared["snapshot"]["id"].as_str().unwrap();
    let frozen = state.entity("snapshot", frozen_id).await.unwrap();
    assert!(
        frozen["samples"]
            .as_array()
            .unwrap()
            .iter()
            .all(|sample| sample["target"] == json!({}) && sample["id"].is_string())
    );
    let first_id = &prepared["dataset"]["samples"][0]["id"];
    let (status, updated) = request(app.clone(), "POST", &path(&d, "references"), json!({"expected_revision":2,"references":[{"sample_id":first_id,"target":{"result":"answer"}}]})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(updated["revision"], 3);
    assert!(updated["prepared_snapshot_id"].is_null());
    assert_eq!(state.entity("snapshot", frozen_id).await.unwrap(), frozen);
    let (status, appended) = request(
        app.clone(),
        "POST",
        &path(&d, "imports"),
        json!({"expected_revision":3,"jsonl":json!({"input":{"value":4}}).to_string()}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{appended}");
    assert_eq!(appended["sample_count"], 4);
    assert_eq!(state.entity("snapshot", frozen_id).await.unwrap(), frozen);
}

#[tokio::test]
async fn automatic_split_unions_duplicate_inputs_and_source_groups_transitively() {
    let (_dir, _state, app) = setup().await;
    let mut samples = inputs(10).as_array().unwrap().clone();
    samples[0]["group_key"] = json!("A");
    samples[1]["group_key"] = json!("A");
    samples[2]["group_key"] = json!("B");
    samples[2]["input"] = samples[1]["input"].clone();
    samples[3]["group_key"] = json!("B");
    let d = dataset(&app, json!(samples)).await;
    let (status, first) = request(
        app.clone(),
        "POST",
        &path(&d, "prepare"),
        json!({"expected_revision":1,"split_mode":"auto"}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{first}");
    let samples = first["dataset"]["samples"].as_array().unwrap();
    for sample in &samples[..4] {
        assert_eq!(sample["split"], samples[0]["split"]);
        assert_eq!(sample["group_key"], samples[0]["group_key"]);
    }
    assert_eq!(first["snapshot"]["split_summary"]["test"]["group_count"], 5);
    let (_, second) = request(
        app.clone(),
        "POST",
        &path(&d, "prepare"),
        json!({"expected_revision":2,"split_mode":"auto"}),
    )
    .await;
    assert_eq!(first["dataset"]["samples"], second["dataset"]["samples"]);
    assert_eq!(first["snapshot"]["hash"], second["snapshot"]["hash"]);
}

#[tokio::test]
async fn invalid_preparation_has_no_write_or_snapshot_and_preserve_detects_equal_inputs() {
    let (_dir, state, app) = setup().await;
    let d = dataset(&app, json!([{"id":"a","input":{"a":1},"split":"optimization"},{"id":"b","input":{"a":1},"split":"validation"},{"id":"c","input":{"a":2},"split":"test"},{"id":"d","input":{"a":3},"split":"test"}])).await;
    let (status, error) = request(
        app.clone(),
        "POST",
        &path(&d, "prepare"),
        json!({"expected_revision":1,"split_mode":"preserve"}),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(error["error"]["code"], "group_leakage");
    assert_eq!(
        state
            .entity("dataset", d["id"].as_str().unwrap())
            .await
            .unwrap()["revision"],
        1
    );
    assert!(state.list("snapshot").await.unwrap().is_empty());
    let only_two = dataset(&app, inputs(2)).await;
    let (_, error) = request(
        app.clone(),
        "POST",
        &path(&only_two, "prepare"),
        json!({"expected_revision":1,"split_mode":"auto"}),
    )
    .await;
    assert_eq!(error["error"]["code"], "insufficient_groups");
}

#[tokio::test]
async fn reference_pairing_is_atomic_and_dataset_scoped() {
    let (_dir, state, app) = setup().await;
    let d = dataset(&app, inputs(3)).await;
    let original = state
        .entity("dataset", d["id"].as_str().unwrap())
        .await
        .unwrap();
    for references in [
        json!([{"sample_id":"s0","target":{"answer":"ok"}},{"sample_id":"foreign","target":{}}]),
        json!([{"sample_id":"s0","target":{}},{"sample_id":"s0","target":{}}]),
        json!([{"sample_id":"s0","target":"not object"}]),
    ] {
        let (status, _) = request(
            app.clone(),
            "POST",
            &path(&d, "references"),
            json!({"expected_revision":1,"references":references}),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(
            state
                .entity("dataset", d["id"].as_str().unwrap())
                .await
                .unwrap(),
            original
        );
    }
    let (status, _) = request(
        app.clone(),
        "POST",
        &path(&d, "imports"),
        json!({"expected_revision":1,"jsonl":json!({"id":"s0","input":{"value":99}}).to_string()}),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        state
            .entity("dataset", d["id"].as_str().unwrap())
            .await
            .unwrap(),
        original
    );
}

#[tokio::test]
async fn document_reference_requires_explicit_pair_and_field_and_preserves_other_fields() {
    let (_dir, state, app) = setup().await;
    let d = dataset(
        &app,
        json!([{"id":"a","input":{"article":"input"},"target":{"keywords":["keep"]}}]),
    )
    .await;
    let doc =
        json!({"sample_id":"a","name":"answer.txt","content_base64":STANDARD.encode("标杆正文")});
    let (status, value) = request(
        app.clone(),
        "POST",
        &path(&d, "references"),
        json!({"expected_revision":1,"documents":[doc],"target_field":"summary"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{value}");
    assert_eq!(
        value["samples"][0]["target"],
        json!({"keywords":["keep"],"summary":"标杆正文"})
    );
    assert_eq!(value["samples"][0]["input"]["article"], "input");
    let before = state
        .entity("dataset", d["id"].as_str().unwrap())
        .await
        .unwrap();
    let (status, _) = request(app.clone(),"POST",&path(&d,"references"),json!({"expected_revision":2,"documents":[{"sample_id":"a","name":"bad.docx","content_base64":STANDARD.encode("bad")}],"target_field":"summary"})).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        state
            .entity("dataset", d["id"].as_str().unwrap())
            .await
            .unwrap(),
        before
    );
}

#[tokio::test]
async fn concurrent_dataset_mutations_and_prepare_have_one_revision_winner() {
    let (_dir, state, app) = setup().await;
    let d = dataset(&app, inputs(3)).await;
    let references_path = path(&d, "references");
    let prepare_path = path(&d, "prepare");
    let (a, b) = tokio::join!(
        request(
            app.clone(),
            "POST",
            &references_path,
            json!({"expected_revision":1,"references":[{"sample_id":"s0","target":{"answer":1}}]})
        ),
        request(
            app.clone(),
            "POST",
            &prepare_path,
            json!({"expected_revision":1,"split_mode":"auto"})
        )
    );
    assert_eq!(
        [a.0, b.0]
            .iter()
            .filter(|status| **status == StatusCode::CONFLICT)
            .count(),
        1
    );
    assert_eq!(
        state
            .entity("dataset", d["id"].as_str().unwrap())
            .await
            .unwrap()["revision"],
        2
    );
}

#[tokio::test]
async fn workspace_is_persistent_conditional_and_rejects_credentials() {
    let (_dir, state, app) = setup().await;
    let (_, empty) = request(app.clone(), "GET", "/projects/local/workspace", Value::Null).await;
    assert_eq!(empty["revision"], 0);
    let body = json!({"expected_revision":0,"draft":{"objective":"保留原文","initial_prompt_text":"{{input}}"},"settings":{"max_calls":100,"target_connector_id":"model"}});
    let (a, b) = tokio::join!(
        request(
            app.clone(),
            "POST",
            "/projects/local/workspace",
            body.clone()
        ),
        request(
            app.clone(),
            "POST",
            "/projects/local/workspace",
            body.clone()
        )
    );
    assert_eq!(
        [a.0, b.0]
            .iter()
            .filter(|status| **status == StatusCode::CONFLICT)
            .count(),
        1
    );
    assert_eq!(
        state.entity("workspace", "local").await.unwrap()["draft"],
        body["draft"]
    );
    for settings in [
        json!({"nested":{"access_token":"secret"}}),
        json!({"API-Key":"secret"}),
        json!("not object"),
        json!({"large":"x".repeat(256_001)}),
    ] {
        let (status, _) = request(
            app.clone(),
            "POST",
            "/projects/local/workspace",
            json!({"expected_revision":1,"draft":{},"settings":settings}),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    }
    assert_eq!(
        state.entity("workspace", "local").await.unwrap()["revision"],
        1
    );
    assert_eq!(
        request(
            app.clone(),
            "GET",
            "/projects/foreign/workspace",
            Value::Null
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn standalone_prompt_creation_is_atomic_and_does_not_activate_existing_prompt() {
    let (_dir, state, app) = setup().await;
    let old = state.entity("prompt", "summary").await.unwrap();
    let (status, prompt) = request(
        app.clone(),
        "POST",
        "/projects/local/prompts",
        json!({"name":"new","content":"Extract {{input}}","change_reason":"initial"}),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{prompt}");
    assert_eq!(prompt["versions"][0]["id"], prompt["current_version_id"]);
    assert_eq!(state.entity("prompt", "summary").await.unwrap(), old);
    let count = state.list("prompt").await.unwrap().len();
    assert_eq!(
        request(
            app.clone(),
            "POST",
            "/projects/local/prompts",
            json!({"name":"invalid","content":"","change_reason":"initial"})
        )
        .await
        .0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(state.list("prompt").await.unwrap().len(), count);
}
