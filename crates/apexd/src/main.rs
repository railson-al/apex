use apexd::{serve, Daemon};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();
    let db = apex_platform::data_dir().join("apex.db");
    let daemon = Daemon::open(&db)?;
    let endpoint = apex_platform::ipc_endpoint();
    tracing::info!(%endpoint, db = %db.display(), "apexd iniciando");
    serve(daemon, &endpoint).await
}
