//! API Sản phẩm. Xem: menu `products` mức xem; thêm / sửa / ẩn: mức sửa.

use std::collections::{HashMap, HashSet};

use axum::{
    Json,
    extract::{Path, Query, State, rejection::PathRejection, rejection::QueryRejection},
    http::StatusCode,
};
use chrono::{DateTime, Utc};
use crewmate_audit::{self as audit, Actor, Event};
use crewmate_kernel::{ApiError, ApiResult, error::ErrorBody, http::ClientInfo, ids::ChainId};
use crewmate_org::{ChainCtx, Level, validate};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::{CATALOG, Commerce, PRODUCTS_MENU, ProductId, VariantId};

/// Số sản phẩm tối đa 1 doanh nghiệp.
const MAX_PRODUCTS: i64 = 20_000;
/// Số phiên bản tối đa 1 sản phẩm (kể cả đã ẩn).
const MAX_VARIANTS: usize = 100;
/// Giá tối đa (đồng).
const MAX_PRICE: i64 = 100_000_000_000;
const PAGE_SIZE: i64 = 50;

fn can_read(ctx: &ChainCtx) -> ApiResult<()> {
    ctx.require_app(CATALOG)?;
    ctx.require(PRODUCTS_MENU, Level::View, None)
}

fn can_write(ctx: &ChainCtx) -> ApiResult<()> {
    ctx.require_app(CATALOG)?;
    ctx.require(PRODUCTS_MENU, Level::Edit, None)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum ProductStatus {
    /// Đang bán: AI thấy, báo giá được.
    Active,
    /// Đã ẩn: không bán, AI không thấy. Dữ liệu giữ nguyên.
    Hidden,
}

impl ProductStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Hidden => "hidden",
        }
    }

    pub fn from_db(s: &str) -> Self {
        if s == "hidden" {
            Self::Hidden
        } else {
            Self::Active
        }
    }
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct VariantView {
    pub id: VariantId,
    /// "Đỏ / M"…; rỗng = phiên bản duy nhất.
    pub name: String,
    pub sku: Option<String>,
    /// Đồng.
    pub price: i64,
    pub status: ProductStatus,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ProductView {
    pub id: ProductId,
    pub name: String,
    pub category: String,
    pub description: String,
    pub unit: String,
    pub status: ProductStatus,
    /// Nguồn quản lý bên ngoài (`haravan`…): tên, giá, mã, trạng thái chỉ sửa ở nguồn đó.
    pub managed_by: Option<String>,
    pub variants: Vec<VariantView>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Serialize, ToSchema)]
pub struct ProductsPage {
    pub items: Vec<ProductView>,
    /// Tổng số sản phẩm khớp bộ lọc.
    pub total: i64,
    pub page: i64,
    pub page_size: i64,
    /// Các nhóm đang dùng (để gợi ý khi nhập).
    pub categories: Vec<String>,
}

#[derive(Deserialize, ToSchema)]
pub struct VariantInput {
    /// Phiên bản đã có (sửa); bỏ trống = thêm mới.
    pub id: Option<VariantId>,
    #[serde(default)]
    pub name: String,
    pub sku: Option<String>,
    pub price: i64,
    /// Mặc định: đang bán.
    pub status: Option<ProductStatus>,
}

#[derive(Deserialize, ToSchema)]
pub struct ProductInput {
    /// Chỉ khi tạo: web sinh 1 lần mỗi lần mở form, gửi lại → trả sản phẩm đã tạo.
    pub request_id: Option<Uuid>,
    pub name: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub unit: String,
    /// Mặc định: đang bán.
    pub status: Option<ProductStatus>,
    /// 1–100 phiên bản. Khi sửa: phiên bản cũ không gửi lên → ẩn (không xoá).
    pub variants: Vec<VariantInput>,
}

