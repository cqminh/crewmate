//! Kết nối 1 mạng xã hội: chọn key Zernio còn chỗ → link cấp quyền → mạng xã hội đưa trình duyệt về
//! `GET /api/connect/zernio/{token}` → kiểm tài khoản vừa nối thuộc đúng profile của doanh nghiệp → lưu kênh.

use std::collections::HashMap;

use axum::{
    Json,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Redirect, Response},
};
use chrono::{Duration, Utc};
use crewmate_audit::{self as audit, Actor, Event};
use crewmate_identity::CurrentUser;
use crewmate_kernel::{
    ApiError, ApiResult, crypto,
    error::ErrorBody,
    ids::{ChainId, MemberId, UserId},
};
use crewmate_org::ChainCtx;
use serde::{Deserialize, Serialize};
use serde_json::json;
use utoipa::ToSchema;

use crate::{
    ChannelId, Channels, KEY_PURPOSE, ZernioKeyId,
    keys::zernio_error,
    platform,
    zernio::{AccountInfo, ZernioApi, ZernioError},
};

/// Phiên kết nối sống bao lâu (người dùng đăng nhập mạng xã hội, chọn trang…).
const CONNECT_MINUTES: i64 = 30;

#[derive(Deserialize, ToSchema)]
pub struct ConnectInput {
    /// Tên nền tảng, vd `facebook`.
    pub platform: String,
}

#[derive(Serialize, ToSchema)]
pub struct ConnectStart {
    /// Mở link này (cửa sổ mới hoặc cả trang) để cấp quyền.
    pub url: String,
}

/// Địa chỉ web người dùng đang mở (để mạng xã hội quay về đúng chỗ có phiên đăng nhập).
/// `Origin` đã được middleware kiểm là địa chỉ của app.
fn app_origin(ch: &Channels, headers: &HeaderMap) -> ApiResult<String> {
    headers
        .get(header::ORIGIN)
        .and_then(|v| v.to_str().ok())
        .filter(|o| o.starts_with("http://") || o.starts_with("https://"))
        .map(str::to_owned)
        .or_else(|| ch.0.public_base_url.clone())
        .ok_or_else(|| {
            ApiError::bad_request("bad_origin", "Không xác định được địa chỉ trang web.")
        })
}

/// 1 key ứng viên để kết nối.
struct Candidate {
    id: ZernioKeyId,
    key: String,
    profile_id: Option<String>,
    /// Số tài khoản đang nối trong workspace Zernio của key (mọi doanh nghiệp / tự nối tay).
    accounts: usize,
    full: bool,
}

/// Bắt đầu kết nối (chỉ chủ doanh nghiệp): hệ thống tự chọn key Zernio còn ít kết nối nhất.
#[utoipa::path(post, path = "/api/chains/{chain_id}/channels/connect", operation_id = "channel_connect_start", tag = "channels", request_body = ConnectInput,
    params(("chain_id" = ChainId, Path)),
    responses((status = 200, body = ConnectStart),
              (status = 400, description = "`unknown_platform` / `platform_unavailable`", body = ErrorBody),
              (status = 403, description = "`owner_only`", body = ErrorBody),
              (status = 404, body = ErrorBody),
              (status = 409, description = "`no_key` (chưa có key) / `no_capacity` (mọi key hết kết nối miễn phí)", body = ErrorBody),
              (status = 423, body = ErrorBody),
              (status = 502, description = "`zernio_unreachable`", body = ErrorBody),
              (status = 503, description = "`encryption_unavailable`", body = ErrorBody)))]
