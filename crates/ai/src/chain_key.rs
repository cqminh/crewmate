//! Key AI riêng của doanh nghiệp (BYOK): chủ doanh nghiệp nhập key của nhà cung cấp AI họ đã mua.
//!
//! - Có key đang bật → mọi lượt gọi LLM của doanh nghiệp đi qua key này ([`Ai::acquire`]): không theo công tắc
//!   tổng, không trừ hạn mức tháng của hệ thống; vẫn đếm lượng dùng (`ai_usage.byok`).
//! - Key lỗi (sai key, hết tiền…) → agent chuyển người như khi AI hệ thống lỗi; **không tự dùng AI hệ thống**
//!   (tránh tính nhầm vào hạn mức chung). Lỗi gần nhất hiện cho chủ doanh nghiệp.
//! - Chỉ chủ doanh nghiệp; lưu / xoá cần xác nhận lại mật khẩu; key mã hoá, chỉ trả 4 ký tự cuối; ghi nhật ký.
//! - Chống SSRF: chỉ "Tương thích OpenAI" được đổi địa chỉ; production bắt buộc https và chặn địa chỉ nội bộ.

use std::net::IpAddr;

use axum::{Json, extract::State};
use chrono::{DateTime, Utc};
use crewmate_audit::{self as audit, Actor, Event};
use crewmate_identity::CurrentUser;
use crewmate_kernel::{
    ApiError, ApiResult, SecretString,
    error::ErrorBody,
    http::ClientInfo,
    ids::ChainId,
    ratelimit::{self, Limit},
};
use crewmate_org::ChainCtx;
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgPool;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    Ai, Endpoint, KEY_PURPOSE, Provider, Unavailable,
    handlers::{AiTestResult, hint, ping, validate_base_url, validate_key, validate_model},
    providers::AiProviderKind,
};

/// Thử kết nối: tối đa 10 lần / phút / doanh nghiệp.
const TEST_PER_CHAIN: Limit = Limit::new(10, 60);

#[derive(Serialize, ToSchema)]
pub struct ChainAiKey {
    pub kind: Provider,
    pub base_url: String,
    pub model: String,
    /// 4 ký tự cuối của key.
    pub key_hint: String,
    pub enabled: bool,
    pub last_used_at: Option<DateTime<Utc>>,
    /// Lỗi gần nhất khi gọi bằng key này (đã cắt ngắn, không chứa key).
    pub last_error: Option<String>,
    pub last_error_at: Option<DateTime<Utc>>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Serialize, ToSchema)]
pub struct ChainAiKeyView {
    /// `None` = chưa nhập key riêng (dùng AI của hệ thống).
    pub key: Option<ChainAiKey>,
    /// Các loại nhà cung cấp chọn được, kèm địa chỉ / model gợi ý.
    pub kinds: Vec<AiProviderKind>,
    /// Máy chủ có khoá mã hoá để lưu key chưa.
    pub encryption_ready: bool,
}

#[derive(Deserialize, ToSchema)]
pub struct ChainAiKeyInput {
    pub kind: Provider,
    /// Chỉ dùng với "Tương thích OpenAI"; loại khác luôn dùng địa chỉ chính thức.
    #[serde(default)]
    pub base_url: Option<String>,
    pub model: String,
    /// Trống = giữ key đang lưu (bắt buộc khi chưa có key hoặc đổi loại nhà cung cấp).
    #[serde(default)]
    pub api_key: Option<SecretString>,
    pub enabled: bool,
}

#[derive(Deserialize, ToSchema)]
pub struct ChainAiTestInput {
    pub kind: Provider,
    #[serde(default)]
    pub base_url: Option<String>,
    pub model: String,
    /// Trống = thử bằng key đang lưu.
    #[serde(default)]
    pub api_key: Option<SecretString>,
}

#[derive(sqlx::FromRow)]
struct Row {
    kind: String,
    base_url: String,
    model: String,
    key_enc: String,
    key_hint: String,
    enabled: bool,
    last_used_at: Option<DateTime<Utc>>,
    last_error: Option<String>,
    last_error_at: Option<DateTime<Utc>>,
    updated_at: DateTime<Utc>,
}

