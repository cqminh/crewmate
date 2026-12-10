//! AI của hệ thống: admin cấu hình nhiều nhà cung cấp (Ollama, OpenAI, Claude, Gemini, tương thích OpenAI),
//! mỗi nhà cung cấp nhiều key; prompt nền, công tắc tổng, hạn mức tháng. Cửa duy nhất để lấy LLM
//! ([`Ai::acquire`]) và đếm lượng dùng. Đặc tả: `docs/09-core.md` mục 8.
//!
//! - Key mã hoá AES-256-GCM (`kernel::cipher`), không bao giờ trả về web (chỉ 4 ký tự cuối).
//! - Thứ tự dùng: nhà cung cấp theo `position` (chính → dự phòng); trong 1 nhà cung cấp key xoay vòng (lâu chưa
//!   dùng nhất trước). Lỗi tạm / sai key → [`Llm::chat`] thử key / nhà cung cấp kế tiếp.
//! - Lấy LLM chỉ qua [`Ai::acquire`]: công tắc tổng tắt / không có key / hết hạn mức → [`Unavailable`];
//!   agent khi đó không trả lời, việc chuyển cho người. Doanh nghiệp có nhà cung cấp riêng dùng được (BYOK,
//!   `ai_providers.chain_id`) thì chỉ dùng chúng, không theo công tắc tổng / hạn mức hệ thống (vẫn đếm,
//!   cột `ai_usage.byok`).
//! - Mọi lượt gọi qua [`Llm::chat`] tự cộng vào `ai_usage` (chuỗi × chi nhánh × agent × tháng giờ VN) và
//!   `ai_provider_usage` (nhà cung cấp × key × tháng).

mod chain_ai;
mod handlers;
pub mod llm;
mod providers;
mod report;

use std::sync::Arc;

use axum::{
    extract::FromRef,
    routing::{get, post, put},
};
use chrono::{DateTime, Utc};
use crewmate_identity::{Access, ApiRouter};
use crewmate_kernel::{
    ApiResult, Config, SecretString,
    cipher::Cipher,
    ids::{BranchId, ChainId, MemberId},
};
use serde::{Deserialize, Serialize};
use sqlx::{PgExecutor, PgPool, migrate::Migrator};
use utoipa::{OpenApi, ToSchema};
use uuid::Uuid;

pub use handlers::{
    AiSettingsInput, AiSettingsView, AiTestResult, ChainUsageReport, MonthUsage, UsageBreakdown,
    UsageTotals,
};
pub use llm::{
    ChatRequest, ChatResponse, FakeLlm, LlmClient, LlmError, Message, TokenUsage, ToolCall,
    ToolSpec,
};
pub use providers::{
    AiKeyInput, AiKeyPatch, AiKeyView, AiProviderInput, AiProviderKind, AiProviderMove,
    AiProviderUpdate, AiProviderView, AiProvidersPage, AiTestInput, MoveDirection,
};
pub use report::{AdminUsageReport, ChainUsageRow, KeyUsageRow};

pub static MIGRATOR: Migrator = sqlx::migrate!("./migrations");

/// Mục đích (AAD) khi mã hoá key LLM: bản mã chép sang chỗ khác không giải mã được.
/// Giữ tên cũ (từ khi key nằm ở `ai_settings`) để key đã lưu vẫn đọc được.
const KEY_PURPOSE: &str = "ai_settings.api_key";

/// Tháng hiện tại theo giờ Việt Nam (ngày 1 của tháng).
macro_rules! this_month {
    () => {
        "date_trunc('month', now() AT TIME ZONE 'Asia/Ho_Chi_Minh')::date"
    };
}
pub(crate) use this_month;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Provider {
    /// Ollama Cloud (https://ollama.com) hoặc Ollama tự host.
    Ollama,
    /// OpenAI (Chat Completions).
    Openai,
    /// Anthropic — Claude (Messages API).
    Anthropic,
    /// Google Gemini (cổng tương thích OpenAI).
    Gemini,
    /// Bên khác nói chuẩn Chat Completions: DeepSeek, OpenRouter, Groq, vLLM…
    OpenaiCompatible,
}

/// Kiểu API mà client nói.
enum Wire {
    Ollama,
    OpenAi,
    Anthropic,
}

impl Provider {
    pub const ALL: [Provider; 5] = [
        Self::Ollama,
        Self::Openai,
        Self::Anthropic,
        Self::Gemini,
        Self::OpenaiCompatible,
    ];

