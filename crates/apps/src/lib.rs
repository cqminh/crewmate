//! Hợp đồng app (module kiểu Odoo Apps), danh mục app, ngách. Đặc tả: `docs/09-core.md` mục 7.
//!
//! Crate này chỉ **khai báo**: không có bảng, không có API. Cài / tắt app theo chuỗi (bảng `chain_apps`)
//! nằm ở `org`, vì kiểm quyền menu trong `ChainCtx` cần biết app nào đang bật.
//!
//! Thêm app = 1 crate khai báo `AppManifest` + `impl App`, rồi đăng ký 1 dòng ở `server`.
//! [`Catalog::new`] kiểm danh mục lúc khởi động (trùng id / menu, thiếu app phụ thuộc, phụ thuộc vòng…):
//! sai thì server không chạy.

mod agent;

use std::{
    collections::{HashMap, HashSet},
    future::Future,
    pin::Pin,
    sync::Arc,
};

use crewmate_kernel::{
    ApiResult,
    ids::{ChainId, MemberId},
};
use serde::Serialize;
use sqlx::PgConnection;
use utoipa::ToSchema;

pub use agent::{
    AgentTemplate, AgentTool, Autonomy, Level, SourceKind, ToolCtx, ToolOutput, ToolSchema,
};

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Nhóm app trong Danh mục app.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    /// App lõi: luôn cài.
    Core,
    Sales,
    Booking,
    CustomerCare,
    Operations,
}

/// Menu = đơn vị phân quyền (không thấy / xem / sửa). `key` duy nhất trong cả danh mục.
#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
pub struct Menu {
    pub key: &'static str,
    pub label: &'static str,
    /// Chỉ chủ chuỗi thấy; không giao được cho ai.
    pub owner_only: bool,
}

#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
pub struct AppManifest {
    /// "core.team", "commerce.orders"…
    pub id: &'static str,
    pub name: &'static str,
    /// 1 câu cho thẻ app.
    pub summary: &'static str,
    /// Hướng dẫn cài đặt + sử dụng (markdown đơn giản).
    pub description_md: &'static str,
    pub category: Category,
    /// App lõi: luôn bật, không gỡ được.
    pub core: bool,
    #[schema(value_type = Vec<String>)]
    pub depends_on: &'static [&'static str],
    #[schema(value_type = Vec<Menu>)]
    pub menus: &'static [Menu],
}

/// Ai đang cài app cho chuỗi nào (để `on_install` ghi dữ liệu khởi tạo đúng chuỗi).
#[derive(Debug, Clone, Copy)]
pub struct InstallCtx {
    pub chain_id: ChainId,
    /// Thành viên bấm cài (chủ chuỗi).
    pub member_id: MemberId,
}

/// 1 app. Các bước chạy trong transaction cài / tắt của chuỗi: lỗi → không cài / tắt gì.
pub trait App: Send + Sync + 'static {
    fn manifest(&self) -> &'static AppManifest;

    /// Chạy khi chuỗi cài app **lần đầu**. Phải idempotent (chạy lại không tạo trùng).
    fn on_install<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _ctx: &'a InstallCtx,
    ) -> BoxFuture<'a, ApiResult<()>> {
        Box::pin(async { Ok(()) })
    }

    /// Bật lại app đã tắt (không chạy lại `on_install`).
    fn on_enable<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _ctx: &'a InstallCtx,
    ) -> BoxFuture<'a, ApiResult<()>> {
        Box::pin(async { Ok(()) })
    }

    /// Tắt app. Dữ liệu của app giữ nguyên.
    fn on_disable<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _ctx: &'a InstallCtx,
    ) -> BoxFuture<'a, ApiResult<()>> {
        Box::pin(async { Ok(()) })
    }

    /// Chuỗi vừa tắt app `app_id` (gọi cho mọi app trong danh mục, cùng transaction).
    /// Vd app Agent tạm dừng các agent tạo từ mẫu của app bị tắt.
    fn on_app_disabled<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _ctx: &'a InstallCtx,
        _catalog: &'a Catalog,
        _app_id: &'static str,
    ) -> BoxFuture<'a, ApiResult<()>> {
        Box::pin(async { Ok(()) })
    }

    /// Mẫu agent app cung cấp.
    fn agent_templates(&self) -> &'static [AgentTemplate] {
        &[]
    }

    /// Công cụ agent app cung cấp.
    fn tools(&self) -> Vec<Arc<dyn AgentTool>> {
        Vec::new()
    }
}

