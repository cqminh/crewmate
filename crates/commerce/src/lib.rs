//! App bán hàng: Sản phẩm, Đơn hàng + ngách Bán hàng / Tiệm hoa.
//!
//! Hiện mới khai báo app + ngách để luồng tạo chuỗi / Danh mục app chạy trọn; bảng, API, công cụ agent
//! (port từ flowerstore-ai) thêm ở phần bán hàng.

use std::sync::Arc;

use crewmate_apps::{App, AppManifest, Category, Declared, Menu, Niche};

pub const CATALOG: &str = "commerce.catalog";
pub const ORDERS: &str = "commerce.orders";

static CATALOG_APP: AppManifest = AppManifest {
    id: CATALOG,
    name: "Sản phẩm",
    summary: "Danh sách sản phẩm, giá, ảnh, tồn kho: nguồn dữ liệu duy nhất để AI báo giá.",
    description_md: "Nhập sản phẩm (tay hoặc từ Excel), đặt giá, ảnh, tình trạng còn / hết.\n\n\
        AI chỉ báo giá theo dữ liệu ở đây, không tự bịa giá. Sản phẩm không xoá, chỉ ẩn.",
    category: Category::Sales,
    core: false,
    depends_on: &[],
    menus: &[Menu {
        key: "products",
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
