//! API Hộp thư khách.

use axum::{
    Json,
    extract::{Path, Query, State, rejection::PathRejection, rejection::QueryRejection},
};
use chrono::{DateTime, Utc};
use crewmate_apps::SourceKind;
use crewmate_audit::{self as audit, Actor, Event};
use crewmate_channels::ChannelId;
use crewmate_kernel::{
    ApiError, ApiResult,
    error::ErrorBody,
    http::ClientInfo,
    ids::{ChainId, MemberId},
};
use crewmate_org::{ChainCtx, Level};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::types::Json as SqlJson;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::{
    ConversationId, ConversationMessageId, Inbox, MENU,
    reply::{self, window},
    source_key,
};

const MAX_TEXT: usize = 2000;
const PAGE: i64 = 50;
const MESSAGES: i64 = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ConversationStatus {
    Open,
    Done,
}

/// Còn nhắn cho khách được không (Messenger / Instagram tính từ tin cuối của khách).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReplyWindow {
    /// Gửi bình thường (cả agent).
    Open,
    /// 24 giờ – 7 ngày: chỉ người gửi (thẻ HUMAN_AGENT), agent không tự gửi.
    HumanOnly,
    /// Quá 7 ngày: không nhắn được tới khi khách nhắn lại.
    Closed,
}

#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct ConversationView {
    pub id: ConversationId,
    /// `dm` = tin nhắn riêng, `comment` = bình luận dưới bài.
    pub kind: String,
    pub channel_id: ChannelId,
    pub channel_name: String,
    pub platform: String,
    pub contact_name: Option<String>,
    pub preview: Option<String>,
    pub unread: i32,
    /// `open` / `done`.
    pub status: String,
    pub last_message_at: DateTime<Utc>,
    pub last_customer_at: Option<DateTime<Utc>>,
    /// Agent đang dừng ở cuộc này.
    pub bot_paused: bool,
    /// Agent chuyển người / lỗi: cần người xem.
    pub needs_human: bool,
    /// Có nháp của agent chờ duyệt.
    pub has_draft: bool,
}

#[derive(Serialize, ToSchema)]
pub struct ConversationsPage {
    pub items: Vec<ConversationView>,
    /// Trang sau: gửi lại làm `before`.
    pub next_before: Option<DateTime<Utc>>,
    /// Tổng số tin chưa đọc (mọi cuộc đang mở).
    pub unread_total: i64,
    /// Lấy tin cũ (có từ trước khi nối) của từng kênh đang nối.
    pub history: Vec<HistoryView>,
}

/// Lấy tin nhắn / bình luận có từ trước khi nối kênh.
#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct HistoryView {
    pub channel_id: ChannelId,
    pub channel_name: String,
    /// `pending` / `running` / `done` / `failed`.
    pub status: String,
    pub conversations: i32,
    pub messages: i32,
    pub error: Option<String>,
    pub finished_at: Option<DateTime<Utc>>,
}

#[derive(Serialize, ToSchema)]
pub struct AttachmentView {
    #[serde(rename = "type")]
    pub kind: String,
    pub url: String,
}

#[derive(Serialize, ToSchema)]
pub struct ConversationMessage {
    pub id: ConversationMessageId,
    /// `in` = khách gửi, `out` = trang gửi.
    pub direction: String,
    /// `customer` / `member` / `agent` / `page`.
    pub author: String,
    pub author_name: Option<String>,
    /// `message` hoặc `private_reply` (nhắn riêng cho người bình luận).
    pub kind: String,
    pub text: Option<String>,
    pub attachments: Vec<AttachmentView>,
    /// `received` / `draft` / `sending` / `sent` / `failed` / `discarded`.
    pub status: String,
    pub error: Option<String>,
    pub human_agent: bool,
    pub approved_by_name: Option<String>,
    pub created_at: DateTime<Utc>,
}

#[derive(Serialize, ToSchema)]
pub struct AgentRef {
    pub id: MemberId,
    pub name: String,
}

