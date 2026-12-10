//! Key AI riêng của doanh nghiệp (BYOK): chủ doanh nghiệp tự thêm nhà cung cấp AI + nhiều key, như AI của hệ
//! thống (cùng code ở `providers.rs`, phạm vi [`Scope::Chain`]).
//!
//! - Doanh nghiệp có ít nhất 1 nhà cung cấp dùng được (đang bật + có key bật) → mọi lượt gọi LLM của doanh nghiệp
//!   đi qua các nhà cung cấp này theo thứ tự (chính → dự phòng, key xoay vòng), **không** theo công tắc tổng,
//!   không trừ hạn mức tháng của hệ thống; vẫn đếm lượng dùng (`ai_usage.byok`).
//! - Mọi key riêng lỗi (sai key, hết tiền…) → agent chuyển người như khi AI hệ thống lỗi; **không tự dùng AI hệ
//!   thống** (tránh tính nhầm vào hạn mức chung). Tắt / xoá hết nhà cung cấp riêng → dùng lại AI hệ thống.
//! - Chỉ chủ doanh nghiệp; đổi dữ liệu cần xác nhận lại mật khẩu; key mã hoá, chỉ trả 4 ký tự cuối; nhật ký
//!   `chain.ai.*`.
//! - Chống SSRF: chỉ "Tương thích OpenAI" được tự nhập địa chỉ; production bắt buộc https và chặn địa chỉ nội bộ
//!   (kể cả sau khi phân giải DNS). Loại khác luôn dùng địa chỉ chính thức.

use std::net::IpAddr;

use axum::{Json, extract::State};
use crewmate_identity::CurrentUser;
use crewmate_kernel::{ApiError, ApiResult, error::ErrorBody, http::ClientInfo, ids::ChainId};
use crewmate_org::ChainCtx;

use crate::{
    Ai, AiKeyInput, AiKeyPatch, AiProviderInput, AiProviderMove, AiProviderUpdate, AiProvidersPage,
    AiTestInput, AiTestResult, Provider,
    handlers::validate_base_url,
    providers::{self, KPath, PPath, Scope, Who, key_ids, provider_id},
};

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

/// Địa chỉ API cho nhà cung cấp của doanh nghiệp: loại chính thức → địa chỉ cố định; "Tương thích OpenAI" →
/// kiểm định dạng + (production) chặn địa chỉ nội bộ.
pub(crate) async fn resolve_base_url(
    ai: &Ai,
    kind: Provider,
    raw: Option<&str>,
) -> ApiResult<String> {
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

/// Chủ doanh nghiệp + (khi đổi dữ liệu) vừa xác nhận mật khẩu.
fn owner(ctx: &ChainCtx, user: &CurrentUser, client: &ClientInfo) -> ApiResult<Who> {
    ctx.require_owner()?;
    user.require_recent_auth()?;
    Ok(Who {
        scope: Scope::Chain(ctx.chain_id),
        actor: crewmate_audit::Actor::Member(ctx.member_id.0),
        ip: client.ip_string(),
    })
}

/// Nhà cung cấp AI riêng của doanh nghiệp + key (chỉ chủ doanh nghiệp).
#[utoipa::path(get, path = "/api/chains/{chain_id}/ai/providers", tag = "ai",
    operation_id = "chain_ai_providers_list", params(("chain_id" = ChainId, Path)),
    responses((status = 200, body = AiProvidersPage), (status = 403, description = "`owner_only`", body = ErrorBody),
              (status = 404, body = ErrorBody)))]
pub async fn list(State(ai): State<Ai>, ctx: ChainCtx) -> ApiResult<Json<AiProvidersPage>> {
    ctx.require_owner()?;
    Ok(Json(
        providers::page(&ai, Scope::Chain(ctx.chain_id)).await?,
    ))
}

