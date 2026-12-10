//! Tri thức: thư mục → tài liệu (FAQ / chính sách / thông tin) → đoạn để tìm kiếm.
//! Đặc tả: `docs/09-core.md` mục 10.
//!
//! - Lưu tài liệu → cắt đoạn ([`chunk`]) → Postgres tự tính `tsvector` + chữ bỏ dấu (cột sinh).
//! - Tìm = full-text (khớp bất kỳ từ nào, xếp theo độ khớp) + trigram (gõ sai / thiếu dấu).
//! - Agent tìm qua [`search`] với các thư mục được gán (phần agent).
//! - Quyền: menu `knowledge` (xem / sửa). Mọi truy vấn có `chain_id` lấy từ `ChainCtx`.

pub mod chunk;
mod handlers;
mod search;
pub mod tool;

use std::sync::Arc;

use axum::{
    extract::FromRef,
    routing::{get, patch},
};
use crewmate_apps::{AgentTool, App, AppManifest, BoxFuture, Category, InstallCtx, Menu};
use crewmate_identity::{Access, ApiRouter};
use crewmate_kernel::{ApiResult, define_id};
use sqlx::{PgConnection, PgPool, migrate::Migrator};
use utoipa::OpenApi;

pub use handlers::{DocInput, DocKind, DocSummary, DocView, FolderInput, FolderView};
pub use search::{SearchHit, search};

pub static MIGRATOR: Migrator = sqlx::migrate!("./migrations");

define_id!(
    /// Thư mục tri thức.
    FolderId
);
define_id!(
    /// Tài liệu tri thức.
    DocId
);

pub const APP_ID: &str = "core.knowledge";
/// Menu phân quyền của tri thức.
pub const MENU: &str = "knowledge";
/// Thư mục tạo sẵn khi cài.
pub const DEFAULT_FOLDER: &str = "Chung";

static MANIFEST: AppManifest = AppManifest {
    id: APP_ID,
    name: "Tri thức",
    summary: "Thư mục + tài liệu (FAQ, chính sách, thông tin doanh nghiệp) để agent tra cứu.",
    description_md: "Gõ / dán hoặc tải file .txt / .md. Mỗi tài liệu tối đa 50.000 ký tự.\n\n\
        Agent chỉ đọc các thư mục được gán cho nó, và chỉ trả lời theo tri thức có căn cứ.",
    category: Category::Core,
    core: true,
    depends_on: &[],
    menus: &[Menu {
        key: MENU,
        label: "Tri thức",
        owner_only: false,
    }],
};

struct KnowledgeApp;

impl App for KnowledgeApp {
    fn manifest(&self) -> &'static AppManifest {
        &MANIFEST
    }

    /// Tạo thư mục "Chung". Chạy lại không tạo trùng.
    fn on_install<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        ctx: &'a InstallCtx,
    ) -> BoxFuture<'a, ApiResult<()>> {
        Box::pin(async move {
            sqlx::query(
                "INSERT INTO knowledge_folders (id, chain_id, name) VALUES ($1, $2, $3)
                 ON CONFLICT (chain_id, lower(name)) DO NOTHING",
            )
            .bind(FolderId::new())
            .bind(ctx.chain_id)
            .bind(DEFAULT_FOLDER)
            .execute(conn)
            .await?;
            Ok(())
        })
    }

    fn tools(&self) -> Vec<Arc<dyn AgentTool>> {
        vec![Arc::new(tool::SearchTool)]
    }
}

pub fn apps() -> Vec<Arc<dyn App>> {
    vec![Arc::new(KnowledgeApp)]
}

#[derive(Clone)]
pub struct Knowledge(Arc<PgPool>);

impl Knowledge {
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
    Knowledge: FromRef<S>,
{
    ApiRouter::new()
        .route(
            "/chains/{chain_id}/knowledge/folders",
            Access::Chain,
            get(handlers::list_folders).post(handlers::create_folder),
        )
        .route(
            "/chains/{chain_id}/knowledge/folders/{folder_id}",
            Access::Chain,
            patch(handlers::rename_folder).delete(handlers::delete_folder),
        )
        .route(
            "/chains/{chain_id}/knowledge/docs",
            Access::Chain,
            get(handlers::list_docs).post(handlers::create_doc),
        )
        .route(
            "/chains/{chain_id}/knowledge/docs/{doc_id}",
            Access::Chain,
            get(handlers::get_doc)
                .patch(handlers::update_doc)
                .delete(handlers::delete_doc),
        )
        .route(
            "/chains/{chain_id}/knowledge/search",
            Access::Chain,
            get(search::search_handler),
        )
}

#[derive(OpenApi)]
#[openapi(
    paths(
        handlers::list_folders,
        handlers::create_folder,
        handlers::rename_folder,
        handlers::delete_folder,
        handlers::list_docs,
        handlers::create_doc,
        handlers::get_doc,
        handlers::update_doc,
        handlers::delete_doc,
        search::search_handler,
    ),
    tags((name = "knowledge", description = "Tri thức: thư mục, tài liệu, tìm kiếm"))
)]
pub struct ApiDoc;
