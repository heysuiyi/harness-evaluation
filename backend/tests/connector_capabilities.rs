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
        json!(["target", "analyzer", "initializer", "optimizer", "judge"])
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
#[cfg(windows)]
#[tokio::test]
async fn imported_models_rotate_credentials_together_without_changing_snapshots() {
    use axum::{Json, http::HeaderMap, routing::get};
    let stub = Router::new().route(
        "/models",
        get(|headers: HeaderMap| async move {
            let model = if headers["authorization"] == "Bearer replacement-key" {
                "new-credential"
            } else {
                "old-credential"
            };
            Json(json!({"data":[{"id":model}]}))
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}/chat/completions", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        axum::serve(listener, stub).await.unwrap();
    });
    let dir = tempfile::tempdir().unwrap();
    let state = AppState::open(dir.path()).await.unwrap();
    let app = router(state.clone(), dir.path());
    let body = json!({"type":"chat_completions","provider":"custom","endpoint":endpoint,"api_key":"original-key","models":["a","b","a"]});
    let (status, imported) = call(&app, "POST", "/projects/local/connectors", body.clone()).await;
    assert_eq!(status, StatusCode::CREATED, "{imported}");
    assert_eq!(imported.as_array().unwrap().len(), 2);
    assert_eq!(imported[0]["secret_ref"], imported[1]["secret_ref"]);
    state
        .put(
            "frozen_test",
            &json!({"id":"snapshot","connector":imported[1]}),
        )
        .await
        .unwrap();
    // A separate account on the same endpoint must not be rotated.
    let (_, independent) = call(&app, "POST", "/projects/local/connectors", body).await;
    let first = &imported[0];
    let path = format!("/connectors/{}", first["id"].as_str().unwrap());
    let edit = json!({"expected_version_id":first["version_id"],"type":"chat_completions","provider":"custom","name":"a","model":"a","endpoint":endpoint,"api_key":"replacement-key"});
    // An unsaved replacement must take precedence over a stored credential too.
    let (_, preview) = call(
        &app,
        "POST",
        "/connectors/models",
        json!({"connector_id":first["id"],"endpoint":endpoint,"api_key":"replacement-key"}),
    )
    .await;
    assert_eq!(preview[0]["id"], "new-credential");
    let (status, saved) = call(&app, "POST", &path, edit.clone()).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_ne!(saved["secret_ref"], first["secret_ref"]);
    assert_eq!(
        call(&app, "POST", &path, edit).await.0,
        StatusCode::CONFLICT
    );
    drop(app);
    drop(state);
    let state = AppState::open(dir.path()).await.unwrap();
    let app = router(state.clone(), dir.path());
    for model in imported.as_array().unwrap() {
        let (_, catalog) = call(
            &app,
            "POST",
            "/connectors/models",
            json!({"connector_id":model["id"],"endpoint":endpoint}),
        )
        .await;
        assert_eq!(catalog[0]["id"], "new-credential");
    }
    let (_, catalog) = call(
        &app,
        "POST",
        "/connectors/models",
        json!({"connector_id":independent[0]["id"],"endpoint":endpoint}),
    )
    .await;
    assert_eq!(catalog[0]["id"], "old-credential");
    assert_eq!(
        state.entity("frozen_test", "snapshot").await.unwrap()["connector"],
        imported[1]
    );
    let sibling_path = format!("/connectors/{}", imported[1]["id"].as_str().unwrap());
    let stale = json!({"expected_version_id":imported[1]["version_id"],"type":"chat_completions","provider":"custom","name":"b","model":"b","endpoint":endpoint});
    assert_eq!(
        call(&app, "POST", &sibling_path, stale).await.0,
        StatusCode::CONFLICT
    );
    let (_, unconfigured) = call(
        &app,
        "POST",
        "/projects/local/connectors",
        json!({
            "type":"chat_completions","provider":"custom","endpoint":endpoint,"models":["c","d"]
        }),
    )
    .await;
    let path = format!("/connectors/{}", unconfigured[0]["id"].as_str().unwrap());
    let (status, _) = call(&app, "POST", &path, json!({
        "expected_version_id":unconfigured[0]["version_id"],"type":"chat_completions",
        "provider":"custom","endpoint":endpoint,"name":"c","model":"c","api_key":"replacement-key"
    })).await;
    assert_eq!(status, StatusCode::OK);
    let (_, catalog) = call(
        &app,
        "POST",
        "/connectors/models",
        json!({
            "connector_id":unconfigured[1]["id"],"endpoint":endpoint
        }),
    )
    .await;
    assert_eq!(catalog[0]["id"], "new-credential");
    server.abort();
}

