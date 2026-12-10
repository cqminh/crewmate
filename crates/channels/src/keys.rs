//! Key Zernio của doanh nghiệp: thêm (kiểm với Zernio + tự đăng ký webhook), gỡ, thử đăng ký nhận tin lại.

use axum::{
    Json,
    extract::{Path, State, rejection::PathRejection},
    http::StatusCode,
};
use crewmate_audit as audit;
use crewmate_identity::CurrentUser;
use crewmate_kernel::{
    ApiError, ApiResult, SecretString, crypto, error::ErrorBody, http::ClientInfo, ids::ChainId,
};
use crewmate_org::ChainCtx;
use serde::Deserialize;
use serde_json::json;
use utoipa::ToSchema;

use crate::{
    Channels, KEY_PURPOSE, SECRET_PURPOSE, ZernioKeyId,
    handlers::{ChannelsPage, audit_event, page_of},
    zernio::{self, ZernioError},
};

/// Tối đa key mỗi doanh nghiệp (chặn lạm dụng; mỗi key = 1 tài khoản Zernio).
const MAX_KEYS: i64 = 50;

#[derive(Deserialize, ToSchema)]
pub struct ZernioKeyInput {
    /// Tên gợi nhớ, vd "Tài khoản Zernio 1".
    pub name: String,
    pub api_key: SecretString,
}

#[derive(Deserialize)]
pub struct KeyPath {
    #[allow(dead_code)]
    chain_id: ChainId,
    key_id: ZernioKeyId,
}

fn key_id(path: Result<Path<KeyPath>, PathRejection>) -> ApiResult<ZernioKeyId> {
    path.map(|Path(p)| p.key_id)
        .map_err(|_| ApiError::not_found())
}

fn hint(key: &str) -> String {
    let chars: Vec<char> = key.chars().collect();
    chars[chars.len().saturating_sub(4)..].iter().collect()
}

/// Lỗi gọi Zernio → lời báo cho chủ doanh nghiệp.
pub(crate) fn zernio_error(e: &ZernioError) -> ApiError {
    if e.is_auth() {
        ApiError::bad_request(
            "invalid_key",
            "Zernio không nhận key này. Kiểm tra lại key (Zernio → API Keys), key phải có quyền đầy đủ.",
        )
    } else {
        tracing::warn!("gọi Zernio lỗi: {e}");
        ApiError::new(
            StatusCode::BAD_GATEWAY,
            "zernio_unreachable",
            "Chưa liên lạc được với Zernio. Thử lại sau ít phút.",
        )
    }
}

/// Thêm key Zernio (chỉ chủ doanh nghiệp, cần xác nhận lại mật khẩu). Key sai → 400 `invalid_key`, không lưu.
#[utoipa::path(post, path = "/api/chains/{chain_id}/zernio-keys", operation_id = "zernio_key_add", tag = "channels", request_body = ZernioKeyInput,
    params(("chain_id" = ChainId, Path)),
    responses((status = 200, body = ChannelsPage),
              (status = 400, description = "`invalid_name` / `invalid_key`", body = ErrorBody),
              (status = 403, description = "`owner_only` / `reauth_required`", body = ErrorBody),
              (status = 404, body = ErrorBody),
              (status = 409, description = "`duplicate_key` / `too_many`", body = ErrorBody),
              (status = 423, body = ErrorBody),
              (status = 502, description = "`zernio_unreachable`", body = ErrorBody),
              (status = 503, description = "`encryption_unavailable`", body = ErrorBody)))]
