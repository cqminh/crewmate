//! API Đăng bài.

use std::collections::BTreeMap;

use axum::{
    Json,
    body::Bytes,
    extract::{Path, Query, State, rejection::PathRejection, rejection::QueryRejection},
    http::{HeaderMap, StatusCode, header},
};
use chrono::{DateTime, Duration, Utc};
use crewmate_ai::{ChatRequest, Message, UsageScope};
use crewmate_audit::{self as audit, Actor, Event};
use crewmate_channels::{
    ChannelId, ZernioKeyId,
    zernio::{id_of, text},
};
use crewmate_kernel::{
    ApiError, ApiResult,
    error::ErrorBody,
    http::ClientInfo,
    ids::ChainId,
    ratelimit::{self, Limit},
};
use crewmate_org::{ChainCtx, Level};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::types::Json as SqlJson;
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::{MAX_UPLOAD, MENU, PostId, Posts};

const PAGE: i64 = 30;
const MAX_CONTENT: usize = 5000;
const MAX_MEDIA: usize = 10;
/// Nền tảng đăng được (cần thêm cài đặt riêng như TikTok / YouTube thì làm sau).
const POSTABLE: [&str; 3] = ["facebook", "instagram", "threads"];
/// AI viết giúp: tối đa 20 lần / phút / doanh nghiệp.
const AI_PER_CHAIN: Limit = Limit::new(20, 60);
/// Tải tệp: tối đa 30 lần / phút / doanh nghiệp.
const UPLOAD_PER_CHAIN: Limit = Limit::new(30, 60);
/// Mỗi lần mở danh sách, hỏi lại Zernio tối đa bấy nhiêu bài chưa xong.
const REFRESH_PER_LIST: i64 = 10;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema, PartialEq)]
pub struct MediaItem {
    /// `image` / `video`.
    #[serde(rename = "type")]
    pub kind: String,
    pub url: String,
}

#[derive(Serialize, ToSchema)]
pub struct PostTargetView {
    pub channel_id: ChannelId,
    pub channel_name: String,
    pub platform: String,
    /// `publishing` / `scheduled` / `published` / `failed` / `cancelled`.
    pub status: String,
    /// Link bài trên mạng xã hội (khi đã đăng).
    pub url: Option<String>,
    pub error: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub struct PostView {
    pub id: PostId,
    pub content: String,
    pub media: Vec<MediaItem>,
    pub scheduled_for: Option<DateTime<Utc>>,
    /// `publishing` / `scheduled` / `published` / `partial` / `failed` / `cancelled`.
    pub status: String,
    pub created_by_name: Option<String>,
    pub created_at: DateTime<Utc>,
    pub targets: Vec<PostTargetView>,
}

#[derive(Serialize, ToSchema)]
pub struct PostChannel {
    pub id: ChannelId,
    pub name: String,
    pub platform: String,
    /// Instagram: bắt buộc có ảnh / video.
    pub needs_media: bool,
}

#[derive(Serialize, ToSchema)]
pub struct PostsPage {
    pub items: Vec<PostView>,
    pub next_before: Option<DateTime<Utc>>,
    /// Kênh đăng được.
    pub channels: Vec<PostChannel>,
    pub can_edit: bool,
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ListQuery {
    pub before: Option<DateTime<Utc>>,
}

#[derive(Deserialize, ToSchema)]
pub struct CreatePostInput {
    /// Id do web sinh: gửi lại cùng id không đăng 2 lần.
    pub client_id: Uuid,
    pub content: String,
    #[serde(default)]
    pub media: Vec<MediaItem>,
    pub channel_ids: Vec<ChannelId>,
    /// Trống = đăng ngay.
    #[serde(default)]
    pub scheduled_for: Option<DateTime<Utc>>,
}

#[derive(Deserialize, ToSchema)]
pub struct AiWriteInput {
    /// Ý chính của bài (sản phẩm, dịp, ưu đãi…).
    pub brief: String,
    /// Bài đang soạn (để AI viết lại / sửa).
    #[serde(default)]
    pub draft: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub struct AiWriteResult {
    pub content: String,
}

#[derive(Deserialize)]
pub struct PostPath {
    #[allow(dead_code)]
    chain_id: ChainId,
    post_id: PostId,
}

pub(crate) fn bad(code: &'static str, msg: impl Into<String>) -> ApiError {
    ApiError::bad_request(code, msg)
}

pub(crate) fn https_url(raw: &str) -> bool {
    raw.len() <= 2048
        && axum::http::Uri::try_from(raw).is_ok_and(|u| {
            u.scheme_str() == Some("https")
                && u.host().is_some()
                && !u.authority().is_some_and(|a| a.as_str().contains('@'))
        })
}

pub(crate) async fn channels_of(posts: &Posts, chain_id: ChainId) -> ApiResult<Vec<PostChannel>> {
    let rows: Vec<(ChannelId, String, String)> = sqlx::query_as(
        "SELECT id, name, platform FROM channels
         WHERE chain_id = $1 AND status = 'connected' AND platform = ANY($2) ORDER BY connected_at",
    )
    .bind(chain_id)
    .bind(&POSTABLE[..])
    .fetch_all(posts.db())
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, name, platform)| PostChannel {
            id,
            needs_media: platform == "instagram",
            name,
            platform,
        })
        .collect())
}

