//! API quản trị hệ thống: người dùng, chuỗi, nhật ký admin; lệnh CLI cấp / thu quyền admin.
//! Đặc tả: `docs/09-core.md` mục 11. AI chung nằm ở crate `ai` (`/api/admin/ai`).
//!
//! - Mọi route `Access::Admin`: không phải admin (kể cả chưa đăng nhập) → 404.
//! - Việc đổi dữ liệu cần xác nhận lại mật khẩu (`require_recent_auth`) và ghi nhật ký `admin.*`.
//! - Không có route đọc nội dung của chuỗi (tin nhắn, tri thức, nhật ký agent); không xoá người dùng / chuỗi;
//!   không đăng nhập thay người dùng.

mod audit_log;
mod chains;
pub mod cli;
mod users;

use axum::{
    extract::FromRef,
    routing::{get, post},
};
use crewmate_identity::{Access, ApiRouter};
use crewmate_org::Org;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, OpenApi, ToSchema};

pub use audit_log::{AdminAuditEntry, AdminAuditPage};
pub use chains::{AdminChainPage, AdminChainView};
pub use users::{AdminUserDetail, AdminUserPage, AdminUserView, UserChainView};

const PAGE_SIZE: i64 = 50;

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ListQuery {
    /// Tìm theo email / tên.
    pub q: Option<String>,
    /// Trang, từ 1.
    pub page: Option<i64>,
}

impl ListQuery {
    /// Mẫu `ILIKE` (đã thoát `%`, `_`, `\`); trống → `None`.
    fn pattern(&self) -> Option<String> {
        let q = self.q.as_deref()?.trim();
        if q.is_empty() {
            return None;
        }
        let q: String = q.chars().take(100).collect();
        let escaped = q
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_");
        Some(format!("%{escaped}%"))
    }

    fn page(&self) -> i64 {
        self.page.unwrap_or(1).clamp(1, 10_000)
    }

    fn offset(&self) -> i64 {
        (self.page() - 1) * PAGE_SIZE
    }
}

/// Phân trang chung.
#[derive(Serialize, ToSchema)]
pub struct PageInfo {
    pub page: i64,
    pub page_size: i64,
    pub total: i64,
}

impl PageInfo {
    fn new(q: &ListQuery, total: i64) -> Self {
        Self {
            page: q.page(),
            page_size: PAGE_SIZE,
            total,
        }
    }
}

pub fn routes<S>() -> ApiRouter<S>
where
    S: Clone + Send + Sync + 'static,
    Org: FromRef<S>,
{
    ApiRouter::new()
        .route("/admin/users", Access::Admin, get(users::list_users))
        .route(
            "/admin/users/{user_id}",
            Access::Admin,
            get(users::get_user),
        )
        .route(
            "/admin/users/{user_id}/lock",
            Access::Admin,
            post(users::lock_user),
        )
        .route(
            "/admin/users/{user_id}/unlock",
            Access::Admin,
            post(users::unlock_user),
        )
        .route("/admin/chains", Access::Admin, get(chains::list_chains))
        .route(
            "/admin/chains/{chain_id}/lock",
            Access::Admin,
            post(chains::lock_chain),
        )
        .route(
            "/admin/chains/{chain_id}/unlock",
            Access::Admin,
            post(chains::unlock_chain),
        )
        .route("/admin/audit", Access::Admin, get(audit_log::list_audit))
}

#[derive(OpenApi)]
#[openapi(
    paths(
        users::list_users,
        users::get_user,
        users::lock_user,
        users::unlock_user,
        chains::list_chains,
        chains::lock_chain,
        chains::unlock_chain,
        audit_log::list_audit,
    ),
    tags((name = "admin", description = "Quản trị hệ thống"))
)]
pub struct ApiDoc;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_pattern_escapes_wildcards() {
        let q = |s: &str| ListQuery {
            q: Some(s.into()),
            page: None,
        };
        assert_eq!(q(" an ").pattern().as_deref(), Some("%an%"));
        assert_eq!(q("50%_x").pattern().as_deref(), Some("%50\\%\\_x%"));
        assert_eq!(q("  ").pattern(), None);
        let p = ListQuery {
            q: None,
            page: Some(3),
        };
        assert_eq!(p.offset(), 100);
        assert_eq!(
            ListQuery {
                q: None,
                page: Some(-1)
            }
            .page(),
            1
        );
    }
}