    /// DB chỉ cho giá trị đã biết (CHECK).
    pub(crate) fn parse(s: &str) -> Self {
        match s {
            "openai" => Self::Openai,
            "anthropic" => Self::Anthropic,
            "gemini" => Self::Gemini,
            "openai_compatible" => Self::OpenaiCompatible,
            _ => Self::Ollama,
        }
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Ollama => "ollama",
            Self::Openai => "openai",
            Self::Anthropic => "anthropic",
            Self::Gemini => "gemini",
            Self::OpenaiCompatible => "openai_compatible",
        }
    }

    fn wire(self) -> Wire {
        match self {
            Self::Ollama => Wire::Ollama,
            Self::Anthropic => Wire::Anthropic,
            Self::Openai | Self::Gemini | Self::OpenaiCompatible => Wire::OpenAi,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Ollama => "Ollama",
            Self::Openai => "OpenAI",
            Self::Anthropic => "Anthropic (Claude)",
            Self::Gemini => "Google Gemini",
            Self::OpenaiCompatible => "Tương thích OpenAI",
        }
    }

    pub fn default_base_url(self) -> &'static str {
        match self {
            Self::Ollama => llm::OLLAMA_CLOUD_URL,
            Self::Openai => "https://api.openai.com/v1",
            Self::Anthropic => "https://api.anthropic.com",
            Self::Gemini => "https://generativelanguage.googleapis.com/v1beta/openai",
            Self::OpenaiCompatible => "",
        }
    }

    pub fn default_model(self) -> &'static str {
        match self {
            Self::Ollama => "glm-5.3-flash",
            Self::Anthropic => "claude-opus-5-5",
            _ => "",
        }
    }

    /// Chạy được mà không có key: chỉ Ollama tự host (không phải Ollama Cloud).
    pub fn keyless_ok(self, base_url: &str) -> bool {
        self == Self::Ollama && base_url != llm::OLLAMA_CLOUD_URL
    }
}

/// Thông tin để dựng 1 client LLM.
pub struct ClientConfig {
    pub provider: Provider,
    pub base_url: String,
    pub model: String,
    pub api_key: Option<SecretString>,
}

/// Dựng client từ cấu hình. Test thay bằng hàm trả [`FakeLlm`].
pub type ClientFactory = Arc<dyn Fn(&ClientConfig) -> Arc<dyn LlmClient> + Send + Sync>;

fn default_factory() -> ClientFactory {
    Arc::new(|c: &ClientConfig| {
        let key = c.api_key.clone();
        match c.provider.wire() {
            Wire::Ollama => {
                Arc::new(llm::OllamaClient::new(&c.base_url, &c.model, key)) as Arc<dyn LlmClient>
            }
            Wire::OpenAi => Arc::new(llm::OpenAiClient::new(&c.base_url, &c.model, key)),
            Wire::Anthropic => Arc::new(llm::AnthropicClient::new(&c.base_url, &c.model, key)),
        }
    })
}

/// Dịch vụ AI, gắn vào state của server.
#[derive(Clone)]
pub struct Ai(Arc<Inner>);

struct Inner {
    db: PgPool,
    cipher: Option<Arc<Cipher>>,
    production: bool,
    factory: ClientFactory,
}

/// Lượt dùng được tính cho ai.
#[derive(Debug, Clone, Copy)]
pub struct UsageScope {
    pub chain_id: ChainId,
    pub branch_id: Option<BranchId>,
    /// Agent đang chạy (thành viên `kind=agent`).
    pub agent: Option<MemberId>,
    /// Chạy thử: vẫn đếm, ghi riêng (không tính vào hạn mức của agent).
    pub is_test: bool,
}

/// Vì sao không lấy được LLM.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unavailable {
    /// Admin tắt công tắc tổng.
    Disabled,
    /// Không có nhà cung cấp nào đang bật kèm key dùng được.
    NoKey,
    /// Có key nhưng không giải mã được (thiếu / sai `TOKEN_ENCRYPTION_KEYS`).
    KeyUnreadable,
    /// Hết hạn mức tháng của hệ thống.
    LimitReached,
}

