//! AI chung: cấu hình do admin đặt (provider, model, key, prompt nền, công tắc tổng, hạn mức tháng),
//! cửa duy nhất để lấy LLM ([`Ai::acquire`]) và đếm lượng dùng. Đặc tả: `docs/09-core.md` mục 8.
//!
//! - Key mã hoá AES-256-GCM (`kernel::cipher`), không bao giờ trả về web (chỉ 4 ký tự cuối).
//! - Lấy LLM chỉ qua [`Ai::acquire`]: công tắc tổng tắt / không có key / hết hạn mức → [`Unavailable`];
//!   agent khi đó không trả lời, việc chuyển cho người. BYOK sau này cũng đi qua đây.
//! - Mọi lượt gọi qua [`Llm::chat`] tự cộng vào `ai_usage` (chuỗi × chi nhánh × agent × tháng giờ VN).

mod handlers;
pub mod llm;

use std::sync::Arc;

use axum::{
    extract::FromRef,
    routing::{get, post},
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

pub use handlers::{
    AiSettingsInput, AiSettingsView, AiTestResult, ChainUsageReport, MonthUsage, UsageBreakdown,
    UsageTotals,
};
pub use llm::{
    ChatRequest, ChatResponse, FakeLlm, LlmClient, LlmError, Message, TokenUsage, ToolCall,
    ToolSpec,
};

pub static MIGRATOR: Migrator = sqlx::migrate!("./migrations");

/// Mục đích (AAD) khi mã hoá key LLM: bản mã chép sang chỗ khác không giải mã được.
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
}

impl Provider {
    /// DB chỉ cho giá trị đã biết (CHECK); hiện có 1 provider.
    fn parse(_: &str) -> Self {
        Self::Ollama
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Ollama => "ollama",
        }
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
    Arc::new(|c: &ClientConfig| match c.provider {
        Provider::Ollama => Arc::new(llm::OllamaClient::new(
            &c.base_url,
            &c.model,
            c.api_key.clone(),
        )) as Arc<dyn LlmClient>,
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
    /// Chưa nhập key.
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
            Self::NoKey => "AI chưa được cấu hình (thiếu key).",
            Self::KeyUnreadable => {
                "Không đọc được key AI đã lưu. Báo quản trị viên kiểm tra khoá mã hoá."
            }
            Self::LimitReached => "Đã hết hạn mức AI của tháng này.",
        }
    }
}

#[derive(sqlx::FromRow)]
pub(crate) struct SettingsRow {
    pub provider: String,
    pub base_url: String,
    pub model: String,
    pub api_key_enc: Option<String>,
    pub key_hint: Option<String>,
    pub base_prompt: String,
    pub enabled: bool,
    pub monthly_limit: Option<i64>,
    pub updated_at: DateTime<Utc>,
    pub updated_by_name: Option<String>,
}

pub(crate) async fn load_settings<'e>(db: impl PgExecutor<'e>) -> sqlx::Result<SettingsRow> {
    sqlx::query_as(
        "SELECT s.provider, s.base_url, s.model, s.api_key_enc, s.key_hint, s.base_prompt, s.enabled,
             s.monthly_limit, s.updated_at, u.name AS updated_by_name
         FROM ai_settings s LEFT JOIN users u ON u.id = s.updated_by",
    )
    .fetch_one(db)
    .await
}

