use axum::{Json, Router, routing::post};
use harness_evaluation::{AppState, now};
use serde_json::{Value, json};
use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

async fn assert_cancelled_session_stops_queued_child(mode: &str) {
    let dir = tempfile::tempdir().unwrap();
    let state = AppState::open(dir.path()).await.unwrap();
    let calls = Arc::new(AtomicUsize::new(0));
    let observed = calls.clone();
    let app = Router::new().route(
        "/agent",
        post(move || {
            let observed = observed.clone();
            async move {
                observed.fetch_add(1, Ordering::SeqCst);
                Json(json!({"output":"太阳能转化为电能"}))
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}/agent", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let source = json!({"id":"sample","input":{"article":"太阳能转化为电能。"},"target":{"keywords":["太阳能"]},"split":"validation","group_key":"sample"});
    let connector = json!({"id":"http","type":"private_http","endpoint":endpoint,"response_path":"output","timeout_ms":1000,"accepts_prompt":true,"version_id":"http-v1"});
    let workflow = state
        .entity("workflow_version", "workflow-v1")
        .await
        .unwrap();
    let version = state.entity("prompt_version", "prompt-v1").await.unwrap();
    let suite = state.evaluation_suite("rules-v1").await.unwrap();
    let run = json!({"id":"child","kind":"candidate","status":"queued","snapshot_id":"snapshot","workflow_version_id":"workflow-v1","prompt_version_id":"prompt-v1","connector_id":"http","optimization_session_id":if mode=="automatic" {json!("session")}else{Value::Null},"total":1,"processed":0,"succeeded":0,"failed":0,"score":null,"cost":null,"cost_state":"unknown","revision":0,"event_cursor":0,"created_at":now(),"finished_at":null,"samples":[{"sample_id":"sample","split":"validation","group_key":"sample","input":source["input"],"target":source["target"],"status":"pending","nodes":[],"metrics":[],"score":null,"output":null,"error":null}],"manifest":{"connector":connector,"workflow":workflow,"execution_order":["clean","generate"],"execution_samples":[source],"prompts":{"generate":version},"evaluation_suite":suite},"metrics":[],"error":null});
    // This is the persisted gap: session cancellation committed, child cancellation
    // has not yet been recorded. No worker is started until recovery runs.
    sqlx::query("INSERT INTO runs(id,status,body,request_hash,cancel_requested,created_at) VALUES('child','queued',?,'fixture',0,?)")
        .bind(run.to_string()).bind(now()).execute(&state.db).await.unwrap();
    let session = json!({"id":"session","mode":mode,"status":"cancelled","candidate_run_id":"child","final_test_run_id":null,"run_ids":if mode=="automatic" {json!(["child"])}else{json!([])},"calls_used":0,"calls_reserved":1,"decision":"cancelled","created_at":now()});
    state.put("session", &session).await.unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT cancel_requested FROM runs WHERE id='child'")
            .fetch_one(&state.db)
            .await
            .unwrap(),
        0
    );
    state.recover().await.unwrap();
    let mut stopped = false;
    for _ in 0..200 {
        let current = state.run("child").await.unwrap();
        if current["status"] == "cancelled" {
            assert_eq!(current["samples"][0]["status"], "cancelled");
            stopped = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(stopped, "queued child did not reach cancelled");
    state.recover().await.unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM attempts WHERE run_id='child'")
            .fetch_one(&state.db)
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM control_calls")
            .fetch_one(&state.db)
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT cancel_requested FROM runs WHERE id='child'")
            .fetch_one(&state.db)
            .await
            .unwrap(),
        1
    );
    let result = state.entity("session", "session").await.unwrap();
    assert_eq!(result["status"], "cancelled");
    assert_eq!(result["calls_used"], 0);
    assert_eq!(result["calls_reserved"], 0);
    server.abort();
}

#[tokio::test]
async fn manual_session_cancellation_is_reconciled_before_queued_child_recovers() {
    assert_cancelled_session_stops_queued_child("manual_candidate_validation").await;
}

#[tokio::test]
async fn automatic_session_cancellation_is_reconciled_before_queued_child_recovers() {
    assert_cancelled_session_stops_queued_child("automatic").await;
}