#[derive(Serialize, ToSchema)]
pub struct ConversationDetail {
    pub conversation: ConversationView,
    pub post_text: Option<String>,
    pub post_url: Option<String>,
    pub window: ReplyWindow,
    /// Người đang xem được trả lời (quyền sửa Hộp thư khách).
    pub can_reply: bool,
    /// Agent phụ trách kênh (nếu có).
    pub agent: Option<AgentRef>,
    pub bot_paused_reason: Option<String>,
    pub needs_human_reason: Option<String>,
    /// Bình luận: đã nhắn riêng cho người bình luận (Meta chỉ cho 1 lần).
    pub private_replied: bool,
    pub messages: Vec<ConversationMessage>,
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ListQuery {
    /// `open` (mặc định) / `done` / `all`.
    pub status: Option<String>,
    pub channel_id: Option<ChannelId>,
    /// Chỉ cuộc cần người xem (agent chuyển người / có nháp chờ duyệt).
    pub attention: Option<bool>,
    pub before: Option<DateTime<Utc>>,
}

#[derive(Deserialize, ToSchema)]
pub struct SendInput {
    /// Id do web sinh (uuid): gửi lại cùng id không gửi 2 lần.
    pub client_id: Uuid,
    pub text: String,
}

#[derive(Deserialize, ToSchema)]
pub struct ApproveInput {
    /// Sửa nháp trước khi gửi; trống = gửi nguyên nháp.
    #[serde(default)]
    pub text: Option<String>,
}

#[derive(Deserialize, ToSchema)]
pub struct ConversationPatch {
    #[serde(default)]
    pub status: Option<ConversationStatus>,
    /// `false` = cho agent trả lời tiếp ở cuộc này.
    #[serde(default)]
    pub bot_paused: Option<bool>,
    /// `false` = đã xem, bỏ cờ "Cần người".
    #[serde(default)]
    pub needs_human: Option<bool>,
}

#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct ChannelAgentView {
    pub channel_id: ChannelId,
    pub channel_name: String,
    pub platform: String,
    pub agent_id: Option<MemberId>,
    pub agent_name: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub struct AgentOption {
    pub id: MemberId,
    pub name: String,
    /// `active` / `paused`.
    pub status: String,
}

#[derive(Serialize, ToSchema)]
pub struct InboxAgentsPage {
    pub channels: Vec<ChannelAgentView>,
    /// Agent trả lời tin nhắn được (mẫu có nguồn "tin nhắn khách").
    pub agents: Vec<AgentOption>,
    pub can_manage: bool,
}

#[derive(Deserialize, ToSchema)]
pub struct ChannelAgentInput {
    /// `null` = không agent nào trả lời kênh này.
    pub agent_id: Option<MemberId>,
}

#[derive(Deserialize)]
pub struct ConvPath {
    #[allow(dead_code)]
    chain_id: ChainId,
    conversation_id: ConversationId,
}

#[derive(Deserialize)]
pub struct MsgPath {
    #[allow(dead_code)]
    chain_id: ChainId,
    conversation_id: ConversationId,
    message_id: ConversationMessageId,
}

#[derive(Deserialize)]
pub struct ChannelPath {
    #[allow(dead_code)]
    chain_id: ChainId,
    channel_id: ChannelId,
}

fn path<T>(p: Result<Path<T>, PathRejection>) -> ApiResult<T> {
    p.map(|Path(v)| v).map_err(|_| ApiError::not_found())
}

fn clean_text(raw: &str) -> ApiResult<String> {
    let t = raw.replace("\r\n", "\n").trim().to_owned();
    if t.is_empty() || t.chars().count() > MAX_TEXT {
        return Err(ApiError::bad_request(
            "invalid_text",
            format!("Nội dung từ 1 tới {MAX_TEXT} ký tự."),
        ));
    }
    Ok(t)
}

const CONV_SELECT: &str = "SELECT c.id, c.kind, c.channel_id, ch.name AS channel_name, ch.platform, ct.name AS contact_name,
         c.preview, c.unread, c.status, c.last_message_at, c.last_customer_at, c.bot_paused, c.needs_human,
         EXISTS (SELECT 1 FROM conversation_messages d WHERE d.conversation_id = c.id AND d.status = 'draft') AS has_draft
     FROM conversations c
     JOIN channels ch ON ch.chain_id = c.chain_id AND ch.id = c.channel_id
     JOIN contacts ct ON ct.chain_id = c.chain_id AND ct.id = c.contact_id";

/// Danh sách cuộc trò chuyện, mới nhất trước.
#[utoipa::path(get, path = "/api/chains/{chain_id}/conversations", operation_id = "conversations_list", tag = "inbox",
    params(("chain_id" = ChainId, Path), ListQuery),
    responses((status = 200, body = ConversationsPage), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn list(
    State(inbox): State<Inbox>,
    ctx: ChainCtx,
    query: Result<Query<ListQuery>, QueryRejection>,
) -> ApiResult<Json<ConversationsPage>> {
    ctx.require(MENU, Level::View, None)?;
    let Query(q) = query.map_err(|_| ApiError::bad_request("invalid_query", "Tham số sai."))?;
    let status = match q.status.as_deref() {
        None | Some("") | Some("open") => Some("open"),
        Some("done") => Some("done"),
        Some("all") => None,
        _ => return Err(ApiError::bad_request("invalid_query", "Trạng thái sai.")),
    };
    let sql = format!(
        "{CONV_SELECT}
         WHERE c.chain_id = $1 AND ($2::text IS NULL OR c.status = $2) AND ($3::uuid IS NULL OR c.channel_id = $3)
           AND ($4::timestamptz IS NULL OR c.last_message_at < $4)
           AND (NOT $5 OR c.needs_human OR EXISTS (
               SELECT 1 FROM conversation_messages d WHERE d.conversation_id = c.id AND d.status = 'draft'))
         ORDER BY c.last_message_at DESC, c.id DESC LIMIT $6"
    );
    let items: Vec<ConversationView> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(ctx.chain_id)
        .bind(status)
        .bind(q.channel_id)
        .bind(q.before)
        .bind(q.attention.unwrap_or(false))
        .bind(PAGE)
        .fetch_all(inbox.db())
        .await?;
    let next_before = (items.len() as i64 == PAGE)
        .then(|| items.last().map(|c| c.last_message_at))
        .flatten();
    let unread_total: i64 = sqlx::query_scalar(
        "SELECT coalesce(sum(unread), 0)::bigint FROM conversations WHERE chain_id = $1 AND status = 'open'",
    )
    .bind(ctx.chain_id)
    .fetch_one(inbox.db())
    .await?;
    Ok(Json(ConversationsPage {
        items,
        next_before,
        unread_total,
        history: history_of(&inbox, ctx.chain_id).await?,
    }))
}

async fn history_of(inbox: &Inbox, chain_id: ChainId) -> ApiResult<Vec<HistoryView>> {
    Ok(sqlx::query_as(
        "SELECT h.channel_id, c.name AS channel_name, h.status, h.conversations, h.messages, h.error, h.finished_at
         FROM inbox_history_imports h
         JOIN channels c ON c.chain_id = h.chain_id AND c.id = h.channel_id AND c.status = 'connected'
         WHERE h.chain_id = $1 ORDER BY c.connected_at, c.id",
    )
    .bind(chain_id)
    .fetch_all(inbox.db())
    .await?)
}

/// Lấy lại tin cũ của 1 kênh (khi lần trước lỗi, hoặc muốn lấy thêm phần còn thiếu).
#[utoipa::path(post, path = "/api/chains/{chain_id}/inbox/history/{channel_id}", operation_id = "inbox_history_retry",
    tag = "inbox", params(("chain_id" = ChainId, Path), ("channel_id" = ChannelId, Path)),
    responses((status = 200, body = [HistoryView]), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody),
              (status = 409, description = "`history_running`", body = ErrorBody)))]
