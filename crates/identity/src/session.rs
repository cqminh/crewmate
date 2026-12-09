//! Phiên đăng nhập web: token mờ trong cookie HttpOnly, DB chỉ lưu sha256.

use axum::http::{HeaderMap, HeaderValue, header};
use chrono::{DateTime, Utc};
use crewmate_kernel::{crypto, http::ClientInfo, ids::UserId};
use sqlx::{PgExecutor, PgPool};
use uuid::Uuid;

use crate::{CurrentUser, SystemRole};

/// Không hoạt động quá 7 ngày → hết phiên.
pub const IDLE_DAYS: i32 = 7;
/// Tối đa 30 ngày kể từ lúc đăng nhập.
pub const ABSOLUTE_DAYS: i32 = 30;
/// Phiên của admin hệ thống ngắn hơn: không hoạt động 30 phút / tối đa 12 giờ.
pub const ADMIN_IDLE_MINUTES: i32 = 30;
pub const ADMIN_ABSOLUTE_HOURS: i32 = 12;

#[derive(Debug, Clone)]
pub struct CookieSettings {
    /// `__Host-cm_sid` khi https (trình duyệt bắt buộc Secure + Path=/ + không Domain), `cm_sid` khi dev http.
    pub name: &'static str,
    pub secure: bool,
}

impl CookieSettings {
    pub fn new(https: bool) -> Self {
        Self {
            name: if https { "__Host-cm_sid" } else { "cm_sid" },
            secure: https,
        }
    }

    pub fn set(&self, token: &str) -> HeaderValue {
        let secure = if self.secure { "; Secure" } else { "" };
        let max_age = i64::from(ABSOLUTE_DAYS) * 86_400;
        HeaderValue::from_str(&format!(
            "{}={token}; Path=/; HttpOnly; SameSite=Lax; Max-Age={max_age}{secure}",
            self.name
        ))
        .expect("token base64url hợp lệ trong header")
    }

    pub fn clear(&self) -> HeaderValue {
        let secure = if self.secure { "; Secure" } else { "" };
        HeaderValue::from_str(&format!(
            "{}=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0{secure}",
            self.name
        ))
        .expect("header hợp lệ")
    }

    /// Đọc token từ header `Cookie`. Token của mình luôn 43 ký tự base64url; khác thì bỏ qua.
    pub fn read(&self, headers: &HeaderMap) -> Option<String> {
        headers
            .get_all(header::COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .flat_map(|v| v.split(';'))
            .filter_map(|pair| pair.trim().split_once('='))
            .find(|(k, _)| *k == self.name)
            .map(|(_, v)| v.to_owned())
            .filter(|v| {
                v.len() == 43
                    && v.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            })
    }
}

fn token_hash(token: &str) -> Vec<u8> {
    crypto::sha256(&[token.as_bytes()])
}

/// Tạo phiên mới (luôn token mới — chống cố định phiên). Trả (id phiên, token cho cookie).
pub async fn create<'e>(
    db: impl PgExecutor<'e>,
    user_id: UserId,
    client: &ClientInfo,
) -> sqlx::Result<(Uuid, String)> {
    let token = crypto::random_token();
    let id = Uuid::now_v7();
    let ua: Option<String> = client
        .user_agent
        .as_deref()
        .map(|s| s.chars().take(300).collect());
    sqlx::query(
        "INSERT INTO sessions (id, token_hash, user_id, expires_at, user_agent, ip)
         VALUES ($1, $2, $3, now() + make_interval(days => $4), $5, $6)",
    )
    .bind(id)
    .bind(token_hash(&token))
    .bind(user_id)
    .bind(ABSOLUTE_DAYS)
    .bind(ua)
    .bind(client.ip.map(|ip| ip.to_string()))
    .execute(db)
    .await?;
    Ok((id, token))
}

#[derive(sqlx::FromRow)]
struct SessionRow {
    id: Uuid,
    user_id: UserId,
    last_seen_at: DateTime<Utc>,
    reauth_at: DateTime<Utc>,
    email: String,
    name: String,
    system_role: String,
}

/// Tìm người dùng của token. Hết hạn / không hoạt động quá lâu / user bị khoá → `None`.
/// Admin hệ thống dùng hạn ngắn hơn ([`ADMIN_IDLE_MINUTES`], [`ADMIN_ABSOLUTE_HOURS`]).
pub async fn lookup(db: &PgPool, token: &str) -> sqlx::Result<Option<CurrentUser>> {
    let row: Option<SessionRow> = sqlx::query_as(
        "SELECT s.id, s.user_id, s.last_seen_at, s.reauth_at, u.email, u.name, u.system_role
         FROM sessions s JOIN users u ON u.id = s.user_id
         WHERE s.token_hash = $1
           AND s.expires_at > now()
           AND s.last_seen_at > now() - make_interval(days => $2)
           AND u.status = 'active'
           AND (u.system_role <> 'admin'
                OR (s.last_seen_at > now() - make_interval(mins => $3)
                    AND s.created_at > now() - make_interval(hours => $4)))",
    )
    .bind(token_hash(token))
    .bind(IDLE_DAYS)
    .bind(ADMIN_IDLE_MINUTES)
    .bind(ADMIN_ABSOLUTE_HOURS)
    .fetch_optional(db)
    .await?;
    let Some(row) = row else { return Ok(None) };

    // Cập nhật "lần dùng cuối" tối đa 1 lần / phút để đỡ ghi DB.
    if Utc::now() - row.last_seen_at > chrono::Duration::seconds(60) {
        sqlx::query("UPDATE sessions SET last_seen_at = now() WHERE id = $1")
            .bind(row.id)
            .execute(db)
            .await?;
    }
    Ok(Some(CurrentUser {
        user_id: row.user_id,
        session_id: row.id,
        email: row.email,
        name: row.name,
        system_role: SystemRole::from_db(&row.system_role),
        reauth_at: row.reauth_at,
    }))
}

/// Huỷ mọi phiên của user, trừ `keep` (nếu có).
pub async fn revoke_all<'e>(
    db: impl PgExecutor<'e>,
    user_id: UserId,
    keep: Option<Uuid>,
) -> sqlx::Result<u64> {
    let r = sqlx::query("DELETE FROM sessions WHERE user_id = $1 AND id IS DISTINCT FROM $2")
        .bind(user_id)
        .bind(keep)
        .execute(db)
        .await?;
    Ok(r.rows_affected())
}

pub async fn revoke<'e>(db: impl PgExecutor<'e>, id: Uuid) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM sessions WHERE id = $1")
        .bind(id)
        .execute(db)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cookie_roundtrip() {
        let c = CookieSettings::new(true);
        let token = crypto::random_token();
        let set = c.set(&token);
        let set = set.to_str().unwrap();
        assert!(set.starts_with("__Host-cm_sid="));
        assert!(set.contains("HttpOnly") && set.contains("SameSite=Lax") && set.contains("Secure"));

        let mut h = HeaderMap::new();
        h.insert(
            header::COOKIE,
            HeaderValue::from_str(&format!("a=1; __Host-cm_sid={token}; b=2")).unwrap(),
        );
        assert_eq!(c.read(&h).as_deref(), Some(token.as_str()));

        h.insert(
            header::COOKIE,
            HeaderValue::from_static("__Host-cm_sid=ngan"),
        );
        assert_eq!(c.read(&h), None);
        assert!(
            !CookieSettings::new(false)
                .set(&token)
                .to_str()
                .unwrap()
                .contains("Secure")
        );
    }
}