/// Tổng số lượt gọi LLM của cả hệ thống trong tháng này (giờ VN).
pub(crate) async fn calls_this_month<'e>(db: impl PgExecutor<'e>) -> sqlx::Result<i64> {
    sqlx::query_scalar(concat!(
        "SELECT coalesce(sum(calls), 0)::bigint FROM ai_usage WHERE month = ",
        this_month!()
    ))
    .fetch_one(db)
    .await
}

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

    /// Key đã lưu. Ollama tự host (không phải Cloud) được phép không có key.
    pub(crate) fn key(&self, s: &SettingsRow) -> Result<Option<SecretString>, Unavailable> {
        let Some(sealed) = &s.api_key_enc else {
            return if s.base_url == llm::OLLAMA_CLOUD_URL {
                Err(Unavailable::NoKey)
            } else {
                Ok(None)
            };
        };
        let Some(cipher) = self.cipher() else {
            tracing::error!("có key AI đã lưu nhưng server thiếu TOKEN_ENCRYPTION_KEYS");
            return Err(Unavailable::KeyUnreadable);
        };
        cipher.decrypt(KEY_PURPOSE, sealed).map(Some).map_err(|e| {
            tracing::error!(error = %e, "không giải mã được key AI");
            Unavailable::KeyUnreadable
        })
    }

    pub(crate) fn client(
        &self,
        s: &SettingsRow,
        api_key: Option<SecretString>,
    ) -> Arc<dyn LlmClient> {
        (self.0.factory)(&ClientConfig {
            provider: Provider::parse(&s.provider),
            base_url: s.base_url.clone(),
            model: s.model.clone(),
            api_key,
        })
    }

    /// Cửa duy nhất để lấy LLM. Không dùng được → `Ok(Err(lý do))`: agent không gọi LLM, việc chuyển người.
    pub async fn acquire(&self, scope: UsageScope) -> ApiResult<Result<Llm, Unavailable>> {
        let s = load_settings(self.db()).await?;
        if !s.enabled {
            return Ok(Err(Unavailable::Disabled));
        }
        let key = match self.key(&s) {
            Ok(k) => k,
            Err(u) => return Ok(Err(u)),
        };
        if let Some(limit) = s.monthly_limit
            && calls_this_month(self.db()).await? >= limit
        {
            return Ok(Err(Unavailable::LimitReached));
        }
        Ok(Ok(Llm {
            client: self.client(&s, key),
            model: s.model,
            base_prompt: s.base_prompt,
            scope,
            db: self.db().clone(),
        }))
    }
}

/// LLM đã cấp cho 1 lượt chạy. Mỗi lần [`Llm::chat`] tự đếm lượt gọi + token.
pub struct Llm {
    client: Arc<dyn LlmClient>,
    model: String,
    base_prompt: String,
    scope: UsageScope,
    db: PgPool,
}

impl std::fmt::Debug for Llm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Llm")
            .field("model", &self.model)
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
    pub fn model(&self) -> &str {
        &self.model
    }

    /// Prompt nền chung của hệ thống (đặt trước prompt của agent).
    pub fn base_prompt(&self) -> &str {
        &self.base_prompt
    }

    pub async fn chat(&self, req: &ChatRequest) -> Result<ChatResponse, LlmError> {
        let result = self.client.chat(req).await;
        let usage = result.as_ref().map(|r| r.usage).unwrap_or_default();
        self.record(Counts {
            calls: 1,
            tokens_in: usage.tokens_in,
            tokens_out: usage.tokens_out,
            ..Counts::default()
        })
        .await;
        result
    }

    /// Đếm 1 câu trả lời đã gửi (1 câu có thể cần nhiều lượt gọi LLM).
    pub async fn count_reply(&self) {
        self.record(Counts {
            replies: 1,
            ..Counts::default()
        })
        .await;
    }

    /// Lỗi ghi lượng dùng không làm hỏng câu trả lời, chỉ ghi log.
    async fn record(&self, c: Counts) {
        let r = sqlx::query(concat!(
            "INSERT INTO ai_usage (chain_id, branch_id, agent_member_id, is_test, month, replies, calls, tokens_in, tokens_out)
             VALUES ($1, $2, $3, $8, ",
            this_month!(),
            ", $4, $5, $6, $7)
             ON CONFLICT (chain_id, branch_id, agent_member_id, month, is_test) DO UPDATE SET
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
        .execute(&self.db)
        .await;
        if let Err(e) = r {
            tracing::warn!(error = ?e, "không ghi được lượng dùng AI");
        }
    }
}

pub fn routes<S>() -> ApiRouter<S>
where
    S: Clone + Send + Sync + 'static,
    Ai: FromRef<S>,
{
    ApiRouter::new()
        .route(
            "/admin/ai",
            Access::Admin,
            get(handlers::get_settings).put(handlers::update_settings),
        )
        .route(
            "/admin/ai/test",
            Access::Admin,
            post(handlers::test_connection),
        )
        .route(
            "/chains/{chain_id}/usage",
            Access::Chain,
            get(handlers::chain_usage),
        )
}

#[derive(OpenApi)]
#[openapi(
    paths(
        handlers::get_settings,
        handlers::update_settings,
        handlers::test_connection,
        handlers::chain_usage,
    ),
    tags((name = "ai", description = "AI chung, lượng dùng AI"))
)]
pub struct ApiDoc;
