//! Tài khoản đã có sẵn trong workspace Zernio của key (nối từ trước: flowerstore, tự nối trên Zernio…):
//! chủ doanh nghiệp xem được trang nào đang chiếm chỗ và dùng luôn cho doanh nghiệp, không phải cấp quyền lại.

use axum::{Json, extract::State};
use crewmate_kernel::{
    ApiError, ApiResult,
    error::ErrorBody,
    ids::{ChainId, MemberId, UserId},
};
use crewmate_org::ChainCtx;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use utoipa::ToSchema;

use crate::{
    Channels, KEY_PURPOSE, ZernioKeyId,
    connect::{ConnectFail, Pending, store},
    handlers::{ChannelsPage, page_of},
    keys::zernio_error,
    platform,
    zernio::{AccountInfo, id_of},
};

#[derive(Debug, Serialize, ToSchema)]
pub struct ZernioAccountView {
    pub key_id: ZernioKeyId,
    pub key_name: String,
    pub account_id: String,
    /// Tên nền tảng, vd `facebook`.
    pub platform: String,
    pub name: String,
    pub username: Option<String>,
    /// Trang đang được 1 doanh nghiệp khác dùng (1 trang chỉ thuộc 1 doanh nghiệp).
    pub taken: bool,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ZernioAccounts {
    /// Tài khoản trên Zernio chưa dùng cho doanh nghiệp này (nền tảng hỗ trợ, đang hoạt động).
    pub accounts: Vec<ZernioAccountView>,
    /// Tên các key không đọc được lúc này (Zernio lỗi / từ chối key).
    pub failed_keys: Vec<String>,
}

/// Tài khoản trong workspace Zernio của các key mà doanh nghiệp chưa dùng (chỉ chủ doanh nghiệp).
#[utoipa::path(get, path = "/api/chains/{chain_id}/channels/zernio-accounts", operation_id = "channel_zernio_accounts", tag = "channels",
    params(("chain_id" = ChainId, Path)),
    responses((status = 200, body = ZernioAccounts), (status = 403, description = "`owner_only`", body = ErrorBody),
              (status = 404, body = ErrorBody), (status = 423, body = ErrorBody),
              (status = 503, description = "`encryption_unavailable`", body = ErrorBody)))]
pub async fn list(State(ch): State<Channels>, ctx: ChainCtx) -> ApiResult<Json<ZernioAccounts>> {
    ctx.require_owner()?;
    let keys: Vec<(ZernioKeyId, String, String)> = sqlx::query_as(
        "SELECT id, name, key_enc FROM zernio_keys WHERE chain_id = $1 AND status = 'ok' ORDER BY created_at",
    )
    .bind(ctx.chain_id)
    .fetch_all(ch.db())
    .await?;
    let mut found = Vec::new();
    let mut failed_keys = Vec::new();
    for (key_id, key_name, sealed) in keys {
        let key = ch.open(KEY_PURPOSE, &sealed)?;
        match ch.zernio().with_key(key.expose()).list_accounts(None).await {
            Ok(list) => found.extend(list.into_iter().map(|a| (key_id, key_name.clone(), a))),
            Err(e) => {
                tracing::warn!("đọc tài khoản Zernio của key lỗi: {e}");
                failed_keys.push(key_name);
            }
        }
    }
    // Đang dùng ở doanh nghiệp này (cùng tài khoản hoặc cùng trang) → bỏ; trang của doanh nghiệp khác → `taken`.
    let used: Vec<(ChainId, Option<ZernioKeyId>, String, Option<String>)> = sqlx::query_as(
        "SELECT chain_id, key_id, account_id, platform_ref FROM channels
         WHERE status <> 'disconnected'
           AND (chain_id = $1 OR (platform, platform_ref) IN (SELECT x.platform, x.ref
                 FROM unnest($2::text[], $3::text[]) AS x(platform, ref)))",
    )
    .bind(ctx.chain_id)
    .bind(
        found
            .iter()
            .map(|(_, _, a)| AccountInfo::from(a).platform.unwrap_or_default())
            .collect::<Vec<_>>(),
    )
    .bind(
        found
            .iter()
            .map(|(_, _, a)| AccountInfo::from(a).platform_ref.unwrap_or_default())
            .collect::<Vec<_>>(),
    )
    .fetch_all(ch.db())
    .await?;
    let mut accounts = Vec::new();
    for (key_id, key_name, a) in found {
        let Some(view) = view_of(key_id, key_name, &a) else {
            continue;
        };
        let info = AccountInfo::from(&a);
        let same_ref = |r: &Option<String>| info.platform_ref.is_some() && *r == info.platform_ref;
        let mine = used.iter().any(|(c, k, acc, r)| {
            *c == ctx.chain_id && ((*k == Some(key_id) && *acc == view.account_id) || same_ref(r))
        });
        if mine {
            continue;
        }
        let taken = used
            .iter()
            .any(|(c, _, _, r)| *c != ctx.chain_id && same_ref(r));
        accounts.push(ZernioAccountView { taken, ..view });
    }
    Ok(Json(ZernioAccounts {
        accounts,
        failed_keys,
    }))
}

