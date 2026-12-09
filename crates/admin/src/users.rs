//! Admin: danh sách người dùng, chi tiết, khoá / mở.

use axum::{
    Json,
    extract::{
        Path, Query, State,
        rejection::{PathRejection, QueryRejection},
    },
    http::StatusCode,
};
use chrono::{DateTime, Utc};
use crewmate_audit::{self as audit, Actor, Event};
use crewmate_identity::CurrentUser;
use crewmate_kernel::{
    ApiError, ApiResult,
    error::ErrorBody,
    http::ClientInfo,
    ids::{ChainId, UserId},
};
use crewmate_org::Org;
use serde::Serialize;
use serde_json::json;
use utoipa::ToSchema;

use crate::{ListQuery, PAGE_SIZE, PageInfo};

#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct AdminUserView {
    pub id: UserId,
    pub email: String,
    pub name: String,
    /// `admin` | `user`.
    pub system_role: String,
    /// `active` | `locked`.
    pub status: String,
    pub email_verified: bool,
    pub last_login_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    /// Số chuỗi làm chủ.
    pub owned_chains: i64,
    /// Số chuỗi tham gia (không phải chủ).
    pub joined_chains: i64,
}

#[derive(Serialize, ToSchema)]
pub struct AdminUserPage {
    pub items: Vec<AdminUserView>,
    pub page: PageInfo,
}

/// 1 chuỗi người dùng làm chủ / tham gia.
#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct UserChainView {
    pub chain_id: ChainId,
    pub chain_name: String,
    pub is_owner: bool,
    /// Trạng thái thành viên: `active` | `removed`.
    pub member_status: String,
    /// `active` | `locked`.
    pub chain_status: String,
}

#[derive(Serialize, ToSchema)]
pub struct AdminUserDetail {
    pub user: AdminUserView,
    pub chains: Vec<UserChainView>,
}

#[derive(sqlx::FromRow)]
struct UserRow {
    #[sqlx(flatten)]
    view: AdminUserView,
    total: i64,
}

macro_rules! user_select {
    () => {
        "SELECT u.id, u.email, u.name, u.system_role, u.status,
             u.email_verified_at IS NOT NULL AS email_verified, u.last_login_at, u.created_at,
             (SELECT count(*) FROM members m WHERE m.user_id = u.id AND m.is_owner) AS owned_chains,
             (SELECT count(*) FROM members m
              WHERE m.user_id = u.id AND NOT m.is_owner AND m.status = 'active') AS joined_chains"
    };
}

fn bad_query() -> ApiError {
    ApiError::bad_request("invalid_query", "Tham số sai.")
}

/// Danh sách người dùng (mới nhất trước), tìm theo email / tên.
#[utoipa::path(get, path = "/api/admin/users", tag = "admin", operation_id = "admin_list_users", params(ListQuery),
    responses((status = 200, body = AdminUserPage), (status = 404, body = ErrorBody)))]
pub async fn list_users(
    State(org): State<Org>,
    query: Result<Query<ListQuery>, QueryRejection>,
) -> ApiResult<Json<AdminUserPage>> {
    let Query(q) = query.map_err(|_| bad_query())?;
    let rows: Vec<UserRow> = sqlx::query_as(concat!(
        user_select!(),
        ", count(*) OVER () AS total
         FROM users u
         WHERE $1::text IS NULL OR u.email ILIKE $1 ESCAPE '\\' OR u.name ILIKE $1 ESCAPE '\\'
         ORDER BY u.created_at DESC, u.id
         LIMIT $2 OFFSET $3"
    ))
    .bind(q.pattern())
    .bind(PAGE_SIZE)
    .bind(q.offset())
    .fetch_all(org.db())
    .await?;
    let total = rows.first().map_or(0, |r| r.total);
    Ok(Json(AdminUserPage {
        items: rows.into_iter().map(|r| r.view).collect(),
        page: PageInfo::new(&q, total),
    }))
}

fn user_path(path: Result<Path<UserId>, PathRejection>) -> ApiResult<UserId> {
    path.map(|Path(id)| id).map_err(|_| ApiError::not_found())
}

