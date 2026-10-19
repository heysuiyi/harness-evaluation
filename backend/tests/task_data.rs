use axum::{
    Json, Router,
    body::Body,
    extract::State,
    http::{Request, StatusCode},
    routing::post,
};
use harness_evaluation::{AppState, hash, now, router};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use std::{sync::Arc, time::Duration};
use tokio::sync::Mutex;
use tower::ServiceExt;

async fn request(app: Router, path: &str, body: Value) -> (StatusCode, Value) {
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

async fn snapshot(state: &AppState) -> Value {
    let samples = json!([
        {"id":"opt","input":{"source":"甲😀乙","order":{"amount":120,"active":false,"missing":null,"tags":["x","y"]}},"target":{"amount":120,"currency":"CNY"},"split":"optimization","group_key":"opt"},
        {"id":"val","input":{"source":"validation input"},"target":{"secret":"validation reference"},"split":"validation","group_key":"val"},
        {"id":"test","input":{"source":"test input"},"target":{"secret":"locked final reference"},"split":"test","group_key":"test"}
    ]);
    let value = json!({"id":"snapshot","samples":samples,"hash":hash(&samples),"created_at":now()});
    state.put("snapshot", &value).await.unwrap();
    value
}

#[tokio::test]
async fn typed_import_and_mapping_preserve_json_values_and_reject_empty_input() {
    let dir = tempfile::tempdir().unwrap();
    let state = AppState::open(dir.path()).await.unwrap();
    let app = router(state.clone(), dir.path());
    let input = json!({"amount":120,"active":false,"missing":null,"items":[{"sku":"x"}]});
    let source = json!({"id":"typed","payload":input,"gold":{"amount":120}});
    let (status,dataset)=request(app.clone(),"/projects/local/dataset-imports",json!({"name":"typed","jsonl":source.to_string(),"field_mapping":{"input":{"order":"/payload"},"target":{"result":"gold"}}})).await;
    assert_eq!(status, StatusCode::CREATED);
    let stored = state
        .entity("dataset", dataset["id"].as_str().unwrap())
        .await
        .unwrap();
    assert_eq!(stored["samples"][0]["input"]["order"], input);
    assert_eq!(
        stored["samples"][0]["target"]["result"],
        json!({"amount":120})
    );
    for input in [json!({}), json!([]), json!({"article":"  "})] {
        let (status, _) = request(
            app.clone(),
            "/projects/local/dataset-imports",
            json!({"name":"bad","jsonl":json!({"id":"bad","input":input}).to_string()}),
        )
        .await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    }
}

#[tokio::test]
async fn analysis_is_deterministic_split_isolated_and_evidence_uses_unicode_scalars() {
    let dir = tempfile::tempdir().unwrap();
    let state = AppState::open(dir.path()).await.unwrap();
    snapshot(&state).await;
    let body = json!({"objective":"按订单输出金额与币种","bindings":{"order":"/order"},"input_schema":{"type":"object","required":["order"],"properties":{"order":{"type":"object","required":["amount"]}}},"requirements":[{"id":"source-condition","description":"保留源条件","source_refs":[{"pointer":"/source","start":1,"end":2,"text":"😀"}]}]});
    let contract = state.create_task_contract(body.clone()).await.unwrap();
    let second = state.create_task_contract(body).await.unwrap();
    assert_ne!(contract["id"], second["id"]);
    assert_eq!(contract["hash"], second["hash"]);
    let request = json!({"dataset_snapshot_id":"snapshot","task_contract_id":contract["id"]});
    let first = state.analyze_dataset(request.clone()).await.unwrap();
    let again = state.analyze_dataset(request).await.unwrap();
    assert_eq!(first, again);
    assert_eq!(first["sample_count"], 1);
    assert_eq!(first["coverage"]["invalid_sample_count"], 0);
    assert_eq!(first["sample_features"][0]["text_characters"], 5);
    assert_eq!(first["sample_features"][0]["reference_leaf_count"], 2);
    assert!(!first.to_string().contains("validation reference"));
    assert!(!first.to_string().contains("locked final reference"));
    assert_eq!(
        first["requirements"][0]["items"][1]["review_state"],
        "unreviewed"
    );
    assert_eq!(
        state
            .entity("task_contract", contract["id"].as_str().unwrap())
            .await
            .unwrap(),
        contract
    );
}

#[tokio::test]
async fn analysis_rejects_snapshot_mutation_and_cross_split_groups() {
    let dir = tempfile::tempdir().unwrap();
    let state = AppState::open(dir.path()).await.unwrap();
    let mut frozen = snapshot(&state).await;
    let contract = state
        .create_task_contract(json!({"objective":"转换输入"}))
        .await
        .unwrap();
    let request = json!({"dataset_snapshot_id":"snapshot","task_contract_id":contract["id"]});
    frozen["samples"][0]["input"]["source"] = json!("changed");
    state.put("snapshot", &frozen).await.unwrap();
    assert_eq!(
        state.analyze_dataset(request.clone()).await.unwrap_err().1,
        "snapshot_hash_mismatch"
    );
    frozen["samples"][2]["group_key"] = json!("opt");
    frozen["hash"] = json!(hash(&frozen["samples"]));
    state.put("snapshot", &frozen).await.unwrap();
    assert_eq!(
        state.analyze_dataset(request).await.unwrap_err().1,
        "group_leakage"
    );
}

#[tokio::test]
async fn schemas_and_contracts_reject_unsupported_semantics() {
    let dir = tempfile::tempdir().unwrap();
    let state = AppState::open(dir.path()).await.unwrap();
    for body in [
        json!({"objective":"task","input_schema":{"$ref":"http://example.com/schema"}}),
        json!({"objective":"task","input_schema":{"type":"array"}}),
        json!({"objective":"task","bindings":{"x":"/broken~2"}}),
        json!({"objective":"task","normalization":{"array_order":"unordered"}}),
        json!({"objective":"task","reference_policy":"pick_each_metric_max"}),
    ] {
        assert!(state.create_task_contract(body).await.is_err());
    }
}

async fn source_run(state: &AppState, samples: Vec<Value>) {
    let succeeded = samples
        .iter()
        .filter(|s| s["status"] == "succeeded")
        .count();
    let run = json!({"id":"source","status":"completed","total":samples.len(),"processed":samples.len(),"succeeded":succeeded,"failed":samples.len()-succeeded,"samples":samples,"manifest":{"evaluation_suite":state.evaluation_suite("rules-v1").await.unwrap()},"created_at":now()});
    sqlx::query("INSERT INTO runs(id,status,body,request_hash,created_at) VALUES('source','completed',?,'fixture',?)").bind(run.to_string()).bind(now()).execute(&state.db).await.unwrap();
}

fn sample(id: &str, status: &str, output: Value, target: Value) -> Value {
    json!({"sample_id":id,"input":{"source":"待处理数据"},"target":target,"output":output,"status":status,"split":"validation","group_key":id})
}

async fn evaluated(state: &AppState, suite: &Value) -> Value {
    let started = state
        .start_reevaluation("source", json!({"evaluation_suite_id":suite["id"]}))
        .await
        .unwrap();
    for _ in 0..300 {
        let result = state
            .entity("evaluation", started["id"].as_str().unwrap())
            .await
            .unwrap();
        if result["status"] == "completed" || result["status"] == "failed" {
            return result;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("evaluation did not finish")
}

#[tokio::test]
async fn v2_failure_denominators_and_missing_reference_never_redistribute_weights() {
    let dir = tempfile::tempdir().unwrap();
    let state = AppState::open(dir.path()).await.unwrap();
    let suite=state.create_evaluation_suite(json!({"name":"fields","schema_version":2,"metrics":[{"id":"format","kind":"json_valid","weight":0.2},{"id":"amount","kind":"numeric_tolerance","reference_pointer":"/amount","output_pointer":"/amount","tolerance":0.1,"weight":0.8}]})).await.unwrap();
    source_run(
        &state,
        vec![
            sample(
                "ok",
                "succeeded",
                json!("{\"amount\":120.05}"),
                json!({"amount":120}),
            ),
            sample("failed", "failed", Value::Null, json!({"amount":120})),
        ],
    )
    .await;
    let result = evaluated(&state, &suite).await;
    assert_eq!(result["score"], 50.0);
    assert_eq!(result["evaluation_validity"], "valid");
    assert!(
        result["metrics"]
            .as_array()
            .unwrap()
            .iter()
            .all(|m| m["denominator"] == 2)
    );
    assert_eq!(
        result["samples"][1]["metrics"][1]["status"],
        "business_failed"
    );
    let mut source = state.run("source").await.unwrap();
    source["samples"][0]["target"] = json!({});
    sqlx::query("UPDATE runs SET body=? WHERE id='source'")
        .bind(source.to_string())
        .execute(&state.db)
        .await
        .unwrap();
    let missing = evaluated(&state, &suite).await;
    assert!(missing["score"].is_null());
    assert_eq!(missing["metrics"][1]["denominator"], 2);
    assert_eq!(missing["metrics"][1]["missing_count"], 1);
    assert_eq!(
        missing["samples"][0]["metrics"][1]["status"],
        "reference_missing"
    );
}

#[tokio::test]
async fn v2_metric_specific_applicability_and_hard_gate_are_independent() {
    let dir = tempfile::tempdir().unwrap();
    let state = AppState::open(dir.path()).await.unwrap();
    let suite=state.create_evaluation_suite(json!({"name":"applicability","schema_version":2,"metrics":[{"id":"nonempty","kind":"nonempty","weight":0.5},{"id":"currency","kind":"exact_match","reference_pointer":"/currency","output_pointer":"/currency","weight":0.5,"applies_to":{"target_pointer":"/currency"}},{"id":"schema","kind":"json_schema","schema":{"type":"object","required":["currency"]},"weight":0,"hard_gate":true}]})).await.unwrap();
    source_run(
        &state,
        vec![
            sample(
                "has-reference",
                "succeeded",
                json!({"currency":"USD"}),
                json!({"currency":"CNY"}),
            ),
            sample(
                "not-applicable",
                "succeeded",
                json!({"amount":120}),
                json!({}),
            ),
        ],
    )
    .await;
    let result = evaluated(&state, &suite).await;
    assert_eq!(result["score"], 50.0);
    assert_eq!(result["hard_gates_passed"], false);
    assert_eq!(result["metrics"][1]["denominator"], 1);
    assert_eq!(result["metrics"][1]["missing_count"], 0);
    assert_eq!(
        result["samples"][1]["metrics"][1]["status"],
        "not_applicable"
    );
    let absent=state.create_evaluation_suite(json!({"name":"empty-scope","schema_version":2,"metrics":[{"id":"x","kind":"contains","expected":"x","weight":1,"applies_to":{"input_pointer":"/absent"}}]})).await.unwrap();
    assert_eq!(
        state
            .start_reevaluation("source", json!({"evaluation_suite_id":absent["id"]}))
            .await
            .unwrap_err()
            .1,
        "empty_metric_scope"
    );
}

#[tokio::test]
async fn v2_multidimensional_semantic_judge_uses_one_frozen_call() {
    let dir = tempfile::tempdir().unwrap();
    let state = AppState::open(dir.path()).await.unwrap();
    let requests = Arc::new(Mutex::new(Vec::<Value>::new()));
    let app=Router::new().route("/judge",post(|State(requests):State<Arc<Mutex<Vec<Value>>>>,Json(request):Json<Value>|async move{
        requests.lock().await.push(request);
        Json(json!({"output":{"metrics":[{"id":"facts","score":4,"reason":"有依据","evidence":["待处理数据"]},{"id":"style","score":2,"reason":"略冗长","evidence":["候选输出"]}]}}))
    })).with_state(requests.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    state.put("connector",&json!({"id":"judge","name":"mock judge","version_id":"judge-1","type":"private_http","endpoint":format!("http://{address}/judge"),"response_path":"output","timeout_ms":1000,"accepts_prompt":true,"created_at":now()})).await.unwrap();
    let suite=state.create_evaluation_suite(json!({"name":"semantic","schema_version":2,"metrics":[{"id":"facts","kind":"semantic","weight":0.75,"rubric":"事实有据","score_min":0,"score_max":4},{"id":"style","kind":"semantic","weight":0.25,"rubric":"表达简练","score_min":0,"score_max":4}],"judge":{"connector_id":"judge","prompt":"按证据评分"}})).await.unwrap();
    source_run(
        &state,
        vec![sample(
            "one",
            "succeeded",
            json!("候选输出"),
            json!({"summary":"标杆内容"}),
        )],
    )
    .await;
    let result = evaluated(&state, &suite).await;
    assert_eq!(result["score"], 87.5);
    assert_eq!(result["evaluation_validity"], "valid");
    assert_eq!(result["cost_state"], "unknown");
    assert_eq!(requests.lock().await.len(), 1);
    assert_eq!(suite["calibration_status"], "unverified");
    server.abort();
}

#[tokio::test]
async fn v2_rejects_unknown_schema_keywords_output_dependent_masks_and_invalid_reference_type() {
    let dir = tempfile::tempdir().unwrap();
    let state = AppState::open(dir.path()).await.unwrap();
    for metric in [
        json!({"id":"x","kind":"json_schema","schema":{"pattern":".*"},"weight":1}),
        json!({"id":"x","kind":"nonempty","weight":1,"applies_to":{"output_pointer":"/ok"}}),
        json!({"id":"x","kind":"numeric_tolerance","expected":"120","weight":1}),
        json!({"id":"x","kind":"exact_match","expected":120,"reference_pointer":"/x","weight":1}),
    ] {
        assert!(
            state
                .create_evaluation_suite(
                    json!({"name":"bad","schema_version":2,"metrics":[metric]})
                )
                .await
                .is_err()
        );
    }
}

#[tokio::test]
async fn v2_text_numbers_keep_text_semantics_and_unknown_execution_stays_incomplete() {
    let dir = tempfile::tempdir().unwrap();
    let state = AppState::open(dir.path()).await.unwrap();
    let suite = state.create_evaluation_suite(json!({"name":"text","schema_version":2,"metrics":[{"id":"length","kind":"length","min":3,"max":3,"weight":0.5},{"id":"exact","kind":"exact_match","expected":"123","weight":0.5}]})).await.unwrap();
    source_run(
        &state,
        vec![sample("text", "succeeded", json!("123"), json!({}))],
    )
    .await;
    assert_eq!(evaluated(&state, &suite).await["score"], 100.0);
    let mut run = state.run("source").await.unwrap();
    run["samples"][0]["status"] = json!("failed");
    run["samples"][0]["error"] = json!("outcome_unknown: request interrupted");
    sqlx::query("UPDATE runs SET body=? WHERE id='source'")
        .bind(run.to_string())
        .execute(&state.db)
        .await
        .unwrap();
    let result = evaluated(&state, &suite).await;
    assert!(result["score"].is_null());
    assert_eq!(result["evaluation_validity"], "unavailable_execution");
    assert_eq!(result["metrics"][0]["denominator"], 1);
    assert_eq!(
        result["samples"][0]["metrics"][0]["status"],
        "outcome_unknown"
    );
}

#[tokio::test]
async fn numeric_tolerance_does_not_round_distinct_large_integers_to_a_match() {
    let dir = tempfile::tempdir().unwrap();
    let state = AppState::open(dir.path()).await.unwrap();
    let suite=state.create_evaluation_suite(json!({"name":"large integer","schema_version":2,"metrics":[{"id":"amount","kind":"numeric_tolerance","output_pointer":"/amount","expected":9007199254740992u64,"tolerance":0,"weight":1}]})).await.unwrap();
    source_run(
        &state,
        vec![sample(
            "one",
            "succeeded",
            json!({"amount":9007199254740993u64}),
            json!({}),
        )],
    )
    .await;
    let result = evaluated(&state, &suite).await;
    assert_eq!(result["score"], 0.0);
    assert_eq!(result["samples"][0]["metrics"][0]["raw_value"], 1.0);
}