fn view_of(key_id: ZernioKeyId, key_name: String, a: &Value) -> Option<ZernioAccountView> {
    let info = AccountInfo::from(a);
    let platform_key = info.platform.clone()?;
    let p = platform(&platform_key).filter(|p| p.available)?;
    if !info.active {
        return None;
    }
    Some(ZernioAccountView {
        key_id,
        key_name,
        account_id: id_of(a)?,
        name: info.name.unwrap_or_else(|| p.name.to_owned()),
        username: info.username,
        platform: platform_key,
        taken: false,
    })
}

#[derive(Deserialize, ToSchema)]
pub struct UseAccountInput {
    pub key_id: ZernioKeyId,
    pub account_id: String,
}

/// Dùng 1 tài khoản có sẵn trên Zernio cho doanh nghiệp (chỉ chủ doanh nghiệp). Server hỏi lại Zernio
/// tài khoản có trong workspace của key không, không tin dữ liệu web gửi lên.
#[utoipa::path(post, path = "/api/chains/{chain_id}/channels/use-existing", operation_id = "channel_use_existing", tag = "channels",
    request_body = UseAccountInput,
    params(("chain_id" = ChainId, Path)),
    responses((status = 200, body = ChannelsPage),
              (status = 403, description = "`owner_only`", body = ErrorBody),
              (status = 404, body = ErrorBody),
              (status = 409, description = "`cannot_use` (trang của doanh nghiệp khác / mất kết nối / nền tảng chưa hỗ trợ)", body = ErrorBody),
              (status = 423, body = ErrorBody),
              (status = 502, description = "`zernio_unreachable`", body = ErrorBody),
              (status = 503, description = "`encryption_unavailable`", body = ErrorBody)))]
pub async fn use_existing(
    State(ch): State<Channels>,
    ctx: ChainCtx,
    Json(input): Json<UseAccountInput>,
) -> ApiResult<Json<ChannelsPage>> {
    ctx.require_owner()?;
    let sealed: String = sqlx::query_scalar(
        "SELECT key_enc FROM zernio_keys WHERE chain_id = $1 AND id = $2 AND status = 'ok'",
    )
    .bind(ctx.chain_id)
    .bind(input.key_id)
    .fetch_optional(ch.db())
    .await?
    .ok_or_else(ApiError::not_found)?;
    let key = ch.open(KEY_PURPOSE, &sealed)?;
    let api = ch.zernio().with_key(key.expose());
    let list = api
        .list_accounts(None)
        .await
        .map_err(|e| zernio_error(&e))?;
    let account = list
        .iter()
        .find(|a| id_of(a).as_deref() == Some(input.account_id.as_str()))
        .ok_or_else(ApiError::not_found)?;
    let info = AccountInfo::from(account);
    let cannot = |msg: &str| ApiError::conflict("cannot_use", msg.to_owned());
    let p = info
        .platform
        .as_deref()
        .and_then(platform)
        .filter(|p| p.available)
        .ok_or_else(|| cannot("Mạng xã hội này chưa được hỗ trợ."))?;
    if !info.active {
        return Err(cannot(
            "Tài khoản này đang mất kết nối trên Zernio. Hãy bấm \"Kết nối\" để cấp quyền lại.",
        ));
    }
    let pending = Pending {
        chain_id: ctx.chain_id,
        key_id: input.key_id,
        member_id: ctx.member_id,
        user_id: ctx.user_id,
        platform: p.key.to_owned(),
    };
    store(&ch, &api, &pending, &input.account_id, info, None, false)
        .await
        .map_err(|ConnectFail(msg)| cannot(&msg))?;
    Ok(Json(page_of(&ch, &ctx).await?))
}