/// Chi tiết người dùng + các chuỗi của họ (tên, vai). Không có nội dung của chuỗi.
#[utoipa::path(get, path = "/api/admin/users/{user_id}", tag = "admin", operation_id = "admin_get_user",
    params(("user_id" = UserId, Path)),
    responses((status = 200, body = AdminUserDetail), (status = 404, body = ErrorBody)))]
pub async fn get_user(
    State(org): State<Org>,
    path: Result<Path<UserId>, PathRejection>,
) -> ApiResult<Json<AdminUserDetail>> {
    let id = user_path(path)?;
    let user: AdminUserView =
        sqlx::query_as(concat!(user_select!(), " FROM users u WHERE u.id = $1"))
            .bind(id)
            .fetch_optional(org.db())
            .await?
            .ok_or_else(ApiError::not_found)?;
    let chains: Vec<UserChainView> = sqlx::query_as(
        "SELECT c.id AS chain_id, c.name AS chain_name, m.is_owner, m.status AS member_status,
             c.status AS chain_status
         FROM members m JOIN chains c ON c.id = m.chain_id
         WHERE m.user_id = $1
         ORDER BY m.is_owner DESC, c.name",
    )
    .bind(id)
    .fetch_all(org.db())
    .await?;
    Ok(Json(AdminUserDetail { user, chains }))
}

/// Khoá người dùng: huỷ mọi phiên ngay, không đăng nhập được nữa. Chuỗi họ làm chủ vẫn chạy.
/// Không khoá được chính mình / admin khác (thu quyền admin bằng CLI trước) → 409.
#[utoipa::path(post, path = "/api/admin/users/{user_id}/lock", tag = "admin", operation_id = "admin_lock_user",
    params(("user_id" = UserId, Path)),
    responses((status = 204), (status = 403, description = "`reauth_required`", body = ErrorBody),
              (status = 404, body = ErrorBody), (status = 409, body = ErrorBody)))]
pub async fn lock_user(
    State(org): State<Org>,
    admin: CurrentUser,
    client: ClientInfo,
    path: Result<Path<UserId>, PathRejection>,
) -> ApiResult<StatusCode> {
    set_status(org, admin, client, user_path(path)?, true).await
}

/// Mở khoá người dùng.
#[utoipa::path(post, path = "/api/admin/users/{user_id}/unlock", tag = "admin", operation_id = "admin_unlock_user",
    params(("user_id" = UserId, Path)),
    responses((status = 204), (status = 403, description = "`reauth_required`", body = ErrorBody),
              (status = 404, body = ErrorBody)))]
pub async fn unlock_user(
    State(org): State<Org>,
    admin: CurrentUser,
    client: ClientInfo,
    path: Result<Path<UserId>, PathRejection>,
) -> ApiResult<StatusCode> {
    set_status(org, admin, client, user_path(path)?, false).await
}

async fn set_status(
    org: Org,
    admin: CurrentUser,
    client: ClientInfo,
    id: UserId,
    lock: bool,
) -> ApiResult<StatusCode> {
    admin.require_recent_auth()?;
    if lock && id == admin.user_id {
        return Err(ApiError::conflict(
            "cannot_lock_self",
            "Không tự khoá tài khoản của mình được.",
        ));
    }
    let mut tx = org.db().begin().await?;
    let row: Option<(String, String, String)> =
        sqlx::query_as("SELECT email, system_role, status FROM users WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
    let (email, role, status) = row.ok_or_else(ApiError::not_found)?;
    if lock && role == "admin" {
        return Err(ApiError::conflict(
            "cannot_lock_admin",
            "Không khoá được admin. Thu quyền admin bằng lệnh CLI trước.",
        ));
    }
    let target = if lock { "locked" } else { "active" };
    if status == target {
        return Ok(StatusCode::NO_CONTENT);
    }
    sqlx::query("UPDATE users SET status = $2, updated_at = now() WHERE id = $1")
        .bind(id)
        .bind(target)
        .execute(&mut *tx)
        .await?;
    let revoked = if lock {
        crewmate_identity::revoke_all_sessions(&mut *tx, id).await?
    } else {
        0
    };
    audit::record(
        &mut *tx,
        Event::new(
            Actor::Admin(admin.user_id),
            if lock {
                "admin.user.lock"
            } else {
                "admin.user.unlock"
            },
        )
        .target("user", id.0)
        .changes(json!({ "email": email, "sessions_revoked": revoked }))
        .ip(client.ip_string()),
    )
    .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
