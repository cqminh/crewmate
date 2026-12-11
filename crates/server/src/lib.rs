//! Ghép các crate thành 1 ứng dụng: router API, middleware bảo mật, OpenAPI, phục vụ web đã build.

use std::{net::SocketAddr, sync::Arc, time::Duration};

use axum::{
    Json, Router,
    extract::{ConnectInfo, DefaultBodyLimit, FromRef, Request, State},
    http::{HeaderMap, HeaderValue, Method, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::get,
};
use crewmate_agents::Agents;
use crewmate_ai::Ai;
use crewmate_apps::Catalog;
use crewmate_channels::Channels;
use crewmate_commerce::Commerce;
use crewmate_identity::{Access, ApiRouter, Identity, RouteInfo, resolve_principal};
use crewmate_inbox::Inbox;
use crewmate_inventory::Inventory;
use crewmate_kernel::{
    ApiError, ApiResult, Config, db, error::ErrorBody, events::Bus, http::ClientInfo,
};
use crewmate_knowledge::Knowledge;
use crewmate_org::{Org, resolve_chain};
use crewmate_posts::Posts;
use crewmate_threads::Threads;
use serde::Serialize;
use sqlx::{PgPool, migrate::Migrator};
use tower_http::{
    services::{ServeDir, ServeFile},
    timeout::TimeoutLayer,
    trace::TraceLayer,
};
use utoipa::{OpenApi, ToSchema};

/// Giới hạn thân request JSON (upload file sẽ có route riêng).
const BODY_LIMIT: usize = 1024 * 1024;

const CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; \
    img-src 'self' data: blob:; font-src 'self' data:; connect-src 'self'; object-src 'none'; \
    base-uri 'self'; form-action 'self'; frame-ancestors 'none'";

#[derive(Clone)]
pub struct AppState {
    pub db: PgPool,
    pub config: Arc<Config>,
    pub identity: Identity,
    pub org: Org,
    pub knowledge: Knowledge,
    pub ai: Ai,
    pub agents: Agents,
    pub threads: Threads,
    pub channels: Channels,
    pub inbox: Inbox,
    pub posts: Posts,
    pub commerce: Commerce,
    pub inventory: Inventory,
}

/// Mọi app + ngách của hệ thống. Thêm app = 1 dòng ở đây. Danh mục sai (thiếu app phụ thuộc,
/// phụ thuộc vòng, trùng menu…) → panic lúc khởi động.
pub fn catalog() -> Catalog {
    catalog_with(Vec::new())
}

/// Danh mục thật + `extra` (test thêm app giả).
pub fn catalog_with(extra: Vec<Arc<dyn crewmate_apps::App>>) -> Catalog {
    // Thứ tự = thứ tự menu trên thanh bên (app nghiệp vụ luôn được xếp trước app lõi).
    let apps = [
        crewmate_org::core_apps::apps(),
        crewmate_agents::apps(),
        crewmate_knowledge::apps(),
        crewmate_inbox::apps(),
        crewmate_channels::apps(),
        crewmate_posts::apps(),
        crewmate_org::core_apps::trailing_apps(),
        crewmate_commerce::apps(),
        crewmate_inventory::apps(),
        extra,
    ]
    .concat();
    let niches = [
        crewmate_org::core_apps::niches(),
        crewmate_commerce::niches(),
    ]
    .concat();
    Catalog::new(apps, niches)
}

impl AppState {
    pub fn new(db: PgPool, config: Config, identity: Identity) -> Self {
        Self::with_catalog(db, config, identity, catalog())
    }

    /// Như [`new`](Self::new) với danh mục app khác (test thêm app giả).
    pub fn with_catalog(db: PgPool, config: Config, identity: Identity, catalog: Catalog) -> Self {
        let catalog = Arc::new(catalog);
        let threads = Threads::new(db.clone(), Bus::new());
        let channels = Channels::new(db.clone(), &config);
        let ai = Ai::new(db.clone(), &config);
        let agents = Agents::new(db.clone(), catalog.clone(), threads.clone());
        Self {
            inbox: Inbox::new(
                db.clone(),
                channels.clone(),
                agents.clone(),
                ai.clone(),
                threads.bus().clone(),
            ),
            posts: Posts::new(db.clone(), channels.clone(), ai.clone()),
            org: Org::new(
                db.clone(),
                identity.mailer().clone(),
                identity.app_url().map(str::to_owned),
                catalog.clone(),
            ),
            agents,
            threads,
            knowledge: Knowledge::new(db.clone()),
            commerce: Commerce::new(db.clone()),
            inventory: Inventory::new(db.clone(), &config),
            channels,
            ai,
            db,
            config: Arc::new(config),
            identity,
        }
    }
}

impl AppState {
    /// Dựng lại Hộp thư khách / Đăng bài sau khi thay `channels`, `ai` hay `agents` (test dùng Zernio / LLM giả).
    pub fn rewire(mut self) -> Self {
        self.inbox = Inbox::new(
            self.db.clone(),
            self.channels.clone(),
            self.agents.clone(),
            self.ai.clone(),
            self.threads.bus().clone(),
        );
        self.posts = Posts::new(self.db.clone(), self.channels.clone(), self.ai.clone());
        self
    }
}

impl FromRef<AppState> for Inbox {
    fn from_ref(state: &AppState) -> Self {
        state.inbox.clone()
    }
}

impl FromRef<AppState> for Posts {
    fn from_ref(state: &AppState) -> Self {
        state.posts.clone()
    }
}

impl FromRef<AppState> for Commerce {
    fn from_ref(state: &AppState) -> Self {
        state.commerce.clone()
    }
}

impl FromRef<AppState> for Inventory {
    fn from_ref(state: &AppState) -> Self {
        state.inventory.clone()
    }
}

impl FromRef<AppState> for Identity {
    fn from_ref(state: &AppState) -> Self {
        state.identity.clone()
    }
}

impl FromRef<AppState> for Knowledge {
    fn from_ref(state: &AppState) -> Self {
        state.knowledge.clone()
    }
}

impl FromRef<AppState> for Ai {
    fn from_ref(state: &AppState) -> Self {
        state.ai.clone()
    }
}

impl FromRef<AppState> for Agents {
    fn from_ref(state: &AppState) -> Self {
        state.agents.clone()
    }
}

impl FromRef<AppState> for Threads {
    fn from_ref(state: &AppState) -> Self {
        state.threads.clone()
    }
}

impl FromRef<AppState> for Channels {
    fn from_ref(state: &AppState) -> Self {
        state.channels.clone()
    }
}

impl FromRef<AppState> for Org {
    fn from_ref(state: &AppState) -> Self {
        state.org.clone()
    }
}

/// Migration của mọi crate, theo thứ tự phụ thuộc.
pub fn migrators() -> [&'static Migrator; 13] {
    [
        &db::MIGRATOR,
        &crewmate_audit::MIGRATOR,
        &crewmate_identity::MIGRATOR,
        &crewmate_org::MIGRATOR,
        &crewmate_knowledge::MIGRATOR,
        &crewmate_ai::MIGRATOR,
        &crewmate_threads::MIGRATOR,
        &crewmate_agents::MIGRATOR,
        &crewmate_channels::MIGRATOR,
        &crewmate_inbox::MIGRATOR,
        &crewmate_posts::MIGRATOR,
        &crewmate_commerce::MIGRATOR,
        &crewmate_inventory::MIGRATOR,
    ]
}

pub async fn migrate(pool: &PgPool) -> anyhow::Result<()> {
    db::migrate(pool, &migrators()).await
}

#[derive(OpenApi)]
#[openapi(
    info(title = "Crewmate API", version = "0.1.0"),
    paths(health),
    components(schemas(Health, ErrorBody))
)]
struct ApiDoc;

