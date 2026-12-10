//! Lời mời nhân viên. Đặc tả: `docs/09-core.md` mục 6.
//!
//! - Chỉ chủ chuỗi mời / gửi lại / huỷ; mời cần xác nhận lại mật khẩu.
//! - Token 256 bit, DB chỉ lưu sha256; hạn 7 ngày, dùng 1 lần, **gắn đúng email được mời**: người nhận phải
//!   đăng nhập bằng email đó (đã xác minh) mới nhận được. Token chỉ để mở trang lời mời; người đúng email
//!   cũng thấy lời mời trong app (`GET /api/me/invitations`).
//! - Link mời trả cho chủ chuỗi **1 lần** lúc tạo / gửi lại (để gửi qua Zalo… khi email chưa tới).
//!   Lộ link cũng không sao: không đăng nhập đúng email thì không nhận được.

use std::collections::HashMap;

use axum::{
    Json,
    extract::{Path, State, rejection::PathRejection},
    http::StatusCode,
};
use chrono::{DateTime, Utc};
use crewmate_apps::Catalog;
use crewmate_audit::{self as audit, Actor, Event};
use crewmate_identity::{CurrentUser, normalize_email};
use crewmate_kernel::{
    ApiError, ApiResult, crypto,
    error::ErrorBody,
    http::ClientInfo,
    ids::{BranchId, ChainId, MemberId},
    ratelimit::{self, Limit},
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::{PgPool, types::Json as DbJson};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    ChainCtx, Org,
    access::{self, Permission, PermissionMap, Scope},
    chain_locked, mails,
};

const TTL_DAYS: i32 = 7;
/// Mời / gửi lại: tối đa 30 lần / giờ / chuỗi.
const SEND_PER_CHAIN: Limit = Limit::new(30, 3600);
/// Lời mời đang chờ tối đa 1 chuỗi.
const MAX_PENDING: i64 = 100;
/// Mở trang lời mời: tối đa 60 lần / 15 phút / IP.
const VIEW_PER_IP: Limit = Limit::new(60, 900);
/// Nhận / từ chối: tối đa 30 lần / 15 phút / người.
const RESPOND_PER_USER: Limit = Limit::new(30, 900);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum InvitationStatus {
    Pending,
    Accepted,
    Declined,
    Revoked,
    /// Còn chờ nhưng đã quá hạn 7 ngày (chủ chuỗi gửi lại được).
    Expired,
}

impl InvitationStatus {
    fn from_db(s: &str, expires_at: DateTime<Utc>) -> Self {
        match s {
            "accepted" => Self::Accepted,
            "declined" => Self::Declined,
            "revoked" => Self::Revoked,
            _ if expires_at <= Utc::now() => Self::Expired,
            _ => Self::Pending,
        }
    }

    /// Lời mời không còn nhận / từ chối được → lỗi tương ứng.
    fn ensure_open(self) -> ApiResult<()> {
        let (code, message) = match self {
            Self::Pending => return Ok(()),
            Self::Accepted => ("invitation_accepted", "Lời mời này đã được nhận."),
            Self::Declined => ("invitation_declined", "Lời mời này đã bị từ chối."),
            Self::Revoked => ("invitation_revoked", "Lời mời này đã bị huỷ."),
            Self::Expired => (
                "invitation_expired",
                "Lời mời đã hết hạn. Hãy nhờ chủ doanh nghiệp gửi lại.",
            ),
        };
        Err(ApiError::new(StatusCode::GONE, code, message))
    }
}

/// Lời mời, cho chủ chuỗi xem.
#[derive(Serialize, ToSchema)]
pub struct InvitationView {
    pub id: Uuid,
    pub email: String,
    pub all_branches: bool,
    pub branch_ids: Vec<BranchId>,
    pub permissions: Vec<Permission>,
    pub status: InvitationStatus,
    /// Tên người mời.
    pub invited_by: String,
    pub expires_at: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
}

/// Kết quả mời / gửi lại. `invite_path` chỉ trả **1 lần** (DB không giữ token).
#[derive(Serialize, ToSchema)]
pub struct SentInvitation {
    pub invitation: InvitationView,
    /// `/invite/{token}`: web ghép với địa chỉ trang để chủ chuỗi sao chép.
    pub invite_path: String,
}

