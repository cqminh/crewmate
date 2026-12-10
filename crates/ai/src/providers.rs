//! Nhà cung cấp AI (Ollama, OpenAI, Claude, Gemini, tương thích OpenAI) và key của từng nhà cung cấp.
//!
//! Dùng chung cho 2 phạm vi ([`Scope`]): **hệ thống** (admin cấu hình, route `/admin/ai/providers…`) và
//! **doanh nghiệp** (key AI riêng / BYOK, chủ doanh nghiệp cấu hình, route `/chains/{id}/ai/providers…`,
//! xem `chain_ai.rs`). Cùng bảng `ai_providers` (`chain_id` NULL = hệ thống) + `ai_provider_keys`.
//!
//! - Mỗi nhà cung cấp nhiều key; key chỉ hiện 4 ký tự cuối, không bao giờ trả về web.
//! - Thứ tự nhà cung cấp = thứ tự dùng (đầu = chính, sau = dự phòng khi lỗi).
//! - Mọi thay đổi cần xác nhận lại mật khẩu và ghi nhật ký (`admin.ai.*` / `chain.ai.*`, không ghi key).
//! - Doanh nghiệp: chỉ "Tương thích OpenAI" được đổi địa chỉ API (chống SSRF), loại khác dùng địa chỉ chính thức.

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
    ids::{ChainId, UserId},
    ratelimit::{self, Limit},
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sqlx::PgConnection;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    Ai, KEY_PURPOSE, Provider,
    handlers::{AiTestResult, hint, ping, validate_base_url, validate_key, validate_model},
    this_month,
};

/// Thử kết nối: tối đa 10 lần / phút / admin (hệ thống) hoặc / doanh nghiệp.
const TEST_LIMIT: Limit = Limit::new(10, 60);
const MAX_PROVIDERS: i64 = 20;
const MAX_KEYS: i64 = 50;

/// Nhà cung cấp của hệ thống hay của 1 doanh nghiệp.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Scope {
    System,
    Chain(ChainId),
}

impl Scope {
    /// Giá trị cột `chain_id` (dùng với `IS NOT DISTINCT FROM`).
    pub(crate) fn chain(self) -> Option<ChainId> {
        match self {
            Self::System => None,
            Self::Chain(c) => Some(c),
        }
    }
}

/// Ai đang sửa (để ghi nhật ký đúng loại).
pub(crate) struct Who {
    pub scope: Scope,
    pub actor: Actor,
    pub ip: String,
}

impl Who {
    pub(crate) fn admin(user: &CurrentUser, client: &ClientInfo) -> Self {
        Self {
            scope: Scope::System,
            actor: Actor::Admin(user.user_id),
            ip: client.ip_string(),
        }
    }

    fn event(&self, act: Act) -> Event {
        let e = Event::new(self.actor, act.name(self.scope)).ip(self.ip.clone());
        match self.scope {
            Scope::System => e,
            Scope::Chain(c) => e.chain(c),
        }
    }
}

#[derive(Clone, Copy)]
enum Act {
    ProviderCreate,
    ProviderUpdate,
    ProviderDelete,
    ProviderMove,
    KeyAdd,
    KeyUpdate,
    KeyDelete,
}

impl Act {
    fn name(self, scope: Scope) -> &'static str {
        let system = scope == Scope::System;
        match self {
            Self::ProviderCreate if system => "admin.ai.provider.create",
            Self::ProviderCreate => "chain.ai.provider.create",
            Self::ProviderUpdate if system => "admin.ai.provider.update",
            Self::ProviderUpdate => "chain.ai.provider.update",
            Self::ProviderDelete if system => "admin.ai.provider.delete",
            Self::ProviderDelete => "chain.ai.provider.delete",
            Self::ProviderMove if system => "admin.ai.provider.move",
            Self::ProviderMove => "chain.ai.provider.move",
            Self::KeyAdd if system => "admin.ai.key.add",
            Self::KeyAdd => "chain.ai.key.add",
            Self::KeyUpdate if system => "admin.ai.key.update",
            Self::KeyUpdate => "chain.ai.key.update",
            Self::KeyDelete if system => "admin.ai.key.delete",
            Self::KeyDelete => "chain.ai.key.delete",
        }
    }
}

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
    /// `true` (key riêng của doanh nghiệp): chỉ "Tương thích OpenAI" được đổi địa chỉ API, loại khác dùng địa
    /// chỉ chính thức.
    pub fixed_base_url: bool,
}

