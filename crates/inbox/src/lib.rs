//! Hộp thư khách: tin nhắn + bình luận của khách từ các kênh đã nối (qua Zernio), trả lời tay hoặc agent.
//!
//! - Webhook (crate `channels`) chỉ lưu sự kiện; việc nền ở đây đọc `channel_events` 'pending' mỗi giây
//!   (`FOR UPDATE SKIP LOCKED`), ghi khách / cuộc trò chuyện / tin, báo web qua SSE (chủ đề `conversations`).
//! - **Agent trả lời**: mỗi kênh tối đa 1 agent phụ trách (nguồn việc `channel:{id}`, chỉ chủ doanh nghiệp giao).
//!   Gom tin: khách ngừng nhắn 4 giây (tối đa 25 giây từ tin đầu) mới chạy; tự chủ `auto` → gửi luôn,
//!   `draft` → nháp chờ người duyệt ngay trong cuộc trò chuyện, chuyển người → việc được giao + cờ "Cần người".
//!   Agent chỉ trả lời tin nhắn riêng; bình luận do người trả lời (agent Bình luận làm sau).
//! - **Người trả lời tay** (trong app) hoặc trang gõ trong Facebook → agent dừng ở cuộc đó tới khi bật lại.
//! - **Khung nhắn của Messenger / Instagram**: ≤ 24 giờ từ tin cuối của khách → gửi bình thường;
//!   24 giờ – 7 ngày → chỉ người gửi (thẻ HUMAN_AGENT, kể cả duyệt nháp); quá 7 ngày → không gửi được.
//! - **Tin cũ**: kênh mới nối / nối lại → việc nền lấy tin nhắn + bình luận có từ trước (xem `history`).
//! - Quyền: menu "Hộp thư khách" (xem / sửa). Không theo chi nhánh (kênh gắn với doanh nghiệp).

mod handlers;
mod history;
mod ingest;
mod reply;

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use axum::{
    extract::FromRef,
    routing::{get, post, put},
};
use crewmate_agents::Agents;
use crewmate_ai::Ai;
use crewmate_apps::{App, AppManifest, Category, Menu};
use crewmate_channels::Channels;
use crewmate_identity::{Access, ApiRouter};
use crewmate_kernel::{
    ApiResult, define_id,
    events::{Bus, Notice},
    ids::{ChainId, MemberId},
};
use sqlx::{PgPool, migrate::Migrator};
use utoipa::OpenApi;
use uuid::Uuid;

pub use handlers::{
    ApproveInput, ChannelAgentInput, ChannelAgentView, ConversationDetail, ConversationMessage,
    ConversationPatch, ConversationStatus, ConversationView, ConversationsPage, HistoryView,
    InboxAgentsPage, ReplyWindow, SendInput,
};

pub static MIGRATOR: Migrator = sqlx::migrate!("./migrations");

pub const APP_ID: &str = "core.inbox";
pub const MENU: &str = "conversations";
/// Chủ đề SSE.
pub const TOPIC: &str = "conversations";

define_id!(
    /// 1 cuộc trò chuyện với khách.
    ConversationId
);
define_id!(
    /// Khách (người nhắn / bình luận) trên 1 kênh.
    ContactId
);
define_id!(
    /// 1 tin trong cuộc trò chuyện.
    ConversationMessageId
);

static MANIFEST: AppManifest = AppManifest {
    id: APP_ID,
    name: "Hộp thư khách",
    summary: "Tin nhắn, bình luận của khách từ mọi kênh về một nơi; trả lời tay hoặc để agent trả lời.",
    description_md: "",
    category: Category::Core,
    core: true,
    depends_on: &[],
    menus: &[Menu {
        key: MENU,
        label: "Hộp thư khách",
        owner_only: false,
    }],
};

struct InboxApp;

impl App for InboxApp {
    fn manifest(&self) -> &'static AppManifest {
        &MANIFEST
    }
}

pub fn apps() -> Vec<Arc<dyn App>> {
    vec![Arc::new(InboxApp)]
}

/// Nguồn việc của agent cho 1 kênh.
pub fn source_key(channel_id: Uuid) -> String {
    format!("channel:{channel_id}")
}

#[derive(Clone)]
pub struct Inbox(Arc<Inner>);

struct Inner {
    db: PgPool,
    channels: Channels,
    agents: Agents,
    ai: Ai,
    bus: Bus,
    /// Đang lấy tin cũ của 1 kênh (mỗi tiến trình 1 kênh 1 lúc).
    history_busy: AtomicBool,
}

#[derive(sqlx::FromRow)]
struct EventRow {
    id: Uuid,
    chain_id: ChainId,
    key_id: Uuid,
    event_type: String,
    account_id: Option<String>,
    payload: serde_json::Value,
}

