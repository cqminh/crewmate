//! Kết nối Haravan: chủ doanh nghiệp dán access token của private app; gắn kho Haravan ↔ chi nhánh;
//! đồng bộ ngay; gỡ kết nối (sản phẩm giữ, thành tự quản lý).

pub mod client;
pub mod sync;

use axum::{
    Json,
    extract::{Path, State, rejection::PathRejection},
    http::StatusCode,
};
use chrono::{DateTime, Utc};
use crewmate_audit::{self as audit, Actor, Event};
use crewmate_commerce::VariantId;
use crewmate_identity::CurrentUser;
use crewmate_kernel::{
    ApiError, ApiResult, SecretString,
    error::ErrorBody,
    http::ClientInfo,
    ids::{BranchId, ChainId},
};
use crewmate_org::ChainCtx;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgConnection;
use utoipa::ToSchema;

use crate::{Inventory, TOKEN_PURPOSE, can_read, can_write};
use client::{HaravanApi, HaravanError, id_of, qty, text};

#[derive(Serialize, ToSchema)]
pub struct HaravanLocationView {
    /// Id kho / địa điểm bên Haravan.
    pub id: i64,
    pub name: String,
    pub is_primary: bool,
    /// Chi nhánh đã gắn; `None` = chưa gắn (không đồng bộ tồn của kho này).
    pub branch_id: Option<BranchId>,
}

#[derive(Serialize, ToSchema)]
pub struct HaravanView {
    pub connected: bool,
    pub shop_name: Option<String>,
    pub shop_domain: Option<String>,
    /// 4 ký tự cuối của token.
    pub token_hint: Option<String>,
    pub connected_at: Option<DateTime<Utc>>,
    pub synced_at: Option<DateTime<Utc>>,
    /// Lỗi lần đồng bộ gần nhất (giữ tới khi đồng bộ xong lần sau).
    pub sync_error: Option<String>,
    /// Đang đồng bộ.
    pub syncing: bool,
    pub next_sync_at: Option<DateTime<Utc>>,
    /// Số sản phẩm đang đồng bộ từ Haravan.
    pub products: i64,
    pub locations: Vec<HaravanLocationView>,
}

#[derive(sqlx::FromRow)]
struct ShopRow {
    shop_name: String,
    shop_domain: String,
    token_hint: String,
    connected_at: DateTime<Utc>,
    synced_at: Option<DateTime<Utc>>,
    sync_error: Option<String>,
    syncing: bool,
    next_sync_at: DateTime<Utc>,
}