pub async fn start(
    State(ch): State<Channels>,
    ctx: ChainCtx,
    headers: HeaderMap,
    Json(input): Json<ConnectInput>,
) -> ApiResult<Json<ConnectStart>> {
    ctx.require_owner()?;
    let p = platform(&input.platform)
        .ok_or_else(|| ApiError::bad_request("unknown_platform", "Không có mạng xã hội này."))?;
    if !p.available {
        return Err(ApiError::bad_request(
            "platform_unavailable",
            format!("{} sẽ hỗ trợ trong thời gian tới.", p.name),
        ));
    }
    let origin = app_origin(&ch, &headers)?;
    let rows: Vec<(ZernioKeyId, String, Option<String>, bool)> = sqlx::query_as(
        "SELECT id, key_enc, profile_id, coalesce(full_at > now() - interval '1 day', false)
         FROM zernio_keys WHERE chain_id = $1 AND status = 'ok' ORDER BY created_at",
    )
    .bind(ctx.chain_id)
    .fetch_all(ch.db())
    .await?;
    if rows.is_empty() {
        return Err(ApiError::conflict(
            "no_key",
            "Chưa có key Zernio. Thêm key ở mục \"Key Zernio\" phía dưới rồi kết nối lại.",
        ));
    }
    let mut candidates = Vec::new();
    let mut last_error = None;
    for (id, sealed, profile_id, full) in rows {
        let key = ch.open(KEY_PURPOSE, &sealed)?;
        match ch.zernio().with_key(key.expose()).list_accounts(None).await {
            Ok(list) => candidates.push(Candidate {
                id,
                key: key.expose().to_owned(),
                profile_id,
                accounts: list.iter().filter(|a| a["isActive"] != false).count(),
                full,
            }),
            Err(e) => {
                if e.is_auth() {
                    mark_invalid(&ch, ctx.chain_id, id).await?;
                }
                last_error = Some(e);
            }
        }
    }
    // Key còn chỗ trước: chưa bị báo hết chỗ, ít tài khoản nhất.
    candidates.sort_by_key(|c| (c.full, c.accounts));
    let chain_name: String = sqlx::query_scalar("SELECT name FROM chains WHERE id = $1")
        .bind(ctx.chain_id)
        .fetch_one(ch.db())
        .await?;
    let token = crypto::random_token();
    let redirect = format!("{origin}/api/connect/zernio/{token}");
    let mut any_full = false;
    for c in candidates {
        let api = ch.zernio().with_key(&c.key);
        let result = async {
            let profile =
                ensure_profile(&ch, &api, ctx.chain_id, c.id, c.profile_id, &chain_name).await?;
            api.connect_url(p.key, &profile, &redirect, p.scopes).await
        }
        .await;
        match result {
            Ok(url) => {
                sqlx::query(
                    "INSERT INTO channel_connects (token_hash, chain_id, key_id, member_id, user_id, platform, expires_at)
                     VALUES ($1, $2, $3, $4, $5, $6, $7)",
                )
                .bind(crypto::sha256(&[token.as_bytes()]))
                .bind(ctx.chain_id)
                .bind(c.id)
                .bind(ctx.member_id)
                .bind(ctx.user_id)
                .bind(p.key)
                .bind(Utc::now() + Duration::minutes(CONNECT_MINUTES))
                .execute(ch.db())
                .await?;
                sqlx::query("DELETE FROM channel_connects WHERE expires_at < now()")
                    .execute(ch.db())
                    .await?;
                return Ok(Json(ConnectStart { url }));
            }
            Err(e) if e.is_free_tier() => {
                any_full = true;
                mark_full(&ch, ctx.chain_id, c.id).await?;
            }
            Err(e) => {
                if e.is_auth() {
                    mark_invalid(&ch, ctx.chain_id, c.id).await?;
                }
                last_error = Some(e);
            }
        }
    }
    if any_full {
        return Err(no_capacity());
    }
    Err(last_error.map_or_else(
        || {
            ApiError::conflict(
                "no_key",
                "Không còn key Zernio dùng được. Thêm key mới rồi thử lại.",
            )
        },
        |e| {
            if e.is_auth() {
                ApiError::conflict(
                    "no_key",
                    "Zernio từ chối các key hiện có (đã xoá hoặc đổi). Thêm key mới rồi thử lại.",
                )
            } else {
                zernio_error(&e)
            }
        },
    ))
}

