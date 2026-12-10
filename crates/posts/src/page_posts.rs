//! "Bài trên trang": bài của 1 trang đọc từ Zernio (`GET /analytics`), gồm cả bài đăng thẳng trên mạng xã hội.
//!
//! Chỉ đọc, không lưu DB. Kết quả giữ trong bộ nhớ [`FRESH`] (Zernio giới hạn số lần gọi); Zernio báo quá tải
//! (429) thì trả bản cũ tới [`STALE`]. "Làm mới" chỉ bỏ qua bộ nhớ khi bản đang giữ đã cũ hơn [`MIN_REFRESH`].
//! Đọc phản hồi mềm (theo multi-social): bài ở `posts[]` hoặc `data[]`, kết quả từng trang ở `platformAnalytics[]`
//! hoặc `platforms[]`.

use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

use axum::{
    Json,
    extract::{Query, State, rejection::QueryRejection},
    http::StatusCode,
};
use chrono::{DateTime, Utc};
use crewmate_channels::{
    ChannelId,
    zernio::{ZernioError, id_of, text},
};
use crewmate_kernel::{
    ApiError, ApiResult,
    error::ErrorBody,
    ids::ChainId,
    ratelimit::{self, Limit},
};
use crewmate_org::{ChainCtx, Level};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use utoipa::{IntoParams, ToSchema};

use crate::{
    MENU, Posts,
    handlers::{bad, channels_of, https_url, same_account},
};

/// Số bài mỗi trang (như multi-social).
const LIMIT: u32 = 24;
const MAX_PAGE: u32 = 50;
const FRESH: Duration = Duration::from_secs(120);
const STALE: Duration = Duration::from_secs(20 * 60);
const MIN_REFRESH: Duration = Duration::from_secs(15);
/// Lần hỏi Zernio thật (không tính lần lấy từ bộ nhớ): tối đa 30 / phút / doanh nghiệp.
const FETCH_PER_CHAIN: Limit = Limit::new(30, 60);
const MAX_CACHE_ENTRIES: usize = 2000;
const MAX_TEXT: usize = 5000;

/// (doanh nghiệp, kênh, trang) → (lúc lấy, kết quả).
pub(crate) type Cache = HashMap<(ChainId, ChannelId, u32), (Instant, PagePostsResult)>;

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct PagePostsQuery {
    pub channel_id: ChannelId,
    /// Từ 1.
    pub page: Option<u32>,
    /// Lấy lại từ Zernio (bỏ qua bản giữ tạm nếu đã cũ hơn 15 giây).
    pub refresh: Option<bool>,
}

/// Số liệu tương tác (trống = Zernio không có số này cho nền tảng / bài đó).
#[derive(Clone, Default, Serialize, ToSchema)]
pub struct PagePostMetrics {
    pub likes: Option<i64>,
    pub comments: Option<i64>,
    pub shares: Option<i64>,
    pub views: Option<i64>,
    pub reach: Option<i64>,
    pub impressions: Option<i64>,
}

#[derive(Clone, Serialize, ToSchema)]
pub struct PagePost {
    pub id: String,
    pub content: String,
    pub published_at: DateTime<Utc>,
    /// Link bài trên mạng xã hội.
    pub url: Option<String>,
    /// Số ảnh / video trong bài.
    pub media_count: usize,
    pub metrics: PagePostMetrics,
}

#[derive(Clone, Serialize, ToSchema)]
pub struct PagePostsResult {
    pub items: Vec<PagePost>,
    pub page: u32,
    pub has_more: bool,
    /// Lúc lấy từ Zernio.
    pub fetched_at: DateTime<Utc>,
    /// Zernio đang giới hạn số lần gọi → đây là bản lấy trước đó.
    pub stale: bool,
}

fn metric(v: &Value) -> Option<i64> {
    v.as_i64()
        .or_else(|| {
            v.as_f64()
                .filter(|f| f.is_finite())
                .map(|f| f.round() as i64)
        })
        .filter(|n| *n >= 0)
}

fn time(v: &Value) -> Option<DateTime<Utc>> {
    v.as_str()
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|d| d.with_timezone(&Utc))
}