#[derive(Deserialize, ToSchema)]
pub struct CreateInvitationInput {
    pub email: String,
    /// Mọi chi nhánh, kể cả chi nhánh mở sau này.
    pub all_branches: bool,
    /// Bắt buộc ít nhất 1 khi `all_branches = false`.
    #[serde(default)]
    pub branch_ids: Vec<BranchId>,
    pub permissions: Vec<Permission>,
}

/// Lời mời, cho người được mời xem.
#[derive(Serialize, ToSchema)]
pub struct InvitationPreview {
    pub id: Uuid,
    pub chain_id: ChainId,
    pub chain_name: String,
    pub inviter_name: String,
    /// Email được mời: phải đăng nhập / đăng ký bằng đúng email này.
    pub email: String,
    pub status: InvitationStatus,
    pub expires_at: DateTime<Utc>,
}

#[derive(sqlx::FromRow)]
struct PreviewRow {
    id: Uuid,
    chain_id: ChainId,
    chain_name: String,
    inviter_name: String,
    email: String,
    status: String,
    expires_at: DateTime<Utc>,
}

impl From<PreviewRow> for InvitationPreview {
    fn from(r: PreviewRow) -> Self {
        Self {
            status: InvitationStatus::from_db(&r.status, r.expires_at),
            id: r.id,
            chain_id: r.chain_id,
            chain_name: r.chain_name,
            inviter_name: r.inviter_name,
            email: r.email,
            expires_at: r.expires_at,
        }
    }
}

#[derive(Serialize, ToSchema)]
pub struct AcceptedInvitation {
    pub chain_id: ChainId,
}

#[derive(sqlx::FromRow)]
struct InvitationRow {
    id: Uuid,
    email: String,
    all_branches: bool,
    permissions: DbJson<PermissionMap>,
    status: String,
    invited_by: String,
    expires_at: DateTime<Utc>,
    created_at: DateTime<Utc>,
}

/// SQL lời mời của 1 chuỗi (`$1` = chuỗi).
macro_rules! invitation_sql {
    () => {
        "SELECT i.id, i.email, i.all_branches, i.permissions, i.status, m.display_name AS invited_by,
                i.expires_at, i.created_at
         FROM invitations i JOIN members m ON m.chain_id = i.chain_id AND m.id = i.invited_by
         WHERE i.chain_id = $1"
    };
}

/// SQL lời mời cho người được mời xem.
macro_rules! preview_sql {
    () => {
        "SELECT i.id, i.chain_id, c.name AS chain_name, m.display_name AS inviter_name, i.email,
                i.status, i.expires_at
         FROM invitations i
         JOIN chains c ON c.id = i.chain_id
         JOIN members m ON m.chain_id = i.chain_id AND m.id = i.invited_by"
    };
}

#[derive(Deserialize)]
pub struct InvitationPath {
    #[allow(dead_code)]
    chain_id: ChainId,
    invitation_id: Uuid,
}

fn invitation_id(path: Result<Path<InvitationPath>, PathRejection>) -> ApiResult<Uuid> {
    path.map(|Path(p)| p.invitation_id)
        .map_err(|_| ApiError::not_found())
}

fn token_hash(token: &str) -> Vec<u8> {
    crypto::sha256(&[b"invitation:", token.as_bytes()])
}

