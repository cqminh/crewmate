//! App Kho (`inventory`, menu `inventory`): tồn kho theo **phiên bản sản phẩm × chi nhánh** (mỗi chi nhánh
//! là 1 kho), lịch sử nhập / xuất có lý do, ngưỡng báo sắp hết, kết nối Haravan. Không phải app lõi:
//! cần app Sản phẩm (tự cài kèm), mở rộng bảng `product_variants` bằng bảng riêng (`stock_items`,
//! `stock_levels`), không sửa bảng của app Sản phẩm.
//!
//! - Quyền: menu "Kho" × chi nhánh — nhân viên chỉ thấy / sửa tồn của chi nhánh mình được giao.
//! - Có thể bán = tồn thực tế − đang giữ cho đơn. Phiên bản "không theo dõi tồn kho" = bán không giới hạn.
//! - **Haravan** (chốt 10/12/2026: đọc về + sửa tồn đẩy lên): Haravan là nguồn chuẩn của sản phẩm + tồn kho.
//!   Đồng bộ sản phẩm (mỗi biến thể Haravan = 1 phiên bản) + tồn theo địa điểm Haravan đã gắn chi nhánh,
//!   theo lịch từng doanh nghiệp. Điều chỉnh tồn ở chi nhánh đã gắn → ghi lên Haravan trước (`type=adjust`,
//!   chênh lệch tính từ số vừa đọc lại), Haravan nhận mới ghi ở mình. Không tạo đơn trên Haravan.
//! - Agent: công cụ `stock_check` (xem còn hàng, chỉ chi nhánh trong phạm vi agent).

mod haravan;
mod stock;
mod tool;

use std::sync::Arc;

use axum::{
    extract::FromRef,
    routing::{get, post, put},
};
use crewmate_apps::{AgentTool, App, AppManifest, Category, Menu};
use crewmate_identity::{Access, ApiRouter};
use crewmate_kernel::{ApiError, ApiResult, Config, SecretString, cipher::Cipher};
use crewmate_org::{ChainCtx, Level};
use sqlx::{PgPool, migrate::Migrator};
use utoipa::OpenApi;

pub use haravan::client::Haravan;
pub use haravan::sync::{SyncError, SyncReport, sync_chain};
pub use haravan::{HaravanLocationView, HaravanView};
pub use stock::{LevelView, MoveView, StockPage, StockReason, StockRow};
pub use tool::StockCheckTool;

pub static MIGRATOR: Migrator = sqlx::migrate!("./migrations");

pub const APP_ID: &str = "inventory";
pub const MENU: &str = "inventory";

/// Mục đích mã hoá (AAD) token Haravan.
const TOKEN_PURPOSE: &str = "haravan_shops.token";

static MANIFEST: AppManifest = AppManifest {
    id: APP_ID,
    name: "Kho",
    summary: "Tồn kho từng chi nhánh, nhập / xuất có lý do, báo sắp hết, đồng bộ với Haravan.",
    description_md: "Mỗi chi nhánh là 1 kho. Tồn kho tính theo từng phiên bản sản phẩm (size, màu…).\n\n\
        **Điều chỉnh tồn**: đặt số thực tế (kiểm kê) hoặc cộng / trừ, kèm lý do (nhập hàng, hàng trả lại, hư hỏng, \
        hao hụt…). Mọi lần điều chỉnh đều ghi lịch sử.\n\n\
        **Haravan** (tuỳ chọn): chủ doanh nghiệp tạo private app trên Haravan với quyền đọc sản phẩm, đọc / ghi tồn kho, \
        dán access token vào tab Haravan. Sản phẩm + tồn kho đồng bộ về mỗi 10 phút; sửa tồn ở chi nhánh đã gắn với \
        kho Haravan sẽ ghi thẳng lên Haravan.\n\n\
        AI chỉ báo còn / hết hàng theo số ở đây. Cần app Sản phẩm (tự cài kèm).",
    category: Category::Operations,
    core: false,
    depends_on: &[crewmate_commerce::CATALOG],
    menus: &[Menu {
        key: MENU,
        label: "Kho",
        owner_only: false,
    }],
};

struct InventoryApp;

impl App for InventoryApp {
    fn manifest(&self) -> &'static AppManifest {
        &MANIFEST
    }

    fn tools(&self) -> Vec<Arc<dyn AgentTool>> {
        vec![Arc::new(tool::StockCheckTool)]
    }
}

