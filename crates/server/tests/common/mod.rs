//! Phần dùng chung cho test HTTP: app thật trên DB test, "trình duyệt" giữ cookie + gửi Origin.
#![allow(dead_code)]

use std::sync::Arc;

use axum::{
    Router,
    body::Body,
    http::{HeaderMap, Method, Request, StatusCode, header},
};
use crewmate_identity::Identity;
use crewmate_kernel::{Config, mail::Mailer};
use crewmate_server::{AppState, build_router, migrate};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;

pub const ORIGIN: &str = "http://localhost:5173";
pub const HOST: &str = "localhost:5173";
pub const CODE: &str = "123456";
pub const PASSWORD: &str = "hoa-hong-do-2026";

/// Khoá mã hoá của test (32 byte toàn số 7).
pub const TEST_KEYS: &str = "1:BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc=";

pub async fn app(pool: PgPool) -> Router {
    build_router(state(pool, true).await)
}

/// State của app trên DB test; `with_keys` = có `TOKEN_ENCRYPTION_KEYS`.
pub async fn state(pool: PgPool, with_keys: bool) -> AppState {
    state_with_catalog(pool, with_keys, crewmate_server::catalog()).await
}

/// Như [`state`] với danh mục app khác (thêm app giả).
pub async fn state_with_catalog(
    pool: PgPool,
    with_keys: bool,
    catalog: crewmate_apps::Catalog,
) -> AppState {
    migrate(&pool).await.unwrap();
    let config = Config::from_lookup(|k| match k {
        "DATABASE_URL" => Some("postgres://khong-dung".into()),
        "DEV_EMAIL_CODE" => Some(CODE.into()),
        "TOKEN_ENCRYPTION_KEYS" if with_keys => Some(TEST_KEYS.into()),
        _ => None,
    })
    .unwrap();
    let mailer = Arc::new(Mailer::from_config(&config));
    let identity = Identity::new(pool.clone(), &config, mailer);
    AppState::with_catalog(pool, config, identity, catalog)
}

/// Đăng ký + cấp quyền admin (như lệnh CLI) → trình duyệt của admin.
pub async fn admin_browser(app: &Router, pool: &PgPool, email: &str) -> Browser {
    let mut b = Browser::new(app);
    b.signup(email).await;
    crewmate_admin::cli::set_admin(pool, email, true)
        .await
        .unwrap();
    b
}

/// 1 trình duyệt: tự gửi Origin/Host như trình duyệt thật, giữ cookie phiên.
#[derive(Clone)]
pub struct Browser {
    pub app: Router,
    pub cookie: Option<String>,
    pub origin: Option<&'static str>,
}

pub struct Res {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Value,
}

impl Res {
    pub fn code(&self) -> &str {
        self.body["error"].as_str().unwrap_or_default()
    }
}

impl Browser {
    pub fn new(app: &Router) -> Self {
        Self {
            app: app.clone(),
            cookie: None,
            origin: Some(ORIGIN),
        }
    }

    pub async fn call(&mut self, method: Method, path: &str, body: Option<Value>) -> Res {
        let mut req = Request::builder()
            .method(method)
            .uri(path)
            .header(header::HOST, HOST)
            .header(header::USER_AGENT, "test-browser");
        if let Some(origin) = self.origin {
            req = req.header(header::ORIGIN, origin);
        }
        if let Some(c) = &self.cookie {
            req = req.header(header::COOKIE, c);
        }
        let req = match body {
            Some(b) => req
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(b.to_string())),
            None => req.body(Body::empty()),
        }
        .unwrap();
        let res = self.app.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let headers = res.headers().clone();
        if let Some(set) = headers.get(header::SET_COOKIE) {
            let pair = set.to_str().unwrap().split(';').next().unwrap().to_owned();
            self.cookie = if pair.ends_with('=') {
                None
            } else {
                Some(pair)
            };
        }
        let bytes = res.into_body().collect().await.unwrap().to_bytes();
        let body = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        Res {
            status,
            headers,
            body,
        }
    }

    /// Mở luồng (SSE) bằng phiên hiện tại: trả response chưa đọc thân, để test đọc dần từng khung.
    pub async fn open_stream(&self, path: &str) -> axum::response::Response {
        let mut req = Request::builder()
            .method(Method::GET)
            .uri(path)
            .header(header::HOST, HOST)
            .header(header::USER_AGENT, "test-browser");
        if let Some(c) = &self.cookie {
            req = req.header(header::COOKIE, c);
        }
        self.app
            .clone()
            .oneshot(req.body(Body::empty()).unwrap())
            .await
            .unwrap()
    }

    pub async fn get(&mut self, path: &str) -> Res {
        self.call(Method::GET, path, None).await
    }

    pub async fn post(&mut self, path: &str, body: Value) -> Res {
        self.call(Method::POST, path, Some(body)).await
    }

    pub async fn patch(&mut self, path: &str, body: Value) -> Res {
        self.call(Method::PATCH, path, Some(body)).await
    }

    pub async fn put(&mut self, path: &str, body: Value) -> Res {
        self.call(Method::PUT, path, Some(body)).await
    }

    pub async fn delete(&mut self, path: &str) -> Res {
        self.call(Method::DELETE, path, None).await
    }

    /// Tạo chuỗi (ngách "Khác", 1 chi nhánh) → id chuỗi.
    pub async fn create_chain(&mut self, name: &str) -> String {
        let r = self
            .post("/api/chains", chain_input(name, &new_request_id()))
            .await;
        assert_eq!(r.status, StatusCode::CREATED, "{:?}", r.body);
        r.body["id"].as_str().unwrap().to_owned()
    }

    pub async fn register(&mut self, email: &str) -> Res {
        self.post(
            "/api/auth/register",
            json!({ "email": email, "name": "Chủ tiệm", "password": PASSWORD }),
        )
        .await
    }

    pub async fn verify(&mut self, email: &str, code: &str) -> Res {
        self.post("/api/auth/verify", json!({ "email": email, "code": code }))
            .await
    }

    pub async fn login(&mut self, email: &str, password: &str) -> Res {
        self.post(
            "/api/auth/login",
            json!({ "email": email, "password": password }),
        )
        .await
    }

    /// Đăng ký + xác minh → đã đăng nhập.
    pub async fn signup(&mut self, email: &str) {
        assert_eq!(self.register(email).await.status, StatusCode::ACCEPTED);
        let r = self.verify(email, CODE).await;
        assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    }
}

/// Bỏ các bộ đếm tần suất (để 1 test làm nhiều bước với cùng email mà không phải chờ 60 giây).
pub async fn clear_limits(pool: &PgPool) {
    sqlx::query("DELETE FROM rate_limits")
        .execute(pool)
        .await
        .unwrap();
}

/// Thân request tạo chuỗi hợp lệ.
pub fn chain_input(name: &str, request_id: &str) -> Value {
    json!({
        "request_id": request_id,
        "name": name,
        "phone": "0901 234 567",
        "niche_key": "other",
        "branch": { "name": format!("{name} - Quận 1"), "address": "1 Lê Lợi, Quận 1" },
    })
}

/// UUID ngẫu nhiên (dạng chữ) cho `request_id`.
pub fn new_request_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(1);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos() as u64;
    format!(
        "{:08x}-{:04x}-7000-8000-{:012x}",
        (t >> 32) as u32,
        (t >> 16) as u16,
        n
    )
}
