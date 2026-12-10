//! API chuỗi: ngách, danh sách chuỗi của tôi, tạo chuỗi, xem / sửa chuỗi.

use axum::{Json, extract::State, http::StatusCode};
use chrono::{DateTime, Utc};
use crewmate_audit::{self as audit, Actor, Event};
use crewmate_identity::CurrentUser;
use crewmate_kernel::{
    ApiError, ApiResult,
    error::ErrorBody,
    http::ClientInfo,
    ids::{BranchId, ChainId, MemberId, UserId},
    ratelimit::{self, Limit},
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sqlx::{PgPool, types::Json as DbJson};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{ChainCtx, Level, Org, access::Permission, branches::BranchInput, installs, validate};
use crewmate_apps::{Catalog, InstallCtx};

/// SQL danh sách chuỗi của 1 người (`$1` = user). Macro để ghép bằng `concat!` (SQL vẫn là hằng lúc biên dịch).
macro_rules! summary_sql {
    () => {
        "SELECT c.id, c.name, c.status, m.is_owner,
            (SELECT count(*) FROM branches b WHERE b.chain_id = c.id AND b.status = 'open') AS branch_count
         FROM members m JOIN chains c ON c.id = m.chain_id
         WHERE m.user_id = $1 AND m.kind = 'human' AND m.status = 'active'"
    };
}

/// Tạo chuỗi: tối đa 10 lần / giờ / người.
const CREATE_PER_USER: Limit = Limit::new(10, 3600);
/// Số chuỗi 1 người được làm chủ (chặn tạo tràn lan; nâng khi có gói cước).
const MAX_OWNED_CHAINS: i64 = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum ChainStatus {
    Active,
    /// Admin đã khoá: mọi API của chuỗi trả 423.
    Locked,
}

impl ChainStatus {
    fn from_db(s: &str) -> Self {
        if s == "locked" {
            Self::Locked
        } else {
            Self::Active
        }
    }
}

/// 1 dòng trong danh sách chuỗi của tôi (nút đổi chuỗi, màn chọn chuỗi).
#[derive(Debug, Serialize, ToSchema)]
pub struct ChainSummary {
    pub id: ChainId,
    pub name: String,
    pub status: ChainStatus,
    /// Tôi là chủ chuỗi này.
    pub is_owner: bool,
    /// Số chi nhánh đang mở.
    pub branch_count: i64,
}

#[derive(sqlx::FromRow)]
struct SummaryRow {
    id: ChainId,
    name: String,
    status: String,
    is_owner: bool,
    branch_count: i64,
}

impl From<SummaryRow> for ChainSummary {
    fn from(r: SummaryRow) -> Self {
        Self {
            id: r.id,
            name: r.name,
            status: ChainStatus::from_db(&r.status),
            is_owner: r.is_owner,
            branch_count: r.branch_count,
        }
    }
}

#[derive(Deserialize, ToSchema)]
pub struct CreateChainInput {
    /// Web tạo 1 lần mỗi khi mở màn tạo chuỗi. Gửi lại cùng giá trị (bấm 2 lần, mạng chập chờn) → vẫn 1 chuỗi.
    pub request_id: Uuid,
    pub name: String,
    pub phone: Option<String>,
    pub niche_key: String,
    /// App (ngoài app lõi) muốn cài; app phụ thuộc tự cài kèm. Bỏ trống = app của ngách.
    #[serde(default)]
    pub app_ids: Option<Vec<String>>,
    /// Chi nhánh đầu tiên.
    pub branch: BranchInput,
}

#[derive(Deserialize, ToSchema)]
pub struct UpdateChainInput {
    pub name: String,
    /// Bỏ trống = xoá số điện thoại.
    pub phone: Option<String>,
}

/// Quyền của tôi trong chuỗi.
#[derive(Serialize, ToSchema)]
pub struct MyMembership {
    pub member_id: MemberId,
    pub is_owner: bool,
    /// Mọi chi nhánh (kể cả chi nhánh mở sau này).
    pub all_branches: bool,
    /// Chi nhánh được vào khi `all_branches = false`.
    pub branch_ids: Vec<BranchId>,
    /// Chủ chuỗi: rỗng (có mọi quyền).
    pub permissions: Vec<Permission>,
}

/// Menu tôi được thấy, theo thứ tự hiện trên thanh bên.
#[derive(Serialize, ToSchema)]
pub struct MenuView {
    pub key: String,
    pub label: String,
    pub level: Level,
    /// Chỉ chủ chuỗi thấy; không giao được cho thành viên khác.
    pub owner_only: bool,
}

#[derive(Serialize, ToSchema)]
pub struct ChainDetail {
    pub id: ChainId,
    pub name: String,
    pub phone: Option<String>,
    pub niche_key: String,
    pub niche_name: String,
    pub status: ChainStatus,
    pub created_at: DateTime<Utc>,
    pub me: MyMembership,
    pub menus: Vec<MenuView>,
}

#[derive(sqlx::FromRow)]
struct ChainRow {
    id: ChainId,
    name: String,
    phone: Option<String>,
    niche_key: String,
    status: String,
    created_at: DateTime<Utc>,
}

// ---------- Handler ----------

/// Chuỗi tôi là thành viên (kể cả chuỗi đang bị khoá, để hiện trạng thái).
#[utoipa::path(get, path = "/api/chains", tag = "org",
    responses((status = 200, body = Vec<ChainSummary>), (status = 401, body = ErrorBody)))]
