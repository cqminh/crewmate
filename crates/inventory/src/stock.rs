//! Tồn kho: danh sách theo chi nhánh, điều chỉnh, lịch sử, theo dõi tồn / ngưỡng sắp hết.
//! Xem: menu `inventory` mức xem; điều chỉnh / cài đặt: mức sửa. Chỉ chi nhánh được giao.

use std::collections::HashMap;

use axum::{
    Json,
    extract::{Query, State, rejection::QueryRejection},
    http::StatusCode,
};
use chrono::{DateTime, Utc};
use crewmate_commerce::{ProductId, VariantId};
use crewmate_kernel::{
    ApiError, ApiResult,
    error::ErrorBody,
    ids::{BranchId, ChainId, MemberId},
};
use crewmate_org::{ChainCtx, validate};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::{
    Inventory, can_read, can_write,
    haravan::{self, client::HaravanError},
};

const PAGE_SIZE: i64 = 50;
/// Số lượng tối đa 1 lần nhập / tồn tối đa.
const MAX_QTY: i64 = 1_000_000_000;

/// Lý do thay đổi tồn (trùng danh sách lý do của Haravan + kiểm kê, đồng bộ).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum StockReason {
    /// Nhập hàng mới.
    Newproduct,
    /// Hàng khách trả lại.
    Returned,
    /// Sản xuất / làm thêm.
    Productionofgoods,
    /// Hàng hỏng.
    Damaged,
    /// Hao hụt.
    Shrinkage,
    /// Khuyến mãi / tặng.
    Promotion,
    /// Kiểm kê (đặt lại số thực tế).
    Count,
    /// Đồng bộ từ Haravan (chỉ hệ thống ghi).
    Sync,
}

