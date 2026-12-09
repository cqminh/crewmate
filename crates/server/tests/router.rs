use std::sync::Arc;

use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use crewmate_identity::Identity;
use crewmate_kernel::{Config, mail::Mailer};
use crewmate_server::{AppState, build_router};
use http_body_util::BodyExt;
use sqlx::postgres::PgPoolOptions;
use tower::ServiceExt;

/// State không cần Postgres thật: pool chỉ kết nối khi có truy vấn.
fn state(web_dist: &str) -> AppState {
    let config = Config::from_lookup(|k| match k {
        "DATABASE_URL" => Some("postgres://none@127.0.0.1:1/none".into()),
        "WEB_DIST" => Some(web_dist.into()),
        _ => None,
    })
    .unwrap();
    let db = PgPoolOptions::new()
        .connect_lazy(&config.database_url)
        .unwrap();
    let identity = Identity::new(
        db.clone(),
        &config,
        Arc::new(Mailer::Log { show_body: false }),
    );
    AppState {
        db,
        config: Arc::new(config),
        identity,
    }
}

async fn get(app: axum::Router, uri: &str) -> (StatusCode, String) {
    let res = app
        .oneshot(Request::get(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = res.status();
    let body = res.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&body).into_owned())
}

#[tokio::test]
async fn unknown_api_route_is_json_404() {
    let (status, body) = get(build_router(state("không-có")), "/api/khong-co").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(body, r#"{"error":"not_found","message":"Không tìm thấy."}"#);
}

#[tokio::test]
async fn openapi_lists_health() {
    let (status, body) = get(build_router(state("không-có")), "/api/openapi.json").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains("/api/health"));
}

#[tokio::test]
async fn serves_built_web_with_spa_fallback() {
    let dir = std::env::temp_dir().join(format!("crewmate-web-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("index.html"), "<p>crewmate</p>").unwrap();
    let app = build_router(state(dir.to_str().unwrap()));

    let (status, body) = get(app.clone(), "/c/abc/team").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, "<p>crewmate</p>");

    // /api/* không bị trả nhầm index.html
    let (status, _) = get(app, "/api/khong-co").await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    std::fs::remove_dir_all(&dir).ok();
}
