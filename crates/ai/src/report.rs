//! Admin: báo cáo sử dụng AI của cả hệ thống theo tháng (chỉ số liệu, không có nội dung tin nhắn).

use axum::{
    Json,
    extract::{Query, State, rejection::QueryRejection},
};
use chrono::NaiveDate;
use crewmate_kernel::{
    ApiError, ApiResult,
    error::ErrorBody,
    ids::{ChainId, UserId},
};
use serde::Serialize;
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    Ai,
    handlers::{MonthUsage, UsageQuery, UsageTotals, parse_month},
    load_settings, this_month,
};

const TOP_CHAINS: i64 = 10;

/// Lượng dùng của 1 chuỗi trong tháng.
#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct ChainUsageRow {
    pub chain_id: ChainId,
    pub chain_name: String,
    pub owner_user_id: UserId,
    pub owner_email: String,
    /// Số agent đã gọi AI trong tháng.
    pub agents: i64,
    #[sqlx(flatten)]
    pub totals: UsageTotals,
}

/// Lượng dùng theo nhà cung cấp × key trong tháng.
#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct KeyUsageRow {
    pub provider_id: Uuid,
    /// Tên nhà cung cấp lúc dùng (còn khi đã xoá).
    pub provider_label: String,
    /// Trống = gọi không cần key (Ollama tự host).
    pub key_id: Option<Uuid>,
    pub key_label: Option<String>,
    /// Key / nhà cung cấp đã bị xoá.
    pub deleted: bool,
    pub calls: i64,
    pub errors: i64,
    pub tokens_in: i64,
    pub tokens_out: i64,
}

#[derive(Serialize, ToSchema)]
pub struct AdminUsageReport {
    /// Tháng đang xem, `YYYY-MM`.
    pub month: String,
    /// Lượt chạy thật (không gồm Chạy thử).
    pub totals: UsageTotals,
    /// Lượt Chạy thử của chủ chuỗi / nhân viên (vẫn tốn token).
    pub test_totals: UsageTotals,
    /// Hạn mức lượt gọi / tháng của hệ thống; trống = không giới hạn.
    pub monthly_limit: Option<i64>,
    /// Số chuỗi / agent có dùng AI trong tháng.
    pub active_chains: i64,
    pub active_agents: i64,
    /// Lượt gọi lỗi (theo nhà cung cấp × key).
    pub errors: i64,
    /// 12 tháng gần nhất có dữ liệu, mới nhất trước (gồm Chạy thử).
    pub months: Vec<MonthUsage>,
    /// Chuỗi dùng nhiều token nhất trong tháng.
    pub top_chains: Vec<ChainUsageRow>,
    pub by_key: Vec<KeyUsageRow>,
}

#[derive(sqlx::FromRow)]
struct Summary {
    #[sqlx(flatten)]
    real: UsageTotals,
    t_replies: i64,
    t_calls: i64,
    t_tokens_in: i64,
    t_tokens_out: i64,
    active_chains: i64,
    active_agents: i64,
}

#[derive(sqlx::FromRow)]
struct MonthRow {
    month: String,
    #[sqlx(flatten)]
    totals: UsageTotals,
}

