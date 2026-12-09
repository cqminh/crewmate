//! Log không chứa bí mật. File test riêng (= tiến trình riêng): subscriber `tracing` cài theo luồng
//! bị bộ đệm callsite dùng chung làm hỏng nếu chạy song song với test khác.

mod common;

use std::{
    io::Write,
    sync::{Arc, Mutex},
};

use common::*;
use serde_json::json;
use sqlx::PgPool;

/// Ghi log ra bộ nhớ để kiểm nội dung.
#[derive(Clone, Default)]
struct LogBuf(Arc<Mutex<Vec<u8>>>);

impl Write for LogBuf {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[sqlx::test(migrations = false)]
async fn logs_contain_no_secrets(pool: PgPool) {
    let buf = LogBuf::default();
    let writer = buf.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        .without_time()
        .with_writer(move || writer.clone())
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);

    let app = app(pool.clone()).await;
    let mut b = Browser::new(&app);
    b.signup("an@example.vn").await;
    let token = b.cookie.clone().unwrap();
    b.login("an@example.vn", "sai-mat-khau-xyz").await;
    clear_limits(&pool).await;
    b.post("/api/auth/forgot", json!({ "email": "an@example.vn" }))
        .await;
    b.post(
        "/api/auth/reset",
        json!({ "email": "an@example.vn", "code": CODE, "password": "mat-khau-moi-2026" }),
    )
    .await;
    // Cho các tác vụ gửi email ở nền chạy xong.
    tokio::task::yield_now().await;

    let logs = String::from_utf8(buf.0.lock().unwrap().clone()).unwrap();
    assert!(!logs.is_empty(), "không bắt được log");
    let token_value = token.split_once('=').unwrap().1;
    for secret in [
        PASSWORD,
        "sai-mat-khau-xyz",
        "mat-khau-moi-2026",
        CODE,
        token_value,
    ] {
        assert!(!logs.contains(secret), "log chứa bí mật: {secret}");
    }
    assert!(!logs.contains("an@example.vn"), "log chứa đủ email");
}