#[derive(Deserialize, ToSchema)]
pub struct StatusInput {
    pub status: ProductStatus,
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ProductsQuery {
    /// Tìm theo tên, mã SKU, nhóm (không cần dấu).
    pub q: Option<String>,
    /// `active` (mặc định) / `hidden` / `all`.
    pub status: Option<String>,
    /// Chỉ sản phẩm quản lý từ nguồn này (`haravan`) hoặc `local` = tự nhập.
    pub source: Option<String>,
    /// Từ 1.
    pub page: Option<i64>,
}

#[derive(Deserialize)]
pub struct ProductPath {
    #[allow(dead_code)]
    chain_id: ChainId,
    product_id: ProductId,
}

fn product_id(path: Result<Path<ProductPath>, PathRejection>) -> ApiResult<ProductId> {
    path.map(|Path(p)| p.product_id)
        .map_err(|_| ApiError::not_found())
}

fn invalid(message: impl Into<String>) -> ApiError {
    ApiError::bad_request("invalid_input", message)
}

/// Mã SKU: bỏ khoảng trắng 2 đầu; rỗng → `None`; 1–64 ký tự, không khoảng trắng / ký tự điều khiển.
pub fn normalize_sku(value: Option<&str>) -> ApiResult<Option<String>> {
    let Some(v) = value.map(str::trim).filter(|v| !v.is_empty()) else {
        return Ok(None);
    };
    if v.chars().count() > 64 {
        return Err(invalid("Mã SKU tối đa 64 ký tự."));
    }
    if v.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(invalid("Mã SKU không được có khoảng trắng."));
    }
    Ok(Some(v.to_owned()))
}

/// Chữ nhiều dòng (mô tả).
fn multiline(value: &str, label: &str, max: usize) -> ApiResult<String> {
    let v = value.replace("\r\n", "\n").replace('\r', "\n");
    let v = v.trim();
    if v.chars().count() > max {
        return Err(invalid(format!("{label} tối đa {max} ký tự.")));
    }
    if v.chars().any(|c| c.is_control() && c != '\n' && c != '\t') {
        return Err(invalid(format!("{label} có ký tự không hợp lệ.")));
    }
    Ok(v.to_owned())
}

struct ValidVariant {
    id: Option<VariantId>,
    name: String,
    sku: Option<String>,
    price: i64,
    status: ProductStatus,
}

struct ValidProduct {
    name: String,
    category: String,
    description: String,
    unit: String,
    status: ProductStatus,
    variants: Vec<ValidVariant>,
}

impl ProductInput {
    fn validate(self) -> ApiResult<ValidProduct> {
        if self.variants.is_empty() {
            return Err(invalid("Sản phẩm cần ít nhất 1 phiên bản (giá)."));
        }
        if self.variants.len() > MAX_VARIANTS {
            return Err(invalid(format!(
                "Mỗi sản phẩm tối đa {MAX_VARIANTS} phiên bản."
            )));
        }
        let many = self.variants.len() > 1;
        let mut names = HashSet::new();
        let mut skus = HashSet::new();
        let mut ids = HashSet::new();
        let mut variants = Vec::with_capacity(self.variants.len());
        for v in self.variants {
            let name = validate::text(&v.name, "Tên phiên bản", 100, many)?;
            if !names.insert(name.to_lowercase()) {
                return Err(invalid(format!("Trùng tên phiên bản \"{name}\".")));
            }
            let sku = normalize_sku(v.sku.as_deref())?;
            if let Some(s) = &sku
                && !skus.insert(s.to_lowercase())
            {
                return Err(invalid(format!("Trùng mã SKU \"{s}\".")));
            }
            if !(0..=MAX_PRICE).contains(&v.price) {
                return Err(invalid("Giá không hợp lệ."));
            }
            if let Some(id) = v.id
                && !ids.insert(id)
            {
                return Err(invalid("Trùng phiên bản."));
            }
            variants.push(ValidVariant {
                id: v.id,
                name,
                sku,
                price: v.price,
                status: v.status.unwrap_or(ProductStatus::Active),
            });
        }
        Ok(ValidProduct {
            name: validate::text(&self.name, "Tên sản phẩm", 200, true)?,
            category: validate::text(&self.category, "Nhóm", 100, false)?,
            description: multiline(&self.description, "Mô tả", 5000)?,
            unit: validate::text(&self.unit, "Đơn vị tính", 30, false)?,
            status: self.status.unwrap_or(ProductStatus::Active),
            variants,
        })
    }
}

