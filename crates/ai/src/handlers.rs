//! API cài đặt chung của AI hệ thống (admin) + lượng dùng AI của chuỗi (chủ chuỗi). Kiểm đầu vào dùng chung.

use std::time::Instant;

use axum::{
    Json,
    extract::{Query, State, rejection::QueryRejection},
};
use chrono::{DateTime, NaiveDate, Utc};
use crewmate_audit::{self as audit, Actor, Event};
use crewmate_identity::CurrentUser;
use crewmate_kernel::{
    ApiError, ApiResult,
    error::ErrorBody,
    http::ClientInfo,
    ids::{BranchId, ChainId, MemberId},
};
use crewmate_org::ChainCtx;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use utoipa::{IntoParams, ToSchema};

use crate::{
    Ai, calls_this_month,
    llm::{ChatRequest, Message},
    load_settings, this_month,
};

const MAX_BASE_PROMPT: usize = 10_000;
const MAX_LIMIT: i64 = 1_000_000_000;

/// Cài đặt chung của AI hệ thống (key / nhà cung cấp ở `/api/admin/ai/providers`).
#[derive(Serialize, ToSchema)]
pub struct AiSettingsView {
    pub base_prompt: String,
    pub enabled: bool,
    /// Hạn mức số lượt gọi LLM / tháng của cả hệ thống; trống = không giới hạn.
    pub monthly_limit: Option<i64>,
    /// Số lượt gọi LLM tháng này (giờ VN), cả hệ thống.
    pub calls_this_month: i64,
    pub updated_at: DateTime<Utc>,
    pub updated_by_name: Option<String>,
}

#[derive(Deserialize, ToSchema)]
pub struct AiSettingsInput {
    pub base_prompt: String,
    pub enabled: bool,
    pub monthly_limit: Option<i64>,
}

#[derive(Serialize, ToSchema)]
pub struct AiTestResult {
    pub ok: bool,
    pub latency_ms: u64,
    /// Câu LLM trả lời (đã cắt ngắn).
    pub reply: Option<String>,
    pub error: Option<String>,
}

async fn view(ai: &Ai) -> ApiResult<AiSettingsView> {
    let s = load_settings(ai.db()).await?;
    Ok(AiSettingsView {
        base_prompt: s.base_prompt,
        enabled: s.enabled,
        monthly_limit: s.monthly_limit,
        calls_this_month: calls_this_month(ai.db()).await?,
        updated_at: s.updated_at,
        updated_by_name: s.updated_by_name,
    })
}

/// Cài đặt chung của AI hệ thống (admin).
#[utoipa::path(get, path = "/api/admin/ai/settings", tag = "admin",
    responses((status = 200, body = AiSettingsView), (status = 404, body = ErrorBody)))]
pub async fn get_settings(State(ai): State<Ai>) -> ApiResult<Json<AiSettingsView>> {
    Ok(Json(view(&ai).await?))
}

/// Địa chỉ API của provider: https (dev cho phép http để dùng Ollama trên máy), không kèm tài khoản / query.
pub(crate) fn validate_base_url(raw: &str, production: bool) -> ApiResult<String> {
    let bad = || {
        ApiError::bad_request(
            "invalid_base_url",
            if production {
                "Địa chỉ API phải là https://…"
            } else {
                "Địa chỉ API phải là http(s)://…"
            },
        )
    };
    let raw = raw.trim().trim_end_matches('/');
    if raw.is_empty() || raw.len() > 200 {
        return Err(bad());
    }
    let url = reqwest::Url::parse(raw).map_err(|_| bad())?;
    let scheme_ok = url.scheme() == "https" || (!production && url.scheme() == "http");
    if !scheme_ok
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(bad());
    }
    Ok(raw.to_owned())
}

pub(crate) fn validate_model(m: &str) -> ApiResult<String> {
    let m = m.trim();
    let ok = !m.is_empty()
        && m.len() <= 100
        && m.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._:/-".contains(&b));
    if ok {
        Ok(m.to_owned())
    } else {
        Err(ApiError::bad_request(
            "invalid_model",
            "Tên model chỉ gồm chữ, số và . _ : / - (tối đa 100 ký tự).",
        ))
    }
}

pub(crate) fn validate_key(k: &str) -> ApiResult<&str> {
    let k = k.trim();
    let ok = (8..=500).contains(&k.len()) && k.bytes().all(|b| b.is_ascii_graphic());
    if ok {
        Ok(k)
    } else {
        Err(ApiError::bad_request(
            "invalid_key",
            "Key không hợp lệ (8–500 ký tự, không có khoảng trắng).",
        ))
    }
}

pub(crate) fn hint(key: &str) -> String {
    let chars: Vec<char> = key.chars().collect();
    chars[chars.len().saturating_sub(4)..].iter().collect()
}

