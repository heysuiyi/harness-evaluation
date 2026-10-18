use harness_evaluation::{AppState, router};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    if std::env::args().nth(1).as_deref() == Some("--script-worker") {
        harness_evaluation::script_runtime::run_worker();
        return Ok(());
    }
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap();
    let data_dir = std::env::var_os("HARNESS_DATA_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| root.join("data"));
    let static_dir = std::env::var_os("HARNESS_STATIC_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| root.join("frontend/dist"));
    let bind = std::env::var("HARNESS_BIND").unwrap_or_else(|_| "127.0.0.1:3001".into());
    let address: std::net::SocketAddr = bind.parse()?;
    if !address.ip().is_loopback() {
        return Err("HARNESS_BIND must use a loopback address".into());
    }
    let state = AppState::open(&data_dir).await?;
    state.recover().await?;
    let listener = tokio::net::TcpListener::bind(address).await?;
    tracing::info!("Harness listening on http://{address}");
    axum::serve(listener, router(state, &static_dir)).await?;
    Ok(())
}
