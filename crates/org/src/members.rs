//! API thành viên: xem (quyền menu Đội ngũ), sửa phạm vi + quyền, gỡ (chỉ chủ chuỗi).
//! Gỡ = `status = removed` (giữ lịch sử, nhật ký vẫn hiện tên); mất quyền ngay ở request tiếp theo.

use std::collections::HashMap;

use axum::{
    Json,
    extract::{Path, State, rejection::PathRejection},
    http::StatusCode,
};
use chrono::{DateTime, Utc};
use crewmate_audit::{self as audit, Actor, Event};
use crewmate_identity::CurrentUser;
use crewmate_kernel::{
    ApiError, ApiResult,
    error::ErrorBody,
    http::ClientInfo,
    ids::{BranchId, ChainId, MemberId},
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use utoipa::ToSchema;

use crate::{
    ChainCtx, Level, Org,
    access::{self, Permission, Scope},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum MemberKind {
    Human,
    Agent,
    Integration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum MemberStatus {
    Active,
    Paused,
}

#[derive(Serialize, ToSchema)]
pub struct MemberView {
    pub id: MemberId,
    pub kind: MemberKind,
    pub display_name: String,
    /// Email đăng nhập (chỉ thành viên người).
    pub email: Option<String>,
    pub is_owner: bool,
    /// Chính là tôi.
    pub is_me: bool,
    pub all_branches: bool,
    /// Chi nhánh được vào khi `all_branches = false`.
    pub branch_ids: Vec<BranchId>,
    /// Chủ chuỗi: rỗng (có mọi quyền).
    pub permissions: Vec<Permission>,
    pub status: MemberStatus,
    pub created_at: DateTime<Utc>,
}

#[derive(sqlx::FromRow)]
struct MemberRow {
    id: MemberId,
    kind: String,
    display_name: String,
    email: Option<String>,
    is_owner: bool,
    all_branches: bool,
    status: String,
    created_at: DateTime<Utc>,
}

#[derive(Deserialize, ToSchema)]
pub struct UpdateMemberInput {
    /// Mọi chi nhánh, kể cả chi nhánh mở sau này.
    pub all_branches: bool,
    /// Bắt buộc ít nhất 1 khi `all_branches = false`.
    #[serde(default)]
    pub branch_ids: Vec<BranchId>,
    pub permissions: Vec<Permission>,
}

#[derive(Deserialize)]
pub struct MemberPath {
    #[allow(dead_code)]
    chain_id: ChainId,
    member_id: MemberId,
}

fn member_id(path: Result<Path<MemberPath>, PathRejection>) -> ApiResult<MemberId> {
    path.map(|Path(p)| p.member_id)
        .map_err(|_| ApiError::not_found())
}

fn owner_fixed() -> ApiError {
    ApiError::conflict(
        "owner_fixed",
        "Chủ doanh nghiệp luôn có mọi quyền, không sửa hay gỡ được.",
    )
}

/// Thành viên đang hoạt động / tạm dừng của chuỗi (không gồm người đã gỡ).
#[utoipa::path(get, path = "/api/chains/{chain_id}/members", tag = "org",
    params(("chain_id" = ChainId, Path)),
    responses((status = 200, body = Vec<MemberView>), (status = 401, body = ErrorBody), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn list_members(
    State(org): State<Org>,
    ctx: ChainCtx,
) -> ApiResult<Json<Vec<MemberView>>> {
    ctx.require("team", Level::View, None)?;
    let db = org.db();
    let rows: Vec<MemberRow> = sqlx::query_as(
        "SELECT m.id, m.kind, m.display_name, u.email, m.is_owner, m.all_branches, m.status, m.created_at
         FROM members m LEFT JOIN users u ON u.id = m.user_id
         WHERE m.chain_id = $1 AND m.status <> 'removed'
         ORDER BY m.is_owner DESC, m.created_at",
    )
    .bind(ctx.chain_id)
    .fetch_all(db)
    .await?;

    let mut branches: HashMap<MemberId, Vec<BranchId>> = HashMap::new();
    let pairs: Vec<(MemberId, BranchId)> =
        sqlx::query_as("SELECT member_id, branch_id FROM member_branches WHERE chain_id = $1")
            .bind(ctx.chain_id)
            .fetch_all(db)
            .await?;
    for (m, b) in pairs {
        branches.entry(m).or_default().push(b);
    }
    let mut perms: HashMap<MemberId, access::PermissionMap> = HashMap::new();
    let triples: Vec<(MemberId, String, String)> = sqlx::query_as(
        "SELECT member_id, menu_key, level FROM member_permissions WHERE chain_id = $1",
    )
    .bind(ctx.chain_id)
    .fetch_all(db)
    .await?;
    for (m, k, l) in triples {
        if let Some(l) = Level::parse(&l) {
            perms.entry(m).or_default().insert(k, l);
        }
    }

    Ok(Json(
        rows.into_iter()
            .map(|r| MemberView {
                kind: match r.kind.as_str() {
                    "agent" => MemberKind::Agent,
                    "integration" => MemberKind::Integration,
                    _ => MemberKind::Human,
                },
                is_me: r.id == ctx.member_id,
                branch_ids: if r.is_owner || r.all_branches {
                    Vec::new()
                } else {
                    branches.remove(&r.id).unwrap_or_default()
                },
                permissions: if r.is_owner {
                    Vec::new()
                } else {
                    perms
                        .get(&r.id)
                        .map(|p| access::from_map(org.catalog(), p))
                        .unwrap_or_default()
                },
                status: if r.status == "paused" {
                    MemberStatus::Paused
                } else {
                    MemberStatus::Active
                },
                id: r.id,
                display_name: r.display_name,
                email: r.email,
                is_owner: r.is_owner,
                all_branches: r.is_owner || r.all_branches,
                created_at: r.created_at,
            })
            .collect(),
    ))
}

/// Thành viên (chưa gỡ) của chuỗi, khoá dòng. Không có / chuỗi khác → 404; chủ chuỗi → 409.
async fn lock_member(
    conn: &mut PgConnection,
    chain_id: ChainId,
    member_id: MemberId,
) -> ApiResult<String> {
    let row: Option<(bool, String, String)> = sqlx::query_as(
        "SELECT is_owner, kind, display_name FROM members
         WHERE chain_id = $1 AND id = $2 AND status <> 'removed' FOR UPDATE",
    )
    .bind(chain_id)
    .bind(member_id)
    .fetch_optional(&mut *conn)
    .await?;
    match row {
        None => Err(ApiError::not_found()),
        Some((true, ..)) => Err(owner_fixed()),
        Some((_, kind, _)) if kind == "agent" => Err(ApiError::conflict(
            "agent_member",
            "Agent được sửa / xoá ở trang Agent.",
        )),
        Some((false, _, name)) => Ok(name),
    }
}

/// Phạm vi + quyền hiện tại (để ghi nhật ký trước / sau).
pub async fn snapshot(
    conn: &mut PgConnection,
    chain_id: ChainId,
    member_id: MemberId,
) -> sqlx::Result<serde_json::Value> {
    let all_branches: bool =
        sqlx::query_scalar("SELECT all_branches FROM members WHERE chain_id = $1 AND id = $2")
            .bind(chain_id)
            .bind(member_id)
            .fetch_one(&mut *conn)
            .await?;
    let branch_ids: Vec<BranchId> = sqlx::query_scalar(
        "SELECT branch_id FROM member_branches WHERE chain_id = $1 AND member_id = $2 ORDER BY branch_id",
    )
    .bind(chain_id)
    .bind(member_id)
    .fetch_all(&mut *conn)
    .await?;
    let perms: Vec<(String, String)> = sqlx::query_as(
        "SELECT menu_key, level FROM member_permissions WHERE chain_id = $1 AND member_id = $2 ORDER BY menu_key",
    )
    .bind(chain_id)
    .bind(member_id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(json!({
        "all_branches": all_branches,
        "branch_ids": branch_ids,
        "permissions": perms.into_iter().collect::<std::collections::BTreeMap<_, _>>(),
    }))
}

/// Đổi phạm vi chi nhánh + quyền menu của thành viên (chỉ chủ chuỗi). Có hiệu lực ngay ở request tiếp theo.
#[utoipa::path(patch, path = "/api/chains/{chain_id}/members/{member_id}", tag = "org",
    params(("chain_id" = ChainId, Path), ("member_id" = MemberId, Path)), request_body = UpdateMemberInput,
    responses((status = 204), (status = 400, body = ErrorBody), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn update_member(
    State(org): State<Org>,
    client: ClientInfo,
    ctx: ChainCtx,
    path: Result<Path<MemberPath>, PathRejection>,
    Json(input): Json<UpdateMemberInput>,
) -> ApiResult<StatusCode> {
    let id = member_id(path)?;
    ctx.require_owner()?;
    let mut tx = org.db().begin().await?;
    lock_member(&mut tx, ctx.chain_id, id).await?;
    let scope = Scope::validate(
        &mut tx,
        org.catalog(),
        ctx.chain_id,
        input.all_branches,
        &input.branch_ids,
        &input.permissions,
    )
    .await?;
    let before = snapshot(&mut tx, ctx.chain_id, id).await?;
    scope.write(&mut tx, ctx.chain_id, id).await?;
    let after = snapshot(&mut tx, ctx.chain_id, id).await?;
    audit::record(
        &mut *tx,
        Event::new(Actor::Member(ctx.member_id.0), "member.update")
            .chain(ctx.chain_id)
            .target("member", id.0)
            .changes(json!({ "before": before, "after": after }))
            .ip(client.ip_string()),
    )
    .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Gỡ thành viên (chỉ chủ chuỗi, cần xác nhận lại mật khẩu). Agent người đó phụ trách chuyển về chủ chuỗi.
#[utoipa::path(delete, path = "/api/chains/{chain_id}/members/{member_id}", tag = "org",
    params(("chain_id" = ChainId, Path), ("member_id" = MemberId, Path)),
    responses((status = 204), (status = 403, body = ErrorBody, description = "`owner_only` hoặc `reauth_required`"),
        (status = 404, body = ErrorBody), (status = 409, body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn remove_member(
    State(org): State<Org>,
    client: ClientInfo,
    user: CurrentUser,
    ctx: ChainCtx,
    path: Result<Path<MemberPath>, PathRejection>,
) -> ApiResult<StatusCode> {
    let id = member_id(path)?;
    ctx.require_owner()?;
    user.require_recent_auth()?;
    let mut tx = org.db().begin().await?;
    let name = lock_member(&mut tx, ctx.chain_id, id).await?;
    let before = snapshot(&mut tx, ctx.chain_id, id).await?;
    sqlx::query(
        "UPDATE members SET status = 'removed', updated_at = now() WHERE chain_id = $1 AND id = $2",
    )
    .bind(ctx.chain_id)
    .bind(id)
    .execute(&mut *tx)
    .await?;
    access::clear(&mut tx, ctx.chain_id, id).await?;
    sqlx::query("UPDATE members SET supervisor_id = $3 WHERE chain_id = $1 AND supervisor_id = $2")
        .bind(ctx.chain_id)
        .bind(id)
        .bind(ctx.member_id)
        .execute(&mut *tx)
        .await?;
    audit::record(
        &mut *tx,
        Event::new(Actor::Member(ctx.member_id.0), "member.remove")
            .chain(ctx.chain_id)
            .target("member", id.0)
            .changes(json!({ "display_name": name, "before": before }))
            .ip(client.ip_string()),
    )
    .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