fn no_capacity() -> ApiError {
    ApiError::conflict(
        "no_capacity",
        "Các tài khoản Zernio đã dùng hết kết nối miễn phí. Thêm key của 1 tài khoản Zernio khác (mỗi tài khoản miễn phí 2 kết nối) rồi kết nối lại.",
    )
}

/// Profile của doanh nghiệp trong workspace của key (`externalId` = id doanh nghiệp).
async fn ensure_profile(
    ch: &Channels,
    api: &ZernioApi<'_>,
    chain_id: ChainId,
    key_id: ZernioKeyId,
    known: Option<String>,
    chain_name: &str,
) -> Result<String, ZernioError> {
    if let Some(p) = known {
        return Ok(p);
    }
    let external = chain_id.to_string();
    let profile = match api.find_profile(&external).await? {
        Some(p) => p,
        None => {
            // Tên profile phải duy nhất trong workspace (1 key dùng cho nhiều doanh nghiệp được) → kèm 8 ký tự id.
            let name: String = chain_name.chars().take(40).collect();
            match api
                .create_profile(&format!("{name} · {}", &external[..8]), &external)
                .await
            {
                Ok(p) => p,
                // Gói Free cũ của Zernio chỉ cho 2 profile (402) — khác hết chỗ kết nối: key là của chủ
                // doanh nghiệp → dùng profile có sẵn (mặc định trước). Không có cái nào → báo lỗi gốc.
                Err(e) if e.is_free_tier() => api.usable_profile().await?.ok_or(e)?,
                Err(e) => return Err(e),
            }
        }
    };
    if let Err(e) =
        sqlx::query("UPDATE zernio_keys SET profile_id = $3 WHERE chain_id = $1 AND id = $2")
            .bind(chain_id)
            .bind(key_id)
            .bind(&profile)
            .execute(ch.db())
            .await
    {
        tracing::warn!("lưu profile Zernio lỗi: {e}");
    }
    Ok(profile)
}

async fn mark_invalid(ch: &Channels, chain_id: ChainId, id: ZernioKeyId) -> ApiResult<()> {
    sqlx::query("UPDATE zernio_keys SET status = 'invalid' WHERE chain_id = $1 AND id = $2")
        .bind(chain_id)
        .bind(id)
        .execute(ch.db())
        .await?;
    Ok(())
}

async fn mark_full(ch: &Channels, chain_id: ChainId, id: ZernioKeyId) -> ApiResult<()> {
    sqlx::query("UPDATE zernio_keys SET full_at = now() WHERE chain_id = $1 AND id = $2")
        .bind(chain_id)
        .bind(id)
        .execute(ch.db())
        .await?;
    Ok(())
}

/// Lỗi kết nối hiện cho người dùng (qua `?connect_error=` trên trang Kênh kết nối).
pub(crate) struct ConnectFail(pub String);

impl From<ApiError> for ConnectFail {
    fn from(e: ApiError) -> Self {
        match e {
            ApiError::Client { message, .. } => Self(message),
            other => {
                tracing::error!("hoàn tất kết nối lỗi: {other:?}");
                Self("Không hoàn tất được kết nối. Vui lòng thử lại.".into())
            }
        }
    }
}

impl From<sqlx::Error> for ConnectFail {
    fn from(e: sqlx::Error) -> Self {
        ApiError::from(e).into()
    }
}

impl From<ZernioError> for ConnectFail {
    fn from(e: ZernioError) -> Self {
        tracing::warn!("Zernio lỗi khi hoàn tất kết nối: {e}");
        if e.is_free_tier() {
            Self(no_capacity_message())
        } else {
            Self("Chưa liên lạc được với Zernio để hoàn tất kết nối. Vui lòng thử lại.".into())
        }
    }
}

fn no_capacity_message() -> String {
    match no_capacity() {
        ApiError::Client { message, .. } => message,
        _ => String::new(),
    }
}