async fn load(db: &PgPool, chain_id: ChainId) -> sqlx::Result<Option<Row>> {
    sqlx::query_as(
        "SELECT kind, base_url, model, key_enc, key_hint, enabled, last_used_at, last_error, last_error_at, updated_at
         FROM chain_ai_keys WHERE chain_id = $1",
    )
    .bind(chain_id)
    .fetch_optional(db)
    .await
}

/// Chỗ gọi bằng key riêng của doanh nghiệp. `None` = không có key đang bật (dùng AI hệ thống).
pub(crate) async fn endpoint(
    ai: &Ai,
    chain_id: ChainId,
) -> ApiResult<Option<Result<Endpoint, Unavailable>>> {
    let Some(r) = load(ai.db(), chain_id).await? else {
        return Ok(None);
    };
    if !r.enabled {
        return Ok(None);
    }
    let kind = Provider::parse(&r.kind);
    Ok(Some(ai.decrypt(&r.key_enc).map(|key| Endpoint {
        byok: true,
        provider_id: Uuid::nil(),
        provider_name: format!("{} (key riêng)", kind.label()),
        key_id: None,
        key_label: None,
        client: ai.client(kind, &r.base_url, &r.model, Some(key)),
        model: r.model,
    })))
}

/// Ghi lần dùng / lỗi gần nhất của key riêng.
pub(crate) async fn record_use(
    db: &PgPool,
    chain_id: ChainId,
    error: Option<&str>,
) -> sqlx::Result<()> {
    let error: Option<String> = error.map(|e| e.chars().take(300).collect());
    sqlx::query(
        "UPDATE chain_ai_keys SET last_used_at = now(),
             last_error = CASE WHEN $2::text IS NULL THEN NULL ELSE $2 END,
             last_error_at = CASE WHEN $2::text IS NULL THEN last_error_at ELSE now() END
         WHERE chain_id = $1",
    )
    .bind(chain_id)
    .bind(error)
    .execute(db)
    .await?;
    Ok(())
}

async fn view(ai: &Ai, chain_id: ChainId) -> ApiResult<ChainAiKeyView> {
    let key = load(ai.db(), chain_id).await?.map(|r| ChainAiKey {
        kind: Provider::parse(&r.kind),
        base_url: r.base_url,
        model: r.model,
        key_hint: r.key_hint,
        enabled: r.enabled,
        last_used_at: r.last_used_at,
        last_error: r.last_error,
        last_error_at: r.last_error_at,
        updated_at: r.updated_at,
    });
    Ok(ChainAiKeyView {
        key,
        kinds: Provider::ALL
            .iter()
            .map(|k| AiProviderKind {
                kind: *k,
                label: k.label().to_owned(),
                default_base_url: k.default_base_url().to_owned(),
                default_model: k.default_model().to_owned(),
            })
            .collect(),
        encryption_ready: ai.cipher().is_some(),
    })
}

/// Địa chỉ IP nội bộ / đặc biệt (không cho key riêng trỏ tới: chống SSRF).
fn private_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_documentation()
                || o[0] == 0
                || (o[0] == 100 && (64..128).contains(&o[1]))
                || o[0] >= 224
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return private_ip(IpAddr::V4(v4));
            }
            let first = v6.segments()[0];
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (first & 0xfe00) == 0xfc00
                || (first & 0xffc0) == 0xfe80
        }
    }
}

/// Địa chỉ API của key riêng: loại chính thức → địa chỉ cố định; "Tương thích OpenAI" → kiểm định dạng +
/// (production) chặn địa chỉ nội bộ.
async fn resolve_base_url(ai: &Ai, kind: Provider, raw: Option<&str>) -> ApiResult<String> {
    if kind != Provider::OpenaiCompatible {
        return Ok(kind.default_base_url().to_owned());
    }
    let url = validate_base_url(raw.unwrap_or_default(), ai.production())?;
    if ai.production() {
        let bad = || {
            ApiError::bad_request(
                "invalid_base_url",
                "Địa chỉ API phải là địa chỉ công khai trên Internet.",
            )
        };
        let parsed = reqwest::Url::parse(&url).map_err(|_| bad())?;
        let host = parsed.host_str().ok_or_else(bad)?.to_owned();
        if let Ok(ip) = host.trim_matches(['[', ']']).parse::<IpAddr>() {
            if private_ip(ip) {
                return Err(bad());
            }
        } else {
            if !host.contains('.') || host.ends_with(".local") || host.ends_with(".internal") {
                return Err(bad());
            }
            let port = parsed.port_or_known_default().unwrap_or(443);
            let addrs: Vec<_> = tokio::net::lookup_host((host.as_str(), port))
                .await
                .map_err(|_| bad())?
                .collect();
            if addrs.is_empty() || addrs.iter().any(|a| private_ip(a.ip())) {
                return Err(bad());
            }
        }
    }
    Ok(url)
}