/// Tài liệu OpenAPI của từng crate (gộp lại ở `openapi`; test kiểm tên schema không trùng giữa các crate).
pub fn openapi_parts() -> Vec<utoipa::openapi::OpenApi> {
    vec![
        ApiDoc::openapi(),
        crewmate_identity::ApiDoc::openapi(),
        crewmate_org::ApiDoc::openapi(),
        crewmate_knowledge::ApiDoc::openapi(),
        crewmate_ai::ApiDoc::openapi(),
        crewmate_agents::ApiDoc::openapi(),
        crewmate_threads::ApiDoc::openapi(),
        crewmate_channels::ApiDoc::openapi(),
        crewmate_inbox::ApiDoc::openapi(),
        crewmate_posts::ApiDoc::openapi(),
        crewmate_commerce::ApiDoc::openapi(),
        crewmate_inventory::ApiDoc::openapi(),
        crewmate_admin::ApiDoc::openapi(),
    ]
}

pub fn openapi() -> utoipa::openapi::OpenApi {
    let mut parts = openapi_parts().into_iter();
    let first = parts.next().expect("có ít nhất ApiDoc gốc");
    parts.fold(first, |doc, part| doc.merge_from(part))
}

pub fn openapi_json() -> String {
    openapi()
        .to_pretty_json()
        .expect("OpenAPI luôn chuyển được sang JSON")
}

/// Mọi route `/api`. Chỉ thêm được qua `ApiRouter::route` (bắt buộc khai báo mức bảo vệ).
fn api_routes() -> ApiRouter<AppState> {
    ApiRouter::new()
        .route("/health", Access::Public, get(health))
        .route(
            "/openapi.json",
            Access::Public,
            get(|| async { ([(header::CONTENT_TYPE, "application/json")], openapi_json()) }),
        )
        .merge(crewmate_identity::routes())
        .merge(crewmate_org::routes())
        .merge(crewmate_knowledge::routes())
        .merge(crewmate_ai::routes())
        .merge(crewmate_agents::routes())
        .merge(crewmate_threads::routes())
        .merge(crewmate_channels::routes())
        .merge(crewmate_inbox::routes())
        .merge(crewmate_posts::routes())
        .merge(crewmate_commerce::routes())
        .merge(crewmate_inventory::routes())
        .merge(crewmate_admin::routes())
}