pub(crate) async fn view_of(conn: &mut PgConnection, chain_id: ChainId) -> ApiResult<HaravanView> {
    let shop: Option<ShopRow> = sqlx::query_as(
        "SELECT shop_name, shop_domain, token_hint, connected_at, synced_at, sync_error,
            coalesce(locked_until > now(), false) AS syncing, next_sync_at
         FROM haravan_shops WHERE chain_id = $1",
    )
    .bind(chain_id)
    .fetch_optional(&mut *conn)
    .await?;
    let Some(s) = shop else {
        return Ok(HaravanView {
            connected: false,
            shop_name: None,
            shop_domain: None,
            token_hint: None,
            connected_at: None,
            synced_at: None,
            sync_error: None,
            syncing: false,
            next_sync_at: None,
            products: 0,
            locations: Vec::new(),
        });
    };
    let products: i64 =
        sqlx::query_scalar("SELECT count(*) FROM haravan_products WHERE chain_id = $1")
            .bind(chain_id)
            .fetch_one(&mut *conn)
            .await?;
    let locations: Vec<(i64, String, bool, Option<BranchId>)> = sqlx::query_as(
        "SELECT haravan_location_id, name, is_primary, branch_id FROM haravan_locations
         WHERE chain_id = $1 ORDER BY is_primary DESC, name",
    )
    .bind(chain_id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(HaravanView {
        connected: true,
        shop_name: Some(s.shop_name),
        shop_domain: Some(s.shop_domain).filter(|d| !d.is_empty()),
        token_hint: Some(s.token_hint),
        connected_at: Some(s.connected_at),
        synced_at: s.synced_at,
        sync_error: s.sync_error,
        syncing: s.syncing,
        next_sync_at: Some(s.next_sync_at),
        products,
        locations: locations
            .into_iter()
            .map(|(id, name, is_primary, branch_id)| HaravanLocationView {
                id,
                name,
                is_primary,
                branch_id,
            })
            .collect(),
    })
}

/// Token Haravan đã lưu của doanh nghiệp (giải mã); chưa kết nối → `None`.
pub(crate) async fn token_of(
    inv: &Inventory,
    chain_id: ChainId,
) -> ApiResult<Option<SecretString>> {
    let sealed: Option<String> =
        sqlx::query_scalar("SELECT token_enc FROM haravan_shops WHERE chain_id = $1")
            .bind(chain_id)
            .fetch_optional(inv.db())
            .await?;
    sealed.map(|s| inv.open_token(&s)).transpose()
}

/// Tồn 1 biến thể ở 1 kho Haravan.
#[derive(Debug, Clone, Copy)]
pub(crate) struct LiveLevel {
    pub on_hand: i64,
    pub committed: i64,
    pub incoming: i64,
}

impl LiveLevel {
    pub(crate) fn from_row(r: &Value) -> Self {
        Self {
            on_hand: qty(&r["qty_onhand"]).unwrap_or(0),
            committed: qty(&r["qty_commited"]).unwrap_or(0),
            incoming: qty(&r["qty_incoming"]).unwrap_or(0),
        }
    }
}

/// Đọc tồn trực tiếp trên Haravan (không có dòng = 0).
pub(crate) async fn live_level(
    api: &HaravanApi<'_>,
    location_id: i64,
    variant_id: i64,
) -> Result<LiveLevel, HaravanError> {
    let rows = api
        .inventory_locations(&[location_id], &[variant_id])
        .await?;
    Ok(rows
        .iter()
        .find(|r| {
            id_of(&r["loc_id"]) == Some(location_id) && id_of(&r["variant_id"]) == Some(variant_id)
        })
        .map(LiveLevel::from_row)
        .unwrap_or(LiveLevel {
            on_hand: 0,
            committed: 0,
            incoming: 0,
        }))
}

fn clamp_i32(v: i64) -> i32 {
    v.clamp(i32::MIN.into(), i32::MAX.into()) as i32
}

/// Ghi số của Haravan vào tồn của mình. Trả tồn thực tế trước đó (`None` = chưa có dòng).
pub(crate) async fn write_level(
    conn: &mut PgConnection,
    chain_id: ChainId,
    variant: VariantId,
    branch: BranchId,
    l: &LiveLevel,
) -> sqlx::Result<Option<i32>> {
    let before: Option<i32> = sqlx::query_scalar(
        "SELECT on_hand FROM stock_levels WHERE chain_id = $1 AND variant_id = $2 AND branch_id = $3",
    )
    .bind(chain_id)
    .bind(variant)
    .bind(branch)
    .fetch_optional(&mut *conn)
    .await?;
    sqlx::query(
        "INSERT INTO stock_levels (chain_id, variant_id, branch_id, on_hand, committed, incoming)
         VALUES ($1, $2, $3, $4, $5, $6)
         ON CONFLICT (variant_id, branch_id) DO UPDATE SET on_hand = EXCLUDED.on_hand,
            committed = EXCLUDED.committed, incoming = EXCLUDED.incoming, updated_at = now()",
    )
    .bind(chain_id)
    .bind(variant)
    .bind(branch)
    .bind(clamp_i32(l.on_hand))
    .bind(clamp_i32(l.committed.max(0)))
    .bind(clamp_i32(l.incoming.max(0)))
    .execute(conn)
    .await?;
    Ok(before)
}

fn audit_event(ctx: &ChainCtx, action: &'static str, client: &ClientInfo) -> Event {
    Event::new(Actor::Member(ctx.member_id.0), action)
        .chain(ctx.chain_id)
        .ip(client.ip_string())
}

fn hint(token: &str) -> String {
    let chars: Vec<char> = token.chars().collect();
    chars[chars.len().saturating_sub(4)..].iter().collect()
}

/// Trạng thái kết nối Haravan + kho Haravan ↔ chi nhánh.
#[utoipa::path(get, path = "/api/chains/{chain_id}/haravan", operation_id = "haravan_get", tag = "inventory",
    params(("chain_id" = ChainId, Path)),
    responses((status = 200, body = HaravanView), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn get_shop(State(inv): State<Inventory>, ctx: ChainCtx) -> ApiResult<Json<HaravanView>> {
    can_read(&ctx)?;
    let mut conn = inv.db().acquire().await?;
    Ok(Json(view_of(&mut conn, ctx.chain_id).await?))
}

#[derive(Deserialize, ToSchema)]
pub struct HaravanConnectInput {
    /// Access token của private app (Haravan → Ứng dụng → Private app).
    pub token: SecretString,
}

/// Lỗi khi kiểm token lúc kết nối → lời báo cho chủ doanh nghiệp.
fn connect_error(e: &HaravanError, what: &str) -> ApiError {
    match e {
        HaravanError::Auth(_) => ApiError::bad_request(
            "invalid_token",
            format!(
                "Haravan không nhận token này hoặc token thiếu quyền {what}. Kiểm tra lại private app."
            ),
        ),
        other => {
            tracing::warn!("kiểm token Haravan lỗi: {other}");
            ApiError::new(
                StatusCode::BAD_GATEWAY,
                "haravan_unreachable",
                "Chưa liên lạc được với Haravan. Thử lại sau ít phút.",
            )
        }
    }
}

/// Kết nối / đổi token Haravan (chỉ chủ doanh nghiệp, cần xác nhận lại mật khẩu). Kiểm token bằng chính các
/// lời gọi sẽ dùng (shop, kho, sản phẩm, tồn kho); sai → 400 `invalid_token`, không lưu. Xong → đồng bộ ngay.
/// Đổi sang shop Haravan khác → bỏ liên kết cũ (sản phẩm cũ thành tự quản lý).
#[utoipa::path(put, path = "/api/chains/{chain_id}/haravan", operation_id = "haravan_connect", tag = "inventory",
    params(("chain_id" = ChainId, Path)), request_body = HaravanConnectInput,
    responses((status = 200, body = HaravanView),
              (status = 400, description = "`invalid_token`", body = ErrorBody),
              (status = 403, description = "`owner_only` / `reauth_required`", body = ErrorBody),
              (status = 404, body = ErrorBody), (status = 423, body = ErrorBody),
              (status = 502, description = "`haravan_unreachable`", body = ErrorBody),
              (status = 503, description = "`encryption_unavailable`", body = ErrorBody)))]