#[tokio::test]
async fn invalid_catalog_import_does_not_partially_save_models() {
    let dir = tempfile::tempdir().unwrap();
    let state = AppState::open(dir.path()).await.unwrap();
    let app = router(state, dir.path());
    let before = call(&app, "GET", "/projects/local/connectors", Value::Null)
        .await
        .1;
    let body = json!({"type":"chat_completions","provider":"custom","endpoint":"http://127.0.0.1:9/chat/completions","models":["valid",""]});
    assert_eq!(
        call(&app, "POST", "/projects/local/connectors", body)
            .await
            .0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        call(&app, "GET", "/projects/local/connectors", Value::Null)
            .await
            .1,
        before
    );
}
#[tokio::test]
async fn model_visibility_is_versioned_and_survives_configuration_edits() {
    let dir = tempfile::tempdir().unwrap();
    let state = AppState::open(dir.path()).await.unwrap();
    let app = router(state.clone(), dir.path());
    let body = json!({"type":"chat_completions","provider":"custom","name":"a","model":"a","endpoint":"http://127.0.0.1:9/chat/completions"});
    let (_, original) = call(&app, "POST", "/projects/local/connectors", body.clone()).await;
    let path = format!("/connectors/{}", original["id"].as_str().unwrap());
    let hide = json!({"expected_version_id":original["version_id"],"enabled":false});
    let (status, hidden) = call(&app, "POST", &path, hide.clone()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(hidden["enabled"], false);
    assert_eq!(
        call(&app, "POST", &path, hide).await.0,
        StatusCode::CONFLICT
    );
    let mut edit = body;
    edit["expected_version_id"] = hidden["version_id"].clone();
    let (_, edited) = call(&app, "POST", &path, edit).await;
    assert_eq!(edited["enabled"], false);
    let (_, shown) = call(
        &app,
        "POST",
        &path,
        json!({"expected_version_id":edited["version_id"],"enabled":true}),
    )
    .await;
    assert_eq!(shown["enabled"], true);
}
#[tokio::test]
async fn model_timeout_defaults_to_one_hour_and_accepts_hour_on_edit() {
    let dir = tempfile::tempdir().unwrap();
    let state = AppState::open(dir.path()).await.unwrap();
    let app = router(state, dir.path());
    for kind in ["chat_completions", "private_http"] {
        let base = json!({"type":kind,"provider":"custom","name":"long-running","model":"model-a","endpoint":"http://127.0.0.1:9/chat/completions"});
        let (status, saved) = call(&app, "POST", "/projects/local/connectors", base.clone()).await;
        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(saved["timeout_ms"], 3_600_000);
        let path = format!("/connectors/{}", saved["id"].as_str().unwrap());
        let mut edit = base.clone();
        edit["expected_version_id"] = saved["version_id"].clone();
        edit["timeout_ms"] = json!(3_600_000);
        let (status, updated) = call(&app, "POST", &path, edit).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(updated["timeout_ms"], 3_600_000);
        let mut invalid = base;
        invalid["timeout_ms"] = json!(3_600_001);
        let (status, error) = call(&app, "POST", "/projects/local/connectors", invalid).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(error["error"]["code"], "invalid_timeout");
    }
}