pub fn apps() -> Vec<Arc<dyn App>> {
    vec![Arc::new(InventoryApp)]
}

pub(crate) fn can_read(ctx: &ChainCtx) -> ApiResult<()> {
    ctx.require_app(APP_ID)?;
    ctx.require(MENU, Level::View, None)
}

pub(crate) fn can_write(ctx: &ChainCtx) -> ApiResult<()> {
    ctx.require_app(APP_ID)?;
    ctx.require(MENU, Level::Edit, None)
}

#[derive(Clone)]
pub struct Inventory(Arc<Inner>);

struct Inner {
    db: PgPool,
    cipher: Option<Arc<Cipher>>,
    haravan: Haravan,
    /// Đồng bộ nền sau khi kết nối / bấm "Đồng bộ ngay" (test tắt để tự gọi `sync_chain`).
    background: bool,
}

impl Inventory {
    pub fn new(db: PgPool, config: &Config) -> Self {
        Self(Arc::new(Inner {
            db,
            cipher: config.cipher.clone(),
            haravan: Haravan::new(config.haravan_base_url.clone()),
            background: true,
        }))
    }

    /// Như [`new`](Self::new) với Haravan khác (test dùng Haravan giả), không tự đồng bộ nền:
    /// test gọi [`sync_chain`] trực tiếp.
    pub fn with_haravan(db: PgPool, cipher: Option<Arc<Cipher>>, haravan: Haravan) -> Self {
        Self(Arc::new(Inner {
            db,
            cipher,
            haravan,
            background: false,
        }))
    }

    pub(crate) fn background(&self) -> bool {
        self.0.background
    }

    pub(crate) fn db(&self) -> &PgPool {
        &self.0.db
    }

    pub(crate) fn haravan(&self) -> &Haravan {
        &self.0.haravan
    }

    pub(crate) fn cipher(&self) -> ApiResult<&Cipher> {
        self.0.cipher.as_deref().ok_or_else(|| {
            ApiError::new(
                axum::http::StatusCode::SERVICE_UNAVAILABLE,
                "encryption_unavailable",
                "Máy chủ chưa có khoá mã hoá (TOKEN_ENCRYPTION_KEYS) nên chưa lưu được token.",
            )
        })
    }

    pub(crate) fn open_token(&self, sealed: &str) -> ApiResult<SecretString> {
        self.cipher()?
            .decrypt(TOKEN_PURPOSE, sealed)
            .map_err(|e| ApiError::Internal(anyhow::anyhow!("giải mã token Haravan: {e}")))
    }

    /// Việc nền: mỗi 30 giây nhận các doanh nghiệp tới hạn đồng bộ Haravan.
    pub fn spawn_worker(&self) {
        haravan::sync::spawn_worker(self.clone());
    }
}

pub fn routes<S>() -> ApiRouter<S>
where
    S: Clone + Send + Sync + 'static,
    Inventory: FromRef<S>,
{
    ApiRouter::new()
        .route(
            "/chains/{chain_id}/inventory",
            Access::Chain,
            get(stock::list),
        )
        .route(
            "/chains/{chain_id}/inventory/adjust",
            Access::Chain,
            post(stock::adjust),
        )
        .route(
            "/chains/{chain_id}/inventory/moves",
            Access::Chain,
            get(stock::moves),
        )
        .route(
            "/chains/{chain_id}/inventory/settings",
            Access::Chain,
            put(stock::update_settings),
        )
        .route(
            "/chains/{chain_id}/haravan",
            Access::Chain,
            get(haravan::get_shop)
                .put(haravan::connect)
                .delete(haravan::disconnect),
        )
        .route(
            "/chains/{chain_id}/haravan/sync",
            Access::Chain,
            post(haravan::sync_now),
        )
        .route(
            "/chains/{chain_id}/haravan/locations/{location_id}",
            Access::Chain,
            put(haravan::map_location),
        )
}

#[derive(OpenApi)]
#[openapi(
    paths(
        stock::list,
        stock::adjust,
        stock::moves,
        stock::update_settings,
        haravan::get_shop,
        haravan::connect,
        haravan::disconnect,
        haravan::sync_now,
        haravan::map_location,
    ),
    tags((name = "inventory", description = "Kho: tồn kho theo chi nhánh, lịch sử, Haravan"))
)]
pub struct ApiDoc;
