//! Cài / tắt app theo chuỗi (bảng `chain_apps`). Đặc tả: `docs/09-core.md` mục 7.
//!
//! - Cài: tự cài kèm app phụ thuộc còn thiếu, theo thứ tự phụ thuộc; lần đầu chạy `on_install`,
//!   app đã tắt thì bật lại (`on_enable`, không chạy lại `on_install`).
//! - Tắt (= gỡ): chặn khi app khác đang bật cần nó; dữ liệu giữ nguyên; menu ẩn, API của app trả 404
//!   (kiểm ở [`ChainCtx::require_app`]).
//! - App lõi: luôn bật, không tắt được.
//! - Chỉ chủ chuỗi. Mọi thay đổi ghi nhật ký.

use std::collections::HashMap;

use axum::{
    Json,
    extract::{Path, State, rejection::PathRejection},
    http::StatusCode,
};
use chrono::{DateTime, Utc};
use crewmate_apps::{AppManifest, Catalog, InstallCtx, Niche};
use crewmate_audit::{self as audit, Actor, Event};
use crewmate_kernel::{ApiError, ApiResult, error::ErrorBody, http::ClientInfo, ids::ChainId};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::PgConnection;
use utoipa::ToSchema;

use crate::{ChainCtx, Org};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum AppStatus {
    Enabled,
    /// Đã cài rồi tắt: dữ liệu còn, bật lại được.
    Disabled,
    NotInstalled,
}

/// Trạng thái 1 app (mọi app trong danh mục) của chuỗi.
#[derive(Serialize, ToSchema)]
pub struct ChainAppView {
    pub app_id: String,
    pub status: AppStatus,
    pub installed_at: Option<DateTime<Utc>>,
    pub changed_at: Option<DateTime<Utc>>,
}

/// Kết quả cài: các app vừa được bật (gồm app phụ thuộc cài kèm), theo thứ tự cài.
#[derive(Serialize, ToSchema)]
pub struct AppsChanged {
    pub enabled: Vec<String>,
}

#[derive(Deserialize)]
pub struct AppPath {
    #[allow(dead_code)]
    chain_id: ChainId,
    app_id: String,
}

fn app_path(
    catalog: &Catalog,
    path: Result<Path<AppPath>, PathRejection>,
) -> ApiResult<&'static AppManifest> {
    let Path(p) = path.map_err(|_| ApiError::not_found())?;
    catalog.manifest(&p.app_id).ok_or_else(ApiError::not_found)
}

/// Khoá chuỗi trong transaction: các lần cài / tắt của 1 chuỗi chạy lần lượt.
async fn lock_chain(conn: &mut PgConnection, chain_id: ChainId) -> sqlx::Result<()> {
    sqlx::query("SELECT 1 FROM chains WHERE id = $1 FOR UPDATE")
        .bind(chain_id)
        .execute(conn)
        .await
        .map(|_| ())
}

/// Trạng thái đã lưu: app_id → (status, installed_at, changed_at).
async fn stored(
    conn: &mut PgConnection,
    chain_id: ChainId,
) -> sqlx::Result<HashMap<String, (String, DateTime<Utc>, DateTime<Utc>)>> {
    let rows: Vec<(String, String, DateTime<Utc>, DateTime<Utc>)> = sqlx::query_as(
        "SELECT app_id, status, installed_at, changed_at FROM chain_apps WHERE chain_id = $1",
    )
    .bind(chain_id)
    .fetch_all(conn)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, s, i, c)| (id, (s, i, c)))
        .collect())
}

/// Bật `ids` + app phụ thuộc cho chuỗi (gọi trong transaction đã khoá chuỗi).
/// Trả các app vừa bật, theo thứ tự cài. App đã bật thì bỏ qua.
pub(crate) async fn activate(
    conn: &mut PgConnection,
    catalog: &Catalog,
    ctx: InstallCtx,
    ids: &[&str],
) -> ApiResult<Vec<&'static str>> {
    let order = catalog
        .with_dependencies(ids.iter().copied())
        .map_err(|e| ApiError::bad_request("invalid_app", format!("App không có: {}.", e.0)))?;
    let current = stored(conn, ctx.chain_id).await?;
    let mut changed = Vec::new();
    for id in order {
        let app = catalog.app(id).expect("đã kiểm ở with_dependencies");
        match current.get(id).map(|(s, ..)| s.as_str()) {
            Some("enabled") => continue,
            Some(_) => {
                sqlx::query(
                    "UPDATE chain_apps SET status = 'enabled', changed_at = now()
                     WHERE chain_id = $1 AND app_id = $2",
                )
                .bind(ctx.chain_id)
                .bind(id)
                .execute(&mut *conn)
                .await?;
                app.on_enable(conn, &ctx).await?;
            }
            None => {
                sqlx::query(
                    "INSERT INTO chain_apps (chain_id, app_id, status, installed_by)
                     VALUES ($1, $2, 'enabled', $3)",
                )
                .bind(ctx.chain_id)
                .bind(id)
                .bind(ctx.member_id)
                .execute(&mut *conn)
                .await?;
                app.on_install(conn, &ctx).await?;
            }
        }
        changed.push(id);
    }
    Ok(changed)
}

fn names(apps: &[&AppManifest]) -> String {
    apps.iter().map(|a| a.name).collect::<Vec<_>>().join(", ")
}

// ---------- Handler ----------

/// Ngách để chọn lúc tạo chuỗi, kèm app đánh dấu sẵn.
#[utoipa::path(get, path = "/api/niches", tag = "apps",
    responses((status = 200, body = Vec<Niche>), (status = 401, body = ErrorBody)))]
pub async fn list_niches(State(org): State<Org>) -> Json<Vec<Niche>> {
    Json(org.catalog().niches().to_vec())
}

