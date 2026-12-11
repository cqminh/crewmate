//! App bán hàng: Sản phẩm, Đơn hàng + ngách Bán hàng / Tiệm hoa.
//!
//! - **Sản phẩm** (`commerce.catalog`, menu `products`): sản phẩm + phiên bản (size, màu…), mỗi phiên bản
//!   1 mã SKU + giá. Nguồn dữ liệu duy nhất để AI báo giá. Không xoá, chỉ ẩn. App khác mở rộng bảng
//!   `product_variants` bằng bảng riêng nối 1-1 (vd Kho: `stock_items`). Sản phẩm có `managed_by`
//!   (vd đồng bộ từ Haravan) → tên / giá / mã / trạng thái khoá trên web (409 `managed_externally`).
//! - **Đơn hàng** (`commerce.orders`): mới có manifest.

mod products;

use std::sync::Arc;

use axum::{
    extract::FromRef,
    routing::{get, post},
};
use crewmate_apps::{App, AppManifest, Category, Declared, Menu, Niche};
use crewmate_identity::{Access, ApiRouter};
use crewmate_kernel::define_id;
use sqlx::{PgPool, migrate::Migrator};
use utoipa::OpenApi;

pub use products::{
    ProductInput, ProductStatus, ProductView, ProductsPage, VariantInput, VariantView,
    normalize_sku,
};

pub static MIGRATOR: Migrator = sqlx::migrate!("./migrations");

pub const CATALOG: &str = "commerce.catalog";
pub const ORDERS: &str = "commerce.orders";
/// Menu phân quyền của Sản phẩm.
pub const PRODUCTS_MENU: &str = "products";

define_id!(
    /// Sản phẩm.
    ProductId
);
define_id!(
    /// Phiên bản của sản phẩm (size, màu…): đơn vị có mã SKU, giá, tồn kho.
    VariantId
);

static CATALOG_APP: AppManifest = AppManifest {
    id: CATALOG,
    name: "Sản phẩm",
    summary: "Danh sách sản phẩm, phiên bản, giá: nguồn dữ liệu duy nhất để AI báo giá.",
    description_md: "Nhập sản phẩm, mỗi sản phẩm có 1 hoặc nhiều phiên bản (size, màu…), mỗi phiên bản 1 mã + giá.\n\n\
        AI chỉ báo giá theo dữ liệu ở đây, không tự bịa giá. Sản phẩm không xoá, chỉ ẩn.\n\n\
        Muốn theo dõi tồn kho hoặc đồng bộ từ Haravan: cài thêm app **Kho**.",
    category: Category::Sales,
    core: false,
    depends_on: &[],
    menus: &[Menu {
        key: PRODUCTS_MENU,
        label: "Sản phẩm",
        owner_only: false,
    }],
};

static ORDERS_APP: AppManifest = AppManifest {
    id: ORDERS,
    name: "Đơn hàng",
    summary: "Nhận đơn từ chat, theo dõi trạng thái, báo khách khi đơn đổi trạng thái.",
    description_md: "AI tạo đơn nháp khi khách chốt mua, nhân viên xác nhận / cập nhật trạng thái.\n\n\
        Cần app Sản phẩm (tự cài kèm).",
    category: Category::Sales,
    core: false,
    depends_on: &[CATALOG],
    menus: &[Menu {
        key: "orders",
        label: "Đơn hàng",
        owner_only: false,
    }],
};

pub fn apps() -> Vec<Arc<dyn App>> {
    vec![
        Arc::new(Declared(&CATALOG_APP)),
        Arc::new(Declared(&ORDERS_APP)),
    ]
}

pub fn niches() -> Vec<Niche> {
    vec![
        Niche {
            key: "retail",
            name: "Bán hàng",
            summary: "Shop thời trang, mỹ phẩm, đồ gia dụng…: sản phẩm, đơn hàng, AI trả lời khách.",
            apps: &[CATALOG, ORDERS],
        },
        Niche {
            key: "flower",
            name: "Tiệm hoa",
            summary: "Bán hoa theo mẫu, giao theo khung giờ, AI tư vấn mẫu + chốt đơn.",
            apps: &[CATALOG, ORDERS],
        },
    ]
}

#[derive(Clone)]
pub struct Commerce(Arc<PgPool>);

impl Commerce {
    pub fn new(db: PgPool) -> Self {
        Self(Arc::new(db))
    }

    fn db(&self) -> &PgPool {
        &self.0
    }
}

pub fn routes<S>() -> ApiRouter<S>
where
    S: Clone + Send + Sync + 'static,
    Commerce: FromRef<S>,
{
    ApiRouter::new()
        .route(
            "/chains/{chain_id}/products",
            Access::Chain,
            get(products::list).post(products::create),
        )
        .route(
            "/chains/{chain_id}/products/{product_id}",
            Access::Chain,
            get(products::get_one).put(products::update),
        )
        .route(
            "/chains/{chain_id}/products/{product_id}/status",
            Access::Chain,
            post(products::set_status),
        )
}

#[derive(OpenApi)]
#[openapi(
    paths(
        products::list,
        products::create,
        products::get_one,
        products::update,
        products::set_status,
    ),
    tags((name = "products", description = "Sản phẩm + phiên bản"))
)]
pub struct ApiDoc;