impl StockReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Newproduct => "newproduct",
            Self::Returned => "returned",
            Self::Productionofgoods => "productionofgoods",
            Self::Damaged => "damaged",
            Self::Shrinkage => "shrinkage",
            Self::Promotion => "promotion",
            Self::Count => "count",
            Self::Sync => "sync",
        }
    }

    pub fn from_db(s: &str) -> Self {
        match s {
            "newproduct" => Self::Newproduct,
            "returned" => Self::Returned,
            "productionofgoods" => Self::Productionofgoods,
            "damaged" => Self::Damaged,
            "shrinkage" => Self::Shrinkage,
            "promotion" => Self::Promotion,
            "count" => Self::Count,
            _ => Self::Sync,
        }
    }

    /// Lý do gửi lên Haravan (Haravan không có "kiểm kê": tăng = nhập mới, giảm = hao hụt).
    pub(crate) fn haravan(self, delta: i64) -> &'static str {
        match self {
            Self::Count | Self::Sync => {
                if delta > 0 {
                    "newproduct"
                } else {
                    "shrinkage"
                }
            }
            other => other.as_str(),
        }
    }
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct BranchRef {
    pub id: BranchId,
    pub name: String,
    /// Kho Haravan đã gắn (tồn ở chi nhánh này đồng bộ với Haravan).
    pub haravan_location: Option<String>,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct LevelView {
    pub branch_id: BranchId,
    /// Tồn thực tế.
    pub on_hand: i32,
    /// Đang giữ cho đơn.
    pub committed: i32,
    /// Đang về.
    pub incoming: i32,
    /// Có thể bán = tồn thực tế − đang giữ.
    pub available: i32,
    pub reorder_point: Option<i32>,
    /// Có thể bán ≤ ngưỡng (theo dõi tồn mới tính).
    pub low: bool,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct StockRow {
    pub variant_id: VariantId,
    pub product_id: ProductId,
    pub product_name: String,
    /// Rỗng = phiên bản duy nhất.
    pub variant_name: String,
    pub sku: Option<String>,
    pub unit: String,
    pub price: i64,
    /// `false` = không theo dõi tồn (bán không giới hạn).
    pub tracked: bool,
    /// Đồng bộ từ Haravan.
    pub haravan: bool,
    /// Theo thứ tự `StockPage.branches`.
    pub levels: Vec<LevelView>,
}

#[derive(Serialize, ToSchema)]
pub struct StockPage {
    /// Chi nhánh đang xem (đang mở, trong phạm vi người xem).
    pub branches: Vec<BranchRef>,
    pub rows: Vec<StockRow>,
    pub total: i64,
    pub page: i64,
    pub page_size: i64,
    /// Doanh nghiệp đã kết nối Haravan.
    pub haravan_connected: bool,
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct StockQuery {
    /// Chỉ 1 chi nhánh; bỏ trống = mọi chi nhánh được giao.
    pub branch_id: Option<BranchId>,
    /// Tên sản phẩm / phiên bản / mã SKU (không cần dấu).
    pub q: Option<String>,
    /// `all` (mặc định) / `low` (sắp hết) / `out` (hết hàng) / `untracked` (không theo dõi tồn).
    pub filter: Option<String>,
    /// Từ 1.
    pub page: Option<i64>,
}

/// Chi nhánh đang mở trong phạm vi người xem (lọc thêm 1 chi nhánh nếu có).
pub(crate) async fn visible_branches(
    conn: &mut PgConnection,
    ctx: &ChainCtx,
    only: Option<BranchId>,
) -> ApiResult<Vec<BranchRef>> {
    if let Some(b) = only {
        ctx.require_branch(b)?;
    }
    let rows: Vec<(BranchId, String, Option<String>)> = sqlx::query_as(
        "SELECT b.id, b.name, l.name FROM branches b
         LEFT JOIN haravan_locations l ON l.chain_id = b.chain_id AND l.branch_id = b.id
         WHERE b.chain_id = $1 AND b.status = 'open' AND ($2::uuid IS NULL OR b.id = $2)
         ORDER BY b.created_at",
    )
    .bind(ctx.chain_id)
    .bind(only)
    .fetch_all(conn)
    .await?;
    let out: Vec<BranchRef> = rows
        .into_iter()
        .filter(|(id, _, _)| ctx.has_branch(*id))
        .map(|(id, name, loc)| BranchRef {
            id,
            name,
            haravan_location: loc,
        })
        .collect();
    if only.is_some() && out.is_empty() {
        return Err(ApiError::not_found());
    }
    Ok(out)
}

/// Phiên bản đang bán khớp bộ lọc: $1 chuỗi, $2 chi nhánh, $3 từ khoá, $4 bộ lọc.
macro_rules! stock_from {
    () => {
        "FROM product_variants v
        JOIN products p ON p.chain_id = v.chain_id AND p.id = v.product_id
        LEFT JOIN stock_items si ON si.variant_id = v.id
        WHERE v.chain_id = $1 AND v.status = 'active' AND p.status = 'active'
          AND ($3 = '' OR strpos(kn_normalize(p.name || ' ' || v.name), kn_normalize($3)) > 0
               OR strpos(lower(coalesce(v.sku, '')), lower($3)) > 0)
          AND CASE $4
            WHEN 'untracked' THEN NOT coalesce(si.tracked, true)
            WHEN 'out' THEN coalesce(si.tracked, true) AND EXISTS (
                SELECT 1 FROM unnest($2::uuid[]) b(id)
                LEFT JOIN stock_levels l ON l.variant_id = v.id AND l.branch_id = b.id
                WHERE coalesce(l.on_hand - l.committed, 0) <= 0)
            WHEN 'low' THEN coalesce(si.tracked, true) AND EXISTS (
                SELECT 1 FROM stock_levels l WHERE l.variant_id = v.id AND l.branch_id = ANY($2)
                  AND l.reorder_point IS NOT NULL AND l.on_hand - l.committed <= l.reorder_point)
            ELSE true END"
    };
}

#[derive(sqlx::FromRow)]
struct VariantRow {
    variant_id: VariantId,
    product_id: ProductId,
    product_name: String,
    variant_name: String,
    sku: Option<String>,
    unit: String,
    price: i64,
    tracked: bool,
    haravan: bool,
}

#[derive(sqlx::FromRow)]
struct LevelRow {
    variant_id: VariantId,
    branch_id: BranchId,
    on_hand: i32,
    committed: i32,
    incoming: i32,
    reorder_point: Option<i32>,
}

fn level_view(branch_id: BranchId, l: Option<&LevelRow>, tracked: bool) -> LevelView {
    let (on_hand, committed, incoming, reorder_point) = l
        .map(|l| (l.on_hand, l.committed, l.incoming, l.reorder_point))
        .unwrap_or((0, 0, 0, None));
    let available = on_hand.saturating_sub(committed);
    LevelView {
        branch_id,
        on_hand,
        committed,
        incoming,
        available,
        reorder_point,
        low: tracked && reorder_point.is_some_and(|p| available <= p),
    }
}

/// Tồn kho các phiên bản đang bán × chi nhánh được giao, theo tên sản phẩm, 50 / trang.
#[utoipa::path(get, path = "/api/chains/{chain_id}/inventory", operation_id = "inventory_list", tag = "inventory",
    params(("chain_id" = ChainId, Path), StockQuery),
    responses((status = 200, body = StockPage), (status = 400, body = ErrorBody), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn list(
    State(inv): State<Inventory>,
    ctx: ChainCtx,
    query: Result<Query<StockQuery>, QueryRejection>,
) -> ApiResult<Json<StockPage>> {
    can_read(&ctx)?;
    let Query(q) =
        query.map_err(|_| ApiError::bad_request("invalid_query", "Tham số không hợp lệ."))?;
    let search = validate::text(q.q.as_deref().unwrap_or_default(), "Từ khoá", 100, false)?;
    let filter = q.filter.as_deref().unwrap_or("all");
    if !matches!(filter, "all" | "low" | "out" | "untracked") {
        return Err(ApiError::bad_request(
            "invalid_query",
            "Bộ lọc không hợp lệ.",
        ));
    }
    let page = q.page.unwrap_or(1).clamp(1, 10_000);
    let mut conn = inv.db().acquire().await?;
    let branches = visible_branches(&mut conn, &ctx, q.branch_id).await?;
    let branch_ids: Vec<BranchId> = branches.iter().map(|b| b.id).collect();

    let total: i64 = sqlx::query_scalar(concat!("SELECT count(*) ", stock_from!()))
        .bind(ctx.chain_id)
        .bind(&branch_ids)
        .bind(&search)
        .bind(filter)
        .fetch_one(&mut *conn)
        .await?;
    let variants: Vec<VariantRow> = sqlx::query_as(concat!(
        "SELECT v.id AS variant_id, p.id AS product_id, p.name AS product_name, v.name AS variant_name,
            v.sku, p.unit, v.price, coalesce(si.tracked, true) AS tracked,
            EXISTS (SELECT 1 FROM haravan_variants h WHERE h.chain_id = v.chain_id AND h.variant_id = v.id) AS haravan
         ",
        stock_from!(),
        " ORDER BY lower(p.name), p.id, v.position, v.id LIMIT $5 OFFSET $6"
    ))
    .bind(ctx.chain_id)
    .bind(&branch_ids)
    .bind(&search)
    .bind(filter)
    .bind(PAGE_SIZE)
    .bind((page - 1) * PAGE_SIZE)
    .fetch_all(&mut *conn)
    .await?;

    let ids: Vec<VariantId> = variants.iter().map(|v| v.variant_id).collect();
    let levels: Vec<LevelRow> = sqlx::query_as(
        "SELECT variant_id, branch_id, on_hand, committed, incoming, reorder_point FROM stock_levels
         WHERE chain_id = $1 AND variant_id = ANY($2) AND branch_id = ANY($3)",
    )
    .bind(ctx.chain_id)
    .bind(&ids)
    .bind(&branch_ids)
    .fetch_all(&mut *conn)
    .await?;
    let levels: HashMap<(VariantId, BranchId), LevelRow> = levels
        .into_iter()
        .map(|l| ((l.variant_id, l.branch_id), l))
        .collect();
    let haravan_connected: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM haravan_shops WHERE chain_id = $1)")
            .bind(ctx.chain_id)
            .fetch_one(&mut *conn)
            .await?;

    let rows = variants
        .into_iter()
        .map(|v| StockRow {
            levels: branch_ids
                .iter()
                .map(|b| level_view(*b, levels.get(&(v.variant_id, *b)), v.tracked))
                .collect(),
            variant_id: v.variant_id,
            product_id: v.product_id,
            product_name: v.product_name,
            variant_name: v.variant_name,
            sku: v.sku,
            unit: v.unit,
            price: v.price,
            tracked: v.tracked,
            haravan: v.haravan,
        })
        .collect();
    Ok(Json(StockPage {
        branches,
        rows,
        total,
        page,
        page_size: PAGE_SIZE,
        haravan_connected,
    }))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum AdjustMode {
    /// Đặt tồn thực tế = `quantity` (kiểm kê).
    Set,
    /// Cộng `quantity` (âm = trừ) vào tồn thực tế.
    Delta,
}

#[derive(Deserialize, ToSchema)]
pub struct AdjustInput {
    /// Web sinh mỗi lần mở hộp điều chỉnh: gửi lại → không điều chỉnh 2 lần.
    pub request_id: Uuid,
    pub variant_id: VariantId,
    pub branch_id: BranchId,
    pub mode: AdjustMode,
    pub quantity: i64,
    pub reason: StockReason,
    #[serde(default)]
    pub note: String,
}

#[derive(Serialize, ToSchema)]
pub struct AdjustResult {
    pub level: LevelView,
    /// Số đã cộng / trừ vào tồn thực tế.
    pub delta: i64,
    /// Đã ghi lên Haravan.
    pub haravan: bool,
}

struct Target {
    product_id: i64,
    variant_id: i64,
    location_id: i64,
}

async fn level_of(
    conn: &mut PgConnection,
    chain_id: ChainId,
    variant: VariantId,
    branch: BranchId,
) -> sqlx::Result<LevelView> {
    let l: Option<LevelRow> = sqlx::query_as(
        "SELECT variant_id, branch_id, on_hand, committed, incoming, reorder_point FROM stock_levels
         WHERE chain_id = $1 AND variant_id = $2 AND branch_id = $3",
    )
    .bind(chain_id)
    .bind(variant)
    .bind(branch)
    .fetch_optional(conn)
    .await?;
    Ok(level_view(branch, l.as_ref(), true))
}

fn pending_error() -> ApiError {
    ApiError::conflict(
        "adjust_pending",
        "Lần điều chỉnh này đang gửi lên Haravan hoặc chưa rõ kết quả. Tải lại trang để xem tồn kho mới nhất.",
    )
}

/// Điều chỉnh tồn thực tế 1 phiên bản ở 1 chi nhánh. Chi nhánh đã gắn kho Haravan + phiên bản đồng bộ từ
/// Haravan → ghi lên Haravan trước (đọc lại tồn trên Haravan, gửi chênh lệch), Haravan nhận mới ghi ở mình.
#[utoipa::path(post, path = "/api/chains/{chain_id}/inventory/adjust", operation_id = "inventory_adjust", tag = "inventory",
    params(("chain_id" = ChainId, Path)), request_body = AdjustInput,
    responses((status = 200, body = AdjustResult),
              (status = 400, description = "`invalid_input` / `haravan_rejected`", body = ErrorBody),
              (status = 403, description = "`forbidden` / `forbidden_branch`", body = ErrorBody),
              (status = 404, body = ErrorBody),
              (status = 409, description = "`not_tracked` / `adjust_pending` / `adjust_failed` / `haravan_token_invalid`", body = ErrorBody),
              (status = 423, body = ErrorBody),
              (status = 502, description = "`haravan_unreachable`", body = ErrorBody)))]
pub async fn adjust(
    State(inv): State<Inventory>,
    ctx: ChainCtx,
    Json(input): Json<AdjustInput>,
) -> ApiResult<Json<AdjustResult>> {
    can_write(&ctx)?;
    ctx.require_branch(input.branch_id)?;
    let invalid = |m: &str| ApiError::bad_request("invalid_input", m.to_owned());
    if input.reason == StockReason::Sync {
        return Err(invalid("Lý do không hợp lệ."));
    }
    match input.mode {
        AdjustMode::Set if !(0..=MAX_QTY).contains(&input.quantity) => {
            return Err(invalid("Số lượng phải từ 0 trở lên."));
        }
        AdjustMode::Delta if input.quantity == 0 || input.quantity.abs() > MAX_QTY => {
            return Err(invalid("Số lượng cộng / trừ phải khác 0."));
        }
        _ => {}
    }
    let note = validate::text(&input.note, "Ghi chú", 300, false)?;
    let mut conn = inv.db().acquire().await?;

    // Đã gửi trước đó (bấm 2 lần / mạng gửi lại).
    let done: Option<(String, i32, String)> = sqlx::query_as(
        "SELECT status, delta, source FROM stock_moves WHERE chain_id = $1 AND request_id = $2",
    )
    .bind(ctx.chain_id)
    .bind(input.request_id)
    .fetch_optional(&mut *conn)
    .await?;
    if let Some((status, delta, source)) = done {
        return match status.as_str() {
            "done" => Ok(Json(AdjustResult {
                level: level_of(&mut conn, ctx.chain_id, input.variant_id, input.branch_id).await?,
                delta: delta.into(),
                haravan: source == "haravan",
            })),
            "failed" => Err(ApiError::conflict(
                "adjust_failed",
                "Lần điều chỉnh này đã bị Haravan từ chối. Mở lại hộp điều chỉnh để thử lại.",
            )),
            _ => Err(pending_error()),
        };
    }

    // Phiên bản thuộc doanh nghiệp, đang bán, có theo dõi tồn; chi nhánh đang mở.
    let variant: Option<(bool, Option<i64>, Option<i64>)> = sqlx::query_as(
        "SELECT coalesce(si.tracked, true), h.haravan_variant_id, h.haravan_product_id
         FROM product_variants v
         LEFT JOIN stock_items si ON si.variant_id = v.id
         LEFT JOIN haravan_variants h ON h.chain_id = v.chain_id AND h.variant_id = v.id
         WHERE v.chain_id = $1 AND v.id = $2",
    )
    .bind(ctx.chain_id)
    .bind(input.variant_id)
    .fetch_optional(&mut *conn)
    .await?;
    let (tracked, hv, hp) = variant.ok_or_else(ApiError::not_found)?;
    let branch: Option<Option<i64>> = sqlx::query_scalar(
        "SELECT (SELECT l.haravan_location_id FROM haravan_locations l
                 JOIN haravan_shops s ON s.chain_id = l.chain_id
                 WHERE l.chain_id = b.chain_id AND l.branch_id = b.id)
         FROM branches b WHERE b.chain_id = $1 AND b.id = $2 AND b.status = 'open'",
    )
    .bind(ctx.chain_id)
    .bind(input.branch_id)
    .fetch_optional(&mut *conn)
    .await?;
    let location = branch.ok_or_else(ApiError::not_found)?;
    if !tracked {
        return Err(ApiError::conflict(
            "not_tracked",
            "Phiên bản này không theo dõi tồn kho. Bật \"Theo dõi tồn kho\" trước khi điều chỉnh.",
        ));
    }
    drop(conn);

    let target = match (hv, hp, location) {
        (Some(variant_id), Some(product_id), Some(location_id)) => Some(Target {
            product_id,
            variant_id,
            location_id,
        }),
        _ => None,
    };
    match target {
        None => adjust_local(&inv, &ctx, &input, &note).await.map(Json),
        Some(t) => adjust_haravan(&inv, &ctx, &input, &note, &t)
            .await
            .map(Json),
    }
}

/// Tồn chỉ ở Crewmate: khoá dòng tồn, tính, ghi lịch sử trong 1 transaction.
async fn adjust_local(
    inv: &Inventory,
    ctx: &ChainCtx,
    input: &AdjustInput,
    note: &str,
) -> ApiResult<AdjustResult> {
    let mut tx = inv.db().begin().await?;
    sqlx::query(
        "INSERT INTO stock_levels (chain_id, variant_id, branch_id) VALUES ($1, $2, $3) ON CONFLICT DO NOTHING",
    )
    .bind(ctx.chain_id)
    .bind(input.variant_id)
    .bind(input.branch_id)
    .execute(&mut *tx)
    .await?;
    let on_hand: i32 = sqlx::query_scalar(
        "SELECT on_hand FROM stock_levels WHERE chain_id = $1 AND variant_id = $2 AND branch_id = $3 FOR UPDATE",
    )
    .bind(ctx.chain_id)
    .bind(input.variant_id)
    .bind(input.branch_id)
    .fetch_one(&mut *tx)
    .await?;
    let old = i64::from(on_hand);
    let new = match input.mode {
        AdjustMode::Set => input.quantity,
        AdjustMode::Delta => old + input.quantity,
    };
    if new < 0 {
        return Err(ApiError::bad_request(
            "invalid_input",
            format!("Tồn hiện có {old}, không trừ được {}.", -input.quantity),
        ));
    }
    if new > MAX_QTY {
        return Err(ApiError::bad_request("invalid_input", "Số lượng quá lớn."));
    }
    let delta = new - old;
    sqlx::query(
        "UPDATE stock_levels SET on_hand = $4, updated_at = now() WHERE chain_id = $1 AND variant_id = $2 AND branch_id = $3",
    )
    .bind(ctx.chain_id)
    .bind(input.variant_id)
    .bind(input.branch_id)
    .bind(new as i32)
    .execute(&mut *tx)
    .await?;
    let inserted = insert_move(
        &mut tx,
        NewMove {
            chain_id: ctx.chain_id,
            variant_id: input.variant_id,
            branch_id: input.branch_id,
            delta,
            on_hand_after: Some(new),
            reason: input.reason,
            note,
            member_id: Some(ctx.member_id),
            source: "app",
            status: "done",
            request_id: Some(input.request_id),
        },
    )
    .await?;
    if !inserted {
        // Cùng request_id vừa được ghi bởi lần gửi song song: bỏ lần này.
        return Err(pending_error());
    }
    let level = level_of(&mut tx, ctx.chain_id, input.variant_id, input.branch_id).await?;
    tx.commit().await?;
    Ok(AdjustResult {
        level,
        delta,
        haravan: false,
    })
}

pub(crate) struct NewMove<'a> {
    pub chain_id: ChainId,
    pub variant_id: VariantId,
    pub branch_id: BranchId,
    pub delta: i64,
    pub on_hand_after: Option<i64>,
    pub reason: StockReason,
    pub note: &'a str,
    pub member_id: Option<MemberId>,
    pub source: &'static str,
    pub status: &'static str,
    pub request_id: Option<Uuid>,
}

