//! Admin: nhà cung cấp AI (Ollama, OpenAI, Claude, Gemini, tương thích OpenAI) và key của từng nhà cung cấp.
//!
//! - Mỗi nhà cung cấp nhiều key; key chỉ hiện 4 ký tự cuối, không bao giờ trả về web.
//! - Thứ tự nhà cung cấp = thứ tự dùng (đầu = chính, sau = dự phòng khi lỗi).
//! - Mọi thay đổi cần xác nhận lại mật khẩu và ghi nhật ký `admin.ai.*` (không ghi key).

use axum::{
    Json,
    extract::{Path, State, rejection::PathRejection},
    http::StatusCode,
};
use chrono::{DateTime, Utc};
use crewmate_audit::{self as audit, Actor, Event};
use crewmate_identity::CurrentUser;
use crewmate_kernel::{
    ApiError, ApiResult, SecretString,
    error::ErrorBody,
    http::ClientInfo,
    ratelimit::{self, Limit},
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sqlx::{PgConnection, PgPool};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    Ai, KEY_PURPOSE, Provider,
    handlers::{AiTestResult, hint, ping, validate_base_url, validate_key, validate_model},
    this_month,
};

/// Thử kết nối: tối đa 10 lần / phút / admin.
const TEST_PER_ADMIN: Limit = Limit::new(10, 60);
const MAX_PROVIDERS: i64 = 20;
const MAX_KEYS: i64 = 50;

/// 1 loại nhà cung cấp, kèm giá trị gợi ý khi thêm mới.
#[derive(Serialize, ToSchema)]
pub struct AiProviderKind {
    pub kind: Provider,
    pub label: String,
    pub default_base_url: String,
    pub default_model: String,
}

#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct AiKeyView {
    pub id: Uuid,
    #[serde(skip)]
    pub provider_id: Uuid,
    pub label: String,
    /// 4 ký tự cuối của key.
    pub key_hint: String,
    pub enabled: bool,
    pub last_used_at: Option<DateTime<Utc>>,
    /// Lỗi gần nhất khi gọi bằng key này (đã cắt ngắn, không chứa key).
    pub last_error: Option<String>,
    pub last_error_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
    /// Tháng này (giờ VN).
    pub calls_this_month: i64,
    pub errors_this_month: i64,
    pub tokens_this_month: i64,
}

#[derive(Serialize, ToSchema)]
pub struct AiProviderView {
    pub id: Uuid,
    pub kind: Provider,
    pub kind_label: String,
    pub name: String,
    pub base_url: String,
    pub model: String,
    pub enabled: bool,
    /// Chạy được không cần key (Ollama tự host).
    pub keyless_ok: bool,
    /// Đang bật và có key bật (hoặc không cần key) → được dùng.
    pub usable: bool,
    pub keys: Vec<AiKeyView>,
    /// Tháng này, mọi key (kể cả key đã xoá).
    pub calls_this_month: i64,
    pub tokens_this_month: i64,
}

#[derive(Serialize, ToSchema)]
pub struct AiProvidersPage {
    /// Theo thứ tự dùng: đầu = chính, sau = dự phòng.
    pub providers: Vec<AiProviderView>,
    pub kinds: Vec<AiProviderKind>,
    /// Server có khoá mã hoá (`TOKEN_ENCRYPTION_KEYS`) → lưu key được.
    pub encryption_ready: bool,
}

#[derive(Deserialize, ToSchema)]
pub struct AiProviderInput {
    pub kind: Provider,
    pub name: String,
    pub base_url: String,
    pub model: String,
    #[serde(default = "yes")]
    pub enabled: bool,
}

fn yes() -> bool {
    true
}