impl Unavailable {
    pub fn message(self) -> &'static str {
        match self {
            Self::Disabled => "AI đang tạm tắt trên toàn hệ thống.",
            Self::NoKey => "AI chưa được cấu hình (chưa có nhà cung cấp nào đang bật kèm key).",
            Self::KeyUnreadable => {
                "Không đọc được key AI đã lưu. Báo quản trị viên kiểm tra khoá mã hoá."
            }
            Self::LimitReached => "Đã hết hạn mức AI của tháng này.",
        }
    }
}

#[derive(sqlx::FromRow)]
pub(crate) struct SettingsRow {
    pub base_prompt: String,
    pub enabled: bool,
    pub monthly_limit: Option<i64>,
    pub updated_at: DateTime<Utc>,
    pub updated_by_name: Option<String>,
}

pub(crate) async fn load_settings<'e>(db: impl PgExecutor<'e>) -> sqlx::Result<SettingsRow> {
    sqlx::query_as(
        "SELECT s.base_prompt, s.enabled, s.monthly_limit, s.updated_at, u.name AS updated_by_name
         FROM ai_settings s LEFT JOIN users u ON u.id = s.updated_by",
    )
    .fetch_one(db)
    .await
}

/// Tổng số lượt gọi LLM của cả hệ thống trong tháng này (giờ VN).
pub(crate) async fn calls_this_month<'e>(db: impl PgExecutor<'e>) -> sqlx::Result<i64> {
    sqlx::query_scalar(concat!(
        "SELECT coalesce(sum(calls), 0)::bigint FROM ai_usage WHERE NOT byok AND month = ",
        this_month!()
    ))
    .fetch_one(db)
    .await
}

/// 1 cặp nhà cung cấp × key (hoặc không key) để gọi.
#[derive(sqlx::FromRow)]
pub(crate) struct EndpointRow {
    pub provider_id: Uuid,
    pub kind: String,
    pub provider_name: String,
    pub base_url: String,
    pub model: String,
    pub key_id: Option<Uuid>,
    pub key_label: Option<String>,
    pub key_enc: Option<String>,
}

struct Endpoint {
    /// Nhà cung cấp riêng của doanh nghiệp (BYOK); `None` = của hệ thống.
    chain_id: Option<ChainId>,
    provider_id: Uuid,
    provider_name: String,
    key_id: Option<Uuid>,
    key_label: Option<String>,
    model: String,
    client: Arc<dyn LlmClient>,
}

/// Tối đa số chỗ thử cho 1 lượt gọi (đổi key / nhà cung cấp khi lỗi).
const MAX_ATTEMPTS: usize = 3;

impl Ai {
    pub fn new(db: PgPool, config: &Config) -> Self {
        Self(Arc::new(Inner {
            db,
            cipher: config.cipher.clone(),
            production: config.is_production(),
            factory: default_factory(),
        }))
    }

    /// Thay cách dựng client (test dùng [`FakeLlm`]).
    pub fn with_client_factory(&self, factory: ClientFactory) -> Self {
        Self(Arc::new(Inner {
            db: self.0.db.clone(),
            cipher: self.0.cipher.clone(),
            production: self.0.production,
            factory,
        }))
    }

    pub(crate) fn db(&self) -> &PgPool {
        &self.0.db
    }

    pub(crate) fn cipher(&self) -> Option<&Cipher> {
        self.0.cipher.as_deref()
    }

    pub(crate) fn production(&self) -> bool {
        self.0.production
    }

    /// Giải mã key đã lưu.
    pub(crate) fn decrypt(&self, sealed: &str) -> Result<SecretString, Unavailable> {
        let Some(cipher) = self.cipher() else {
            tracing::error!("có key AI đã lưu nhưng server thiếu TOKEN_ENCRYPTION_KEYS");
            return Err(Unavailable::KeyUnreadable);
        };
        cipher.decrypt(KEY_PURPOSE, sealed).map_err(|e| {
            tracing::error!(error = %e, "không giải mã được key AI");
            Unavailable::KeyUnreadable
        })
    }

    pub(crate) fn client(
        &self,
        provider: Provider,
        base_url: &str,
        model: &str,
        api_key: Option<SecretString>,
    ) -> Arc<dyn LlmClient> {
        (self.0.factory)(&ClientConfig {
            provider,
            base_url: base_url.to_owned(),
            model: model.to_owned(),
            api_key,
        })
    }

