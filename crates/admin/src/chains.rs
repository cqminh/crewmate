//! Admin: danh sách chuỗi (chỉ số liệu tổng, không có nội dung), khoá / mở chuỗi.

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

#[derive(Serialize, ToSchema)]
pub struct AdminChainView {
    pub id: ChainId,
    pub name: String,
    pub owner_user_id: UserId,
    pub owner_name: String,
    pub owner_email: String,
    pub niche_name: String,
    /// Chi nhánh đang mở.
    pub branch_count: i64,
    /// Thành viên người đang hoạt động (gồm chủ).
    pub member_count: i64,
    pub agent_count: i64,
    /// Tên các app nghiệp vụ đang bật (app lõi luôn bật, không liệt kê).
    pub apps: Vec<String>,
    /// Lượng dùng AI tháng này (giờ VN).
    pub ai_calls_this_month: i64,
    pub ai_replies_this_month: i64,
    pub ai_tokens_this_month: i64,
    /// `active` | `locked`.
    pub status: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Serialize, ToSchema)]
pub struct AdminChainPage {
    pub items: Vec<AdminChainView>,
    pub page: PageInfo,
}

#[derive(sqlx::FromRow)]
struct ChainRow {
    id: ChainId,
    name: String,
    owner_user_id: UserId,
    owner_name: String,
    owner_email: String,
    niche_key: String,
    branch_count: i64,
    member_count: i64,
    agent_count: i64,
    apps: Vec<String>,
    ai_calls: i64,
    ai_replies: i64,
    ai_tokens: i64,
    status: String,
    created_at: DateTime<Utc>,
    total: i64,
}

/// Danh sách chuỗi (mới nhất trước), tìm theo tên chuỗi / email chủ.
#[utoipa::path(get, path = "/api/admin/chains", tag = "admin", operation_id = "admin_list_chains", params(ListQuery),
    responses((status = 200, body = AdminChainPage), (status = 404, body = ErrorBody)))]
pub async fn list_chains(
    State(org): State<Org>,
    query: Result<Query<ListQuery>, QueryRejection>,
) -> ApiResult<Json<AdminChainPage>> {
    let Query(q) = query.map_err(|_| ApiError::bad_request("invalid_query", "Tham số sai."))?;
    let rows: Vec<ChainRow> = sqlx::query_as(
        "SELECT c.id, c.name, ou.id AS owner_user_id, ou.name AS owner_name, ou.email AS owner_email,
             c.niche_key, c.status, c.created_at,
             (SELECT count(*) FROM branches b WHERE b.chain_id = c.id AND b.status = 'open') AS branch_count,
             (SELECT count(*) FROM members m
              WHERE m.chain_id = c.id AND m.kind = 'human' AND m.status = 'active') AS member_count,
             (SELECT count(*) FROM members m
              WHERE m.chain_id = c.id AND m.kind = 'agent' AND m.status <> 'removed') AS agent_count,
             ARRAY(SELECT a.app_id FROM chain_apps a
                   WHERE a.chain_id = c.id AND a.status = 'enabled' ORDER BY a.installed_at) AS apps,
             coalesce(us.calls, 0) AS ai_calls, coalesce(us.replies, 0) AS ai_replies,
             coalesce(us.tokens, 0) AS ai_tokens,
             count(*) OVER () AS total
         FROM chains c
         JOIN members o ON o.chain_id = c.id AND o.is_owner
         JOIN users ou ON ou.id = o.user_id
         LEFT JOIN LATERAL (
             SELECT sum(u.calls)::bigint AS calls, sum(u.replies)::bigint AS replies,
                 sum(u.tokens_in + u.tokens_out)::bigint AS tokens
             FROM ai_usage u
             WHERE u.chain_id = c.id
               AND u.month = date_trunc('month', now() AT TIME ZONE 'Asia/Ho_Chi_Minh')::date
         ) us ON true
         WHERE $1::text IS NULL OR c.name ILIKE $1 ESCAPE '\\' OR ou.email ILIKE $1 ESCAPE '\\'
         ORDER BY c.created_at DESC, c.id
         LIMIT $2 OFFSET $3",
    )
    .bind(q.pattern())
    .bind(PAGE_SIZE)
    .bind(q.offset())
    .fetch_all(org.db())
    .await?;
    let total = rows.first().map_or(0, |r| r.total);
    let catalog = org.catalog();
    let items = rows
        .into_iter()
        .map(|r| AdminChainView {
            niche_name: catalog
                .niche(&r.niche_key)
                .map_or_else(|| r.niche_key.clone(), |n| n.name.to_owned()),
            apps: r
                .apps
                .iter()
                .filter_map(|id| catalog.manifest(id))
                .filter(|m| !m.core)
                .map(|m| m.name.to_owned())
                .collect(),
            id: r.id,
            name: r.name,
            owner_user_id: r.owner_user_id,
            owner_name: r.owner_name,
            owner_email: r.owner_email,
            branch_count: r.branch_count,
            member_count: r.member_count,
            agent_count: r.agent_count,
            ai_calls_this_month: r.ai_calls,
            ai_replies_this_month: r.ai_replies,
            ai_tokens_this_month: r.ai_tokens,
            status: r.status,
            created_at: r.created_at,
        })
        .collect();
    Ok(Json(AdminChainPage {
        items,
        page: PageInfo::new(&q, total),
    }))
}

