//! API Hộp thư nội bộ. Mọi truy vấn có `chain_id` từ `ChainCtx` + kiểm người gọi là người tham gia luồng.

use std::collections::{HashMap, HashSet};

use axum::{
    Json,
    extract::{Path, Query, State, rejection::PathRejection, rejection::QueryRejection},
    http::StatusCode,
};
use chrono::{DateTime, Utc};
use crewmate_kernel::{
    ApiError, ApiResult,
    error::ErrorBody,
    ids::{ChainId, MemberId},
};
use crewmate_org::{ChainCtx, validate};
use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, PgExecutor};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::{MessageId, SystemThread, ThreadId, Threads};

/// Số người nhận tối đa của 1 tin nhắn.
const MAX_RECIPIENTS: usize = 50;
/// Số luồng mỗi trang danh sách.
const PAGE: i64 = 50;
/// Số tin tối đa trả về khi mở 1 luồng (mới nhất).
const MAX_MESSAGES: i64 = 300;
/// Độ dài xem trước tin cuối trong danh sách.
const PREVIEW: usize = 160;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum ThreadKind {
    /// Tin nhắn giữa người với người.
    Message,
    /// Việc được giao (người / agent giao cho người).
    Task,
    /// Cảnh báo của hệ thống.
    Alert,
}

impl ThreadKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Message => "message",
            Self::Task => "task",
            Self::Alert => "alert",
        }
    }

    fn parse(s: &str) -> Self {
        match s {
            "task" => Self::Task,
            "alert" => Self::Alert,
            _ => Self::Message,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, Default)]
#[serde(rename_all = "lowercase")]
pub enum ThreadPriority {
    #[default]
    Normal,
    High,
    Urgent,
}

impl ThreadPriority {
    fn as_str(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::High => "high",
            Self::Urgent => "urgent",
        }
    }

    fn parse(s: &str) -> Self {
        match s {
            "high" => Self::High,
            "urgent" => Self::Urgent,
            _ => Self::Normal,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema, Default)]
#[serde(rename_all = "lowercase")]
pub enum ThreadStatus {
    #[default]
    Open,
    Done,
}

impl ThreadStatus {
    fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Done => "done",
        }
    }
}

/// Thành viên xuất hiện trong luồng (người hoặc agent).
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct Participant {
    pub id: MemberId,
    pub display_name: String,
    /// `human` / `agent`.
    pub kind: String,
}

#[derive(Serialize, ToSchema)]
pub struct ThreadRef {
    #[serde(rename = "type")]
    pub ref_type: String,
    pub id: String,
}

#[derive(Serialize, ToSchema)]
pub struct LastMessage {
    /// Tên người viết; trống = hệ thống.
    pub author_name: Option<String>,
    /// Vài dòng đầu.
    pub preview: String,
}

#[derive(Serialize, ToSchema)]
pub struct ThreadSummary {
    pub id: ThreadId,
    pub kind: ThreadKind,
    pub subject: String,
    pub priority: ThreadPriority,
    pub status: ThreadStatus,
    pub assignee: Option<Participant>,
    /// Người / agent tạo; trống = hệ thống.
    pub created_by: Option<Participant>,
    pub participants: Vec<Participant>,
    pub last_message: Option<LastMessage>,
    pub last_message_at: DateTime<Utc>,
    /// Có tin mới (của người khác) từ lần đọc trước.
    pub unread: bool,
    pub reference: Option<ThreadRef>,
    pub created_at: DateTime<Utc>,
    pub done_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum MessageKind {
    /// Nội dung do người / agent viết.
    Text,
    /// Dòng trạng thái ("Lan đã đánh dấu xong").
    Event,
}

#[derive(Serialize, ToSchema)]
pub struct MessageView {
    pub id: MessageId,
    /// Trống = hệ thống.
    pub author: Option<Participant>,
    pub kind: MessageKind,
    pub body: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Serialize, ToSchema)]
pub struct ThreadDetail {
    pub thread: ThreadSummary,
    /// Cũ → mới (tối đa 300 tin gần nhất).
    pub messages: Vec<MessageView>,
}