#[derive(sqlx::FromRow)]
struct PostRow {
    id: PostId,
    content: String,
    media: SqlJson<Vec<MediaItem>>,
    scheduled_for: Option<DateTime<Utc>>,
    status: String,
    created_by_name: Option<String>,
    created_at: DateTime<Utc>,
}

#[derive(sqlx::FromRow)]
struct TargetRow {
    post_id: PostId,
    channel_id: ChannelId,
    channel_name: String,
    platform: String,
    status: String,
    url: Option<String>,
    error: Option<String>,
}

async fn load_posts(
    posts: &Posts,
    chain_id: ChainId,
    only: Option<PostId>,
    before: Option<DateTime<Utc>>,
) -> ApiResult<Vec<PostView>> {
    let rows: Vec<PostRow> = sqlx::query_as(
        "SELECT p.id, p.content, p.media, p.scheduled_for, p.status, m.display_name AS created_by_name, p.created_at
         FROM posts p LEFT JOIN members m ON m.chain_id = p.chain_id AND m.id = p.created_by
         WHERE p.chain_id = $1 AND ($2::uuid IS NULL OR p.id = $2) AND ($3::timestamptz IS NULL OR p.created_at < $3)
         ORDER BY p.created_at DESC, p.id DESC LIMIT $4",
    )
    .bind(chain_id)
    .bind(only)
    .bind(before)
    .bind(PAGE)
    .fetch_all(posts.db())
    .await?;
    let ids: Vec<PostId> = rows.iter().map(|r| r.id).collect();
    let targets: Vec<TargetRow> = sqlx::query_as(
        "SELECT t.post_id, t.channel_id, c.name AS channel_name, c.platform, t.status, t.url, t.error
         FROM post_targets t JOIN channels c ON c.chain_id = t.chain_id AND c.id = t.channel_id
         WHERE t.chain_id = $1 AND t.post_id = ANY($2) ORDER BY c.connected_at",
    )
    .bind(chain_id)
    .bind(&ids)
    .fetch_all(posts.db())
    .await?;
    let mut by_post: BTreeMap<PostId, Vec<PostTargetView>> = BTreeMap::new();
    for t in targets {
        by_post.entry(t.post_id).or_default().push(PostTargetView {
            channel_id: t.channel_id,
            channel_name: t.channel_name,
            platform: t.platform,
            status: t.status,
            url: t.url,
            error: t.error,
        });
    }
    Ok(rows
        .into_iter()
        .map(|r| PostView {
            targets: by_post.remove(&r.id).unwrap_or_default(),
            id: r.id,
            content: r.content,
            media: r.media.0,
            scheduled_for: r.scheduled_for,
            status: r.status,
            created_by_name: r.created_by_name,
            created_at: r.created_at,
        })
        .collect())
}

/// Trạng thái 1 kênh trong bài Zernio trả về.
struct TargetResult {
    status: &'static str,
    url: Option<String>,
    error: Option<String>,
}

pub(crate) fn same_account(v: &Value, account: &str) -> bool {
    text(&v["accountId"]).as_deref() == Some(account)
        || id_of(&v["accountId"]).as_deref() == Some(account)
}

fn map_status(s: Option<&str>, scheduled: bool) -> &'static str {
    match s {
        Some("published") => "published",
        Some("failed") => "failed",
        Some("cancelled") => "cancelled",
        _ if scheduled => "scheduled",
        _ => "publishing",
    }
}