/// Thêm nhà cung cấp AI riêng (vào cuối thứ tự dùng).
#[utoipa::path(post, path = "/api/chains/{chain_id}/ai/providers", tag = "ai",
    operation_id = "chain_ai_provider_create", params(("chain_id" = ChainId, Path)), request_body = AiProviderInput,
    responses((status = 200, body = AiProvidersPage), (status = 400, body = ErrorBody),
              (status = 403, description = "`owner_only` / `reauth_required`", body = ErrorBody),
              (status = 404, body = ErrorBody), (status = 409, description = "`too_many`", body = ErrorBody)))]
pub async fn create(
    State(ai): State<Ai>,
    ctx: ChainCtx,
    user: CurrentUser,
    client: ClientInfo,
    Json(input): Json<AiProviderInput>,
) -> ApiResult<Json<AiProvidersPage>> {
    let who = owner(&ctx, &user, &client)?;
    Ok(Json(providers::create_provider(&ai, &who, input).await?))
}

/// Sửa nhà cung cấp AI riêng.
#[utoipa::path(put, path = "/api/chains/{chain_id}/ai/providers/{provider_id}", tag = "ai",
    operation_id = "chain_ai_provider_update",
    params(("chain_id" = ChainId, Path), ("provider_id" = Uuid, Path)), request_body = AiProviderUpdate,
    responses((status = 200, body = AiProvidersPage), (status = 400, body = ErrorBody),
              (status = 403, description = "`owner_only` / `reauth_required`", body = ErrorBody),
              (status = 404, body = ErrorBody)))]
pub async fn update(
    State(ai): State<Ai>,
    ctx: ChainCtx,
    user: CurrentUser,
    client: ClientInfo,
    path: PPath,
    Json(input): Json<AiProviderUpdate>,
) -> ApiResult<Json<AiProvidersPage>> {
    let id = provider_id(path)?;
    let who = owner(&ctx, &user, &client)?;
    Ok(Json(
        providers::update_provider(&ai, &who, id, input).await?,
    ))
}

/// Xoá nhà cung cấp AI riêng cùng mọi key của nó.
#[utoipa::path(delete, path = "/api/chains/{chain_id}/ai/providers/{provider_id}", tag = "ai",
    operation_id = "chain_ai_provider_delete", params(("chain_id" = ChainId, Path), ("provider_id" = Uuid, Path)),
    responses((status = 200, body = AiProvidersPage),
              (status = 403, description = "`owner_only` / `reauth_required`", body = ErrorBody),
              (status = 404, body = ErrorBody)))]
pub async fn delete(
    State(ai): State<Ai>,
    ctx: ChainCtx,
    user: CurrentUser,
    client: ClientInfo,
    path: PPath,
) -> ApiResult<Json<AiProvidersPage>> {
    let id = provider_id(path)?;
    let who = owner(&ctx, &user, &client)?;
    Ok(Json(providers::delete_provider(&ai, &who, id).await?))
}

/// Đổi thứ tự dùng (lên = được dùng trước).
#[utoipa::path(post, path = "/api/chains/{chain_id}/ai/providers/{provider_id}/move", tag = "ai",
    operation_id = "chain_ai_provider_move",
    params(("chain_id" = ChainId, Path), ("provider_id" = Uuid, Path)), request_body = AiProviderMove,
    responses((status = 200, body = AiProvidersPage),
              (status = 403, description = "`owner_only` / `reauth_required`", body = ErrorBody),
              (status = 404, body = ErrorBody)))]
pub async fn move_provider(
    State(ai): State<Ai>,
    ctx: ChainCtx,
    user: CurrentUser,
    client: ClientInfo,
    path: PPath,
    Json(input): Json<AiProviderMove>,
) -> ApiResult<Json<AiProvidersPage>> {
    let id = provider_id(path)?;
    let who = owner(&ctx, &user, &client)?;
    Ok(Json(
        providers::move_provider(&ai, &who, id, input.direction).await?,
    ))
}

