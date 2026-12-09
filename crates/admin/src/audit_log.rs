//! Admin: nhật ký thao tác admin (khoá / mở, AI chung, cấp / thu quyền admin bằng CLI).

use axum::{
    Json,
    extract::{Query, State, rejection::QueryRejection},
};
use chrono::{DateTime, Utc};
use crewmate_kernel::{ApiError, ApiResult, error::ErrorBody};
use crewmate_org::Org;
use serde::Serialize;
use serde_json::Value;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{ListQuery, PAGE_SIZE, PageInfo};

#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct AdminAuditEntry {
    pub id: Uuid,
    /// `admin` | `system` (lệnh CLI).
    pub actor_kind: String,
    pub actor_name: Option<String>,
    pub actor_email: Option<String>,
    /// Vd `admin.user.lock`, `admin.ai.update`.
    pub action: String,
    pub target_type: Option<String>,
    pub target_id: Option<Uuid>,
    /// Email người dùng / tên chuỗi bị tác động.
    pub target_label: Option<String>,
    pub changes: Value,
    pub ip: Option<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Serialize, ToSchema)]
pub struct AdminAuditPage {
    pub items: Vec<AdminAuditEntry>,
    pub page: PageInfo,
}

#[derive(sqlx::FromRow)]
struct Row {
    #[sqlx(flatten)]
    entry: AdminAuditEntry,
    total: i64,
}

/// Nhật ký thao tác admin, mới nhất trước. `q` tìm theo mã hành động (vd `user.lock`).
#[utoipa::path(get, path = "/api/admin/audit", tag = "admin", operation_id = "admin_list_audit", params(ListQuery),
    responses((status = 200, body = AdminAuditPage), (status = 404, body = ErrorBody)))]
pub async fn list_audit(
    State(org): State<Org>,
    query: Result<Query<ListQuery>, QueryRejection>,
) -> ApiResult<Json<AdminAuditPage>> {
    let Query(q) = query.map_err(|_| ApiError::bad_request("invalid_query", "Tham số sai."))?;
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT l.id, l.actor_kind, au.name AS actor_name, au.email AS actor_email, l.action,
             l.target_type, l.target_id,
             CASE l.target_type
                 WHEN 'user' THEN (SELECT tu.email FROM users tu WHERE tu.id = l.target_id)
                 WHEN 'chain' THEN (SELECT tc.name FROM chains tc WHERE tc.id = l.target_id)
             END AS target_label,
             l.changes, l.ip, l.created_at, count(*) OVER () AS total
         FROM audit_log l
         LEFT JOIN users au ON l.actor_kind = 'admin' AND au.id = l.actor_id
         WHERE (l.actor_kind = 'admin' OR l.action LIKE 'admin.%')
           AND ($1::text IS NULL OR l.action ILIKE $1 ESCAPE '\\')
         ORDER BY l.created_at DESC, l.id DESC
         LIMIT $2 OFFSET $3",
    )
    .bind(q.pattern())
    .bind(PAGE_SIZE)
    .bind(q.offset())
    .fetch_all(org.db())
    .await?;
    let total = rows.first().map_or(0, |r| r.total);
    Ok(Json(AdminAuditPage {
        items: rows.into_iter().map(|r| r.entry).collect(),
        page: PageInfo::new(&q, total),
    }))
}