/// Đọc kết quả của 1 tài khoản trong bài Zernio (đọc mềm: `post.platforms[]` hoặc `platformResults[]`).
fn target_result(
    resp: &Value,
    post: &Value,
    account: &str,
    platform: &str,
    scheduled: bool,
) -> TargetResult {
    let entry = post["platforms"]
        .as_array()
        .and_then(|l| l.iter().find(|p| same_account(p, account)))
        .or_else(|| {
            resp["platformResults"]
                .as_array()
                .and_then(|l| l.iter().find(|p| p["platform"] == platform))
        });
    let status_raw = entry
        .and_then(|e| text(&e["status"]))
        .or_else(|| text(&post["status"]));
    let status = map_status(status_raw.as_deref(), scheduled);
    TargetResult {
        status,
        url: entry
            .and_then(|e| text(&e["platformPostUrl"]))
            .filter(|u| https_url(u) && u.len() <= 1000),
        error: entry
            .and_then(|e| text(&e["errorMessage"]).or_else(|| text(&e["error"])))
            .filter(|_| status == "failed")
            .map(|e| e.chars().take(500).collect()),
    }
}

/// Trạng thái chung của bài từ trạng thái từng kênh.
async fn refresh_post_status(posts: &Posts, chain_id: ChainId, post: PostId) -> ApiResult<()> {
    sqlx::query(
        "UPDATE posts p SET updated_at = now(), status = CASE
             WHEN p.status = 'cancelled' THEN 'cancelled'
             WHEN bool_and_published THEN 'published'
             WHEN bool_and_failed THEN 'failed'
             WHEN any_scheduled THEN 'scheduled'
             WHEN any_publishing THEN 'publishing'
             ELSE 'partial' END
         FROM (SELECT bool_and(status = 'published') AS bool_and_published, bool_and(status = 'failed') AS bool_and_failed,
                      bool_or(status = 'scheduled') AS any_scheduled, bool_or(status = 'publishing') AS any_publishing
               FROM post_targets WHERE chain_id = $1 AND post_id = $2) t
         WHERE p.chain_id = $1 AND p.id = $2",
    )
    .bind(chain_id)
    .bind(post)
    .execute(posts.db())
    .await?;
    Ok(())
}

/// Hỏi lại Zernio các bài đang đăng / đã tới giờ hẹn (tối đa vài bài mỗi lần).
async fn refresh_pending(posts: &Posts, chain_id: ChainId) -> ApiResult<()> {
    let rows: Vec<(PostId, ChannelId, String, bool)> = sqlx::query_as(
        "SELECT t.post_id, t.channel_id, t.zernio_post_id, p.scheduled_for IS NOT NULL AND p.scheduled_for > now()
         FROM post_targets t JOIN posts p ON p.chain_id = t.chain_id AND p.id = t.post_id
         WHERE t.chain_id = $1 AND t.zernio_post_id IS NOT NULL
           AND (t.status = 'publishing' OR (t.status = 'scheduled' AND p.scheduled_for <= now()))
           AND t.updated_at < now() - interval '20 seconds'
         ORDER BY t.updated_at LIMIT $2",
    )
    .bind(chain_id)
    .bind(REFRESH_PER_LIST)
    .fetch_all(posts.db())
    .await?;
    let mut touched = Vec::new();
    for (post_id, channel_id, zid, scheduled) in rows {
        let Some(h) = posts.channels().handle(chain_id, channel_id).await? else {
            continue;
        };
        let fetched = posts.channels().api(&h.key).get_post(&zid).await;
        let r = match fetched {
            Ok(Some(p)) => target_result(&Value::Null, &p, &h.account_id, &h.platform, scheduled),
            Ok(None) => TargetResult {
                status: "failed",
                url: None,
                error: Some("Bài không còn trên Zernio.".into()),
            },
            Err(e) => {
                tracing::warn!(error = %e, "hỏi trạng thái bài lỗi");
                sqlx::query("UPDATE post_targets SET updated_at = now() WHERE post_id = $1 AND channel_id = $2")
                    .bind(post_id)
                    .bind(channel_id)
                    .execute(posts.db())
                    .await?;
                continue;
            }
        };
        sqlx::query(
            "UPDATE post_targets SET status = $4, url = coalesce($5, url), error = $6, updated_at = now()
             WHERE chain_id = $1 AND post_id = $2 AND channel_id = $3",
        )
        .bind(chain_id)
        .bind(post_id)
        .bind(channel_id)
        .bind(r.status)
        .bind(r.url)
        .bind(r.error)
        .execute(posts.db())
        .await?;
        touched.push(post_id);
    }
    touched.dedup();
    for p in touched {
        refresh_post_status(posts, chain_id, p).await?;
    }
    Ok(())
}