#[derive(Deserialize, ToSchema)]
pub struct AiProviderInput {
    pub kind: Provider,
    pub name: String,
    /// Doanh nghiệp: bỏ qua với loại khác "Tương thích OpenAI".
    #[serde(default)]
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
    #[serde(default)]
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

/// `…/providers/{provider_id}` (các trường khác của đường dẫn, vd `chain_id`, bỏ qua).
#[derive(Deserialize)]
pub(crate) struct ProviderPath {
    provider_id: Uuid,
}

/// `…/providers/{provider_id}/keys/{key_id}`.
#[derive(Deserialize)]
pub(crate) struct KeyPath {
    provider_id: Uuid,
    key_id: Uuid,
}

pub(crate) type PPath = Result<Path<ProviderPath>, PathRejection>;
pub(crate) type KPath = Result<Path<KeyPath>, PathRejection>;

pub(crate) fn provider_id(p: PPath) -> ApiResult<Uuid> {
    p.map(|Path(p)| p.provider_id)
        .map_err(|_| ApiError::not_found())
}

pub(crate) fn key_ids(p: KPath) -> ApiResult<(Uuid, Uuid)> {
    p.map(|Path(p)| (p.provider_id, p.key_id))
        .map_err(|_| ApiError::not_found())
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

fn encryption_unavailable() -> ApiError {
    ApiError::new(
        StatusCode::SERVICE_UNAVAILABLE,
        "encryption_unavailable",
        "Máy chủ chưa có khoá mã hoá (TOKEN_ENCRYPTION_KEYS) nên chưa lưu được key.",
    )
}

pub(crate) async fn page(ai: &Ai, scope: Scope) -> ApiResult<AiProvidersPage> {
    let db = ai.db();
    let rows: Vec<ProviderRow> = sqlx::query_as(concat!(
        "SELECT p.id, p.kind, p.name, p.base_url, p.model, p.enabled,
             coalesce(sum(u.calls), 0)::bigint AS calls,
             coalesce(sum(u.tokens_in + u.tokens_out), 0)::bigint AS tokens
         FROM ai_providers p
         LEFT JOIN ai_provider_usage u ON u.provider_id = p.id AND u.month = ",
        this_month!(),
        " WHERE p.chain_id IS NOT DISTINCT FROM $1
         GROUP BY p.id ORDER BY p.position, p.created_at"
    ))
    .bind(scope.chain())
    .fetch_all(db)
    .await?;
    let mut keys: Vec<AiKeyView> = sqlx::query_as(concat!(
        "SELECT k.id, k.provider_id, k.label, k.key_hint, k.enabled, k.last_used_at, k.last_error, k.last_error_at,
             k.created_at, coalesce(u.calls, 0) AS calls_this_month, coalesce(u.errors, 0) AS errors_this_month,
             coalesce(u.tokens_in + u.tokens_out, 0) AS tokens_this_month
         FROM ai_provider_keys k
         JOIN ai_providers p ON p.id = k.provider_id
         LEFT JOIN ai_provider_usage u ON u.provider_id = k.provider_id AND u.key_id = k.id AND u.month = ",
        this_month!(),
        " WHERE p.chain_id IS NOT DISTINCT FROM $1 ORDER BY k.created_at"
    ))
    .bind(scope.chain())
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
        fixed_base_url: scope != Scope::System,
    })
}

async fn record(conn: &mut PgConnection, who: &Who, act: Act, changes: Value) -> ApiResult<()> {
    audit::record(&mut *conn, who.event(act).changes(changes)).await?;
    Ok(())
}