/// Báo cáo sử dụng AI của cả hệ thống theo tháng (admin).
#[utoipa::path(get, path = "/api/admin/ai/usage", tag = "admin", params(UsageQuery),
    responses((status = 200, body = AdminUsageReport), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub async fn usage_report(
    State(ai): State<Ai>,
    query: Result<Query<UsageQuery>, QueryRejection>,
) -> ApiResult<Json<AdminUsageReport>> {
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

    let s: Summary = sqlx::query_as(
        "SELECT
             coalesce(sum(replies) FILTER (WHERE NOT is_test), 0)::bigint AS replies,
             coalesce(sum(calls) FILTER (WHERE NOT is_test), 0)::bigint AS calls,
             coalesce(sum(tokens_in) FILTER (WHERE NOT is_test), 0)::bigint AS tokens_in,
             coalesce(sum(tokens_out) FILTER (WHERE NOT is_test), 0)::bigint AS tokens_out,
             coalesce(sum(replies) FILTER (WHERE is_test), 0)::bigint AS t_replies,
             coalesce(sum(calls) FILTER (WHERE is_test), 0)::bigint AS t_calls,
             coalesce(sum(tokens_in) FILTER (WHERE is_test), 0)::bigint AS t_tokens_in,
             coalesce(sum(tokens_out) FILTER (WHERE is_test), 0)::bigint AS t_tokens_out,
             count(DISTINCT chain_id) FILTER (WHERE calls > 0) AS active_chains,
             count(DISTINCT agent_member_id) FILTER (WHERE calls > 0) AS active_agents
         FROM ai_usage WHERE month = $1",
    )
    .bind(month)
    .fetch_one(db)
    .await?;

    let months: Vec<MonthRow> = sqlx::query_as(
        "SELECT to_char(month, 'YYYY-MM') AS month, sum(replies)::bigint AS replies, sum(calls)::bigint AS calls,
             sum(tokens_in)::bigint AS tokens_in, sum(tokens_out)::bigint AS tokens_out
         FROM ai_usage GROUP BY month ORDER BY month DESC LIMIT 12",
    )
    .fetch_all(db)
    .await?;

    let top_chains: Vec<ChainUsageRow> = sqlx::query_as(
        "SELECT c.id AS chain_id, c.name AS chain_name, ou.id AS owner_user_id, ou.email AS owner_email,
             count(DISTINCT u.agent_member_id)::bigint AS agents,
             sum(u.replies)::bigint AS replies, sum(u.calls)::bigint AS calls,
             sum(u.tokens_in)::bigint AS tokens_in, sum(u.tokens_out)::bigint AS tokens_out
         FROM ai_usage u
         JOIN chains c ON c.id = u.chain_id
         JOIN members o ON o.chain_id = c.id AND o.is_owner
         JOIN users ou ON ou.id = o.user_id
         WHERE u.month = $1
         GROUP BY c.id, ou.id
         ORDER BY sum(u.tokens_in + u.tokens_out) DESC, sum(u.calls) DESC, c.name
         LIMIT $2",
    )
    .bind(month)
    .bind(TOP_CHAINS)
    .fetch_all(db)
    .await?;

    let by_key: Vec<KeyUsageRow> = sqlx::query_as(
        "SELECT u.provider_id, coalesce(p.name, u.provider_label) AS provider_label, u.key_id,
             coalesce(k.label, u.key_label) AS key_label,
             (p.id IS NULL OR (u.key_id IS NOT NULL AND k.id IS NULL)) AS deleted,
             u.calls, u.errors, u.tokens_in, u.tokens_out
         FROM ai_provider_usage u
         LEFT JOIN ai_providers p ON p.id = u.provider_id
         LEFT JOIN ai_provider_keys k ON k.id = u.key_id
         WHERE u.month = $1 AND u.chain_id IS NULL
         ORDER BY u.calls DESC, provider_label, key_label NULLS FIRST",
    )
    .bind(month)
    .fetch_all(db)
    .await?;

    Ok(Json(AdminUsageReport {
        month: month.format("%Y-%m").to_string(),
        totals: s.real,
        test_totals: UsageTotals {
            replies: s.t_replies,
            calls: s.t_calls,
            tokens_in: s.t_tokens_in,
            tokens_out: s.t_tokens_out,
        },
        monthly_limit: load_settings(db).await?.monthly_limit,
        active_chains: s.active_chains,
        active_agents: s.active_agents,
        errors: by_key.iter().map(|k| k.errors).sum(),
        months: months
            .into_iter()
            .map(|m| MonthUsage {
                month: m.month,
                totals: m.totals,
            })
            .collect(),
        top_chains,
        by_key,
    }))
}