/// 1 bài trong phản hồi `/analytics` → bài của đúng trang này (bỏ bài lỗi / chưa đăng / của trang khác).
pub(crate) fn read_post(p: &Value, account: &str, platform: &str) -> Option<PagePost> {
    let list = p["platformAnalytics"]
        .as_array()
        .or_else(|| p["platforms"].as_array());
    let detail = list.and_then(|l| {
        l.iter().find(|e| {
            same_account(e, account) && e["platform"].as_str().is_none_or(|x| x == platform)
        })
    });
    match detail {
        Some(d) => {
            if text(&d["status"]).is_some_and(|s| s != "published") {
                return None;
            }
        }
        None => {
            // Bài 1 trang (bài đăng thẳng trên mạng xã hội): không có danh sách trang con.
            if list.is_some_and(|l| !l.is_empty())
                || p["platform"].as_str().is_some_and(|x| x != platform)
            {
                return None;
            }
            if text(&p["status"]).is_some_and(|s| s != "published") {
                return None;
            }
        }
    }
    let d = detail.unwrap_or(p);
    let published_at = time(&d["publishedAt"])
        .or_else(|| time(&p["publishedAt"]))
        .or_else(|| time(&p["scheduledFor"]))
        .or_else(|| time(&p["createdAt"]))?;
    let id = text(&p["postId"])
        .or_else(|| id_of(p))
        .or_else(|| text(&d["platformPostId"]))
        .or_else(|| text(&p["platformPostId"]))?;
    let analytics = if d["analytics"].is_object() {
        &d["analytics"]
    } else {
        &p["analytics"]
    };
    Some(PagePost {
        id: id.chars().take(200).collect(),
        content: text(&p["content"])
            .unwrap_or_default()
            .trim()
            .chars()
            .take(MAX_TEXT)
            .collect(),
        published_at,
        url: text(&d["platformPostUrl"])
            .or_else(|| text(&p["platformPostUrl"]))
            .filter(|u| https_url(u)),
        media_count: p["mediaItems"].as_array().map_or(0, Vec::len),
        metrics: PagePostMetrics {
            likes: metric(&analytics["likes"]),
            comments: metric(&analytics["comments"]),
            shares: metric(&analytics["shares"]),
            views: metric(&analytics["views"]),
            reach: metric(&analytics["reach"]),
            impressions: metric(&analytics["impressions"]),
        },
    })
}

pub(crate) fn read_page(resp: &Value, account: &str, platform: &str, page: u32) -> PagePostsResult {
    let raw = resp["posts"]
        .as_array()
        .or_else(|| resp["data"].as_array())
        .map(Vec::as_slice)
        .unwrap_or_default();
    let pg = &resp["pagination"];
    let has_more = pg["hasMore"]
        .as_bool()
        .or_else(|| pg["pages"].as_u64().map(|n| u64::from(page) < n))
        .unwrap_or(raw.len() >= LIMIT as usize)
        && !raw.is_empty()
        && page < MAX_PAGE;
    PagePostsResult {
        items: raw
            .iter()
            .filter_map(|p| read_post(p, account, platform))
            .collect(),
        page,
        has_more,
        fetched_at: Utc::now(),
        stale: false,
    }
}

fn zernio_failed(e: &ZernioError) -> ApiError {
    match e.status() {
        Some(StatusCode::TOO_MANY_REQUESTS) => ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "zernio_busy",
            "Zernio đang giới hạn số lần gọi. Thử lại sau ít phút.",
        ),
        Some(StatusCode::UNAUTHORIZED) => ApiError::conflict(
            "key_rejected",
            "Key Zernio của trang này bị từ chối. Kiểm tra lại trong Kênh kết nối.",
        ),
        Some(StatusCode::PAYMENT_REQUIRED | StatusCode::FORBIDDEN) => ApiError::conflict(
            "analytics_unavailable",
            "Tài khoản Zernio của trang này chưa có quyền xem bài trên trang (Analytics).",
        ),
        _ => ApiError::new(
            StatusCode::BAD_GATEWAY,
            "zernio_unreachable",
            "Chưa lấy được bài từ Zernio. Thử lại sau ít phút.",
        ),
    }
}

/// Bài của 1 trang (mới nhất trước), gồm cả bài đăng thẳng trên mạng xã hội, kèm số liệu tương tác.
#[utoipa::path(get, path = "/api/chains/{chain_id}/posts/page-posts", operation_id = "posts_page_posts", tag = "posts",
    params(("chain_id" = ChainId, Path), PagePostsQuery),
    responses((status = 200, body = PagePostsResult), (status = 400, body = ErrorBody), (status = 403, body = ErrorBody),
              (status = 404, body = ErrorBody),
              (status = 409, description = "`analytics_unavailable` / `key_rejected`", body = ErrorBody),
              (status = 429, description = "`zernio_busy` / quá nhiều lần", body = ErrorBody),
              (status = 502, description = "`zernio_unreachable`", body = ErrorBody)))]