/// Nhà cung cấp thuộc phạm vi (khoá dòng để sửa); không có / phạm vi khác → 404.
async fn provider_row(
    conn: &mut PgConnection,
    scope: Scope,
    id: Uuid,
) -> ApiResult<(String, Provider, String, String, bool)> {
    let row: Option<(String, String, String, String, bool)> = sqlx::query_as(
        "SELECT name, kind, base_url, model, enabled FROM ai_providers
         WHERE id = $1 AND chain_id IS NOT DISTINCT FROM $2 FOR UPDATE",
    )
    .bind(id)
    .bind(scope.chain())
    .fetch_optional(&mut *conn)
    .await?;
    row.map(|(n, k, u, m, e)| (n, Provider::parse(&k), u, m, e))
        .ok_or_else(ApiError::not_found)
}

/// Địa chỉ API hợp lệ cho phạm vi: hệ thống → kiểm định dạng; doanh nghiệp → địa chỉ chính thức, riêng
/// "Tương thích OpenAI" kiểm thêm chống SSRF.
async fn base_url_for(ai: &Ai, scope: Scope, kind: Provider, raw: &str) -> ApiResult<String> {
    match scope {
        Scope::System => validate_base_url(raw, ai.production()),
        Scope::Chain(_) => crate::chain_ai::resolve_base_url(ai, kind, Some(raw)).await,
    }
}

pub(crate) async fn create_provider(
    ai: &Ai,
    who: &Who,
    input: AiProviderInput,
) -> ApiResult<AiProvidersPage> {
    let name = validate_label(&input.name, "Tên")?;
    let base_url = base_url_for(ai, who.scope, input.kind, &input.base_url).await?;
    let model = validate_model(&input.model)?;
    let mut tx = ai.db().begin().await?;
    sqlx::query("LOCK TABLE ai_providers IN SHARE ROW EXCLUSIVE MODE")
        .execute(&mut *tx)
        .await?;
    let (count, next): (i64, i32) = sqlx::query_as(
        "SELECT count(*), coalesce(max(position), 0) + 1 FROM ai_providers WHERE chain_id IS NOT DISTINCT FROM $1",
    )
    .bind(who.scope.chain())
    .fetch_one(&mut *tx)
    .await?;
    if count >= MAX_PROVIDERS {
        return Err(ApiError::conflict(
            "too_many",
            format!("Tối đa {MAX_PROVIDERS} nhà cung cấp."),
        ));
    }
    sqlx::query(
        "INSERT INTO ai_providers (chain_id, kind, name, base_url, model, enabled, position)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(who.scope.chain())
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
        who,
        Act::ProviderCreate,
        json!({ "name": name, "kind": input.kind.as_str(), "base_url": base_url, "model": model }),
    )
    .await?;
    tx.commit().await?;
    page(ai, who.scope).await
}

pub(crate) async fn update_provider(
    ai: &Ai,
    who: &Who,
    id: Uuid,
    input: AiProviderUpdate,
) -> ApiResult<AiProvidersPage> {
    let name = validate_label(&input.name, "Tên")?;
    let model = validate_model(&input.model)?;
    let mut tx = ai.db().begin().await?;
    let (b_name, kind, b_url, b_model, b_enabled) = provider_row(&mut tx, who.scope, id).await?;
    let base_url = base_url_for(ai, who.scope, kind, &input.base_url).await?;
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
        record(&mut tx, who, Act::ProviderUpdate, Value::Object(changes)).await?;
    }
    tx.commit().await?;
    page(ai, who.scope).await
}

pub(crate) async fn delete_provider(ai: &Ai, who: &Who, id: Uuid) -> ApiResult<AiProvidersPage> {
    let mut tx = ai.db().begin().await?;
    let (name, kind, ..) = provider_row(&mut tx, who.scope, id).await?;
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
        who,
        Act::ProviderDelete,
        json!({ "name": name, "kind": kind.as_str(), "keys": keys }),
    )
    .await?;
    tx.commit().await?;
    page(ai, who.scope).await
}