pub async fn add_key(
    State(ch): State<Channels>,
    user: CurrentUser,
    client: ClientInfo,
    ctx: ChainCtx,
    Json(input): Json<ZernioKeyInput>,
) -> ApiResult<Json<ChannelsPage>> {
    ctx.require_owner()?;
    user.require_recent_auth()?;
    let name = input.name.trim();
    if name.is_empty() || name.chars().count() > 60 {
        return Err(ApiError::bad_request(
            "invalid_name",
            "Tên key dài 1–60 ký tự.",
        ));
    }
    let key = input.api_key.expose().trim();
    if key.len() < 10 || key.len() > 500 || !key.is_ascii() || key.contains(char::is_whitespace) {
        return Err(ApiError::bad_request(
            "invalid_key",
            "API key không hợp lệ.",
        ));
    }
    let cipher = ch.cipher()?;
    let fingerprint = crypto::sha256(&[key.as_bytes()]);
    let exists: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM zernio_keys WHERE chain_id = $1 AND fingerprint = $2)",
    )
    .bind(ctx.chain_id)
    .bind(&fingerprint)
    .fetch_one(ch.db())
    .await?;
    if exists {
        return Err(ApiError::conflict("duplicate_key", "Key này đã được thêm."));
    }
    // Key phải gọi được API webhook (quyền đầy đủ) — đây cũng là lời gọi đầu tiên khi đăng ký nhận tin.
    ch.zernio()
        .with_key(key)
        .list_webhooks()
        .await
        .map_err(|e| zernio_error(&e))?;

    let id = ZernioKeyId::new();
    let secret = crypto::random_token();
    let mut tx = ch.db().begin().await?;
    // Khoá theo doanh nghiệp: 2 lần thêm cùng lúc không vượt MAX_KEYS.
    sqlx::query("SELECT 1 FROM chains WHERE id = $1 FOR UPDATE")
        .bind(ctx.chain_id)
        .execute(&mut *tx)
        .await?;
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM zernio_keys WHERE chain_id = $1")
        .bind(ctx.chain_id)
        .fetch_one(&mut *tx)
        .await?;
    if count >= MAX_KEYS {
        return Err(ApiError::conflict(
            "too_many",
            format!("Tối đa {MAX_KEYS} key Zernio cho 1 doanh nghiệp."),
        ));
    }
    let inserted = sqlx::query(
        "INSERT INTO zernio_keys (id, chain_id, name, key_enc, fingerprint, key_hint, webhook_secret_enc, created_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8) ON CONFLICT (chain_id, fingerprint) DO NOTHING",
    )
    .bind(id)
    .bind(ctx.chain_id)
    .bind(name)
    .bind(cipher.encrypt(KEY_PURPOSE, key))
    .bind(&fingerprint)
    .bind(hint(key))
    .bind(cipher.encrypt(SECRET_PURPOSE, &secret))
    .bind(ctx.member_id)
    .execute(&mut *tx)
    .await?;
    if inserted.rows_affected() == 0 {
        return Err(ApiError::conflict("duplicate_key", "Key này đã được thêm."));
    }
    audit::record(
        &mut *tx,
        audit_event(&ctx, "channel.key.add", &client)
            .target("zernio_key", id.0)
            .changes(json!({ "name": name, "hint": hint(key) })),
    )
    .await?;
    tx.commit().await?;
    ensure_webhook(&ch, ctx.chain_id, id).await?;
    // Trang đã nối sẵn trong workspace Zernio của key → hiện luôn là kênh của doanh nghiệp.
    if let Err(e) = crate::existing::import_key(&ch, ctx.chain_id, id).await {
        tracing::warn!("nạp trang có sẵn trên Zernio lỗi: {e:?}");
    }
    Ok(Json(page_of(&ch, &ctx).await?))
}

/// Gỡ key (chỉ chủ doanh nghiệp, cần xác nhận lại mật khẩu): ngắt các kênh của key bên Zernio, gỡ webhook,
/// xoá key. Kênh của key chuyển "đã ngắt" (hội thoại cũ vẫn giữ).
#[utoipa::path(delete, path = "/api/chains/{chain_id}/zernio-keys/{key_id}", operation_id = "zernio_key_remove", tag = "channels",
    params(("chain_id" = ChainId, Path), ("key_id" = ZernioKeyId, Path)),
    responses((status = 200, body = ChannelsPage),
              (status = 403, description = "`owner_only` / `reauth_required`", body = ErrorBody),
              (status = 404, body = ErrorBody), (status = 423, body = ErrorBody),
              (status = 503, description = "`encryption_unavailable`", body = ErrorBody)))]