/// Bài đã đăng / hẹn giờ, mới nhất trước, kèm kênh đăng được.
#[utoipa::path(get, path = "/api/chains/{chain_id}/posts", operation_id = "posts_list", tag = "posts",
    params(("chain_id" = ChainId, Path), ListQuery),
    responses((status = 200, body = PostsPage), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn list(
    State(posts): State<Posts>,
    ctx: ChainCtx,
    query: Result<Query<ListQuery>, QueryRejection>,
) -> ApiResult<Json<PostsPage>> {
    ctx.require(MENU, Level::View, None)?;
    let Query(q) = query.map_err(|_| bad("invalid_query", "Tham số sai."))?;
    if q.before.is_none()
        && let Err(e) = refresh_pending(&posts, ctx.chain_id).await
    {
        tracing::warn!(error = ?e, "cập nhật trạng thái bài lỗi");
    }
    let items = load_posts(&posts, ctx.chain_id, None, q.before).await?;
    let next_before = (items.len() as i64 == PAGE)
        .then(|| items.last().map(|p| p.created_at))
        .flatten();
    Ok(Json(PostsPage {
        items,
        next_before,
        channels: channels_of(&posts, ctx.chain_id).await?,
        can_edit: ctx.can(MENU, Level::Edit),
    }))
}

/// Đăng bài lên các kênh đã chọn (ngay hoặc hẹn giờ). Gửi lại cùng `client_id` → trả bài đã có.
#[utoipa::path(post, path = "/api/chains/{chain_id}/posts", operation_id = "posts_create", tag = "posts",
    params(("chain_id" = ChainId, Path)), request_body = CreatePostInput,
    responses((status = 200, body = PostView), (status = 400, body = ErrorBody), (status = 403, body = ErrorBody),
              (status = 404, body = ErrorBody)))]