pub(crate) async fn move_provider(
    ai: &Ai,
    who: &Who,
    id: Uuid,
    direction: MoveDirection,
) -> ApiResult<AiProvidersPage> {
    let mut tx = ai.db().begin().await?;
    sqlx::query("LOCK TABLE ai_providers IN SHARE ROW EXCLUSIVE MODE")
        .execute(&mut *tx)
        .await?;
    let order: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT id, name FROM ai_providers WHERE chain_id IS NOT DISTINCT FROM $1 ORDER BY position, created_at",
    )
    .bind(who.scope.chain())
    .fetch_all(&mut *tx)
    .await?;
    let Some(i) = order.iter().position(|(pid, _)| *pid == id) else {
        return Err(ApiError::not_found());
    };
    let j = match direction {
        MoveDirection::Up if i > 0 => i - 1,
        MoveDirection::Down if i + 1 < order.len() => i + 1,
        _ => return page(ai, who.scope).await,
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
        who,
        Act::ProviderMove,
        json!({ "name": order[i].1, "position": { "from": i + 1, "to": j + 1 } }),
    )
    .await?;
    tx.commit().await?;
    page(ai, who.scope).await
}

pub(crate) async fn add_key(
    ai: &Ai,
    who: &Who,
    id: Uuid,
    input: AiKeyInput,
    created_by: UserId,
) -> ApiResult<AiProvidersPage> {
    let label = validate_label(&input.label, "Tên key")?;
    let key = validate_key(input.api_key.expose())?;
    let cipher = ai.cipher().ok_or_else(encryption_unavailable)?;
    let sealed = cipher.encrypt(KEY_PURPOSE, key);
    let mut tx = ai.db().begin().await?;
    let (name, ..) = provider_row(&mut tx, who.scope, id).await?;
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
    .bind(created_by)
    .execute(&mut *tx)
    .await?;
    record(
        &mut tx,
        who,
        Act::KeyAdd,
        json!({ "provider": name, "key": label }),
    )
    .await?;
    tx.commit().await?;
    page(ai, who.scope).await
}

async fn key_row(
    conn: &mut PgConnection,
    scope: Scope,
    provider_id: Uuid,
    key_id: Uuid,
) -> ApiResult<(String, String, bool)> {
    let row: Option<(String, String, bool)> = sqlx::query_as(
        "SELECT p.name, k.label, k.enabled FROM ai_provider_keys k JOIN ai_providers p ON p.id = k.provider_id
         WHERE k.id = $2 AND k.provider_id = $1 AND p.chain_id IS NOT DISTINCT FROM $3 FOR UPDATE OF k",
    )
    .bind(provider_id)
    .bind(key_id)
    .bind(scope.chain())
    .fetch_optional(&mut *conn)
    .await?;
    row.ok_or_else(ApiError::not_found)
}

pub(crate) async fn update_key(
    ai: &Ai,
    who: &Who,
    (provider_id, key_id): (Uuid, Uuid),
    input: AiKeyPatch,
) -> ApiResult<AiProvidersPage> {
    let label = input
        .label
        .as_deref()
        .map(|l| validate_label(l, "Tên key"))
        .transpose()?;
    let mut tx = ai.db().begin().await?;
    let (provider, b_label, b_enabled) = key_row(&mut tx, who.scope, provider_id, key_id).await?;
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
        record(&mut tx, who, Act::KeyUpdate, Value::Object(changes)).await?;
    }
    tx.commit().await?;
    page(ai, who.scope).await
}

pub(crate) async fn delete_key(
    ai: &Ai,
    who: &Who,
    (provider_id, key_id): (Uuid, Uuid),
) -> ApiResult<AiProvidersPage> {
    let mut tx = ai.db().begin().await?;
    let (provider, label, _) = key_row(&mut tx, who.scope, provider_id, key_id).await?;
    sqlx::query("DELETE FROM ai_provider_keys WHERE id = $1")
        .bind(key_id)
        .execute(&mut *tx)
        .await?;
    record(
        &mut tx,
        who,
        Act::KeyDelete,
        json!({ "provider": provider, "key": label }),
    )
    .await?;
    tx.commit().await?;
    page(ai, who.scope).await
}