/// Bảng route `/api` + mức bảo vệ (cho test kiểm mọi route đều có guard).
pub fn route_table() -> Vec<RouteInfo> {
    api_routes().routes().to_vec()
}

pub fn build_router(state: AppState) -> Router {
    let (api, _) = api_routes().into_parts();
    // Layer thêm sau bọc ngoài: kiểm Origin → đọc phiên → kiểm thành viên chuỗi → guard của route → handler.
    let api = api
        .fallback(|| async { ApiError::not_found() })
        .layer(middleware::from_fn_with_state(
            state.org.clone(),
            resolve_chain,
        ))
        .layer(middleware::from_fn_with_state(
            state.identity.clone(),
            resolve_principal,
        ))
        .layer(middleware::from_fn_with_state(
            state.config.clone(),
            check_origin,
        ))
        .layer(DefaultBodyLimit::max(BODY_LIMIT))
        .layer(middleware::from_fn(no_store));

    let mut app = Router::new().nest("/api", api);

    // Web đã build (production): file tĩnh, đường dẫn lạ thì trả index.html để router phía web xử lý.
    let dist = &state.config.web_dist;
    if dist.join("index.html").is_file() {
        let spa = ServeDir::new(dist).fallback(ServeFile::new(dist.join("index.html")));
        app = app.fallback_service(spa);
    }

    app.layer(middleware::from_fn_with_state(
        state.config.clone(),
        security_headers,
    ))
    .layer(middleware::from_fn_with_state(
        state.config.clone(),
        client_info,
    ))
    .layer(TimeoutLayer::with_status_code(
        StatusCode::REQUEST_TIMEOUT,
        Duration::from_secs(30),
    ))
    .layer(TraceLayer::new_for_http())
    .with_state(state)
}

/// Chống CSRF: request đổi dữ liệu phải có `Origin` đúng địa chỉ của app.
/// Production: đúng `PUBLIC_BASE_URL`. Dev: thêm trường hợp Origin trùng Host (Vite proxy, máy trong LAN).
/// Trừ webhook (`/webhooks/…`): bên ngoài gọi, không dùng cookie, xác thực bằng chữ ký.
async fn check_origin(State(config): State<Arc<Config>>, req: Request, next: Next) -> Response {
    if matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS)
        || is_webhook(req.uri().path())
    {
        return next.run(req).await;
    }
    if origin_allowed(&config, req.headers()) {
        next.run(req).await
    } else {
        ApiError::new(
            StatusCode::FORBIDDEN,
            "bad_origin",
            "Yêu cầu bị từ chối vì không gửi từ trang Crewmate.",
        )
        .into_response()
    }
}

fn is_webhook(path: &str) -> bool {
    path.strip_prefix("/api")
        .unwrap_or(path)
        .starts_with("/webhooks/")
}

fn origin_allowed(config: &Config, headers: &HeaderMap) -> bool {
    let Some(origin) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) else {
        return false;
    };
    if config.public_base_url.as_deref() == Some(origin) {
        return true;
    }
    if config.is_production() {
        return false;
    }
    headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|host| {
            origin == format!("http://{host}") || origin == format!("https://{host}")
        })
}

/// IP + trình duyệt của người gọi → `ClientInfo` trong request.
async fn client_info(State(config): State<Arc<Config>>, mut req: Request, next: Next) -> Response {
    let peer = req
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|c| c.0.ip());
    let forwarded = config
        .trust_proxy
        .then(|| {
            // Proxy (Caddy) nối IP thật vào cuối X-Forwarded-For; phần trước có thể do người gọi tự ghi.
            req.headers()
                .get("x-forwarded-for")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.rsplit(',').next())
                .and_then(|ip| ip.trim().parse().ok())
        })
        .flatten();
    let info = ClientInfo {
        ip: forwarded.or(peer),
        user_agent: req
            .headers()
            .get(header::USER_AGENT)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned),
    };
    req.extensions_mut().insert(info);
    next.run(req).await
}

async fn security_headers(State(config): State<Arc<Config>>, req: Request, next: Next) -> Response {
    let mut res = next.run(req).await;
    let h = res.headers_mut();
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(CSP),
    );
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    h.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("same-origin"),
    );
    h.insert(
        "cross-origin-opener-policy",
        HeaderValue::from_static("same-origin"),
    );
    if config.is_https() {
        h.insert(
            header::STRICT_TRANSPORT_SECURITY,
            HeaderValue::from_static("max-age=31536000; includeSubDomains"),
        );
    }
    res
}

/// Trả lời API không được lưu cache (có dữ liệu riêng của người dùng).
async fn no_store(req: Request, next: Next) -> Response {
    let mut res = next.run(req).await;
    res.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    res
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
