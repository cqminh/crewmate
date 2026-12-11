//! Đồng bộ Haravan → Crewmate (chiều về), theo lịch **từng doanh nghiệp** (như flowerstore, chốt 07/12/2026):
//! `haravan_shops.next_sync_at`; mỗi máy chủ 30 giây nhận doanh nghiệp tới hạn (`FOR UPDATE SKIP LOCKED`,
//! giữ chỗ 30 phút, ≤ 4 doanh nghiệp song song); xong → +10 phút ±10%; lỗi → ×2 tối đa 6 giờ; token hỏng → 6 giờ.
//!
//! Các bước: kho Haravan → sản phẩm (lật `page=`, 50 / trang, bỏ trùng; trang đầy mà toàn sản phẩm đã đọc → lỗi)
//! → sản phẩm đã liên kết mà không thấy trong danh sách: hỏi lại từng cái, **chỉ ẩn khi Haravan xác nhận đã xoá**
//! → tồn kho của các kho Haravan đã gắn chi nhánh.
//!
//! Quy tắc sản phẩm (flowerstore): Haravan là nguồn chuẩn — tên, giá, mã SKU, đang bán (`published_at`), theo dõi
//! tồn (`inventory_management`) do Haravan quyết; nhóm + mô tả chỉ lấy lúc tạo. Mỗi biến thể Haravan = 1 phiên bản.
//! Sản phẩm tự nhập trùng SKU → nối vào; SKU trùng phiên bản khác → bỏ trống SKU. Giá lẻ → làm tròn đồng.

use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

use crewmate_commerce::{ProductId, VariantId};
use crewmate_kernel::{
    crypto,
    ids::{BranchId, ChainId},
};
use serde_json::Value;
use sqlx::PgConnection;

use super::{
    LiveLevel,
    client::{HaravanApi, HaravanError, PAGE_SIZE, id_of, qty, text},
    write_level,
};
use crate::{
    Inventory,
    stock::{NewMove, StockReason, insert_move},
};

const TICK: Duration = Duration::from_secs(30);
const MAX_PARALLEL: i64 = 4;
const MAX_PAGES: usize = 2_000;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SyncReport {
    /// Số sản phẩm đọc được từ Haravan.
    pub products: usize,
    /// Số sản phẩm bị ẩn vì Haravan xác nhận đã xoá.
    pub hidden: usize,
    /// Số dòng tồn kho đã ghi.
    pub levels: usize,
}

#[derive(Debug)]
pub enum SyncError {
    /// Doanh nghiệp đang được đồng bộ ở chỗ khác / chưa kết nối.
    Busy,
    Haravan(HaravanError),
    Other(anyhow::Error),
}

impl std::fmt::Display for SyncError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Busy => f.write_str("đang đồng bộ"),
            Self::Haravan(e) => e.fmt(f),
            Self::Other(e) => e.fmt(f),
        }
    }
}

impl From<HaravanError> for SyncError {
    fn from(e: HaravanError) -> Self {
        Self::Haravan(e)
    }
}

impl From<sqlx::Error> for SyncError {
    fn from(e: sqlx::Error) -> Self {
        Self::Other(e.into())
    }
}

impl From<crewmate_kernel::ApiError> for SyncError {
    fn from(e: crewmate_kernel::ApiError) -> Self {
        Self::Other(anyhow::anyhow!("{e}"))
    }
}

/// Lời báo lỗi lưu ở `sync_error` (chủ doanh nghiệp đọc).
fn error_text(e: &SyncError) -> String {
    match e {
        SyncError::Haravan(HaravanError::Auth(_)) => {
            "Haravan từ chối token (bị thu hồi hoặc thiếu quyền). Chủ doanh nghiệp dán lại token mới.".into()
        }
        SyncError::Haravan(HaravanError::Status { message, .. }) => format!("Haravan báo lỗi: {message}"),
        SyncError::Haravan(HaravanError::Network(_)) => "Chưa liên lạc được với Haravan, sẽ thử lại.".into(),
        _ => "Lỗi khi đồng bộ, sẽ thử lại.".into(),
    }
}

