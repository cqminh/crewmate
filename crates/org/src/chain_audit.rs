//! Nhật ký của chuỗi cho chủ chuỗi (Cài đặt → Nhật ký). Đặc tả: `docs/09-core.md` mục 12.

use axum::{
    Json,
    extract::{Query, State, rejection::QueryRejection},
};
use chrono::{DateTime, Utc};
use crewmate_kernel::{ApiError, ApiResult, error::ErrorBody, ids::ChainId};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::{ChainCtx, Org};

const MAX_LIMIT: i64 = 100;

#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct ChainAuditEntry {
    pub id: Uuid,
    /// `user` | `member` | `admin` | `system`.
    pub actor_kind: String,
    /// Tên thành viên / người dùng; admin hệ thống không hiện tên.
    pub actor_name: Option<String>,
    /// Vd `app.install`, `knowledge.doc.update`, `admin.chain.lock`.
    pub action: String,
    pub target_type: Option<String>,
    pub target_id: Option<Uuid>,
    pub changes: Value,
    pub created_at: DateTime<Utc>,
}

#[derive(Serialize, ToSchema)]
pub struct ChainAuditPage {
    pub items: Vec<ChainAuditEntry>,
    /// Truyền vào `before` để lấy trang tiếp; trống = hết.
    pub next_before: Option<Uuid>,
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ChainAuditQuery {
    /// Lấy các dòng cũ hơn dòng này.
    pub before: Option<Uuid>,
    /// Số dòng, mặc định 50, tối đa 100.
    pub limit: Option<i64>,
}

/// Nhật ký thao tác trong chuỗi, mới nhất trước (chỉ chủ chuỗi).
#[utoipa::path(get, path = "/api/chains/{chain_id}/audit", tag = "org",
    params(("chain_id" = ChainId, Path), ChainAuditQuery),
    responses((status = 200, body = ChainAuditPage), (status = 400, body = ErrorBody),
              (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn list_chain_audit(
    State(org): State<Org>,
    ctx: ChainCtx,
    query: Result<Query<ChainAuditQuery>, QueryRejection>,
) -> ApiResult<Json<ChainAuditPage>> {
    ctx.require_owner()?;
    let Query(q) = query.map_err(|_| ApiError::bad_request("invalid_query", "Tham số sai."))?;
    let limit = q.limit.unwrap_or(50).clamp(1, MAX_LIMIT);
    // id là UUID v7 (theo thời gian) → phân trang theo id.
    let items: Vec<ChainAuditEntry> = sqlx::query_as(
        "SELECT l.id, l.actor_kind,
             CASE l.actor_kind
                 WHEN 'member' THEN (SELECT m.display_name FROM members m
                                     WHERE m.chain_id = l.chain_id AND m.id = l.actor_id)
                 WHEN 'user' THEN (SELECT u.name FROM users u WHERE u.id = l.actor_id)
             END AS actor_name,
             l.action, l.target_type, l.target_id, l.changes, l.created_at
         FROM audit_log l
         WHERE l.chain_id = $1 AND ($2::uuid IS NULL OR l.id < $2)
         ORDER BY l.id DESC
         LIMIT $3",
    )
    .bind(ctx.chain_id)
    .bind(q.before)
    .bind(limit)
    .fetch_all(org.db())
    .await?;
    let next_before = (items.len() as i64 == limit)
        .then(|| items.last().map(|e| e.id))
        .flatten();
    Ok(Json(ChainAuditPage { items, next_before }))
}