    /// Các chỗ gọi được của 1 phạm vi, theo thứ tự dùng: nhà cung cấp theo `position`, key lâu chưa dùng nhất
    /// trước.
    async fn endpoints(
        &self,
        chain_id: Option<ChainId>,
    ) -> ApiResult<Result<Vec<Endpoint>, Unavailable>> {
        let rows: Vec<EndpointRow> = sqlx::query_as(
            "SELECT p.id AS provider_id, p.kind, p.name AS provider_name, p.base_url, p.model,
                 k.id AS key_id, k.label AS key_label, k.key_enc
             FROM ai_providers p
             LEFT JOIN ai_provider_keys k ON k.provider_id = p.id AND k.enabled
             WHERE p.enabled AND p.chain_id IS NOT DISTINCT FROM $1
             ORDER BY p.position, p.created_at, k.last_used_at NULLS FIRST, k.created_at",
        )
        .bind(chain_id)
        .fetch_all(self.db())
        .await?;
        let mut out = Vec::new();
        let mut unreadable = false;
        for r in rows {
            let kind = Provider::parse(&r.kind);
            let key = match &r.key_enc {
                Some(sealed) => match self.decrypt(sealed) {
                    Ok(k) => Some(k),
                    Err(_) => {
                        unreadable = true;
                        continue;
                    }
                },
                None if kind.keyless_ok(&r.base_url) => None,
                None => continue,
            };
            out.push(Endpoint {
                chain_id,
                client: self.client(kind, &r.base_url, &r.model, key),
                provider_id: r.provider_id,
                provider_name: r.provider_name,
                key_id: r.key_id,
                key_label: r.key_label,
                model: r.model,
            });
        }
        Ok(match (out.is_empty(), unreadable) {
            (false, _) => Ok(out),
            (true, true) => Err(Unavailable::KeyUnreadable),
            (true, false) => Err(Unavailable::NoKey),
        })
    }

    /// Cửa duy nhất để lấy LLM. Không dùng được → `Ok(Err(lý do))`: agent không gọi LLM, việc chuyển người.
    /// Doanh nghiệp có nhà cung cấp riêng dùng được → chỉ dùng chúng (không theo công tắc tổng / hạn mức hệ
    /// thống, không rơi về AI hệ thống). Có key riêng nhưng không giải mã được → `KeyUnreadable`.
    pub async fn acquire(&self, scope: UsageScope) -> ApiResult<Result<Llm, Unavailable>> {
        let s = load_settings(self.db()).await?;
        match self.endpoints(Some(scope.chain_id)).await? {
            Ok(endpoints) => {
                return Ok(Ok(Llm {
                    endpoints,
                    base_prompt: s.base_prompt,
                    scope,
                    db: self.db().clone(),
                }));
            }
            Err(Unavailable::NoKey) => {}
            Err(u) => return Ok(Err(u)),
        }
        if !s.enabled {
            return Ok(Err(Unavailable::Disabled));
        }
        let endpoints = match self.endpoints(None).await? {
            Ok(e) => e,
            Err(u) => return Ok(Err(u)),
        };
        if let Some(limit) = s.monthly_limit
            && calls_this_month(self.db()).await? >= limit
        {
            return Ok(Err(Unavailable::LimitReached));
        }
        Ok(Ok(Llm {
            endpoints,
            base_prompt: s.base_prompt,
            scope,
            db: self.db().clone(),
        }))
    }
}

/// LLM đã cấp cho 1 lượt chạy. Mỗi lần [`Llm::chat`] tự đếm lượt gọi + token (theo chuỗi và theo key).
pub struct Llm {
    /// Không rỗng.
    endpoints: Vec<Endpoint>,
    base_prompt: String,
    scope: UsageScope,
    db: PgPool,
}

impl std::fmt::Debug for Llm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Llm")
            .field("model", &self.model())
            .field("scope", &self.scope)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Default, Clone, Copy)]
struct Counts {
    replies: i64,
    calls: i64,
    tokens_in: i64,
    tokens_out: i64,
}

impl Llm {
    /// Đang dùng key AI riêng của doanh nghiệp.
    pub fn is_byok(&self) -> bool {
        self.endpoints[0].chain_id.is_some()
    }

    /// Model của nhà cung cấp chính.
    pub fn model(&self) -> &str {
        &self.endpoints[0].model
    }

    /// Prompt nền chung của hệ thống (đặt trước prompt của agent).
    pub fn base_prompt(&self) -> &str {
        &self.base_prompt
    }