pub async fn connect(
    State(inv): State<Inventory>,
    user: CurrentUser,
    client: ClientInfo,
    ctx: ChainCtx,
    Json(input): Json<HaravanConnectInput>,
) -> ApiResult<Json<HaravanView>> {
    ctx.require_app(crate::APP_ID)?;
    ctx.require_owner()?;
    user.require_recent_auth()?;
    let token = input.token.expose().trim();
    if token.len() < 10
        || token.len() > 1000
        || !token.is_ascii()
        || token.contains(char::is_whitespace)
    {
        return Err(ApiError::bad_request(
            "invalid_token",
            "Access token không hợp lệ.",
        ));
    }
    let cipher = inv.cipher()?;
    let api = inv.haravan().with_token(token);
    let shop = api
        .shop()
        .await
        .map_err(|e| connect_error(&e, "đọc thông tin cửa hàng (com.read_shop)"))?;
    let shop_id = id_of(&shop["id"])
        .ok_or_else(|| ApiError::Internal(anyhow::anyhow!("Haravan trả shop không có id")))?;
    let locations = api
        .locations()
        .await
        .map_err(|e| connect_error(&e, "đọc kho (com.read_shop)"))?;
    api.products(1, 1)
        .await
        .map_err(|e| connect_error(&e, "đọc sản phẩm (com.read_products)"))?;
    if let Some(first) = locations.iter().find_map(|l| id_of(&l["id"])) {
        // Lọc theo 1 biến thể không có thật: chỉ để kiểm quyền đọc tồn kho.
        api.inventory_locations(&[first], &[1])
            .await
            .map_err(|e| connect_error(&e, "đọc tồn kho (com.read_inventories)"))?;
    }
    let shop_name: String = text(&shop["name"]).chars().take(200).collect();
    let domain = {
        let d = text(&shop["domain"]);
        if d.is_empty() {
            text(&shop["myharavan_domain"])
        } else {
            d
        }
    };

    let mut tx = inv.db().begin().await?;
    sqlx::query("SELECT 1 FROM chains WHERE id = $1 FOR UPDATE")
        .bind(ctx.chain_id)
        .execute(&mut *tx)
        .await?;
    let previous: Option<i64> =
        sqlx::query_scalar("SELECT shop_id FROM haravan_shops WHERE chain_id = $1")
            .bind(ctx.chain_id)
            .fetch_optional(&mut *tx)
            .await?;
    if previous.is_some_and(|p| p != shop_id) {
        unlink(&mut tx, ctx.chain_id).await?;
    }
    sqlx::query(
        "INSERT INTO haravan_shops (chain_id, token_enc, token_hint, shop_id, shop_name, shop_domain, connected_by, next_sync_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, now())
         ON CONFLICT (chain_id) DO UPDATE SET token_enc = EXCLUDED.token_enc, token_hint = EXCLUDED.token_hint,
            shop_id = EXCLUDED.shop_id, shop_name = EXCLUDED.shop_name, shop_domain = EXCLUDED.shop_domain,
            connected_by = EXCLUDED.connected_by, connected_at = now(), next_sync_at = now(),
            sync_error = NULL, sync_failures = 0",
    )
    .bind(ctx.chain_id)
    .bind(cipher.encrypt(TOKEN_PURPOSE, token))
    .bind(hint(token))
    .bind(shop_id)
    .bind(&shop_name)
    .bind(domain.chars().take(200).collect::<String>())
    .bind(ctx.member_id)
    .execute(&mut *tx)
    .await?;
    sync::write_locations(&mut tx, ctx.chain_id, &locations).await?;
    // Kho chính của Haravan tự gắn với chi nhánh đầu tiên (chủ đổi được).
    sqlx::query(
        "UPDATE haravan_locations l SET branch_id = (
            SELECT b.id FROM branches b WHERE b.chain_id = l.chain_id AND b.status = 'open' ORDER BY b.created_at LIMIT 1)
         WHERE l.chain_id = $1 AND l.is_primary
           AND NOT EXISTS (SELECT 1 FROM haravan_locations x WHERE x.chain_id = l.chain_id AND x.branch_id IS NOT NULL)",
    )
    .bind(ctx.chain_id)
    .execute(&mut *tx)
    .await?;
    audit::record(
        &mut *tx,
        audit_event(&ctx, "inventory.haravan.connect", &client)
            .changes(json!({ "shop": shop_name, "shop_id": shop_id, "hint": hint(token) })),
    )
    .await?;
    tx.commit().await?;
    sync::spawn_one(inv.clone(), ctx.chain_id);
    let mut conn = inv.db().acquire().await?;
    Ok(Json(view_of(&mut conn, ctx.chain_id).await?))
}