fn encryption_unavailable() -> ApiError {
    ApiError::new(
        axum::http::StatusCode::SERVICE_UNAVAILABLE,
        "encryption_unavailable",
        "Máy chủ chưa có khoá mã hoá (TOKEN_ENCRYPTION_KEYS) nên chưa lưu được key.",
    )
}

fn event(ctx: &ChainCtx, client: &ClientInfo, action: &'static str) -> Event {
    Event::new(Actor::Member(ctx.member_id.0), action)
        .chain(ctx.chain_id)
        .ip(client.ip_string())
}

/// Key AI riêng của doanh nghiệp (chỉ chủ doanh nghiệp).
#[utoipa::path(get, path = "/api/chains/{chain_id}/ai-key", operation_id = "chain_ai_key_get", tag = "ai",
    params(("chain_id" = ChainId, Path)),
    responses((status = 200, body = ChainAiKeyView), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn get_key(State(ai): State<Ai>, ctx: ChainCtx) -> ApiResult<Json<ChainAiKeyView>> {
    ctx.require_owner()?;
    Ok(Json(view(&ai, ctx.chain_id).await?))
}

/// Lưu key AI riêng (chỉ chủ doanh nghiệp, cần xác nhận lại mật khẩu). Ghi nhật ký (không ghi key).
#[utoipa::path(put, path = "/api/chains/{chain_id}/ai-key", operation_id = "chain_ai_key_save", tag = "ai",
    params(("chain_id" = ChainId, Path)), request_body = ChainAiKeyInput,
    responses((status = 200, body = ChainAiKeyView), (status = 400, body = ErrorBody),
              (status = 403, description = "`owner_only` / `reauth_required`", body = ErrorBody),
              (status = 404, body = ErrorBody), (status = 503, description = "`encryption_unavailable`", body = ErrorBody)))]
pub async fn save_key(
    State(ai): State<Ai>,
    ctx: ChainCtx,
    user: CurrentUser,
    client: ClientInfo,
    Json(input): Json<ChainAiKeyInput>,
) -> ApiResult<Json<ChainAiKeyView>> {
    ctx.require_owner()?;
    user.require_recent_auth()?;
    let model = validate_model(&input.model)?;
    let base_url = resolve_base_url(&ai, input.kind, input.base_url.as_deref()).await?;
    let current = load(ai.db(), ctx.chain_id).await?;
    let new_key = match &input.api_key {
        Some(k) if !k.expose().trim().is_empty() => Some(validate_key(k.expose())?.to_owned()),
        _ => None,
    };
    let kind_changed = current
        .as_ref()
        .is_some_and(|c| Provider::parse(&c.kind) != input.kind);
    if new_key.is_none() && (current.is_none() || kind_changed) {
        return Err(ApiError::bad_request(
            "key_required",
            "Nhập key của nhà cung cấp AI.",
        ));
    }
    let sealed = match &new_key {
        Some(k) => Some(
            ai.cipher()
                .ok_or_else(encryption_unavailable)?
                .encrypt(KEY_PURPOSE, k),
        ),
        None => None,
    };
    let mut tx = ai.db().begin().await?;
    sqlx::query(
        "INSERT INTO chain_ai_keys (chain_id, kind, base_url, model, key_enc, key_hint, enabled, updated_by)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
         ON CONFLICT (chain_id) DO UPDATE SET
             kind = EXCLUDED.kind, base_url = EXCLUDED.base_url, model = EXCLUDED.model,
             key_enc = coalesce($5, chain_ai_keys.key_enc), key_hint = coalesce($6, chain_ai_keys.key_hint),
             enabled = EXCLUDED.enabled, updated_by = EXCLUDED.updated_by, updated_at = now(),
             last_error = CASE WHEN $5 IS NULL THEN chain_ai_keys.last_error END,
             last_error_at = CASE WHEN $5 IS NULL THEN chain_ai_keys.last_error_at END",
    )
    .bind(ctx.chain_id)
    .bind(input.kind.as_str())
    .bind(&base_url)
    .bind(&model)
    .bind(&sealed)
    .bind(new_key.as_deref().map(hint))
    .bind(input.enabled)
    .bind(ctx.user_id)
    .execute(&mut *tx)
    .await?;
    audit::record(
        &mut *tx,
        event(&ctx, &client, "chain.ai_key.save").changes(json!({
            "kind": input.kind.as_str(),
            "model": model,
            "base_url": base_url,
            "enabled": input.enabled,
            "key_changed": new_key.is_some(),
        })),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(view(&ai, ctx.chain_id).await?))
}