/// Token của mình luôn 43 ký tự base64url; khác thì khỏi hỏi DB.
fn token_shape_ok(token: &str) -> bool {
    token.len() == 43
        && token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

async fn views(
    db: &PgPool,
    catalog: &Catalog,
    chain_id: ChainId,
    rows: Vec<InvitationRow>,
) -> ApiResult<Vec<InvitationView>> {
    let mut branches: HashMap<Uuid, Vec<BranchId>> = HashMap::new();
    let ids: Vec<Uuid> = rows.iter().map(|r| r.id).collect();
    let pairs: Vec<(Uuid, BranchId)> = sqlx::query_as(
        "SELECT invitation_id, branch_id FROM invitation_branches
         WHERE chain_id = $1 AND invitation_id = ANY($2)",
    )
    .bind(chain_id)
    .bind(&ids)
    .fetch_all(db)
    .await?;
    for (i, b) in pairs {
        branches.entry(i).or_default().push(b);
    }
    Ok(rows
        .into_iter()
        .map(|r| InvitationView {
            branch_ids: branches.remove(&r.id).unwrap_or_default(),
            permissions: access::from_map(catalog, &r.permissions.0),
            status: InvitationStatus::from_db(&r.status, r.expires_at),
            id: r.id,
            email: r.email,
            all_branches: r.all_branches,
            invited_by: r.invited_by,
            expires_at: r.expires_at,
            created_at: r.created_at,
        })
        .collect())
}

async fn view(org: &Org, chain_id: ChainId, id: Uuid) -> ApiResult<InvitationView> {
    let db = org.db();
    let row: InvitationRow = sqlx::query_as(concat!(invitation_sql!(), " AND i.id = $2"))
        .bind(chain_id)
        .bind(id)
        .fetch_one(db)
        .await?;
    views(db, org.catalog(), chain_id, vec![row])
        .await?
        .pop()
        .ok_or_else(ApiError::not_found)
}

/// Gửi email mời (ở nền).
async fn send_mail(org: &Org, ctx: &ChainCtx, email: &str, token: &str) -> ApiResult<()> {
    let (chain, inviter): (String, String) = sqlx::query_as(
        "SELECT c.name, m.display_name FROM chains c JOIN members m ON m.chain_id = c.id
         WHERE c.id = $1 AND m.id = $2",
    )
    .bind(ctx.chain_id)
    .bind(ctx.member_id)
    .fetch_one(org.db())
    .await?;
    let link = mails::invite_link(org.app_url(), token);
    org.mailer().send_in_background(mails::invitation(
        email,
        &inviter,
        &chain,
        &link,
        org.app_url(),
    ));
    Ok(())
}

// ---------- Chủ chuỗi ----------

/// Lời mời đang chờ (kể cả đã quá hạn, để gửi lại). Chỉ chủ chuỗi.
#[utoipa::path(get, path = "/api/chains/{chain_id}/invitations", tag = "org",
    params(("chain_id" = ChainId, Path)),
    responses((status = 200, body = Vec<InvitationView>), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn list_invitations(
    State(org): State<Org>,
    ctx: ChainCtx,
) -> ApiResult<Json<Vec<InvitationView>>> {
    ctx.require_owner()?;
    let rows: Vec<InvitationRow> = sqlx::query_as(concat!(
        invitation_sql!(),
        " AND i.status = 'pending' ORDER BY i.created_at DESC"
    ))
    .bind(ctx.chain_id)
    .fetch_all(org.db())
    .await?;
    Ok(Json(
        views(org.db(), org.catalog(), ctx.chain_id, rows).await?,
    ))
}

/// Mời 1 email vào chuỗi (chỉ chủ chuỗi, cần xác nhận lại mật khẩu). Email đã có lời mời đang chờ → huỷ
/// lời mời cũ, tạo lời mời mới.
#[utoipa::path(post, path = "/api/chains/{chain_id}/invitations", tag = "org",
    params(("chain_id" = ChainId, Path)), request_body = CreateInvitationInput,
    responses((status = 201, body = SentInvitation), (status = 400, body = ErrorBody),
        (status = 403, body = ErrorBody, description = "`owner_only` hoặc `reauth_required`"), (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "`already_member`, `too_many_invitations`"), (status = 423, body = ErrorBody), (status = 429, body = ErrorBody)))]