pub async fn remove_key(
    State(ch): State<Channels>,
    user: CurrentUser,
    client: ClientInfo,
    ctx: ChainCtx,
    path: Result<Path<KeyPath>, PathRejection>,
) -> ApiResult<Json<ChannelsPage>> {
    let id = key_id(path)?;
    ctx.require_owner()?;
    user.require_recent_auth()?;
    let row: Option<(String, String, Option<String>)> = sqlx::query_as(
        "SELECT name, key_enc, webhook_id FROM zernio_keys WHERE chain_id = $1 AND id = $2",
    )
    .bind(ctx.chain_id)
    .bind(id)
    .fetch_optional(ch.db())
    .await?;
    let (name, sealed, webhook_id) = row.ok_or_else(ApiError::not_found)?;
    let key = ch.open(KEY_PURPOSE, &sealed)?;
    let api = ch.zernio().with_key(key.expose());
    let accounts: Vec<String> = sqlx::query_scalar(
        "SELECT account_id FROM channels WHERE chain_id = $1 AND key_id = $2 AND status <> 'disconnected'",
    )
    .bind(ctx.chain_id)
    .bind(id)
    .fetch_all(ch.db())
    .await?;
    // Dọn bên Zernio hết sức có thể; lỗi không chặn việc gỡ (chủ doanh nghiệp tự xoá bên Zernio được).
    for account in &accounts {
        if let Err(e) = api.disconnect_account(account).await {
            tracing::warn!("ngắt kênh bên Zernio khi gỡ key lỗi: {e}");
        }
    }
    if let Some(w) = &webhook_id
        && let Err(e) = api.delete_webhook(w).await
    {
        tracing::warn!("gỡ webhook Zernio lỗi: {e}");
    }
    let mut tx = ch.db().begin().await?;
    sqlx::query(
        "UPDATE channels SET status = 'disconnected', status_detail = NULL, updated_at = now()
         WHERE chain_id = $1 AND key_id = $2 AND status <> 'disconnected'",
    )
    .bind(ctx.chain_id)
    .bind(id)
    .execute(&mut *tx)
    .await?;
    sqlx::query("DELETE FROM zernio_keys WHERE chain_id = $1 AND id = $2")
        .bind(ctx.chain_id)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    audit::record(
        &mut *tx,
        audit_event(&ctx, "channel.key.remove", &client)
            .target("zernio_key", id.0)
            .changes(json!({ "name": name, "disconnected": accounts.len() })),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(page_of(&ch, &ctx).await?))
}

/// Thử đăng ký nhận tin lại (sau khi sửa lỗi bên Zernio / máy chủ có địa chỉ https). Chỉ chủ doanh nghiệp.
#[utoipa::path(post, path = "/api/chains/{chain_id}/zernio-keys/{key_id}/webhook", operation_id = "zernio_key_retry_webhook", tag = "channels",
    params(("chain_id" = ChainId, Path), ("key_id" = ZernioKeyId, Path)),
    responses((status = 200, body = ChannelsPage), (status = 403, description = "`owner_only`", body = ErrorBody),
              (status = 404, body = ErrorBody), (status = 423, body = ErrorBody),
              (status = 503, description = "`encryption_unavailable`", body = ErrorBody)))]
pub async fn retry_webhook(
    State(ch): State<Channels>,
    ctx: ChainCtx,
    path: Result<Path<KeyPath>, PathRejection>,
) -> ApiResult<Json<ChannelsPage>> {
    let id = key_id(path)?;
    ctx.require_owner()?;
    let exists: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM zernio_keys WHERE chain_id = $1 AND id = $2)",
    )
    .bind(ctx.chain_id)
    .bind(id)
    .fetch_one(ch.db())
    .await?;
    if !exists {
        return Err(ApiError::not_found());
    }
    ensure_webhook(&ch, ctx.chain_id, id).await?;
    Ok(Json(page_of(&ch, &ctx).await?))
}