/// Bỏ liên kết Haravan: sản phẩm giữ nguyên, thành tự quản lý.
async fn unlink(conn: &mut PgConnection, chain_id: ChainId) -> sqlx::Result<()> {
    for sql in [
        "DELETE FROM haravan_variants WHERE chain_id = $1",
        "DELETE FROM haravan_products WHERE chain_id = $1",
        "DELETE FROM haravan_locations WHERE chain_id = $1",
        "UPDATE products SET managed_by = NULL, updated_at = now() WHERE chain_id = $1 AND managed_by = 'haravan'",
    ] {
        sqlx::query(sql).bind(chain_id).execute(&mut *conn).await?;
    }
    Ok(())
}

/// Gỡ kết nối Haravan (chỉ chủ doanh nghiệp, cần xác nhận lại mật khẩu). Sản phẩm + tồn kho giữ nguyên,
/// thành tự quản lý trong Crewmate.
#[utoipa::path(delete, path = "/api/chains/{chain_id}/haravan", operation_id = "haravan_disconnect", tag = "inventory",
    params(("chain_id" = ChainId, Path)),
    responses((status = 200, body = HaravanView),
              (status = 403, description = "`owner_only` / `reauth_required`", body = ErrorBody),
              (status = 404, body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn disconnect(
    State(inv): State<Inventory>,
    user: CurrentUser,
    client: ClientInfo,
    ctx: ChainCtx,
) -> ApiResult<Json<HaravanView>> {
    ctx.require_app(crate::APP_ID)?;
    ctx.require_owner()?;
    user.require_recent_auth()?;
    let mut tx = inv.db().begin().await?;
    let shop: Option<String> =
        sqlx::query_scalar("SELECT shop_name FROM haravan_shops WHERE chain_id = $1 FOR UPDATE")
            .bind(ctx.chain_id)
            .fetch_optional(&mut *tx)
            .await?;
    let shop = shop.ok_or_else(ApiError::not_found)?;
    unlink(&mut tx, ctx.chain_id).await?;
    sqlx::query("DELETE FROM haravan_shops WHERE chain_id = $1")
        .bind(ctx.chain_id)
        .execute(&mut *tx)
        .await?;
    audit::record(
        &mut *tx,
        audit_event(&ctx, "inventory.haravan.disconnect", &client).changes(json!({ "shop": shop })),
    )
    .await?;
    let view = view_of(&mut tx, ctx.chain_id).await?;
    tx.commit().await?;
    Ok(Json(view))
}

/// Đồng bộ ngay (quyền Kho mức sửa). Chạy nền; đang chạy thì thôi.
#[utoipa::path(post, path = "/api/chains/{chain_id}/haravan/sync", operation_id = "haravan_sync", tag = "inventory",
    params(("chain_id" = ChainId, Path)),
    responses((status = 202, body = HaravanView), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn sync_now(
    State(inv): State<Inventory>,
    ctx: ChainCtx,
) -> ApiResult<(StatusCode, Json<HaravanView>)> {
    can_write(&ctx)?;
    let mut conn = inv.db().acquire().await?;
    let found = sqlx::query("UPDATE haravan_shops SET next_sync_at = now() WHERE chain_id = $1")
        .bind(ctx.chain_id)
        .execute(&mut *conn)
        .await?;
    if found.rows_affected() == 0 {
        return Err(ApiError::not_found());
    }
    sync::spawn_one(inv.clone(), ctx.chain_id);
    let mut view = view_of(&mut conn, ctx.chain_id).await?;
    view.syncing = true;
    Ok((StatusCode::ACCEPTED, Json(view)))
}

#[derive(Deserialize)]
pub struct LocationPath {
    #[allow(dead_code)]
    chain_id: ChainId,
    location_id: i64,
}

#[derive(Deserialize, ToSchema)]
pub struct LocationMapInput {
    /// Chi nhánh gắn với kho Haravan này; `null` = bỏ gắn.
    pub branch_id: Option<BranchId>,
}

/// Gắn kho Haravan ↔ chi nhánh (chỉ chủ doanh nghiệp). 1 chi nhánh chỉ gắn 1 kho (409 `branch_taken`).
/// Gắn xong → đồng bộ ngay để lấy tồn của kho đó.
#[utoipa::path(put, path = "/api/chains/{chain_id}/haravan/locations/{location_id}", operation_id = "haravan_map_location", tag = "inventory",
    params(("chain_id" = ChainId, Path), ("location_id" = i64, Path)), request_body = LocationMapInput,
    responses((status = 200, body = HaravanView), (status = 400, body = ErrorBody), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody),
              (status = 409, description = "`branch_taken`", body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn map_location(
    State(inv): State<Inventory>,
    client: ClientInfo,
    ctx: ChainCtx,
    path: Result<Path<LocationPath>, PathRejection>,
    Json(input): Json<LocationMapInput>,
) -> ApiResult<Json<HaravanView>> {
    let location_id = path
        .map(|Path(p)| p.location_id)
        .map_err(|_| ApiError::not_found())?;
    ctx.require_app(crate::APP_ID)?;
    ctx.require_owner()?;
    let mut tx = inv.db().begin().await?;
    if let Some(b) = input.branch_id {
        let ok: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM branches WHERE chain_id = $1 AND id = $2 AND status = 'open')",
        )
        .bind(ctx.chain_id)
        .bind(b)
        .fetch_one(&mut *tx)
        .await?;
        if !ok {
            return Err(ApiError::bad_request(
                "invalid_branch",
                "Chi nhánh không hợp lệ.",
            ));
        }
    }
    let updated = sqlx::query(
        "UPDATE haravan_locations SET branch_id = $3 WHERE chain_id = $1 AND haravan_location_id = $2",
    )
    .bind(ctx.chain_id)
    .bind(location_id)
    .bind(input.branch_id)
    .execute(&mut *tx)
    .await
    .map_err(|e| match &e {
        sqlx::Error::Database(d) if d.is_unique_violation() => ApiError::conflict(
            "branch_taken",
            "Chi nhánh này đã gắn với 1 kho Haravan khác.",
        ),
        _ => e.into(),
    })?;
    if updated.rows_affected() == 0 {
        return Err(ApiError::not_found());
    }
    sqlx::query("UPDATE haravan_shops SET next_sync_at = now() WHERE chain_id = $1")
        .bind(ctx.chain_id)
        .execute(&mut *tx)
        .await?;
    audit::record(
        &mut *tx,
        audit_event(&ctx, "inventory.haravan.map_location", &client)
            .changes(json!({ "location_id": location_id, "branch_id": input.branch_id })),
    )
    .await?;
    let view = view_of(&mut tx, ctx.chain_id).await?;
    tx.commit().await?;
    sync::spawn_one(inv.clone(), ctx.chain_id);
    Ok(Json(view))
}
