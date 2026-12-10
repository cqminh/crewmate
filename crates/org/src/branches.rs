//! API chi nhánh. Xem: thành viên thấy chi nhánh trong phạm vi của mình. Thêm / sửa / đóng / mở lại: chỉ chủ chuỗi.
//! Chi nhánh không xoá, chỉ đóng (đơn, lịch hẹn cũ vẫn trỏ vào).

use axum::{
    Json,
    extract::{Path, State, rejection::PathRejection},
    http::StatusCode,
};
use chrono::{DateTime, Utc};
use crewmate_audit::{self as audit, Actor, Event};
use crewmate_kernel::{
    ApiError, ApiResult,
    error::ErrorBody,
    http::ClientInfo,
    ids::{BranchId, ChainId},
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::types::Json as DbJson;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    ChainCtx, Org,
    validate::{self, DayHours},
};

/// Số chi nhánh tối đa 1 chuỗi (chặn tạo tràn lan; nâng khi cần).
const MAX_BRANCHES: i64 = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum BranchStatus {
    Open,
    Closed,
}

#[derive(Serialize, ToSchema)]
pub struct BranchView {
    pub id: BranchId,
    pub name: String,
    pub address: String,
    pub phone: Option<String>,
    /// 7 ngày, thứ Hai → Chủ nhật.
    pub opening_hours: Vec<DayHours>,
    pub status: BranchStatus,
    pub created_at: DateTime<Utc>,
}

#[derive(sqlx::FromRow)]
struct BranchRow {
    id: BranchId,
    name: String,
    address: String,
    phone: Option<String>,
    opening_hours: DbJson<Vec<DayHours>>,
    status: String,
    created_at: DateTime<Utc>,
}

impl From<BranchRow> for BranchView {
    fn from(r: BranchRow) -> Self {
        Self {
            id: r.id,
            name: r.name,
            address: r.address,
            phone: r.phone,
            opening_hours: r.opening_hours.0,
            status: if r.status == "closed" {
                BranchStatus::Closed
            } else {
                BranchStatus::Open
            },
            created_at: r.created_at,
        }
    }
}

#[derive(Deserialize, ToSchema)]
pub struct BranchInput {
    pub name: String,
    #[serde(default)]
    pub address: String,
    pub phone: Option<String>,
    /// 7 ngày, thứ Hai → Chủ nhật. Bỏ trống = 8:00–21:00 mọi ngày.
    pub opening_hours: Option<Vec<DayHours>>,
}

pub(crate) struct ValidBranch {
    pub name: String,
    pub address: String,
    pub phone: Option<String>,
    pub opening_hours: Vec<DayHours>,
}

impl BranchInput {
    pub(crate) fn validate(self) -> ApiResult<ValidBranch> {
        Ok(ValidBranch {
            name: validate::text(&self.name, "Tên chi nhánh", 100, true)?,
            address: validate::text(&self.address, "Địa chỉ", 300, false)?,
            phone: validate::phone(self.phone.as_deref())?,
            opening_hours: validate::opening_hours(
                self.opening_hours.unwrap_or_else(validate::default_hours),
            )?,
        })
    }
}

#[derive(Deserialize)]
pub struct BranchPath {
    #[allow(dead_code)]
    chain_id: ChainId,
    branch_id: BranchId,
}

/// Id sai dạng trong URL → 404 (cùng dạng lỗi JSON như mọi API).
fn branch_id(path: Result<Path<BranchPath>, PathRejection>) -> ApiResult<BranchId> {
    path.map(|Path(p)| p.branch_id)
        .map_err(|_| ApiError::not_found())
}