/// App chỉ có manifest, chưa có bước cài đặt riêng.
pub struct Declared(pub &'static AppManifest);

impl App for Declared {
    fn manifest(&self) -> &'static AppManifest {
        self.0
    }
}

/// Ngách = cấu hình: app cài sẵn (+ agent mẫu, dữ liệu mẫu khi có). Nằm trong code, không trong DB.
#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
pub struct Niche {
    /// "other", "retail", "flower"…
    pub key: &'static str,
    pub name: &'static str,
    /// 1 câu cho thẻ chọn ngách.
    pub summary: &'static str,
    /// App (ngoài app lõi) đánh dấu sẵn khi tạo chuỗi; chủ chuỗi bỏ được.
    #[schema(value_type = Vec<String>)]
    pub apps: &'static [&'static str],
}

/// Danh mục app + ngách của cả hệ thống, dựng 1 lần lúc khởi động.
pub struct Catalog {
    /// Theo thứ tự phụ thuộc: app đứng sau mọi app nó cần.
    apps: Vec<Arc<dyn App>>,
    by_id: HashMap<&'static str, usize>,
    /// Menu theo thứ tự hiện trên thanh bên: app nghiệp vụ trước, app lõi sau.
    menus: Vec<(&'static AppManifest, &'static Menu)>,
    niches: Vec<Niche>,
    /// Mẫu agent, theo thứ tự app.
    templates: Vec<&'static AgentTemplate>,
    /// Công cụ agent, theo thứ tự app.
    tools: Vec<Arc<dyn AgentTool>>,
}

impl std::fmt::Debug for Catalog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list()
            .entries(self.manifests().map(|m| m.id))
            .finish()
    }
}

/// Id app không có trong danh mục.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownApp(pub String);

impl Catalog {
    /// Kiểm danh mục; sai → panic (lỗi lập trình, phải sửa trước khi chạy).
    pub fn new(apps: Vec<Arc<dyn App>>, niches: Vec<Niche>) -> Self {
        let manifests: HashMap<&str, &AppManifest> = apps
            .iter()
            .map(|a| (a.manifest().id, a.manifest()))
            .collect();
        assert_eq!(manifests.len(), apps.len(), "danh mục app: trùng id app");

        let mut menu_keys = HashSet::new();
        for m in manifests.values() {
            for dep in m.depends_on {
                let dep_m = manifests
                    .get(dep)
                    .unwrap_or_else(|| panic!("app {}: phụ thuộc app không có: {dep}", m.id));
                assert!(
                    !m.core || dep_m.core,
                    "app lõi {} không được phụ thuộc app không lõi {dep}",
                    m.id
                );
            }
            for menu in m.menus {
                assert!(
                    menu_keys.insert(menu.key),
                    "danh mục app: trùng menu {}",
                    menu.key
                );
            }
        }

        // Sắp theo phụ thuộc (DFS), giữ thứ tự đăng ký khi không ràng buộc; gặp vòng → panic.
        let mut ordered: Vec<Arc<dyn App>> = Vec::with_capacity(apps.len());
        let mut state: HashMap<&str, bool> = HashMap::new(); // false = đang thăm, true = xong
        fn visit(
            id: &'static str,
            all: &[Arc<dyn App>],
            state: &mut HashMap<&'static str, bool>,
            out: &mut Vec<Arc<dyn App>>,
        ) {
            match state.get(id) {
                Some(true) => return,
                Some(false) => panic!("danh mục app: phụ thuộc vòng qua {id}"),
                None => {}
            }
            state.insert(id, false);
            let app = all
                .iter()
                .find(|a| a.manifest().id == id)
                .expect("đã kiểm ở trên");
            for dep in app.manifest().depends_on {
                visit(dep, all, state, out);
            }
            state.insert(id, true);
            out.push(app.clone());
        }
        for a in &apps {
            visit(a.manifest().id, &apps, &mut state, &mut ordered);
        }

        let by_id = ordered
            .iter()
            .enumerate()
            .map(|(i, a)| (a.manifest().id, i))
            .collect();
        let mut menus: Vec<_> = apps
            .iter()
            .flat_map(|a| a.manifest().menus.iter().map(|m| (a.manifest(), m)))
            .collect();
        menus.sort_by_key(|(a, _)| a.core); // sắp ổn định: app nghiệp vụ trước, giữ thứ tự đăng ký

        let mut niche_keys = HashSet::new();
        for n in &niches {
            assert!(niche_keys.insert(n.key), "trùng ngách {}", n.key);
            for id in n.apps {
                assert!(
                    manifests.contains_key(id),
                    "ngách {}: app không có: {id}",
                    n.key
                );
            }
        }

        let (templates, tools) = agent_parts(&ordered);

        Self {
            apps: ordered,
            by_id,
            menus,
            niches,
            templates,
            tools,
        }
    }