/// Ghi 1 dòng lịch sử; `false` khi `request_id` đã có.
pub(crate) async fn insert_move(conn: &mut PgConnection, m: NewMove<'_>) -> sqlx::Result<bool> {
    let r = sqlx::query(
        "INSERT INTO stock_moves (id, chain_id, variant_id, branch_id, delta, on_hand_after, reason, note,
            member_id, source, status, request_id)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)
         ON CONFLICT (chain_id, request_id) DO NOTHING",
    )
    .bind(Uuid::now_v7())
    .bind(m.chain_id)
    .bind(m.variant_id)
    .bind(m.branch_id)
    .bind(m.delta.clamp(i32::MIN.into(), i32::MAX.into()) as i32)
    .bind(m.on_hand_after.map(|v| v.clamp(i32::MIN.into(), i32::MAX.into()) as i32))
    .bind(m.reason.as_str())
    .bind(m.note)
    .bind(m.member_id)
    .bind(m.source)
    .bind(m.status)
    .bind(m.request_id)
    .execute(conn)
    .await?;
    Ok(r.rows_affected() == 1)
}

fn haravan_error(e: &HaravanError) -> ApiError {
    match e {
        HaravanError::Auth(_) => ApiError::conflict(
            "haravan_token_invalid",
            "Haravan từ chối token. Kiểm tra private app còn hoạt động và có quyền đọc / ghi tồn kho (com.write_inventories).",
        ),
        HaravanError::Status { status, message } if status.is_client_error() => {
            ApiError::bad_request(
                "haravan_rejected",
                format!("Haravan không nhận điều chỉnh: {message}"),
            )
        }
        other => {
            tracing::warn!("gọi Haravan lỗi: {other}");
            ApiError::new(
                StatusCode::BAD_GATEWAY,
                "haravan_unreachable",
                "Chưa liên lạc được với Haravan. Thử lại sau ít phút.",
            )
        }
    }
}