/// Chi nhánh trong phạm vi của tôi (gồm cả chi nhánh đã đóng).
#[utoipa::path(get, path = "/api/chains/{chain_id}/branches", tag = "org",
    params(("chain_id" = ChainId, Path)),
    responses((status = 200, body = Vec<BranchView>), (status = 401, body = ErrorBody), (status = 404, body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn list_branches(
    State(org): State<Org>,
    ctx: ChainCtx,
) -> ApiResult<Json<Vec<BranchView>>> {
    let ids: Vec<Uuid> = ctx.branch_ids.iter().map(|b| b.0).collect();
    let rows: Vec<BranchRow> = sqlx::query_as(
        "SELECT id, name, address, phone, opening_hours, status, created_at FROM branches
         WHERE chain_id = $1 AND ($2 OR id = ANY($3))
         ORDER BY status = 'closed', created_at",
    )
    .bind(ctx.chain_id)
    .bind(ctx.is_owner || ctx.all_branches)
    .bind(&ids)
    .fetch_all(org.db())
    .await?;
    Ok(Json(rows.into_iter().map(Into::into).collect()))
}

/// Thêm chi nhánh (chỉ chủ chuỗi).
#[utoipa::path(post, path = "/api/chains/{chain_id}/branches", tag = "org",
    params(("chain_id" = ChainId, Path)), request_body = BranchInput,
    responses((status = 201, body = BranchView), (status = 400, body = ErrorBody), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn create_branch(
    State(org): State<Org>,
    client: ClientInfo,
    ctx: ChainCtx,
    Json(input): Json<BranchInput>,
) -> ApiResult<(StatusCode, Json<BranchView>)> {
    ctx.require_owner()?;
    let b = input.validate()?;
    let mut tx = org.db().begin().await?;
    // Khoá dòng chuỗi: 2 request song song không vượt được giới hạn số chi nhánh.
    sqlx::query("SELECT 1 FROM chains WHERE id = $1 FOR UPDATE")
        .bind(ctx.chain_id)
        .execute(&mut *tx)
        .await?;
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM branches WHERE chain_id = $1")
        .bind(ctx.chain_id)
        .fetch_one(&mut *tx)
        .await?;
    if count >= MAX_BRANCHES {
        return Err(ApiError::conflict(
            "too_many_branches",
            format!("Mỗi doanh nghiệp tối đa {MAX_BRANCHES} chi nhánh."),
        ));
    }
    let id = BranchId::new();
    let row: BranchRow = sqlx::query_as(
        "INSERT INTO branches (id, chain_id, name, address, phone, opening_hours)
         VALUES ($1, $2, $3, $4, $5, $6)
         RETURNING id, name, address, phone, opening_hours, status, created_at",
    )
    .bind(id)
    .bind(ctx.chain_id)
    .bind(&b.name)
    .bind(&b.address)
    .bind(&b.phone)
    .bind(DbJson(&b.opening_hours))
    .fetch_one(&mut *tx)
    .await?;
    audit::record(
        &mut *tx,
        Event::new(Actor::Member(ctx.member_id.0), "branch.create")
            .chain(ctx.chain_id)
            .target("branch", id.0)
            .changes(json!({ "name": b.name, "address": b.address }))
            .ip(client.ip_string()),
    )
    .await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(row.into())))
}

/// Sửa chi nhánh (chỉ chủ chuỗi).
#[utoipa::path(patch, path = "/api/chains/{chain_id}/branches/{branch_id}", tag = "org",
    params(("chain_id" = ChainId, Path), ("branch_id" = BranchId, Path)), request_body = BranchInput,
    responses((status = 200, body = BranchView), (status = 400, body = ErrorBody), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn update_branch(
    State(org): State<Org>,
    client: ClientInfo,
    ctx: ChainCtx,
    path: Result<Path<BranchPath>, PathRejection>,
    Json(input): Json<BranchInput>,
) -> ApiResult<Json<BranchView>> {
    ctx.require_owner()?;
    let id = branch_id(path)?;
    let b = input.validate()?;
    let mut tx = org.db().begin().await?;
    let before: Option<BranchRow> = sqlx::query_as(concat!(
        "SELECT id, name, address, phone, opening_hours, status, created_at FROM branches",
        " WHERE chain_id = $1 AND id = $2 FOR UPDATE"
    ))
    .bind(ctx.chain_id)
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    let before = before.ok_or_else(ApiError::not_found)?;
    let row: BranchRow = sqlx::query_as(
        "UPDATE branches SET name = $3, address = $4, phone = $5, opening_hours = $6, updated_at = now()
         WHERE chain_id = $1 AND id = $2
         RETURNING id, name, address, phone, opening_hours, status, created_at",
    )
    .bind(ctx.chain_id)
    .bind(id)
    .bind(&b.name)
    .bind(&b.address)
    .bind(&b.phone)
    .bind(DbJson(&b.opening_hours))
    .fetch_one(&mut *tx)
    .await?;
    audit::record(
        &mut *tx,
        Event::new(Actor::Member(ctx.member_id.0), "branch.update")
            .chain(ctx.chain_id)
            .target("branch", id.0)
            .changes(json!({
                "before": { "name": before.name, "address": before.address, "phone": before.phone, "opening_hours": before.opening_hours.0 },
                "after": { "name": b.name, "address": b.address, "phone": b.phone, "opening_hours": b.opening_hours },
            }))
            .ip(client.ip_string()),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(row.into()))
}

/// Đóng chi nhánh (chỉ chủ chuỗi). Phải còn ít nhất 1 chi nhánh đang mở.
#[utoipa::path(post, path = "/api/chains/{chain_id}/branches/{branch_id}/close", tag = "org",
    params(("chain_id" = ChainId, Path), ("branch_id" = BranchId, Path)),
    responses((status = 200, body = BranchView), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn close_branch(
    State(org): State<Org>,
    client: ClientInfo,
    ctx: ChainCtx,
    path: Result<Path<BranchPath>, PathRejection>,
) -> ApiResult<Json<BranchView>> {
    set_status(&org, &client, &ctx, branch_id(path)?, "closed").await
}

/// Mở lại chi nhánh đã đóng (chỉ chủ chuỗi).
#[utoipa::path(post, path = "/api/chains/{chain_id}/branches/{branch_id}/reopen", tag = "org",
    params(("chain_id" = ChainId, Path), ("branch_id" = BranchId, Path)),
    responses((status = 200, body = BranchView), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn reopen_branch(
    State(org): State<Org>,
    client: ClientInfo,
    ctx: ChainCtx,
    path: Result<Path<BranchPath>, PathRejection>,
) -> ApiResult<Json<BranchView>> {
    set_status(&org, &client, &ctx, branch_id(path)?, "open").await
}

async fn set_status(
    org: &Org,
    client: &ClientInfo,
    ctx: &ChainCtx,
    id: BranchId,
    status: &'static str,
) -> ApiResult<Json<BranchView>> {
    ctx.require_owner()?;
    let mut tx = org.db().begin().await?;
    // Khoá dòng chuỗi: 2 lệnh đóng song song không đóng được cả 2 chi nhánh cuối.
    sqlx::query("SELECT 1 FROM chains WHERE id = $1 FOR UPDATE")
        .bind(ctx.chain_id)
        .execute(&mut *tx)
        .await?;
    let current: Option<String> =
        sqlx::query_scalar("SELECT status FROM branches WHERE chain_id = $1 AND id = $2")
            .bind(ctx.chain_id)
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
    let current = current.ok_or_else(ApiError::not_found)?;
    if current != status {
        if status == "closed" {
            let open: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM branches WHERE chain_id = $1 AND status = 'open'",
            )
            .bind(ctx.chain_id)
            .fetch_one(&mut *tx)
            .await?;
            if open <= 1 {
                return Err(ApiError::conflict(
                    "last_open_branch",
                    "Phải còn ít nhất 1 chi nhánh đang mở.",
                ));
            }
        }
        sqlx::query(
            "UPDATE branches SET status = $3, updated_at = now() WHERE chain_id = $1 AND id = $2",
        )
        .bind(ctx.chain_id)
        .bind(id)
        .bind(status)
        .execute(&mut *tx)
        .await?;
        audit::record(
            &mut *tx,
            Event::new(
                Actor::Member(ctx.member_id.0),
                if status == "closed" {
                    "branch.close"
                } else {
                    "branch.reopen"
                },
            )
            .chain(ctx.chain_id)
            .target("branch", id.0)
            .ip(client.ip_string()),
        )
        .await?;
    }
    let row: BranchRow = sqlx::query_as(concat!(
        "SELECT id, name, address, phone, opening_hours, status, created_at FROM branches",
        " WHERE chain_id = $1 AND id = $2"
    ))
    .bind(ctx.chain_id)
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Json(row.into()))
}
