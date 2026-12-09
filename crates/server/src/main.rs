use std::sync::Arc;

use anyhow::Context;
use crewmate_kernel::{Config, db};
use crewmate_server::{AppState, build_router, openapi_json};
use tracing_subscriber::{EnvFilter, fmt};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // `crewmate-server openapi` → in đặc tả OpenAPI ra stdout (để web sinh client TS), không cần DB.
    if std::env::args().nth(1).as_deref() == Some("openapi") {
        println!("{}", openapi_json());
        return Ok(());
    }

    fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| EnvFilter::new("info,tower_http=info,sqlx=warn")),
        )
        .init();

    let config = Config::from_env()?;
    let pool = db::connect(&config.database_url).await?;
    db::migrate(&pool, &[&db::MIGRATOR]).await?;

    let addr = config.bind_addr;
    let state = AppState {
        db: pool,
        config: Arc::new(config),
    };
    let app = build_router(state);

    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .with_context(|| format!("không mở được {addr}"))?;
    tracing::info!("Crewmate chạy tại http://{addr}");
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;
    Ok(())
}

async fn shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
    tracing::info!("đang dừng…");
}