pub async fn create(
    State(posts): State<Posts>,
    ctx: ChainCtx,
    client: ClientInfo,
    Json(input): Json<CreatePostInput>,
) -> ApiResult<Json<PostView>> {
    ctx.require(MENU, Level::Edit, None)?;
    let id = PostId(input.client_id);
    if let Some(existing) = load_posts(&posts, ctx.chain_id, Some(id), None)
        .await?
        .pop()
    {
        return Ok(Json(existing));
    }
    let content = input.content.replace("\r\n", "\n").trim().to_owned();
    if content.chars().count() > MAX_CONTENT {
        return Err(bad(
            "invalid_content",
            format!("Nội dung tối đa {MAX_CONTENT} ký tự."),
        ));
    }
    if input.media.len() > MAX_MEDIA {
        return Err(bad(
            "invalid_media",
            format!("Tối đa {MAX_MEDIA} ảnh / video."),
        ));
    }
    for m in &input.media {
        if !matches!(m.kind.as_str(), "image" | "video") || !https_url(&m.url) {
            return Err(bad(
                "invalid_media",
                "Ảnh / video phải là link https trực tiếp.",
            ));
        }
    }
    if content.is_empty() && input.media.is_empty() {
        return Err(bad("empty_post", "Nhập nội dung hoặc thêm ảnh / video."));
    }
    if let Some(at) = input.scheduled_for {
        let now = Utc::now();
        if at < now + Duration::minutes(5) || at > now + Duration::days(180) {
            return Err(bad(
                "invalid_schedule",
                "Giờ hẹn phải sau ít nhất 5 phút và trong vòng 6 tháng.",
            ));
        }
    }
    let mut ids = input.channel_ids.clone();
    ids.sort();
    ids.dedup();
    if ids.is_empty() || ids.len() > 20 {
        return Err(bad("no_channels", "Chọn ít nhất 1 trang để đăng."));
    }
    let available = channels_of(&posts, ctx.chain_id).await?;
    let mut targets = Vec::new();
    for cid in &ids {
        let Some(c) = available.iter().find(|c| c.id == *cid) else {
            return Err(bad(
                "invalid_channel",
                "Có trang không đăng được (đã ngắt hoặc chưa hỗ trợ).",
            ));
        };
        if c.needs_media && input.media.is_empty() {
            return Err(bad(
                "media_required",
                format!("{} (Instagram) cần ít nhất 1 ảnh hoặc video.", c.name),
            ));
        }
        let Some(h) = posts.channels().handle(ctx.chain_id, *cid).await? else {
            return Err(bad("invalid_channel", "Có trang không đăng được."));
        };
        targets.push(h);
    }

    let scheduled = input.scheduled_for.is_some();
    let mut tx = posts.db().begin().await?;
    sqlx::query(
        "INSERT INTO posts (id, chain_id, content, media, scheduled_for, status, created_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(id)
    .bind(ctx.chain_id)
    .bind(&content)
    .bind(SqlJson(&input.media))
    .bind(input.scheduled_for)
    .bind(if scheduled { "scheduled" } else { "publishing" })
    .bind(ctx.member_id)
    .execute(&mut *tx)
    .await?;
    for h in &targets {
        sqlx::query(
            "INSERT INTO post_targets (post_id, chain_id, channel_id, status) VALUES ($1, $2, $3, $4)",
        )
        .bind(id)
        .bind(ctx.chain_id)
        .bind(h.channel_id)
        .bind(if scheduled { "scheduled" } else { "publishing" })
        .execute(&mut *tx)
        .await?;
    }
    audit::record(
        &mut *tx,
        Event::new(Actor::Member(ctx.member_id.0), "post.create")
            .chain(ctx.chain_id)
            .ip(client.ip_string())
            .target("post", id.0)
            .changes(json!({
                "channels": targets.iter().map(|h| h.name.as_str()).collect::<Vec<_>>(),
                "scheduled_for": input.scheduled_for,
            })),
    )
    .await?;
    tx.commit().await?;

    // Mỗi key Zernio 1 bài.
    let mut groups: BTreeMap<ZernioKeyId, Vec<&crewmate_channels::ChannelHandle>> = BTreeMap::new();
    for h in &targets {
        groups.entry(h.key_id).or_default().push(h);
    }
    for (key_id, group) in groups {
        let mut body = json!({
            "content": content,
            "platforms": group.iter().map(|h| json!({ "platform": h.platform, "accountId": h.account_id })).collect::<Vec<_>>(),
        });
        if !input.media.is_empty() {
            body["mediaItems"] = json!(input.media);
        }
        match input.scheduled_for {
            Some(at) => {
                body["scheduledFor"] = json!(at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
            }
            None => body["publishNow"] = json!(true),
        }
        let api = posts.channels().api(&group[0].key);
        let result = api.create_post(body, &format!("{id}-{key_id}")).await;
        for h in &group {
            let (zid, r) = match &result {
                Ok(resp) => {
                    let post = if resp["post"].is_object() {
                        &resp["post"]
                    } else {
                        resp
                    };
                    (
                        id_of(post),
                        target_result(resp, post, &h.account_id, &h.platform, scheduled),
                    )
                }
                Err(e) => {
                    tracing::warn!(error = %e, "đăng bài lên Zernio lỗi");
                    (
                        None,
                        TargetResult {
                            status: "failed",
                            url: None,
                            error: Some(e.to_string().chars().take(500).collect()),
                        },
                    )
                }
            };
            sqlx::query(
                "UPDATE post_targets SET zernio_post_id = $4, status = $5, url = $6, error = $7, updated_at = now()
                 WHERE chain_id = $1 AND post_id = $2 AND channel_id = $3",
            )
            .bind(ctx.chain_id)
            .bind(id)
            .bind(h.channel_id)
            .bind(zid)
            .bind(r.status)
            .bind(r.url)
            .bind(r.error)
            .execute(posts.db())
            .await?;
        }
    }
    refresh_post_status(&posts, ctx.chain_id, id).await?;
    let view = load_posts(&posts, ctx.chain_id, Some(id), None)
        .await?
        .pop()
        .ok_or_else(ApiError::not_found)?;
    Ok(Json(view))
}

/// Huỷ bài hẹn giờ (chưa đăng). Bài đã đăng thì xoá trên mạng xã hội.
#[utoipa::path(delete, path = "/api/chains/{chain_id}/posts/{post_id}", operation_id = "posts_cancel", tag = "posts",
    params(("chain_id" = ChainId, Path), ("post_id" = PostId, Path)),
    responses((status = 200, body = PostView), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody),
              (status = 409, description = "`not_scheduled`", body = ErrorBody),
              (status = 502, description = "`zernio_unreachable`", body = ErrorBody)))]