pub async fn create_invitation(
    State(org): State<Org>,
    client: ClientInfo,
    user: CurrentUser,
    ctx: ChainCtx,
    Json(input): Json<CreateInvitationInput>,
) -> ApiResult<(StatusCode, Json<SentInvitation>)> {
    ctx.require_owner()?;
    user.require_recent_auth()?;
    let email = normalize_email(&input.email)?;
    let db = org.db();
    ratelimit::hit(
        db,
        &format!("invite:chain:{}", ctx.chain_id),
        SEND_PER_CHAIN,
    )
    .await?;

    let mut tx = db.begin().await?;
    // Khoá chuỗi: đếm lời mời / thay lời mời cũ không chạy song song.
    sqlx::query("SELECT 1 FROM chains WHERE id = $1 FOR UPDATE")
        .bind(ctx.chain_id)
        .execute(&mut *tx)
        .await?;
    let scope = Scope::validate(
        &mut tx,
        org.catalog(),
        ctx.chain_id,
        input.all_branches,
        &input.branch_ids,
        &input.permissions,
    )
    .await?;
    let member: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM members m JOIN users u ON u.id = m.user_id
                        WHERE m.chain_id = $1 AND u.email = $2 AND m.status <> 'removed')",
    )
    .bind(ctx.chain_id)
    .bind(&email)
    .fetch_one(&mut *tx)
    .await?;
    if member {
        return Err(ApiError::conflict(
            "already_member",
            "Email này đã là thành viên của doanh nghiệp.",
        ));
    }
    let pending: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM invitations
         WHERE chain_id = $1 AND status = 'pending' AND expires_at > now() AND email <> $2",
    )
    .bind(ctx.chain_id)
    .bind(&email)
    .fetch_one(&mut *tx)
    .await?;
    if pending >= MAX_PENDING {
        return Err(ApiError::conflict(
            "too_many_invitations",
            format!("Tối đa {MAX_PENDING} lời mời đang chờ. Hãy huỷ bớt lời mời cũ."),
        ));
    }

    let replaced: Vec<Uuid> = sqlx::query_scalar(
        "UPDATE invitations SET status = 'revoked', responded_at = now()
         WHERE chain_id = $1 AND email = $2 AND status = 'pending' RETURNING id",
    )
    .bind(ctx.chain_id)
    .bind(&email)
    .fetch_all(&mut *tx)
    .await?;
    let id = Uuid::now_v7();
    let token = crypto::random_token();
    sqlx::query(
        "INSERT INTO invitations (id, chain_id, email, token_hash, all_branches, permissions, invited_by, expires_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, now() + make_interval(days => $8))",
    )
    .bind(id)
    .bind(ctx.chain_id)
    .bind(&email)
    .bind(token_hash(&token))
    .bind(scope.all_branches)
    .bind(DbJson(&scope.permissions))
    .bind(ctx.member_id)
    .bind(TTL_DAYS)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO invitation_branches (chain_id, invitation_id, branch_id)
         SELECT $1, $2, unnest($3::uuid[])",
    )
    .bind(ctx.chain_id)
    .bind(id)
    .bind(&scope.branch_ids)
    .execute(&mut *tx)
    .await?;
    audit::record(
        &mut *tx,
        Event::new(Actor::Member(ctx.member_id.0), "invitation.create")
            .chain(ctx.chain_id)
            .target("invitation", id)
            .changes(json!({
                "email": email,
                "all_branches": scope.all_branches,
                "branch_ids": scope.branch_ids,
                "permissions": scope.permissions,
                "replaced": replaced,
            }))
            .ip(client.ip_string()),
    )
    .await?;
    tx.commit().await?;

    send_mail(&org, &ctx, &email, &token).await?;
    Ok((
        StatusCode::CREATED,
        Json(SentInvitation {
            invitation: view(&org, ctx.chain_id, id).await?,
            invite_path: format!("/invite/{token}"),
        }),
    ))
}

/// Gửi lại lời mời đang chờ: token mới (link cũ hết dùng được), hạn 7 ngày tính lại. Chỉ chủ chuỗi.
#[utoipa::path(post, path = "/api/chains/{chain_id}/invitations/{invitation_id}/resend", tag = "org",
    params(("chain_id" = ChainId, Path), ("invitation_id" = Uuid, Path)),
    responses((status = 200, body = SentInvitation), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody), (status = 423, body = ErrorBody), (status = 429, body = ErrorBody)))]
