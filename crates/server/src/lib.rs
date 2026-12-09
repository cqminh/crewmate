//! Ghép các crate thành 1 ứng dụng: router API, OpenAPI, phục vụ web đã build.

use std::{sync::Arc, time::Duration};

use axum::{Json, Router, extract::State, http::StatusCode, routing::get};
use crewmate_kernel::{ApiResult, Config, error::ErrorBody};
use serde::Serialize;
use sqlx::PgPool;
use tower_http::{
    services::{ServeDir, ServeFile},
    timeout::TimeoutLayer,
    trace::TraceLayer,
};
use utoipa::{OpenApi, ToSchema};

#[derive(Clone)]
pub struct AppState {
    pub db: PgPool,
    pub config: Arc<Config>,
}

#[derive(OpenApi)]
#[openapi(
    info(title = "Crewmate API", version = "0.1.0"),
    paths(health),
    components(schemas(Health, ErrorBody))
)]
struct ApiDoc;

pub fn openapi_json() -> String {
    ApiDoc::openapi()
        .to_pretty_json()
        .expect("OpenAPI luôn chuyển được sang JSON")
}

pub fn build_router(state: AppState) -> Router {
    let api = Router::new()
        .route("/health", get(health))
        .route(
            "/openapi.json",
            get(|| async { ([("content-type", "application/json")], openapi_json()) }),
        )
        .fallback(|| async { crewmate_kernel::ApiError::not_found() });

    let mut app = Router::new().nest("/api", api);

    // Web đã build (production): file tĩnh, đường dẫn lạ thì trả index.html để router phía web xử lý.
    let dist = &state.config.web_dist;
    if dist.join("index.html").is_file() {
        let spa = ServeDir::new(dist).fallback(ServeFile::new(dist.join("index.html")));
        app = app.fallback_service(spa);
    }

    app.layer(TimeoutLayer::with_status_code(
        StatusCode::REQUEST_TIMEOUT,
        Duration::from_secs(30),
    ))
    .layer(TraceLayer::new_for_http())
    .with_state(state)
}

#[derive(Serialize, ToSchema)]
pub struct Health {
    /// `ok` khi server và Postgres đều chạy.
    pub status: &'static str,
    pub version: &'static str,
}

/// Kiểm tra server + Postgres.
#[utoipa::path(get, path = "/api/health", tag = "system", responses((status = 200, body = Health), (status = 500, body = ErrorBody)))]
async fn health(State(state): State<AppState>) -> ApiResult<Json<Health>> {
    sqlx::query_scalar::<_, i32>("SELECT 1")
        .fetch_one(&state.db)
        .await?;
    Ok(Json(Health {
        status: "ok",
        version: env!("CARGO_PKG_VERSION"),
    }))
}
