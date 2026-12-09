//! Cấp / thu quyền admin — **chỉ** bằng lệnh trên máy chủ, không có API:
//! `crewmate-server admin grant|revoke <email>` (dev: `npm run admin -- grant <email>`).

use anyhow::{Context, bail};
use crewmate_audit::{self as audit, Actor, Event};
use crewmate_identity::normalize_email;
use crewmate_kernel::ids::UserId;
use serde_json::json;
use sqlx::PgPool;

/// Đặt / bỏ vai admin cho tài khoản `email`. Trả câu báo kết quả.
pub async fn set_admin(db: &PgPool, email: &str, admin: bool) -> anyhow::Result<String> {
    let email = normalize_email(email).map_err(|_| anyhow::anyhow!("email không hợp lệ"))?;
    let mut tx = db.begin().await?;
    let row: Option<(UserId, String, Option<chrono::DateTime<chrono::Utc>>)> = sqlx::query_as(
        "SELECT id, system_role, email_verified_at FROM users WHERE email = $1 FOR UPDATE",
    )
    .bind(&email)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((id, role, verified)) = row else {
        bail!("không có tài khoản {email}");
    };
    if admin && verified.is_none() {
        bail!("tài khoản {email} chưa xác minh email");
    }
    let target = if admin { "admin" } else { "user" };
    if role == target {
        return Ok(format!("{email} đã là {target}, không đổi gì."));
    }
    sqlx::query("UPDATE users SET system_role = $2, updated_at = now() WHERE id = $1")
        .bind(id)
        .bind(target)
        .execute(&mut *tx)
        .await?;
    audit::record(
        &mut *tx,
        Event::new(
            Actor::System,
            if admin { "admin.grant" } else { "admin.revoke" },
        )
        .target("user", id.0)
        .changes(json!({ "email": email })),
    )
    .await
    .context("ghi nhật ký")?;
    tx.commit().await?;
    Ok(if admin {
        format!("Đã cấp quyền admin cho {email}. Phiên admin hết hạn sau 30 phút không hoạt động.")
    } else {
        format!("Đã thu quyền admin của {email}.")
    })
}