    /// Gọi LLM. Lỗi tạm / lỗi do key → thử chỗ kế tiếp (tối đa [`MAX_ATTEMPTS`]; chỉ 1 chỗ thì thử lại 1 lần
    /// với lỗi tạm). Mỗi lần gọi HTTP là 1 lượt (lượt lỗi vẫn tính).
    pub async fn chat(&self, req: &ChatRequest) -> Result<ChatResponse, LlmError> {
        let n = self.endpoints.len();
        let attempts = if n == 1 { 2 } else { n.min(MAX_ATTEMPTS) };
        let mut i = 0;
        loop {
            let ep = &self.endpoints[i % n];
            let result = ep.client.chat(req).await;
            self.record_attempt(ep, &result).await;
            let err = match result {
                Ok(r) => return Ok(r),
                Err(e) => e,
            };
            i += 1;
            let again = i < attempts && (err.is_transient() || (n > 1 && err.is_endpoint()));
            if !again {
                return Err(err);
            }
            tracing::warn!(error = %err, provider = %ep.provider_name, "LLM lỗi, thử chỗ khác");
            if n == 1 {
                tokio::time::sleep(std::time::Duration::from_millis(800)).await;
            }
        }
    }

    /// Đếm 1 câu trả lời đã gửi (1 câu có thể cần nhiều lượt gọi LLM).
    pub async fn count_reply(&self) {
        self.record(
            Counts {
                replies: 1,
                ..Counts::default()
            },
            self.is_byok(),
        )
        .await;
    }

    async fn record_attempt(&self, ep: &Endpoint, result: &Result<ChatResponse, LlmError>) {
        let usage = result.as_ref().map(|r| r.usage).unwrap_or_default();
        self.record(
            Counts {
                calls: 1,
                tokens_in: usage.tokens_in,
                tokens_out: usage.tokens_out,
                ..Counts::default()
            },
            ep.chain_id.is_some(),
        )
        .await;
        let error = result.as_ref().err().map(|e| e.to_string());
        if let Err(e) = record_endpoint_usage(&self.db, ep, usage, error.as_deref()).await {
            tracing::warn!(error = ?e, "không ghi được lượng dùng theo key");
        }
    }

