//! Hộp thư nội bộ: luồng giữa các thành viên của doanh nghiệp. Đặc tả: `docs/08-doi-ngu-hop-thu-noi-bo.md`.
//!
//! - Loại luồng: **tin nhắn** (người ↔ người), **việc được giao** (người / agent giao cho người),
//!   **cảnh báo** (hệ thống). Duyệt nháp thêm sau khi có kênh.
//! - **Chỉ người tham gia thấy luồng** — kể cả chủ doanh nghiệp (chốt 10/12/2026). Không phải
//!   người tham gia → 404. Admin hệ thống không có route đọc.
//! - Không phải menu phân quyền: mọi thành viên đều có hộp thư của mình.
//! - Thời gian thực: mỗi thay đổi `publish` tín hiệu `threads` lên [`Bus`], luồng SSE
//!   `GET /chains/{id}/events` chuyển cho đúng người; web nhận rồi đọc lại qua API.
//! - Crate khác tạo luồng qua [`post`] (vd agent chuyển việc cho người, agent hết hạn mức).

mod events;
mod handlers;

use std::sync::Arc;

use axum::{
    extract::FromRef,
    routing::{get, post as post_route},
};
use crewmate_identity::{Access, ApiRouter};
use crewmate_kernel::{
    ApiResult, define_id,
    events::{Bus, Notice},
    ids::{ChainId, MemberId},
};
use sqlx::{PgConnection, PgPool, migrate::Migrator};
use utoipa::OpenApi;

pub use handlers::{
    MessageView, NewThreadInput, Participant, ThreadDetail, ThreadKind, ThreadPriority,
    ThreadStatus, ThreadSummary,
};

pub static MIGRATOR: Migrator = sqlx::migrate!("./migrations");

define_id!(
    /// Luồng trong Hộp thư nội bộ.
    ThreadId
);
define_id!(
    /// 1 tin trong luồng.
    MessageId
);

/// Tên tín hiệu SSE của Hộp thư nội bộ.
pub const TOPIC: &str = "threads";

#[derive(Clone)]
pub struct Threads(Arc<Inner>);

struct Inner {
    db: PgPool,
    bus: Bus,
}

impl Threads {
    pub fn new(db: PgPool, bus: Bus) -> Self {
        Self(Arc::new(Inner { db, bus }))
    }

    fn db(&self) -> &PgPool {
        &self.0.db
    }

    pub fn bus(&self) -> &Bus {
        &self.0.bus
    }

    /// Báo những người tham gia luồng là luồng vừa đổi.
    pub(crate) fn notify(&self, chain_id: ChainId, thread_id: ThreadId, members: Vec<MemberId>) {
        self.bus().publish(Notice {
            chain_id,
            members,
            topic: TOPIC,
            id: Some(thread_id.0),
        });
    }
}

/// Luồng do hệ thống / agent tạo (không qua API của người).
pub struct SystemThread {
    pub kind: ThreadKind,
    pub subject: String,
    pub body: String,
    pub priority: ThreadPriority,
    /// Agent tạo; `None` = hệ thống.
    pub author: Option<MemberId>,
    /// Người nhận (người phụ trách việc). `None` hoặc không còn hoạt động → chủ doanh nghiệp.
    pub assignee: Option<MemberId>,
    /// Đối tượng gốc, vd `("agent_run", id)`.
    pub reference: Option<(&'static str, String)>,
}

/// Tạo luồng trong transaction của bên gọi. Gọi [`Threads::announce`] sau khi commit để báo người nhận.
pub async fn post(
    conn: &mut PgConnection,
    chain_id: ChainId,
    thread: SystemThread,
) -> ApiResult<(ThreadId, Vec<MemberId>)> {
    handlers::insert_system(conn, chain_id, thread).await
}

impl Threads {
    /// Báo người nhận sau khi transaction tạo luồng đã commit.
    pub fn announce(&self, chain_id: ChainId, created: &(ThreadId, Vec<MemberId>)) {
        self.notify(chain_id, created.0, created.1.clone());
    }
}

pub fn routes<S>() -> ApiRouter<S>
where
    S: Clone + Send + Sync + 'static,
    Threads: FromRef<S>,
{
    ApiRouter::new()
        .route(
            "/chains/{chain_id}/threads",
            Access::Chain,
            get(handlers::list_threads).post(handlers::create_thread),
        )
        .route(
            "/chains/{chain_id}/threads/unread",
            Access::Chain,
            get(handlers::unread_count),
        )
        .route(
            "/chains/{chain_id}/threads/recipients",
            Access::Chain,
            get(handlers::recipients),
        )
        .route(
            "/chains/{chain_id}/threads/{thread_id}",
            Access::Chain,
            get(handlers::get_thread),
        )
        .route(
            "/chains/{chain_id}/threads/{thread_id}/messages",
            Access::Chain,
            post_route(handlers::reply),
        )
        .route(
            "/chains/{chain_id}/threads/{thread_id}/read",
            Access::Chain,
            post_route(handlers::mark_read),
        )
        .route(
            "/chains/{chain_id}/threads/{thread_id}/done",
            Access::Chain,
            post_route(handlers::mark_done),
        )
        .route(
            "/chains/{chain_id}/threads/{thread_id}/reopen",
            Access::Chain,
            post_route(handlers::reopen),
        )
        .route(
            "/chains/{chain_id}/threads/{thread_id}/assign",
            Access::Chain,
            post_route(handlers::assign),
        )
        .route(
            "/chains/{chain_id}/events",
            Access::Chain,
            get(events::stream),
        )
}

#[derive(OpenApi)]
#[openapi(
    paths(
        handlers::list_threads,
        handlers::create_thread,
        handlers::unread_count,
        handlers::recipients,
        handlers::get_thread,
        handlers::reply,
        handlers::mark_read,
        handlers::mark_done,
        handlers::reopen,
        handlers::assign,
        events::stream,
    ),
    tags((name = "threads", description = "Hộp thư nội bộ: tin nhắn, việc được giao, cảnh báo"))
)]
pub struct ApiDoc;