/// Chạy nền 1 lần đồng bộ cho 1 doanh nghiệp (sau khi kết nối / bấm "Đồng bộ ngay").
pub(crate) fn spawn_one(inv: Inventory, chain_id: ChainId) {
    if !inv.background() {
        return;
    }
    tokio::spawn(async move {
        match sync_chain(&inv, chain_id).await {
            Ok(_) | Err(SyncError::Busy) => {}
            Err(e) => tracing::warn!("đồng bộ Haravan {chain_id} lỗi: {e}"),
        }
    });
}

pub(crate) fn spawn_worker(inv: Inventory) {
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(TICK).await;
            let due: Vec<ChainId> = match sqlx::query_scalar(
                "SELECT chain_id FROM haravan_shops
                 WHERE next_sync_at <= now() AND (locked_until IS NULL OR locked_until < now())
                 ORDER BY next_sync_at LIMIT $1",
            )
            .bind(MAX_PARALLEL)
            .fetch_all(inv.db())
            .await
            {
                Ok(d) => d,
                Err(e) => {
                    tracing::warn!("đọc lịch đồng bộ Haravan lỗi: {e}");
                    continue;
                }
            };
            let tasks: Vec<_> = due
                .into_iter()
                .map(|chain_id| {
                    let inv = inv.clone();
                    tokio::spawn(async move {
                        match sync_chain(&inv, chain_id).await {
                            Ok(_) | Err(SyncError::Busy) => {}
                            Err(e) => tracing::warn!("đồng bộ Haravan {chain_id} lỗi: {e}"),
                        }
                    })
                })
                .collect();
            for t in tasks {
                let _ = t.await;
            }
        }
    });
}

