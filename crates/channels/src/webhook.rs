//! `POST /api/webhooks/zernio/{key_id}`: Zernio đẩy sự kiện (tin nhắn, bình luận, mất kết nối…).
//! Xác thực: `X-Zernio-Signature` = hex HMAC-SHA256(body thô, secret webhook của key). Lưu rồi trả 200 ngay
//! (Zernio chờ tối đa 5 giây); trùng id → bỏ qua. Lỗi DB → 500 để Zernio gửi lại.

use axum::{
    Json,
    body::Bytes,
    extract::{Path, State, rejection::PathRejection},
    http::{HeaderMap, StatusCode},
};
use crewmate_kernel::{ApiError, ApiResult, error::ErrorBody, ids::ChainId};
use hmac::{Hmac, Mac};
use serde::Serialize;
use serde_json::Value;
use sha2::Sha256;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{Channels, SECRET_PURPOSE, ZernioKeyId, zernio::text};

#[derive(Serialize, ToSchema)]
pub struct WebhookAck {
    pub ok: bool,
}

/// Lời báo khi mạng xã hội báo mất kết nối.
const LOST: &str =
    "Mạng xã hội báo mất kết nối (đổi mật khẩu, gỡ quyền…). Kết nối lại để tiếp tục nhận tin.";

fn hex_decode(s: &str) -> Option<Vec<u8>> {
    let s = s.trim();
    let s = s.strip_prefix("sha256=").unwrap_or(s);
    if !s.len().is_multiple_of(2) || s.len() > 256 {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok())
        .collect()
}

/// Chữ ký đúng (so sánh thời gian hằng).
pub(crate) fn verify(secret: &str, body: &[u8], signature: &str) -> bool {
    let Some(sig) = hex_decode(signature) else {
        return false;
    };
    let mut mac =
        Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("HMAC nhận khoá mọi độ dài");
    mac.update(body);
    mac.verify_slice(&sig).is_ok()
}

/// Nhận sự kiện từ Zernio (xác thực bằng chữ ký, không bằng phiên).
#[utoipa::path(post, path = "/api/webhooks/zernio/{key_id}", operation_id = "zernio_webhook", tag = "channels",
    params(("key_id" = ZernioKeyId, Path)),
    request_body(content = Object, description = "Sự kiện Zernio (JSON)"),
    responses((status = 200, body = WebhookAck), (status = 400, body = ErrorBody),
              (status = 403, description = "`bad_signature`", body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn receive(
    State(ch): State<Channels>,
    path: Result<Path<ZernioKeyId>, PathRejection>,
    headers: HeaderMap,
    body: Bytes,
) -> ApiResult<Json<WebhookAck>> {
    let key_id = path.map(|Path(id)| id).map_err(|_| ApiError::not_found())?;
    let row: Option<(ChainId, String)> =
        sqlx::query_as("SELECT chain_id, webhook_secret_enc FROM zernio_keys WHERE id = $1")
            .bind(key_id)
            .fetch_optional(ch.db())
            .await?;
    let (chain_id, sealed) = row.ok_or_else(ApiError::not_found)?;
    let secret = ch.open(SECRET_PURPOSE, &sealed)?;
    let signature = headers
        .get("x-zernio-signature")
        .or_else(|| headers.get("x-late-signature"))
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    if body.is_empty() || !verify(secret.expose(), &body, signature) {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "bad_signature",
            "Chữ ký không hợp lệ.",
        ));
    }
    let payload: Value = serde_json::from_slice(&body)
        .map_err(|_| ApiError::bad_request("invalid_json", "Thân không phải JSON."))?;
    let event_id = text(&payload["id"])
        .filter(|id| id.len() <= 200)
        .ok_or_else(|| ApiError::bad_request("missing_id", "Thiếu id sự kiện."))?;
    let event_type: String = text(&payload["event"])
        .unwrap_or_else(|| "unknown".into())
        .chars()
        .take(100)
        .collect();
    let account_id = text(&payload["account"]["accountId"])
        .or_else(|| text(&payload["account"]["id"]))
        .or_else(|| text(&payload["message"]["accountId"]))
        .or_else(|| text(&payload["comment"]["accountId"]));

    // Sự kiện chỉ thay đổi trạng thái kênh: xử lý luôn. Tin nhắn / bình luận: chờ Hộp thư khách.
    let state = match event_type.as_str() {
        "account.disconnected" | "webhook.test" => "done",
        "message.received" | "message.sent" | "comment.received" | "reaction.received" => "pending",
        _ => "skipped",
    };
    let mut tx = ch.db().begin().await?;
    let inserted = sqlx::query(
        "INSERT INTO channel_events (id, chain_id, key_id, event_id, event_type, account_id, payload, state)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8) ON CONFLICT (key_id, event_id) DO NOTHING",
    )
    .bind(Uuid::now_v7())
    .bind(chain_id)
    .bind(key_id)
    .bind(&event_id)
    .bind(&event_type)
    .bind(&account_id)
    .bind(&payload)
    .bind(state)
    .execute(&mut *tx)
    .await?
    .rows_affected()
        > 0;
    if inserted
        && event_type == "account.disconnected"
        && let Some(account) = &account_id
    {
        sqlx::query(
            "UPDATE channels SET status = 'error', status_detail = $4, updated_at = now()
             WHERE chain_id = $1 AND key_id = $2 AND account_id = $3 AND status = 'connected'",
        )
        .bind(chain_id)
        .bind(key_id)
        .bind(account)
        .bind(LOST)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(Json(WebhookAck { ok: true }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sign(secret: &str, body: &[u8]) -> String {
        let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).unwrap();
        mac.update(body);
        mac.finalize()
            .into_bytes()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    #[test]
    fn signature_checks() {
        let body = br#"{"id":"e1"}"#;
        let good = sign("bi-mat", body);
        assert!(verify("bi-mat", body, &good));
        assert!(verify("bi-mat", body, &good.to_uppercase()));
        assert!(!verify("khac", body, &good));
        assert!(!verify("bi-mat", br#"{"id":"e2"}"#, &good));
        assert!(!verify("bi-mat", body, "zz"));
        assert!(!verify("bi-mat", body, ""));
    }
}
