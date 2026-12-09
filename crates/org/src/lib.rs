//! Chuỗi, chi nhánh, thành viên, quyền. Đặc tả: `docs/09-core.md` mục 4–6.
//!
//! Cách ly dữ liệu giữa các chuỗi:
//! - route trong chuỗi khai báo `Access::Chain` (đường dẫn `/chains/{chain_id}/…`);
//! - middleware [`resolve_chain`] kiểm thành viên → [`ChainCtx`]; không phải thành viên → 404;
//! - handler chỉ lấy `chain_id` từ `ChainCtx`, mọi truy vấn có `chain_id`;
//! - bảng con nối bảng cha bằng khoá ngoại kép `(chain_id, x_id)`.

mod branches;
mod chains;
mod ctx;
pub mod menu;
pub mod niche;
mod validate;

use axum::{
    extract::FromRef,
    routing::{get, post},
};
use crewmate_identity::{Access, ApiRouter};
use sqlx::{PgPool, migrate::Migrator};
use utoipa::OpenApi;

pub use branches::{BranchInput, BranchStatus, BranchView};
pub use chains::{
    ChainDetail, ChainStatus, ChainSummary, CreateChainInput, MenuView, MyMembership,
    PermissionView, UpdateChainInput,
};
pub use ctx::{ChainCtx, Level, chain_locked, resolve_chain};
pub use validate::DayHours;

pub static MIGRATOR: Migrator = sqlx::migrate!("./migrations");

/// Dịch vụ chuỗi / thành viên, gắn vào state của server.
#[derive(Clone)]
pub struct Org {
    db: PgPool,
}

impl Org {
    pub fn new(db: PgPool) -> Self {
        Self { db }
    }

    pub fn db(&self) -> &PgPool {
        &self.db
    }
}

pub fn routes<S>() -> ApiRouter<S>
where
    S: Clone + Send + Sync + 'static,
    Org: FromRef<S>,
{
    ApiRouter::new()
        .route("/niches", Access::User, get(chains::list_niches))
        .route(
            "/chains",
            Access::User,
            get(chains::list_chains).post(chains::create_chain),
        )
        .route(
            "/chains/{chain_id}",
            Access::Chain,
            get(chains::get_chain).patch(chains::update_chain),
        )
        .route(
            "/chains/{chain_id}/branches",
            Access::Chain,
            get(branches::list_branches).post(branches::create_branch),
        )
        .route(
            "/chains/{chain_id}/branches/{branch_id}",
            Access::Chain,
            axum::routing::patch(branches::update_branch),
        )
        .route(
            "/chains/{chain_id}/branches/{branch_id}/close",
            Access::Chain,
            post(branches::close_branch),
        )
        .route(
            "/chains/{chain_id}/branches/{branch_id}/reopen",
            Access::Chain,
            post(branches::reopen_branch),
        )
}

#[derive(OpenApi)]
#[openapi(
    paths(
        chains::list_niches,
        chains::list_chains,
        chains::create_chain,
        chains::get_chain,
        chains::update_chain,
        branches::list_branches,
        branches::create_branch,
        branches::update_branch,
        branches::close_branch,
        branches::reopen_branch,
    ),
    tags((name = "org", description = "Chuỗi, chi nhánh, thành viên, quyền"))
)]
pub struct ApiDoc;
