//! Agent: tạo từ mẫu của app, gắn nhân cách + tri thức + quyền, vòng chạy gọi LLM + công cụ, Chạy thử.
//! Đặc tả: `docs/09-core.md` mục 9.
//!
//! - Agent là thành viên `kind=agent` của chuỗi: phạm vi chi nhánh, quyền menu, người phụ trách, trạng thái
//!   dùng chung bảng với nhân viên (`members`…); phần riêng ở bảng `agents`.
//! - Công cụ dùng được = công cụ của mẫu ∩ app đang bật ∩ quyền của agent (kiểm qua `org::Grants`),
//!   tính lại mỗi lượt: tắt app / bớt quyền có tác dụng ngay.
//! - Lấy LLM chỉ qua `Ai::acquire`; không có → không gọi LLM, chuyển người.
//! - Tạo / xoá / đổi quyền: chỉ chủ chuỗi. Người phụ trách có quyền menu Agent `sửa`: bật / dừng, nhân cách,
//!   tri thức, tự chủ / hạn mức / giờ hoạt động trong trần chủ chuỗi đặt.

mod handlers;
mod model;
mod prompt;
pub mod run;
pub mod sources;

use std::sync::Arc;

use axum::{
    extract::FromRef,
    routing::{get, post, put},
};
use crewmate_apps::{
    AgentTemplate, AgentTool, App, AppManifest, Autonomy, BoxFuture, Catalog, Category, InstallCtx,
    Menu, SourceKind, ToolCtx, ToolOutput, ToolSchema,
};
use crewmate_identity::{Access, ApiRouter};
use crewmate_kernel::ApiResult;
use serde_json::{Value, json};
use sqlx::{PgConnection, PgPool, migrate::Migrator};
use utoipa::OpenApi;

pub use handlers::{AgentRunPage, TemplateView, ToolView};
pub use model::{AgentAccessInput, AgentSettingsInput, AgentView, CreateAgentInput, Persona};
pub use run::{Outcome, RunStep, RunView, TestRunInput, Turn, TurnRole};

pub static MIGRATOR: Migrator = sqlx::migrate!("./migrations");

pub const APP_ID: &str = "core.agents";
/// Menu phân quyền của Agent.
pub const MENU: &str = "agents";
/// Mẫu "Trò chuyện" có sẵn trong core.
pub const CHAT_TEMPLATE: &str = "core.chat";
pub const HANDOFF_TOOL: &str = "handoff";

static MANIFEST: AppManifest = AppManifest {
    id: APP_ID,
    name: "Agent",
    summary: "Tạo agent từ mẫu, gắn tri thức + nhân cách, chạy thử.",
    description_md: "Agent là thành viên của đội ngũ: có tên, quyền chi nhánh × menu, người phụ trách.\n\n\
        Agent tạo xong ở trạng thái tạm dừng: chạy thử trong trang agent rồi mới bật.",
    category: Category::Core,
    core: true,
    depends_on: &[],
    menus: &[Menu {
        key: MENU,
        label: "Agent",
        owner_only: false,
    }],
};

static TEMPLATES: [AgentTemplate; 1] = [AgentTemplate {
    key: CHAT_TEMPLATE,
    app_id: APP_ID,
    name: "Trò chuyện",
    description: "Trả lời khách theo tri thức được gán. Không có căn cứ thì nói chưa có thông tin \
        và chuyển nhân viên.",
    sources: &[SourceKind::CustomerMessage, SourceKind::Test],
    tools: &[
        crewmate_knowledge::tool::KEY,
        crewmate_org::branch_tool::KEY,
        HANDOFF_TOOL,
    ],
    base_prompt: "Bạn trả lời tin nhắn của khách thay mặt doanh nghiệp.\n\
        - Chỉ trả lời dựa trên phần \"Tri thức liên quan\" và kết quả công cụ. Không tự bịa giá, giờ, \
        địa chỉ, chính sách, khuyến mãi.\n\
        - Chưa đủ thông tin thì tìm thêm bằng công cụ knowledge_search (nếu có). Địa chỉ, giờ mở cửa \
        chi nhánh: dùng công cụ branch_info (nếu có), không lấy từ tri thức.\n\
        - Vẫn không có căn cứ, khách cần việc ngoài khả năng của bạn, khách phàn nàn / muốn gặp người thật \
        → gọi công cụ handoff kèm lý do ngắn.\n\
        - Trả lời ngắn gọn, tự nhiên như nhắn tin, 1–3 câu.",
    default_autonomy: Autonomy::Draft,
}];

/// Công cụ `handoff`: chuyển việc cho người thật. Agent không trả lời khách ở lượt đó.
struct HandoffTool;