    /// Mọi app, theo thứ tự phụ thuộc.
    pub fn apps(&self) -> impl Iterator<Item = &dyn App> + '_ {
        self.apps.iter().map(|a| a.as_ref())
    }

    pub fn templates(&self) -> impl Iterator<Item = &'static AgentTemplate> + '_ {
        self.templates.iter().copied()
    }

    pub fn template(&self, key: &str) -> Option<&'static AgentTemplate> {
        self.templates().find(|t| t.key == key)
    }

    pub fn tool(&self, key: &str) -> Option<&dyn AgentTool> {
        self.tools
            .iter()
            .find(|t| t.key() == key)
            .map(|t| t.as_ref())
    }

    /// Mọi app, theo thứ tự phụ thuộc.
    pub fn manifests(&self) -> impl Iterator<Item = &'static AppManifest> + '_ {
        self.apps.iter().map(|a| a.manifest())
    }

    pub fn app(&self, id: &str) -> Option<&dyn App> {
        self.by_id.get(id).map(|&i| self.apps[i].as_ref())
    }

    pub fn manifest(&self, id: &str) -> Option<&'static AppManifest> {
        self.app(id).map(|a| a.manifest())
    }

    pub fn core_ids(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.manifests().filter(|m| m.core).map(|m| m.id)
    }

    /// Mọi menu (app nghiệp vụ trước, app lõi sau) kèm app khai báo nó.
    pub fn menus(&self) -> impl Iterator<Item = (&'static AppManifest, &'static Menu)> + '_ {
        self.menus.iter().copied()
    }

    pub fn menu(&self, key: &str) -> Option<(&'static AppManifest, &'static Menu)> {
        self.menus().find(|(_, m)| m.key == key)
    }

    pub fn niches(&self) -> &[Niche] {
        &self.niches
    }

    pub fn niche(&self, key: &str) -> Option<&Niche> {
        self.niches.iter().find(|n| n.key == key)
    }

    /// `ids` + mọi app chúng cần (đệ quy), theo thứ tự cài: app được cần đứng trước.
    pub fn with_dependencies<'s>(
        &self,
        ids: impl IntoIterator<Item = &'s str>,
    ) -> Result<Vec<&'static str>, UnknownApp> {
        let mut wanted = HashSet::new();
        let mut stack: Vec<&'static str> = Vec::new();
        for id in ids {
            let m = self.manifest(id).ok_or_else(|| UnknownApp(id.to_owned()))?;
            stack.push(m.id);
        }
        while let Some(id) = stack.pop() {
            if wanted.insert(id) {
                stack.extend(self.manifest(id).expect("đã kiểm").depends_on);
            }
        }
        Ok(self
            .manifests()
            .map(|m| m.id)
            .filter(|id| wanted.contains(id))
            .collect())
    }

    /// App đang bật (theo `enabled`) cần `id`, trực tiếp hoặc gián tiếp. Rỗng = tắt `id` được.
    pub fn dependents(
        &self,
        id: &str,
        enabled: impl Fn(&str) -> bool,
    ) -> Vec<&'static AppManifest> {
        self.manifests()
            .filter(|m| m.id != id && enabled(m.id))
            .filter(|m| {
                self.with_dependencies([m.id])
                    .is_ok_and(|deps| deps.contains(&id))
            })
            .collect()
    }
}