pub async fn list_chains(
    State(org): State<Org>,
    user: CurrentUser,
) -> ApiResult<Json<Vec<ChainSummary>>> {
    let rows: Vec<SummaryRow> = sqlx::query_as(concat!(summary_sql!(), " ORDER BY c.created_at"))
        .bind(user.user_id)
        .fetch_all(org.db())
        .await?;
    Ok(Json(rows.into_iter().map(Into::into).collect()))
}

async fn summary(db: &PgPool, user_id: UserId, chain_id: ChainId) -> ApiResult<ChainSummary> {
    let row: Option<SummaryRow> = sqlx::query_as(concat!(summary_sql!(), " AND c.id = $2"))
        .bind(user_id)
        .bind(chain_id)
        .fetch_optional(db)
        .await?;
    row.map(Into::into).ok_or_else(ApiError::not_found)
}

/// Tạo chuỗi + chi nhánh đầu + mình làm chủ, trong 1 transaction.
/// Cùng `request_id` gửi lại → trả chuỗi đã tạo (200), không tạo thêm.
#[utoipa::path(post, path = "/api/chains", tag = "org", request_body = CreateChainInput,
    responses((status = 201, body = ChainSummary), (status = 200, body = ChainSummary, description = "Đã tạo trước đó với cùng request_id"),
        (status = 400, body = ErrorBody), (status = 401, body = ErrorBody), (status = 409, body = ErrorBody), (status = 429, body = ErrorBody)))]