/// Thử kết nối 1 nhà cung cấp (với 1 key cụ thể hoặc key đang bật đầu tiên), kể cả khi đang tắt.
/// Không tính vào lượng dùng. `limit_key` = khoá giới hạn tần suất (theo admin / doanh nghiệp).
pub(crate) async fn test_provider(
    ai: &Ai,
    scope: Scope,
    limit_key: &str,
    provider_id: Uuid,
    key_id: Option<Uuid>,
) -> ApiResult<AiTestResult> {
    ratelimit::hit(ai.db(), limit_key, TEST_LIMIT).await?;
    let db = ai.db();
    let row: Option<(String, String, String)> = sqlx::query_as(
        "SELECT kind, base_url, model FROM ai_providers WHERE id = $1 AND chain_id IS NOT DISTINCT FROM $2",
    )
    .bind(provider_id)
    .bind(scope.chain())
    .fetch_optional(db)
    .await?;
    let (kind, base_url, model) = row.ok_or_else(ApiError::not_found)?;
    let kind = Provider::parse(&kind);
    let fail = |msg: String| AiTestResult {
        ok: false,
        latency_ms: 0,
        reply: None,
        error: Some(msg),
    };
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
                None => return Ok(fail("Chưa có key nào đang bật.".into())),
            }
        }
    };
    let key = match sealed.as_deref().map(|s| ai.decrypt(s)).transpose() {
        Ok(k) => k,
        Err(u) => return Ok(fail(u.message().into())),
    };
    let client = ai.client(kind, &base_url, &model, key);
    Ok(ping(client.as_ref()).await)
}

// ---------- Route admin (phạm vi hệ thống) ----------

/// Danh sách nhà cung cấp + key (admin).
#[utoipa::path(get, path = "/api/admin/ai/providers", tag = "admin",
    responses((status = 200, body = AiProvidersPage), (status = 404, body = ErrorBody)))]
pub async fn list_providers(State(ai): State<Ai>) -> ApiResult<Json<AiProvidersPage>> {
    Ok(Json(page(&ai, Scope::System).await?))
}

/// Thêm nhà cung cấp (vào cuối thứ tự dùng).
#[utoipa::path(post, path = "/api/admin/ai/providers", tag = "admin", request_body = AiProviderInput,
    responses((status = 200, body = AiProvidersPage), (status = 400, body = ErrorBody),
              (status = 403, description = "`reauth_required`", body = ErrorBody), (status = 404, body = ErrorBody),
              (status = 409, description = "`too_many`", body = ErrorBody)))]
pub async fn admin_create_provider(
    State(ai): State<Ai>,
    user: CurrentUser,
    client: ClientInfo,
    Json(input): Json<AiProviderInput>,
) -> ApiResult<Json<AiProvidersPage>> {
    user.require_recent_auth()?;
    Ok(Json(
        create_provider(&ai, &Who::admin(&user, &client), input).await?,
    ))
}