pub async fn cancel(
    State(posts): State<Posts>,
    ctx: ChainCtx,
    client: ClientInfo,
    p: Result<Path<PostPath>, PathRejection>,
) -> ApiResult<Json<PostView>> {
    let id = p
        .map(|Path(p)| p.post_id)
        .map_err(|_| ApiError::not_found())?;
    ctx.require(MENU, Level::Edit, None)?;
    let status: Option<String> =
        sqlx::query_scalar("SELECT status FROM posts WHERE chain_id = $1 AND id = $2")
            .bind(ctx.chain_id)
            .bind(id)
            .fetch_optional(posts.db())
            .await?;
    match status.as_deref() {
        None => return Err(ApiError::not_found()),
        Some("scheduled") => {}
        Some(_) => {
            return Err(ApiError::conflict(
                "not_scheduled",
                "Chỉ huỷ được bài đang hẹn giờ.",
            ));
        }
    }
    let targets: Vec<(ChannelId, Option<String>)> = sqlx::query_as(
        "SELECT channel_id, zernio_post_id FROM post_targets WHERE chain_id = $1 AND post_id = $2 AND status = 'scheduled'",
    )
    .bind(ctx.chain_id)
    .bind(id)
    .fetch_all(posts.db())
    .await?;
    let mut done = std::collections::HashSet::new();
    for (channel_id, zid) in &targets {
        let Some(zid) = zid else { continue };
        if !done.insert(zid.clone()) {
            continue;
        }
        if let Some(h) = posts.channels().handle(ctx.chain_id, *channel_id).await?
            && let Err(e) = posts.channels().api(&h.key).delete_post(zid).await
        {
            tracing::warn!(error = %e, "huỷ bài hẹn giờ lỗi");
            return Err(ApiError::new(
                StatusCode::BAD_GATEWAY,
                "zernio_unreachable",
                "Chưa huỷ được bên Zernio. Thử lại sau ít phút.",
            ));
        }
    }
    let mut tx = posts.db().begin().await?;
    sqlx::query(
        "UPDATE post_targets SET status = 'cancelled', updated_at = now() WHERE chain_id = $1 AND post_id = $2 AND status = 'scheduled'",
    )
    .bind(ctx.chain_id)
    .bind(id)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE posts SET status = 'cancelled', updated_at = now() WHERE chain_id = $1 AND id = $2",
    )
    .bind(ctx.chain_id)
    .bind(id)
    .execute(&mut *tx)
    .await?;
    audit::record(
        &mut *tx,
        Event::new(Actor::Member(ctx.member_id.0), "post.cancel")
            .chain(ctx.chain_id)
            .ip(client.ip_string())
            .target("post", id.0),
    )
    .await?;
    tx.commit().await?;
    let view = load_posts(&posts, ctx.chain_id, Some(id), None)
        .await?
        .pop()
        .ok_or_else(ApiError::not_found)?;
    Ok(Json(view))
}

/// Loại tệp nhận: ảnh JPEG / PNG / WebP / GIF, video MP4 / MOV.
fn media_kind(content_type: &str) -> Option<(&'static str, &'static str)> {
    match content_type {
        "image/jpeg" => Some(("image", "jpg")),
        "image/png" => Some(("image", "png")),
        "image/webp" => Some(("image", "webp")),
        "image/gif" => Some(("image", "gif")),
        "video/mp4" => Some(("video", "mp4")),
        "video/quicktime" => Some(("video", "mov")),
        _ => None,
    }
}

/// Kiểm vài byte đầu đúng loại tệp đã khai (không tin `Content-Type` của trình duyệt).
fn magic_ok(ext: &str, b: &[u8]) -> bool {
    match ext {
        "jpg" => b.starts_with(&[0xFF, 0xD8, 0xFF]),
        "png" => b.starts_with(b"\x89PNG\r\n\x1a\n"),
        "gif" => b.starts_with(b"GIF8"),
        "webp" => b.len() > 12 && &b[0..4] == b"RIFF" && &b[8..12] == b"WEBP",
        "mp4" | "mov" => b.len() > 12 && &b[4..8] == b"ftyp",
        _ => false,
    }
}