/// Gom mẫu agent + công cụ của mọi app, kiểm: đúng app khai báo, không trùng, tên công cụ hợp lệ,
/// công cụ của mẫu có thật và thuộc app của mẫu / app nó cần / app lõi. Sai → panic.
fn agent_parts(apps: &[Arc<dyn App>]) -> (Vec<&'static AgentTemplate>, Vec<Arc<dyn AgentTool>>) {
    let mut tools: Vec<Arc<dyn AgentTool>> = Vec::new();
    for a in apps {
        for t in a.tools() {
            let key = t.key();
            assert_eq!(t.app_id(), a.manifest().id, "công cụ {key}: sai app");
            assert!(
                !key.is_empty()
                    && key
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_'),
                "công cụ {key}: tên chỉ gồm a-z, 0-9, _"
            );
            assert!(tools.iter().all(|x| x.key() != key), "trùng công cụ {key}");
            tools.push(t);
        }
    }
    let manifest = |id: &str| apps.iter().map(|a| a.manifest()).find(|m| m.id == id);
    let mut templates: Vec<&'static AgentTemplate> = Vec::new();
    for a in apps {
        let m = a.manifest();
        for t in a.agent_templates() {
            assert_eq!(t.app_id, m.id, "mẫu agent {}: sai app", t.key);
            assert!(
                templates.iter().all(|x| x.key != t.key),
                "trùng mẫu agent {}",
                t.key
            );
            for key in t.tools {
                let tool = tools
                    .iter()
                    .find(|x| x.key() == *key)
                    .unwrap_or_else(|| panic!("mẫu agent {}: công cụ không có: {key}", t.key));
                let owner = manifest(tool.app_id()).expect("đã kiểm");
                assert!(
                    owner.id == m.id || owner.core || m.depends_on.contains(&owner.id),
                    "mẫu agent {}: công cụ {key} thuộc app {} mà app {} không cần",
                    t.key,
                    owner.id,
                    m.id
                );
            }
            templates.push(t);
        }
    }
    (templates, tools)
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn app(
        id: &'static str,
        core: bool,
        depends_on: &'static [&'static str],
        menus: &'static [Menu],
    ) -> AppManifest {
        AppManifest {
            id,
            name: id,
            summary: "",
            description_md: "",
            category: if core {
                Category::Core
            } else {
                Category::Sales
            },
            core,
            depends_on,
            menus,
        }
    }

    const fn menu(key: &'static str) -> Menu {
        Menu {
            key,
            label: key,
            owner_only: false,
        }
    }

    static TEAM: AppManifest = app("core.team", true, &[], &[menu("team")]);
    static PRODUCTS: AppManifest = app("products", false, &[], &[menu("products")]);
    static ORDERS: AppManifest = app("orders", false, &["products"], &[menu("orders")]);
    static SHIPPING: AppManifest = app("shipping", false, &["orders"], &[]);

    fn catalog(apps: &[&'static AppManifest]) -> Catalog {
        Catalog::new(
            apps.iter()
                .map(|m| Arc::new(Declared(m)) as Arc<dyn App>)
                .collect(),
            vec![],
        )
    }

    #[test]
    fn dependencies_come_first() {
        // Đăng ký ngược thứ tự phụ thuộc vẫn sắp đúng.
        let c = catalog(&[&SHIPPING, &TEAM, &ORDERS, &PRODUCTS]);
        assert_eq!(
            c.with_dependencies(["shipping"]).unwrap(),
            ["products", "orders", "shipping"]
        );
        assert_eq!(c.with_dependencies(["products"]).unwrap(), ["products"]);
        assert_eq!(
            c.with_dependencies(["nope"]),
            Err(UnknownApp("nope".into()))
        );
        assert_eq!(c.core_ids().collect::<Vec<_>>(), ["core.team"]);
    }

    #[test]
    fn dependents_only_counts_enabled_apps() {
        let c = catalog(&[&TEAM, &PRODUCTS, &ORDERS, &SHIPPING]);
        let ids = |v: Vec<&AppManifest>| v.into_iter().map(|m| m.id).collect::<Vec<_>>();
        assert_eq!(
            ids(c.dependents("products", |_| true)),
            ["orders", "shipping"]
        );
        assert_eq!(
            ids(c.dependents("products", |id| id == "shipping")),
            ["shipping"]
        );
        assert!(c.dependents("products", |id| id == "products").is_empty());
    }

    #[test]
    fn business_menus_come_before_core_menus() {
        let c = catalog(&[&TEAM, &PRODUCTS, &ORDERS]);
        let keys: Vec<_> = c.menus().map(|(_, m)| m.key).collect();
        assert_eq!(keys, ["products", "orders", "team"]);
        assert_eq!(c.menu("orders").unwrap().0.id, "orders");
    }

    #[test]
    #[should_panic(expected = "phụ thuộc vòng")]
    fn cycles_are_rejected() {
        static A: AppManifest = app("a", false, &["b"], &[]);
        static B: AppManifest = app("b", false, &["a"], &[]);
        catalog(&[&A, &B]);
    }

    #[test]
    #[should_panic(expected = "phụ thuộc app không có")]
    fn missing_dependency_is_rejected() {
        catalog(&[&ORDERS]);
    }

    #[test]
    #[should_panic(expected = "trùng menu")]
    fn duplicate_menu_is_rejected() {
        static OTHER: AppManifest = app("other", false, &[], &[menu("team")]);
        catalog(&[&TEAM, &OTHER]);
    }

    #[test]
    #[should_panic(expected = "không được phụ thuộc app không lõi")]
    fn core_app_cannot_need_optional_app() {
        static CORE: AppManifest = app("core.x", true, &["products"], &[]);
        catalog(&[&PRODUCTS, &CORE]);
    }
}

