//! Mã 6 số gửi qua email: xác minh email, quên mật khẩu.

use crewmate_kernel::{
    ApiError, crypto,
    ratelimit::{self, Limit},
};
use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, PgPool};
use utoipa::ToSchema;
use uuid::Uuid;

/// Mã sai quá số lần này thì huỷ mã.
const MAX_ATTEMPTS: i32 = 5;
/// Hạn của mã.
const TTL_MINUTES: i32 = 15;
/// Gửi lại sau ít nhất 60 giây; tối đa 5 mã / giờ / email / mục đích.
const RESEND_GAP: Limit = Limit::new(1, 60);
const PER_HOUR: Limit = Limit::new(5, 3600);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum CodePurpose {
    /// Xác minh email khi đăng ký.
    Verify,
    /// Đặt lại mật khẩu.
    Reset,
}

impl CodePurpose {
    fn as_str(self) -> &'static str {
        match self {
            Self::Verify => "verify",
            Self::Reset => "reset",
        }
    }
}

/// Giới hạn gửi mã theo email — áp dụng như nhau dù email có tài khoản hay không (không lộ gì).
pub async fn throttle(db: &PgPool, email: &str, purpose: CodePurpose) -> Result<(), ApiError> {
    let p = purpose.as_str();
    ratelimit::check(db, &format!("code:60s:{p}:{email}"), RESEND_GAP).await?;
    ratelimit::check(db, &format!("code:1h:{p}:{email}"), PER_HOUR).await?;
    ratelimit::hit(db, &format!("code:60s:{p}:{email}"), RESEND_GAP).await?;
    ratelimit::hit(db, &format!("code:1h:{p}:{email}"), PER_HOUR).await?;
    Ok(())
}

fn code_hash(id: Uuid, code: &str) -> Vec<u8> {
    crypto::sha256(&[id.as_bytes(), code.as_bytes()])
}

/// Tạo mã mới (huỷ các mã cũ cùng mục đích). Dev đặt `DEV_EMAIL_CODE` thì mã luôn là số đó.
pub async fn issue(
    conn: &mut PgConnection,
    email: &str,
    purpose: CodePurpose,
    dev_code: Option<&str>,
) -> sqlx::Result<String> {
    sqlx::query(
        "UPDATE email_codes SET used_at = now() WHERE email = $1 AND purpose = $2 AND used_at IS NULL",
    )
    .bind(email)
    .bind(purpose.as_str())
    .execute(&mut *conn)
    .await?;

    let code = dev_code.map_or_else(|| crypto::random_digits(6), str::to_owned);
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO email_codes (id, email, purpose, code_hash, expires_at)
         VALUES ($1, $2, $3, $4, now() + make_interval(mins => $5))",
    )
    .bind(id)
    .bind(email)
    .bind(purpose.as_str())
    .bind(code_hash(id, &code))
    .bind(TTL_MINUTES)
    .execute(&mut *conn)
    .await?;
    Ok(code)
}

#[derive(Debug, PartialEq, Eq)]
pub enum Check {
    Ok,
    /// Sai mã (đã tăng số lần sai; đủ 5 lần thì mã bị huỷ). Người gọi phải commit để lưu.
    Wrong,
    /// Không có mã còn hạn.
    Missing,
}

/// Kiểm và dùng mã (dùng xong huỷ). Gọi trong transaction.
pub async fn consume(
    conn: &mut PgConnection,
    email: &str,
    purpose: CodePurpose,
    code: &str,
) -> sqlx::Result<Check> {
    let row: Option<(Uuid, Vec<u8>)> = sqlx::query_as(
        "SELECT id, code_hash FROM email_codes
         WHERE email = $1 AND purpose = $2 AND used_at IS NULL AND expires_at > now()
         ORDER BY sent_at DESC LIMIT 1
         FOR UPDATE",
    )
    .bind(email)
    .bind(purpose.as_str())
    .fetch_optional(&mut *conn)
    .await?;
    let Some((id, stored)) = row else {
        return Ok(Check::Missing);
    };
    if crypto::constant_time_eq(&stored, &code_hash(id, code)) {
        sqlx::query("UPDATE email_codes SET used_at = now() WHERE id = $1")
            .bind(id)
            .execute(&mut *conn)
            .await?;
        return Ok(Check::Ok);
    }
    sqlx::query(
        "UPDATE email_codes SET attempts = attempts + 1,
                used_at = CASE WHEN attempts + 1 >= $2 THEN now() ELSE NULL END
         WHERE id = $1",
    )
    .bind(id)
    .bind(MAX_ATTEMPTS)
    .execute(&mut *conn)
    .await?;
    Ok(Check::Wrong)
}

/// Mã phải đúng 6 chữ số (kiểm trước khi đụng DB).
pub fn looks_valid(code: &str) -> bool {
    code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit())
}