/// Đăng ký (hoặc cập nhật) webhook của 1 key trong workspace Zernio. Lỗi Zernio ghi vào `webhook_error`,
/// không trả lỗi (key vẫn dùng để kết nối được, chỉ chưa nhận tin).
pub(crate) async fn ensure_webhook(
    ch: &Channels,
    chain_id: ChainId,
    id: ZernioKeyId,
) -> ApiResult<()> {
    let row: Option<(String, String, Option<String>)> = sqlx::query_as(
        "SELECT key_enc, webhook_secret_enc, webhook_id FROM zernio_keys WHERE chain_id = $1 AND id = $2",
    )
    .bind(chain_id)
    .bind(id)
    .fetch_optional(ch.db())
    .await?;
    let Some((key_enc, secret_enc, webhook_id)) = row else {
        return Ok(());
    };
    let Some(url) = ch.webhook_url(id) else {
        set_webhook(
            ch,
            chain_id,
            id,
            None,
            None,
            Some("Máy chủ chưa có địa chỉ https công khai (PUBLIC_BASE_URL) nên chưa nhận được tin. Báo quản trị viên."),
        )
        .await?;
        return Ok(());
    };
    let key = ch.open(KEY_PURPOSE, &key_enc)?;
    let secret = ch.open(SECRET_PURPOSE, &secret_enc)?;
    let api = ch.zernio().with_key(key.expose());
    let name = format!("Crewmate · {}", &id.to_string()[..8]);
    let result: Result<String, ZernioError> = async {
        let hooks = api.list_webhooks().await?;
        let existing = hooks.iter().find_map(|h| {
            let hid = zernio::id_of(h)?;
            (webhook_id.as_deref() == Some(hid.as_str()) || h["url"] == url.as_str()).then_some(hid)
        });
        match existing {
            Some(hid) => {
                api.update_webhook(&hid, &name, &url, secret.expose())
                    .await?;
                Ok(hid)
            }
            None => api.create_webhook(&name, &url, secret.expose()).await,
        }
    }
    .await;
    match result {
        Ok(hid) => set_webhook(ch, chain_id, id, Some(&hid), Some(&url), None).await?,
        Err(e) => {
            tracing::warn!("đăng ký webhook Zernio lỗi: {e}");
            if e.is_auth() {
                sqlx::query(
                    "UPDATE zernio_keys SET status = 'invalid' WHERE chain_id = $1 AND id = $2",
                )
                .bind(chain_id)
                .bind(id)
                .execute(ch.db())
                .await?;
            }
            let msg = if e.is_auth() {
                "Zernio từ chối key này (đã xoá hoặc đổi). Gỡ key rồi thêm key mới.".to_owned()
            } else {
                format!("Chưa đăng ký nhận tin được với Zernio: {e}")
            };
            set_webhook(ch, chain_id, id, webhook_id.as_deref(), None, Some(&msg)).await?;
        }
    }
    Ok(())
}

async fn set_webhook(
    ch: &Channels,
    chain_id: ChainId,
    id: ZernioKeyId,
    webhook_id: Option<&str>,
    url: Option<&str>,
    error: Option<&str>,
) -> ApiResult<()> {
    sqlx::query(
        "UPDATE zernio_keys SET webhook_id = $3, webhook_url = $4, webhook_error = $5
         WHERE chain_id = $1 AND id = $2",
    )
    .bind(chain_id)
    .bind(id)
    .bind(webhook_id)
    .bind(url)
    .bind(error)
    .execute(ch.db())
    .await?;
    Ok(())
}

/// Đăng ký lại webhook cho các key có địa chỉ cũ / lần trước lỗi. Trả số key đã thử.
pub(crate) async fn sync_webhooks(ch: &Channels) -> ApiResult<usize> {
    if ch.0.cipher.is_none() {
        return Ok(0);
    }
    let rows: Vec<(ChainId, ZernioKeyId, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT chain_id, id, webhook_url, webhook_error FROM zernio_keys WHERE status = 'ok'",
    )
    .fetch_all(ch.db())
    .await?;
    let mut n = 0;
    for (chain_id, id, url, error) in rows {
        let want = ch.webhook_url(id);
        if want.is_none() || (error.is_none() && url == want) {
            continue;
        }
        ensure_webhook(ch, chain_id, id).await?;
        n += 1;
    }
    Ok(n)
}