/// Thêm key cho nhà cung cấp AI riêng.
#[utoipa::path(post, path = "/api/chains/{chain_id}/ai/providers/{provider_id}/keys", tag = "ai",
    operation_id = "chain_ai_key_add",
    params(("chain_id" = ChainId, Path), ("provider_id" = Uuid, Path)), request_body = AiKeyInput,
    responses((status = 200, body = AiProvidersPage), (status = 400, body = ErrorBody),
              (status = 403, description = "`owner_only` / `reauth_required`", body = ErrorBody),
              (status = 404, body = ErrorBody), (status = 409, description = "`too_many`", body = ErrorBody),
              (status = 503, description = "`encryption_unavailable`", body = ErrorBody)))]
pub async fn add_key(
    State(ai): State<Ai>,
    ctx: ChainCtx,
    user: CurrentUser,
    client: ClientInfo,
    path: PPath,
    Json(input): Json<AiKeyInput>,
) -> ApiResult<Json<AiProvidersPage>> {
    let id = provider_id(path)?;
    let who = owner(&ctx, &user, &client)?;
    Ok(Json(
        providers::add_key(&ai, &who, id, input, ctx.user_id).await?,
    ))
}

/// Đổi tên / bật / tắt key riêng.
#[utoipa::path(patch, path = "/api/chains/{chain_id}/ai/providers/{provider_id}/keys/{key_id}", tag = "ai",
    operation_id = "chain_ai_key_update",
    params(("chain_id" = ChainId, Path), ("provider_id" = Uuid, Path), ("key_id" = Uuid, Path)),
    request_body = AiKeyPatch,
    responses((status = 200, body = AiProvidersPage), (status = 400, body = ErrorBody),
              (status = 403, description = "`owner_only` / `reauth_required`", body = ErrorBody),
              (status = 404, body = ErrorBody)))]
pub async fn update_key(
    State(ai): State<Ai>,
    ctx: ChainCtx,
    user: CurrentUser,
    client: ClientInfo,
    path: KPath,
    Json(input): Json<AiKeyPatch>,
) -> ApiResult<Json<AiProvidersPage>> {
    let ids = key_ids(path)?;
    let who = owner(&ctx, &user, &client)?;
    Ok(Json(providers::update_key(&ai, &who, ids, input).await?))
}

/// Xoá key riêng.
#[utoipa::path(delete, path = "/api/chains/{chain_id}/ai/providers/{provider_id}/keys/{key_id}", tag = "ai",
    operation_id = "chain_ai_key_delete",
    params(("chain_id" = ChainId, Path), ("provider_id" = Uuid, Path), ("key_id" = Uuid, Path)),
    responses((status = 200, body = AiProvidersPage),
              (status = 403, description = "`owner_only` / `reauth_required`", body = ErrorBody),
              (status = 404, body = ErrorBody)))]
pub async fn delete_key(
    State(ai): State<Ai>,
    ctx: ChainCtx,
    user: CurrentUser,
    client: ClientInfo,
    path: KPath,
) -> ApiResult<Json<AiProvidersPage>> {
    let ids = key_ids(path)?;
    let who = owner(&ctx, &user, &client)?;
    Ok(Json(providers::delete_key(&ai, &who, ids).await?))
}

/// Thử kết nối 1 nhà cung cấp AI riêng (10 lần / phút / doanh nghiệp). Không tính vào lượng dùng.
#[utoipa::path(post, path = "/api/chains/{chain_id}/ai/providers/{provider_id}/test", tag = "ai",
    operation_id = "chain_ai_provider_test",
    params(("chain_id" = ChainId, Path), ("provider_id" = Uuid, Path)), request_body = AiTestInput,
    responses((status = 200, body = AiTestResult), (status = 403, description = "`owner_only`", body = ErrorBody),
              (status = 404, body = ErrorBody), (status = 429, body = ErrorBody)))]
pub async fn test(
    State(ai): State<Ai>,
    ctx: ChainCtx,
    path: PPath,
    Json(input): Json<AiTestInput>,
) -> ApiResult<Json<AiTestResult>> {
    let id = provider_id(path)?;
    ctx.require_owner()?;
    Ok(Json(
        providers::test_provider(
            &ai,
            Scope::Chain(ctx.chain_id),
            &format!("chain_ai_test:{}", ctx.chain_id),
            id,
            input.key_id,
        )
        .await?,
    ))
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