pub async fn retry_history(
    State(inbox): State<Inbox>,
    ctx: ChainCtx,
    p: Result<Path<ChannelPath>, PathRejection>,
) -> ApiResult<Json<Vec<HistoryView>>> {
    let ChannelPath { channel_id, .. } = path(p)?;
    ctx.require(MENU, Level::Edit, None)?;
    let status: Option<String> = sqlx::query_scalar(
        "SELECT h.status FROM inbox_history_imports h
         JOIN channels c ON c.chain_id = h.chain_id AND c.id = h.channel_id AND c.status = 'connected'
         WHERE h.chain_id = $1 AND h.channel_id = $2",
    )
    .bind(ctx.chain_id)
    .bind(channel_id)
    .fetch_optional(inbox.db())
    .await?;
    match status.as_deref() {
        None => return Err(ApiError::not_found()),
        Some("running" | "pending") => {
            return Err(ApiError::conflict(
                "history_running",
                "Đang lấy tin cũ của trang này.",
            ));
        }
        Some(_) => {}
    }
    sqlx::query(
        "UPDATE inbox_history_imports SET status = 'pending', error = NULL, conversations = 0, messages = 0,
             started_at = NULL, finished_at = NULL, created_at = now()
         WHERE chain_id = $1 AND channel_id = $2 AND status IN ('done', 'failed')",
    )
    .bind(ctx.chain_id)
    .bind(channel_id)
    .execute(inbox.db())
    .await?;
    inbox.announce(ctx.chain_id, None).await;
    Ok(Json(history_of(&inbox, ctx.chain_id).await?))
}

#[derive(sqlx::FromRow)]
struct MsgRow {
    id: ConversationMessageId,
    direction: String,
    author: String,
    author_name: Option<String>,
    kind: String,
    text: Option<String>,
    attachments: SqlJson<Value>,
    status: String,
    error: Option<String>,
    human_agent: bool,
    approved_by_name: Option<String>,
    created_at: DateTime<Utc>,
}