#[derive(sqlx::FromRow)]
pub(crate) struct Pending {
    pub(crate) chain_id: ChainId,
    pub(crate) key_id: ZernioKeyId,
    pub(crate) member_id: MemberId,
    pub(crate) user_id: UserId,
    pub(crate) platform: String,
}

/// Mạng xã hội (qua Zernio) đưa trình duyệt về sau khi cấp quyền → lưu kênh → chuyển về trang Kênh kết nối
/// (`?connected=` hoặc `?connect_error=`). Token dùng 1 lần, chỉ đúng người đã bấm kết nối.
#[utoipa::path(get, path = "/api/connect/zernio/{token}", operation_id = "channel_connect_callback", tag = "channels",
    params(("token" = String, Path, description = "Token 1 lần của phiên kết nối")),
    responses((status = 303, description = "Chuyển về trang Kênh kết nối (hoặc trang đăng nhập)")))]
pub async fn callback(
    State(ch): State<Channels>,
    user: Option<CurrentUser>,
    Path(token): Path<String>,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    let Some(user) = user else {
        return Redirect::to("/login").into_response();
    };
    let pending: Option<Pending> = match sqlx::query_as(
        "DELETE FROM channel_connects WHERE token_hash = $1 AND expires_at > now()
         RETURNING chain_id, key_id, member_id, user_id, platform",
    )
    .bind(crypto::sha256(&[token.as_bytes()]))
    .fetch_optional(ch.db())
    .await
    {
        Ok(p) => p,
        Err(e) => {
            tracing::error!("đọc phiên kết nối lỗi: {e}");
            None
        }
    };
    let Some(pending) = pending.filter(|p| p.user_id == user.user_id) else {
        // Hết hạn / đã dùng / của người khác: không lộ gì thêm.
        return Redirect::to("/").into_response();
    };
    let back = format!("/c/{}/channels", pending.chain_id);
    match finish(&ch, &pending, &query).await {
        Ok(()) => Redirect::to(&format!("{back}?connected={}", pending.platform)).into_response(),
        Err(ConnectFail(msg)) => {
            let q = form_urlencode(&msg);
            (
                StatusCode::SEE_OTHER,
                [(header::LOCATION, format!("{back}?connect_error={q}"))],
            )
                .into_response()
        }
    }
}

fn form_urlencode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