    /// Lỗi ghi lượng dùng không làm hỏng câu trả lời, chỉ ghi log.
    async fn record(&self, c: Counts, byok: bool) {
        let r = sqlx::query(concat!(
            "INSERT INTO ai_usage (chain_id, branch_id, agent_member_id, is_test, byok, month, replies, calls, tokens_in, tokens_out)
             VALUES ($1, $2, $3, $8, $9, ",
            this_month!(),
            ", $4, $5, $6, $7)
             ON CONFLICT (chain_id, branch_id, agent_member_id, month, is_test, byok) DO UPDATE SET
                 replies = ai_usage.replies + EXCLUDED.replies,
                 calls = ai_usage.calls + EXCLUDED.calls,
                 tokens_in = ai_usage.tokens_in + EXCLUDED.tokens_in,
                 tokens_out = ai_usage.tokens_out + EXCLUDED.tokens_out"
        ))
        .bind(self.scope.chain_id)
        .bind(self.scope.branch_id)
        .bind(self.scope.agent)
        .bind(c.replies)
        .bind(c.calls)
        .bind(c.tokens_in.max(0))
        .bind(c.tokens_out.max(0))
        .bind(self.scope.is_test)
        .bind(byok)
        .execute(&self.db)
        .await;
        if let Err(e) = r {
            tracing::warn!(error = ?e, "không ghi được lượng dùng AI");
        }
    }
}

/// Cộng lượng dùng theo nhà cung cấp × key; cập nhật lần dùng / lỗi gần nhất của key.
async fn record_endpoint_usage(
    db: &PgPool,
    ep: &Endpoint,
    usage: llm::TokenUsage,
    error: Option<&str>,
) -> sqlx::Result<()> {
    sqlx::query(concat!(
        "INSERT INTO ai_provider_usage (provider_id, key_id, month, provider_label, key_label, calls, errors, tokens_in, tokens_out, chain_id)
         VALUES ($1, $2, ",
        this_month!(),
        ", $3, $4, 1, $5, $6, $7, $8)
         ON CONFLICT (provider_id, key_id, month) DO UPDATE SET
             provider_label = EXCLUDED.provider_label,
             key_label = EXCLUDED.key_label,
             calls = ai_provider_usage.calls + 1,
             errors = ai_provider_usage.errors + EXCLUDED.errors,
             tokens_in = ai_provider_usage.tokens_in + EXCLUDED.tokens_in,
             tokens_out = ai_provider_usage.tokens_out + EXCLUDED.tokens_out"
    ))
    .bind(ep.provider_id)
    .bind(ep.key_id)
    .bind(&ep.provider_name)
    .bind(&ep.key_label)
    .bind(i64::from(error.is_some()))
    .bind(usage.tokens_in.max(0))
    .bind(usage.tokens_out.max(0))
    .bind(ep.chain_id)
    .execute(db)
    .await?;
    if let Some(key_id) = ep.key_id {
        let error: Option<String> = error.map(|e| e.chars().take(300).collect());
        sqlx::query(
            "UPDATE ai_provider_keys SET last_used_at = now(),
                 last_error = CASE WHEN $2::text IS NULL THEN last_error ELSE $2 END,
                 last_error_at = CASE WHEN $2::text IS NULL THEN last_error_at ELSE now() END
             WHERE id = $1",
        )
        .bind(key_id)
        .bind(error)
        .execute(db)
        .await?;
    }
    Ok(())
}

pub fn routes<S>() -> ApiRouter<S>
where
    S: Clone + Send + Sync + 'static,
    Ai: FromRef<S>,
{
    ApiRouter::new()
        .route(
            "/admin/ai/settings",
            Access::Admin,
            get(handlers::get_settings).put(handlers::update_settings),
        )
        .route(
            "/admin/ai/providers",
            Access::Admin,
            get(providers::list_providers).post(providers::admin_create_provider),
        )
        .route(
            "/admin/ai/providers/{provider_id}",
            Access::Admin,
            put(providers::admin_update_provider).delete(providers::admin_delete_provider),
        )
        .route(
            "/admin/ai/providers/{provider_id}/move",
            Access::Admin,
            post(providers::admin_move_provider),
        )
        .route(
            "/admin/ai/providers/{provider_id}/test",
            Access::Admin,
            post(providers::admin_test_provider),
        )
        .route(
            "/admin/ai/providers/{provider_id}/keys",
            Access::Admin,
            post(providers::admin_add_key),
        )
        .route(
            "/admin/ai/providers/{provider_id}/keys/{key_id}",
            Access::Admin,
            axum::routing::patch(providers::admin_update_key).delete(providers::admin_delete_key),
        )
        .route("/admin/ai/usage", Access::Admin, get(report::usage_report))
        .route(
            "/chains/{chain_id}/usage",
            Access::Chain,
            get(handlers::chain_usage),
        )
        .route(
            "/chains/{chain_id}/ai/providers",
            Access::Chain,
            get(chain_ai::list).post(chain_ai::create),
        )
        .route(
            "/chains/{chain_id}/ai/providers/{provider_id}",
            Access::Chain,
            put(chain_ai::update).delete(chain_ai::delete),
        )
        .route(
            "/chains/{chain_id}/ai/providers/{provider_id}/move",
            Access::Chain,
            post(chain_ai::move_provider),
        )
        .route(
            "/chains/{chain_id}/ai/providers/{provider_id}/test",
            Access::Chain,
            post(chain_ai::test),
        )
        .route(
            "/chains/{chain_id}/ai/providers/{provider_id}/keys",
            Access::Chain,
            post(chain_ai::add_key),
        )
        .route(
            "/chains/{chain_id}/ai/providers/{provider_id}/keys/{key_id}",
            Access::Chain,
            axum::routing::patch(chain_ai::update_key).delete(chain_ai::delete_key),
        )
}

#[derive(OpenApi)]
#[openapi(
    paths(
        handlers::get_settings,
        handlers::update_settings,
        providers::list_providers,
        providers::admin_create_provider,
        providers::admin_update_provider,
        providers::admin_delete_provider,
        providers::admin_move_provider,
        providers::admin_test_provider,
        providers::admin_add_key,
        providers::admin_update_key,
        providers::admin_delete_key,
        report::usage_report,
        handlers::chain_usage,
        chain_ai::list,
        chain_ai::create,
        chain_ai::update,
        chain_ai::delete,
        chain_ai::move_provider,
        chain_ai::test,
        chain_ai::add_key,
        chain_ai::update_key,
        chain_ai::delete_key,
    ),
    tags((name = "ai", description = "AI của hệ thống, lượng dùng AI"))
)]
pub struct ApiDoc;