/// Nhận việc: giữ chỗ 30 phút để máy chủ khác không chạy trùng.
async fn claim(inv: &Inventory, chain_id: ChainId) -> sqlx::Result<Option<String>> {
    let mut tx = inv.db().begin().await?;
    let row: Option<String> = sqlx::query_scalar(
        "SELECT token_enc FROM haravan_shops WHERE chain_id = $1
           AND (locked_until IS NULL OR locked_until < now())
         FOR UPDATE SKIP LOCKED",
    )
    .bind(chain_id)
    .fetch_optional(&mut *tx)
    .await?;
    if row.is_some() {
        sqlx::query("UPDATE haravan_shops SET locked_until = now() + interval '30 minutes' WHERE chain_id = $1")
            .bind(chain_id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(row)
}

/// ±10% để nhiều doanh nghiệp không dồn cùng 1 lúc.
fn jitter(secs: i64) -> i64 {
    let r = crypto::random_bytes::<2>();
    let unit = f64::from(u16::from_le_bytes(r)) / f64::from(u16::MAX); // 0..1
    (secs as f64 * (0.9 + 0.2 * unit)) as i64
}

/// Đồng bộ 1 doanh nghiệp ngay (nhận việc → chạy → hẹn lần sau). Đang chạy ở chỗ khác → `Busy`.
pub async fn sync_chain(inv: &Inventory, chain_id: ChainId) -> Result<SyncReport, SyncError> {
    let Some(sealed) = claim(inv, chain_id).await? else {
        return Err(SyncError::Busy);
    };
    let result = match inv.open_token(&sealed) {
        Ok(token) => run(inv, chain_id, &inv.haravan().with_token(token.expose())).await,
        Err(e) => Err(e.into()),
    };
    let db = inv.db();
    match &result {
        Ok(_) => {
            sqlx::query(
                "UPDATE haravan_shops SET synced_at = now(), sync_error = NULL, sync_failures = 0, locked_until = NULL,
                    next_sync_at = now() + make_interval(secs => $2)
                 WHERE chain_id = $1",
            )
            .bind(chain_id)
            .bind(jitter(600) as f64)
            .execute(db)
            .await?;
        }
        Err(e) => {
            let failures: i32 =
                sqlx::query_scalar("SELECT sync_failures FROM haravan_shops WHERE chain_id = $1")
                    .bind(chain_id)
                    .fetch_optional(db)
                    .await?
                    .unwrap_or(0);
            let wait = if matches!(e, SyncError::Haravan(HaravanError::Auth(_))) {
                6 * 3600
            } else {
                (600i64 << failures.clamp(0, 6)).min(6 * 3600)
            };
            sqlx::query(
                "UPDATE haravan_shops SET sync_error = $2, sync_failures = sync_failures + 1, locked_until = NULL,
                    next_sync_at = now() + make_interval(secs => $3)
                 WHERE chain_id = $1",
            )
            .bind(chain_id)
            .bind(error_text(e))
            .bind(jitter(wait) as f64)
            .execute(db)
            .await?;
        }
    }
    result
}

/// Ghi danh sách kho Haravan (giữ chi nhánh đã gắn; kho không còn → xoá).
pub(crate) async fn write_locations(
    conn: &mut PgConnection,
    chain_id: ChainId,
    locations: &[Value],
) -> sqlx::Result<()> {
    let mut ids = Vec::new();
    for l in locations {
        let Some(id) = id_of(&l["id"]) else { continue };
        ids.push(id);
        let name: String = {
            let n = text(&l["name"]);
            if n.is_empty() { format!("Kho {id}") } else { n }
        }
        .chars()
        .take(200)
        .collect();
        sqlx::query(
            "INSERT INTO haravan_locations (chain_id, haravan_location_id, name, is_primary) VALUES ($1, $2, $3, $4)
             ON CONFLICT (chain_id, haravan_location_id) DO UPDATE SET name = EXCLUDED.name, is_primary = EXCLUDED.is_primary",
        )
        .bind(chain_id)
        .bind(id)
        .bind(name)
        .bind(l["is_primary"].as_bool().unwrap_or(false))
        .execute(&mut *conn)
        .await?;
    }
    sqlx::query(
        "DELETE FROM haravan_locations WHERE chain_id = $1 AND NOT (haravan_location_id = ANY($2))",
    )
    .bind(chain_id)
    .bind(&ids)
    .execute(conn)
    .await?;
    Ok(())
}

async fn run(
    inv: &Inventory,
    chain_id: ChainId,
    api: &HaravanApi<'_>,
) -> Result<SyncReport, SyncError> {
    let mut report = SyncReport::default();
    let locations = api.locations().await?;
    {
        let mut conn = inv.db().acquire().await?;
        write_locations(&mut conn, chain_id, &locations).await?;
    }

    // Sản phẩm: lật trang, ghi từng trang.
    let mut seen: HashSet<i64> = HashSet::new();
    for page in 1..=MAX_PAGES {
        let list = api.products(page, PAGE_SIZE).await?;
        let fresh: Vec<&Value> = list
            .iter()
            .filter(|p| id_of(&p["id"]).is_some_and(|id| seen.insert(id)))
            .collect();
        if list.len() >= PAGE_SIZE && fresh.is_empty() {
            return Err(SyncError::Other(anyhow::anyhow!(
                "Haravan trả trang {page} toàn sản phẩm đã đọc"
            )));
        }
        let mut tx = inv.db().begin().await?;
        for p in &fresh {
            upsert_product(&mut tx, chain_id, p).await?;
        }
        tx.commit().await?;
        report.products += fresh.len();
        if list.len() < PAGE_SIZE {
            break;
        }
    }

    // Đã liên kết mà không thấy trong danh sách: hỏi lại, chỉ ẩn khi Haravan xác nhận đã xoá.
    let linked: Vec<i64> =
        sqlx::query_scalar("SELECT haravan_product_id FROM haravan_products WHERE chain_id = $1")
            .bind(chain_id)
            .fetch_all(inv.db())
            .await?;
    for hid in linked.into_iter().filter(|id| !seen.contains(id)) {
        let found = api.product(hid).await?;
        let mut tx = inv.db().begin().await?;
        match found {
            Some(p) => upsert_product(&mut tx, chain_id, &p).await?,
            None => {
                hide_product(&mut tx, chain_id, hid).await?;
                report.hidden += 1;
            }
        }
        tx.commit().await?;
    }

    // Tồn kho của các kho đã gắn chi nhánh.
    let mapped: Vec<(i64, BranchId)> = sqlx::query_as(
        "SELECT haravan_location_id, branch_id FROM haravan_locations WHERE chain_id = $1 AND branch_id IS NOT NULL",
    )
    .bind(chain_id)
    .fetch_all(inv.db())
    .await?;
    if !mapped.is_empty() {
        let branch_of: HashMap<i64, BranchId> = mapped.iter().copied().collect();
        let links: Vec<(i64, VariantId)> = sqlx::query_as(
            "SELECT haravan_variant_id, variant_id FROM haravan_variants WHERE chain_id = $1",
        )
        .bind(chain_id)
        .fetch_all(inv.db())
        .await?;
        let variant_of: HashMap<i64, VariantId> = links.into_iter().collect();
        let loc_ids: Vec<i64> = mapped.iter().map(|(l, _)| *l).collect();
        for chunk in loc_ids.chunks(50) {
            let rows = api.inventory_locations(chunk, &[]).await?;
            let mut tx = inv.db().begin().await?;
            for r in &rows {
                let (Some(loc), Some(hv)) = (id_of(&r["loc_id"]), id_of(&r["variant_id"])) else {
                    continue;
                };
                let (Some(branch), Some(variant)) = (branch_of.get(&loc), variant_of.get(&hv))
                else {
                    continue;
                };
                let live = LiveLevel::from_row(r);
                let before = write_level(&mut tx, chain_id, *variant, *branch, &live).await?;
                // Lần đầu (chưa có dòng) không ghi lịch sử; về sau ghi chênh lệch để thấy thay đổi từ Haravan.
                if let Some(old) = before
                    && i64::from(old) != live.on_hand
                {
                    insert_move(
                        &mut tx,
                        NewMove {
                            chain_id,
                            variant_id: *variant,
                            branch_id: *branch,
                            delta: live.on_hand - i64::from(old),
                            on_hand_after: Some(live.on_hand),
                            reason: StockReason::Sync,
                            note: "",
                            member_id: None,
                            source: "haravan",
                            status: "done",
                            request_id: None,
                        },
                    )
                    .await?;
                }
                report.levels += 1;
            }
            tx.commit().await?;
        }
    }
    Ok(report)
}

fn cut(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

/// Mô tả chữ thuần: `body_plain`, không có thì bỏ thẻ HTML của `body_html`.
fn plain_description(p: &Value) -> String {
    let plain = text(&p["body_plain"]);
    let raw = if plain.is_empty() {
        let html = text(&p["body_html"]);
        let mut out = String::with_capacity(html.len());
        let mut in_tag = false;
        for c in html.chars() {
            match c {
                '<' => in_tag = true,
                '>' => {
                    in_tag = false;
                    out.push(' ');
                }
                _ if !in_tag => out.push(c),
                _ => {}
            }
        }
        out.replace("&nbsp;", " ")
            .replace("&amp;", "&")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    } else {
        plain
    };
    cut(
        &raw.chars()
            .filter(|c| !c.is_control() || *c == '\n' || *c == '\t')
            .collect::<String>(),
        5000,
    )
}

/// Mã SKU dùng được (không trống, không khoảng trắng, ≤ 64).
fn sku_of(v: &Value) -> Option<String> {
    let s = text(&v["sku"]);
    (!s.is_empty()
        && s.chars().count() <= 64
        && !s.chars().any(|c| c.is_whitespace() || c.is_control()))
    .then_some(s)
}

/// Ghi 1 sản phẩm Haravan + các biến thể.
async fn upsert_product(
    conn: &mut PgConnection,
    chain_id: ChainId,
    p: &Value,
) -> Result<(), SyncError> {
    let Some(hid) = id_of(&p["id"]) else {
        return Ok(());
    };
    let variants: Vec<&Value> = p["variants"]
        .as_array()
        .map(|a| a.iter().collect())
        .unwrap_or_default();
    if variants.is_empty() {
        return Ok(());
    }
    let name = {
        let t = cut(&text(&p["title"]), 200);
        if t.is_empty() {
            format!("Sản phẩm {hid}")
        } else {
            t
        }
    };
    let published = p["published_at"]
        .as_str()
        .is_some_and(|d| !d.trim().is_empty());
    let status = if published { "active" } else { "hidden" };

    let linked: Option<ProductId> = sqlx::query_scalar(
        "SELECT product_id FROM haravan_products WHERE chain_id = $1 AND haravan_product_id = $2",
    )
    .bind(chain_id)
    .bind(hid)
    .fetch_optional(&mut *conn)
    .await?;
    let product_id = match linked {
        Some(id) => {
            sqlx::query(
                "UPDATE products SET name = $3, status = $4, managed_by = 'haravan', updated_at = now()
                 WHERE chain_id = $1 AND id = $2
                   AND (name, status, coalesce(managed_by, '')) IS DISTINCT FROM ($3, $4, 'haravan')",
            )
            .bind(chain_id)
            .bind(id)
            .bind(&name)
            .bind(status)
            .execute(&mut *conn)
            .await?;
            id
        }
        None => {
            // Sản phẩm tự nhập (chưa liên kết) có phiên bản trùng SKU → nối vào sản phẩm đó.
            let skus: Vec<String> = variants
                .iter()
                .filter_map(|v| sku_of(v))
                .map(|s| s.to_lowercase())
                .collect();
            let adopt: Option<ProductId> = sqlx::query_scalar(
                "SELECT v.product_id FROM product_variants v
                 WHERE v.chain_id = $1 AND lower(v.sku) = ANY($2)
                   AND NOT EXISTS (SELECT 1 FROM haravan_products h WHERE h.chain_id = v.chain_id AND h.product_id = v.product_id)
                 LIMIT 1",
            )
            .bind(chain_id)
            .bind(&skus)
            .fetch_optional(&mut *conn)
            .await?;
            let id = match adopt {
                Some(id) => {
                    sqlx::query(
                        "UPDATE products SET name = $3, status = $4, managed_by = 'haravan', updated_at = now()
                         WHERE chain_id = $1 AND id = $2",
                    )
                    .bind(chain_id)
                    .bind(id)
                    .bind(&name)
                    .bind(status)
                    .execute(&mut *conn)
                    .await?;
                    id
                }
                None => {
                    let id = ProductId::new();
                    sqlx::query(
                        "INSERT INTO products (id, chain_id, name, category, description, status, managed_by)
                         VALUES ($1, $2, $3, $4, $5, $6, 'haravan')",
                    )
                    .bind(id)
                    .bind(chain_id)
                    .bind(&name)
                    .bind(cut(&text(&p["product_type"]), 100))
                    .bind(plain_description(p))
                    .bind(status)
                    .execute(&mut *conn)
                    .await?;
                    id
                }
            };
            sqlx::query("INSERT INTO haravan_products (chain_id, haravan_product_id, product_id) VALUES ($1, $2, $3)")
                .bind(chain_id)
                .bind(hid)
                .bind(id)
                .execute(&mut *conn)
                .await?;
            id
        }
    };

    let mut present: Vec<VariantId> = Vec::new();
    for (i, v) in variants.iter().enumerate() {
        let Some(hv) = id_of(&v["id"]) else { continue };
        let title = text(&v["title"]);
        let vname = if title.is_empty() || title.eq_ignore_ascii_case("Default Title") {
            String::new()
        } else {
            cut(&title, 100)
        };
        let price = qty(&v["price"]).unwrap_or(0).clamp(0, 100_000_000_000);
        let tracked = !text(&v["inventory_management"]).is_empty();
        let mut sku = sku_of(v);

        let linked: Option<VariantId> = sqlx::query_scalar(
            "SELECT variant_id FROM haravan_variants WHERE chain_id = $1 AND haravan_variant_id = $2",
        )
        .bind(chain_id)
        .bind(hv)
        .fetch_optional(&mut *conn)
        .await?;
        // Chưa liên kết: phiên bản tự nhập cùng sản phẩm, trùng SKU → dùng luôn.
        let adopt: Option<VariantId> = match (linked, &sku) {
            (None, Some(s)) => {
                sqlx::query_scalar(
                    "SELECT v.id FROM product_variants v
                     WHERE v.chain_id = $1 AND v.product_id = $2 AND lower(v.sku) = lower($3)
                       AND NOT EXISTS (SELECT 1 FROM haravan_variants h WHERE h.chain_id = v.chain_id AND h.variant_id = v.id)",
                )
                .bind(chain_id)
                .bind(product_id)
                .bind(s)
                .fetch_optional(&mut *conn)
                .await?
            }
            _ => None,
        };
        let existing = linked.or(adopt);
        // SKU đang thuộc phiên bản khác → bỏ trống SKU của phiên bản này.
        if let Some(s) = &sku {
            let taken: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM product_variants WHERE chain_id = $1 AND lower(sku) = lower($2)
                   AND ($3::uuid IS NULL OR id <> $3))",
            )
            .bind(chain_id)
            .bind(s)
            .bind(existing)
            .fetch_one(&mut *conn)
            .await?;
            if taken {
                sku = None;
            }
        }
        let variant_id = match existing {
            Some(id) => {
                sqlx::query(
                    "UPDATE product_variants SET product_id = $3, name = $4, sku = $5, price = $6, position = $7,
                        status = 'active', updated_at = now()
                     WHERE chain_id = $1 AND id = $2
                       AND (product_id, name, sku, price, position, status) IS DISTINCT FROM ($3, $4, $5, $6, $7, 'active')",
                )
                .bind(chain_id)
                .bind(id)
                .bind(product_id)
                .bind(&vname)
                .bind(&sku)
                .bind(price)
                .bind(i as i32)
                .execute(&mut *conn)
                .await?;
                id
            }
            None => {
                let id = VariantId::new();
                sqlx::query(
                    "INSERT INTO product_variants (id, chain_id, product_id, name, sku, price, position)
                     VALUES ($1, $2, $3, $4, $5, $6, $7)",
                )
                .bind(id)
                .bind(chain_id)
                .bind(product_id)
                .bind(&vname)
                .bind(&sku)
                .bind(price)
                .bind(i as i32)
                .execute(&mut *conn)
                .await?;
                id
            }
        };
        if linked.is_none() {
            sqlx::query(
                "INSERT INTO haravan_variants (chain_id, haravan_variant_id, haravan_product_id, variant_id)
                 VALUES ($1, $2, $3, $4)",
            )
            .bind(chain_id)
            .bind(hv)
            .bind(hid)
            .bind(variant_id)
            .execute(&mut *conn)
            .await?;
        } else {
            sqlx::query(
                "UPDATE haravan_variants SET haravan_product_id = $3 WHERE chain_id = $1 AND haravan_variant_id = $2",
            )
            .bind(chain_id)
            .bind(hv)
            .bind(hid)
            .execute(&mut *conn)
            .await?;
        }
        sqlx::query(
            "INSERT INTO stock_items (chain_id, variant_id, tracked) VALUES ($1, $2, $3)
             ON CONFLICT (variant_id) DO UPDATE SET tracked = EXCLUDED.tracked, updated_at = now()
             WHERE stock_items.tracked IS DISTINCT FROM EXCLUDED.tracked",
        )
        .bind(chain_id)
        .bind(variant_id)
        .bind(tracked)
        .execute(&mut *conn)
        .await?;
        present.push(variant_id);
    }
    // Phiên bản của sản phẩm này không còn trên Haravan → ẩn (không xoá).
    sqlx::query(
        "UPDATE product_variants SET status = 'hidden', updated_at = now()
         WHERE chain_id = $1 AND product_id = $2 AND NOT (id = ANY($3)) AND status <> 'hidden'",
    )
    .bind(chain_id)
    .bind(product_id)
    .bind(&present)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Haravan xác nhận đã xoá → ẩn sản phẩm + phiên bản (không xoá; đơn cũ vẫn trỏ vào).
async fn hide_product(conn: &mut PgConnection, chain_id: ChainId, hid: i64) -> sqlx::Result<()> {
    let product: Option<ProductId> = sqlx::query_scalar(
        "SELECT product_id FROM haravan_products WHERE chain_id = $1 AND haravan_product_id = $2",
    )
    .bind(chain_id)
    .bind(hid)
    .fetch_optional(&mut *conn)
    .await?;
    let Some(id) = product else { return Ok(()) };
    sqlx::query("UPDATE products SET status = 'hidden', updated_at = now() WHERE chain_id = $1 AND id = $2 AND status <> 'hidden'")
        .bind(chain_id)
        .bind(id)
        .execute(&mut *conn)
        .await?;
    sqlx::query(
        "UPDATE product_variants SET status = 'hidden', updated_at = now() WHERE chain_id = $1 AND product_id = $2 AND status <> 'hidden'",
    )
    .bind(chain_id)
    .bind(id)
    .execute(conn)
    .await?;
    Ok(())
}