/// Sửa nhà cung cấp (không đổi loại: key của loại này có thể không dùng được cho loại khác).
#[derive(Deserialize, ToSchema)]
pub struct AiProviderUpdate {
    pub name: String,
    pub base_url: String,
    pub model: String,
    pub enabled: bool,
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum MoveDirection {
    Up,
    Down,
}

#[derive(Deserialize, ToSchema)]
pub struct AiProviderMove {
    pub direction: MoveDirection,
}

#[derive(Deserialize, ToSchema)]
pub struct AiKeyInput {
    pub label: String,
    pub api_key: SecretString,
}

#[derive(Deserialize, ToSchema)]
pub struct AiKeyPatch {
    pub label: Option<String>,
    pub enabled: Option<bool>,
}

#[derive(Deserialize, ToSchema)]
pub struct AiTestInput {
    /// Key để thử; trống = key đang bật đầu tiên (hoặc không key nếu Ollama tự host).
    #[serde(default)]
    pub key_id: Option<Uuid>,
}

#[derive(sqlx::FromRow)]
struct ProviderRow {
    id: Uuid,
    kind: String,
    name: String,
    base_url: String,
    model: String,
    enabled: bool,
    calls: i64,
    tokens: i64,
}

fn validate_label(raw: &str, what: &str) -> ApiResult<String> {
    let v = raw.trim();
    if v.is_empty() || v.chars().count() > 60 {
        return Err(ApiError::bad_request(
            "invalid_name",
            format!("{what} dài 1–60 ký tự."),
        ));
    }
    Ok(v.to_owned())
}

fn ids<T>(path: Result<Path<T>, PathRejection>) -> ApiResult<T> {
    path.map(|Path(v)| v).map_err(|_| ApiError::not_found())
}

fn encryption_unavailable() -> ApiError {
    ApiError::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "encryption_unavailable",
        "Máy chủ chưa có khoá mã hoá (TOKEN_ENCRYPTION_KEYS) nên chưa lưu được key.",
    )
}

pub(crate) async fn page(ai: &Ai) -> ApiResult<AiProvidersPage> {
    let db = ai.db();
    let rows: Vec<ProviderRow> = sqlx::query_as(concat!(
        "SELECT p.id, p.kind, p.name, p.base_url, p.model, p.enabled,
             coalesce(sum(u.calls), 0)::bigint AS calls,
             coalesce(sum(u.tokens_in + u.tokens_out), 0)::bigint AS tokens
         FROM ai_providers p
         LEFT JOIN ai_provider_usage u ON u.provider_id = p.id AND u.month = ",
        this_month!(),
        " GROUP BY p.id ORDER BY p.position, p.created_at"
    ))
    .fetch_all(db)
    .await?;
    let mut keys: Vec<AiKeyView> = sqlx::query_as(concat!(
        "SELECT k.id, k.provider_id, k.label, k.key_hint, k.enabled, k.last_used_at, k.last_error, k.last_error_at,
             k.created_at, coalesce(u.calls, 0) AS calls_this_month, coalesce(u.errors, 0) AS errors_this_month,
             coalesce(u.tokens_in + u.tokens_out, 0) AS tokens_this_month
         FROM ai_provider_keys k
         LEFT JOIN ai_provider_usage u ON u.provider_id = k.provider_id AND u.key_id = k.id AND u.month = ",
        this_month!(),
        " ORDER BY k.created_at"
    ))
    .fetch_all(db)
    .await?;
    let providers = rows
        .into_iter()
        .map(|r| {
            let kind = Provider::parse(&r.kind);
            let (mine, rest): (Vec<_>, Vec<_>) =
                keys.drain(..).partition(|k| k.provider_id == r.id);
            keys = rest;
            let keyless_ok = kind.keyless_ok(&r.base_url);
            AiProviderView {
                usable: r.enabled && (keyless_ok || mine.iter().any(|k| k.enabled)),
                id: r.id,
                kind,
                kind_label: kind.label().to_owned(),
                name: r.name,
                base_url: r.base_url,
                model: r.model,
                enabled: r.enabled,
                keyless_ok,
                keys: mine,
                calls_this_month: r.calls,
                tokens_this_month: r.tokens,
            }
        })
        .collect();
    Ok(AiProvidersPage {
        providers,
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

async fn record(
    conn: &mut PgConnection,
    user: &CurrentUser,
    client: &ClientInfo,
    action: &'static str,
    changes: Value,
) -> ApiResult<()> {
    audit::record(
        &mut *conn,
        Event::new(Actor::Admin(user.user_id), action)
            .changes(changes)
            .ip(client.ip_string()),
    )
    .await?;
    Ok(())
}

/// Tên nhà cung cấp (khoá dòng để sửa); không có → 404.
async fn provider_name(conn: &mut PgConnection, id: Uuid) -> ApiResult<(String, Provider)> {
    let row: Option<(String, String)> =
        sqlx::query_as("SELECT name, kind FROM ai_providers WHERE id = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *conn)
            .await?;
    row.map(|(n, k)| (n, Provider::parse(&k)))
        .ok_or_else(ApiError::not_found)
}

/// Danh sách nhà cung cấp + key (admin).
#[utoipa::path(get, path = "/api/admin/ai/providers", tag = "admin",
    responses((status = 200, body = AiProvidersPage), (status = 404, body = ErrorBody)))]
pub async fn list_providers(State(ai): State<Ai>) -> ApiResult<Json<AiProvidersPage>> {
    Ok(Json(page(&ai).await?))
}

fn check_provider(
    ai: &Ai,
    base_url: &str,
    model: &str,
    name: &str,
) -> ApiResult<(String, String, String)> {
    Ok((
        validate_label(name, "Tên")?,
        validate_base_url(base_url, ai.production())?,
        validate_model(model)?,
    ))
}

/// Thêm nhà cung cấp (vào cuối thứ tự dùng).
#[utoipa::path(post, path = "/api/admin/ai/providers", tag = "admin", request_body = AiProviderInput,
    responses((status = 200, body = AiProvidersPage), (status = 400, body = ErrorBody),
              (status = 403, description = "`reauth_required`", body = ErrorBody), (status = 404, body = ErrorBody),
              (status = 409, description = "`too_many`", body = ErrorBody)))]
