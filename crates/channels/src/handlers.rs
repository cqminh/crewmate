//! Trang Kênh kết nối: danh sách mạng xã hội + kênh đã nối + key Zernio (chỉ chủ doanh nghiệp thấy key).

use axum::{
    Json,
    extract::{Path, State, rejection::PathRejection},
    http::StatusCode,
};
use chrono::{DateTime, Utc};
use crewmate_apps::Level;
use crewmate_audit::{self as audit, Actor, Event};
use crewmate_kernel::{ApiError, ApiResult, error::ErrorBody, http::ClientInfo, ids::ChainId};
use crewmate_org::ChainCtx;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgExecutor;
use utoipa::ToSchema;

use crate::{ChannelId, Channels, Feature, KEY_PURPOSE, MENU, PLATFORMS, ZernioKeyId, platform};

/// Số kết nối miễn phí của 1 tài khoản Zernio (gợi ý trên giao diện; trả phí thì không giới hạn).
pub const FREE_PER_KEY: i64 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum ChannelStatus {
    Connected,
    /// Mạng xã hội báo mất kết nối (đổi mật khẩu, gỡ quyền…) hoặc key bị Zernio từ chối.
    Error,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ChannelView {
    pub id: ChannelId,
    pub platform: String,
    pub name: String,
    pub username: Option<String>,
    pub avatar_url: Option<String>,
    pub status: ChannelStatus,
    /// Lý do khi `status = error`.
    pub status_detail: Option<String>,
    pub connected_at: DateTime<Utc>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct PlatformView {
    pub key: String,
    pub name: String,
    pub summary: String,
    pub features: Vec<Feature>,
    /// `false` = "Sắp có".
    pub available: bool,
    /// Kênh đã nối của nền tảng này (cũ trước).
    pub channels: Vec<ChannelView>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum KeyStatus {
    Ok,
    /// Zernio từ chối key (đã xoá / đổi bên Zernio).
    Invalid,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct KeyView {
    pub id: ZernioKeyId,
    pub name: String,
    /// 4 ký tự cuối.
    pub key_hint: String,
    pub status: KeyStatus,
    /// Đang nhận tin từ Zernio (đã đăng ký webhook).
    pub receiving: bool,
    /// Lý do chưa nhận được tin.
    pub webhook_error: Option<String>,
    /// Số kênh đang dùng key này.
    pub channel_count: i64,
    /// Zernio vừa báo hết kết nối miễn phí (trong 24 giờ qua).
    pub full: bool,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ChannelsPage {
    pub platforms: Vec<PlatformView>,
    /// Key Zernio — chỉ chủ doanh nghiệp thấy (người khác: rỗng).
    pub keys: Vec<KeyView>,
    /// Người xem kết nối / ngắt / quản lý key được (chủ doanh nghiệp).
    pub can_manage: bool,
    /// Số kết nối miễn phí của 1 tài khoản Zernio.
    pub free_per_key: i64,
    /// Máy chủ có khoá mã hoá để lưu key.
    pub encryption_ready: bool,
    /// Máy chủ có địa chỉ https công khai để nhận tin.
    pub receiving_ready: bool,
}

#[derive(sqlx::FromRow)]
struct ChannelRow {
    id: ChannelId,
    platform: String,
    name: String,
    username: Option<String>,
    avatar_url: Option<String>,
    status: String,
    status_detail: Option<String>,
    connected_at: DateTime<Utc>,
}

async fn live_channels<'e>(
    db: impl PgExecutor<'e>,
    chain_id: ChainId,
) -> ApiResult<Vec<ChannelRow>> {
    Ok(sqlx::query_as(
        "SELECT id, platform, name, username, avatar_url, status, status_detail, connected_at
         FROM channels WHERE chain_id = $1 AND status <> 'disconnected' ORDER BY connected_at, id",
    )
    .bind(chain_id)
    .fetch_all(db)
    .await?)
}

#[derive(sqlx::FromRow)]
struct KeyRow {
    id: ZernioKeyId,
    name: String,
    key_hint: String,
    status: String,
    webhook_id: Option<String>,
    webhook_error: Option<String>,
    channel_count: i64,
    full: bool,
    created_at: DateTime<Utc>,
}

pub(crate) async fn page_of(ch: &Channels, ctx: &ChainCtx) -> ApiResult<ChannelsPage> {
    let mut rows = live_channels(ch.db(), ctx.chain_id).await?;
    let keys: Vec<KeyRow> = if ctx.is_owner {
        sqlx::query_as(
            "SELECT k.id, k.name, k.key_hint, k.status, k.webhook_id, k.webhook_error, k.created_at,
                 (SELECT count(*) FROM channels c WHERE c.chain_id = k.chain_id AND c.key_id = k.id
                    AND c.status <> 'disconnected') AS channel_count,
                 coalesce(k.full_at > now() - interval '1 day', false) AS full
             FROM zernio_keys k WHERE k.chain_id = $1 ORDER BY k.created_at",
        )
        .bind(ctx.chain_id)
        .fetch_all(ch.db())
        .await?
    } else {
        Vec::new()
    };
    let platforms = PLATFORMS
        .iter()
        .map(|p| {
            let (mine, rest): (Vec<_>, Vec<_>) = rows.drain(..).partition(|r| r.platform == p.key);
            rows = rest;
            PlatformView {
                key: p.key.to_owned(),
                name: p.name.to_owned(),
                summary: p.summary.to_owned(),
                features: p.features.to_vec(),
                available: p.available,
                channels: mine.into_iter().map(view).collect(),
            }
        })
        .collect();
    Ok(ChannelsPage {
        platforms,
        keys: keys
            .into_iter()
            .map(|k| KeyView {
                id: k.id,
                name: k.name,
                key_hint: k.key_hint,
                status: if k.status == "invalid" {
                    KeyStatus::Invalid
                } else {
                    KeyStatus::Ok
                },
                receiving: k.webhook_id.is_some() && k.webhook_error.is_none(),
                webhook_error: k.webhook_error,
                channel_count: k.channel_count,
                full: k.full,
                created_at: k.created_at,
            })
            .collect(),
        can_manage: ctx.is_owner,
        free_per_key: FREE_PER_KEY,
        encryption_ready: ch.0.cipher.is_some(),
        receiving_ready: ch.webhook_url(ZernioKeyId::new()).is_some(),
    })
}

fn view(r: ChannelRow) -> ChannelView {
    ChannelView {
        id: r.id,
        platform: r.platform,
        name: r.name,
        username: r.username,
        avatar_url: r.avatar_url,
        status: if r.status == "connected" {
            ChannelStatus::Connected
        } else {
            ChannelStatus::Error
        },
        status_detail: r.status_detail,
        connected_at: r.connected_at,
    }
}

/// Trang Kênh kết nối.
#[utoipa::path(get, path = "/api/chains/{chain_id}/channels", operation_id = "channels_page", tag = "channels",
    params(("chain_id" = ChainId, Path)),
    responses((status = 200, body = ChannelsPage), (status = 403, body = ErrorBody),
              (status = 404, body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn page(State(ch): State<Channels>, ctx: ChainCtx) -> ApiResult<Json<ChannelsPage>> {
    ctx.require(MENU, Level::View, None)?;
    Ok(Json(page_of(&ch, &ctx).await?))
}

#[derive(Deserialize)]
pub struct ChannelPath {
    #[allow(dead_code)]
    chain_id: ChainId,
    channel_id: ChannelId,
}

pub(crate) fn audit_event(ctx: &ChainCtx, action: &'static str, client: &ClientInfo) -> Event {
    Event::new(Actor::Member(ctx.member_id.0), action)
        .chain(ctx.chain_id)
        .ip(client.ip_string())
}

/// Ngắt 1 kênh (chỉ chủ doanh nghiệp): ngắt bên Zernio rồi đánh dấu đã ngắt. Hội thoại cũ vẫn giữ.
#[utoipa::path(delete, path = "/api/chains/{chain_id}/channels/{channel_id}", operation_id = "channel_disconnect", tag = "channels",
    params(("chain_id" = ChainId, Path), ("channel_id" = ChannelId, Path)),
    responses((status = 200, body = ChannelsPage), (status = 403, description = "`owner_only`", body = ErrorBody),
              (status = 404, body = ErrorBody), (status = 423, body = ErrorBody),
              (status = 502, description = "`zernio_unreachable`", body = ErrorBody)))]
pub async fn disconnect(
    State(ch): State<Channels>,
    client: ClientInfo,
    ctx: ChainCtx,
    path: Result<Path<ChannelPath>, PathRejection>,
) -> ApiResult<Json<ChannelsPage>> {
    let id = path
        .map(|Path(p)| p.channel_id)
        .map_err(|_| ApiError::not_found())?;
    ctx.require_owner()?;
    let row: Option<(String, String, String, Option<String>)> = sqlx::query_as(
        "SELECT c.platform, c.name, c.account_id, k.key_enc
         FROM channels c LEFT JOIN zernio_keys k ON k.chain_id = c.chain_id AND k.id = c.key_id
         WHERE c.chain_id = $1 AND c.id = $2 AND c.status <> 'disconnected'",
    )
    .bind(ctx.chain_id)
    .bind(id)
    .fetch_optional(ch.db())
    .await?;
    let (platform_key, name, account_id, key_enc) = row.ok_or_else(ApiError::not_found)?;
    if let Some(sealed) = key_enc {
        let key = ch.open(KEY_PURPOSE, &sealed)?;
        // Key bị Zernio từ chối thì bên đó không còn giữ kết nối của mình → vẫn ngắt bên mình.
        if let Err(e) = ch
            .zernio()
            .with_key(key.expose())
            .disconnect_account(&account_id)
            .await
            && !e.is_auth()
        {
            tracing::warn!("ngắt kênh bên Zernio lỗi: {e}");
            return Err(ApiError::new(
                StatusCode::BAD_GATEWAY,
                "zernio_unreachable",
                "Chưa ngắt được bên Zernio. Thử lại sau ít phút.",
            ));
        }
    }
    let mut tx = ch.db().begin().await?;
    sqlx::query(
        "UPDATE channels SET status = 'disconnected', status_detail = NULL, updated_at = now()
         WHERE chain_id = $1 AND id = $2",
    )
    .bind(ctx.chain_id)
    .bind(id)
    .execute(&mut *tx)
    .await?;
    audit::record(
        &mut *tx,
        audit_event(&ctx, "channel.disconnect", &client)
            .target("channel", id.0)
            .changes(json!({
                "platform": platform(&platform_key).map_or(platform_key.as_str(), |p| p.name),
                "name": name,
            })),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(page_of(&ch, &ctx).await?))
}