/// Tải 1 ảnh / video lên kho của Zernio (thân request = nội dung tệp, `Content-Type` = loại tệp).
#[utoipa::path(post, path = "/api/chains/{chain_id}/posts/media", operation_id = "posts_upload", tag = "posts",
    params(("chain_id" = ChainId, Path)),
    request_body(content = Vec<u8>, description = "Nội dung tệp", content_type = "application/octet-stream"),
    responses((status = 200, body = MediaItem), (status = 400, body = ErrorBody), (status = 403, body = ErrorBody),
              (status = 404, body = ErrorBody), (status = 409, description = "`no_key`", body = ErrorBody),
              (status = 413, body = ErrorBody), (status = 502, description = "`upload_failed`", body = ErrorBody)))]
pub async fn upload(
    State(posts): State<Posts>,
    ctx: ChainCtx,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<Json<MediaItem>> {
    ctx.require(MENU, Level::Edit, None)?;
    let content_type = headers
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(|v| {
            v.split(';')
                .next()
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase()
        })
        .unwrap_or_default();
    let Some((kind, ext)) = media_kind(&content_type) else {
        return Err(bad(
            "invalid_file_type",
            "Chỉ nhận ảnh JPG, PNG, WebP, GIF hoặc video MP4, MOV.",
        ));
    };
    if body.is_empty() || body.len() > MAX_UPLOAD || !magic_ok(ext, &body) {
        return Err(bad(
            "invalid_file",
            "Tệp rỗng, quá lớn hoặc không đúng loại.",
        ));
    }
    ratelimit::hit(
        posts.db(),
        &format!("posts_upload:{}", ctx.chain_id),
        UPLOAD_PER_CHAIN,
    )
    .await?;
    let Some(key) = posts.channels().any_key(ctx.chain_id).await? else {
        return Err(ApiError::conflict(
            "no_key",
            "Chưa có key Zernio. Thêm key trong Kênh kết nối trước.",
        ));
    };
    let api = posts.channels().api(&key);
    let filename = format!("{}.{ext}", Uuid::now_v7());
    let failed = |e: crewmate_channels::zernio::ZernioError| {
        tracing::warn!(error = %e, "tải tệp lên Zernio lỗi");
        ApiError::new(
            StatusCode::BAD_GATEWAY,
            "upload_failed",
            "Chưa tải được tệp lên. Thử lại sau ít phút.",
        )
    };
    let (upload_url, public_url) = api
        .presign(&filename, &content_type, body.len())
        .await
        .map_err(failed)?;
    api.upload(&upload_url, &content_type, body.to_vec())
        .await
        .map_err(failed)?;
    if !https_url(&public_url) {
        return Err(ApiError::new(
            StatusCode::BAD_GATEWAY,
            "upload_failed",
            "Zernio trả link tệp không hợp lệ.",
        ));
    }
    Ok(Json(MediaItem {
        kind: kind.into(),
        url: public_url,
    }))
}

const WRITER_PROMPT: &str = "Bạn viết bài đăng mạng xã hội (Facebook, Instagram, Threads) bằng tiếng Việt cho doanh nghiệp.\n\
    - Viết tự nhiên, gần gũi, 3–8 câu ngắn, có thể dùng vài emoji và 2–4 hashtag cuối bài.\n\
    - Không dùng markdown (không **, không #tiêu đề).\n\
    - Chỉ dùng thông tin người dùng đưa. Không tự bịa giá, khuyến mãi, địa chỉ, số điện thoại, ngày giờ.\n\
    - Chỉ trả về nội dung bài, không giải thích.";

/// AI viết giúp nội dung bài từ vài ý (hoặc viết lại bài đang soạn). Tính vào lượng dùng AI của doanh nghiệp.
#[utoipa::path(post, path = "/api/chains/{chain_id}/posts/ai-write", operation_id = "posts_ai_write", tag = "posts",
    params(("chain_id" = ChainId, Path)), request_body = AiWriteInput,
    responses((status = 200, body = AiWriteResult), (status = 400, body = ErrorBody), (status = 403, body = ErrorBody),
              (status = 404, body = ErrorBody), (status = 429, body = ErrorBody),
              (status = 503, description = "`ai_unavailable`", body = ErrorBody)))]