/// Nạp các tài khoản đang hoạt động trong workspace Zernio của key thành kênh của doanh nghiệp (key có trang
/// nào thì doanh nghiệp thấy trang đó; muốn bỏ thì chủ tự ngắt). Bỏ qua trang đã là kênh của doanh nghiệp,
/// trang của doanh nghiệp khác, nền tảng chưa hỗ trợ. Người thực hiện ghi nhật ký = chủ doanh nghiệp. Trả số kênh mới.
pub(crate) async fn import_key(
    ch: &Channels,
    chain_id: ChainId,
    key_id: ZernioKeyId,
) -> ApiResult<usize> {
    let row: Option<(String, MemberId, UserId)> = sqlx::query_as(
        "SELECT k.key_enc, m.id, m.user_id FROM zernio_keys k
         JOIN members m ON m.chain_id = k.chain_id AND m.is_owner AND m.status = 'active'
         JOIN chains c ON c.id = k.chain_id AND c.status = 'active'
         WHERE k.chain_id = $1 AND k.id = $2 AND k.status = 'ok' AND m.user_id IS NOT NULL
         LIMIT 1",
    )
    .bind(chain_id)
    .bind(key_id)
    .fetch_optional(ch.db())
    .await?;
    let Some((sealed, member_id, user_id)) = row else {
        return Ok(0);
    };
    let key = ch.open(KEY_PURPOSE, &sealed)?;
    let api = ch.zernio().with_key(key.expose());
    let list = api
        .list_accounts(None)
        .await
        .map_err(|e| zernio_error(&e))?;
    let mut added = 0;
    for a in &list {
        let Some(view) = view_of(key_id, String::new(), a) else {
            continue;
        };
        let info = AccountInfo::from(a);
        let known: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM channels WHERE status <> 'disconnected' AND (
                 (chain_id = $1 AND key_id = $2 AND account_id = $3)
                 OR (platform = $4 AND platform_ref IS NOT NULL AND platform_ref = $5)))",
        )
        .bind(chain_id)
        .bind(key_id)
        .bind(&view.account_id)
        .bind(&view.platform)
        .bind(&info.platform_ref)
        .fetch_one(ch.db())
        .await?;
        if known {
            continue;
        }
        let pending = Pending {
            chain_id,
            key_id,
            member_id,
            user_id,
            platform: view.platform.clone(),
        };
        match store(ch, &api, &pending, &view.account_id, info, None, false).await {
            Ok(()) => added += 1,
            Err(ConnectFail(msg)) => tracing::info!("bỏ qua tài khoản Zernio có sẵn: {msg}"),
        }
    }
    Ok(added)
}

/// Lúc khởi động: nạp trang có sẵn cho mọi key (key thêm từ trước khi có tính năng này, trang nối thẳng trên Zernio).
pub(crate) async fn import_all(ch: &Channels) -> ApiResult<usize> {
    if ch.0.cipher.is_none() {
        return Ok(0);
    }
    let keys: Vec<(ChainId, ZernioKeyId)> = sqlx::query_as(
        "SELECT chain_id, id FROM zernio_keys WHERE status = 'ok' ORDER BY created_at",
    )
    .fetch_all(ch.db())
    .await?;
    let mut n = 0;
    for (chain_id, key_id) in keys {
        match import_key(ch, chain_id, key_id).await {
            Ok(k) => n += k,
            Err(e) => tracing::warn!("nạp trang có sẵn trên Zernio lỗi: {e:?}"),
        }
    }
    Ok(n)
}
