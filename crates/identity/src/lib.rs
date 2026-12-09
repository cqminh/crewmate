//! Tài khoản, đăng nhập, phiên, mức bảo vệ route. Đặc tả: `docs/09-core.md` mục 3.

mod codes;
mod guard;
mod handlers;
mod mails;
mod password;
mod session;

use std::{sync::Arc, time::Duration};

use axum::{extract::FromRef, http::StatusCode};
use chrono::{DateTime, Utc};
use crewmate_kernel::{ApiError, ApiResult, Config, ids::UserId, mail::Mailer, ratelimit};
use serde::Serialize;
use sqlx::{PgPool, migrate::Migrator};
use utoipa::{OpenApi, ToSchema};
use uuid::Uuid;

pub use codes::CodePurpose;
pub use guard::{Access, ApiRouter, CHAIN_PREFIX, RouteInfo, resolve_principal};
pub use handlers::{MeResponse, MessageResponse, SessionView, UserView, normalize_email};
pub use session::CookieSettings;

/// Huỷ mọi phiên của user (vd admin khoá tài khoản): có tác dụng ở request tiếp theo.
pub async fn revoke_all_sessions<'e>(
    db: impl sqlx::PgExecutor<'e>,
    user_id: UserId,
) -> sqlx::Result<u64> {
    session::revoke_all(db, user_id, None).await
}

pub static MIGRATOR: Migrator = sqlx::migrate!("./migrations");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum SystemRole {
    User,
    Admin,
}

impl SystemRole {
    fn from_db(s: &str) -> Self {
        if s == "admin" {
            Self::Admin
        } else {
            Self::User
        }
    }
}

/// Người đang gọi (đã đăng nhập). Lấy bằng extractor; middleware `resolve_principal` điền vào.
#[derive(Debug, Clone)]
pub struct CurrentUser {
    pub user_id: UserId,
    pub session_id: Uuid,
    pub email: String,
    pub name: String,
    pub system_role: SystemRole,
    /// Lần gần nhất nhập lại mật khẩu trong phiên này.
    pub reauth_at: DateTime<Utc>,
}

/// Xác nhận lại mật khẩu có hiệu lực trong bao lâu.
pub const REAUTH_MINUTES: i64 = 15;

impl CurrentUser {
    /// Việc nhạy cảm (mời / gỡ thành viên, key…): phải nhập lại mật khẩu trong [`REAUTH_MINUTES`] phút gần nhất.
    /// Chưa → 403 `reauth_required`; web hỏi mật khẩu (`POST /api/auth/reauth`) rồi gửi lại.
    pub fn require_recent_auth(&self) -> ApiResult<()> {
        if Utc::now() - self.reauth_at <= chrono::Duration::minutes(REAUTH_MINUTES) {
            Ok(())
        } else {
            Err(ApiError::new(
                StatusCode::FORBIDDEN,
                "reauth_required",
                "Vui lòng nhập lại mật khẩu để tiếp tục.",
            ))
        }
    }
}

/// Dịch vụ tài khoản, gắn vào state của server.
#[derive(Clone)]
pub struct Identity(Arc<Inner>);

struct Inner {
    db: PgPool,
    mailer: Arc<Mailer>,
    cookie: CookieSettings,
    dev_email_code: Option<String>,
    /// Dev: bỏ quy tắc mật khẩu.
    dev_weak_passwords: bool,
    /// Địa chỉ web để chèn link vào email (trống khi dev chưa có).
    app_url: Option<String>,
}

impl Identity {
    pub fn new(db: PgPool, config: &Config, mailer: Arc<Mailer>) -> Self {
        Self(Arc::new(Inner {
            db,
            mailer,
            cookie: CookieSettings::new(config.is_https()),
            dev_email_code: config.dev_email_code.clone(),
            dev_weak_passwords: config.dev_weak_passwords,
            app_url: config.public_base_url.clone(),
        }))
    }

    pub fn db(&self) -> &PgPool {
        &self.0.db
    }

    pub fn cookie(&self) -> &CookieSettings {
        &self.0.cookie
    }

    /// Bộ gửi email dùng chung (các crate khác gửi email qua đây).
    pub fn mailer(&self) -> &Arc<Mailer> {
        &self.0.mailer
    }

    /// Địa chỉ web để chèn link vào email.
    pub fn app_url(&self) -> Option<&str> {
        self.0.app_url.as_deref()
    }

    /// Dọn phiên hết hạn, mã email cũ, bộ đếm tần suất cũ — mỗi giờ.
    pub fn spawn_cleanup(&self) {
        let db = self.0.db.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(3600));
            loop {
                tick.tick().await;
                if let Err(e) = cleanup(&db).await {
                    tracing::warn!(error = ?e, "dọn dữ liệu đăng nhập cũ thất bại");
                }
            }
        });
    }
}

async fn cleanup(db: &PgPool) -> sqlx::Result<()> {
    sqlx::query(
        "DELETE FROM sessions
         WHERE expires_at < now() OR last_seen_at < now() - make_interval(days => $1)",
    )
    .bind(session::IDLE_DAYS)
    .execute(db)
    .await?;
    sqlx::query("DELETE FROM email_codes WHERE sent_at < now() - interval '1 day'")
        .execute(db)
        .await?;
    ratelimit::cleanup(db).await?;
    Ok(())
}

/// Route `/api/auth/*` và `/api/me`.
pub fn routes<S>() -> ApiRouter<S>
where
    S: Clone + Send + Sync + 'static,
    Identity: FromRef<S>,
{
    handlers::routes()
}

#[derive(OpenApi)]
#[openapi(
    paths(
        handlers::register,
        handlers::verify,
        handlers::login,
        handlers::logout,
        handlers::forgot,
        handlers::reset,
        handlers::resend_code,
        handlers::change_password,
        handlers::reauth,
        handlers::list_sessions,
        handlers::revoke_session,
        handlers::me,
    ),
    tags((name = "auth", description = "Tài khoản, đăng nhập, phiên"))
)]
pub struct ApiDoc;