#[derive(Deserialize, ToSchema)]
pub struct NewThreadInput {
    /// `message` hoặc `task` (cảnh báo chỉ hệ thống tạo).
    pub kind: ThreadKind,
    pub subject: String,
    pub body: String,
    /// Tin nhắn: người nhận (người đang hoạt động trong doanh nghiệp).
    #[serde(default)]
    pub member_ids: Vec<MemberId>,
    /// Việc được giao: người nhận việc.
    pub assignee_id: Option<MemberId>,
    pub priority: Option<ThreadPriority>,
}

#[derive(Deserialize, ToSchema)]
pub struct ReplyInput {
    pub body: String,
}

#[derive(Deserialize, ToSchema)]
pub struct AssignInput {
    pub member_id: MemberId,
}

#[derive(Serialize, ToSchema)]
pub struct UnreadCount {
    pub count: i64,
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ListQuery {
    /// Mặc định: đang mở.
    pub status: Option<ThreadStatus>,
    /// Trang sau: `last_message_at` của luồng cuối trang trước.
    pub before: Option<DateTime<Utc>>,
}

#[derive(Deserialize)]
pub struct ThreadPath {
    #[allow(dead_code)]
    chain_id: ChainId,
    thread_id: ThreadId,
}

fn thread_id(path: Result<Path<ThreadPath>, PathRejection>) -> ApiResult<ThreadId> {
    path.map(|Path(p)| p.thread_id)
        .map_err(|_| ApiError::not_found())
}

// ---------- Đọc ----------

#[derive(sqlx::FromRow)]
struct SummaryRow {
    id: ThreadId,
    kind: String,
    subject: String,
    priority: String,
    status: String,
    assignee_id: Option<MemberId>,
    created_by: Option<MemberId>,
    ref_type: Option<String>,
    ref_id: Option<String>,
    created_at: DateTime<Utc>,
    done_at: Option<DateTime<Utc>>,
    last_message_at: DateTime<Utc>,
    unread: bool,
    last_author_id: Option<MemberId>,
    last_body: Option<String>,
}

#[derive(sqlx::FromRow)]
struct MemberRow {
    id: MemberId,
    display_name: String,
    kind: String,
}

impl From<&MemberRow> for Participant {
    fn from(m: &MemberRow) -> Self {
        Self {
            id: m.id,
            display_name: m.display_name.clone(),
            kind: m.kind.clone(),
        }
    }
}

/// Luồng của `me` (chỉ luồng mình tham gia). `only` = 1 luồng; `status` = lọc trạng thái.
async fn load_summaries(
    db: &sqlx::PgPool,
    chain_id: ChainId,
    me: MemberId,
    status: Option<ThreadStatus>,
    before: Option<DateTime<Utc>>,
    only: Option<ThreadId>,
) -> ApiResult<Vec<ThreadSummary>> {
    let rows: Vec<SummaryRow> = sqlx::query_as(
        "SELECT t.id, t.kind, t.subject, t.priority, t.status, t.assignee_id, t.created_by,
             t.ref_type, t.ref_id, t.created_at, t.done_at, t.last_message_at,
             EXISTS (SELECT 1 FROM thread_messages m
                     WHERE m.thread_id = t.id AND m.author_id IS DISTINCT FROM $2
                       AND m.created_at > COALESCE(p.last_read_at, '-infinity')) AS unread,
             lm.author_id AS last_author_id, lm.body AS last_body
         FROM thread_participants p
         JOIN threads t ON t.chain_id = p.chain_id AND t.id = p.thread_id
         LEFT JOIN LATERAL (
             SELECT author_id, body FROM thread_messages m
             WHERE m.thread_id = t.id ORDER BY m.created_at DESC, m.id DESC LIMIT 1
         ) lm ON true
         WHERE p.chain_id = $1 AND p.member_id = $2
           AND ($3::text IS NULL OR t.status = $3)
           AND ($4::timestamptz IS NULL OR t.last_message_at < $4)
           AND ($5::uuid IS NULL OR t.id = $5)
         ORDER BY t.last_message_at DESC, t.id DESC
         LIMIT $6",
    )
    .bind(chain_id)
    .bind(me)
    .bind(status.map(ThreadStatus::as_str))
    .bind(before)
    .bind(only)
    .bind(PAGE)
    .fetch_all(db)
    .await?;
    if rows.is_empty() {
        return Ok(Vec::new());
    }

    let ids: Vec<Uuid> = rows.iter().map(|r| r.id.0).collect();
    let parts: Vec<(ThreadId, MemberId)> = sqlx::query_as(
        "SELECT thread_id, member_id FROM thread_participants
         WHERE chain_id = $1 AND thread_id = ANY($2) ORDER BY added_at",
    )
    .bind(chain_id)
    .bind(&ids)
    .fetch_all(db)
    .await?;

    let mut member_ids: HashSet<Uuid> = parts.iter().map(|(_, m)| m.0).collect();
    for r in &rows {
        member_ids.extend(
            [r.assignee_id, r.created_by, r.last_author_id]
                .into_iter()
                .flatten()
                .map(|m| m.0),
        );
    }
    let members = load_members(db, chain_id, member_ids.into_iter().collect()).await?;
    let person = |id: Option<MemberId>| id.and_then(|id| members.get(&id)).map(Participant::from);

    let mut by_thread: HashMap<ThreadId, Vec<Participant>> = HashMap::new();
    for (t, m) in &parts {
        if let Some(p) = person(Some(*m)) {
            by_thread.entry(*t).or_default().push(p);
        }
    }

    Ok(rows
        .into_iter()
        .map(|r| ThreadSummary {
            id: r.id,
            kind: ThreadKind::parse(&r.kind),
            subject: r.subject,
            priority: ThreadPriority::parse(&r.priority),
            status: if r.status == "done" {
                ThreadStatus::Done
            } else {
                ThreadStatus::Open
            },
            assignee: person(r.assignee_id),
            created_by: person(r.created_by),
            participants: by_thread.remove(&r.id).unwrap_or_default(),
            last_message: r.last_body.map(|body| LastMessage {
                author_name: person(r.last_author_id).map(|p| p.display_name),
                preview: body.chars().take(PREVIEW).collect(),
            }),
            last_message_at: r.last_message_at,
            unread: r.unread,
            reference: r
                .ref_type
                .zip(r.ref_id)
                .map(|(ref_type, id)| ThreadRef { ref_type, id }),
            created_at: r.created_at,
            done_at: r.done_at,
        })
        .collect())
}

async fn load_members(
    db: &sqlx::PgPool,
    chain_id: ChainId,
    ids: Vec<Uuid>,
) -> ApiResult<HashMap<MemberId, MemberRow>> {
    let rows: Vec<MemberRow> = sqlx::query_as(
        "SELECT id, display_name, kind FROM members WHERE chain_id = $1 AND id = ANY($2)",
    )
    .bind(chain_id)
    .bind(&ids)
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(|m| (m.id, m)).collect())
}