pub async fn create_chain(
    State(org): State<Org>,
    client: ClientInfo,
    user: CurrentUser,
    Json(input): Json<CreateChainInput>,
) -> ApiResult<(StatusCode, Json<ChainSummary>)> {
    let db = org.db();
    if let Some(id) = created_with(db, user.user_id, input.request_id).await? {
        return Ok((StatusCode::OK, Json(summary(db, user.user_id, id).await?)));
    }

    let name = validate::text(&input.name, "Tên doanh nghiệp", 100, true)?;
    let phone = validate::phone(input.phone.as_deref())?;
    let catalog = org.catalog();
    let niche = catalog
        .niche(&input.niche_key)
        .ok_or_else(|| ApiError::bad_request("invalid_niche", "Ngách không hợp lệ."))?;
    let mut app_ids: Vec<&str> = catalog.core_ids().collect();
    match &input.app_ids {
        Some(ids) => app_ids.extend(ids.iter().map(String::as_str)),
        None => app_ids.extend(niche.apps),
    }
    // Kiểm trước khi ghi gì: app lạ → 400.
    catalog
        .with_dependencies(app_ids.iter().copied())
        .map_err(|e| ApiError::bad_request("invalid_app", format!("App không có: {}.", e.0)))?;
    let branch = input.branch.validate()?;

    ratelimit::hit(
        db,
        &format!("chain-create:user:{}", user.user_id),
        CREATE_PER_USER,
    )
    .await?;
    let owned: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM members WHERE user_id = $1 AND is_owner AND status = 'active'",
    )
    .bind(user.user_id)
    .fetch_one(db)
    .await?;
    if owned >= MAX_OWNED_CHAINS {
        return Err(ApiError::conflict(
            "too_many_chains",
            format!("Mỗi tài khoản làm chủ tối đa {MAX_OWNED_CHAINS} doanh nghiệp."),
        ));
    }

    let chain_id = ChainId::new();
    let mut tx = db.begin().await?;
    let inserted = sqlx::query(
        "INSERT INTO chains (id, name, phone, niche_key, created_by, create_request_id)
         VALUES ($1, $2, $3, $4, $5, $6)
         ON CONFLICT (created_by, create_request_id) DO NOTHING",
    )
    .bind(chain_id)
    .bind(&name)
    .bind(&phone)
    .bind(niche.key)
    .bind(user.user_id)
    .bind(input.request_id)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if inserted == 0 {
        // 2 request cùng request_id chạy song song: request kia đã tạo xong.
        tx.rollback().await?;
        let id = created_with(db, user.user_id, input.request_id)
            .await?
            .ok_or_else(ApiError::not_found)?;
        return Ok((StatusCode::OK, Json(summary(db, user.user_id, id).await?)));
    }

    let branch_id = BranchId::new();
    sqlx::query(
        "INSERT INTO branches (id, chain_id, name, address, phone, opening_hours)
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(branch_id)
    .bind(chain_id)
    .bind(&branch.name)
    .bind(&branch.address)
    .bind(&branch.phone)
    .bind(DbJson(&branch.opening_hours))
    .execute(&mut *tx)
    .await?;

    let owner_id = MemberId::new();
    sqlx::query(
        "INSERT INTO members (id, chain_id, kind, user_id, display_name, is_owner, all_branches, created_by)
         VALUES ($1, $2, 'human', $3, $4, true, true, $3)",
    )
    .bind(owner_id)
    .bind(chain_id)
    .bind(user.user_id)
    .bind(&user.name)
    .execute(&mut *tx)
    .await?;

    let installed = installs::activate(
        &mut tx,
        catalog,
        InstallCtx {
            chain_id,
            member_id: owner_id,
        },
        &app_ids,
    )
    .await?;

    for (role_name, all_branches, perms) in default_roles(catalog, &installed) {
        sqlx::query(
            "INSERT INTO role_templates (id, chain_id, name, all_branches, permissions)
             VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(Uuid::now_v7())
        .bind(chain_id)
        .bind(role_name)
        .bind(all_branches)
        .bind(perms)
        .execute(&mut *tx)
        .await?;
    }

    audit::record(
        &mut *tx,
        Event::new(Actor::User(user.user_id), "chain.create")
            .chain(chain_id)
            .target("chain", chain_id.0)
            .changes(json!({
                "name": name,
                "niche": niche.key,
                "first_branch": { "id": branch_id, "name": branch.name },
                "apps": installed,
            }))
            .ip(client.ip_string()),
    )
    .await?;
    tx.commit().await?;

    Ok((
        StatusCode::CREATED,
        Json(summary(db, user.user_id, chain_id).await?),
    ))
}

async fn created_with(
    db: &PgPool,
    user_id: UserId,
    request_id: Uuid,
) -> sqlx::Result<Option<ChainId>> {
    sqlx::query_scalar("SELECT id FROM chains WHERE created_by = $1 AND create_request_id = $2")
        .bind(user_id)
        .bind(request_id)
        .fetch_optional(db)
        .await
}

/// Vai mẫu có sẵn khi tạo chuỗi: (tên, mọi chi nhánh, quyền theo menu của các app vừa cài).
fn default_roles(catalog: &Catalog, apps: &[&str]) -> [(&'static str, bool, Value); 2] {
    let grant = |level: Level| -> Value {
        let map: Map<String, Value> = catalog
            .menus()
            .filter(|(app, m)| apps.contains(&app.id) && !m.owner_only)
            .map(|(_, m)| (m.key.to_owned(), Value::from(level.as_str())))
            .collect();
        Value::Object(map)
    };
    [
        ("Quản lý", true, grant(Level::Edit)),
        // Hộp thư khách + Khách hàng `sửa`: thêm khi 2 menu đó có (đặc tả mục 5).
        ("Nhân viên", false, grant(Level::View)),
    ]
}

/// Chuỗi + quyền của tôi + menu tôi được thấy.
#[utoipa::path(get, path = "/api/chains/{chain_id}", tag = "org",
    params(("chain_id" = ChainId, Path)),
    responses((status = 200, body = ChainDetail), (status = 401, body = ErrorBody), (status = 404, body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn get_chain(State(org): State<Org>, ctx: ChainCtx) -> ApiResult<Json<ChainDetail>> {
    let row: ChainRow = sqlx::query_as(
        "SELECT id, name, phone, niche_key, status, created_at FROM chains WHERE id = $1",
    )
    .bind(ctx.chain_id)
    .fetch_one(org.db())
    .await?;

    let mut permissions: Vec<Permission> = ctx
        .permissions()
        .filter(|(k, _)| ctx.level(k).is_some())
        .map(|(k, level)| Permission {
            menu: k.to_owned(),
            level,
        })
        .collect();
    permissions.sort_by(|a, b| a.menu.cmp(&b.menu));
    let menus = ctx
        .catalog()
        .menus()
        .filter_map(|(_, m)| {
            ctx.level(m.key).map(|level| MenuView {
                key: m.key.into(),
                label: m.label.into(),
                level,
                owner_only: m.owner_only,
            })
        })
        .collect();

    Ok(Json(ChainDetail {
        id: row.id,
        name: row.name,
        phone: row.phone,
        niche_name: org
            .catalog()
            .niche(&row.niche_key)
            .map_or_else(|| row.niche_key.clone(), |n| n.name.to_owned()),
        niche_key: row.niche_key,
        status: ChainStatus::from_db(&row.status),
        created_at: row.created_at,
        me: MyMembership {
            member_id: ctx.member_id,
            is_owner: ctx.is_owner,
            all_branches: ctx.is_owner || ctx.all_branches,
            branch_ids: ctx.branch_ids.clone(),
            permissions,
        },
        menus,
    }))
}

/// Sửa tên / số điện thoại chuỗi (chỉ chủ chuỗi).
#[utoipa::path(patch, path = "/api/chains/{chain_id}", tag = "org",
    params(("chain_id" = ChainId, Path)), request_body = UpdateChainInput,
    responses((status = 200, body = ChainSummary), (status = 400, body = ErrorBody), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn update_chain(
    State(org): State<Org>,
    client: ClientInfo,
    ctx: ChainCtx,
    Json(input): Json<UpdateChainInput>,
) -> ApiResult<Json<ChainSummary>> {
    ctx.require_owner()?;
    let name = validate::text(&input.name, "Tên doanh nghiệp", 100, true)?;
    let phone = validate::phone(input.phone.as_deref())?;
    let db = org.db();

    let mut tx = db.begin().await?;
    let before: (String, Option<String>) =
        sqlx::query_as("SELECT name, phone FROM chains WHERE id = $1 FOR UPDATE")
            .bind(ctx.chain_id)
            .fetch_one(&mut *tx)
            .await?;
    sqlx::query("UPDATE chains SET name = $2, phone = $3, updated_at = now() WHERE id = $1")
        .bind(ctx.chain_id)
        .bind(&name)
        .bind(&phone)
        .execute(&mut *tx)
        .await?;
    audit::record(
        &mut *tx,
        Event::new(Actor::Member(ctx.member_id.0), "chain.update")
            .chain(ctx.chain_id)
            .target("chain", ctx.chain_id.0)
            .changes(json!({
                "before": { "name": before.0, "phone": before.1 },
                "after": { "name": name, "phone": phone },
            }))
            .ip(client.ip_string()),
    )
    .await?;
    tx.commit().await?;

    Ok(Json(summary(db, ctx.user_id, ctx.chain_id).await?))
}
