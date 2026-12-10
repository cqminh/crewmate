//! Chuỗi, chi nhánh, thành viên, quyền. Đặc tả: `docs/09-core.md` mục 4–6.
//!
//! Cách ly dữ liệu giữa các chuỗi:
//! - route trong chuỗi khai báo `Access::Chain` (đường dẫn `/chains/{chain_id}/…`);
//! - middleware [`resolve_chain`] kiểm thành viên → [`ChainCtx`]; không phải thành viên → 404;
//! - handler chỉ lấy `chain_id` từ `ChainCtx`, mọi truy vấn có `chain_id`;
//! - bảng con nối bảng cha bằng khoá ngoại kép `(chain_id, x_id)`.

mod access;
pub mod branch_tool;
mod branches;
mod chain_audit;
mod chains;
pub mod core_apps;
mod ctx;
mod installs;
mod invitations;
mod mails;
mod members;
mod roles;
pub mod validate;

use std::sync::Arc;

use axum::{
    extract::FromRef,
    routing::{delete, get, patch, post},
};
use crewmate_apps::Catalog;
use crewmate_identity::{Access, ApiRouter};
use crewmate_kernel::mail::Mailer;
use sqlx::{PgPool, migrate::Migrator};
use utoipa::OpenApi;

pub use access::{Permission, Scope, clear as clear_access};
pub use branches::{BranchInput, BranchStatus, BranchView};
pub use chain_audit::{ChainAuditEntry, ChainAuditPage};
pub use chains::{
    ChainDetail, ChainStatus, ChainSummary, CreateChainInput, MenuView, MyMembership,
    UpdateChainInput,
};
pub use crewmate_apps::Level;
pub use ctx::{ChainCtx, Grants, chain_locked, member_grants, resolve_chain};
pub use installs::{AppStatus, AppsChanged, ChainAppView};
pub use invitations::{
    AcceptedInvitation, CreateInvitationInput, InvitationPreview, InvitationStatus, InvitationView,
    SentInvitation,
};
pub use members::snapshot as access_snapshot;
pub use members::{MemberKind, MemberStatus, MemberView, UpdateMemberInput};
pub use roles::{RoleInput, RoleView};
pub use validate::DayHours;

pub static MIGRATOR: Migrator = sqlx::migrate!("./migrations");

/// Dịch vụ chuỗi / thành viên, gắn vào state của server.
#[derive(Clone)]
pub struct Org(Arc<Inner>);

struct Inner {
    db: PgPool,
    mailer: Arc<Mailer>,
    /// Địa chỉ web để chèn link vào email (trống khi dev chưa có).
    app_url: Option<String>,
    catalog: Arc<Catalog>,
}

impl Org {
    pub fn new(
        db: PgPool,
        mailer: Arc<Mailer>,
        app_url: Option<String>,
        catalog: Arc<Catalog>,
    ) -> Self {
        Self(Arc::new(Inner {
            db,
            mailer,
            app_url,
            catalog,
        }))
    }

    /// Danh mục app + ngách của cả hệ thống.
    pub fn catalog(&self) -> &Arc<Catalog> {
        &self.0.catalog
    }

    pub fn db(&self) -> &PgPool {
        &self.0.db
    }

    fn mailer(&self) -> &Arc<Mailer> {
        &self.0.mailer
    }

    fn app_url(&self) -> Option<&str> {
        self.0.app_url.as_deref()
    }
}

pub fn routes<S>() -> ApiRouter<S>
where
    S: Clone + Send + Sync + 'static,
    Org: FromRef<S>,
{
    ApiRouter::new()
        .route("/niches", Access::User, get(installs::list_niches))
        .route("/apps", Access::User, get(installs::list_apps))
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
            patch(branches::update_branch),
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
        .route(
            "/chains/{chain_id}/audit",
            Access::Chain,
            get(chain_audit::list_chain_audit),
        )
        .route(
            "/chains/{chain_id}/apps",
            Access::Chain,
            get(installs::list_chain_apps),
        )
        .route(
            "/chains/{chain_id}/apps/{app_id}/install",
            Access::Chain,
            post(installs::install_app),
        )
        .route(
            "/chains/{chain_id}/apps/{app_id}/disable",
            Access::Chain,
            post(installs::disable_app),
        )
        .route(
            "/chains/{chain_id}/members",
            Access::Chain,
            get(members::list_members),
        )
        .route(
            "/chains/{chain_id}/members/{member_id}",
            Access::Chain,
            patch(members::update_member).delete(members::remove_member),
        )
        .route(
            "/chains/{chain_id}/invitations",
            Access::Chain,
            get(invitations::list_invitations).post(invitations::create_invitation),
        )
        .route(
            "/chains/{chain_id}/invitations/{invitation_id}",
            Access::Chain,
            delete(invitations::revoke_invitation),
        )
        .route(
            "/chains/{chain_id}/invitations/{invitation_id}/resend",
            Access::Chain,
            post(invitations::resend_invitation),
        )
        .route(
            "/chains/{chain_id}/roles",
            Access::Chain,
            get(roles::list_roles).post(roles::create_role),
        )
        .route(
            "/chains/{chain_id}/roles/{role_id}",
            Access::Chain,
            patch(roles::update_role).delete(roles::delete_role),
        )
        .route(
            "/invitations/{token}",
            Access::Public,
            get(invitations::preview_invitation),
        )
        .route(
            "/me/invitations",
            Access::User,
            get(invitations::my_invitations),
        )
        .route(
            "/me/invitations/{invitation_id}/accept",
            Access::User,
            post(invitations::accept_invitation),
        )
        .route(
            "/me/invitations/{invitation_id}/decline",
            Access::User,
            post(invitations::decline_invitation),
        )
}

#[derive(OpenApi)]
#[openapi(
    paths(
        installs::list_niches,
        installs::list_apps,
        installs::list_chain_apps,
        installs::install_app,
        installs::disable_app,
        chains::list_chains,
        chains::create_chain,
        chains::get_chain,
        chains::update_chain,
        branches::list_branches,
        branches::create_branch,
        branches::update_branch,
        branches::close_branch,
        branches::reopen_branch,
        members::list_members,
        members::update_member,
        members::remove_member,
        invitations::list_invitations,
        invitations::create_invitation,
        invitations::resend_invitation,
        invitations::revoke_invitation,
        invitations::preview_invitation,
        invitations::my_invitations,
        invitations::accept_invitation,
        invitations::decline_invitation,
        roles::list_roles,
        roles::create_role,
        roles::update_role,
        roles::delete_role,
        chain_audit::list_chain_audit,
    ),
    tags((name = "org", description = "Doanh nghiệp, chi nhánh, thành viên, quyền"))
)]
pub struct ApiDoc;