/// Người gọi phải là người tham gia luồng (không phải → 404, không lộ luồng có tồn tại).
async fn require_participant<'e>(
    db: impl PgExecutor<'e>,
    chain_id: ChainId,
    thread: ThreadId,
    me: MemberId,
) -> ApiResult<()> {
    let found: Option<i32> = sqlx::query_scalar(
        "SELECT 1 FROM thread_participants WHERE chain_id = $1 AND thread_id = $2 AND member_id = $3",
    )
    .bind(chain_id)
    .bind(thread)
    .bind(me)
    .fetch_optional(db)
    .await?;
    found.map(|_| ()).ok_or_else(ApiError::not_found)
}

async fn participant_ids<'e>(
    db: impl PgExecutor<'e>,
    chain_id: ChainId,
    thread: ThreadId,
) -> ApiResult<Vec<MemberId>> {
    Ok(sqlx::query_scalar(
        "SELECT member_id FROM thread_participants WHERE chain_id = $1 AND thread_id = $2",
    )
    .bind(chain_id)
    .bind(thread)
    .fetch_all(db)
    .await?)
}

async fn load_detail(t: &Threads, ctx: &ChainCtx, id: ThreadId) -> ApiResult<ThreadDetail> {
    let thread = load_summaries(t.db(), ctx.chain_id, ctx.member_id, None, None, Some(id))
        .await?
        .pop()
        .ok_or_else(ApiError::not_found)?;

    #[derive(sqlx::FromRow)]
    struct Row {
        id: MessageId,
        author_id: Option<MemberId>,
        kind: String,
        body: String,
        created_at: DateTime<Utc>,
    }
    let mut rows: Vec<Row> = sqlx::query_as(
        "SELECT id, author_id, kind, body, created_at FROM thread_messages
         WHERE chain_id = $1 AND thread_id = $2
         ORDER BY created_at DESC, id DESC LIMIT $3",
    )
    .bind(ctx.chain_id)
    .bind(id)
    .bind(MAX_MESSAGES)
    .fetch_all(t.db())
    .await?;
    rows.reverse();
    let authors: Vec<Uuid> = rows
        .iter()
        .filter_map(|r| r.author_id.map(|a| a.0))
        .collect();
    let members = load_members(t.db(), ctx.chain_id, authors).await?;
    Ok(ThreadDetail {
        thread,
        messages: rows
            .into_iter()
            .map(|r| MessageView {
                id: r.id,
                author: r
                    .author_id
                    .and_then(|a| members.get(&a))
                    .map(Participant::from),
                kind: if r.kind == "event" {
                    MessageKind::Event
                } else {
                    MessageKind::Text
                },
                body: r.body,
                created_at: r.created_at,
            })
            .collect(),
    })
}