pub async fn resend_invitation(
    State(org): State<Org>,
    client: ClientInfo,
    ctx: ChainCtx,
    path: Result<Path<InvitationPath>, PathRejection>,
) -> ApiResult<Json<SentInvitation>> {
    let id = invitation_id(path)?;
    ctx.require_owner()?;
    let db = org.db();
    ratelimit::hit(
        db,
        &format!("invite:chain:{}", ctx.chain_id),
        SEND_PER_CHAIN,
    )
    .await?;
    let token = crypto::random_token();
    let mut tx = db.begin().await?;
    let email: String = sqlx::query_scalar(
        "UPDATE invitations SET token_hash = $3, expires_at = now() + make_interval(days => $4)
         WHERE chain_id = $1 AND id = $2 AND status = 'pending' RETURNING email",
    )
    .bind(ctx.chain_id)
    .bind(id)
    .bind(token_hash(&token))
    .bind(TTL_DAYS)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(ApiError::not_found)?;
    audit::record(
        &mut *tx,
        Event::new(Actor::Member(ctx.member_id.0), "invitation.resend")
            .chain(ctx.chain_id)
            .target("invitation", id)
            .changes(json!({ "email": email }))
            .ip(client.ip_string()),
    )
    .await?;
    tx.commit().await?;

    send_mail(&org, &ctx, &email, &token).await?;
    Ok(Json(SentInvitation {
        invitation: view(&org, ctx.chain_id, id).await?,
        invite_path: format!("/invite/{token}"),
    }))
}

/// Huỷ lời mời đang chờ (link hết dùng được ngay). Chỉ chủ chuỗi.
#[utoipa::path(delete, path = "/api/chains/{chain_id}/invitations/{invitation_id}", tag = "org",
    params(("chain_id" = ChainId, Path), ("invitation_id" = Uuid, Path)),
    responses((status = 204), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn revoke_invitation(
    State(org): State<Org>,
    client: ClientInfo,
    ctx: ChainCtx,
    path: Result<Path<InvitationPath>, PathRejection>,
) -> ApiResult<StatusCode> {
    let id = invitation_id(path)?;
    ctx.require_owner()?;
    let mut tx = org.db().begin().await?;
    let email: String = sqlx::query_scalar(
        "UPDATE invitations SET status = 'revoked', responded_at = now()
         WHERE chain_id = $1 AND id = $2 AND status = 'pending' RETURNING email",
    )
    .bind(ctx.chain_id)
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(ApiError::not_found)?;
    audit::record(
        &mut *tx,
        Event::new(Actor::Member(ctx.member_id.0), "invitation.revoke")
            .chain(ctx.chain_id)
            .target("invitation", id)
            .changes(json!({ "email": email }))
            .ip(client.ip_string()),
    )
    .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------- Người được mời ----------

/// Mở link mời: chuỗi nào, ai mời, mời email nào. Không cần đăng nhập (để biết phải đăng nhập / đăng ký
/// bằng email nào). Token sai → 404.
#[utoipa::path(get, path = "/api/invitations/{token}", tag = "org",
    params(("token" = String, Path, description = "Token trong link mời")),
    responses((status = 200, body = InvitationPreview), (status = 404, body = ErrorBody), (status = 429, body = ErrorBody)))]
pub async fn preview_invitation(
    State(org): State<Org>,
    client: ClientInfo,
    Path(token): Path<String>,
) -> ApiResult<Json<InvitationPreview>> {
    let db = org.db();
    ratelimit::hit(
        db,
        &format!("invite-view:ip:{}", client.ip_string()),
        VIEW_PER_IP,
    )
    .await?;
    if !token_shape_ok(&token) {
        return Err(ApiError::not_found());
    }
    let row: Option<PreviewRow> =
        sqlx::query_as(concat!(preview_sql!(), " WHERE i.token_hash = $1"))
            .bind(token_hash(&token))
            .fetch_optional(db)
            .await?;
    row.map(|r| Json(r.into())).ok_or_else(ApiError::not_found)
}

/// Lời mời đang chờ gửi tới email của tôi.
#[utoipa::path(get, path = "/api/me/invitations", tag = "org",
    responses((status = 200, body = Vec<InvitationPreview>), (status = 401, body = ErrorBody)))]
pub async fn my_invitations(
    State(org): State<Org>,
    user: CurrentUser,
) -> ApiResult<Json<Vec<InvitationPreview>>> {
    let rows: Vec<PreviewRow> = sqlx::query_as(concat!(
        preview_sql!(),
        " WHERE i.email = $1 AND i.status = 'pending' AND i.expires_at > now() AND c.status = 'active'
          ORDER BY i.created_at DESC"
    ))
    .bind(&user.email)
    .fetch_all(org.db())
    .await?;
    Ok(Json(rows.into_iter().map(Into::into).collect()))
}

#[derive(sqlx::FromRow)]
struct PendingRow {
    chain_id: ChainId,
    chain_name: String,
    chain_status: String,
    email: String,
    all_branches: bool,
    permissions: DbJson<PermissionMap>,
    status: String,
    expires_at: DateTime<Utc>,
    invited_by: MemberId,
}