async fn finish(
    ch: &Channels,
    pending: &Pending,
    query: &HashMap<String, String>,
) -> Result<(), ConnectFail> {
    // Người bấm vẫn là chủ đang hoạt động của doanh nghiệp đang mở.
    let owner: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM members m JOIN chains c ON c.id = m.chain_id
         WHERE m.chain_id = $1 AND m.id = $2 AND m.user_id = $3 AND m.status = 'active' AND m.is_owner
           AND c.status = 'active')",
    )
    .bind(pending.chain_id)
    .bind(pending.member_id)
    .bind(pending.user_id)
    .fetch_one(ch.db())
    .await?;
    if !owner {
        return Err(ConnectFail(
            "Chỉ chủ doanh nghiệp kết nối được kênh.".into(),
        ));
    }
    let p = platform(&pending.platform)
        .ok_or_else(|| ConnectFail("Không có mạng xã hội này.".into()))?;
    if query.get("reason").map(String::as_str) == Some("free_tier_exceeded")
        || query.get("code").map(String::as_str) == Some("PAYMENT_REQUIRED")
    {
        mark_full(ch, pending.chain_id, pending.key_id).await?;
        return Err(ConnectFail(no_capacity_message()));
    }
    if query.contains_key("error") {
        let detail = query
            .get("error_message")
            .map(|m| m.chars().take(300).collect::<String>())
            .unwrap_or_else(|| "bạn đã huỷ hoặc mạng xã hội từ chối".into());
        return Err(ConnectFail(format!(
            "{} chưa kết nối được: {detail}.",
            p.name
        )));
    }
    // Chọn nhiều trang 1 lần → Zernio có thể gửi accountIds (phẩy ngăn cách) + accountId.
    let mut ids: Vec<String> = query
        .get("accountIds")
        .map(|s| s.split(',').map(|x| x.trim().to_owned()).collect())
        .unwrap_or_default();
    ids.extend(query.get("accountId").cloned());
    ids.retain(|x| !x.is_empty() && x.len() <= 100);
    ids.sort();
    ids.dedup();
    if ids.is_empty() {
        return Err(ConnectFail(format!(
            "Không nhận được tài khoản nào từ {}. Vui lòng thử lại.",
            p.name
        )));
    }
    let (sealed, profile_id): (String, Option<String>) = sqlx::query_as(
        "SELECT key_enc, profile_id FROM zernio_keys WHERE chain_id = $1 AND id = $2",
    )
    .bind(pending.chain_id)
    .bind(pending.key_id)
    .fetch_optional(ch.db())
    .await?
    .ok_or_else(|| ConnectFail("Key Zernio vừa bị gỡ. Vui lòng kết nối lại.".into()))?;
    let profile_id = profile_id.ok_or_else(|| {
        ConnectFail("Phiên kết nối không khớp doanh nghiệp. Vui lòng kết nối lại.".into())
    })?;
    if query.get("profileId").is_some_and(|q| *q != profile_id) {
        return Err(ConnectFail(
            "Phiên kết nối không khớp doanh nghiệp. Vui lòng kết nối lại.".into(),
        ));
    }
    let key = ch.open(KEY_PURPOSE, &sealed)?;
    let api = ch.zernio().with_key(key.expose());
    let mut first_error = None;
    let mut saved = 0;
    for id in &ids {
        let saved_one = async {
            let info = verify_in_profile(&api, &profile_id, id).await?;
            store(ch, &api, pending, id, info, query.get("username"), true).await
        };
        match saved_one.await {
            Ok(()) => saved += 1,
            Err(e) => {
                first_error.get_or_insert(e);
            }
        }
    }
    match first_error {
        Some(e) if saved == 0 => Err(e),
        _ => Ok(()),
    }
}

/// Không tin query: hỏi lại Zernio tài khoản vừa cấp quyền có đúng thuộc profile của doanh nghiệp không.
async fn verify_in_profile(
    api: &ZernioApi<'_>,
    profile_id: &str,
    account_id: &str,
) -> Result<AccountInfo, ConnectFail> {
    let one = api.get_account(account_id).await?;
    Ok(match one.as_ref().map(AccountInfo::from) {
        Some(info) if info.profile_id.as_deref() == Some(profile_id) => info,
        _ => {
            // Chi tiết account không có profileId → kiểm qua danh sách tài khoản của profile.
            let list = api.list_accounts(Some(profile_id)).await?;
            let found = list
                .iter()
                .find(|a| crate::zernio::id_of(a).as_deref() == Some(account_id))
                .ok_or_else(|| {
                    ConnectFail("Không tìm thấy tài khoản vừa kết nối. Vui lòng thử lại.".into())
                })?;
            AccountInfo::from(found)
        }
    })
}