pub async fn ai_write(
    State(posts): State<Posts>,
    ctx: ChainCtx,
    Json(input): Json<AiWriteInput>,
) -> ApiResult<Json<AiWriteResult>> {
    ctx.require(MENU, Level::Edit, None)?;
    let brief = input.brief.trim();
    let draft = input.draft.as_deref().map(str::trim).unwrap_or_default();
    if brief.is_empty() && draft.is_empty() {
        return Err(bad("empty_brief", "Nhập vài ý cho bài viết."));
    }
    if brief.chars().count() > 1000 || draft.chars().count() > MAX_CONTENT {
        return Err(bad("invalid_brief", "Ý chính tối đa 1.000 ký tự."));
    }
    ratelimit::hit(
        posts.db(),
        &format!("posts_ai:{}", ctx.chain_id),
        AI_PER_CHAIN,
    )
    .await?;
    let chain_name: String = sqlx::query_scalar("SELECT name FROM chains WHERE id = $1")
        .bind(ctx.chain_id)
        .fetch_one(posts.db())
        .await?;
    let llm = match posts
        .ai()
        .acquire(UsageScope {
            chain_id: ctx.chain_id,
            branch_id: None,
            agent: None,
            is_test: false,
        })
        .await?
    {
        Ok(l) => l,
        Err(why) => {
            return Err(ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "ai_unavailable",
                why.message(),
            ));
        }
    };
    let mut ask = format!("Doanh nghiệp: {chain_name}\n");
    if !brief.is_empty() {
        ask.push_str(&format!("Ý chính: {brief}\n"));
    }
    if !draft.is_empty() {
        ask.push_str(&format!(
            "Bài đang soạn (viết lại cho hay hơn, giữ thông tin):\n{draft}\n"
        ));
    }
    let system = if llm.base_prompt().trim().is_empty() {
        WRITER_PROMPT.to_owned()
    } else {
        format!("{}\n\n{WRITER_PROMPT}", llm.base_prompt())
    };
    let res = llm
        .chat(&ChatRequest {
            messages: vec![
                Message::System { content: system },
                Message::User { content: ask },
            ],
            tools: Vec::new(),
            temperature: 0.7,
        })
        .await
        .map_err(|e| {
            tracing::warn!(error = %e, "AI viết bài lỗi");
            ApiError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "ai_unavailable",
                "AI đang lỗi, thử lại sau ít phút.",
            )
        })?;
    llm.count_reply().await;
    let content: String = res
        .content
        .replace("**", "")
        .trim()
        .chars()
        .take(MAX_CONTENT)
        .collect();
    if content.is_empty() {
        return Err(ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "ai_unavailable",
            "AI không viết được, thử lại với ý chính rõ hơn.",
        ));
    }
    Ok(Json(AiWriteResult { content }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_and_files() {
        assert!(https_url("https://cdn.zernio.com/a.jpg"));
        assert!(!https_url("http://cdn.zernio.com/a.jpg"));
        assert!(!https_url("https://user@evil.com/a.jpg"));
        assert!(magic_ok("png", b"\x89PNG\r\n\x1a\nxxxx"));
        assert!(!magic_ok("jpg", b"<html>"));
        assert_eq!(media_kind("image/svg+xml"), None);
    }

    #[test]
    fn reads_platform_result() {
        let resp = json!({ "post": { "_id": "z1", "status": "partial", "platforms": [
            { "platform": "facebook", "accountId": { "_id": "a1" }, "status": "published",
              "platformPostUrl": "https://facebook.com/p/1" },
            { "platform": "instagram", "accountId": "a2", "status": "failed", "errorMessage": "cần ảnh" }
        ]}});
        let post = &resp["post"];
        let fb = target_result(&resp, post, "a1", "facebook", false);
        assert_eq!(fb.status, "published");
        assert_eq!(fb.url.as_deref(), Some("https://facebook.com/p/1"));
        let ig = target_result(&resp, post, "a2", "instagram", false);
        assert_eq!(ig.status, "failed");
        assert_eq!(ig.error.as_deref(), Some("cần ảnh"));
    }
}