/// Sửa cài đặt chung (admin, cần xác nhận lại mật khẩu). Ghi nhật ký admin.
#[utoipa::path(put, path = "/api/admin/ai/settings", tag = "admin", request_body = AiSettingsInput,
    responses((status = 200, body = AiSettingsView), (status = 400, body = ErrorBody),
              (status = 403, description = "`reauth_required`", body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn update_settings(
    State(ai): State<Ai>,
    user: CurrentUser,
    client: ClientInfo,
    Json(input): Json<AiSettingsInput>,
) -> ApiResult<Json<AiSettingsView>> {
    user.require_recent_auth()?;
    let base_prompt = input.base_prompt.replace("\r\n", "\n");
    if base_prompt.chars().count() > MAX_BASE_PROMPT {
        return Err(ApiError::bad_request(
            "invalid_base_prompt",
            format!("Prompt nền tối đa {MAX_BASE_PROMPT} ký tự."),
        ));
    }
    if input
        .monthly_limit
        .is_some_and(|n| !(1..=MAX_LIMIT).contains(&n))
    {
        return Err(ApiError::bad_request(
            "invalid_limit",
            "Hạn mức phải là số dương (bỏ trống = không giới hạn).",
        ));
    }

    let mut tx = ai.db().begin().await?;
    let before = load_settings(&mut *tx).await?;
    sqlx::query(
        "UPDATE ai_settings SET base_prompt = $1, enabled = $2, monthly_limit = $3, updated_by = $4, updated_at = now()",
    )
    .bind(&base_prompt)
    .bind(input.enabled)
    .bind(input.monthly_limit)
    .bind(user.user_id)
    .execute(&mut *tx)
    .await?;

    let mut changes = Map::new();
    let mut diff = |field: &str, from: Value, to: Value| {
        if from != to {
            changes.insert(field.into(), json!({ "from": from, "to": to }));
        }
    };
    diff("enabled", json!(before.enabled), json!(input.enabled));
    diff(
        "monthly_limit",
        json!(before.monthly_limit),
        json!(input.monthly_limit),
    );
    if before.base_prompt != base_prompt {
        changes.insert("base_prompt_changed".into(), json!(true));
    }
    if !changes.is_empty() {
        audit::record(
            &mut *tx,
            Event::new(Actor::Admin(user.user_id), "admin.ai.settings.update")
                .changes(Value::Object(changes))
                .ip(client.ip_string()),
        )
        .await?;
    }
    tx.commit().await?;
    Ok(Json(view(&ai).await?))
}

/// Gửi 1 câu ngắn để thử 1 client (không tính vào lượng dùng).
pub(crate) async fn ping(client: &dyn crate::LlmClient) -> AiTestResult {
    let req = ChatRequest {
        messages: vec![
            Message::System {
                content: "Bạn đang được kiểm tra kết nối. Chỉ trả lời đúng một từ: OK".into(),
            },
            Message::User {
                content: "Kiểm tra".into(),
            },
        ],
        tools: Vec::new(),
        temperature: 0.0,
    };
    let started = Instant::now();
    let result = client.chat(&req).await;
    let latency_ms = started.elapsed().as_millis() as u64;
    match result {
        Ok(r) => AiTestResult {
            ok: true,
            latency_ms,
            reply: Some(r.content.chars().take(200).collect()),
            error: None,
        },
        Err(e) => AiTestResult {
            ok: false,
            latency_ms,
            reply: None,
            error: Some(match e.status {
                Some(401) | Some(403) => {
                    "Key không đúng hoặc không có quyền dùng model này.".into()
                }
                Some(404) => format!("Không tìm thấy model hoặc địa chỉ API ({e})."),
                _ => e.to_string(),
            }),
        },
    }
}

// ---------- Lượng dùng của chuỗi ----------

#[derive(Debug, Clone, Copy, Default, Serialize, ToSchema, sqlx::FromRow)]
pub struct UsageTotals {
    /// Số câu trả lời đã gửi.
    pub replies: i64,
    /// Số lượt gọi LLM.
    pub calls: i64,
    pub tokens_in: i64,
    pub tokens_out: i64,
}

#[derive(Serialize, ToSchema)]
pub struct MonthUsage {
    /// `YYYY-MM`.
    pub month: String,
    pub totals: UsageTotals,
}

/// Lượng dùng của 1 agent / chi nhánh trong tháng.
#[derive(Serialize, ToSchema)]
pub struct UsageBreakdown {
    /// Trống = không gắn agent (vd Chạy thử).
    pub agent_member_id: Option<MemberId>,
    pub agent_name: Option<String>,
    pub branch_id: Option<BranchId>,
    pub branch_name: Option<String>,
    /// Lượt Chạy thử (không tính vào hạn mức của agent).
    pub is_test: bool,
    pub totals: UsageTotals,
}

#[derive(Serialize, ToSchema)]
pub struct ChainUsageReport {
    /// Tháng đang xem, `YYYY-MM`.
    pub month: String,
    pub totals: UsageTotals,
    /// 12 tháng gần nhất có dữ liệu, mới nhất trước.
    pub months: Vec<MonthUsage>,
    /// Chi tiết tháng đang xem theo agent × chi nhánh, nhiều lượt gọi trước.
    pub rows: Vec<UsageBreakdown>,
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct UsageQuery {
    /// `YYYY-MM`; bỏ trống = tháng này (giờ VN).
    pub month: Option<String>,
}

#[derive(sqlx::FromRow)]
struct BreakdownRow {
    agent_member_id: Option<MemberId>,
    agent_name: Option<String>,
    branch_id: Option<BranchId>,
    branch_name: Option<String>,
    is_test: bool,
    #[sqlx(flatten)]
    totals: UsageTotals,
}

#[derive(sqlx::FromRow)]
struct MonthRow {
    month: String,
    #[sqlx(flatten)]
    totals: UsageTotals,
}

pub(crate) fn parse_month(m: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(&format!("{m}-01"), "%Y-%m-%d").ok()
}

/// Lượng dùng AI của chuỗi theo tháng / agent / chi nhánh (chỉ chủ chuỗi).
#[utoipa::path(get, path = "/api/chains/{chain_id}/usage", tag = "ai",
    params(("chain_id" = ChainId, Path), UsageQuery),
    responses((status = 200, body = ChainUsageReport), (status = 400, body = ErrorBody), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn chain_usage(
    State(ai): State<Ai>,
    ctx: ChainCtx,
    query: Result<Query<UsageQuery>, QueryRejection>,
) -> ApiResult<Json<ChainUsageReport>> {
    ctx.require_owner()?;
    let Query(q) = query.map_err(|_| ApiError::bad_request("invalid_query", "Tham số sai."))?;
    let month = match q.month.as_deref() {
        None | Some("") => None,
        Some(m) => Some(
            parse_month(m)
                .ok_or_else(|| ApiError::bad_request("invalid_month", "Tháng có dạng YYYY-MM."))?,
        ),
    };
    let db = ai.db();
    let month: NaiveDate = sqlx::query_scalar(concat!("SELECT coalesce($1, ", this_month!(), ")"))
        .bind(month)
        .fetch_one(db)
        .await?;
    let rows: Vec<BreakdownRow> = sqlx::query_as(
        "SELECT u.agent_member_id, m.display_name AS agent_name, u.branch_id, b.name AS branch_name,
             u.is_test, u.replies, u.calls, u.tokens_in, u.tokens_out
         FROM ai_usage u
         LEFT JOIN members m ON m.chain_id = u.chain_id AND m.id = u.agent_member_id
         LEFT JOIN branches b ON b.chain_id = u.chain_id AND b.id = u.branch_id
         WHERE u.chain_id = $1 AND u.month = $2
         ORDER BY u.calls DESC, agent_name NULLS FIRST, branch_name NULLS FIRST, u.is_test",
    )
    .bind(ctx.chain_id)
    .bind(month)
    .fetch_all(db)
    .await?;
    let months: Vec<MonthRow> = sqlx::query_as(
        "SELECT to_char(month, 'YYYY-MM') AS month, sum(replies)::bigint AS replies, sum(calls)::bigint AS calls,
             sum(tokens_in)::bigint AS tokens_in, sum(tokens_out)::bigint AS tokens_out
         FROM ai_usage WHERE chain_id = $1
         GROUP BY month ORDER BY month DESC LIMIT 12",
    )
    .bind(ctx.chain_id)
    .fetch_all(db)
    .await?;
    let totals = rows
        .iter()
        .fold(UsageTotals::default(), |a, r| UsageTotals {
            replies: a.replies + r.totals.replies,
            calls: a.calls + r.totals.calls,
            tokens_in: a.tokens_in + r.totals.tokens_in,
            tokens_out: a.tokens_out + r.totals.tokens_out,
        });
    Ok(Json(ChainUsageReport {
        month: month.format("%Y-%m").to_string(),
        totals,
        months: months
            .into_iter()
            .map(|m| MonthUsage {
                month: m.month,
                totals: m.totals,
            })
            .collect(),
        rows: rows
            .into_iter()
            .map(|r| UsageBreakdown {
                agent_member_id: r.agent_member_id,
                agent_name: r.agent_name,
                branch_id: r.branch_id,
                branch_name: r.branch_name,
                is_test: r.is_test,
                totals: r.totals,
            })
            .collect(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_url_rules() {
        assert_eq!(
            validate_base_url("https://ollama.com/", true).unwrap(),
            "https://ollama.com"
        );
        assert!(validate_base_url("http://localhost:11434", true).is_err());
        assert!(validate_base_url("http://localhost:11434", false).is_ok());
        assert!(validate_base_url("https://u:p@ollama.com", false).is_err());
        assert!(validate_base_url("https://ollama.com?x=1", false).is_err());
        assert!(validate_base_url("file:///etc/passwd", false).is_err());
        assert!(validate_base_url("", false).is_err());
    }

    #[test]
    fn model_key_hint_month() {
        assert!(validate_model("glm-5.3-flash").is_ok());
        assert!(validate_model("qwen3:8b").is_ok());
        assert!(validate_model("a b").is_err());
        assert!(validate_key("short").is_err());
        assert!(validate_key("sk abc defgh").is_err());
        assert_eq!(validate_key("  sk-123456789 ").unwrap(), "sk-123456789");
        assert_eq!(hint("sk-123456789"), "6789");
        assert_eq!(parse_month("2026-12"), NaiveDate::from_ymd_opt(2026, 12, 1));
        assert!(parse_month("2026-13").is_none());
    }
}