/// Lời mời của tôi (đúng email), khoá dòng. Không phải của tôi → 404 (không lộ là có).
async fn lock_mine(
    tx: &mut sqlx::PgConnection,
    user: &CurrentUser,
    id: Uuid,
) -> ApiResult<PendingRow> {
    let row: Option<PendingRow> = sqlx::query_as(
        "SELECT i.chain_id, c.name AS chain_name, c.status AS chain_status, i.email, i.all_branches,
                i.permissions, i.status, i.expires_at, i.invited_by
         FROM invitations i JOIN chains c ON c.id = i.chain_id
         WHERE i.id = $1 FOR UPDATE OF i",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    let row = row
        .filter(|r| r.email == user.email)
        .ok_or_else(ApiError::not_found)?;
    InvitationStatus::from_db(&row.status, row.expires_at).ensure_open()?;
    if row.chain_status == "locked" {
        return Err(chain_locked());
    }
    Ok(row)
}

fn respond_id(path: Result<Path<Uuid>, PathRejection>) -> ApiResult<Uuid> {
    path.map(|Path(id)| id).map_err(|_| ApiError::not_found())
}

/// Nhận lời mời → thành thành viên với phạm vi + quyền chủ chuỗi đã chọn. Phải đăng nhập đúng email được mời.
#[utoipa::path(post, path = "/api/me/invitations/{invitation_id}/accept", tag = "org",
    params(("invitation_id" = Uuid, Path)),
    responses((status = 200, body = AcceptedInvitation), (status = 401, body = ErrorBody), (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody, description = "`already_member`"),
        (status = 410, body = ErrorBody, description = "Đã nhận / từ chối / huỷ / hết hạn"), (status = 423, body = ErrorBody), (status = 429, body = ErrorBody)))]
pub async fn accept_invitation(
    State(org): State<Org>,
    client: ClientInfo,
    user: CurrentUser,
    path: Result<Path<Uuid>, PathRejection>,
) -> ApiResult<Json<AcceptedInvitation>> {
    let id = respond_id(path)?;
    let db = org.db();
    ratelimit::hit(
        db,
        &format!("invite-respond:user:{}", user.user_id),
        RESPOND_PER_USER,
    )
    .await?;

    let mut tx = db.begin().await?;
    let inv = lock_mine(&mut tx, &user, id).await?;
    let verified: bool =
        sqlx::query_scalar("SELECT email_verified_at IS NOT NULL FROM users WHERE id = $1")
            .bind(user.user_id)
            .fetch_one(&mut *tx)
            .await?;
    if !verified {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "email_unverified",
            "Vui lòng xác minh email trước.",
        ));
    }

    let existing: Option<(MemberId, String)> = sqlx::query_as(
        "SELECT id, status FROM members WHERE chain_id = $1 AND user_id = $2 FOR UPDATE",
    )
    .bind(inv.chain_id)
    .bind(user.user_id)
    .fetch_optional(&mut *tx)
    .await?;
    let member_id = match existing {
        Some((_, status)) if status != "removed" => {
            return Err(ApiError::conflict(
                "already_member",
                "Bạn đã là thành viên của doanh nghiệp này.",
            ));
        }
        // Đã bị gỡ trước đây → mở lại dòng cũ (nhật ký cũ vẫn trỏ đúng người).
        Some((member_id, _)) => {
            sqlx::query(
                "UPDATE members SET status = 'active', display_name = $3, updated_at = now()
                 WHERE chain_id = $1 AND id = $2",
            )
            .bind(inv.chain_id)
            .bind(member_id)
            .bind(&user.name)
            .execute(&mut *tx)
            .await?;
            member_id
        }
        None => {
            let member_id = MemberId::new();
            sqlx::query(
                "INSERT INTO members (id, chain_id, kind, user_id, display_name, all_branches, created_by)
                 SELECT $1, $2, 'human', $3, $4, false, user_id FROM members WHERE chain_id = $2 AND id = $5",
            )
            .bind(member_id)
            .bind(inv.chain_id)
            .bind(user.user_id)
            .bind(&user.name)
            .bind(inv.invited_by)
            .execute(&mut *tx)
            .await?;
            member_id
        }
    };

    let branch_ids: Vec<BranchId> = sqlx::query_scalar(
        "SELECT branch_id FROM invitation_branches WHERE chain_id = $1 AND invitation_id = $2",
    )
    .bind(inv.chain_id)
    .bind(id)
    .fetch_all(&mut *tx)
    .await?;
    // Menu đã bỏ / không còn giao được kể từ lúc mời: bỏ qua.
    let permissions = inv
        .permissions
        .0
        .into_iter()
        .filter(|(k, _)| access::grantable(org.catalog(), k))
        .collect();
    Scope {
        all_branches: inv.all_branches,
        branch_ids,
        permissions,
    }
    .write(&mut tx, inv.chain_id, member_id)
    .await?;
    sqlx::query(
        "UPDATE invitations SET status = 'accepted', responded_at = now(), member_id = $3
         WHERE chain_id = $1 AND id = $2",
    )
    .bind(inv.chain_id)
    .bind(id)
    .bind(member_id)
    .execute(&mut *tx)
    .await?;
    audit::record(
        &mut *tx,
        Event::new(Actor::Member(member_id.0), "invitation.accept")
            .chain(inv.chain_id)
            .target("invitation", id)
            .changes(json!({ "email": inv.email, "member_id": member_id }))
            .ip(client.ip_string()),
    )
    .await?;
    let owner: (String, String) = sqlx::query_as(
        "SELECT u.email, u.name FROM members m JOIN users u ON u.id = m.user_id
         WHERE m.chain_id = $1 AND m.is_owner",
    )
    .bind(inv.chain_id)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;

    org.mailer().send_in_background(mails::invitation_accepted(
        &owner.0,
        &owner.1,
        &user.name,
        &inv.chain_name,
        org.app_url(),
    ));
    Ok(Json(AcceptedInvitation {
        chain_id: inv.chain_id,
    }))
}

