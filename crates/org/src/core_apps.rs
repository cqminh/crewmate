//! App lõi (luôn cài, không gỡ được) + ngách "Khác". Đặc tả: `docs/09-core.md` mục 7.
//!
//! `core.agents` ở crate `agents`, `core.knowledge` ở crate `knowledge`.

use std::sync::Arc;

use crewmate_apps::{AgentTool, App, AppManifest, Category, Declared, Menu, Niche};

pub const SETTINGS: &str = "core.settings";
pub const BRANCHES: &str = "core.branches";
pub const BRANCHES_MENU: &str = "branches";
pub const TEAM: &str = "core.team";
pub const APPS: &str = "core.apps";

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
static APPS_APP: AppManifest = core_app(
    APPS,
    "Danh mục app",
    "Cài / tắt app cho doanh nghiệp.",
    &[Menu {
        key: "apps",
        label: "Danh mục app",
        owner_only: true,
    }],
);
static SETTINGS_APP: AppManifest = core_app(
    SETTINGS,
    "Cài đặt",
    "Thông tin doanh nghiệp, mức dùng AI, nhật ký.",
    &[Menu {
        key: "settings",
        label: "Cài đặt",
        owner_only: false,
    }],
);

static BRANCHES_APP: AppManifest = core_app(
    BRANCHES,
    "Chi nhánh",
    "Địa chỉ, số điện thoại, giờ mở cửa từng chi nhánh. Agent xem được qua công cụ Xem thông tin chi nhánh.",
    &[Menu {
        key: BRANCHES_MENU,
        label: "Chi nhánh",
        owner_only: false,
    }],
);

/// App Chi nhánh: manifest + công cụ agent `branch_info`.
struct BranchesApp;

impl App for BranchesApp {
    fn manifest(&self) -> &'static AppManifest {
        &BRANCHES_APP
    }

    fn tools(&self) -> Vec<Arc<dyn AgentTool>> {
        vec![Arc::new(crate::branch_tool::BranchInfoTool)]
    }
}

/// App lõi đứng đầu nhóm lõi trên thanh bên (Chi nhánh, Đội ngũ). Server đăng ký Agent, Tri thức ngay sau.
pub fn apps() -> Vec<Arc<dyn App>> {
    vec![Arc::new(BranchesApp), Arc::new(Declared(&TEAM_APP))]
}

/// App lõi đứng cuối thanh bên (Danh mục app, Cài đặt). Server đăng ký sau các app lõi khác.
pub fn trailing_apps() -> Vec<Arc<dyn App>> {
    vec![
        Arc::new(Declared(&APPS_APP)),
        Arc::new(Declared(&SETTINGS_APP)),
    ]
}

pub fn niches() -> Vec<Niche> {
    vec![Niche {
        key: "other",
        name: "Khác",
        summary: "Chỉ app lõi (Chi nhánh, Đội ngũ, Agent, Tri thức). Muốn dùng thêm gì thì cài trong Danh mục app.",
        apps: &[],
    }]
}
