//! Vai mẫu: cách điền nhanh phạm vi + quyền lúc mời / sửa thành viên.
//! Đổi vai mẫu **không** đổi quyền của người đã được gán trước đó.

use axum::{
    Json,
    extract::{Path, State, rejection::PathRejection},
    http::StatusCode,
};
use crewmate_apps::Catalog;
use crewmate_audit::{self as audit, Actor, Event};
use crewmate_kernel::{ApiError, ApiResult, error::ErrorBody, http::ClientInfo, ids::ChainId};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::types::Json as DbJson;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    ChainCtx, Level, Org,
    access::{self, Permission, PermissionMap},
    validate,
};

/// Số vai mẫu tối đa 1 chuỗi.
const MAX_ROLES: i64 = 50;

#[derive(Serialize, ToSchema)]
pub struct RoleView {
    pub id: Uuid,
    pub name: String,
    /// Điền sẵn "mọi chi nhánh". Không → người mời tự chọn chi nhánh.
    pub all_branches: bool,
    pub permissions: Vec<Permission>,
}

#[derive(sqlx::FromRow)]
struct RoleRow {
    id: Uuid,
    name: String,
    all_branches: bool,
    permissions: DbJson<PermissionMap>,
}

impl RoleRow {
    fn view(self, catalog: &Catalog) -> RoleView {
        let r = self;
        RoleView {
            id: r.id,
            name: r.name,
            all_branches: r.all_branches,
            permissions: access::from_map(catalog, &r.permissions.0),
        }
    }
}

#[derive(Deserialize, ToSchema)]
pub struct RoleInput {
    pub name: String,
    pub all_branches: bool,
    pub permissions: Vec<Permission>,
}

struct ValidRole {
    name: String,
    all_branches: bool,
    permissions: PermissionMap,
}

impl RoleInput {
    fn validate(self, catalog: &Catalog) -> ApiResult<ValidRole> {
        Ok(ValidRole {
            name: validate::text(&self.name, "Tên vai", 50, true)?,
            all_branches: self.all_branches,
            permissions: access::permissions(catalog, &self.permissions)?,
        })
    }
}

#[derive(Deserialize)]
pub struct RolePath {
    #[allow(dead_code)]
    chain_id: ChainId,
    role_id: Uuid,
}

fn role_id(path: Result<Path<RolePath>, PathRejection>) -> ApiResult<Uuid> {
    path.map(|Path(p)| p.role_id)
        .map_err(|_| ApiError::not_found())
}

fn name_taken(e: sqlx::Error) -> ApiError {
    match &e {
        sqlx::Error::Database(d) if d.is_unique_violation() => {
            ApiError::conflict("role_name_taken", "Đã có vai mẫu tên này.")
        }
        _ => e.into(),
    }
}