/// Lưu (hoặc nối lại) 1 tài khoản đã kiểm là thuộc workspace của key. `fresh` = tài khoản vừa được tạo
/// bởi lần cấp quyền này (trang đã thuộc doanh nghiệp khác → gỡ bên Zernio cho khỏi chiếm chỗ); tài khoản
/// có sẵn trên Zernio thì không gỡ (có thể đang được dùng ở nơi khác).
pub(crate) async fn store(
    ch: &Channels,
    api: &ZernioApi<'_>,
    pending: &Pending,
    account_id: &str,
    info: AccountInfo,
    fallback_name: Option<&String>,
    fresh: bool,
) -> Result<(), ConnectFail> {
    if info
        .platform
        .as_deref()
        .is_some_and(|x| x != pending.platform)
    {
        return Err(ConnectFail(
            "Tài khoản vừa kết nối không đúng mạng xã hội đã chọn.".into(),
        ));
    }
    let name = info
        .name
        .clone()
        .or_else(|| fallback_name.cloned())
        .unwrap_or_else(|| {
            platform(&pending.platform)
                .map_or("Tài khoản", |p| p.name)
                .to_owned()
        });
    let name: String = name.chars().take(200).collect();

    let mut tx = ch.db().begin().await?;
    // Nối lại kênh cũ (cùng tài khoản, hoặc cùng trang sau khi mất kết nối / đã ngắt) → dùng lại dòng:
    // hội thoại cũ vẫn gắn kênh.
    let old: Option<(ChannelId, Option<ZernioKeyId>, String)> = sqlx::query_as(
        "SELECT id, key_id, account_id FROM channels
         WHERE chain_id = $1 AND platform = $2
           AND ((key_id = $3 AND account_id = $4) OR (platform_ref IS NOT NULL AND platform_ref = $5))
         ORDER BY (status <> 'disconnected') DESC, updated_at DESC LIMIT 1 FOR UPDATE",
    )
    .bind(pending.chain_id)
    .bind(&pending.platform)
    .bind(pending.key_id)
    .bind(account_id)
    .bind(&info.platform_ref)
    .fetch_optional(&mut *tx)
    .await?;
    let id = old.as_ref().map_or_else(ChannelId::new, |o| o.0);
    let sql = if old.is_some() {
        "UPDATE channels SET key_id = $3, account_id = $4, platform_ref = $5, name = $6, username = $7,
             avatar_url = $8, connected_by = $9, status = 'connected', status_detail = NULL,
             connected_at = CASE WHEN status = 'disconnected' THEN now() ELSE connected_at END,
             updated_at = now()
         WHERE chain_id = $1 AND id = $2 AND platform = $10"
    } else {
        "INSERT INTO channels (chain_id, id, key_id, account_id, platform_ref, name, username, avatar_url,
             connected_by, platform)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)"
    };
    let result = sqlx::query(sql)
        .bind(pending.chain_id)
        .bind(id)
        .bind(pending.key_id)
        .bind(account_id)
        .bind(&info.platform_ref)
        .bind(&name)
        .bind(&info.username)
        .bind(&info.avatar_url)
        .bind(pending.member_id)
        .bind(&pending.platform)
        .execute(&mut *tx)
        .await;
    if let Err(e) = result {
        if e.as_database_error()
            .is_some_and(|d| d.is_unique_violation())
        {
            drop(tx);
            // Trang đã thuộc doanh nghiệp khác → gỡ bên Zernio để không chiếm 1 kết nối.
            if fresh && let Err(err) = api.disconnect_account(account_id).await {
                tracing::warn!("gỡ tài khoản trùng bên Zernio lỗi: {err}");
            }
            return Err(ConnectFail(format!(
                "\"{name}\" đã được kết nối với một doanh nghiệp khác."
            )));
        }
        return Err(e.into());
    }
    audit::record(
        &mut *tx,
        Event::new(Actor::Member(pending.member_id.0), "channel.connect")
            .chain(pending.chain_id)
            .target("channel", id.0)
            .changes(json!({
                "platform": platform(&pending.platform).map_or(pending.platform.as_str(), |p| p.name),
                "name": name,
                "reconnect": old.is_some(),
            })),
    )
    .await?;
    tx.commit().await?;
    // Tài khoản cũ của cùng trang (đã mất kết nối) → gỡ bên Zernio cho khỏi chiếm 1 kết nối.
    if let Some((_, Some(old_key), old_account)) = old
        && old_key == pending.key_id
        && old_account != account_id
        && let Err(e) = api.disconnect_account(&old_account).await
    {
        tracing::warn!("gỡ tài khoản cũ bên Zernio lỗi: {e}");
    }
    Ok(())
}