fn chain_path(path: Result<Path<ChainId>, PathRejection>) -> ApiResult<ChainId> {
    path.map(|Path(id)| id).map_err(|_| ApiError::not_found())
}

/// Khoá chuỗi: không ai vào được (423), agent dừng; dữ liệu giữ nguyên.
#[utoipa::path(post, path = "/api/admin/chains/{chain_id}/lock", tag = "admin", operation_id = "admin_lock_chain",
    params(("chain_id" = ChainId, Path)),
    responses((status = 204), (status = 403, description = "`reauth_required`", body = ErrorBody),
              (status = 404, body = ErrorBody)))]
pub async fn lock_chain(
    State(org): State<Org>,
    admin: CurrentUser,
    client: ClientInfo,
    path: Result<Path<ChainId>, PathRejection>,
) -> ApiResult<StatusCode> {
    set_status(org, admin, client, chain_path(path)?, true).await
}

/// Mở khoá chuỗi.
#[utoipa::path(post, path = "/api/admin/chains/{chain_id}/unlock", tag = "admin", operation_id = "admin_unlock_chain",
    params(("chain_id" = ChainId, Path)),
    responses((status = 204), (status = 403, description = "`reauth_required`", body = ErrorBody),
              (status = 404, body = ErrorBody)))]
pub async fn unlock_chain(
    State(org): State<Org>,
    admin: CurrentUser,
    client: ClientInfo,
    path: Result<Path<ChainId>, PathRejection>,
) -> ApiResult<StatusCode> {
    set_status(org, admin, client, chain_path(path)?, false).await
}

async fn set_status(
    org: Org,
    admin: CurrentUser,
    client: ClientInfo,
    id: ChainId,
    lock: bool,
) -> ApiResult<StatusCode> {
    admin.require_recent_auth()?;
    let mut tx = org.db().begin().await?;
    let row: Option<(String, String)> =
        sqlx::query_as("SELECT name, status FROM chains WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
    let (name, status) = row.ok_or_else(ApiError::not_found)?;
    let target = if lock { "locked" } else { "active" };
    if status == target {
        return Ok(StatusCode::NO_CONTENT);
    }
    sqlx::query("UPDATE chains SET status = $2, updated_at = now() WHERE id = $1")
        .bind(id)
        .bind(target)
        .execute(&mut *tx)
        .await?;
    audit::record(
        &mut *tx,
        Event::new(
            Actor::Admin(admin.user_id),
            if lock {
                "admin.chain.lock"
            } else {
                "admin.chain.unlock"
            },
        )
        .chain(id)
        .target("chain", id.0)
        .changes(json!({ "name": name }))
        .ip(client.ip_string()),
    )
    .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
