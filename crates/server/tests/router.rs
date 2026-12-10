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
    AppState::new(db, config, identity)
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

/// Client TS gom kiểu theo `operationId`: 2 handler trùng tên (vd `list_chains` của org và admin)
/// làm web nhận sai kiểu → mỗi thao tác phải có id riêng.
#[test]
fn openapi_operation_ids_are_unique() {
    let doc: serde_json::Value = serde_json::from_str(&crewmate_server::openapi_json()).unwrap();
    let mut seen = std::collections::HashMap::new();
    for (path, item) in doc["paths"].as_object().unwrap() {
        for (method, op) in item.as_object().unwrap() {
            let Some(id) = op["operationId"].as_str() else {
                continue;
            };
            if let Some(prev) = seen.insert(id.to_owned(), format!("{method} {path}")) {
                panic!("operationId {id} trùng: {prev} và {method} {path}");
            }
        }
    }
}

/// Hai crate khai báo cùng tên schema mà nội dung khác → OpenAPI gộp lặng lẽ giữ 1 bản, client TS sai kiểu.
#[test]
fn openapi_schema_names_are_unique() {
    let mut seen: std::collections::HashMap<String, (usize, serde_json::Value)> =
        Default::default();
    for (i, part) in crewmate_server::openapi_parts().into_iter().enumerate() {
        let Some(components) = part.components else {
            continue;
        };
        for (name, schema) in components.schemas {
            let json = serde_json::to_value(&schema).unwrap();
            if let Some((prev, prev_json)) = seen.get(&name) {
                assert!(
                    *prev_json == json,
                    "schema {name} trùng tên giữa ApiDoc thứ {prev} và {i} với nội dung khác"
                );
            } else {
                seen.insert(name, (i, json));
            }
        }
    }
}