/// Từ chối lời mời. Phải đăng nhập đúng email được mời.
#[utoipa::path(post, path = "/api/me/invitations/{invitation_id}/decline", tag = "org",
    params(("invitation_id" = Uuid, Path)),
    responses((status = 204), (status = 401, body = ErrorBody), (status = 404, body = ErrorBody), (status = 410, body = ErrorBody), (status = 423, body = ErrorBody), (status = 429, body = ErrorBody)))]
pub async fn decline_invitation(
    State(org): State<Org>,
    client: ClientInfo,
    user: CurrentUser,
    path: Result<Path<Uuid>, PathRejection>,
) -> ApiResult<StatusCode> {
    let id = respond_id(path)?;
    let db = org.db();
    ratelimit::hit(
        db,
        &format!("invite-respond:user:{}", user.user_id),
        RESPOND_PER_USER,
    )
    .await?;
    let mut tx = db.begin().await?;
    let inv = lock_mine(&mut tx, &user, id).await?;
    sqlx::query(
        "UPDATE invitations SET status = 'declined', responded_at = now() WHERE chain_id = $1 AND id = $2",
    )
    .bind(inv.chain_id)
    .bind(id)
    .execute(&mut *tx)
    .await?;
    audit::record(
        &mut *tx,
        Event::new(Actor::User(user.user_id), "invitation.decline")
            .chain(inv.chain_id)
            .target("invitation", id)
            .ip(client.ip_string()),
    )
    .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expired_only_while_pending() {
        let past = Utc::now() - chrono::Duration::minutes(1);
        let future = Utc::now() + chrono::Duration::days(1);
        assert_eq!(
            InvitationStatus::from_db("pending", past),
            InvitationStatus::Expired
        );
        assert_eq!(
            InvitationStatus::from_db("pending", future),
            InvitationStatus::Pending
        );
        assert_eq!(
            InvitationStatus::from_db("accepted", past),
            InvitationStatus::Accepted
        );
        assert!(InvitationStatus::Pending.ensure_open().is_ok());
        assert!(InvitationStatus::Expired.ensure_open().is_err());
    }

    #[test]
    fn token_shape() {
        assert!(token_shape_ok(&crypto::random_token()));
        assert!(!token_shape_ok("ngan"));
        assert!(!token_shape_ok(&format!("{}/", "a".repeat(42))));
    }
}