/// Số sự kiện xử lý mỗi lượt.
const BATCH: i64 = 50;

impl Inbox {
    pub fn new(db: PgPool, channels: Channels, agents: Agents, ai: Ai, bus: Bus) -> Self {
        Self(Arc::new(Inner {
            db,
            channels,
            agents,
            ai,
            bus,
            history_busy: AtomicBool::new(false),
        }))
    }

    pub(crate) fn db(&self) -> &PgPool {
        &self.0.db
    }

    pub(crate) fn channels(&self) -> &Channels {
        &self.0.channels
    }

    pub(crate) fn agents(&self) -> &Agents {
        &self.0.agents
    }

    pub(crate) fn ai(&self) -> &Ai {
        &self.0.ai
    }

    /// Báo mọi người đang hoạt động trong doanh nghiệp là cuộc trò chuyện đổi (web tự đọc lại, quyền kiểm ở API).
    pub(crate) async fn announce(&self, chain_id: ChainId, conversation: Option<ConversationId>) {
        let members: Vec<MemberId> = match sqlx::query_scalar(
            "SELECT id FROM members WHERE chain_id = $1 AND kind = 'human' AND status = 'active'",
        )
        .bind(chain_id)
        .fetch_all(self.db())
        .await
        {
            Ok(m) => m,
            Err(e) => {
                tracing::warn!(error = ?e, "không đọc được thành viên để báo hộp thư");
                return;
            }
        };
        self.0.bus.publish(Notice {
            chain_id,
            members,
            topic: TOPIC,
            id: conversation.map(|c| c.0),
        });
    }

    /// Việc nền: xử lý sự kiện mới + agent trả lời cuộc đã gom đủ tin. Mỗi giây 1 lượt.
    pub fn spawn_worker(&self) {
        let this = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(1));
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            let mut n: u64 = 0;
            loop {
                tick.tick().await;
                n += 1;
                if n.is_multiple_of(5) {
                    this.start_history();
                }
                if let Err(e) = this.process_events().await {
                    tracing::warn!(error = ?e, "xử lý sự kiện hộp thư lỗi");
                }
                match this.claim_due(false).await {
                    Ok(due) => {
                        for (chain_id, conv) in due {
                            let inbox = this.clone();
                            tokio::spawn(async move {
                                if let Err(e) = reply::run_agent(&inbox, chain_id, conv).await {
                                    tracing::warn!(error = ?e, "agent trả lời khách lỗi");
                                }
                            });
                        }
                    }
                    Err(e) => tracing::warn!(error = ?e, "lấy cuộc chờ agent lỗi"),
                }
            }
        });
    }

    /// 1 lượt làm ngay (test): xử lý hết sự kiện đang chờ rồi cho agent trả lời mọi cuộc đang gom
    /// (không đợi hết giờ gom), chờ xong.
    pub async fn run_once(&self) -> ApiResult<()> {
        while self.process_events().await? > 0 {}
        for (chain_id, conv) in self.claim_due(true).await? {
            reply::run_agent(self, chain_id, conv).await?;
        }
        Ok(())
    }

    /// Nhận 1 việc lấy tin cũ (nếu đang rảnh) và chạy ở nền.
    fn start_history(&self) {
        if self.0.history_busy.swap(true, Ordering::AcqRel) {
            return;
        }
        let this = self.clone();
        tokio::spawn(async move {
            match this.claim_history().await {
                Ok(Some((chain_id, channel_id))) => this.run_history(chain_id, channel_id).await,
                Ok(None) => {}
                Err(e) => tracing::warn!(error = ?e, "nhận việc lấy tin cũ lỗi"),
            }
            this.0.history_busy.store(false, Ordering::Release);
        });
    }

    /// Lấy tin cũ của mọi kênh đang chờ ngay bây giờ, chờ xong (test).
    pub async fn import_history_now(&self) -> ApiResult<()> {
        while let Some((chain_id, channel_id)) = self.claim_history().await? {
            self.run_history(chain_id, channel_id).await;
        }
        Ok(())
    }

    /// Xử lý 1 lô sự kiện đang chờ. Trả số sự kiện đã xử lý.
    async fn process_events(&self) -> sqlx::Result<usize> {
        let mut tx = self.db().begin().await?;
        let rows: Vec<EventRow> = sqlx::query_as(
            "SELECT id, chain_id, key_id, event_type, account_id, payload FROM channel_events
                 WHERE state = 'pending' ORDER BY received_at, id LIMIT $1 FOR UPDATE SKIP LOCKED",
        )
        .bind(BATCH)
        .fetch_all(&mut *tx)
        .await?;
        let n = rows.len();
        let mut changed: Vec<(ChainId, Option<ConversationId>)> = Vec::new();
        for EventRow {
            id,
            chain_id,
            key_id,
            event_type,
            account_id,
            payload,
        } in rows
        {
            sqlx::query("SAVEPOINT ev").execute(&mut *tx).await?;
            let result = ingest::handle(
                &mut tx,
                chain_id,
                key_id,
                &event_type,
                account_id.as_deref(),
                &payload,
            )
            .await;
            let (state, error) = match result {
                Ok(ingest::Handled::Done {
                    conversation,
                    customer_dm,
                }) => {
                    if customer_dm && let Some(conv) = conversation {
                        reply::schedule(&mut tx, chain_id, conv).await?;
                    }
                    changed.push((chain_id, conversation));
                    ("done", None)
                }
                Ok(ingest::Handled::Skipped(why)) => ("skipped", Some(why)),
                Err(e) => {
                    sqlx::query("ROLLBACK TO SAVEPOINT ev")
                        .execute(&mut *tx)
                        .await?;
                    tracing::warn!(error = ?e, event = %event_type, "sự kiện hộp thư lỗi");
                    ("failed", Some(e.to_string().chars().take(300).collect()))
                }
            };
            sqlx::query("UPDATE channel_events SET state = $2, error = $3 WHERE id = $1")
                .bind(id)
                .bind(state)
                .bind(error)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        changed.sort_by_key(|(c, v)| (c.0, v.map(|v| v.0)));
        changed.dedup();
        for (chain_id, conv) in changed {
            self.announce(chain_id, conv).await;
        }
        Ok(n)
    }

    /// Lấy các cuộc đã tới giờ agent trả lời (`force`: mọi cuộc đang gom), xoá hẹn để không chạy 2 lần.
    async fn claim_due(&self, force: bool) -> sqlx::Result<Vec<(ChainId, ConversationId)>> {
        sqlx::query_as(
            "UPDATE conversations SET reply_due_at = NULL, reply_batch_start = NULL
             WHERE id IN (
                 SELECT id FROM conversations
                 WHERE reply_due_at IS NOT NULL AND ($1 OR reply_due_at <= now())
                 ORDER BY reply_due_at LIMIT 20 FOR UPDATE SKIP LOCKED)
             RETURNING chain_id, id",
        )
        .bind(force)
        .fetch_all(self.db())
        .await
    }
}