/// Ghi lên Haravan trước. Thứ tự để không điều chỉnh 2 lần: ghi `pending` (giữ `request_id`) → đọc tồn trên
/// Haravan → gửi chênh lệch (`adjust`) → đọc lại, ghi tồn + `done`. Lỗi giữa chừng không rõ Haravan đã
/// nhận chưa → để `pending` (lần đồng bộ sau sẽ đưa tồn về đúng số của Haravan), không gửi lại tự động.
async fn adjust_haravan(
    inv: &Inventory,
    ctx: &ChainCtx,
    input: &AdjustInput,
    note: &str,
    t: &Target,
) -> ApiResult<AdjustResult> {
    let token = haravan::token_of(inv, ctx.chain_id)
        .await?
        .ok_or_else(ApiError::not_found)?;
    let api = inv.haravan().with_token(token.expose());

    let mut conn = inv.db().acquire().await?;
    let inserted = insert_move(
        &mut conn,
        NewMove {
            chain_id: ctx.chain_id,
            variant_id: input.variant_id,
            branch_id: input.branch_id,
            delta: 0,
            on_hand_after: None,
            reason: input.reason,
            note,
            member_id: Some(ctx.member_id),
            source: "haravan",
            status: "pending",
            request_id: Some(input.request_id),
        },
    )
    .await?;
    if !inserted {
        return Err(pending_error());
    }
    let finish = |status: &'static str, delta: i64, after: Option<i64>| {
        let db = inv.db().clone();
        let chain_id = ctx.chain_id;
        let rid = input.request_id;
        async move {
            sqlx::query(
                "UPDATE stock_moves SET status = $3, delta = $4, on_hand_after = $5
                 WHERE chain_id = $1 AND request_id = $2",
            )
            .bind(chain_id)
            .bind(rid)
            .bind(status)
            .bind(delta.clamp(i32::MIN.into(), i32::MAX.into()) as i32)
            .bind(after.map(|v| v.clamp(i32::MIN.into(), i32::MAX.into()) as i32))
            .execute(&db)
            .await
        }
    };

    // Số trên Haravan lúc này (chưa gửi gì: lỗi ở đây → `failed`, gửi lại an toàn).
    let live = match haravan::live_level(&api, t.location_id, t.variant_id).await {
        Ok(l) => l,
        Err(e) => {
            finish("failed", 0, None).await?;
            return Err(haravan_error(&e));
        }
    };
    let delta = match input.mode {
        AdjustMode::Set => input.quantity - live.on_hand,
        AdjustMode::Delta => input.quantity,
    };
    if delta == 0 {
        haravan::write_level(
            &mut conn,
            ctx.chain_id,
            input.variant_id,
            input.branch_id,
            &live,
        )
        .await?;
        finish("done", 0, Some(live.on_hand)).await?;
        return Ok(AdjustResult {
            level: level_of(&mut conn, ctx.chain_id, input.variant_id, input.branch_id).await?,
            delta: 0,
            haravan: true,
        });
    }
    let reason = input.reason.haravan(delta);
    let note_out = if note.is_empty() {
        "Điều chỉnh từ Crewmate".to_owned()
    } else {
        format!("Crewmate: {note}")
    };
    match api
        .adjust(
            t.location_id,
            reason,
            &note_out,
            t.product_id,
            t.variant_id,
            delta,
        )
        .await
    {
        Ok(_) => {}
        // Haravan trả lời rõ là không nhận → `failed`.
        Err(e @ (HaravanError::Auth(_) | HaravanError::Status { .. })) => {
            finish("failed", delta, None).await?;
            return Err(haravan_error(&e));
        }
        // Mạng lỗi / hết giờ: không biết Haravan đã nhận chưa → giữ `pending`.
        Err(e) => {
            tracing::warn!("ghi tồn lên Haravan không rõ kết quả: {e}");
            return Err(pending_error());
        }
    }
    // Đọc lại số Haravan sau khi nhận; không đọc được thì tự cộng.
    let after = match haravan::live_level(&api, t.location_id, t.variant_id).await {
        Ok(l) => l,
        Err(_) => haravan::LiveLevel {
            on_hand: live.on_hand + delta,
            ..live
        },
    };
    haravan::write_level(
        &mut conn,
        ctx.chain_id,
        input.variant_id,
        input.branch_id,
        &after,
    )
    .await?;
    finish("done", delta, Some(after.on_hand)).await?;
    Ok(AdjustResult {
        level: level_of(&mut conn, ctx.chain_id, input.variant_id, input.branch_id).await?,
        delta,
        haravan: true,
    })
}