/// Xoá key AI riêng → doanh nghiệp dùng lại AI của hệ thống (chỉ chủ, cần xác nhận lại mật khẩu).
#[utoipa::path(delete, path = "/api/chains/{chain_id}/ai-key", operation_id = "chain_ai_key_delete", tag = "ai",
    params(("chain_id" = ChainId, Path)),
    responses((status = 200, body = ChainAiKeyView),
              (status = 403, description = "`owner_only` / `reauth_required`", body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn delete_key(
    State(ai): State<Ai>,
    ctx: ChainCtx,
    user: CurrentUser,
    client: ClientInfo,
) -> ApiResult<Json<ChainAiKeyView>> {
    ctx.require_owner()?;
    user.require_recent_auth()?;
    let mut tx = ai.db().begin().await?;
    let removed = sqlx::query("DELETE FROM chain_ai_keys WHERE chain_id = $1")
        .bind(ctx.chain_id)
        .execute(&mut *tx)
        .await?
        .rows_affected()
        > 0;
    if removed {
        audit::record(&mut *tx, event(&ctx, &client, "chain.ai_key.delete")).await?;
    }
    tx.commit().await?;
    Ok(Json(view(&ai, ctx.chain_id).await?))
}

/// Thử key trước khi lưu (hoặc key đang lưu khi để trống). Không tính vào lượng dùng.
#[utoipa::path(post, path = "/api/chains/{chain_id}/ai-key/test", operation_id = "chain_ai_key_test", tag = "ai",
    params(("chain_id" = ChainId, Path)), request_body = ChainAiTestInput,
    responses((status = 200, body = AiTestResult), (status = 400, body = ErrorBody),
              (status = 403, body = ErrorBody), (status = 404, body = ErrorBody), (status = 429, body = ErrorBody)))]
pub async fn test_key(
    State(ai): State<Ai>,
    ctx: ChainCtx,
    Json(input): Json<ChainAiTestInput>,
) -> ApiResult<Json<AiTestResult>> {
    ctx.require_owner()?;
    ratelimit::hit(
        ai.db(),
        &format!("chain_ai_test:{}", ctx.chain_id),
        TEST_PER_CHAIN,
    )
    .await?;
    let model = validate_model(&input.model)?;
    let base_url = resolve_base_url(&ai, input.kind, input.base_url.as_deref()).await?;
    let key = match &input.api_key {
        Some(k) if !k.expose().trim().is_empty() => {
            SecretString::new(validate_key(k.expose())?.to_owned())
        }
        _ => {
            let saved = load(ai.db(), ctx.chain_id)
                .await?
                .filter(|r| Provider::parse(&r.kind) == input.kind);
            let Some(saved) = saved else {
                return Err(ApiError::bad_request(
                    "key_required",
                    "Nhập key của nhà cung cấp AI.",
                ));
            };
            match ai.decrypt(&saved.key_enc) {
                Ok(k) => k,
                Err(u) => {
                    return Ok(Json(AiTestResult {
                        ok: false,
                        latency_ms: 0,
                        reply: None,
                        error: Some(u.message().into()),
                    }));
                }
            }
        }
    };
    let client = ai.client(input.kind, &base_url, &model, Some(key));
    Ok(Json(ping(client.as_ref()).await))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_ips_blocked() {
        for ip in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "::1",
            "fd00::1",
            "fe80::1",
            "::ffff:127.0.0.1",
        ] {
            assert!(private_ip(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["8.8.8.8", "1.1.1.1", "2606:4700::1111"] {
            assert!(!private_ip(ip.parse().unwrap()), "{ip}");
        }
    }
}