/// Lỗi trùng mã SKU với sản phẩm khác.
fn sku_taken(e: sqlx::Error) -> ApiError {
    match &e {
        sqlx::Error::Database(d)
            if d.is_unique_violation() && d.constraint() == Some("product_variants_sku") =>
        {
            ApiError::conflict("sku_taken", "Mã SKU đã dùng cho sản phẩm khác.")
        }
        _ => e.into(),
    }
}

fn managed_error(source: &str) -> ApiError {
    let name = if source == "haravan" {
        "Haravan"
    } else {
        source
    };
    ApiError::conflict(
        "managed_externally",
        format!("Sản phẩm này đồng bộ từ {name}: tên, giá, mã, trạng thái sửa trên {name}."),
    )
}

#[derive(sqlx::FromRow)]
struct ProductRow {
    id: ProductId,
    name: String,
    category: String,
    description: String,
    unit: String,
    status: String,
    managed_by: Option<String>,
    updated_at: DateTime<Utc>,
}

#[derive(sqlx::FromRow)]
struct VariantRow {
    id: VariantId,
    product_id: ProductId,
    name: String,
    sku: Option<String>,
    price: i64,
    status: String,
}

/// Ghép phiên bản vào sản phẩm (theo thứ tự `rows`).
async fn with_variants(
    conn: &mut PgConnection,
    chain_id: ChainId,
    rows: Vec<ProductRow>,
) -> sqlx::Result<Vec<ProductView>> {
    let ids: Vec<ProductId> = rows.iter().map(|r| r.id).collect();
    let variants: Vec<VariantRow> = sqlx::query_as(
        "SELECT id, product_id, name, sku, price, status FROM product_variants
         WHERE chain_id = $1 AND product_id = ANY($2) ORDER BY position, created_at",
    )
    .bind(chain_id)
    .bind(&ids)
    .fetch_all(conn)
    .await?;
    let mut by_product: HashMap<ProductId, Vec<VariantView>> = HashMap::new();
    for v in variants {
        by_product
            .entry(v.product_id)
            .or_default()
            .push(VariantView {
                id: v.id,
                name: v.name,
                sku: v.sku,
                price: v.price,
                status: ProductStatus::from_db(&v.status),
            });
    }
    Ok(rows
        .into_iter()
        .map(|r| ProductView {
            variants: by_product.remove(&r.id).unwrap_or_default(),
            id: r.id,
            name: r.name,
            category: r.category,
            description: r.description,
            unit: r.unit,
            status: ProductStatus::from_db(&r.status),
            managed_by: r.managed_by,
            updated_at: r.updated_at,
        })
        .collect())
}

macro_rules! product_cols {
    () => {
        "p.id, p.name, p.category, p.description, p.unit, p.status, p.managed_by, p.updated_at"
    };
}

/// Bộ lọc danh sách: $1 chuỗi, $2 trạng thái, $3 nguồn, $4 từ khoá.
macro_rules! product_filter {
    () => {
        " FROM products p WHERE p.chain_id = $1
        AND ($2::text IS NULL OR p.status = $2)
        AND ($3::text IS NULL OR ($3 = 'local' AND p.managed_by IS NULL) OR p.managed_by = $3)
        AND ($4 = '' OR strpos(kn_normalize(p.name || ' ' || p.category), kn_normalize($4)) > 0
             OR EXISTS (SELECT 1 FROM product_variants v WHERE v.chain_id = p.chain_id AND v.product_id = p.id
                        AND (strpos(lower(v.sku), lower($4)) > 0 OR strpos(kn_normalize(v.name), kn_normalize($4)) > 0)))"
    };
}