impl AgentTool for HandoffTool {
    fn key(&self) -> &'static str {
        HANDOFF_TOOL
    }

    fn label(&self) -> &'static str {
        "Chuyển người thật"
    }

    fn app_id(&self) -> &'static str {
        APP_ID
    }

    fn menu(&self) -> Option<&'static str> {
        None
    }

    fn writes(&self) -> bool {
        false
    }

    fn schema(&self) -> ToolSchema {
        ToolSchema {
            description: "Chuyển cuộc trò chuyện cho nhân viên khi không có căn cứ để trả lời, \
                khách phàn nàn hoặc muốn gặp người thật.",
            parameters: json!({
                "type": "object",
                "properties": {
                    "reason": { "type": "string", "description": "Lý do ngắn, cho nhân viên đọc" }
                },
                "required": ["reason"]
            }),
        }
    }

    fn call<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _ctx: &'a ToolCtx,
        args: Value,
    ) -> BoxFuture<'a, ApiResult<ToolOutput>> {
        let reason: String = args["reason"]
            .as_str()
            .unwrap_or_default()
            .trim()
            .chars()
            .take(300)
            .collect();
        Box::pin(async move {
            Ok(ToolOutput::Handoff {
                reason: if reason.is_empty() {
                    "Agent chuyển cho nhân viên.".into()
                } else {
                    reason
                },
            })
        })
    }
}

struct AgentsApp;

impl App for AgentsApp {
    fn manifest(&self) -> &'static AppManifest {
        &MANIFEST
    }

    fn agent_templates(&self) -> &'static [AgentTemplate] {
        &TEMPLATES
    }

    fn tools(&self) -> Vec<Arc<dyn AgentTool>> {
        vec![Arc::new(HandoffTool)]
    }

    /// App bị tắt → agent tạo từ mẫu của app đó tạm dừng. Bật lại app không tự bật agent.
    fn on_app_disabled<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        ctx: &'a InstallCtx,
        catalog: &'a Catalog,
        app_id: &'static str,
    ) -> BoxFuture<'a, ApiResult<()>> {
        Box::pin(async move {
            let keys: Vec<&str> = catalog
                .templates()
                .filter(|t| t.app_id == app_id)
                .map(|t| t.key)
                .collect();
            if keys.is_empty() {
                return Ok(());
            }
            sqlx::query(
                "UPDATE members m SET status = 'paused', updated_at = now()
                 FROM agents a
                 WHERE a.chain_id = $1 AND a.member_id = m.id AND m.chain_id = $1
                   AND m.status = 'active' AND a.template_key = ANY($2)",
            )
            .bind(ctx.chain_id)
            .bind(&keys)
            .execute(conn)
            .await?;
            Ok(())
        })
    }
}

pub fn apps() -> Vec<Arc<dyn App>> {
    vec![Arc::new(AgentsApp)]
}

/// Dịch vụ agent, gắn vào state của server.
#[derive(Clone)]
pub struct Agents(Arc<Inner>);

struct Inner {
    db: PgPool,
    catalog: Arc<Catalog>,
    /// Hộp thư nội bộ: agent chuyển việc cho người / báo hết hạn mức.
    threads: crewmate_threads::Threads,
}

impl Agents {
    pub fn new(db: PgPool, catalog: Arc<Catalog>, threads: crewmate_threads::Threads) -> Self {
        Self(Arc::new(Inner {
            db,
            catalog,
            threads,
        }))
    }

    pub fn threads(&self) -> &crewmate_threads::Threads {
        &self.0.threads
    }

    pub fn db(&self) -> &PgPool {
        &self.0.db
    }

    pub fn catalog(&self) -> &Arc<Catalog> {
        &self.0.catalog
    }
}

pub fn routes<S>() -> ApiRouter<S>
where
    S: Clone + Send + Sync + 'static,
    Agents: FromRef<S>,
    crewmate_ai::Ai: FromRef<S>,
{
    ApiRouter::new()
        .route(
            "/chains/{chain_id}/agent-templates",
            Access::Chain,
            get(handlers::list_templates),
        )
        .route(
            "/chains/{chain_id}/agents",
            Access::Chain,
            get(handlers::list_agents).post(handlers::create_agent),
        )
        .route(
            "/chains/{chain_id}/agents/{agent_id}",
            Access::Chain,
            get(handlers::get_agent)
                .patch(handlers::update_agent)
                .delete(handlers::delete_agent),
        )
        .route(
            "/chains/{chain_id}/agents/{agent_id}/access",
            Access::Chain,
            put(handlers::update_agent_access),
        )
        .route(
            "/chains/{chain_id}/agents/{agent_id}/enable",
            Access::Chain,
            post(handlers::enable_agent),
        )
        .route(
            "/chains/{chain_id}/agents/{agent_id}/pause",
            Access::Chain,
            post(handlers::pause_agent),
        )
        .route(
            "/chains/{chain_id}/agents/{agent_id}/test",
            Access::Chain,
            post(handlers::test_agent),
        )
        .route(
            "/chains/{chain_id}/agents/{agent_id}/runs",
            Access::Chain,
            get(handlers::list_runs),
        )
}

#[derive(OpenApi)]
#[openapi(
    paths(
        handlers::list_templates,
        handlers::list_agents,
        handlers::create_agent,
        handlers::get_agent,
        handlers::update_agent,
        handlers::delete_agent,
        handlers::update_agent_access,
        handlers::enable_agent,
        handlers::pause_agent,
        handlers::test_agent,
        handlers::list_runs,
    ),
    tags((name = "agents", description = "Agent: mẫu, tạo, quản lý, chạy thử, nhật ký"))
)]
pub struct ApiDoc;