#[cfg(test)]
mod agent_tests {
    use super::*;
    use serde_json::{Value, json};

    struct Tool(&'static str, &'static str);

    impl AgentTool for Tool {
        fn key(&self) -> &'static str {
            self.0
        }
        fn label(&self) -> &'static str {
            self.0
        }
        fn app_id(&self) -> &'static str {
            self.1
        }
        fn menu(&self) -> Option<&'static str> {
            None
        }
        fn writes(&self) -> bool {
            false
        }
        fn schema(&self) -> ToolSchema {
            ToolSchema {
                description: "",
                parameters: json!({}),
            }
        }
        fn call<'a>(
            &'a self,
            _: &'a mut PgConnection,
            _: &'a ToolCtx,
            _: Value,
        ) -> BoxFuture<'a, ApiResult<ToolOutput>> {
            Box::pin(async { Ok(ToolOutput::Data(json!({}))) })
        }
    }

    struct WithAgents {
        m: &'static AppManifest,
        templates: &'static [AgentTemplate],
        tools: Vec<(&'static str, &'static str)>,
    }

    impl App for WithAgents {
        fn manifest(&self) -> &'static AppManifest {
            self.m
        }
        fn agent_templates(&self) -> &'static [AgentTemplate] {
            self.templates
        }
        fn tools(&self) -> Vec<Arc<dyn AgentTool>> {
            self.tools
                .iter()
                .map(|(k, a)| Arc::new(Tool(k, a)) as Arc<dyn AgentTool>)
                .collect()
        }
    }

    static A: AppManifest = AppManifest {
        id: "a",
        name: "A",
        summary: "",
        description_md: "",
        category: Category::Sales,
        core: false,
        depends_on: &[],
        menus: &[],
    };
    static B: AppManifest = AppManifest {
        id: "b",
        name: "B",
        summary: "",
        description_md: "",
        category: Category::Sales,
        core: false,
        depends_on: &[],
        menus: &[],
    };

    const fn template(tools: &'static [&'static str]) -> AgentTemplate {
        AgentTemplate {
            key: "b.helper",
            app_id: "b",
            name: "",
            description: "",
            sources: &[],
            tools,
            base_prompt: "",
            default_autonomy: Autonomy::Draft,
        }
    }

    fn build(tools_of_b: &'static [&'static str]) -> Catalog {
        let templates: &'static [AgentTemplate] = Box::leak(Box::new([template(tools_of_b)]));
        Catalog::new(
            vec![
                Arc::new(WithAgents {
                    m: &A,
                    templates: &[],
                    tools: vec![("a_tool", "a")],
                }),
                Arc::new(WithAgents {
                    m: &B,
                    templates,
                    tools: vec![("b_tool", "b")],
                }),
            ],
            vec![],
        )
    }

    #[test]
    fn templates_and_tools_are_registered() {
        let c = build(&["b_tool"]);
        assert_eq!(c.template("b.helper").unwrap().tools, ["b_tool"]);
        assert_eq!(c.tool("a_tool").unwrap().app_id(), "a");
        assert!(c.tool("khong_co").is_none());
    }

    #[test]
    #[should_panic(expected = "công cụ không có")]
    fn template_tool_must_exist() {
        build(&["khong_co"]);
    }

    #[test]
    #[should_panic(expected = "mà app b không cần")]
    fn template_cannot_use_tools_of_unrelated_apps() {
        build(&["a_tool"]);
    }
}
