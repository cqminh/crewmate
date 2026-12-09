//! Giới hạn tần suất theo khoá (IP, email, token…), cửa sổ cố định, đếm trong Postgres.

use std::time::Duration;

use sqlx::PgExecutor;

use crate::ApiError;

#[derive(Debug, Clone, Copy)]
pub struct Limit {
    pub max: i32,
    pub window: Duration,
}

impl Limit {
    pub const fn new(max: i32, window_secs: u64) -> Self {
        Self {
            max,
            window: Duration::from_secs(window_secs),
        }
    }
}

/// Đếm 1 lần cho `key`. Vượt giới hạn → `ApiError::RateLimited` (429 + `Retry-After`).
pub async fn hit<'e>(db: impl PgExecutor<'e>, key: &str, limit: Limit) -> Result<(), ApiError> {
    let (count, remaining): (i32, f64) = sqlx::query_as(
        r#"
        INSERT INTO rate_limits (key, window_start, count) VALUES ($1, now(), 1)
        ON CONFLICT (key) DO UPDATE SET
            count = CASE WHEN rate_limits.window_start <= now() - make_interval(secs => $2)
                         THEN 1 ELSE rate_limits.count + 1 END,
            window_start = CASE WHEN rate_limits.window_start <= now() - make_interval(secs => $2)
                         THEN now() ELSE rate_limits.window_start END
        RETURNING count,
                  EXTRACT(EPOCH FROM (window_start + make_interval(secs => $2) - now()))::float8
        "#,
    )
    .bind(key)
    .bind(limit.window.as_secs_f64())
    .fetch_one(db)
    .await?;
    if count > limit.max {
        return Err(ApiError::RateLimited {
            retry_after_secs: remaining.ceil().max(1.0) as u64,
        });
    }
    Ok(())
}

/// Xem `key` đã chạm giới hạn chưa, không đếm thêm (vd: khoá tạm sau nhiều lần đăng nhập sai).
pub async fn check<'e>(db: impl PgExecutor<'e>, key: &str, limit: Limit) -> Result<(), ApiError> {
    let row: Option<(i32, f64)> = sqlx::query_as(
        r#"
        SELECT count, EXTRACT(EPOCH FROM (window_start + make_interval(secs => $2) - now()))::float8
        FROM rate_limits
        WHERE key = $1 AND window_start > now() - make_interval(secs => $2)
        "#,
    )
    .bind(key)
    .bind(limit.window.as_secs_f64())
    .fetch_optional(db)
    .await?;
    match row {
        Some((count, remaining)) if count >= limit.max => Err(ApiError::RateLimited {
            retry_after_secs: remaining.ceil().max(1.0) as u64,
        }),
        _ => Ok(()),
    }
}

pub async fn reset<'e>(db: impl PgExecutor<'e>, key: &str) -> sqlx::Result<()> {
    sqlx::query("DELETE FROM rate_limits WHERE key = $1")
        .bind(key)
        .execute(db)
        .await?;
    Ok(())
}

/// Xoá bộ đếm cũ (cửa sổ dài nhất đang dùng < 1 ngày).
pub async fn cleanup<'e>(db: impl PgExecutor<'e>) -> sqlx::Result<u64> {
    let r = sqlx::query("DELETE FROM rate_limits WHERE window_start < now() - interval '1 day'")
        .execute(db)
        .await?;
    Ok(r.rows_affected())
}