/// Sửa nhà cung cấp.
#[utoipa::path(put, path = "/api/admin/ai/providers/{provider_id}", tag = "admin", request_body = AiProviderUpdate,
    params(("provider_id" = Uuid, Path)),
    responses((status = 200, body = AiProvidersPage), (status = 400, body = ErrorBody),
              (status = 403, description = "`reauth_required`", body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn admin_update_provider(
    State(ai): State<Ai>,
    user: CurrentUser,
    client: ClientInfo,
    path: PPath,
    Json(input): Json<AiProviderUpdate>,
) -> ApiResult<Json<AiProvidersPage>> {
    let id = provider_id(path)?;
    user.require_recent_auth()?;
    Ok(Json(
        update_provider(&ai, &Who::admin(&user, &client), id, input).await?,
    ))
}

/// Xoá nhà cung cấp cùng mọi key của nó (số liệu lượng dùng giữ lại).
#[utoipa::path(delete, path = "/api/admin/ai/providers/{provider_id}", tag = "admin",
    params(("provider_id" = Uuid, Path)),
    responses((status = 200, body = AiProvidersPage),
              (status = 403, description = "`reauth_required`", body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn admin_delete_provider(
    State(ai): State<Ai>,
    user: CurrentUser,
    client: ClientInfo,
    path: PPath,
) -> ApiResult<Json<AiProvidersPage>> {
    let id = provider_id(path)?;
    user.require_recent_auth()?;
    Ok(Json(
        delete_provider(&ai, &Who::admin(&user, &client), id).await?,
    ))
}

/// Đổi thứ tự dùng (lên = được dùng trước).
#[utoipa::path(post, path = "/api/admin/ai/providers/{provider_id}/move", tag = "admin", request_body = AiProviderMove,
    params(("provider_id" = Uuid, Path)),
    responses((status = 200, body = AiProvidersPage),
              (status = 403, description = "`reauth_required`", body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn admin_move_provider(
    State(ai): State<Ai>,
    user: CurrentUser,
    client: ClientInfo,
    path: PPath,
    Json(input): Json<AiProviderMove>,
) -> ApiResult<Json<AiProvidersPage>> {
    let id = provider_id(path)?;
    user.require_recent_auth()?;
    Ok(Json(
        move_provider(&ai, &Who::admin(&user, &client), id, input.direction).await?,
    ))
}

/// Thêm key cho nhà cung cấp (tối đa 50 cho an toàn).
#[utoipa::path(post, path = "/api/admin/ai/providers/{provider_id}/keys", tag = "admin", request_body = AiKeyInput,
    params(("provider_id" = Uuid, Path)),
    responses((status = 200, body = AiProvidersPage), (status = 400, body = ErrorBody),
              (status = 403, description = "`reauth_required`", body = ErrorBody), (status = 404, body = ErrorBody),
              (status = 409, description = "`too_many`", body = ErrorBody),
              (status = 503, description = "`encryption_unavailable`", body = ErrorBody)))]
pub async fn admin_add_key(
    State(ai): State<Ai>,
    user: CurrentUser,
    client: ClientInfo,
    path: PPath,
    Json(input): Json<AiKeyInput>,
) -> ApiResult<Json<AiProvidersPage>> {
    let id = provider_id(path)?;
    user.require_recent_auth()?;
    Ok(Json(
        add_key(&ai, &Who::admin(&user, &client), id, input, user.user_id).await?,
    ))
}

/// Đổi tên / bật / tắt key.
#[utoipa::path(patch, path = "/api/admin/ai/providers/{provider_id}/keys/{key_id}", tag = "admin",
    request_body = AiKeyPatch, params(("provider_id" = Uuid, Path), ("key_id" = Uuid, Path)),
    responses((status = 200, body = AiProvidersPage), (status = 400, body = ErrorBody),
              (status = 403, description = "`reauth_required`", body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn admin_update_key(
    State(ai): State<Ai>,
    user: CurrentUser,
    client: ClientInfo,
    path: KPath,
    Json(input): Json<AiKeyPatch>,
) -> ApiResult<Json<AiProvidersPage>> {
    let ids = key_ids(path)?;
    user.require_recent_auth()?;
    Ok(Json(
        update_key(&ai, &Who::admin(&user, &client), ids, input).await?,
    ))
}

/// Xoá key (bản mã bị xoá khỏi DB; số liệu lượng dùng giữ lại).
#[utoipa::path(delete, path = "/api/admin/ai/providers/{provider_id}/keys/{key_id}", tag = "admin",
    params(("provider_id" = Uuid, Path), ("key_id" = Uuid, Path)),
    responses((status = 200, body = AiProvidersPage),
              (status = 403, description = "`reauth_required`", body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn admin_delete_key(
    State(ai): State<Ai>,
    user: CurrentUser,
    client: ClientInfo,
    path: KPath,
) -> ApiResult<Json<AiProvidersPage>> {
    let ids = key_ids(path)?;
    user.require_recent_auth()?;
    Ok(Json(
        delete_key(&ai, &Who::admin(&user, &client), ids).await?,
    ))
}

/// Thử kết nối 1 nhà cung cấp. Không tính vào lượng dùng.
#[utoipa::path(post, path = "/api/admin/ai/providers/{provider_id}/test", tag = "admin", request_body = AiTestInput,
    params(("provider_id" = Uuid, Path)),
    responses((status = 200, body = AiTestResult), (status = 404, body = ErrorBody), (status = 429, body = ErrorBody)))]
pub async fn admin_test_provider(
    State(ai): State<Ai>,
    user: CurrentUser,
    path: PPath,
    Json(input): Json<AiTestInput>,
) -> ApiResult<Json<AiTestResult>> {
    let id = provider_id(path)?;
    Ok(Json(
        test_provider(
            &ai,
            Scope::System,
            &format!("ai_test:{}", user.user_id),
            id,
            input.key_id,
        )
        .await?,
    ))
}