pub fn routes<S>() -> ApiRouter<S>
where
    S: Clone + Send + Sync + 'static,
    Inbox: FromRef<S>,
{
    ApiRouter::new()
        .route(
            "/chains/{chain_id}/conversations",
            Access::Chain,
            get(handlers::list),
        )
        .route(
            "/chains/{chain_id}/conversations/{conversation_id}",
            Access::Chain,
            get(handlers::detail).patch(handlers::update),
        )
        .route(
            "/chains/{chain_id}/conversations/{conversation_id}/read",
            Access::Chain,
            post(handlers::mark_read),
        )
        .route(
            "/chains/{chain_id}/conversations/{conversation_id}/messages",
            Access::Chain,
            post(handlers::send),
        )
        .route(
            "/chains/{chain_id}/conversations/{conversation_id}/private-reply",
            Access::Chain,
            post(handlers::private_reply),
        )
        .route(
            "/chains/{chain_id}/conversations/{conversation_id}/messages/{message_id}/approve",
            Access::Chain,
            post(handlers::approve),
        )
        .route(
            "/chains/{chain_id}/conversations/{conversation_id}/messages/{message_id}/discard",
            Access::Chain,
            post(handlers::discard),
        )
        .route(
            "/chains/{chain_id}/inbox/agents",
            Access::Chain,
            get(handlers::agents_page),
        )
        .route(
            "/chains/{chain_id}/inbox/agents/{channel_id}",
            Access::Chain,
            put(handlers::set_channel_agent),
        )
        .route(
            "/chains/{chain_id}/inbox/history/{channel_id}",
            Access::Chain,
            post(handlers::retry_history),
        )
}

#[derive(OpenApi)]
#[openapi(
    paths(
        handlers::list,
        handlers::detail,
        handlers::update,
        handlers::mark_read,
        handlers::send,
        handlers::private_reply,
        handlers::approve,
        handlers::discard,
        handlers::agents_page,
        handlers::set_channel_agent,
        handlers::retry_history,
    ),
    tags((name = "inbox", description = "Hộp thư khách: tin nhắn, bình luận, agent trả lời"))
)]
pub struct ApiDoc;