/// Danh mục app của hệ thống (theo thứ tự phụ thuộc).
#[utoipa::path(get, path = "/api/apps", tag = "apps",
    responses((status = 200, body = Vec<AppManifest>), (status = 401, body = ErrorBody)))]
pub async fn list_apps(State(org): State<Org>) -> Json<Vec<&'static AppManifest>> {
    Json(org.catalog().manifests().collect())
}

/// Trạng thái mọi app của chuỗi (chỉ chủ chuỗi).
#[utoipa::path(get, path = "/api/chains/{chain_id}/apps", tag = "apps",
    params(("chain_id" = ChainId, Path)),
    responses((status = 200, body = Vec<ChainAppView>), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn list_chain_apps(
    State(org): State<Org>,
    ctx: ChainCtx,
) -> ApiResult<Json<Vec<ChainAppView>>> {
    ctx.require_owner()?;
    let mut conn = org.db().acquire().await?;
    let mut current = stored(&mut conn, ctx.chain_id).await?;
    Ok(Json(
        org.catalog()
            .manifests()
            .map(|m| {
                let row = current.remove(m.id);
                let status = match row.as_ref().map(|(s, ..)| s.as_str()) {
                    _ if m.core => AppStatus::Enabled,
                    Some("enabled") => AppStatus::Enabled,
                    Some(_) => AppStatus::Disabled,
                    None => AppStatus::NotInstalled,
                };
                ChainAppView {
                    app_id: m.id.to_owned(),
                    status,
                    installed_at: row.as_ref().map(|r| r.1),
                    changed_at: row.as_ref().map(|r| r.2),
                }
            })
            .collect(),
    ))
}

/// Cài / bật lại app (chỉ chủ chuỗi). Tự cài kèm app phụ thuộc còn thiếu. App đã bật → `enabled` rỗng.
#[utoipa::path(post, path = "/api/chains/{chain_id}/apps/{app_id}/install", tag = "apps",
    params(("chain_id" = ChainId, Path), ("app_id" = String, Path)),
    responses((status = 200, body = AppsChanged), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn install_app(
    State(org): State<Org>,
    client: ClientInfo,
    ctx: ChainCtx,
    path: Result<Path<AppPath>, PathRejection>,
) -> ApiResult<Json<AppsChanged>> {
    let app = app_path(org.catalog(), path)?;
    ctx.require_owner()?;
    let mut tx = org.db().begin().await?;
    lock_chain(&mut tx, ctx.chain_id).await?;
    let install = InstallCtx {
        chain_id: ctx.chain_id,
        member_id: ctx.member_id,
    };
    let enabled = activate(&mut tx, org.catalog(), install, &[app.id]).await?;
    if !enabled.is_empty() {
        audit::record(
            &mut *tx,
            Event::new(Actor::Member(ctx.member_id.0), "app.install")
                .chain(ctx.chain_id)
                .changes(json!({ "app": app.id, "enabled": enabled }))
                .ip(client.ip_string()),
        )
        .await?;
    }
    tx.commit().await?;
    Ok(Json(AppsChanged {
        enabled: enabled.into_iter().map(str::to_owned).collect(),
    }))
}

/// Tắt app (chỉ chủ chuỗi). Dữ liệu giữ nguyên, bật lại bằng `install`.
/// App lõi → 409 `core_app`; app đang bật khác cần nó → 409 `app_required`. Đã tắt / chưa cài → 204.
#[utoipa::path(post, path = "/api/chains/{chain_id}/apps/{app_id}/disable", tag = "apps",
    params(("chain_id" = ChainId, Path), ("app_id" = String, Path)),
    responses((status = 204), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody), (status = 409, body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn disable_app(
    State(org): State<Org>,
    client: ClientInfo,
    ctx: ChainCtx,
    path: Result<Path<AppPath>, PathRejection>,
) -> ApiResult<StatusCode> {
    let app = app_path(org.catalog(), path)?;
    ctx.require_owner()?;
    if app.core {
        return Err(ApiError::conflict(
            "core_app",
            format!("{} là app lõi, không tắt được.", app.name),
        ));
    }
    let catalog = org.catalog();
    let mut tx = org.db().begin().await?;
    lock_chain(&mut tx, ctx.chain_id).await?;
    let current = stored(&mut tx, ctx.chain_id).await?;
    let enabled = |id: &str| {
        catalog.manifest(id).is_some_and(|m| m.core)
            || current.get(id).is_some_and(|(s, ..)| s == "enabled")
    };
    if !enabled(app.id) {
        return Ok(StatusCode::NO_CONTENT);
    }
    let needed_by = catalog.dependents(app.id, enabled);
    if !needed_by.is_empty() {
        return Err(ApiError::conflict(
            "app_required",
            format!("Phải tắt trước: {}.", names(&needed_by)),
        ));
    }
    sqlx::query(
        "UPDATE chain_apps SET status = 'disabled', changed_at = now() WHERE chain_id = $1 AND app_id = $2",
    )
    .bind(ctx.chain_id)
    .bind(app.id)
    .execute(&mut *tx)
    .await?;
    let install = InstallCtx {
        chain_id: ctx.chain_id,
        member_id: ctx.member_id,
    };
    catalog
        .app(app.id)
        .expect("đã kiểm")
        .on_disable(&mut tx, &install)
        .await?;
    for other in catalog.apps() {
        other
            .on_app_disabled(&mut tx, &install, catalog, app.id)
            .await?;
    }
    audit::record(
        &mut *tx,
        Event::new(Actor::Member(ctx.member_id.0), "app.disable")
            .chain(ctx.chain_id)
            .changes(json!({ "app": app.id }))
            .ip(client.ip_string()),
    )
    .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}