#[derive(Serialize, ToSchema)]
pub struct MoveView {
    pub id: Uuid,
    pub created_at: DateTime<Utc>,
    pub variant_id: VariantId,
    pub product_name: String,
    pub variant_name: String,
    pub sku: Option<String>,
    pub branch_id: BranchId,
    pub branch_name: String,
    pub delta: i32,
    pub on_hand_after: Option<i32>,
    pub reason: StockReason,
    pub note: String,
    /// Người / agent điều chỉnh; `None` = đồng bộ từ Haravan.
    pub member_name: Option<String>,
    /// `app` / `haravan`.
    pub source: String,
    /// `done` / `pending` (đang / chưa rõ đã ghi lên Haravan) / `failed` (Haravan từ chối).
    pub status: String,
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct MovesQuery {
    pub variant_id: Option<VariantId>,
    pub branch_id: Option<BranchId>,
}

/// 200 dòng lịch sử nhập / xuất gần nhất ở các chi nhánh được giao.
#[utoipa::path(get, path = "/api/chains/{chain_id}/inventory/moves", operation_id = "inventory_moves", tag = "inventory",
    params(("chain_id" = ChainId, Path), MovesQuery),
    responses((status = 200, body = Vec<MoveView>), (status = 400, body = ErrorBody), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn moves(
    State(inv): State<Inventory>,
    ctx: ChainCtx,
    query: Result<Query<MovesQuery>, QueryRejection>,
) -> ApiResult<Json<Vec<MoveView>>> {
    can_read(&ctx)?;
    let Query(q) =
        query.map_err(|_| ApiError::bad_request("invalid_query", "Tham số không hợp lệ."))?;
    let mut conn = inv.db().acquire().await?;
    let branch_ids: Vec<BranchId> = if let Some(b) = q.branch_id {
        ctx.require_branch(b)?;
        vec![b]
    } else if ctx.is_owner || ctx.all_branches {
        sqlx::query_scalar("SELECT id FROM branches WHERE chain_id = $1")
            .bind(ctx.chain_id)
            .fetch_all(&mut *conn)
            .await?
    } else {
        ctx.branch_ids.clone()
    };
    #[derive(sqlx::FromRow)]
    struct Row {
        id: Uuid,
        created_at: DateTime<Utc>,
        variant_id: VariantId,
        product_name: String,
        variant_name: String,
        sku: Option<String>,
        branch_id: BranchId,
        branch_name: String,
        delta: i32,
        on_hand_after: Option<i32>,
        reason: String,
        note: String,
        member_name: Option<String>,
        source: String,
        status: String,
    }
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT m.id, m.created_at, m.variant_id, p.name AS product_name, v.name AS variant_name, v.sku,
            m.branch_id, b.name AS branch_name, m.delta, m.on_hand_after, m.reason, m.note,
            mb.display_name AS member_name, m.source, m.status
         FROM stock_moves m
         JOIN product_variants v ON v.chain_id = m.chain_id AND v.id = m.variant_id
         JOIN products p ON p.chain_id = v.chain_id AND p.id = v.product_id
         JOIN branches b ON b.chain_id = m.chain_id AND b.id = m.branch_id
         LEFT JOIN members mb ON mb.chain_id = m.chain_id AND mb.id = m.member_id
         WHERE m.chain_id = $1 AND m.branch_id = ANY($2) AND ($3::uuid IS NULL OR m.variant_id = $3)
         ORDER BY m.created_at DESC, m.id DESC LIMIT 200",
    )
    .bind(ctx.chain_id)
    .bind(&branch_ids)
    .bind(q.variant_id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(Json(
        rows.into_iter()
            .map(|r| MoveView {
                id: r.id,
                created_at: r.created_at,
                variant_id: r.variant_id,
                product_name: r.product_name,
                variant_name: r.variant_name,
                sku: r.sku,
                branch_id: r.branch_id,
                branch_name: r.branch_name,
                delta: r.delta,
                on_hand_after: r.on_hand_after,
                reason: StockReason::from_db(&r.reason),
                note: r.note,
                member_name: r.member_name,
                source: r.source,
                status: r.status,
            })
            .collect(),
    ))
}

#[derive(Deserialize, ToSchema)]
pub struct ReorderInput {
    pub branch_id: BranchId,
    /// Có thể bán ≤ số này → "sắp hết". `null` = không cảnh báo.
    pub reorder_point: Option<i32>,
}

#[derive(Deserialize, ToSchema)]
pub struct StockSettingsInput {
    pub variant_id: VariantId,
    /// Theo dõi tồn kho (phiên bản đồng bộ từ Haravan: do Haravan quyết định → 409).
    pub tracked: Option<bool>,
    /// Ngưỡng báo sắp hết ở 1 chi nhánh.
    pub reorder: Option<ReorderInput>,
}

/// Bật / tắt theo dõi tồn, đặt ngưỡng báo sắp hết.
#[utoipa::path(put, path = "/api/chains/{chain_id}/inventory/settings", operation_id = "inventory_settings", tag = "inventory",
    params(("chain_id" = ChainId, Path)), request_body = StockSettingsInput,
    responses((status = 204), (status = 400, body = ErrorBody), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody),
              (status = 409, description = "`managed_externally`", body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn update_settings(
    State(inv): State<Inventory>,
    ctx: ChainCtx,
    Json(input): Json<StockSettingsInput>,
) -> ApiResult<StatusCode> {
    can_write(&ctx)?;
    let mut tx = inv.db().begin().await?;
    let linked: Option<bool> = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM haravan_variants h WHERE h.chain_id = v.chain_id AND h.variant_id = v.id)
         FROM product_variants v WHERE v.chain_id = $1 AND v.id = $2",
    )
    .bind(ctx.chain_id)
    .bind(input.variant_id)
    .fetch_optional(&mut *tx)
    .await?;
    let linked = linked.ok_or_else(ApiError::not_found)?;
    if let Some(tracked) = input.tracked {
        if linked {
            return Err(ApiError::conflict(
                "managed_externally",
                "Phiên bản đồng bộ từ Haravan: bật / tắt quản lý tồn kho trên Haravan.",
            ));
        }
        sqlx::query(
            "INSERT INTO stock_items (chain_id, variant_id, tracked) VALUES ($1, $2, $3)
             ON CONFLICT (variant_id) DO UPDATE SET tracked = EXCLUDED.tracked, updated_at = now()",
        )
        .bind(ctx.chain_id)
        .bind(input.variant_id)
        .bind(tracked)
        .execute(&mut *tx)
        .await?;
    }
    if let Some(r) = input.reorder {
        ctx.require_branch(r.branch_id)?;
        if r.reorder_point.is_some_and(|p| p < 0) {
            return Err(ApiError::bad_request(
                "invalid_input",
                "Ngưỡng sắp hết phải từ 0 trở lên.",
            ));
        }
        let open: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM branches WHERE chain_id = $1 AND id = $2)",
        )
        .bind(ctx.chain_id)
        .bind(r.branch_id)
        .fetch_one(&mut *tx)
        .await?;
        if !open {
            return Err(ApiError::not_found());
        }
        sqlx::query(
            "INSERT INTO stock_levels (chain_id, variant_id, branch_id, reorder_point) VALUES ($1, $2, $3, $4)
             ON CONFLICT (variant_id, branch_id) DO UPDATE SET reorder_point = EXCLUDED.reorder_point, updated_at = now()",
        )
        .bind(ctx.chain_id)
        .bind(input.variant_id)
        .bind(r.branch_id)
        .bind(r.reorder_point)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