/// Vai mẫu của chuỗi.
#[utoipa::path(get, path = "/api/chains/{chain_id}/roles", tag = "org",
    params(("chain_id" = ChainId, Path)),
    responses((status = 200, body = Vec<RoleView>), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn list_roles(State(org): State<Org>, ctx: ChainCtx) -> ApiResult<Json<Vec<RoleView>>> {
    ctx.require("team", Level::View, None)?;
    let rows: Vec<RoleRow> = sqlx::query_as(
        "SELECT id, name, all_branches, permissions FROM role_templates WHERE chain_id = $1 ORDER BY created_at",
    )
    .bind(ctx.chain_id)
    .fetch_all(org.db())
    .await?;
    Ok(Json(
        rows.into_iter().map(|r| r.view(org.catalog())).collect(),
    ))
}

/// Thêm vai mẫu (chỉ chủ chuỗi).
#[utoipa::path(post, path = "/api/chains/{chain_id}/roles", tag = "org",
    params(("chain_id" = ChainId, Path)), request_body = RoleInput,
    responses((status = 201, body = RoleView), (status = 400, body = ErrorBody), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn create_role(
    State(org): State<Org>,
    client: ClientInfo,
    ctx: ChainCtx,
    Json(input): Json<RoleInput>,
) -> ApiResult<(StatusCode, Json<RoleView>)> {
    ctx.require_owner()?;
    let role = input.validate(org.catalog())?;
    let mut tx = org.db().begin().await?;
    // Khoá chuỗi: 2 request song song không vượt MAX_ROLES.
    sqlx::query("SELECT 1 FROM chains WHERE id = $1 FOR UPDATE")
        .bind(ctx.chain_id)
        .execute(&mut *tx)
        .await?;
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM role_templates WHERE chain_id = $1")
        .bind(ctx.chain_id)
        .fetch_one(&mut *tx)
        .await?;
    if count >= MAX_ROLES {
        return Err(ApiError::conflict(
            "too_many_roles",
            format!("Mỗi doanh nghiệp tối đa {MAX_ROLES} vai mẫu."),
        ));
    }
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO role_templates (id, chain_id, name, all_branches, permissions) VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(id)
    .bind(ctx.chain_id)
    .bind(&role.name)
    .bind(role.all_branches)
    .bind(DbJson(&role.permissions))
    .execute(&mut *tx)
    .await
    .map_err(name_taken)?;
    audit::record(
        &mut *tx,
        Event::new(Actor::Member(ctx.member_id.0), "role.create")
            .chain(ctx.chain_id)
            .target("role", id)
            .changes(json!({ "name": role.name, "all_branches": role.all_branches, "permissions": role.permissions }))
            .ip(client.ip_string()),
    )
    .await?;
    tx.commit().await?;
    Ok((
        StatusCode::CREATED,
        Json(RoleView {
            id,
            permissions: access::from_map(org.catalog(), &role.permissions),
            name: role.name,
            all_branches: role.all_branches,
        }),
    ))
}

/// Sửa vai mẫu (chỉ chủ chuỗi). Không đổi quyền của người đã được gán vai này.
#[utoipa::path(patch, path = "/api/chains/{chain_id}/roles/{role_id}", tag = "org",
    params(("chain_id" = ChainId, Path), ("role_id" = Uuid, Path)), request_body = RoleInput,
    responses((status = 200, body = RoleView), (status = 400, body = ErrorBody), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn update_role(
    State(org): State<Org>,
    client: ClientInfo,
    ctx: ChainCtx,
    path: Result<Path<RolePath>, PathRejection>,
    Json(input): Json<RoleInput>,
) -> ApiResult<Json<RoleView>> {
    let id = role_id(path)?;
    ctx.require_owner()?;
    let role = input.validate(org.catalog())?;
    let mut tx = org.db().begin().await?;
    let before: RoleRow = sqlx::query_as(
        "SELECT id, name, all_branches, permissions FROM role_templates
         WHERE chain_id = $1 AND id = $2 FOR UPDATE",
    )
    .bind(ctx.chain_id)
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(ApiError::not_found)?;
    sqlx::query(
        "UPDATE role_templates SET name = $3, all_branches = $4, permissions = $5 WHERE chain_id = $1 AND id = $2",
    )
    .bind(ctx.chain_id)
    .bind(id)
    .bind(&role.name)
    .bind(role.all_branches)
    .bind(DbJson(&role.permissions))
    .execute(&mut *tx)
    .await
    .map_err(name_taken)?;
    audit::record(
        &mut *tx,
        Event::new(Actor::Member(ctx.member_id.0), "role.update")
            .chain(ctx.chain_id)
            .target("role", id)
            .changes(json!({
                "before": { "name": before.name, "all_branches": before.all_branches, "permissions": before.permissions.0 },
                "after": { "name": role.name, "all_branches": role.all_branches, "permissions": role.permissions },
            }))
            .ip(client.ip_string()),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(RoleView {
        id,
        permissions: access::from_map(org.catalog(), &role.permissions),
        name: role.name,
        all_branches: role.all_branches,
    }))
}

/// Xoá vai mẫu (chỉ chủ chuỗi). Người đã được gán vai này giữ nguyên quyền.
#[utoipa::path(delete, path = "/api/chains/{chain_id}/roles/{role_id}", tag = "org",
    params(("chain_id" = ChainId, Path), ("role_id" = Uuid, Path)),
    responses((status = 204), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn delete_role(
    State(org): State<Org>,
    client: ClientInfo,
    ctx: ChainCtx,
    path: Result<Path<RolePath>, PathRejection>,
) -> ApiResult<StatusCode> {
    let id = role_id(path)?;
    ctx.require_owner()?;
    let mut tx = org.db().begin().await?;
    let name: String = sqlx::query_scalar(
        "DELETE FROM role_templates WHERE chain_id = $1 AND id = $2 RETURNING name",
    )
    .bind(ctx.chain_id)
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(ApiError::not_found)?;
    audit::record(
        &mut *tx,
        Event::new(Actor::Member(ctx.member_id.0), "role.delete")
            .chain(ctx.chain_id)
            .target("role", id)
            .changes(json!({ "name": name }))
            .ip(client.ip_string()),
    )
    .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
