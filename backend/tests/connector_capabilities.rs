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

#[tokio::test]
async fn chat_configuration_requires_model_and_rejects_inline_credentials() {
    let dir = tempfile::tempdir().unwrap();
    let state = AppState::open(dir.path()).await.unwrap();
    let app = router(state, dir.path());
    let base = json!({"name":"DeepSeek","type":"chat_completions","provider":"deepseek","model":"model-id","endpoint":"https://api.deepseek.com/chat/completions","secret_env":"DEEPSEEK_API_KEY"});
    let (status, saved) = call(&app, "POST", "/projects/local/connectors", base.clone()).await;
    assert_eq!(status, StatusCode::CREATED, "{saved}");
    assert_eq!(saved["model"], "model-id");
    assert_eq!(saved["type"], "chat_completions");
    assert!(saved.get("response_path").is_none());
    for key in ["model", "provider"] {
        let mut invalid = base.clone();
        invalid.as_object_mut().unwrap().remove(key);
        assert_eq!(
            call(&app, "POST", "/projects/local/connectors", invalid)
                .await
                .0,
            StatusCode::UNPROCESSABLE_ENTITY
        );
    }
    let mut invalid = base.clone();
    invalid["api_key"] = json!("must-not-be-stored");
    assert_eq!(
        call(&app, "POST", "/projects/local/connectors", invalid)
            .await
            .0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
}

#[tokio::test]
async fn model_catalog_uses_provider_path_and_does_not_persist_or_generate() {
    use axum::{Json, routing::get};
    let stub = Router::new()
        .route("/compatible-mode/v1/models", get(|| async { Json(json!({"data":[{"id":"qwen-a","unexpected":"discard"},{"id":"qwen-a"},{"id":"qwen-b"}]})) }))
        .route("/empty/models", get(|| async { Json(json!({"data":[]})) }))
        .route("/invalid/models", get(|| async { Json(json!({"data":[{"name":"missing-id"}]})) }))
        .route("/denied/models", get(|| async { (StatusCode::UNAUTHORIZED, "sensitive upstream content") }))
        .route("/redirect/models", get(|| async { axum::response::Redirect::temporary("/compatible-mode/v1/models") }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        axum::serve(listener, stub).await.unwrap();
    });
    let dir = tempfile::tempdir().unwrap();
    let state = AppState::open(dir.path()).await.unwrap();
    let app = router(state, dir.path());
    let before = call(&app, "GET", "/projects/local/connectors", Value::Null)
        .await
        .1;
    let (status, models) = call(
        &app,
        "POST",
        "/connectors/models",
        json!({"endpoint":format!("{origin}/compatible-mode/v1/chat/completions/")}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{models}");
    assert_eq!(models, json!([{"id":"qwen-a"},{"id":"qwen-b"}]));
    let (status, models) = call(
        &app,
        "POST",
        "/connectors/models",
        json!({"endpoint":format!("{origin}/empty/chat/completions")}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(models, json!([]));
    for prefix in ["invalid", "denied", "redirect"] {
        let (status, error) = call(
            &app,
            "POST",
            "/connectors/models",
            json!({"endpoint":format!("{origin}/{prefix}/chat/completions")}),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_GATEWAY, "{error}");
        assert!(!error.to_string().contains("sensitive upstream content"));
    }
    assert_eq!(
        call(&app, "GET", "/projects/local/connectors", Value::Null)
            .await
            .1,
        before
    );
    server.abort();
}

#[tokio::test]
async fn model_catalog_rejects_credentials_and_invalid_addresses_before_sending() {
    let dir = tempfile::tempdir().unwrap();
    let state = AppState::open(dir.path()).await.unwrap();
    let app = router(state, dir.path());
    for body in [
        json!({"endpoint":"http://127.0.0.1:9/chat/completions","secret_ref":"inline-secret"}),
        json!({"endpoint":"https://user:password@example.com/chat/completions"}),
        json!({"endpoint":"https://example.com/chat/completions?key=secret"}),
        json!({"endpoint":"https://example.com/unknown"}),
        json!({"endpoint":"file:///chat/completions"}),
        json!({"endpoint":"http://127.0.0.1:9/chat/completions","secret_env":"9INVALID"}),
        json!({"endpoint":"http://127.0.0.1:9/chat/completions","secret_env":"HARNESS_TEST_MODEL_CATALOG_UNCONFIGURED_79158"}),
    ] {
        let (status, error) = call(&app, "POST", "/connectors/models", body).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{error}");
        assert!(!error.to_string().contains("inline-secret"));
    }
}

#[cfg(windows)]
#[tokio::test]
async fn model_keys_are_protected_and_never_returned_in_connector_responses() {
    use axum::{Json, http::HeaderMap, routing::get};
    let stub = Router::new().route(
        "/models",
        get(|headers: HeaderMap| async move {
            assert_eq!(headers["authorization"], "Bearer test-key-for-storage");
            Json(json!({"data":[{"id":"model-a"}]}))
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}/chat/completions", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        axum::serve(listener, stub).await.unwrap();
    });
    let dir = tempfile::tempdir().unwrap();
    let state = AppState::open(dir.path()).await.unwrap();
    let app = router(state, dir.path());
    let body = json!({"name":"stored","type":"chat_completions","provider":"custom","model":"model-a","endpoint":endpoint,"api_key":"test-key-for-storage"});
    let (status, saved) = call(&app, "POST", "/projects/local/connectors", body).await;
    assert_eq!(status, StatusCode::CREATED, "{saved}");
    assert!(saved["secret_ref"].is_string());
    let edit_path = format!("/connectors/{}", saved["id"].as_str().unwrap());
    let edit = json!({"expected_version_id":saved["version_id"],"name":"changed","type":"chat_completions","provider":"custom","model":"model-b","endpoint":endpoint});
    let (edit_status, updated) = call(&app, "POST", &edit_path, edit.clone()).await;
    assert_eq!(edit_status, StatusCode::OK, "{updated}");
    assert_eq!(updated["secret_ref"], saved["secret_ref"]);
    let mut changed_endpoint = edit;
    changed_endpoint["expected_version_id"] = updated["version_id"].clone();
    changed_endpoint["endpoint"] = json!("https://other.example/chat/completions");
    assert_eq!(
        call(&app, "POST", &edit_path, changed_endpoint).await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let (status, _) = call(
        &app,
        "POST",
        "/connectors/models",
        json!({"connector_id":saved["id"],"endpoint":endpoint}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    assert!(!saved.to_string().contains("test-key-for-storage"));
    assert!(saved.get("api_key").is_none());
    let bytes = std::fs::read(
        dir.path()
            .join(".credentials")
            .join(format!("model-{}", saved["secret_ref"].as_str().unwrap())),
    )
    .unwrap();
    assert!(!String::from_utf8_lossy(&bytes).contains("test-key-for-storage"));
    let (status, models) = call(
        &app,
        "POST",
        "/connectors/models",
        json!({"endpoint":endpoint,"api_key":"test-key-for-storage"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{models}");
    assert!(
        !call(&app, "GET", "/projects/local/connectors", Value::Null)
            .await
            .1
            .to_string()
            .contains("test-key-for-storage")
    );
    server.abort();
}

#[tokio::test]
async fn connector_edit_retains_identity_and_rejects_stale_versions() {
    let dir = tempfile::tempdir().unwrap();
    let state = AppState::open(dir.path()).await.unwrap();
    let app = router(state.clone(), dir.path());
    let base = json!({"name":"before","type":"chat_completions","provider":"custom","model":"model-a","endpoint":"http://127.0.0.1:9/chat/completions","pools":["target"]});
    let (_, old) = call(&app, "POST", "/projects/local/connectors", base.clone()).await;
    state
        .put("run_snapshot_test", &json!({"id":"frozen","connector":old}))
        .await
        .unwrap();
    let mut edit = base.clone();
    edit["expected_version_id"] = old["version_id"].clone();
    edit["model"] = json!("model-b");
    edit["pools"] = json!(["optimizer"]);
    let path = format!("/connectors/{}", old["id"].as_str().unwrap());
    let (status, saved) = call(&app, "POST", &path, edit.clone()).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(saved["id"], old["id"]);
    assert_ne!(saved["version_id"], old["version_id"]);
    assert_eq!(saved["model"], "model-b");
    assert_eq!(saved["pools"], json!(["optimizer"]));
    assert_eq!(
        call(&app, "POST", &path, edit).await.0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        state.entity("run_snapshot_test", "frozen").await.unwrap()["connector"],
        old
    );
}
