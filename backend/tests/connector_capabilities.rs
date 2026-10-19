use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode},
};
use harness_evaluation::{AppState, router};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

async fn call(app: &Router, method: &str, path: &str, body: Value) -> (StatusCode, Value) {
    let response = app
        .clone()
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

#[tokio::test]
async fn capability_endpoint_reports_adapter_contract_and_saved_pool_without_probe() {
    let dir = tempfile::tempdir().unwrap();
    let state = AppState::open(dir.path()).await.unwrap();
    let app = router(state.clone(), dir.path());
    let (status, connector) = call(
        &app,
        "POST",
        "/projects/local/connectors",
        json!({
            "name":"优化模型","type":"private_http","endpoint":"http://127.0.0.1:9/model",
            "pools":["optimizer"],"limits":{"max_concurrency":1}
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{connector}");
    assert_eq!(connector["pools"], json!(["optimizer"]));
    let (status, capability) = call(
        &app,
        "GET",
        &format!(
            "/connectors/{}/capabilities",
            connector["id"].as_str().unwrap()
        ),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        capability["roles"],
        json!(["analyzer", "initializer", "optimizer", "judge"])
    );
    assert_eq!(capability["limits"]["max_concurrency"], 1);
    assert_eq!(capability["source"], "adapter_contract");
    assert_eq!(capability["provider_verified"], false);
    assert!(capability["checked_at"].is_null());
    assert!(capability.get("secret_env").is_none());
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM control_calls")
            .fetch_one(&state.db)
            .await
            .unwrap(),
        0
    );
    let (status, replay) = call(&app, "GET", "/connectors/replay/capabilities", Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(replay["capabilities"]["text_inference"], false);
    assert_eq!(replay["roles"], json!([]));
}

#[tokio::test]
async fn model_creation_rejects_unsupported_parameters_and_invalid_pools() {
    let dir = tempfile::tempdir().unwrap();
    let state = AppState::open(dir.path()).await.unwrap();
    let app = router(state, dir.path());
    for options in [
        json!({"parameters":{"temperature":0.7}}),
        json!({"temperature":0.7}),
        json!({"pools":["judge"]}),
        json!({"pools":[]}),
        json!({"limits":{"max_concurrency":0}}),
    ] {
        let mut body =
            json!({"name":"fixture","type":"private_http","endpoint":"http://127.0.0.1:9/model"});
        body.as_object_mut()
            .unwrap()
            .extend(options.as_object().unwrap().clone());
        let (status, error) = call(&app, "POST", "/projects/local/connectors", body).await;
        assert_eq!(
            status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{options}: {error}"
        );
    }
}