/// Luồng của tôi, mới có tin nhất trước.
#[utoipa::path(get, path = "/api/chains/{chain_id}/threads", tag = "threads",
    params(("chain_id" = ChainId, Path), ListQuery),
    responses((status = 200, body = Vec<ThreadSummary>), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn list_threads(
    State(t): State<Threads>,
    ctx: ChainCtx,
    query: Result<Query<ListQuery>, QueryRejection>,
) -> ApiResult<Json<Vec<ThreadSummary>>> {
    let Query(q) =
        query.map_err(|_| ApiError::bad_request("invalid_query", "Tham số không hợp lệ."))?;
    Ok(Json(
        load_summaries(
            t.db(),
            ctx.chain_id,
            ctx.member_id,
            Some(q.status.unwrap_or_default()),
            q.before,
            None,
        )
        .await?,
    ))
}

/// Số luồng có tin chưa đọc (cho chuông / thanh bên).
#[utoipa::path(get, path = "/api/chains/{chain_id}/threads/unread", tag = "threads",
    params(("chain_id" = ChainId, Path)),
    responses((status = 200, body = UnreadCount), (status = 404, body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn unread_count(State(t): State<Threads>, ctx: ChainCtx) -> ApiResult<Json<UnreadCount>> {
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM thread_participants p
         WHERE p.chain_id = $1 AND p.member_id = $2
           AND EXISTS (SELECT 1 FROM thread_messages m
                       WHERE m.thread_id = p.thread_id AND m.author_id IS DISTINCT FROM $2
                         AND m.created_at > COALESCE(p.last_read_at, '-infinity'))",
    )
    .bind(ctx.chain_id)
    .bind(ctx.member_id)
    .fetch_one(t.db())
    .await?;
    Ok(Json(UnreadCount { count }))
}

/// Người nhắn / giao việc được: mọi người (không phải agent) đang hoạt động trong doanh nghiệp.
#[utoipa::path(get, path = "/api/chains/{chain_id}/threads/recipients", tag = "threads",
    params(("chain_id" = ChainId, Path)),
    responses((status = 200, body = Vec<Participant>), (status = 404, body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn recipients(
    State(t): State<Threads>,
    ctx: ChainCtx,
) -> ApiResult<Json<Vec<Participant>>> {
    let rows: Vec<MemberRow> = sqlx::query_as(
        "SELECT id, display_name, kind FROM members
         WHERE chain_id = $1 AND kind = 'human' AND status = 'active'
         ORDER BY is_owner DESC, display_name",
    )
    .bind(ctx.chain_id)
    .fetch_all(t.db())
    .await?;
    Ok(Json(rows.iter().map(Participant::from).collect()))
}

/// Mở 1 luồng (không tự đánh dấu đã đọc — web gọi `…/read`).
#[utoipa::path(get, path = "/api/chains/{chain_id}/threads/{thread_id}", tag = "threads",
    params(("chain_id" = ChainId, Path), ("thread_id" = ThreadId, Path)),
    responses((status = 200, body = ThreadDetail), (status = 404, body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn get_thread(
    State(t): State<Threads>,
    ctx: ChainCtx,
    path: Result<Path<ThreadPath>, PathRejection>,
) -> ApiResult<Json<ThreadDetail>> {
    let id = thread_id(path)?;
    Ok(Json(load_detail(&t, &ctx, id).await?))
}

// ---------- Ghi ----------

/// Các thành viên phải là người đang hoạt động trong chuỗi. Sai → 400 `invalid_recipient`.
async fn check_humans(
    conn: &mut PgConnection,
    chain_id: ChainId,
    ids: &[MemberId],
) -> ApiResult<()> {
    let raw: Vec<Uuid> = ids.iter().map(|m| m.0).collect();
    let ok: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM members
         WHERE chain_id = $1 AND id = ANY($2) AND kind = 'human' AND status = 'active'",
    )
    .bind(chain_id)
    .bind(&raw)
    .fetch_one(conn)
    .await?;
    if ok as usize != ids.len() {
        return Err(ApiError::bad_request(
            "invalid_recipient",
            "Người nhận không còn trong doanh nghiệp hoặc không phải người.",
        ));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn insert_thread(
    conn: &mut PgConnection,
    chain_id: ChainId,
    kind: ThreadKind,
    subject: &str,
    priority: ThreadPriority,
    assignee: Option<MemberId>,
    created_by: Option<MemberId>,
    reference: Option<(&str, &str)>,
) -> ApiResult<ThreadId> {
    let id = ThreadId::new();
    sqlx::query(
        "INSERT INTO threads (id, chain_id, kind, subject, priority, assignee_id, created_by, ref_type, ref_id)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
    )
    .bind(id)
    .bind(chain_id)
    .bind(kind.as_str())
    .bind(subject)
    .bind(priority.as_str())
    .bind(assignee)
    .bind(created_by)
    .bind(reference.map(|r| r.0))
    .bind(reference.map(|r| r.1))
    .execute(conn)
    .await?;
    Ok(id)
}

async fn add_participants(
    conn: &mut PgConnection,
    chain_id: ChainId,
    thread: ThreadId,
    members: &[MemberId],
    read_by: Option<MemberId>,
) -> ApiResult<()> {
    for m in members {
        sqlx::query(
            "INSERT INTO thread_participants (chain_id, thread_id, member_id, last_read_at)
             VALUES ($1, $2, $3, CASE WHEN $4 THEN now() END)
             ON CONFLICT (thread_id, member_id) DO NOTHING",
        )
        .bind(chain_id)
        .bind(thread)
        .bind(m)
        .bind(read_by == Some(*m))
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}

async fn add_message(
    conn: &mut PgConnection,
    chain_id: ChainId,
    thread: ThreadId,
    author: Option<MemberId>,
    kind: MessageKind,
    body: &str,
) -> ApiResult<()> {
    sqlx::query(
        "INSERT INTO thread_messages (id, chain_id, thread_id, author_id, kind, body)
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(MessageId::new())
    .bind(chain_id)
    .bind(thread)
    .bind(author)
    .bind(if kind == MessageKind::Event {
        "event"
    } else {
        "text"
    })
    .bind(body)
    .execute(&mut *conn)
    .await?;
    sqlx::query("UPDATE threads SET last_message_at = now() WHERE chain_id = $1 AND id = $2")
        .bind(chain_id)
        .bind(thread)
        .execute(&mut *conn)
        .await?;
    if let Some(author) = author {
        // Người viết đã đọc tới tin của chính mình.
        sqlx::query(
            "UPDATE thread_participants SET last_read_at = now()
             WHERE chain_id = $1 AND thread_id = $2 AND member_id = $3",
        )
        .bind(chain_id)
        .bind(thread)
        .bind(author)
        .execute(conn)
        .await?;
    }
    Ok(())
}

async fn member_name(
    conn: &mut PgConnection,
    chain_id: ChainId,
    id: MemberId,
) -> ApiResult<String> {
    Ok(
        sqlx::query_scalar("SELECT display_name FROM members WHERE chain_id = $1 AND id = $2")
            .bind(chain_id)
            .bind(id)
            .fetch_one(conn)
            .await?,
    )
}

/// Gửi tin nhắn mới / giao việc cho người.
#[utoipa::path(post, path = "/api/chains/{chain_id}/threads", tag = "threads",
    params(("chain_id" = ChainId, Path)), request_body = NewThreadInput,
    responses((status = 201, body = ThreadDetail), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn create_thread(
    State(t): State<Threads>,
    ctx: ChainCtx,
    Json(input): Json<NewThreadInput>,
) -> ApiResult<(StatusCode, Json<ThreadDetail>)> {
    let subject = validate::text(&input.subject, "Tiêu đề", 200, true)?;
    let body = validate::text(&input.body, "Nội dung", 4000, true)?;
    let me = ctx.member_id;
    let (others, assignee): (Vec<MemberId>, Option<MemberId>) = match input.kind {
        ThreadKind::Message => {
            let mut seen = HashSet::new();
            let others: Vec<MemberId> = input
                .member_ids
                .iter()
                .copied()
                .filter(|m| *m != me && seen.insert(*m))
                .collect();
            if others.is_empty() {
                return Err(ApiError::bad_request(
                    "invalid_recipient",
                    "Chọn ít nhất 1 người nhận.",
                ));
            }
            if others.len() > MAX_RECIPIENTS {
                return Err(ApiError::bad_request(
                    "invalid_recipient",
                    format!("Tối đa {MAX_RECIPIENTS} người nhận."),
                ));
            }
            (others, None)
        }
        ThreadKind::Task => {
            let Some(a) = input.assignee_id else {
                return Err(ApiError::bad_request(
                    "invalid_recipient",
                    "Chọn người nhận việc.",
                ));
            };
            (if a == me { Vec::new() } else { vec![a] }, Some(a))
        }
        ThreadKind::Alert => {
            return Err(ApiError::bad_request(
                "invalid_kind",
                "Cảnh báo chỉ do hệ thống tạo.",
            ));
        }
    };

    let mut tx = t.db().begin().await?;
    check_humans(&mut tx, ctx.chain_id, &others).await?;
    let id = insert_thread(
        &mut tx,
        ctx.chain_id,
        input.kind,
        &subject,
        input.priority.unwrap_or_default(),
        assignee,
        Some(me),
        None,
    )
    .await?;
    let mut everyone = vec![me];
    everyone.extend(&others);
    add_participants(&mut tx, ctx.chain_id, id, &everyone, Some(me)).await?;
    add_message(
        &mut tx,
        ctx.chain_id,
        id,
        Some(me),
        MessageKind::Text,
        &body,
    )
    .await?;
    tx.commit().await?;

    t.notify(ctx.chain_id, id, everyone);
    Ok((StatusCode::CREATED, Json(load_detail(&t, &ctx, id).await?)))
}

/// Trả lời trong luồng.
#[utoipa::path(post, path = "/api/chains/{chain_id}/threads/{thread_id}/messages", tag = "threads",
    params(("chain_id" = ChainId, Path), ("thread_id" = ThreadId, Path)), request_body = ReplyInput,
    responses((status = 201, body = ThreadDetail), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn reply(
    State(t): State<Threads>,
    ctx: ChainCtx,
    path: Result<Path<ThreadPath>, PathRejection>,
    Json(input): Json<ReplyInput>,
) -> ApiResult<(StatusCode, Json<ThreadDetail>)> {
    let id = thread_id(path)?;
    let body = validate::text(&input.body, "Nội dung", 4000, true)?;
    let mut tx = t.db().begin().await?;
    require_participant(&mut *tx, ctx.chain_id, id, ctx.member_id).await?;
    add_message(
        &mut tx,
        ctx.chain_id,
        id,
        Some(ctx.member_id),
        MessageKind::Text,
        &body,
    )
    .await?;
    let members = participant_ids(&mut *tx, ctx.chain_id, id).await?;
    tx.commit().await?;
    t.notify(ctx.chain_id, id, members);
    Ok((StatusCode::CREATED, Json(load_detail(&t, &ctx, id).await?)))
}

/// Đánh dấu đã đọc tới giờ.
#[utoipa::path(post, path = "/api/chains/{chain_id}/threads/{thread_id}/read", tag = "threads",
    params(("chain_id" = ChainId, Path), ("thread_id" = ThreadId, Path)),
    responses((status = 204), (status = 404, body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn mark_read(
    State(t): State<Threads>,
    ctx: ChainCtx,
    path: Result<Path<ThreadPath>, PathRejection>,
) -> ApiResult<StatusCode> {
    let id = thread_id(path)?;
    let n = sqlx::query(
        "UPDATE thread_participants SET last_read_at = now()
         WHERE chain_id = $1 AND thread_id = $2 AND member_id = $3",
    )
    .bind(ctx.chain_id)
    .bind(id)
    .bind(ctx.member_id)
    .execute(t.db())
    .await?
    .rows_affected();
    if n == 0 {
        return Err(ApiError::not_found());
    }
    // Báo các tab khác của chính mình để số chưa đọc cập nhật.
    t.notify(ctx.chain_id, id, vec![ctx.member_id]);
    Ok(StatusCode::NO_CONTENT)
}

/// Đổi trạng thái + ghi dòng sự kiện. Đã ở trạng thái đó → không làm gì.
async fn set_status(
    t: &Threads,
    ctx: &ChainCtx,
    id: ThreadId,
    to: ThreadStatus,
) -> ApiResult<StatusCode> {
    let mut tx = t.db().begin().await?;
    require_participant(&mut *tx, ctx.chain_id, id, ctx.member_id).await?;
    let n = sqlx::query(
        "UPDATE threads SET status = $3,
             done_by = CASE WHEN $3 = 'done' THEN $4 END,
             done_at = CASE WHEN $3 = 'done' THEN now() END
         WHERE chain_id = $1 AND id = $2 AND status <> $3",
    )
    .bind(ctx.chain_id)
    .bind(id)
    .bind(to.as_str())
    .bind(ctx.member_id)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if n == 0 {
        return Ok(StatusCode::NO_CONTENT);
    }
    let name = member_name(&mut tx, ctx.chain_id, ctx.member_id).await?;
    let text = match to {
        ThreadStatus::Done => format!("{name} đã đánh dấu xong."),
        ThreadStatus::Open => format!("{name} đã mở lại."),
    };
    add_message(
        &mut tx,
        ctx.chain_id,
        id,
        Some(ctx.member_id),
        MessageKind::Event,
        &text,
    )
    .await?;
    let members = participant_ids(&mut *tx, ctx.chain_id, id).await?;
    tx.commit().await?;
    t.notify(ctx.chain_id, id, members);
    Ok(StatusCode::NO_CONTENT)
}

/// Đánh dấu xong (người tham gia nào cũng làm được).
#[utoipa::path(post, path = "/api/chains/{chain_id}/threads/{thread_id}/done", tag = "threads",
    params(("chain_id" = ChainId, Path), ("thread_id" = ThreadId, Path)),
    responses((status = 204), (status = 404, body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn mark_done(
    State(t): State<Threads>,
    ctx: ChainCtx,
    path: Result<Path<ThreadPath>, PathRejection>,
) -> ApiResult<StatusCode> {
    let id = thread_id(path)?;
    set_status(&t, &ctx, id, ThreadStatus::Done).await
}

/// Mở lại luồng đã xong.
#[utoipa::path(post, path = "/api/chains/{chain_id}/threads/{thread_id}/reopen", tag = "threads",
    params(("chain_id" = ChainId, Path), ("thread_id" = ThreadId, Path)),
    responses((status = 204), (status = 404, body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn reopen(
    State(t): State<Threads>,
    ctx: ChainCtx,
    path: Result<Path<ThreadPath>, PathRejection>,
) -> ApiResult<StatusCode> {
    let id = thread_id(path)?;
    set_status(&t, &ctx, id, ThreadStatus::Open).await
}

/// Chuyển việc / cảnh báo cho người khác (người mới được thêm vào luồng).
#[utoipa::path(post, path = "/api/chains/{chain_id}/threads/{thread_id}/assign", tag = "threads",
    params(("chain_id" = ChainId, Path), ("thread_id" = ThreadId, Path)), request_body = AssignInput,
    responses((status = 204), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn assign(
    State(t): State<Threads>,
    ctx: ChainCtx,
    path: Result<Path<ThreadPath>, PathRejection>,
    Json(input): Json<AssignInput>,
) -> ApiResult<StatusCode> {
    let id = thread_id(path)?;
    let mut tx = t.db().begin().await?;
    require_participant(&mut *tx, ctx.chain_id, id, ctx.member_id).await?;
    let (kind, current): (String, Option<MemberId>) = sqlx::query_as(
        "SELECT kind, assignee_id FROM threads WHERE chain_id = $1 AND id = $2 FOR UPDATE",
    )
    .bind(ctx.chain_id)
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    if ThreadKind::parse(&kind) == ThreadKind::Message {
        return Err(ApiError::conflict(
            "not_assignable",
            "Tin nhắn không có người nhận việc để chuyển.",
        ));
    }
    if current == Some(input.member_id) {
        return Ok(StatusCode::NO_CONTENT);
    }
    check_humans(&mut tx, ctx.chain_id, &[input.member_id]).await?;
    sqlx::query("UPDATE threads SET assignee_id = $3 WHERE chain_id = $1 AND id = $2")
        .bind(ctx.chain_id)
        .bind(id)
        .bind(input.member_id)
        .execute(&mut *tx)
        .await?;
    add_participants(&mut tx, ctx.chain_id, id, &[input.member_id], None).await?;
    let from = member_name(&mut tx, ctx.chain_id, ctx.member_id).await?;
    let to = member_name(&mut tx, ctx.chain_id, input.member_id).await?;
    add_message(
        &mut tx,
        ctx.chain_id,
        id,
        Some(ctx.member_id),
        MessageKind::Event,
        &format!("{from} đã chuyển việc cho {to}."),
    )
    .await?;
    let members = participant_ids(&mut *tx, ctx.chain_id, id).await?;
    tx.commit().await?;
    t.notify(ctx.chain_id, id, members);
    Ok(StatusCode::NO_CONTENT)
}

/// Luồng do hệ thống / agent tạo. Người nhận không còn hoạt động → giao cho chủ doanh nghiệp.
pub(crate) async fn insert_system(
    conn: &mut PgConnection,
    chain_id: ChainId,
    thread: SystemThread,
) -> ApiResult<(ThreadId, Vec<MemberId>)> {
    let active: Option<MemberId> = sqlx::query_scalar(
        "SELECT id FROM members WHERE chain_id = $1 AND id = $2 AND kind = 'human' AND status = 'active'",
    )
    .bind(chain_id)
    .bind(thread.assignee.map(|m| m.0).unwrap_or_default())
    .fetch_optional(&mut *conn)
    .await?;
    let assignee = match active {
        Some(id) => id,
        None => {
            sqlx::query_scalar("SELECT id FROM members WHERE chain_id = $1 AND is_owner")
                .bind(chain_id)
                .fetch_one(&mut *conn)
                .await?
        }
    };
    let subject: String = thread.subject.chars().take(200).collect();
    let body: String = thread.body.chars().take(4000).collect();
    let id = insert_thread(
        conn,
        chain_id,
        thread.kind,
        &subject,
        thread.priority,
        Some(assignee),
        thread.author,
        thread.reference.as_ref().map(|(k, v)| (*k, v.as_str())),
    )
    .await?;
    add_participants(conn, chain_id, id, &[assignee], None).await?;
    add_message(conn, chain_id, id, thread.author, MessageKind::Text, &body).await?;
    Ok((id, vec![assignee]))
}
