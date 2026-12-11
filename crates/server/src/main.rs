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

    // `crewmate-server admin grant|revoke <email>` → cấp / thu quyền admin (không có API cho việc này).
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("admin") {
        let grant = match args.get(1).map(String::as_str) {
            Some("grant") => true,
            Some("revoke") => false,
            _ => anyhow::bail!("cách dùng: crewmate-server admin grant|revoke <email>"),
        };
        let email = args
            .get(2)
            .context("cách dùng: crewmate-server admin grant|revoke <email>")?;
        println!(
            "{}",
            crewmate_admin::cli::set_admin(&pool, email, grant).await?
        );
        return Ok(());
    }

    let mailer = Arc::new(Mailer::from_config(&config));
    tracing::info!("gửi email: {}", mailer.kind());
    if config.cipher.is_some() {
        tracing::info!("khoá mã hoá (TOKEN_ENCRYPTION_KEYS): đã nạp");
    } else {
        tracing::warn!(
            "khoá mã hoá (TOKEN_ENCRYPTION_KEYS): CHƯA có → không lưu / đọc được key Zernio, key AI"
        );
    }
    if let Some(code) = &config.dev_email_code {
        tracing::warn!("DEV_EMAIL_CODE đang bật: mọi mã email là {code}, không gửi email thật");
    }
    if config.dev_weak_passwords {
        tracing::warn!("DEV_WEAK_PASSWORDS đang bật: nhận mọi mật khẩu (kể cả ngắn / dễ đoán)");
    }
    let identity = Identity::new(pool.clone(), &config, mailer);
    identity.spawn_cleanup();

    let addr = config.bind_addr;
    let state = AppState::new(pool, config, identity);
    state.channels.spawn_webhook_sync();
    state.inbox.spawn_worker();
    state.inventory.spawn_worker();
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