async fn load(conn: &mut PgConnection, chain_id: ChainId, id: ProductId) -> ApiResult<ProductView> {
    let row: ProductRow = sqlx::query_as(concat!(
        "SELECT ",
        product_cols!(),
        " FROM products p WHERE p.chain_id = $1 AND p.id = $2"
    ))
    .bind(chain_id)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or_else(ApiError::not_found)?;
    Ok(with_variants(conn, chain_id, vec![row])
        .await?
        .pop()
        .expect("có 1 sản phẩm"))
}

/// Danh sách sản phẩm (kèm phiên bản), theo tên, 50 / trang.
#[utoipa::path(get, path = "/api/chains/{chain_id}/products", operation_id = "products_list", tag = "products",
    params(("chain_id" = ChainId, Path), ProductsQuery),
    responses((status = 200, body = ProductsPage), (status = 400, body = ErrorBody), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn list(
    State(c): State<Commerce>,
    ctx: ChainCtx,
    query: Result<Query<ProductsQuery>, QueryRejection>,
) -> ApiResult<Json<ProductsPage>> {
    can_read(&ctx)?;
    let Query(q) =
        query.map_err(|_| ApiError::bad_request("invalid_query", "Tham số không hợp lệ."))?;
    let search = validate::text(q.q.as_deref().unwrap_or_default(), "Từ khoá", 100, false)?;
    let status = match q.status.as_deref().unwrap_or("active") {
        "active" => Some("active"),
        "hidden" => Some("hidden"),
        "all" => None,
        _ => {
            return Err(ApiError::bad_request(
                "invalid_query",
                "Trạng thái không hợp lệ.",
            ));
        }
    };
    let source = q.source.as_deref().filter(|s| !s.is_empty());
    let page = q.page.unwrap_or(1).clamp(1, 10_000);
    let mut conn = c.db().acquire().await?;
    let total: i64 = sqlx::query_scalar(concat!("SELECT count(*)", product_filter!()))
        .bind(ctx.chain_id)
        .bind(status)
        .bind(source)
        .bind(&search)
        .fetch_one(&mut *conn)
        .await?;
    let rows: Vec<ProductRow> = sqlx::query_as(concat!(
        "SELECT ",
        product_cols!(),
        product_filter!(),
        " ORDER BY lower(p.name), p.id LIMIT $5 OFFSET $6"
    ))
    .bind(ctx.chain_id)
    .bind(status)
    .bind(source)
    .bind(&search)
    .bind(PAGE_SIZE)
    .bind((page - 1) * PAGE_SIZE)
    .fetch_all(&mut *conn)
    .await?;
    let categories: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT category FROM products WHERE chain_id = $1 AND category <> '' ORDER BY category LIMIT 200",
    )
    .bind(ctx.chain_id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(Json(ProductsPage {
        items: with_variants(&mut conn, ctx.chain_id, rows).await?,
        total,
        page,
        page_size: PAGE_SIZE,
        categories,
    }))
}

/// 1 sản phẩm kèm phiên bản.
#[utoipa::path(get, path = "/api/chains/{chain_id}/products/{product_id}", operation_id = "products_get", tag = "products",
    params(("chain_id" = ChainId, Path), ("product_id" = ProductId, Path)),
    responses((status = 200, body = ProductView), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn get_one(
    State(c): State<Commerce>,
    ctx: ChainCtx,
    path: Result<Path<ProductPath>, PathRejection>,
) -> ApiResult<Json<ProductView>> {
    let id = product_id(path)?;
    can_read(&ctx)?;
    let mut conn = c.db().acquire().await?;
    Ok(Json(load(&mut conn, ctx.chain_id, id).await?))
}

/// Thêm sản phẩm + phiên bản. Gửi lại cùng `request_id` → trả sản phẩm đã tạo (không tạo trùng).
#[utoipa::path(post, path = "/api/chains/{chain_id}/products", operation_id = "products_create", tag = "products",
    params(("chain_id" = ChainId, Path)), request_body = ProductInput,
    responses((status = 201, body = ProductView), (status = 200, description = "Đã tạo trước đó (cùng `request_id`)", body = ProductView),
              (status = 400, body = ErrorBody), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody),
              (status = 409, description = "`sku_taken` / `too_many`", body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn create(
    State(c): State<Commerce>,
    client: ClientInfo,
    ctx: ChainCtx,
    Json(input): Json<ProductInput>,
) -> ApiResult<(StatusCode, Json<ProductView>)> {
    can_write(&ctx)?;
    let request_id = input.request_id;
    let p = input.validate()?;
    if p.variants.iter().any(|v| v.id.is_some()) {
        return Err(invalid("Phiên bản mới không có id."));
    }
    let mut tx = c.db().begin().await?;
    sqlx::query("SELECT 1 FROM chains WHERE id = $1 FOR UPDATE")
        .bind(ctx.chain_id)
        .execute(&mut *tx)
        .await?;
    if let Some(rid) = request_id {
        let existing: Option<ProductId> =
            sqlx::query_scalar("SELECT id FROM products WHERE chain_id = $1 AND request_id = $2")
                .bind(ctx.chain_id)
                .bind(rid)
                .fetch_optional(&mut *tx)
                .await?;
        if let Some(id) = existing {
            let view = load(&mut tx, ctx.chain_id, id).await?;
            return Ok((StatusCode::OK, Json(view)));
        }
    }
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM products WHERE chain_id = $1")
        .bind(ctx.chain_id)
        .fetch_one(&mut *tx)
        .await?;
    if count >= MAX_PRODUCTS {
        return Err(ApiError::conflict(
            "too_many",
            format!("Mỗi doanh nghiệp tối đa {MAX_PRODUCTS} sản phẩm."),
        ));
    }
    let id = ProductId::new();
    sqlx::query(
        "INSERT INTO products (id, chain_id, name, category, description, unit, status, request_id)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
    )
    .bind(id)
    .bind(ctx.chain_id)
    .bind(&p.name)
    .bind(&p.category)
    .bind(&p.description)
    .bind(&p.unit)
    .bind(p.status.as_str())
    .bind(request_id)
    .execute(&mut *tx)
    .await?;
    for (i, v) in p.variants.iter().enumerate() {
        insert_variant(&mut tx, ctx.chain_id, id, v, i as i32).await?;
    }
    audit::record(
        &mut *tx,
        Event::new(Actor::Member(ctx.member_id.0), "product.create")
            .chain(ctx.chain_id)
            .target("product", id.0)
            .changes(json!({
                "name": p.name,
                "variants": p.variants.iter().map(|v| json!({ "name": v.name, "sku": v.sku, "price": v.price })).collect::<Vec<_>>(),
            }))
            .ip(client.ip_string()),
    )
    .await?;
    let view = load(&mut tx, ctx.chain_id, id).await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(view)))
}

async fn insert_variant(
    conn: &mut PgConnection,
    chain_id: ChainId,
    product: ProductId,
    v: &ValidVariant,
    position: i32,
) -> ApiResult<()> {
    sqlx::query(
        "INSERT INTO product_variants (id, chain_id, product_id, name, sku, price, position, status)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
    )
    .bind(VariantId::new())
    .bind(chain_id)
    .bind(product)
    .bind(&v.name)
    .bind(&v.sku)
    .bind(v.price)
    .bind(position)
    .bind(v.status.as_str())
    .execute(conn)
    .await
    .map_err(sku_taken)?;
    Ok(())
}

/// Sửa sản phẩm (gửi đủ các trường + mọi phiên bản muốn giữ). Phiên bản cũ không gửi lên → ẩn.
/// Sản phẩm đồng bộ từ nguồn ngoài: chỉ sửa được nhóm, mô tả, đơn vị (đổi trường khác → 409 `managed_externally`).
#[utoipa::path(put, path = "/api/chains/{chain_id}/products/{product_id}", operation_id = "products_update", tag = "products",
    params(("chain_id" = ChainId, Path), ("product_id" = ProductId, Path)), request_body = ProductInput,
    responses((status = 200, body = ProductView), (status = 400, body = ErrorBody), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody),
              (status = 409, description = "`sku_taken` / `managed_externally`", body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn update(
    State(c): State<Commerce>,
    client: ClientInfo,
    ctx: ChainCtx,
    path: Result<Path<ProductPath>, PathRejection>,
    Json(input): Json<ProductInput>,
) -> ApiResult<Json<ProductView>> {
    let id = product_id(path)?;
    can_write(&ctx)?;
    let p = input.validate()?;
    let mut tx = c.db().begin().await?;
    let locked: Option<(Option<String>,)> = sqlx::query_as(
        "SELECT managed_by FROM products WHERE chain_id = $1 AND id = $2 FOR UPDATE",
    )
    .bind(ctx.chain_id)
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    let (managed_by,) = locked.ok_or_else(ApiError::not_found)?;
    let before = load(&mut tx, ctx.chain_id, id).await?;
    let existing: HashMap<VariantId, &VariantView> =
        before.variants.iter().map(|v| (v.id, v)).collect();
    if p.variants
        .iter()
        .any(|v| v.id.is_some_and(|i| !existing.contains_key(&i)))
    {
        return Err(invalid("Phiên bản không thuộc sản phẩm này."));
    }

    if let Some(source) = &managed_by {
        // Chỉ nhóm / mô tả / đơn vị: tên, trạng thái, phiên bản phải giữ nguyên như nguồn đồng bộ.
        let same_variants = p.variants.len() == before.variants.len()
            && p.variants.iter().all(|v| {
                v.id.and_then(|i| existing.get(&i)).is_some_and(|old| {
                    old.name == v.name
                        && old.sku == v.sku
                        && old.price == v.price
                        && old.status == v.status
                })
            });
        if p.name != before.name || p.status != before.status || !same_variants {
            return Err(managed_error(source));
        }
    }

    sqlx::query(
        "UPDATE products SET name = $3, category = $4, description = $5, unit = $6, status = $7, updated_at = now()
         WHERE chain_id = $1 AND id = $2",
    )
    .bind(ctx.chain_id)
    .bind(id)
    .bind(&p.name)
    .bind(&p.category)
    .bind(&p.description)
    .bind(&p.unit)
    .bind(p.status.as_str())
    .execute(&mut *tx)
    .await?;

    if managed_by.is_none() {
        let kept: HashSet<VariantId> = p.variants.iter().filter_map(|v| v.id).collect();
        // Ẩn phiên bản bị bỏ + tạm bỏ mã SKU của phiên bản sẽ sửa (đổi mã chéo giữa 2 phiên bản không vướng chỉ mục).
        sqlx::query(
            "UPDATE product_variants SET status = 'hidden', updated_at = now()
             WHERE chain_id = $1 AND product_id = $2 AND NOT (id = ANY($3)) AND status <> 'hidden'",
        )
        .bind(ctx.chain_id)
        .bind(id)
        .bind(kept.iter().copied().collect::<Vec<_>>())
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "UPDATE product_variants SET sku = NULL WHERE chain_id = $1 AND product_id = $2 AND id = ANY($3)",
        )
        .bind(ctx.chain_id)
        .bind(id)
        .bind(kept.iter().copied().collect::<Vec<_>>())
        .execute(&mut *tx)
        .await?;
        let hidden_after = before.variants.len() - kept.len();
        if p.variants.len() + hidden_after > MAX_VARIANTS {
            return Err(invalid(format!(
                "Mỗi sản phẩm tối đa {MAX_VARIANTS} phiên bản (kể cả đã ẩn)."
            )));
        }
        for (i, v) in p.variants.iter().enumerate() {
            match v.id {
                Some(vid) => {
                    sqlx::query(
                        "UPDATE product_variants SET name = $3, sku = $4, price = $5, position = $6, status = $7, updated_at = now()
                         WHERE chain_id = $1 AND id = $2",
                    )
                    .bind(ctx.chain_id)
                    .bind(vid)
                    .bind(&v.name)
                    .bind(&v.sku)
                    .bind(v.price)
                    .bind(i as i32)
                    .bind(v.status.as_str())
                    .execute(&mut *tx)
                    .await
                    .map_err(sku_taken)?;
                }
                None => insert_variant(&mut tx, ctx.chain_id, id, v, i as i32).await?,
            }
        }
    }

    let after = load(&mut tx, ctx.chain_id, id).await?;
    audit::record(
        &mut *tx,
        Event::new(Actor::Member(ctx.member_id.0), "product.update")
            .chain(ctx.chain_id)
            .target("product", id.0)
            .changes(json!({ "before": summary(&before), "after": summary(&after) }))
            .ip(client.ip_string()),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(after))
}

fn summary(p: &ProductView) -> serde_json::Value {
    json!({
        "name": p.name,
        "category": p.category,
        "status": p.status,
        "variants": p.variants.iter().map(|v| json!({ "name": v.name, "sku": v.sku, "price": v.price, "status": v.status })).collect::<Vec<_>>(),
    })
}

/// Ẩn / hiện sản phẩm (không xoá). Sản phẩm đồng bộ từ nguồn ngoài → 409 `managed_externally`.
#[utoipa::path(post, path = "/api/chains/{chain_id}/products/{product_id}/status", operation_id = "products_set_status", tag = "products",
    params(("chain_id" = ChainId, Path), ("product_id" = ProductId, Path)), request_body = StatusInput,
    responses((status = 200, body = ProductView), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody),
              (status = 409, description = "`managed_externally`", body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn set_status(
    State(c): State<Commerce>,
    client: ClientInfo,
    ctx: ChainCtx,
    path: Result<Path<ProductPath>, PathRejection>,
    Json(input): Json<StatusInput>,
) -> ApiResult<Json<ProductView>> {
    let id = product_id(path)?;
    can_write(&ctx)?;
    let mut tx = c.db().begin().await?;
    let row: Option<(String, Option<String>)> = sqlx::query_as(
        "SELECT status, managed_by FROM products WHERE chain_id = $1 AND id = $2 FOR UPDATE",
    )
    .bind(ctx.chain_id)
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    let (before, managed_by) = row.ok_or_else(ApiError::not_found)?;
    if let Some(source) = managed_by {
        return Err(managed_error(&source));
    }
    if before != input.status.as_str() {
        sqlx::query(
            "UPDATE products SET status = $3, updated_at = now() WHERE chain_id = $1 AND id = $2",
        )
        .bind(ctx.chain_id)
        .bind(id)
        .bind(input.status.as_str())
        .execute(&mut *tx)
        .await?;
        audit::record(
            &mut *tx,
            Event::new(
                Actor::Member(ctx.member_id.0),
                if input.status == ProductStatus::Hidden {
                    "product.hide"
                } else {
                    "product.show"
                },
            )
            .chain(ctx.chain_id)
            .target("product", id.0)
            .ip(client.ip_string()),
        )
        .await?;
    }
    let view = load(&mut tx, ctx.chain_id, id).await?;
    tx.commit().await?;
    Ok(Json(view))
}