pub async fn create_provider(
    State(ai): State<Ai>,
    user: CurrentUser,
    client: ClientInfo,
    Json(input): Json<AiProviderInput>,
) -> ApiResult<Json<AiProvidersPage>> {
    user.require_recent_auth()?;
    let (name, base_url, model) = check_provider(&ai, &input.base_url, &input.model, &input.name)?;
    let mut tx = ai.db().begin().await?;
    sqlx::query("LOCK TABLE ai_providers IN SHARE ROW EXCLUSIVE MODE")
        .execute(&mut *tx)
        .await?;
    let (count, next): (i64, i32) =
        sqlx::query_as("SELECT count(*), coalesce(max(position), 0) + 1 FROM ai_providers")
            .fetch_one(&mut *tx)
            .await?;
    if count >= MAX_PROVIDERS {
        return Err(ApiError::conflict(
            "too_many",
            format!("Tối đa {MAX_PROVIDERS} nhà cung cấp."),
        ));
    }
    sqlx::query(
        "INSERT INTO ai_providers (kind, name, base_url, model, enabled, position) VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(input.kind.as_str())
    .bind(&name)
    .bind(&base_url)
    .bind(&model)
    .bind(input.enabled)
    .bind(next)
    .execute(&mut *tx)
    .await?;
    record(
        &mut tx,
        &user,
        &client,
        "admin.ai.provider.create",
        json!({ "name": name, "kind": input.kind.as_str(), "base_url": base_url, "model": model }),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(page(&ai).await?))
}

/// Sửa nhà cung cấp.
#[utoipa::path(put, path = "/api/admin/ai/providers/{provider_id}", tag = "admin", request_body = AiProviderUpdate,
    params(("provider_id" = Uuid, Path)),
    responses((status = 200, body = AiProvidersPage), (status = 400, body = ErrorBody),
              (status = 403, description = "`reauth_required`", body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn update_provider(
    State(ai): State<Ai>,
    user: CurrentUser,
    client: ClientInfo,
    path: Result<Path<Uuid>, PathRejection>,
    Json(input): Json<AiProviderUpdate>,
) -> ApiResult<Json<AiProvidersPage>> {
    let id = ids(path)?;
    user.require_recent_auth()?;
    let mut tx = ai.db().begin().await?;
    let before: Option<(String, String, String, bool)> = sqlx::query_as(
        "SELECT name, base_url, model, enabled FROM ai_providers WHERE id = $1 FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    let (b_name, b_url, b_model, b_enabled) = before.ok_or_else(ApiError::not_found)?;
    let (name, base_url, model) = check_provider(&ai, &input.base_url, &input.model, &input.name)?;
    sqlx::query(
        "UPDATE ai_providers SET name = $2, base_url = $3, model = $4, enabled = $5, updated_at = now() WHERE id = $1",
    )
    .bind(id)
    .bind(&name)
    .bind(&base_url)
    .bind(&model)
    .bind(input.enabled)
    .execute(&mut *tx)
    .await?;
    let mut changes = Map::new();
    changes.insert("provider".into(), json!(b_name));
    let mut diff = |field: &str, from: Value, to: Value| {
        if from != to {
            changes.insert(field.into(), json!({ "from": from, "to": to }));
        }
    };
    diff("name", json!(b_name), json!(name));
    diff("base_url", json!(b_url), json!(base_url));
    diff("model", json!(b_model), json!(model));
    diff("enabled", json!(b_enabled), json!(input.enabled));
    if changes.len() > 1 {
        record(
            &mut tx,
            &user,
            &client,
            "admin.ai.provider.update",
            Value::Object(changes),
        )
        .await?;
    }
    tx.commit().await?;
    Ok(Json(page(&ai).await?))
}

/// Xoá nhà cung cấp cùng mọi key của nó (số liệu lượng dùng giữ lại).
#[utoipa::path(delete, path = "/api/admin/ai/providers/{provider_id}", tag = "admin",
    params(("provider_id" = Uuid, Path)),
    responses((status = 200, body = AiProvidersPage),
              (status = 403, description = "`reauth_required`", body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn delete_provider(
    State(ai): State<Ai>,
    user: CurrentUser,
    client: ClientInfo,
    path: Result<Path<Uuid>, PathRejection>,
) -> ApiResult<Json<AiProvidersPage>> {
    let id = ids(path)?;
    user.require_recent_auth()?;
    let mut tx = ai.db().begin().await?;
    let (name, kind) = provider_name(&mut tx, id).await?;
    let keys: i64 =
        sqlx::query_scalar("SELECT count(*) FROM ai_provider_keys WHERE provider_id = $1")
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
    sqlx::query("DELETE FROM ai_providers WHERE id = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    record(
        &mut tx,
        &user,
        &client,
        "admin.ai.provider.delete",
        json!({ "name": name, "kind": kind.as_str(), "keys": keys }),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(page(&ai).await?))
}

/// Đổi thứ tự dùng (lên = được dùng trước).
#[utoipa::path(post, path = "/api/admin/ai/providers/{provider_id}/move", tag = "admin", request_body = AiProviderMove,
    params(("provider_id" = Uuid, Path)),
    responses((status = 200, body = AiProvidersPage),
              (status = 403, description = "`reauth_required`", body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn move_provider(
    State(ai): State<Ai>,
    user: CurrentUser,
    client: ClientInfo,
    path: Result<Path<Uuid>, PathRejection>,
    Json(input): Json<AiProviderMove>,
) -> ApiResult<Json<AiProvidersPage>> {
    let id = ids(path)?;
    user.require_recent_auth()?;
    let mut tx = ai.db().begin().await?;
    sqlx::query("LOCK TABLE ai_providers IN SHARE ROW EXCLUSIVE MODE")
        .execute(&mut *tx)
        .await?;
    let order: Vec<(Uuid, String)> =
        sqlx::query_as("SELECT id, name FROM ai_providers ORDER BY position, created_at")
            .fetch_all(&mut *tx)
            .await?;
    let Some(i) = order.iter().position(|(pid, _)| *pid == id) else {
        return Err(ApiError::not_found());
    };
    let j = match input.direction {
        MoveDirection::Up if i > 0 => i - 1,
        MoveDirection::Down if i + 1 < order.len() => i + 1,
        _ => return Ok(Json(page(&ai).await?)),
    };
    let mut ids: Vec<Uuid> = order.iter().map(|(pid, _)| *pid).collect();
    ids.swap(i, j);
    sqlx::query(
        "UPDATE ai_providers p SET position = o.n
         FROM unnest($1::uuid[]) WITH ORDINALITY AS o(id, n) WHERE p.id = o.id",
    )
    .bind(&ids)
    .execute(&mut *tx)
    .await?;
    record(
        &mut tx,
        &user,
        &client,
        "admin.ai.provider.move",
        json!({ "name": order[i].1, "position": { "from": i + 1, "to": j + 1 } }),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(page(&ai).await?))
}

/// Thêm key cho nhà cung cấp (không giới hạn số key, tối đa 50 cho an toàn).
#[utoipa::path(post, path = "/api/admin/ai/providers/{provider_id}/keys", tag = "admin", request_body = AiKeyInput,
    params(("provider_id" = Uuid, Path)),
    responses((status = 200, body = AiProvidersPage), (status = 400, body = ErrorBody),
              (status = 403, description = "`reauth_required`", body = ErrorBody), (status = 404, body = ErrorBody),
              (status = 409, description = "`too_many`", body = ErrorBody),
              (status = 503, description = "`encryption_unavailable`", body = ErrorBody)))]
pub async fn add_key(
    State(ai): State<Ai>,
    user: CurrentUser,
    client: ClientInfo,
    path: Result<Path<Uuid>, PathRejection>,
    Json(input): Json<AiKeyInput>,
) -> ApiResult<Json<AiProvidersPage>> {
    let id = ids(path)?;
    user.require_recent_auth()?;
    let label = validate_label(&input.label, "Tên key")?;
    let key = validate_key(input.api_key.expose())?;
    let cipher = ai.cipher().ok_or_else(encryption_unavailable)?;
    let sealed = cipher.encrypt(KEY_PURPOSE, key);
    let mut tx = ai.db().begin().await?;
    let (name, _) = provider_name(&mut tx, id).await?;
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM ai_provider_keys WHERE provider_id = $1")
            .bind(id)
            .fetch_one(&mut *tx)
            .await?;
    if count >= MAX_KEYS {
        return Err(ApiError::conflict(
            "too_many",
            format!("Tối đa {MAX_KEYS} key cho 1 nhà cung cấp."),
        ));
    }
    sqlx::query(
        "INSERT INTO ai_provider_keys (provider_id, label, key_enc, key_hint, created_by) VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(id)
    .bind(&label)
    .bind(sealed)
    .bind(hint(key))
    .bind(user.user_id)
    .execute(&mut *tx)
    .await?;
    record(
        &mut tx,
        &user,
        &client,
        "admin.ai.key.add",
        json!({ "provider": name, "key": label }),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(page(&ai).await?))
}

async fn key_row(
    conn: &mut PgConnection,
    provider_id: Uuid,
    key_id: Uuid,
) -> ApiResult<(String, String, bool)> {
    let row: Option<(String, String, bool)> = sqlx::query_as(
        "SELECT p.name, k.label, k.enabled FROM ai_provider_keys k JOIN ai_providers p ON p.id = k.provider_id
         WHERE k.id = $2 AND k.provider_id = $1 FOR UPDATE OF k",
    )
    .bind(provider_id)
    .bind(key_id)
    .fetch_optional(&mut *conn)
    .await?;
    row.ok_or_else(ApiError::not_found)
}

/// Đổi tên / bật / tắt key.
#[utoipa::path(patch, path = "/api/admin/ai/providers/{provider_id}/keys/{key_id}", tag = "admin",
    request_body = AiKeyPatch, params(("provider_id" = Uuid, Path), ("key_id" = Uuid, Path)),
    responses((status = 200, body = AiProvidersPage), (status = 400, body = ErrorBody),
              (status = 403, description = "`reauth_required`", body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn update_key(
    State(ai): State<Ai>,
    user: CurrentUser,
    client: ClientInfo,
    path: Result<Path<(Uuid, Uuid)>, PathRejection>,
    Json(input): Json<AiKeyPatch>,
) -> ApiResult<Json<AiProvidersPage>> {
    let (provider_id, key_id) = ids(path)?;
    user.require_recent_auth()?;
    let label = input
        .label
        .as_deref()
        .map(|l| validate_label(l, "Tên key"))
        .transpose()?;
    let mut tx = ai.db().begin().await?;
    let (provider, b_label, b_enabled) = key_row(&mut tx, provider_id, key_id).await?;
    let label = label.unwrap_or_else(|| b_label.clone());
    let enabled = input.enabled.unwrap_or(b_enabled);
    sqlx::query("UPDATE ai_provider_keys SET label = $2, enabled = $3 WHERE id = $1")
        .bind(key_id)
        .bind(&label)
        .bind(enabled)
        .execute(&mut *tx)
        .await?;
    let mut changes = Map::new();
    changes.insert("provider".into(), json!(provider));
    changes.insert("key".into(), json!(b_label));
    if label != b_label {
        changes.insert("name".into(), json!({ "from": b_label, "to": label }));
    }
    if enabled != b_enabled {
        changes.insert(
            "enabled".into(),
            json!({ "from": b_enabled, "to": enabled }),
        );
    }
    if changes.len() > 2 {
        record(
            &mut tx,
            &user,
            &client,
            "admin.ai.key.update",
            Value::Object(changes),
        )
        .await?;
    }
    tx.commit().await?;
    Ok(Json(page(&ai).await?))
}

/// Xoá key (bản mã bị xoá khỏi DB; số liệu lượng dùng giữ lại).
#[utoipa::path(delete, path = "/api/admin/ai/providers/{provider_id}/keys/{key_id}", tag = "admin",
    params(("provider_id" = Uuid, Path), ("key_id" = Uuid, Path)),
    responses((status = 200, body = AiProvidersPage),
              (status = 403, description = "`reauth_required`", body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn delete_key(
    State(ai): State<Ai>,
    user: CurrentUser,
    client: ClientInfo,
    path: Result<Path<(Uuid, Uuid)>, PathRejection>,
) -> ApiResult<Json<AiProvidersPage>> {
    let (provider_id, key_id) = ids(path)?;
    user.require_recent_auth()?;
    let mut tx = ai.db().begin().await?;
    let (provider, label, _) = key_row(&mut tx, provider_id, key_id).await?;
    sqlx::query("DELETE FROM ai_provider_keys WHERE id = $1")
        .bind(key_id)
        .execute(&mut *tx)
        .await?;
    record(
        &mut tx,
        &user,
        &client,
        "admin.ai.key.delete",
        json!({ "provider": provider, "key": label }),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(page(&ai).await?))
}

async fn test_target(
    ai: &Ai,
    db: &PgPool,
    provider_id: Uuid,
    key_id: Option<Uuid>,
) -> ApiResult<Result<std::sync::Arc<dyn crate::LlmClient>, String>> {
    let row: Option<(String, String, String)> =
        sqlx::query_as("SELECT kind, base_url, model FROM ai_providers WHERE id = $1")
            .bind(provider_id)
            .fetch_optional(db)
            .await?;
    let (kind, base_url, model) = row.ok_or_else(ApiError::not_found)?;
    let kind = Provider::parse(&kind);
    let sealed: Option<String> = match key_id {
        Some(k) => Some(
            sqlx::query_scalar(
                "SELECT key_enc FROM ai_provider_keys WHERE id = $2 AND provider_id = $1",
            )
            .bind(provider_id)
            .bind(k)
            .fetch_optional(db)
            .await?
            .ok_or_else(ApiError::not_found)?,
        ),
        None if kind.keyless_ok(&base_url) => None,
        None => {
            let first: Option<String> = sqlx::query_scalar(
                "SELECT key_enc FROM ai_provider_keys WHERE provider_id = $1 AND enabled ORDER BY created_at LIMIT 1",
            )
            .bind(provider_id)
            .fetch_optional(db)
            .await?;
            match first {
                Some(s) => Some(s),
                None => return Ok(Err("Chưa có key nào đang bật.".into())),
            }
        }
    };
    let key = match sealed.as_deref().map(|s| ai.decrypt(s)).transpose() {
        Ok(k) => k,
        Err(u) => return Ok(Err(u.message().into())),
    };
    Ok(Ok(ai.client(kind, &base_url, &model, key)))
}

/// Thử kết nối 1 nhà cung cấp (với 1 key cụ thể hoặc key đang bật đầu tiên), kể cả khi đang tắt.
/// Không tính vào lượng dùng.
#[utoipa::path(post, path = "/api/admin/ai/providers/{provider_id}/test", tag = "admin", request_body = AiTestInput,
    params(("provider_id" = Uuid, Path)),
    responses((status = 200, body = AiTestResult), (status = 404, body = ErrorBody), (status = 429, body = ErrorBody)))]
pub async fn test_provider(
    State(ai): State<Ai>,
    user: CurrentUser,
    path: Result<Path<Uuid>, PathRejection>,
    Json(input): Json<AiTestInput>,
) -> ApiResult<Json<AiTestResult>> {
    let provider_id = ids(path)?;
    ratelimit::hit(
        ai.db(),
        &format!("ai_test:{}", user.user_id),
        TEST_PER_ADMIN,
    )
    .await?;
    match test_target(&ai, ai.db(), provider_id, input.key_id).await? {
        Ok(client) => Ok(Json(ping(client.as_ref()).await)),
        Err(msg) => Ok(Json(AiTestResult {
            ok: false,
            latency_ms: 0,
            reply: None,
            error: Some(msg),
        })),
    }
}