pub(crate) async fn load_detail(
    inbox: &Inbox,
    ctx: &ChainCtx,
    id: ConversationId,
) -> ApiResult<ConversationDetail> {
    let sql = format!("{CONV_SELECT} WHERE c.chain_id = $1 AND c.id = $2");
    let conversation: ConversationView = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(ctx.chain_id)
        .bind(id)
        .fetch_optional(inbox.db())
        .await?
        .ok_or_else(ApiError::not_found)?;
    let extra: (Option<String>, Option<String>, Option<String>, Option<String>, bool) =
        sqlx::query_as(
            "SELECT post_text, post_url, bot_paused_reason, needs_human_reason, private_replied_at IS NOT NULL
             FROM conversations WHERE chain_id = $1 AND id = $2",
        )
        .bind(ctx.chain_id)
        .bind(id)
        .fetch_one(inbox.db())
        .await?;
    let agent: Option<(MemberId, String)> = sqlx::query_as(
        "SELECT m.id, m.display_name FROM agent_sources s
         JOIN members m ON m.chain_id = s.chain_id AND m.id = s.agent_member_id
         WHERE s.chain_id = $1 AND s.source_key = $2",
    )
    .bind(ctx.chain_id)
    .bind(source_key(conversation.channel_id.0))
    .fetch_optional(inbox.db())
    .await?;
    let mut rows: Vec<MsgRow> = sqlx::query_as(
        "SELECT m.id, m.direction, m.author,
             CASE m.author WHEN 'customer' THEN ct.name WHEN 'page' THEN ch.name ELSE mb.display_name END AS author_name,
             m.kind, m.text, m.attachments, m.status, m.error, m.human_agent, ap.display_name AS approved_by_name,
             m.created_at
         FROM conversation_messages m
         JOIN conversations c ON c.chain_id = m.chain_id AND c.id = m.conversation_id
         JOIN contacts ct ON ct.chain_id = c.chain_id AND ct.id = c.contact_id
         JOIN channels ch ON ch.chain_id = c.chain_id AND ch.id = c.channel_id
         LEFT JOIN members mb ON mb.chain_id = m.chain_id AND mb.id = m.member_id
         LEFT JOIN members ap ON ap.chain_id = m.chain_id AND ap.id = m.approved_by
         WHERE m.chain_id = $1 AND m.conversation_id = $2 AND m.status <> 'discarded'
         ORDER BY m.created_at DESC, m.id DESC LIMIT $3",
    )
    .bind(ctx.chain_id)
    .bind(id)
    .bind(MESSAGES)
    .fetch_all(inbox.db())
    .await?;
    rows.reverse();
    let messages = rows
        .into_iter()
        .map(|r| ConversationMessage {
            id: r.id,
            direction: r.direction,
            author: r.author,
            author_name: r.author_name,
            kind: r.kind,
            text: r.text,
            attachments: r
                .attachments
                .0
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|x| {
                            Some(AttachmentView {
                                kind: x["type"].as_str()?.to_owned(),
                                url: x["url"].as_str()?.to_owned(),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default(),
            status: r.status,
            error: r.error,
            human_agent: r.human_agent,
            approved_by_name: r.approved_by_name,
            created_at: r.created_at,
        })
        .collect();
    Ok(ConversationDetail {
        window: window(
            &conversation.platform,
            &conversation.kind,
            conversation.last_customer_at,
            Utc::now(),
        ),
        can_reply: ctx.can(MENU, Level::Edit),
        agent: agent.map(|(id, name)| AgentRef { id, name }),
        post_text: extra.0,
        post_url: extra.1,
        bot_paused_reason: extra.2,
        needs_human_reason: extra.3,
        private_replied: extra.4,
        conversation,
        messages,
    })
}

/// 1 cuộc trò chuyện + tin (200 tin gần nhất).
#[utoipa::path(get, path = "/api/chains/{chain_id}/conversations/{conversation_id}", operation_id = "conversation_get", tag = "inbox",
    params(("chain_id" = ChainId, Path), ("conversation_id" = ConversationId, Path)),
    responses((status = 200, body = ConversationDetail), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn detail(
    State(inbox): State<Inbox>,
    ctx: ChainCtx,
    p: Result<Path<ConvPath>, PathRejection>,
) -> ApiResult<Json<ConversationDetail>> {
    let p = path(p)?;
    ctx.require(MENU, Level::View, None)?;
    Ok(Json(load_detail(&inbox, &ctx, p.conversation_id).await?))
}

/// Đánh dấu đã đọc.
#[utoipa::path(post, path = "/api/chains/{chain_id}/conversations/{conversation_id}/read", operation_id = "conversation_read", tag = "inbox",
    params(("chain_id" = ChainId, Path), ("conversation_id" = ConversationId, Path)),
    responses((status = 204), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn mark_read(
    State(inbox): State<Inbox>,
    ctx: ChainCtx,
    p: Result<Path<ConvPath>, PathRejection>,
) -> ApiResult<axum::http::StatusCode> {
    let p = path(p)?;
    ctx.require(MENU, Level::View, None)?;
    let r = sqlx::query("UPDATE conversations SET unread = 0 WHERE chain_id = $1 AND id = $2")
        .bind(ctx.chain_id)
        .bind(p.conversation_id)
        .execute(inbox.db())
        .await?;
    if r.rows_affected() == 0 {
        return Err(ApiError::not_found());
    }
    inbox.announce(ctx.chain_id, Some(p.conversation_id)).await;
    Ok(axum::http::StatusCode::NO_CONTENT)
}

/// Đổi trạng thái: xong / mở lại, dừng / bật agent ở cuộc này, bỏ cờ "Cần người".
#[utoipa::path(patch, path = "/api/chains/{chain_id}/conversations/{conversation_id}", operation_id = "conversation_update", tag = "inbox",
    params(("chain_id" = ChainId, Path), ("conversation_id" = ConversationId, Path)), request_body = ConversationPatch,
    responses((status = 200, body = ConversationDetail), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn update(
    State(inbox): State<Inbox>,
    ctx: ChainCtx,
    p: Result<Path<ConvPath>, PathRejection>,
    Json(input): Json<ConversationPatch>,
) -> ApiResult<Json<ConversationDetail>> {
    let p = path(p)?;
    ctx.require(MENU, Level::Edit, None)?;
    let r = sqlx::query(
        "UPDATE conversations SET
             status = coalesce($3, status),
             bot_paused = coalesce($4, bot_paused),
             bot_paused_reason = CASE WHEN $4 IS NULL THEN bot_paused_reason WHEN $4 THEN 'manual' END,
             reply_due_at = CASE WHEN $4 THEN NULL ELSE reply_due_at END,
             reply_batch_start = CASE WHEN $4 THEN NULL ELSE reply_batch_start END,
             needs_human = CASE WHEN $5 = false THEN false ELSE needs_human END,
             needs_human_reason = CASE WHEN $5 = false THEN NULL ELSE needs_human_reason END
         WHERE chain_id = $1 AND id = $2",
    )
    .bind(ctx.chain_id)
    .bind(p.conversation_id)
    .bind(input.status.map(|s| match s {
        ConversationStatus::Open => "open",
        ConversationStatus::Done => "done",
    }))
    .bind(input.bot_paused)
    .bind(input.needs_human)
    .execute(inbox.db())
    .await?;
    if r.rows_affected() == 0 {
        return Err(ApiError::not_found());
    }
    inbox.announce(ctx.chain_id, Some(p.conversation_id)).await;
    Ok(Json(load_detail(&inbox, &ctx, p.conversation_id).await?))
}

fn window_closed() -> ApiError {
    ApiError::conflict(
        "window_closed",
        "Khách nhắn lần cuối đã quá 7 ngày: mạng xã hội không cho trang nhắn tới khi khách nhắn lại.",
    )
}

/// Trả lời (tin nhắn riêng / trả lời công khai dưới bình luận). Người trả lời tay → agent dừng ở cuộc này.
#[utoipa::path(post, path = "/api/chains/{chain_id}/conversations/{conversation_id}/messages", operation_id = "conversation_send", tag = "inbox",
    params(("chain_id" = ChainId, Path), ("conversation_id" = ConversationId, Path)), request_body = SendInput,
    responses((status = 200, body = ConversationDetail), (status = 400, body = ErrorBody), (status = 403, body = ErrorBody),
              (status = 404, body = ErrorBody), (status = 409, description = "`window_closed`", body = ErrorBody)))]
pub async fn send(
    State(inbox): State<Inbox>,
    ctx: ChainCtx,
    p: Result<Path<ConvPath>, PathRejection>,
    Json(input): Json<SendInput>,
) -> ApiResult<Json<ConversationDetail>> {
    let p = path(p)?;
    ctx.require(MENU, Level::Edit, None)?;
    let text = clean_text(&input.text)?;
    let conv = load_detail(&inbox, &ctx, p.conversation_id).await?;
    let human_agent = match conv.window {
        ReplyWindow::Closed => return Err(window_closed()),
        ReplyWindow::HumanOnly => true,
        ReplyWindow::Open => false,
    };
    let id = ConversationMessageId(input.client_id);
    let mut tx = inbox.db().begin().await?;
    let exists: Option<ConversationId> =
        sqlx::query_scalar("SELECT conversation_id FROM conversation_messages WHERE id = $1")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
    if let Some(other) = exists {
        // Gửi lại cùng id (mạng chập chờn): không gửi lần 2.
        if other != p.conversation_id {
            return Err(ApiError::bad_request(
                "invalid_client_id",
                "Id tin bị trùng.",
            ));
        }
        tx.rollback().await?;
        return Ok(Json(load_detail(&inbox, &ctx, p.conversation_id).await?));
    }
    reply::insert_out(
        &mut tx,
        ctx.chain_id,
        p.conversation_id,
        id,
        "member",
        ctx.member_id,
        "message",
        &text,
        "sending",
        human_agent,
        None,
    )
    .await?;
    sqlx::query(
        "UPDATE conversations SET unread = 0, needs_human = false, needs_human_reason = NULL,
             reply_due_at = NULL, reply_batch_start = NULL,
             bot_paused_reason = CASE WHEN bot_paused THEN bot_paused_reason ELSE 'member_reply' END,
             bot_paused = true
         WHERE chain_id = $1 AND id = $2",
    )
    .bind(ctx.chain_id)
    .bind(p.conversation_id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    reply::deliver(&inbox, ctx.chain_id, id).await?;
    inbox.announce(ctx.chain_id, Some(p.conversation_id)).await;
    Ok(Json(load_detail(&inbox, &ctx, p.conversation_id).await?))
}

/// Nhắn riêng cho người bình luận (Facebook / Instagram, 1 lần / bình luận, trong 7 ngày).
#[utoipa::path(post, path = "/api/chains/{chain_id}/conversations/{conversation_id}/private-reply", operation_id = "conversation_private_reply", tag = "inbox",
    params(("chain_id" = ChainId, Path), ("conversation_id" = ConversationId, Path)), request_body = SendInput,
    responses((status = 200, body = ConversationDetail), (status = 400, body = ErrorBody), (status = 403, body = ErrorBody),
              (status = 404, body = ErrorBody), (status = 409, description = "`not_comment` / `already_replied` / `window_closed`", body = ErrorBody)))]
pub async fn private_reply(
    State(inbox): State<Inbox>,
    ctx: ChainCtx,
    p: Result<Path<ConvPath>, PathRejection>,
    Json(input): Json<SendInput>,
) -> ApiResult<Json<ConversationDetail>> {
    let p = path(p)?;
    ctx.require(MENU, Level::Edit, None)?;
    let text = clean_text(&input.text)?;
    let conv = load_detail(&inbox, &ctx, p.conversation_id).await?;
    let c = &conv.conversation;
    if c.kind != "comment" || !matches!(c.platform.as_str(), "facebook" | "instagram") {
        return Err(ApiError::conflict(
            "not_comment",
            "Chỉ nhắn riêng được cho người bình luận trên Facebook / Instagram.",
        ));
    }
    if c.last_customer_at
        .is_none_or(|t| Utc::now() - t > chrono::Duration::days(7))
    {
        return Err(window_closed());
    }
    let id = ConversationMessageId(input.client_id);
    let mut tx = inbox.db().begin().await?;
    // Giữ chỗ: chỉ 1 lần nhắn riêng cho mỗi bình luận.
    let claimed = sqlx::query(
        "UPDATE conversations SET private_replied_at = now(), unread = 0
         WHERE chain_id = $1 AND id = $2 AND private_replied_at IS NULL",
    )
    .bind(ctx.chain_id)
    .bind(p.conversation_id)
    .execute(&mut *tx)
    .await?
    .rows_affected()
        > 0;
    if !claimed {
        return Err(ApiError::conflict(
            "already_replied",
            "Đã nhắn riêng cho bình luận này (mạng xã hội chỉ cho 1 lần).",
        ));
    }
    reply::insert_out(
        &mut tx,
        ctx.chain_id,
        p.conversation_id,
        id,
        "member",
        ctx.member_id,
        "private_reply",
        &text,
        "sending",
        false,
        None,
    )
    .await?;
    tx.commit().await?;
    reply::deliver(&inbox, ctx.chain_id, id).await?;
    // Gửi lỗi → cho thử lại (Zernio báo lỗi trước khi gửi được).
    sqlx::query(
        "UPDATE conversations c SET private_replied_at = NULL
         WHERE c.chain_id = $1 AND c.id = $2 AND EXISTS (
             SELECT 1 FROM conversation_messages m WHERE m.chain_id = $1 AND m.id = $3 AND m.status = 'failed')",
    )
    .bind(ctx.chain_id)
    .bind(p.conversation_id)
    .bind(id)
    .execute(inbox.db())
    .await?;
    inbox.announce(ctx.chain_id, Some(p.conversation_id)).await;
    Ok(Json(load_detail(&inbox, &ctx, p.conversation_id).await?))
}

/// Duyệt nháp của agent (sửa được) rồi gửi. Ngoài 24 giờ: gửi bằng thẻ người thật (người đã duyệt).
#[utoipa::path(post, path = "/api/chains/{chain_id}/conversations/{conversation_id}/messages/{message_id}/approve",
    operation_id = "conversation_approve", tag = "inbox",
    params(("chain_id" = ChainId, Path), ("conversation_id" = ConversationId, Path), ("message_id" = ConversationMessageId, Path)),
    request_body = ApproveInput,
    responses((status = 200, body = ConversationDetail), (status = 400, body = ErrorBody), (status = 403, body = ErrorBody),
              (status = 404, body = ErrorBody), (status = 409, description = "`window_closed`", body = ErrorBody)))]
pub async fn approve(
    State(inbox): State<Inbox>,
    ctx: ChainCtx,
    p: Result<Path<MsgPath>, PathRejection>,
    Json(input): Json<ApproveInput>,
) -> ApiResult<Json<ConversationDetail>> {
    let p = path(p)?;
    ctx.require(MENU, Level::Edit, None)?;
    let text = input.text.as_deref().map(clean_text).transpose()?;
    let conv = load_detail(&inbox, &ctx, p.conversation_id).await?;
    let human_agent = match conv.window {
        ReplyWindow::Closed => return Err(window_closed()),
        ReplyWindow::HumanOnly => true,
        ReplyWindow::Open => false,
    };
    let mut tx = inbox.db().begin().await?;
    let preview: Option<String> = sqlx::query_scalar(
        "UPDATE conversation_messages SET status = 'sending', text = coalesce($4, text), approved_by = $5,
             human_agent = $6, created_at = now()
         WHERE chain_id = $1 AND conversation_id = $2 AND id = $3 AND status = 'draft'
         RETURNING text",
    )
    .bind(ctx.chain_id)
    .bind(p.conversation_id)
    .bind(p.message_id)
    .bind(&text)
    .bind(ctx.member_id)
    .bind(human_agent)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(preview) = preview else {
        return Err(ApiError::not_found());
    };
    sqlx::query(
        "UPDATE conversations SET last_message_at = now(), preview = $3, unread = 0 WHERE chain_id = $1 AND id = $2",
    )
    .bind(ctx.chain_id)
    .bind(p.conversation_id)
    .bind(preview.chars().take(200).collect::<String>())
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    reply::deliver(&inbox, ctx.chain_id, p.message_id).await?;
    inbox.announce(ctx.chain_id, Some(p.conversation_id)).await;
    Ok(Json(load_detail(&inbox, &ctx, p.conversation_id).await?))
}

/// Bỏ nháp của agent.
#[utoipa::path(post, path = "/api/chains/{chain_id}/conversations/{conversation_id}/messages/{message_id}/discard",
    operation_id = "conversation_discard", tag = "inbox",
    params(("chain_id" = ChainId, Path), ("conversation_id" = ConversationId, Path), ("message_id" = ConversationMessageId, Path)),
    responses((status = 200, body = ConversationDetail), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn discard(
    State(inbox): State<Inbox>,
    ctx: ChainCtx,
    p: Result<Path<MsgPath>, PathRejection>,
) -> ApiResult<Json<ConversationDetail>> {
    let p = path(p)?;
    ctx.require(MENU, Level::Edit, None)?;
    let r = sqlx::query(
        "UPDATE conversation_messages SET status = 'discarded', approved_by = $4
         WHERE chain_id = $1 AND conversation_id = $2 AND id = $3 AND status = 'draft'",
    )
    .bind(ctx.chain_id)
    .bind(p.conversation_id)
    .bind(p.message_id)
    .bind(ctx.member_id)
    .execute(inbox.db())
    .await?;
    if r.rows_affected() == 0 {
        return Err(ApiError::not_found());
    }
    inbox.announce(ctx.chain_id, Some(p.conversation_id)).await;
    Ok(Json(load_detail(&inbox, &ctx, p.conversation_id).await?))
}

async fn agents_view(inbox: &Inbox, ctx: &ChainCtx) -> ApiResult<InboxAgentsPage> {
    let channels: Vec<ChannelAgentView> = sqlx::query_as(
        "SELECT c.id AS channel_id, c.name AS channel_name, c.platform, m.id AS agent_id, m.display_name AS agent_name
         FROM channels c
         LEFT JOIN agent_sources s ON s.chain_id = c.chain_id AND s.source_key = 'channel:' || c.id::text
         LEFT JOIN members m ON m.chain_id = s.chain_id AND m.id = s.agent_member_id
         WHERE c.chain_id = $1 AND c.status <> 'disconnected'
         ORDER BY c.connected_at",
    )
    .bind(ctx.chain_id)
    .fetch_all(inbox.db())
    .await?;
    let agents: Vec<(MemberId, String, String, String)> = sqlx::query_as(
        "SELECT m.id, m.display_name, m.status, a.template_key FROM agents a
         JOIN members m ON m.chain_id = a.chain_id AND m.id = a.member_id
         WHERE a.chain_id = $1 AND m.status <> 'removed' ORDER BY m.display_name",
    )
    .bind(ctx.chain_id)
    .fetch_all(inbox.db())
    .await?;
    let catalog = inbox.agents().catalog();
    Ok(InboxAgentsPage {
        channels,
        agents: agents
            .into_iter()
            .filter(|(_, _, _, t)| {
                catalog
                    .template(t)
                    .is_some_and(|t| t.sources.contains(&SourceKind::CustomerMessage))
            })
            .map(|(id, name, status, _)| AgentOption { id, name, status })
            .collect(),
        can_manage: ctx.is_owner,
    })
}

/// Agent trả lời từng kênh.
#[utoipa::path(get, path = "/api/chains/{chain_id}/inbox/agents", operation_id = "inbox_agents", tag = "inbox",
    params(("chain_id" = ChainId, Path)),
    responses((status = 200, body = InboxAgentsPage), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn agents_page(
    State(inbox): State<Inbox>,
    ctx: ChainCtx,
) -> ApiResult<Json<InboxAgentsPage>> {
    ctx.require(MENU, Level::View, None)?;
    Ok(Json(agents_view(&inbox, &ctx).await?))
}

/// Giao / gỡ agent trả lời tin nhắn của 1 kênh (chỉ chủ doanh nghiệp). Ghi nhật ký.
#[utoipa::path(put, path = "/api/chains/{chain_id}/inbox/agents/{channel_id}", operation_id = "inbox_set_channel_agent", tag = "inbox",
    params(("chain_id" = ChainId, Path), ("channel_id" = ChannelId, Path)), request_body = ChannelAgentInput,
    responses((status = 200, body = InboxAgentsPage), (status = 400, body = ErrorBody),
              (status = 403, description = "`owner_only`", body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn set_channel_agent(
    State(inbox): State<Inbox>,
    ctx: ChainCtx,
    client: ClientInfo,
    p: Result<Path<ChannelPath>, PathRejection>,
    Json(input): Json<ChannelAgentInput>,
) -> ApiResult<Json<InboxAgentsPage>> {
    let p = path(p)?;
    ctx.require_owner()?;
    let name: Option<String> = sqlx::query_scalar(
        "SELECT name FROM channels WHERE chain_id = $1 AND id = $2 AND status <> 'disconnected'",
    )
    .bind(ctx.chain_id)
    .bind(p.channel_id)
    .fetch_optional(inbox.db())
    .await?;
    let channel_name = name.ok_or_else(ApiError::not_found)?;
    let source = source_key(p.channel_id.0);
    let mut tx = inbox.db().begin().await?;
    if let Some(agent) = input.agent_id {
        let template: Option<String> = sqlx::query_scalar(
            "SELECT a.template_key FROM agents a JOIN members m ON m.chain_id = a.chain_id AND m.id = a.member_id
             WHERE a.chain_id = $1 AND a.member_id = $2 AND m.status <> 'removed'",
        )
        .bind(ctx.chain_id)
        .bind(agent)
        .fetch_optional(&mut *tx)
        .await?;
        let ok = template
            .as_deref()
            .and_then(|t| inbox.agents().catalog().template(t));
        match ok {
            None => return Err(ApiError::not_found()),
            Some(t) if !t.sources.contains(&SourceKind::CustomerMessage) => {
                return Err(ApiError::bad_request(
                    "agent_not_for_messages",
                    "Agent này không trả lời tin nhắn khách.",
                ));
            }
            _ => {}
        }
    }
    sqlx::query("DELETE FROM agent_sources WHERE chain_id = $1 AND source_key = $2")
        .bind(ctx.chain_id)
        .bind(&source)
        .execute(&mut *tx)
        .await?;
    if let Some(agent) = input.agent_id {
        crewmate_agents::sources::assign(&mut tx, ctx.chain_id, &source, agent).await?;
    } else {
        // Không còn agent: bỏ các lượt đang chờ trả lời.
        sqlx::query(
            "UPDATE conversations SET reply_due_at = NULL, reply_batch_start = NULL WHERE chain_id = $1 AND channel_id = $2",
        )
        .bind(ctx.chain_id)
        .bind(p.channel_id)
        .execute(&mut *tx)
        .await?;
    }
    audit::record(
        &mut *tx,
        Event::new(Actor::Member(ctx.member_id.0), "inbox.channel_agent")
            .chain(ctx.chain_id)
            .ip(client.ip_string())
            .target("channel", p.channel_id.0)
            .changes(json!({ "channel": channel_name, "agent_id": input.agent_id })),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(agents_view(&inbox, &ctx).await?))
}
