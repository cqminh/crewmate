use std::{net::SocketAddr, sync::Arc};

use anyhow::Context;
use crewmate_identity::Identity;
use crewmate_kernel::{Config, db, mail::Mailer};
use crewmate_server::{AppState, build_router, migrate, openapi_json};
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
    migrate(&pool).await?;

    let mailer = Arc::new(Mailer::from_config(&config));
    tracing::info!("gửi email: {}", mailer.kind());
    if let Some(code) = &config.dev_email_code {
        tracing::warn!("DEV_EMAIL_CODE đang bật: mọi mã email là {code}, không gửi email thật");
    }
    if config.dev_weak_passwords {
        tracing::warn!("DEV_WEAK_PASSWORDS đang bật: nhận mọi mật khẩu (kể cả ngắn / dễ đoán)");
    }
    let identity = Identity::new(pool.clone(), &config, mailer);
    identity.spawn_cleanup();

    let addr = config.bind_addr;
    let state = AppState {
        db: pool,
        config: Arc::new(config),
        identity,
    };
    let app = build_router(state);

    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .with_context(|| format!("không mở được {addr}"))?;
    tracing::info!("Crewmate chạy tại http://{addr}");
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal())
    .await?;
    Ok(())
}

async fn shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
    tracing::info!("đang dừng…");
}