pub async fn list(
    State(posts): State<Posts>,
    ctx: ChainCtx,
    query: Result<Query<PagePostsQuery>, QueryRejection>,
) -> ApiResult<Json<PagePostsResult>> {
    ctx.require(MENU, Level::View, None)?;
    let Query(q) = query.map_err(|_| bad("invalid_query", "Tham số sai."))?;
    let page = q.page.unwrap_or(1);
    if !(1..=MAX_PAGE).contains(&page) {
        return Err(bad("invalid_query", "Trang không hợp lệ."));
    }
    if !channels_of(&posts, ctx.chain_id)
        .await?
        .iter()
        .any(|c| c.id == q.channel_id)
    {
        return Err(bad(
            "invalid_channel",
            "Trang này không xem được (đã ngắt hoặc chưa hỗ trợ).",
        ));
    }
    let key = (ctx.chain_id, q.channel_id, page);
    let cached = posts.page_cache().get(&key).cloned();
    if let Some((at, r)) = &cached {
        let age = at.elapsed();
        if age < FRESH && !(q.refresh == Some(true) && age >= MIN_REFRESH) {
            return Ok(Json(r.clone()));
        }
    }
    let Some(h) = posts.channels().handle(ctx.chain_id, q.channel_id).await? else {
        return Err(bad("invalid_channel", "Trang này không xem được."));
    };
    ratelimit::hit(
        posts.db(),
        &format!("posts_page:{}", ctx.chain_id),
        FETCH_PER_CHAIN,
    )
    .await?;
    match posts
        .channels()
        .api(&h.key)
        .page_posts(&h.account_id, &h.platform, page, LIMIT)
        .await
    {
        Ok(resp) => {
            let r = read_page(&resp, &h.account_id, &h.platform, page);
            let mut cache = posts.page_cache();
            cache.retain(|_, (at, _)| at.elapsed() < STALE);
            if cache.len() < MAX_CACHE_ENTRIES {
                cache.insert(key, (Instant::now(), r.clone()));
            }
            Ok(Json(r))
        }
        Err(e) => {
            tracing::warn!(error = %e, "lấy bài trên trang từ Zernio lỗi");
            if e.status() == Some(StatusCode::TOO_MANY_REQUESTS)
                && let Some((at, mut r)) = cached
                && at.elapsed() < STALE
            {
                r.stale = true;
                return Ok(Json(r));
            }
            Err(zernio_failed(&e))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_page_posts_softly() {
        let resp = json!({ "posts": [
            // Bài đăng thẳng trên Facebook (không qua Zernio).
            { "_id": "x1", "platform": "facebook", "content": " Hoa về ", "publishedAt": "2026-12-01T02:00:00Z",
              "platformPostUrl": "https://facebook.com/p/x1", "mediaItems": [{ "url": "https://a" }],
              "analytics": { "likes": 12, "comments": 3.0, "reach": -1 } },
            // Bài nhiều trang qua Zernio: lấy đúng trang của mình.
            { "postId": "z2", "content": "Sale", "platformAnalytics": [
                { "platform": "facebook", "accountId": { "_id": "other" }, "status": "published" },
                { "platform": "facebook", "accountId": "acc1", "status": "published",
                  "publishedAt": "2026-12-02T02:00:00Z", "platformPostUrl": "http://insecure",
                  "analytics": { "views": 100 } } ] },
            // Trang khác / lỗi / không có ngày → bỏ.
            { "_id": "x3", "platform": "instagram", "publishedAt": "2026-12-01T02:00:00Z" },
            { "postId": "z4", "platforms": [{ "platform": "facebook", "accountId": "acc1", "status": "failed" }],
              "publishedAt": "2026-12-01T02:00:00Z" },
            { "_id": "x5", "platform": "facebook" }
        ], "pagination": { "page": 1, "pages": 3 } });
        let r = read_page(&resp, "acc1", "facebook", 1);
        assert_eq!(r.items.len(), 2);
        assert!(r.has_more);
        let a = &r.items[0];
        assert_eq!(
            (a.id.as_str(), a.content.as_str(), a.media_count),
            ("x1", "Hoa về", 1)
        );
        assert_eq!(
            (a.metrics.likes, a.metrics.comments, a.metrics.reach),
            (Some(12), Some(3), None)
        );
        assert_eq!(a.url.as_deref(), Some("https://facebook.com/p/x1"));
        let b = &r.items[1];
        assert_eq!(b.id, "z2");
        assert_eq!(b.metrics.views, Some(100));
        assert_eq!(b.url, None, "link không phải https bị bỏ");
        assert_eq!(b.published_at.to_rfc3339(), "2026-12-02T02:00:00+00:00");
        assert!(!read_page(&resp, "acc1", "facebook", 3).has_more);
        assert!(!read_page(&json!({ "data": [] }), "acc1", "facebook", 1).has_more);
    }
}
