//! App lõi (luôn cài, không gỡ được) + ngách "Khác". Đặc tả: `docs/09-core.md` mục 7.
//!
//! `core.knowledge` / `core.agents` tạm khai báo ở đây; chuyển về crate `knowledge` / `agents` khi có.

use std::sync::Arc;

use crewmate_apps::{App, AppManifest, Category, Declared, Menu, Niche};

pub const SETTINGS: &str = "core.settings";
pub const TEAM: &str = "core.team";
pub const APPS: &str = "core.apps";
pub const KNOWLEDGE: &str = "core.knowledge";
pub const AGENTS: &str = "core.agents";

const fn core_app(
    id: &'static str,
    name: &'static str,
    summary: &'static str,
    menus: &'static [Menu],
) -> AppManifest {
    AppManifest {
        id,
        name,
        summary,
        description_md: "",
        category: Category::Core,
        core: true,
        depends_on: &[],
        menus,
    }
}

static TEAM_APP: AppManifest = core_app(
    TEAM,
    "Đội ngũ",
    "Nhân viên + agent, mời thành viên, phân quyền chi nhánh × menu, vai mẫu.",
    &[Menu {
        key: "team",
        label: "Đội ngũ",
        owner_only: false,
    }],
);
static AGENTS_APP: AppManifest = core_app(
    AGENTS,
    "Agent",
    "Tạo agent từ mẫu, gắn tri thức + nhân cách, chạy thử.",
    &[Menu {
        key: "agents",
        label: "Agent",
        owner_only: false,
    }],
);
static KNOWLEDGE_APP: AppManifest = core_app(
    KNOWLEDGE,
    "Tri thức",
    "Thư mục + tài liệu (FAQ, chính sách, thông tin tiệm) để agent tra cứu.",
    &[Menu {
        key: "knowledge",
        label: "Tri thức",
        owner_only: false,
    }],
);
static APPS_APP: AppManifest = core_app(
    APPS,
    "Danh mục app",
    "Cài / tắt app cho chuỗi.",
    &[Menu {
        key: "apps",
        label: "Danh mục app",
        owner_only: true,
    }],
);
static SETTINGS_APP: AppManifest = core_app(
    SETTINGS,
    "Cài đặt",
    "Thông tin chuỗi, chi nhánh, giờ mở cửa.",
    &[Menu {
        key: "settings",
        label: "Cài đặt",
        owner_only: false,
    }],
);

/// App lõi, theo thứ tự menu trên thanh bên.
pub fn apps() -> Vec<Arc<dyn App>> {
    vec![
        Arc::new(Declared(&TEAM_APP)),
        Arc::new(Declared(&AGENTS_APP)),
        Arc::new(Declared(&KNOWLEDGE_APP)),
        Arc::new(Declared(&APPS_APP)),
        Arc::new(Declared(&SETTINGS_APP)),
    ]
}

pub fn niches() -> Vec<Niche> {
    vec![Niche {
        key: "other",
        name: "Khác",
        summary: "Chỉ app lõi (Đội ngũ, Agent, Tri thức). Muốn dùng thêm gì thì cài trong Danh mục app.",
        apps: &[],
    }]
}
