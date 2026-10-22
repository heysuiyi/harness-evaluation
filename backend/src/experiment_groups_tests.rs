use crate::{AppState, experiment_groups, router};
use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode},
};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use tower::ServiceExt;

async fn request(app: &Router, method: &str, path: &str, body: Value) -> (StatusCode, Value) {
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(format!("/api/v1{path}"))
                .header("Content-Type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap())
}
async fn create(app: &Router, name: &str) -> Value {
    let (status, value) = request(app, "POST", "/experiment-groups", json!({"name":name})).await;
    assert_eq!(status, StatusCode::OK, "{value}");
    value
}
fn base(group: &Value) -> String {
    format!("/experiment-groups/{}", group["id"].as_str().unwrap())
}

#[tokio::test]
async fn request_records_are_scoped_paginated_and_exclude_connection_secrets() {
    let dir = tempfile::tempdir().unwrap();
    let s = AppState::open(dir.path()).await.unwrap();
    let app = router(s.clone(), dir.path());
    let a = create(&app, "A").await;
    let b = create(&app, "B").await;
    s.put("session", &json!({"id":"request-owner"})).await.unwrap();
    sqlx::query("INSERT INTO group_resources(kind,resource_id,group_id,access) VALUES('session','request-owner',?,'owned')")
        .bind(a["id"].as_str().unwrap()).execute(&s.db).await.unwrap();
    for n in 0..32 {
        let body = json!({"status":"succeeded","role":"optimizer","connector":{"type":"chat_completions","model":"test","api_key":"MUST-NOT-LEAK","headers":{"Authorization":"MUST-NOT-LEAK"}},"request":{"prompt":"frozen prompt","input":"input","headers":{"secret":"MUST-NOT-LEAK"}},"output":"frozen output","raw":{"secret":"MUST-NOT-LEAK"}});
        sqlx::query("INSERT INTO control_calls(id,owner_kind,owner_id,role,status,request_key,request_hash,body,created_at) VALUES(?,'session','request-owner','optimizer','succeeded',?,'hash',?,'2026-10-22T00:00:00Z')")
            .bind(format!("call-{n:02}")).bind(format!("key-{n}")).bind(body.to_string()).execute(&s.db).await.unwrap();
    }
    let first = request(&app,"GET",&format!("{}/requests",base(&a)),json!({})).await;
    assert_eq!(first.0,StatusCode::OK,"{}",first.1);
    assert_eq!(first.1["total"],32);
    assert_eq!(first.1["items"].as_array().unwrap().len(),30);
    assert!(first.1["items"][0].get("request").is_none());
    let next = request(&app,"GET",&format!("{}/requests?offset=30",base(&a)),json!({})).await.1;
    assert_eq!(next["items"].as_array().unwrap().len(),2);
    assert_ne!(first.1["items"][0]["id"],next["items"][0]["id"]);
    let detail = request(&app,"GET",&format!("{}/requests/call:call-00",base(&a)),json!({})).await;
    assert_eq!(detail.0,StatusCode::OK,"{}",detail.1);
    assert_eq!(detail.1["request"]["prompt"],"frozen prompt");
    assert_eq!(detail.1["output"],"frozen output");
    assert!(!detail.1.to_string().contains("MUST-NOT-LEAK"));
    assert_eq!(request(&app,"GET",&format!("{}/requests",base(&b)),json!({})).await.1["total"],0);
    assert_eq!(request(&app,"GET",&format!("{}/requests/call:call-00",base(&b)),json!({})).await.0,StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(request(&app,"GET",&format!("{}/requests?status=failed",base(&a)),json!({})).await.1["total"],0);
    sqlx::query("INSERT INTO runs(id,status,body,request_hash,idempotency_key,created_at) VALUES('request-run','completed','{}','hash','request-run','2026-10-22T00:00:00Z')").execute(&s.db).await.unwrap();
    sqlx::query("INSERT INTO group_resources(kind,resource_id,group_id,access) VALUES('run','request-run',?,'owned')").bind(a["id"].as_str().unwrap()).execute(&s.db).await.unwrap();
    let attempt = json!({"status":"succeeded","input":{"article":"test"},"effective_prompt":"frozen generation","artifacts":[{"standardized_output":"answer","raw_response":{"headers":"MUST-NOT-LEAK"},"provenance":{"connector_type":"replay"}}]});
    sqlx::query("INSERT INTO attempts(id,run_id,sample_id,node_id,attempt_no,status,body) VALUES('call-00','request-run','s','n',1,'succeeded',?)").bind(attempt.to_string()).execute(&s.db).await.unwrap();
    let attempt_detail = request(&app,"GET",&format!("{}/requests/attempt:call-00",base(&a)),json!({})).await.1;
    assert_eq!(attempt_detail["output"],"answer");
    assert_eq!(attempt_detail["execution_type"],"replay");
    assert!(!attempt_detail.to_string().contains("MUST-NOT-LEAK"));
    assert_eq!(request(&app,"GET",&format!("{}/requests/attempt:call-00",base(&b)),json!({})).await.0,StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(request(&app,"GET",&format!("{}/requests?search=call-00",base(&a)),json!({})).await.1["total"],2);
}

#[tokio::test]
async fn group_drafts_are_isolated_and_compare_and_swap_is_atomic() {
    let dir = tempfile::tempdir().unwrap();
    let s = AppState::open(dir.path()).await.unwrap();
    let app = router(s.clone(), dir.path());
    let a = create(&app, "A").await;
    let b = create(&app, "B").await;
    let path = format!("{}/workspace", base(&a));
    let body = json!({"expected_revision":0,"draft":{"dataset_id":a["dataset_id"],"initial_prompt_text":"文本\n第二行"},"settings":{"max_calls":77}});
    let (one, two) = tokio::join!(
        request(&app, "POST", &path, body.clone()),
        request(&app, "POST", &path, body.clone())
    );
    let statuses = [one.0, two.0];
    assert!(statuses.contains(&StatusCode::OK));
    assert!(statuses.contains(&StatusCode::CONFLICT));
    let saved = request(&app, "GET", &path, json!({})).await.1;
    assert_eq!(saved["revision"], 1);
    assert_eq!(saved["draft"], body["draft"]);
    let other = request(&app, "GET", &format!("{}/workspace", base(&b)), json!({}))
        .await
        .1;
    assert_eq!(other["revision"], 0);
    assert_eq!(other["settings"], json!({}));
    let mut invalid = body.clone();
    invalid["expected_revision"] = json!(1);
    invalid["draft"]["dataset_id"] = b["dataset_id"].clone();
    assert_eq!(
        request(&app, "POST", &path, invalid).await.1["error"]["code"],
        "group_dataset_mismatch"
    );
    let mut invalid = body;
    invalid["expected_revision"] = json!(1);
    invalid["settings"]["api_key"] = json!("not-a-real-secret");
    assert_eq!(
        request(&app, "POST", &path, invalid).await.1["error"]["code"],
        "workspace_credentials"
    );
    assert_eq!(request(&app, "GET", &path, json!({})).await.1, saved);
}

#[tokio::test]
async fn group_resources_cannot_be_bound_or_mutated_from_another_group() {
    let dir = tempfile::tempdir().unwrap();
    let s = AppState::open(dir.path()).await.unwrap();
    let app = router(s.clone(), dir.path());
    let a = create(&app, "A").await;
    let b = create(&app, "B").await;
    let prompt = request(
        &app,
        "POST",
        &format!("{}/prompts", base(&a)),
        json!({"name":"A prompt","content":"{{article}}","change_reason":"initial"}),
    )
    .await;
    assert_eq!(prompt.0, StatusCode::OK, "{}", prompt.1);
    let prompt = prompt.1;
    let suite=request(&app,"POST",&format!("{}/evaluation-suites",base(&a)),json!({"name":"A suite","schema_version":2,"metrics":[{"id":"nonempty","kind":"nonempty","weight":1,"hard_gate":true}]})).await;
    assert_eq!(suite.0, StatusCode::OK, "{}", suite.1);
    let snapshot =
        json!({"id":"snapshot-a","dataset_id":a["dataset_id"],"samples":[],"hash":"unchanged"});
    s.put("snapshot", &snapshot).await.unwrap();
    for (field, key) in [
        ("snapshot_id", snapshot["id"].clone()),
        (
            "initial_prompt_version_id",
            prompt["current_version_id"].clone(),
        ),
        ("evaluation_suite_id", suite.1["id"].clone()),
    ] {
        let mut draft = json!({"dataset_id":b["dataset_id"]});
        draft[field] = key;
        let result = request(
            &app,
            "POST",
            &format!("{}/workspace", base(&b)),
            json!({"expected_revision":0,"draft":draft,"settings":{}}),
        )
        .await;
        assert_eq!(
            result.1["error"]["code"], "group_resource_mismatch",
            "{}",
            result.1
        );
    }
    let list = request(&app, "GET", &format!("{}/prompts", base(&b)), json!({}))
        .await
        .1;
    assert_eq!(list, json!([]));
    let data_path = format!(
        "{}/datasets/{}/imports",
        base(&b),
        a["dataset_id"].as_str().unwrap()
    );
    assert_eq!(
        request(
            &app,
            "POST",
            &data_path,
            json!({"expected_revision":0,"jsonl":"{\"input\":{\"article\":\"x\"}}"})
        )
        .await
        .1["error"]["code"],
        "group_resource_mismatch"
    );
    let prompt_path = format!("/prompts/{}/versions", prompt["id"].as_str().unwrap());
    assert_eq!(
        request(
            &app,
            "POST",
            &prompt_path,
            json!({"content":"changed","change_reason":"test"})
        )
        .await
        .1["error"]["code"],
        "group_required"
    );
    let draft = json!({"dataset_id":a["dataset_id"],"snapshot_id":"snapshot-a","initial_prompt_version_id":prompt["current_version_id"],"evaluation_suite_id":suite.1["id"]});
    assert_eq!(
        request(
            &app,
            "POST",
            &format!("{}/workspace", base(&a)),
            json!({"expected_revision":0,"draft":draft,"settings":{}})
        )
        .await
        .0,
        StatusCode::OK
    );
    let denied = request(
        &app,
        "POST",
        &format!("{}/optimization-sessions/preview", base(&b)),
        json!({"snapshot_id":"snapshot-a"}),
    )
    .await;
    assert_eq!(denied.1["error"]["code"], "group_resource_mismatch");
    assert_eq!(s.entity("snapshot", "snapshot-a").await.unwrap(), snapshot);
}

#[tokio::test]
async fn migration_preserves_all_legacy_bodies_and_is_idempotent_with_shared_history() {
    let dir = tempfile::tempdir().unwrap();
    let s = AppState::open(dir.path()).await.unwrap();
    // Reconstruct the pre-migration schema with real legacy entity shapes.
    sqlx::raw_sql("DROP TABLE group_resources; DROP TABLE group_workspaces; DROP TABLE experiment_groups; DROP TABLE group_migrations;").execute(&s.db).await.unwrap();
    for key in ["a", "b"] {
        s.put("dataset",&json!({"id":key,"name":key,"revision":3,"samples":[{"id":"s","input":{"article":"keep me"},"target":{"answer":"answer"}}],"sample_count":1})).await.unwrap();
        s.put("snapshot",&json!({"id":format!("snapshot-{key}"),"dataset_id":key,"samples":[{"id":"old"}],"hash":format!("hash-{key}")})).await.unwrap();
        s.put("session",&json!({"id":format!("session-{key}"),"status":"completed","original_version_id":"prompt-v1","prompt_id":"summary","frozen_manifest":{"snapshot":{"id":format!("snapshot-{key}")},"evaluation_suite":{"id":"rules-v1"}},"manifest_hash":"frozen"})).await.unwrap();
    }
    // Use the seed prompt's actual parent id instead of relying on its display name.
    let version = s.entity("prompt_version", "prompt-v1").await.unwrap();
    let prompt_id = version["prompt_id"].as_str().unwrap();
    for key in ["a", "b"] {
        let mut session = s
            .entity("session", &format!("session-{key}"))
            .await
            .unwrap();
        session["prompt_id"] = json!(prompt_id);
        s.put("session", &session).await.unwrap();
    }
    let legacy = json!({"id":"local","revision":9,"draft":{"dataset_id":"a","snapshot_id":"snapshot-a","session_id":"session-b","initial_prompt_version_id":"prompt-v1","initial_prompt_text":"keep draft","standards_confirmed":true},"settings":{"max_calls":321}});
    s.put("workspace", &legacy).await.unwrap();
    let run = json!({"id":"legacy-run","snapshot_id":"snapshot-a","prompt_version_id":"prompt-v1","status":"completed","manifest":{"snapshot":{"id":"snapshot-a"},"prompts":{"generate":version}},"manifest_hash":"do-not-rehash"});
    sqlx::query("INSERT INTO runs(id,status,body,request_hash,idempotency_key,created_at) VALUES('legacy-run','completed',?,'request-hash','old-key','old-date')").bind(run.to_string()).execute(&s.db).await.unwrap();
    sqlx::raw_sql("INSERT INTO events(run_id,type,payload,created_at) VALUES('legacy-run','completed','{\"evidence\":\"kept\"}','old-date'); INSERT INTO attempts(id,run_id,sample_id,node_id,attempt_no,status,body) VALUES('attempt','legacy-run','s','generate',1,'succeeded','{\"output\":\"keep output\"}'); INSERT INTO control_calls(id,owner_kind,owner_id,role,status,request_key,request_hash,body,created_at) VALUES('call','session','session-a','optimizer','succeeded','call-key','call-hash','{\"output\":\"keep proposal\"}','old-date');").execute(&s.db).await.unwrap();
    let history_queries = [
        "SELECT json_group_array(json_object('id',id,'body',body,'request_hash',request_hash,'idempotency_key',idempotency_key,'status',status,'cancel_requested',cancel_requested,'created_at',created_at)) FROM runs",
        "SELECT json_group_array(json_object('id',id,'run_id',run_id,'type',type,'payload',payload,'created_at',created_at)) FROM events",
        "SELECT json_group_array(json_object('id',id,'run_id',run_id,'sample_id',sample_id,'node_id',node_id,'attempt_no',attempt_no,'status',status,'body',body)) FROM attempts",
        "SELECT json_group_array(json_object('id',id,'owner_kind',owner_kind,'owner_id',owner_id,'role',role,'status',status,'request_key',request_key,'request_hash',request_hash,'body',body,'created_at',created_at)) FROM control_calls",
    ];
    let mut history_before = Vec::new();
    for query in history_queries {
        history_before.push(
            sqlx::query_scalar::<_, String>(query)
                .fetch_one(&s.db)
                .await
                .unwrap(),
        );
    }
    let before: Vec<(String, String, String)> =
        sqlx::query_as("SELECT kind,id,body FROM entities ORDER BY kind,id")
            .fetch_all(&s.db)
            .await
            .unwrap();
    experiment_groups::migrate(&s).await.unwrap();
    let after: Vec<(String, String, String)> =
        sqlx::query_as("SELECT kind,id,body FROM entities ORDER BY kind,id")
            .fetch_all(&s.db)
            .await
            .unwrap();
    assert_eq!(before, after);
    for (query, before) in history_queries.into_iter().zip(history_before) {
        assert_eq!(
            sqlx::query_scalar::<_, String>(query)
                .fetch_one(&s.db)
                .await
                .unwrap(),
            before
        );
    }
    let app = router(s.clone(), dir.path());
    let groups = request(&app, "GET", "/experiment-groups", json!({}))
        .await
        .1;
    assert_eq!(groups.as_array().unwrap().len(), 2);
    let draft = request(
        &app,
        "GET",
        "/experiment-groups/group-a/workspace",
        json!({}),
    )
    .await
    .1;
    assert_eq!(draft["settings"]["max_calls"], 321);
    assert_eq!(draft["draft"]["initial_prompt_text"], "keep draft");
    assert_eq!(draft["draft"]["session_id"], "");
    assert_eq!(s.entity("workspace", "local").await.unwrap(), legacy);
    for group in ["group-a", "group-b"] {
        assert!(
            s.resource_access(group, "prompt_version", "prompt-v1")
                .await
                .unwrap()
        );
        assert!(s.require_owned(group, "prompt", prompt_id).await.is_err());
        let sessions = request(
            &app,
            "GET",
            &format!("/experiment-groups/{group}/optimization-sessions"),
            json!({}),
        )
        .await
        .1;
        assert_eq!(sessions.as_array().unwrap().len(), 1);
    }
    let copy = request(
        &app,
        "POST",
        "/experiment-groups/group-a/prompts",
        json!({"name":"copy","source_version_id":"prompt-v1"}),
    )
    .await;
    assert_eq!(copy.0, StatusCode::OK, "{}", copy.1);
    assert_eq!(copy.1["versions"][0]["content"], version["content"]);
    assert!(
        !s.resource_access(
            "group-b",
            "prompt_version",
            copy.1["current_version_id"].as_str().unwrap()
        )
        .await
        .unwrap()
    );
    let report = request(&app, "GET", "/experiment-group-migration", json!({}))
        .await
        .1;
    assert!(dir.path().join(report["backup"].as_str().unwrap()).exists());
    assert_eq!(
        report["cleared_draft_references"].as_array().unwrap().len(),
        1
    );
    experiment_groups::migrate(&s).await.unwrap();
    assert_eq!(
        request(&app, "GET", "/experiment-groups", json!({}))
            .await
            .1,
        groups
    );
    assert_eq!(
        request(
            &app,
            "GET",
            "/experiment-groups/group-a/workspace",
            json!({})
        )
        .await
        .1,
        draft
    );
    assert_eq!(
        s.entity("prompt_version", "prompt-v1").await.unwrap(),
        version
    );
}
