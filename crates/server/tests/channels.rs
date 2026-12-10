//! Kênh kết nối: thêm nhiều key Zernio, kết nối tự chọn key còn chỗ (hết chỗ → key kế), callback kiểm
//! đúng người + đúng profile, 1 trang chỉ thuộc 1 doanh nghiệp, webhook kiểm chữ ký + chống trùng,
//! mất kết nối, chỉ chủ doanh nghiệp quản lý, cách ly doanh nghiệp.
//!
//! Zernio giả = server HTTP nhỏ trong test (như `FakeLlm` của AI). Chạy thật vẫn gọi Zernio thật.
mod common;

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use axum::{
    Json, Router,
    body::Body,
    extract::{Path, Query, State},
    http::{HeaderMap, Method, Request, StatusCode, header},
    routing::get,
};
use common::*;
use crewmate_ai::{ChatResponse, FakeLlm, LlmClient, LlmError};
use crewmate_channels::{Channels, Zernio};
use hmac::{Hmac, Mac};
use serde_json::{Value, json};
use sha2::Sha256;
use sqlx::PgPool;
use tower::ServiceExt;

const OWNER: &str = "chu@kenh.test";
const LAN: &str = "lan@kenh.test";
const KEY_1: &str = "sk_test_key_mot_1111";
const KEY_2: &str = "sk_test_key_hai_2222";
const PUBLIC: &str = "https://crewmate.test";

// ---------- Zernio giả ----------

#[derive(Default)]
struct Workspace {
    profiles: Vec<Value>,
    /// Gói Free cũ: tạo quá số profile này → 402.
    max_profiles: Option<usize>,
    accounts: Vec<Value>,
    webhooks: Vec<Value>,
}

#[derive(Default)]
struct Fake {
    /// Key hợp lệ → workspace.
    workspaces: HashMap<String, Workspace>,
    /// Số tài khoản tối đa mỗi workspace (gói miễn phí).
    free: usize,
    /// redirect_url của lần xin link cấp quyền gần nhất + key đã dùng.
    /// redirect_url, key, profileId.
    last_connect: Option<(String, String, String)>,
    next: usize,
    /// Lời gọi gửi tin / trả lời bình luận / đăng bài: (đường dẫn, thân, Idempotency-Key).
    calls: Vec<(String, Value, Option<String>)>,
    /// Bài đã tạo bên Zernio.
    posts: Vec<Value>,
    /// `/analytics` (bài trên trang): đặt mã lỗi để giả Zernio báo lỗi.
    analytics_status: Option<StatusCode>,
}

type Shared = Arc<Mutex<Fake>>;

fn bearer(h: &HeaderMap) -> String {
    h.get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or_default()
        .to_owned()
}

type R = (StatusCode, Json<Value>);

fn denied() -> R {
    (
        StatusCode::UNAUTHORIZED,
        Json(json!({ "error": "Unauthorized" })),
    )
}

fn ok(v: Value) -> R {
    (StatusCode::OK, Json(v))
}

async fn webhooks(
    State(s): State<Shared>,
    h: HeaderMap,
    method: Method,
    Query(q): Query<HashMap<String, String>>,
    body: Option<Json<Value>>,
) -> R {
    let mut f = s.lock().unwrap();
    f.next += 1;
    let n = f.next;
    let Some(w) = f.workspaces.get_mut(&bearer(&h)) else {
        return denied();
    };
    match method {
        Method::GET => ok(json!({ "webhooks": w.webhooks })),
        Method::POST => {
            let mut hook = body.unwrap().0;
            hook["_id"] = json!(format!("wh{n}"));
            w.webhooks.push(hook.clone());
            ok(json!({ "webhook": hook }))
        }
        Method::PUT => {
            let b = body.unwrap().0;
            if let Some(hook) = w.webhooks.iter_mut().find(|x| x["_id"] == b["webhookId"]) {
                hook["url"] = b["url"].clone();
                hook["secret"] = b["secret"].clone();
            }
            ok(json!({ "webhook": b }))
        }
        _ => {
            let id = q.get("webhookId").cloned().unwrap_or_default();
            w.webhooks.retain(|x| x["_id"] != id.as_str());
            ok(json!({ "success": true }))
        }
    }
}

async fn profiles(
    State(s): State<Shared>,
    h: HeaderMap,
    method: Method,
    Query(q): Query<HashMap<String, String>>,
    body: Option<Json<Value>>,
) -> R {
    let mut f = s.lock().unwrap();
    f.next += 1;
    let n = f.next;
    let Some(w) = f.workspaces.get_mut(&bearer(&h)) else {
        return denied();
    };
    if method == Method::GET {
        let ext = q.get("externalId");
        let list: Vec<Value> = w
            .profiles
            .iter()
            .filter(|p| ext.is_none_or(|e| p["externalId"] == e.as_str()))
            .cloned()
            .collect();
        return ok(json!({ "profiles": list }));
    }
    if w.max_profiles.is_some_and(|m| w.profiles.len() >= m) {
        return (
            StatusCode::PAYMENT_REQUIRED,
            Json(json!({ "error": "Profile limit reached for your plan" })),
        );
    }
    let mut p = body.unwrap().0;
    p["_id"] = json!(format!("prof{n}"));
    w.profiles.push(p.clone());
    ok(json!({ "profile": p }))
}

async fn connect(
    State(s): State<Shared>,
    h: HeaderMap,
    Path(platform): Path<String>,
    Query(q): Query<HashMap<String, String>>,
) -> R {
    let mut f = s.lock().unwrap();
    let key = bearer(&h);
    let free = f.free;
    let Some(w) = f.workspaces.get(&key) else {
        return denied();
    };
    if w.accounts.len() >= free {
        return (
            StatusCode::PAYMENT_REQUIRED,
            Json(json!({ "code": "PAYMENT_REQUIRED", "error": "free tier" })),
        );
    }
    f.last_connect = Some((q["redirect_url"].clone(), key, q["profileId"].clone()));
    ok(
        json!({ "authUrl": format!("https://zernio.fake/oauth/{platform}?profile={}", q["profileId"]) }),
    )
}

async fn accounts(
    State(s): State<Shared>,
    h: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> R {
    let f = s.lock().unwrap();
    let Some(w) = f.workspaces.get(&bearer(&h)) else {
        return denied();
    };
    let list: Vec<Value> = w
        .accounts
        .iter()
        .filter(|a| {
            q.get("profileId")
                .is_none_or(|p| a["profileId"] == p.as_str())
        })
        .cloned()
        .collect();
    ok(json!({ "accounts": list }))
}

async fn account(
    State(s): State<Shared>,
    h: HeaderMap,
    method: Method,
    Path(id): Path<String>,
) -> R {
    let mut f = s.lock().unwrap();
    let Some(w) = f.workspaces.get_mut(&bearer(&h)) else {
        return denied();
    };
    let found = w.accounts.iter().position(|a| a["_id"] == id.as_str());
    match (method, found) {
        (_, None) => (StatusCode::NOT_FOUND, Json(json!({ "error": "not found" }))),
        (Method::DELETE, Some(i)) => {
            w.accounts.remove(i);
            ok(json!({ "success": true }))
        }
        (_, Some(i)) => ok(json!({ "account": w.accounts[i] })),
    }
}

/// Gửi tin, trả lời bình luận, nhắn riêng: ghi lại lời gọi, trả id mới.
async fn inbox_send(
    State(s): State<Shared>,
    h: HeaderMap,
    uri: axum::http::Uri,
    Json(body): Json<Value>,
) -> R {
    let mut f = s.lock().unwrap();
    if !f.workspaces.contains_key(&bearer(&h)) {
        return denied();
    }
    f.next += 1;
    let n = f.next;
    let idem = h
        .get("idempotency-key")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let path = uri.path().to_owned();
    f.calls.push((path.clone(), body, idem));
    if path.ends_with("/private-reply") {
        ok(json!({ "success": true, "messageId": format!("pr{n}") }))
    } else if path.starts_with("/inbox/comments/") {
        ok(json!({ "success": true, "data": { "commentId": format!("rc{n}") } }))
    } else {
        ok(json!({ "success": true, "data": { "messageId": format!("out{n}") } }))
    }
}

async fn posts_api(State(s): State<Shared>, h: HeaderMap, Json(body): Json<Value>) -> R {
    let mut f = s.lock().unwrap();
    if !f.workspaces.contains_key(&bearer(&h)) {
        return denied();
    }
    f.next += 1;
    let n = f.next;
    let idem = h
        .get("idempotency-key")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    f.calls.push(("/posts".into(), body.clone(), idem));
    let scheduled = body["scheduledFor"].is_string();
    let platforms: Vec<Value> = body["platforms"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            json!({ "platform": p["platform"], "accountId": { "_id": p["accountId"] },
                    "status": if scheduled { "pending" } else { "published" },
                    "platformPostUrl": if scheduled { Value::Null } else { json!(format!("https://facebook.com/p/{n}")) } })
        })
        .collect();
    let post = json!({ "_id": format!("zp{n}"), "status": if scheduled { "scheduled" } else { "published" },
                       "platforms": platforms });
    f.posts.push(post.clone());
    (StatusCode::CREATED, Json(json!({ "post": post })))
}

async fn post_one(State(s): State<Shared>, method: Method, Path(id): Path<String>) -> R {
    let mut f = s.lock().unwrap();
    let Some(i) = f.posts.iter().position(|p| p["_id"] == id.as_str()) else {
        return (StatusCode::NOT_FOUND, Json(json!({ "error": "not found" })));
    };
    if method == Method::DELETE {
        f.posts.remove(i);
        return ok(json!({ "success": true }));
    }
    ok(json!({ "post": f.posts[i] }))
}

/// Lịch sử hộp thư (tin / bình luận có từ trước khi nối) của trang `acc1`.
fn ago(hours: i64) -> String {
    (chrono::Utc::now() - chrono::Duration::hours(hours)).to_rfc3339()
}

async fn history_api(
    State(s): State<Shared>,
    h: HeaderMap,
    uri: axum::http::Uri,
    Query(q): Query<HashMap<String, String>>,
) -> R {
    let mut f = s.lock().unwrap();
    if !f.workspaces.contains_key(&bearer(&h)) {
        return denied();
    }
    let path = uri.path().to_owned();
    f.calls.push((format!("GET {path}"), json!(q), None));
    if q.get("accountId").map(String::as_str) != Some("acc1") {
        return ok(
            json!({ "data": [], "messages": [], "comments": [], "pagination": { "hasMore": false } }),
        );
    }
    match path.as_str() {
        "/inbox/conversations" => ok(json!({ "data": [
            { "id": "conv1", "accountId": "acc1", "platform": "facebook", "participantId": "u1",
              "participantName": "Chị Mai", "updatedTime": ago(1), "unreadCount": 1 },
            { "id": "conv9", "accountId": "acc1", "platform": "facebook", "participantId": "u9",
              "participantName": "Anh Cũ", "updatedTime": ago(24 * 60), "unreadCount": 0 },
            { "id": "conv-xua", "accountId": "acc1", "platform": "facebook", "participantId": "u8",
              "updatedTime": ago(24 * 400) }
        ], "pagination": { "hasMore": false, "nextCursor": null } })),
        "/inbox/conversations/conv1/messages" => ok(json!({ "messages": [
            { "id": "mid.2", "message": "Còn bó hồng không shop?", "direction": "incoming", "senderId": "u1",
              "createdAt": ago(1) },
            { "id": "mid.1", "message": "Dạ shop chào chị", "direction": "outgoing", "createdAt": ago(2) },
            { "id": "mid.0", "message": "Shop ơi", "direction": "incoming", "senderId": "u1", "createdAt": ago(3) }
        ] })),
        "/inbox/conversations/conv9/messages" => ok(json!({ "messages": [
            { "id": "mid.92", "message": "Cảm ơn chị đã mua hàng", "direction": "outgoing", "createdAt": ago(24 * 59) },
            { "id": "mid.91", "message": "Mình lấy 1 bó", "direction": "incoming", "senderId": "u9",
              "createdAt": ago(24 * 60) }
        ] })),
        "/inbox/comments" => ok(json!({ "data": [
            { "id": "post7", "accountId": "acc1", "content": "Hoa hồng Đà Lạt", "permalink": "https://facebook.com/p/7",
              "commentCount": 2 }
        ], "pagination": { "hasMore": false } })),
        "/inbox/comments/post7" => ok(json!({ "comments": [
            { "id": "c71", "message": "Giá sao shop?", "createdTime": ago(5), "from": { "id": "u5", "name": "Lan" },
              "replies": [ { "id": "c72", "message": "Dạ shop inbox chị ạ", "createdTime": ago(4),
                             "from": { "id": "page1", "isOwner": true } } ] },
            { "id": "c73", "message": "Bài ghim của trang", "createdTime": ago(6), "from": { "id": "page1", "isOwner": true } }
        ] })),
        _ => (StatusCode::NOT_FOUND, Json(json!({ "error": "not found" }))),
    }
}

/// Bài trên trang: 1 bài đăng thẳng trên Facebook + 1 bài qua Zernio cho 2 trang.
async fn analytics(
    State(s): State<Shared>,
    h: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> R {
    let mut f = s.lock().unwrap();
    if !f.workspaces.contains_key(&bearer(&h)) {
        return denied();
    }
    f.calls.push(("/analytics".into(), json!(q), None));
    if let Some(st) = f.analytics_status {
        return (st, Json(json!({ "error": "nope" })));
    }
    let acc = q.get("accountId").cloned().unwrap_or_default();
    ok(json!({ "posts": [
        { "_id": "ext1", "platform": "facebook", "content": "Bài đăng tay trên Facebook",
          "publishedAt": "2026-12-01T02:00:00Z", "platformPostUrl": "https://facebook.com/p/ext1",
          "analytics": { "likes": 7, "comments": 2 } },
        { "postId": "zp9", "content": "Bài qua Zernio", "platformAnalytics": [
            { "platform": "facebook", "accountId": "khac", "status": "published" },
            { "platform": "facebook", "accountId": acc, "status": "published",
              "publishedAt": "2026-11-30T02:00:00Z", "analytics": { "views": 50 } } ] }
    ], "pagination": { "page": 1, "pages": 1 } }))
}

/// Khởi động Zernio giả → (địa chỉ, trạng thái).
async fn fake_zernio() -> (String, Shared) {
    let mut fake = Fake {
        free: 2,
        ..Default::default()
    };
    fake.workspaces.insert(KEY_1.into(), Workspace::default());
    // Key 2: tài khoản Zernio gói Free cũ, đã đủ 2 profile (có profile mặc định) → không tạo thêm được.
    fake.workspaces.insert(
        KEY_2.into(),
        Workspace {
            profiles: vec![
                json!({ "_id": "prof_cu", "name": "Shop cũ", "isDefault": false }),
                json!({ "_id": "prof_default", "name": "Default", "isDefault": true }),
            ],
            max_profiles: Some(2),
            ..Workspace::default()
        },
    );
    let shared: Shared = Arc::new(Mutex::new(fake));
    let app = Router::new()
        .route(
            "/webhooks/settings",
            get(webhooks).post(webhooks).put(webhooks).delete(webhooks),
        )
        .route("/profiles", get(profiles).post(profiles))
        .route("/connect/{platform}", get(connect))
        .route("/accounts", get(accounts))
        .route("/accounts/{id}", get(account).delete(account))
        .route("/inbox/conversations", get(history_api))
        .route(
            "/inbox/conversations/{id}/messages",
            axum::routing::post(inbox_send).get(history_api),
        )
        .route("/inbox/comments", get(history_api))
        .route(
            "/inbox/comments/{post}",
            axum::routing::post(inbox_send).get(history_api),
        )
        .route(
            "/inbox/comments/{post}/{comment}/private-reply",
            axum::routing::post(inbox_send),
        )
        .route("/posts", axum::routing::post(posts_api))
        .route("/posts/{id}", get(post_one).delete(post_one))
        .route("/analytics", get(analytics))
        .with_state(shared.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (format!("http://{addr}"), shared)
}

impl Fake {
    /// Người dùng cấp quyền xong bên mạng xã hội: Zernio có thêm tài khoản trong profile vừa xin link.
    fn authorize(
        &mut self,
        platform: &str,
        account_id: &str,
        page_id: &str,
        name: &str,
    ) -> (String, String) {
        let (redirect, key, profile) = self.last_connect.clone().expect("chưa xin link cấp quyền");
        let w = self.workspaces.get_mut(&key).unwrap();
        w.accounts.retain(|a| a["_id"] != account_id);
        w.accounts.push(json!({
            "_id": account_id, "platform": platform, "profileId": { "_id": profile },
            "displayName": name, "username": name.to_lowercase(), "pageId": page_id, "isActive": true
        }));
        let path = redirect
            .strip_prefix(ORIGIN)
            .expect("redirect về địa chỉ web đang mở")
            .to_owned();
        (
            format!("{path}?connected={platform}&accountId={account_id}&profileId={profile}"),
            key,
        )
    }

    fn secret_of(&self, key: &str) -> String {
        self.workspaces[key].webhooks[0]["secret"]
            .as_str()
            .unwrap()
            .to_owned()
    }
}

// ---------- dựng app ----------

/// Lời tạo client LLM ghi lại: (base_url, key).
type Clients = Arc<Mutex<Vec<(String, Option<String>)>>>;

struct T {
    app: Router,
    st: crewmate_server::AppState,
    zernio: Shared,
    llm: Arc<FakeLlm>,
    /// Client LLM đã dựng: (địa chỉ, key).
    clients: Clients,
    owner: Browser,
    chain: String,
}

async fn setup(pool: &PgPool) -> T {
    let (base, zernio) = fake_zernio().await;
    let mut state = state(pool.clone(), true).await;
    state.channels = Channels::with_zernio(
        pool.clone(),
        state.config.cipher.clone(),
        Zernio::new(base),
        Some(PUBLIC.into()),
    );
    let llm = Arc::new(FakeLlm::default());
    let clients: Clients = Arc::default();
    let (l, c) = (llm.clone(), clients.clone());
    state.ai = state.ai.with_client_factory(Arc::new(move |cfg| {
        c.lock().unwrap().push((
            cfg.base_url.clone(),
            cfg.api_key.as_ref().map(|k| k.expose().to_owned()),
        ));
        l.clone() as Arc<dyn LlmClient>
    }));
    // AI hệ thống: Ollama tự host (không cần key).
    sqlx::query("UPDATE ai_providers SET base_url = 'http://localhost:11434'")
        .execute(pool)
        .await
        .unwrap();
    let state = state.rewire();
    let app = crewmate_server::build_router(state.clone());
    let mut owner = Browser::new(&app);
    owner.signup(OWNER).await;
    let chain = owner.create_chain("Hoa Hồng Spa").await;
    T {
        app,
        st: state,
        zernio,
        llm,
        clients,
        owner,
        chain,
    }
}

fn url(chain: &str, rest: &str) -> String {
    format!("/api/chains/{chain}/{rest}")
}

async fn add_key(b: &mut Browser, chain: &str, name: &str, key: &str) -> Res {
    b.post(
        &url(chain, "zernio-keys"),
        json!({ "name": name, "api_key": key }),
    )
    .await
}

fn platform<'a>(page: &'a Value, key: &str) -> &'a Value {
    page["platforms"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["key"] == key)
        .unwrap()
}

/// Bấm "Kết nối" rồi cấp quyền xong → trang Kênh kết nối sau khi quay về.
async fn connect_page(
    t: &mut T,
    platform_key: &str,
    account: &str,
    page_id: &str,
    name: &str,
) -> (String, String) {
    let r = t
        .owner
        .post(
            &url(&t.chain, "channels/connect"),
            json!({ "platform": platform_key }),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert!(
        r.body["url"]
            .as_str()
            .unwrap()
            .starts_with("https://zernio.fake/oauth/")
    );
    let (back, key) = t
        .zernio
        .lock()
        .unwrap()
        .authorize(platform_key, account, page_id, name);
    let r = t.owner.get(&back).await;
    assert_eq!(r.status, StatusCode::SEE_OTHER);
    (
        r.headers[header::LOCATION].to_str().unwrap().to_owned(),
        key,
    )
}

async fn send_webhook(app: &Router, key_id: &str, secret: &str, body: &Value) -> StatusCode {
    let raw = body.to_string();
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).unwrap();
    mac.update(raw.as_bytes());
    let sig: String = mac
        .finalize()
        .into_bytes()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    // Không có Origin, không cookie — như Zernio gọi.
    let req = Request::builder()
        .method(Method::POST)
        .uri(format!("/api/webhooks/zernio/{key_id}"))
        .header(header::CONTENT_TYPE, "application/json")
        .header("x-zernio-signature", sig)
        .body(Body::from(raw))
        .unwrap();
    app.clone().oneshot(req).await.unwrap().status()
}

// ---------- test ----------

#[sqlx::test(migrations = false)]
async fn keys_are_checked_encrypted_and_register_webhook(pool: PgPool) {
    let mut t = setup(&pool).await;
    let r = t.owner.get(&url(&t.chain, "channels")).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["can_manage"], true);
    assert_eq!(r.body["receiving_ready"], true);
    assert_eq!(platform(&r.body, "facebook")["available"], true);
    assert_eq!(platform(&r.body, "zalo")["available"], false);

    // Chưa có key → kết nối báo no_key.
    let r = t
        .owner
        .post(
            &url(&t.chain, "channels/connect"),
            json!({ "platform": "facebook" }),
        )
        .await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    assert_eq!(r.code(), "no_key");

    // Key sai → Zernio từ chối, không lưu.
    let r = add_key(&mut t.owner, &t.chain, "Sai", "sk_test_khong_hop_le").await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.code(), "invalid_key");

    let r = add_key(&mut t.owner, &t.chain, "Zernio 1", KEY_1).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    let k = &r.body["keys"][0];
    assert_eq!(k["key_hint"], "1111");
    assert_eq!(k["receiving"], true, "{k:?}");
    assert!(
        !r.body.to_string().contains(KEY_1),
        "key không bao giờ trả về web"
    );

    // Webhook đăng ký đúng URL riêng của key, secret do server sinh.
    let key_id = k["id"].as_str().unwrap().to_owned();
    {
        let z = t.zernio.lock().unwrap();
        let hook = &z.workspaces[KEY_1].webhooks[0];
        assert_eq!(
            hook["url"],
            format!("{PUBLIC}/api/webhooks/zernio/{key_id}")
        );
        assert!(hook["secret"].as_str().unwrap().len() >= 32);
    }
    // DB chỉ có bản mã.
    let stored: String = sqlx::query_scalar("SELECT key_enc FROM zernio_keys")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(!stored.contains(KEY_1));

    // Trùng key → 409.
    let r = add_key(&mut t.owner, &t.chain, "Lại", KEY_1).await;
    assert_eq!(r.code(), "duplicate_key");
}

#[sqlx::test(migrations = false)]
async fn connect_picks_key_with_room_and_saves_page(pool: PgPool) {
    let mut t = setup(&pool).await;
    add_key(&mut t.owner, &t.chain, "Zernio 1", KEY_1).await;

    let (back, key) = connect_page(&mut t, "facebook", "acc1", "page1", "Hoa Hồng Spa").await;
    assert_eq!(back, format!("/c/{}/channels?connected=facebook", t.chain));
    assert_eq!(key, KEY_1);
    let (_, key) = connect_page(&mut t, "instagram", "acc2", "ig2", "hoahong.spa").await;
    assert_eq!(key, KEY_1);

    // Key 1 đã đủ 2 kết nối miễn phí, chưa có key khác → báo thêm key.
    let r = t
        .owner
        .post(
            &url(&t.chain, "channels/connect"),
            json!({ "platform": "tiktok" }),
        )
        .await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    assert_eq!(r.code(), "no_capacity");

    // Thêm key 2 → kết nối tiếp tự dùng key 2. Key 2 không tạo thêm profile được (gói Free cũ)
    // → dùng profile mặc định có sẵn, không coi là hết chỗ.
    add_key(&mut t.owner, &t.chain, "Zernio 2", KEY_2).await;
    let (back, key) = connect_page(&mut t, "tiktok", "acc3", "tt3", "hoahongspa").await;
    assert_eq!(back, format!("/c/{}/channels?connected=tiktok", t.chain));
    assert_eq!(key, KEY_2);
    assert_eq!(t.zernio.lock().unwrap().workspaces[KEY_2].profiles.len(), 2);
    let (profile, full): (Option<String>, bool) = sqlx::query_as(
        "SELECT profile_id, full_at IS NOT NULL FROM zernio_keys WHERE name = 'Zernio 2'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(profile.as_deref(), Some("prof_default"));
    assert!(!full);

    let r = t.owner.get(&url(&t.chain, "channels")).await;
    let fb = &platform(&r.body, "facebook")["channels"][0];
    assert_eq!(fb["name"], "Hoa Hồng Spa");
    assert_eq!(fb["status"], "connected");
    assert_eq!(
        platform(&r.body, "tiktok")["channels"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let counts: Vec<i64> = r.body["keys"]
        .as_array()
        .unwrap()
        .iter()
        .map(|k| k["channel_count"].as_i64().unwrap())
        .collect();
    assert_eq!(counts, [2, 1]);

    // Ngắt Facebook: gỡ bên Zernio, kênh biến khỏi danh sách.
    let id = fb["id"].as_str().unwrap();
    let r = t
        .owner
        .delete(&url(&t.chain, &format!("channels/{id}")))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert!(
        platform(&r.body, "facebook")["channels"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert!(
        t.zernio.lock().unwrap().workspaces[KEY_1]
            .accounts
            .iter()
            .all(|a| a["_id"] != "acc1")
    );

    // Nối lại cùng Page → dùng lại dòng cũ (hội thoại cũ vẫn gắn kênh).
    connect_page(&mut t, "facebook", "acc1b", "page1", "Hoa Hồng Spa").await;
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM channels WHERE platform = 'facebook'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(rows, 1);

    // Nhật ký.
    let actions: Vec<String> = sqlx::query_scalar(
        "SELECT action FROM audit_log WHERE action LIKE 'channel.%' ORDER BY created_at",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert!(actions.contains(&"channel.connect".to_owned()));
    assert!(actions.contains(&"channel.disconnect".to_owned()));
}

#[sqlx::test(migrations = false)]
async fn callback_is_one_time_and_bound_to_user(pool: PgPool) {
    let mut t = setup(&pool).await;
    add_key(&mut t.owner, &t.chain, "Zernio 1", KEY_1).await;
    t.owner
        .post(
            &url(&t.chain, "channels/connect"),
            json!({ "platform": "facebook" }),
        )
        .await;
    let (back, _) = t
        .zernio
        .lock()
        .unwrap()
        .authorize("facebook", "acc1", "page1", "Trang A");

    // Chưa đăng nhập → trang đăng nhập, phiên kết nối còn nguyên.
    let r = Browser::new(&t.app).get(&back).await;
    assert_eq!(r.status, StatusCode::SEE_OTHER);
    assert_eq!(r.headers[header::LOCATION], "/login");

    // Người khác (đăng nhập) dùng link → bị bỏ qua, và link đã hỏng.
    let mut lan = Browser::new(&t.app);
    lan.signup(LAN).await;
    let r = lan.get(&back).await;
    assert_eq!(r.headers[header::LOCATION], "/");
    let r = t.owner.get(&back).await;
    assert_eq!(r.headers[header::LOCATION], "/");
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM channels")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(n, 0);

    // Người dùng huỷ bên mạng xã hội → báo lỗi, không lưu.
    t.owner
        .post(
            &url(&t.chain, "channels/connect"),
            json!({ "platform": "facebook" }),
        )
        .await;
    let redirect = t.zernio.lock().unwrap().last_connect.clone().unwrap().0;
    let path = redirect.strip_prefix(ORIGIN).unwrap();
    let r = t
        .owner
        .get(&format!(
            "{path}?error=access_denied&error_message=User%20cancelled"
        ))
        .await;
    let loc = r.headers[header::LOCATION].to_str().unwrap();
    assert!(
        loc.starts_with(&format!("/c/{}/channels?connect_error=", t.chain)),
        "{loc}"
    );
}

#[sqlx::test(migrations = false)]
async fn page_belongs_to_one_business(pool: PgPool) {
    let mut t = setup(&pool).await;
    add_key(&mut t.owner, &t.chain, "Zernio 1", KEY_1).await;
    connect_page(&mut t, "facebook", "acc1", "page1", "Trang chung").await;

    // Doanh nghiệp thứ 2 (dùng key 2) nối đúng Page đó → từ chối + gỡ bên Zernio.
    let chain2 = t.owner.create_chain("Tiệm thứ hai").await;
    add_key(&mut t.owner, &chain2, "Zernio 2", KEY_2).await;
    let first = std::mem::replace(&mut t.chain, chain2.clone());
    let (back, _) = connect_page(&mut t, "facebook", "acc9", "page1", "Trang chung").await;
    assert!(back.contains("connect_error="), "{back}");
    assert!(
        t.zernio.lock().unwrap().workspaces[KEY_2]
            .accounts
            .is_empty()
    );

    // Cách ly: doanh nghiệp 2 không thấy kênh / key của doanh nghiệp 1.
    let r = t.owner.get(&url(&chain2, "channels")).await;
    assert!(
        platform(&r.body, "facebook")["channels"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(r.body["keys"].as_array().unwrap().len(), 1);
    let fb1: String = sqlx::query_scalar("SELECT id::text FROM channels WHERE chain_id = $1::uuid")
        .bind(&first)
        .fetch_one(&pool)
        .await
        .unwrap();
    let r = t
        .owner
        .delete(&url(&chain2, &format!("channels/{fb1}")))
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = false)]
async fn existing_zernio_accounts_load_with_key(pool: PgPool) {
    let mut t = setup(&pool).await;
    // Workspace của key 1 đã có trang nối từ trước (ứng dụng khác, profile khác), chiếm đủ 2 chỗ.
    {
        let mut z = t.zernio.lock().unwrap();
        let w = z.workspaces.get_mut(KEY_1).unwrap();
        w.profiles
            .push(json!({ "_id": "prof_khac", "name": "Ứng dụng khác", "externalId": "x" }));
        w.accounts = vec![
            json!({ "_id": "fs1", "platform": "facebook", "profileId": { "_id": "prof_khac" },
                    "displayName": "Tiệm hoa Mặt trời", "platformUserId": "u1:page:p_mt",
                    "metadata": { "selectedPageId": "p_mt" }, "isActive": true }),
            json!({ "_id": "pin1", "platform": "pinterest", "profileId": { "_id": "prof_khac" },
                    "displayName": "Bảng ghim", "isActive": true }),
            json!({ "_id": "fs_off", "platform": "facebook", "profileId": { "_id": "prof_khac" },
                    "displayName": "Trang mất quyền", "pageId": "p_off", "isActive": false }),
        ];
    }

    // Thêm key → trang có sẵn hiện luôn là kênh đã kết nối (bỏ nền tảng chưa hỗ trợ + tài khoản mất kết nối).
    let r = add_key(&mut t.owner, &t.chain, "Zernio 1", KEY_1).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    let fb = platform(&r.body, "facebook")["channels"]
        .as_array()
        .unwrap();
    assert_eq!(fb.len(), 1, "{fb:?}");
    assert_eq!(fb[0]["name"], "Tiệm hoa Mặt trời");
    assert_eq!(fb[0]["status"], "connected");
    assert_eq!(r.body["keys"][0]["channel_count"], 1);
    let page_ref: String = sqlx::query_scalar("SELECT platform_ref FROM channels")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(page_ref, "p_mt");
    let r = t
        .owner
        .get(&url(&t.chain, "channels/zernio-accounts"))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert!(r.body["accounts"].as_array().unwrap().is_empty());
    let key_id = t.owner.get(&url(&t.chain, "channels")).await.body["keys"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();

    // Trang nối thẳng trên Zernio sau khi đã thêm key → thấy trong "Đã kết nối sẵn trên Zernio", dùng luôn.
    t.zernio
        .lock()
        .unwrap()
        .workspaces
        .get_mut(KEY_1)
        .unwrap()
        .accounts
        .push(
            json!({ "_id": "ig1", "platform": "instagram", "profileId": { "_id": "prof_khac" },
                "displayName": "hoa.mattroi", "platformUserId": "ig_mt", "isActive": true }),
        );
    let r = t
        .owner
        .get(&url(&t.chain, "channels/zernio-accounts"))
        .await;
    let list = r.body["accounts"].as_array().unwrap();
    assert_eq!(list.len(), 1, "{list:?}");
    assert_eq!(list[0]["account_id"], "ig1");
    assert_eq!(list[0]["key_name"], "Zernio 1");
    assert_eq!(list[0]["taken"], false);
    let r = t
        .owner
        .post(
            &url(&t.chain, "channels/use-existing"),
            json!({ "key_id": key_id, "account_id": "khong_co" }),
        )
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = t
        .owner
        .post(
            &url(&t.chain, "channels/use-existing"),
            json!({ "key_id": key_id, "account_id": "ig1" }),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(
        platform(&r.body, "instagram")["channels"][0]["name"],
        "hoa.mattroi"
    );

    // Doanh nghiệp khác cùng key: trang đã thuộc doanh nghiệp 1 → không nạp, không dùng được,
    // và không bị gỡ bên Zernio.
    let chain2 = t.owner.create_chain("Tiệm thứ hai").await;
    let r = add_key(&mut t.owner, &chain2, "Zernio 1", KEY_1).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert!(
        platform(&r.body, "facebook")["channels"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let r = t.owner.get(&url(&chain2, "channels/zernio-accounts")).await;
    let list = r.body["accounts"].as_array().unwrap();
    assert!(list.iter().all(|a| a["taken"] == true), "{list:?}");
    let key2 = list[0]["key_id"].as_str().unwrap().to_owned();
    let r = t
        .owner
        .post(
            &url(&chain2, "channels/use-existing"),
            json!({ "key_id": key2, "account_id": "fs1" }),
        )
        .await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    assert_eq!(r.code(), "cannot_use");
    assert!(
        t.zernio.lock().unwrap().workspaces[KEY_1]
            .accounts
            .iter()
            .any(|a| a["_id"] == "fs1")
    );
    // Key của doanh nghiệp 1 không dùng được ở doanh nghiệp 2.
    let r = t
        .owner
        .post(
            &url(&chain2, "channels/use-existing"),
            json!({ "key_id": key_id, "account_id": "fs1" }),
        )
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);

    // Gỡ là quyền của chủ: ngắt → gỡ bên Zernio, trống chỗ để kết nối trang khác.
    let fb_id: String =
        sqlx::query_scalar("SELECT id::text FROM channels WHERE account_id = 'fs1'")
            .fetch_one(&pool)
            .await
            .unwrap();
    let r = t
        .owner
        .delete(&url(&t.chain, &format!("channels/{fb_id}")))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert!(
        t.zernio.lock().unwrap().workspaces[KEY_1]
            .accounts
            .iter()
            .all(|a| a["_id"] != "fs1")
    );
}

#[sqlx::test(migrations = false)]
async fn only_owner_manages(pool: PgPool) {
    let mut t = setup(&pool).await;
    add_key(&mut t.owner, &t.chain, "Zernio 1", KEY_1).await;
    let mut lan = Browser::new(&t.app);
    lan.signup(LAN).await;
    sqlx::query(
        "INSERT INTO members (id, chain_id, kind, user_id, display_name, all_branches)
         SELECT gen_random_uuid(), $1::uuid, 'human', id, 'Lan', true FROM users WHERE email = $2",
    )
    .bind(&t.chain)
    .bind(LAN)
    .execute(&pool)
    .await
    .unwrap();
    // Chưa được giao menu → 403.
    assert_eq!(
        lan.get(&url(&t.chain, "channels")).await.status,
        StatusCode::FORBIDDEN
    );
    sqlx::query(
        "INSERT INTO member_permissions (chain_id, member_id, menu_key, level)
         SELECT chain_id, id, 'channels', 'view' FROM members WHERE display_name = 'Lan'",
    )
    .execute(&pool)
    .await
    .unwrap();
    let r = lan.get(&url(&t.chain, "channels")).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["can_manage"], false);
    assert!(
        r.body["keys"].as_array().unwrap().is_empty(),
        "nhân viên không thấy key"
    );
    let r = lan
        .post(
            &url(&t.chain, "channels/connect"),
            json!({ "platform": "facebook" }),
        )
        .await;
    assert_eq!(r.code(), "owner_only");
    let r = add_key(&mut lan, &t.chain, "Của Lan", KEY_2).await;
    assert_eq!(r.code(), "owner_only");
}

#[sqlx::test(migrations = false)]
async fn webhook_checks_signature_dedupes_and_marks_lost(pool: PgPool) {
    let mut t = setup(&pool).await;
    let r = add_key(&mut t.owner, &t.chain, "Zernio 1", KEY_1).await;
    let key_id = r.body["keys"][0]["id"].as_str().unwrap().to_owned();
    connect_page(&mut t, "facebook", "acc1", "page1", "Trang A").await;
    let secret = t.zernio.lock().unwrap().secret_of(KEY_1);

    let msg = json!({ "id": "ev1", "event": "message.received",
                      "account": { "accountId": "acc1", "platform": "facebook" },
                      "message": { "id": "m1", "text": "Còn hoa hồng không shop?" } });
    assert_eq!(
        send_webhook(&t.app, &key_id, "sai-secret", &msg).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        send_webhook(&t.app, &key_id, &secret, &msg).await,
        StatusCode::OK
    );
    assert_eq!(
        send_webhook(&t.app, &key_id, &secret, &msg).await,
        StatusCode::OK
    ); // gửi lại
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM channel_events WHERE state = 'pending'")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(n, 1, "trùng id chỉ lưu 1 lần");
    assert_eq!(
        send_webhook(
            &t.app,
            "0190a000-0000-7000-8000-000000000000",
            &secret,
            &msg
        )
        .await,
        StatusCode::NOT_FOUND
    );

    // Mạng xã hội báo mất kết nối → kênh báo lỗi trên trang.
    let lost =
        json!({ "id": "ev2", "event": "account.disconnected", "account": { "accountId": "acc1" } });
    assert_eq!(
        send_webhook(&t.app, &key_id, &secret, &lost).await,
        StatusCode::OK
    );
    let r = t.owner.get(&url(&t.chain, "channels")).await;
    let fb = &platform(&r.body, "facebook")["channels"][0];
    assert_eq!(fb["status"], "error");
    assert!(
        fb["status_detail"]
            .as_str()
            .unwrap()
            .contains("mất kết nối")
    );

    // Kết nối lại → hết lỗi.
    connect_page(&mut t, "facebook", "acc1", "page1", "Trang A").await;
    let r = t.owner.get(&url(&t.chain, "channels")).await;
    assert_eq!(
        platform(&r.body, "facebook")["channels"][0]["status"],
        "connected"
    );

    // Gỡ key: ngắt kênh bên Zernio + gỡ webhook.
    let r = t
        .owner
        .delete(&url(&t.chain, &format!("zernio-keys/{key_id}")))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert!(r.body["keys"].as_array().unwrap().is_empty());
    assert!(
        platform(&r.body, "facebook")["channels"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let z = t.zernio.lock().unwrap();
    assert!(z.workspaces[KEY_1].accounts.is_empty());
    assert!(z.workspaces[KEY_1].webhooks.is_empty());
}

// ---------- Hộp thư khách ----------

fn say(s: &str) -> Result<ChatResponse, LlmError> {
    Ok(ChatResponse::text(s))
}

/// Agent Trò chuyện đang chạy, tự chủ `autonomy`.
async fn chat_agent(t: &mut T, autonomy: &str) -> String {
    let r = t
        .owner
        .post(
            &url(&t.chain, "agents"),
            json!({
                "template_key": "core.chat",
                "settings": {
                    "display_name": "Mai", "persona": { "self_name": "em", "customer_term": "anh/chị",
                    "voice": "lễ phép", "samples": [] }, "knowledge_folder_ids": [], "autonomy": autonomy,
                    "daily_limit": null, "monthly_limit": null, "schedule": null
                },
                "access": { "all_branches": true, "branch_ids": [], "permissions": [], "supervisor_id": null,
                            "autonomy_cap": "auto", "daily_limit_cap": null, "monthly_limit_cap": null }
            }),
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{:?}", r.body);
    let id = r.body["id"].as_str().unwrap().to_owned();
    let r = t
        .owner
        .post(&url(&t.chain, &format!("agents/{id}/enable")), json!({}))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    id
}

/// Thêm key + nối 1 trang Facebook → (key_id, secret webhook, channel_id).
async fn fb_page(t: &mut T) -> (String, String, String) {
    let r = add_key(&mut t.owner, &t.chain, "Zernio 1", KEY_1).await;
    let key_id = r.body["keys"][0]["id"].as_str().unwrap().to_owned();
    connect_page(t, "facebook", "acc1", "page1", "Tiệm Hoa A").await;
    let secret = t.zernio.lock().unwrap().secret_of(KEY_1);
    let r = t.owner.get(&url(&t.chain, "channels")).await;
    let channel = platform(&r.body, "facebook")["channels"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    (key_id, secret, channel)
}

fn customer_msg(ev: &str, conv: &str, mid: &str, text: &str) -> Value {
    json!({ "id": ev, "event": "message.received",
            "account": { "accountId": "acc1", "platform": "facebook" },
            "conversation": { "id": conv, "participantId": "u1", "participantName": "Chị Mai" },
            "message": { "id": mid, "platformMessageId": mid, "conversationId": conv, "platform": "facebook",
                         "text": text, "sender": { "id": "u1", "name": "Chị Mai" } } })
}

fn calls(t: &T, prefix: &str) -> Vec<(String, Value, Option<String>)> {
    t.zernio
        .lock()
        .unwrap()
        .calls
        .iter()
        .filter(|c| c.0.starts_with(prefix))
        .cloned()
        .collect()
}

#[sqlx::test(migrations = false)]
async fn inbox_receives_messages_and_agent_replies(pool: PgPool) {
    let mut t = setup(&pool).await;
    let (key_id, secret, channel) = fb_page(&mut t).await;
    let agent = chat_agent(&mut t, "auto").await;
    let r = t
        .owner
        .put(
            &url(&t.chain, &format!("inbox/agents/{channel}")),
            json!({ "agent_id": agent }),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["channels"][0]["agent_id"], agent.as_str());

    // Khách nhắn 2 tin liền → agent trả lời 1 lần cho cả cụm.
    for (ev, mid, text) in [
        ("e1", "m1", "Shop ơi"),
        ("e2", "m2", "Còn hoa hồng đỏ không?"),
    ] {
        assert_eq!(
            send_webhook(
                &t.app,
                &key_id,
                &secret,
                &customer_msg(ev, "conv1", mid, text)
            )
            .await,
            StatusCode::OK
        );
    }
    t.llm.push(say("Dạ còn ạ, anh/chị cần bao nhiêu bông?"));
    t.st.inbox.run_once().await.unwrap();
    let req = &t.llm.requests()[0];
    let last = format!("{:?}", req.messages.last().unwrap());
    assert!(
        last.contains("Shop ơi") && last.contains("hoa hồng đỏ"),
        "{last}"
    );

    let r = t.owner.get(&url(&t.chain, "conversations")).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    let list = r.body["items"].as_array().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["contact_name"], "Chị Mai");
    assert_eq!(list[0]["unread"], 2);
    let conv = list[0]["id"].as_str().unwrap().to_owned();
    let sent = calls(&t, "/inbox/conversations/conv1/messages");
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].1["accountId"], "acc1");
    assert_eq!(
        sent[0].1["message"],
        "Dạ còn ạ, anh/chị cần bao nhiêu bông?"
    );
    assert!(sent[0].2.is_some(), "có Idempotency-Key");

    // Zernio báo lại tin mình vừa gửi → không ghi trùng.
    let echo = json!({ "id": "e3", "event": "message.sent", "account": { "accountId": "acc1" },
        "conversation": { "id": "conv1", "participantId": "u1" },
        "message": { "id": "x", "platformMessageId": "fb_out_1", "conversationId": "conv1", "sentVia": "api",
                     "text": "Dạ còn ạ, anh/chị cần bao nhiêu bông?" } });
    send_webhook(&t.app, &key_id, &secret, &echo).await;
    t.st.inbox.run_once().await.unwrap();
    let r = t
        .owner
        .get(&url(&t.chain, &format!("conversations/{conv}")))
        .await;
    let msgs = r.body["messages"].as_array().unwrap();
    assert_eq!(msgs.len(), 3, "{msgs:?}");
    assert_eq!(msgs[2]["author"], "agent");
    assert_eq!(msgs[2]["author_name"], "Mai");
    assert_eq!(msgs[2]["status"], "sent");
    assert_eq!(r.body["window"], "open");
    assert_eq!(r.body["agent"]["name"], "Mai");

    // Người trả lời tay → agent dừng ở cuộc này; gửi lại cùng id không gửi 2 lần.
    let cid = uuid::Uuid::now_v7().to_string();
    for _ in 0..2 {
        let r = t
            .owner
            .post(
                &url(&t.chain, &format!("conversations/{conv}/messages")),
                json!({ "client_id": cid, "text": "Shop gửi mẫu nhé" }),
            )
            .await;
        assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
        assert_eq!(r.body["conversation"]["bot_paused"], true);
        assert_eq!(r.body["conversation"]["unread"], 0);
    }
    assert_eq!(calls(&t, "/inbox/conversations/conv1/messages").len(), 2);

    // Khách nhắn tiếp: agent đang dừng → không gọi AI.
    send_webhook(
        &t.app,
        &key_id,
        &secret,
        &customer_msg("e4", "conv1", "m4", "Dạ 10 bông"),
    )
    .await;
    t.st.inbox.run_once().await.unwrap();
    assert_eq!(t.llm.requests().len(), 1);

    // Bật lại agent + tin cũ hơn 24 giờ → agent không tự gửi, để nháp; duyệt (sửa) → gửi thẻ HUMAN_AGENT.
    let r = t
        .owner
        .patch(
            &url(&t.chain, &format!("conversations/{conv}")),
            json!({ "bot_paused": false }),
        )
        .await;
    assert_eq!(r.body["conversation"]["bot_paused"], false);
    send_webhook(
        &t.app,
        &key_id,
        &secret,
        &customer_msg("e5", "conv1", "m5", "Giao chiều nay được không?"),
    )
    .await;
    t.st.inbox.run_once().await.unwrap(); // hẹn agent… (đã chạy trong run_once)
    // run_once đã cho agent chạy nhưng kịch bản AI trống → lỗi → cần người.
    let r = t
        .owner
        .get(&url(&t.chain, &format!("conversations/{conv}")))
        .await;
    assert_eq!(r.body["conversation"]["needs_human"], true);
    sqlx::query(
        "UPDATE conversations SET last_customer_at = now() - interval '30 hours', needs_human = false",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("UPDATE conversations SET reply_due_at = now(), reply_batch_start = now()")
        .execute(&pool)
        .await
        .unwrap();
    t.llm.push(say("Dạ chiều nay giao được ạ"));
    t.st.inbox.run_once().await.unwrap();
    let r = t
        .owner
        .get(&url(&t.chain, &format!("conversations/{conv}")))
        .await;
    assert_eq!(r.body["window"], "human_only");
    assert_eq!(r.body["conversation"]["has_draft"], true);
    let draft = r.body["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["status"] == "draft")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let r = t
        .owner
        .post(
            &url(
                &t.chain,
                &format!("conversations/{conv}/messages/{draft}/approve"),
            ),
            json!({ "text": "Dạ chiều nay 4h shop giao ạ" }),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["conversation"]["has_draft"], false);
    let sent = calls(&t, "/inbox/conversations/conv1/messages");
    let last = &sent.last().unwrap().1;
    assert_eq!(last["message"], "Dạ chiều nay 4h shop giao ạ");
    assert_eq!(last["messageTag"], "HUMAN_AGENT");

    // Quá 7 ngày → không nhắn được.
    sqlx::query("UPDATE conversations SET last_customer_at = now() - interval '8 days'")
        .execute(&pool)
        .await
        .unwrap();
    let r = t
        .owner
        .post(
            &url(&t.chain, &format!("conversations/{conv}/messages")),
            json!({ "client_id": uuid::Uuid::now_v7(), "text": "Alo" }),
        )
        .await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    assert_eq!(r.code(), "window_closed");

    // Trang gõ tay trong Facebook → ghi là của trang, agent dừng.
    sqlx::query("UPDATE conversations SET bot_paused = false, last_customer_at = now()")
        .execute(&pool)
        .await
        .unwrap();
    let typed = json!({ "id": "e6", "event": "message.sent", "account": { "accountId": "acc1" },
        "conversation": { "id": "conv1", "participantId": "u1" },
        "message": { "id": "y", "platformMessageId": "fb_typed", "conversationId": "conv1", "sentVia": "human",
                     "text": "Chủ shop gõ" } });
    send_webhook(&t.app, &key_id, &secret, &typed).await;
    t.st.inbox.run_once().await.unwrap();
    let r = t
        .owner
        .get(&url(&t.chain, &format!("conversations/{conv}")))
        .await;
    assert_eq!(r.body["conversation"]["bot_paused"], true);
    assert_eq!(r.body["bot_paused_reason"], "page_reply");
    assert!(
        r.body["messages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["author"] == "page" && m["text"] == "Chủ shop gõ")
    );

    // Doanh nghiệp khác không thấy; nhân viên không có quyền → 403.
    let mut other = Browser::new(&t.app);
    other.signup("khac@kenh.test").await;
    let chain_b = other.create_chain("Shop khác").await;
    let r = other
        .get(&format!("/api/chains/{chain_b}/conversations/{conv}"))
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = other.get(&url(&t.chain, "conversations")).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = other
        .get(&format!("/api/chains/{chain_b}/conversations"))
        .await;
    assert_eq!(r.body["items"].as_array().unwrap().len(), 0);
}

#[sqlx::test(migrations = false)]
async fn inbox_comments_reply_and_private_reply(pool: PgPool) {
    let mut t = setup(&pool).await;
    let (key_id, secret, _) = fb_page(&mut t).await;
    let comment = json!({ "id": "c-ev1", "event": "comment.received", "account": { "accountId": "acc1" },
        "comment": { "id": "cm1", "platformPostId": "post1", "text": "Giá bó này bao nhiêu?",
                     "author": { "id": "u9", "name": "Anh Tú" }, "platform": "facebook" },
        "post": { "platformPostId": "post1", "content": "Bó hồng 20/11", "permalink": "https://facebook.com/post1" } });
    send_webhook(&t.app, &key_id, &secret, &comment).await;
    t.st.inbox.run_once().await.unwrap();
    let r = t.owner.get(&url(&t.chain, "conversations")).await;
    let item = &r.body["items"][0];
    assert_eq!(item["kind"], "comment");
    let conv = item["id"].as_str().unwrap().to_owned();
    let r = t
        .owner
        .get(&url(&t.chain, &format!("conversations/{conv}")))
        .await;
    assert_eq!(r.body["post_text"], "Bó hồng 20/11");

    let r = t
        .owner
        .post(
            &url(&t.chain, &format!("conversations/{conv}/messages")),
            json!({ "client_id": uuid::Uuid::now_v7(), "text": "Shop nhắn riêng anh nhé" }),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    let c = calls(&t, "/inbox/comments/post1");
    assert_eq!(c[0].1["commentId"], "cm1");

    let pr_path = url(&t.chain, &format!("conversations/{conv}/private-reply"));
    let pr_body = || json!({ "client_id": uuid::Uuid::now_v7(), "text": "Bó này 450k ạ" });
    let r = t.owner.post(&pr_path, pr_body()).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["private_replied"], true);
    assert_eq!(
        calls(&t, "/inbox/comments/post1/cm1/private-reply").len(),
        1
    );
    let r = t.owner.post(&pr_path, pr_body()).await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    assert_eq!(r.code(), "already_replied");

    // Khách trả lời dưới bình luận → cùng cuộc.
    let reply = json!({ "id": "c-ev2", "event": "comment.received", "account": { "accountId": "acc1" },
        "comment": { "id": "cm2", "platformPostId": "post1", "parentCommentId": "cm1", "text": "Ok shop",
                     "author": { "id": "u9", "name": "Anh Tú" } } });
    send_webhook(&t.app, &key_id, &secret, &reply).await;
    t.st.inbox.run_once().await.unwrap();
    let r = t.owner.get(&url(&t.chain, "conversations")).await;
    assert_eq!(r.body["items"].as_array().unwrap().len(), 1);
}

// ---------- Tin cũ (có từ trước khi nối) ----------

#[sqlx::test(migrations = false)]
async fn inbox_imports_history_once_without_agent(pool: PgPool) {
    let mut t = setup(&pool).await;
    let (key_id, secret, channel) = fb_page(&mut t).await;
    // Tin mới đến qua webhook trước khi lấy lịch sử: không được trùng.
    send_webhook(
        &t.app,
        &key_id,
        &secret,
        &customer_msg("ev1", "conv1", "mid.2", "Còn bó hồng không shop?"),
    )
    .await;
    t.st.inbox.run_once().await.unwrap();
    t.st.inbox.import_history_now().await.unwrap();

    let r = t
        .owner
        .get(&url(&t.chain, "conversations?status=all"))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    let h = &r.body["history"][0];
    assert_eq!(h["status"], "done", "{h:?}");
    assert_eq!(h["channel_id"], channel.as_str());
    let items = r.body["items"].as_array().unwrap();
    assert_eq!(
        items.len(),
        3,
        "conv1, conv9, bình luận c71 (cuộc quá 180 ngày bỏ qua): {items:?}"
    );
    let find = |name: &str| {
        items
            .iter()
            .find(|c| c["contact_name"] == name)
            .unwrap()
            .clone()
    };

    // conv1: 3 tin, mid.2 không trùng, tin trang gõ trước đây không làm bot dừng, không hẹn agent trả lời.
    let c1 = find("Chị Mai");
    let d = t
        .owner
        .get(&url(
            &t.chain,
            &format!("conversations/{}", c1["id"].as_str().unwrap()),
        ))
        .await;
    let msgs = d.body["messages"].as_array().unwrap();
    assert_eq!(msgs.len(), 3, "{msgs:?}");
    assert_eq!(
        msgs.iter()
            .filter(|m| m["text"] == "Còn bó hồng không shop?")
            .count(),
        1
    );
    assert_eq!(d.body["conversation"]["bot_paused"], false, "{:?}", d.body);
    let due: i64 =
        sqlx::query_scalar("SELECT count(*) FROM conversations WHERE reply_due_at IS NOT NULL")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(due, 0, "tin cũ không hẹn agent trả lời");

    // conv9 (2 tháng trước, tin cuối của trang) → đã xong, không chưa đọc; giờ tin cuối là giờ thật.
    let c9 = find("Anh Cũ");
    assert_eq!(c9["status"], "done");
    assert_eq!(c9["unread"], 0);
    let age = chrono::Utc::now()
        - chrono::DateTime::parse_from_rfc3339(c9["last_message_at"].as_str().unwrap())
            .unwrap()
            .with_timezone(&chrono::Utc);
    assert!(age.num_days() >= 58, "{c9:?}");

    // Bình luận: 1 cuộc (bình luận của trang không thành cuộc), trả lời của trang nằm chung.
    let cm = find("Lan");
    assert_eq!(cm["kind"], "comment");
    let d = t
        .owner
        .get(&url(
            &t.chain,
            &format!("conversations/{}", cm["id"].as_str().unwrap()),
        ))
        .await;
    assert_eq!(
        d.body["messages"].as_array().unwrap().len(),
        2,
        "{:?}",
        d.body
    );

    // Lấy lại: không nhân đôi tin.
    let before: i64 = sqlx::query_scalar("SELECT count(*) FROM conversation_messages")
        .fetch_one(&pool)
        .await
        .unwrap();
    let r = t
        .owner
        .post(
            &url(&t.chain, &format!("inbox/history/{channel}")),
            json!({}),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body[0]["status"], "pending");
    let r = t
        .owner
        .post(
            &url(&t.chain, &format!("inbox/history/{channel}")),
            json!({}),
        )
        .await;
    assert_eq!(r.code(), "history_running");
    t.st.inbox.import_history_now().await.unwrap();
    let after: i64 = sqlx::query_scalar("SELECT count(*) FROM conversation_messages")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(before, after);

    // Doanh nghiệp khác không đụng được kênh này.
    let mut other = Browser::new(&t.app);
    other.signup("khac4@kenh.test").await;
    let chain_b = other.create_chain("Shop khác").await;
    let r = other
        .post(
            &format!("/api/chains/{chain_b}/inbox/history/{channel}"),
            json!({}),
        )
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = other
        .get(&format!("/api/chains/{chain_b}/conversations?status=all"))
        .await;
    assert_eq!(r.body["items"].as_array().unwrap().len(), 0);
    assert_eq!(r.body["history"].as_array().unwrap().len(), 0);
}

// ---------- Đăng bài ----------

#[sqlx::test(migrations = false)]
async fn posts_publish_schedule_cancel(pool: PgPool) {
    let mut t = setup(&pool).await;
    let (_, _, channel) = fb_page(&mut t).await;
    let r = t.owner.get(&url(&t.chain, "posts")).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["channels"][0]["id"], channel.as_str());

    let cid = uuid::Uuid::now_v7().to_string();
    for _ in 0..2 {
        let r = t
            .owner
            .post(
                &url(&t.chain, "posts"),
                json!({ "client_id": cid, "content": "Hoa hồng mới về 🌹", "channel_ids": [channel],
                        "media": [{ "type": "image", "url": "https://cdn.zernio.com/a.jpg" }] }),
            )
            .await;
        assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
        assert_eq!(r.body["status"], "published");
        assert!(
            r.body["targets"][0]["url"]
                .as_str()
                .unwrap()
                .starts_with("https://facebook.com/p/")
        );
    }
    let made = calls(&t, "/posts");
    assert_eq!(made.len(), 1, "gửi lại cùng id không đăng 2 lần");
    assert_eq!(made[0].1["publishNow"], true);
    assert_eq!(made[0].1["platforms"][0]["accountId"], "acc1");
    assert_eq!(
        made[0].1["mediaItems"][0]["url"],
        "https://cdn.zernio.com/a.jpg"
    );

    // Ảnh không phải https, giờ hẹn quá sát → 400.
    let bad = t
        .owner
        .post(
            &url(&t.chain, "posts"),
            json!({ "client_id": uuid::Uuid::now_v7(), "content": "x", "channel_ids": [channel],
                    "media": [{ "type": "image", "url": "http://cdn/a.jpg" }] }),
        )
        .await;
    assert_eq!(bad.status, StatusCode::BAD_REQUEST);
    let soon = (chrono::Utc::now() + chrono::Duration::minutes(1)).to_rfc3339();
    let bad = t
        .owner
        .post(
            &url(&t.chain, "posts"),
            json!({ "client_id": uuid::Uuid::now_v7(), "content": "x", "channel_ids": [channel], "scheduled_for": soon }),
        )
        .await;
    assert_eq!(bad.code(), "invalid_schedule");

    // Hẹn giờ rồi huỷ.
    let later = (chrono::Utc::now() + chrono::Duration::hours(3)).to_rfc3339();
    let r = t
        .owner
        .post(
            &url(&t.chain, "posts"),
            json!({ "client_id": uuid::Uuid::now_v7(), "content": "Sáng mai mở bán", "channel_ids": [channel],
                    "scheduled_for": later }),
        )
        .await;
    assert_eq!(r.body["status"], "scheduled", "{:?}", r.body);
    assert!(calls(&t, "/posts").last().unwrap().1["scheduledFor"].is_string());
    let id = r.body["id"].as_str().unwrap().to_owned();
    let r = t.owner.delete(&url(&t.chain, &format!("posts/{id}"))).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["status"], "cancelled");
    assert_eq!(
        t.zernio.lock().unwrap().posts.len(),
        1,
        "bài hẹn giờ đã xoá bên Zernio"
    );
    let r = t.owner.delete(&url(&t.chain, &format!("posts/{id}"))).await;
    assert_eq!(r.code(), "not_scheduled");

    // AI viết giúp.
    t.llm.push(say("🌹 Hoa hồng Đà Lạt mới về! #hoatuoi"));
    let r = t
        .owner
        .post(
            &url(&t.chain, "posts/ai-write"),
            json!({ "brief": "hoa hồng mới về" }),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert!(r.body["content"].as_str().unwrap().contains("Hoa hồng"));

    // Doanh nghiệp khác không đăng được lên trang này.
    let mut other = Browser::new(&t.app);
    other.signup("khac2@kenh.test").await;
    let chain_b = other.create_chain("Shop khác").await;
    let r = other
        .post(
            &format!("/api/chains/{chain_b}/posts"),
            json!({ "client_id": uuid::Uuid::now_v7(), "content": "x", "channel_ids": [channel] }),
        )
        .await;
    assert_eq!(r.code(), "invalid_channel");
    let r = other.get(&format!("/api/chains/{chain_b}/posts")).await;
    assert_eq!(r.body["items"].as_array().unwrap().len(), 0);
}

#[sqlx::test(migrations = false)]
async fn page_posts_read_from_zernio_with_cache(pool: PgPool) {
    let mut t = setup(&pool).await;
    let (_, _, channel) = fb_page(&mut t).await;
    let path = |extra: &str| {
        url(
            &t.chain,
            &format!("posts/page-posts?channel_id={channel}{extra}"),
        )
    };

    let r = t.owner.get(&path("")).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    let items = r.body["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["content"], "Bài đăng tay trên Facebook");
    assert_eq!(items[0]["metrics"]["likes"], 7);
    assert_eq!(items[0]["url"], "https://facebook.com/p/ext1");
    assert_eq!(items[1]["metrics"]["views"], 50);
    assert_eq!(r.body["has_more"], false);
    let made = calls(&t, "/analytics");
    assert_eq!(made.len(), 1);
    assert_eq!(made[0].1["accountId"], "acc1");
    assert_eq!(made[0].1["platform"], "facebook");

    // Lần 2 (kể cả bấm làm mới ngay) lấy từ bộ nhớ, không gọi lại Zernio.
    t.owner.get(&path("")).await;
    t.owner.get(&path("&refresh=true")).await;
    assert_eq!(calls(&t, "/analytics").len(), 1);

    // Zernio lỗi ở trang chưa giữ tạm → câu lỗi rõ ràng.
    t.zernio.lock().unwrap().analytics_status = Some(StatusCode::PAYMENT_REQUIRED);
    let r = t.owner.get(&path("&page=2")).await;
    assert_eq!(r.code(), "analytics_unavailable");
    t.zernio.lock().unwrap().analytics_status = Some(StatusCode::INTERNAL_SERVER_ERROR);
    let r = t.owner.get(&path("&page=2")).await;
    assert_eq!(r.status, StatusCode::BAD_GATEWAY);
    let r = t.owner.get(&path("&page=0")).await;
    assert_eq!(r.code(), "invalid_query");

    // Doanh nghiệp khác không đọc được bài của trang này.
    let mut other = Browser::new(&t.app);
    other.signup("khac3@kenh.test").await;
    let chain_b = other.create_chain("Shop khác").await;
    let r = other
        .get(&format!(
            "/api/chains/{chain_b}/posts/page-posts?channel_id={channel}"
        ))
        .await;
    assert_eq!(r.code(), "invalid_channel");
    let r = other.get(&path("")).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
}

// ---------- Key AI riêng ----------

#[sqlx::test(migrations = false)]
async fn own_ai_providers_rotate_keys_and_skip_system_limit(pool: PgPool) {
    let mut t = setup(&pool).await;
    let base = url(&t.chain, "ai/providers");
    let r = t.owner.get(&base).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["providers"], json!([]));
    assert_eq!(r.body["fixed_base_url"], true);

    // Loại chính thức: địa chỉ tự nhập bị bỏ qua (chống SSRF), luôn dùng địa chỉ chính thức.
    let r = t
        .owner
        .post(
            &base,
            json!({ "kind": "openai", "name": "OpenAI", "base_url": "http://169.254.169.254", "model": "gpt-x" }),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(
        r.body["providers"][0]["base_url"],
        "https://api.openai.com/v1"
    );
    let openai = r.body["providers"][0]["id"].as_str().unwrap().to_owned();
    // "Tương thích OpenAI" tự nhập địa chỉ (dev cho http), dùng trước OpenAI.
    let r = t
        .owner
        .post(
            &base,
            json!({ "kind": "openai_compatible", "name": "DeepSeek", "base_url": "http://localhost:8000/v1",
                    "model": "m1" }),
        )
        .await;
    let own = r.body["providers"][1]["id"].as_str().unwrap().to_owned();
    let r = t
        .owner
        .post(&format!("{base}/{own}/move"), json!({ "direction": "up" }))
        .await;
    assert_eq!(r.body["providers"][0]["id"], own.as_str());
    for (label, key) in [("Key 1", "sk-own-11111111"), ("Key 2", "sk-own-22222222")] {
        let r = t
            .owner
            .post(
                &format!("{base}/{own}/keys"),
                json!({ "label": label, "api_key": key }),
            )
            .await;
        assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    }
    assert_eq!(r_keys(&t.owner.get(&base).await.body, 0), ["1111", "2222"]);
    assert!(
        !t.owner.get(&base).await.body.to_string().contains("sk-own"),
        "không trả key về web"
    );
    t.llm.push(say("OK"));
    let r = t.owner.post(&format!("{base}/{own}/test"), json!({})).await;
    assert_eq!(r.body["ok"], true, "{:?}", r.body);

    // AI hệ thống tắt + hết hạn mức → doanh nghiệp có key riêng vẫn chạy; key xoay vòng, sai key → key kế.
    sqlx::query("UPDATE ai_settings SET enabled = false, monthly_limit = 1")
        .execute(&pool)
        .await
        .unwrap();
    let write = async |t: &mut T| {
        t.owner
            .post(
                &url(&t.chain, "posts/ai-write"),
                json!({ "brief": "khai trương" }),
            )
            .await
    };
    let local = "http://localhost:8000/v1".to_owned();
    t.clients.lock().unwrap().clear();
    t.llm.push(say("Bài 1"));
    assert_eq!(write(&mut t).await.status, StatusCode::OK);
    t.llm.push(Err(crewmate_ai::LlmError {
        status: Some(401),
        message: "sai key".into(),
    }));
    t.llm.push(say("Bài 2"));
    assert_eq!(write(&mut t).await.status, StatusCode::OK);
    // Mỗi lượt dựng client cho mọi key riêng theo thứ tự thử: lượt 2 bắt đầu bằng key 2 (lâu chưa dùng hơn),
    // key 2 sai → key 1 trả lời (lỗi ghi vào key 2).
    let k1 = (local.clone(), Some("sk-own-11111111".to_owned()));
    let k2 = (local.clone(), Some("sk-own-22222222".to_owned()));
    assert_eq!(
        t.clients.lock().unwrap().as_slice(),
        &[k1.clone(), k2.clone(), k2, k1]
    );
    let page = t.owner.get(&base).await.body;
    assert!(
        page["providers"][0]["keys"][1]["last_error"]
            .as_str()
            .unwrap()
            .contains("sai key")
    );
    let (byok, calls): (bool, i64) =
        sqlx::query_as("SELECT byok, calls FROM ai_usage WHERE chain_id = $1::uuid")
            .bind(&t.chain)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(byok);
    assert_eq!(calls, 3);
    // Lượng dùng theo key riêng gắn doanh nghiệp (báo cáo của admin bỏ qua).
    let own_rows: i64 =
        sqlx::query_scalar("SELECT count(*) FROM ai_provider_usage WHERE chain_id = $1::uuid")
            .bind(&t.chain)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(own_rows > 0);

    // Người ngoài: không thấy; doanh nghiệp khác không đụng được nhà cung cấp này qua doanh nghiệp của mình.
    let mut other = Browser::new(&t.app);
    other.signup("khac3@kenh.test").await;
    assert_eq!(other.get(&base).await.status, StatusCode::NOT_FOUND);
    let chain_b = other.create_chain("Shop khác").await;
    let r = other
        .delete(&format!("/api/chains/{chain_b}/ai/providers/{own}"))
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = other
        .get(&format!("/api/chains/{chain_b}/ai/providers"))
        .await;
    assert_eq!(r.body["providers"], json!([]));

    // Tắt hết nhà cung cấp riêng → về AI hệ thống (đang tắt).
    let r = t
        .owner
        .put(
            &format!("{base}/{own}"),
            json!({ "name": "DeepSeek", "base_url": "http://localhost:8000/v1", "model": "m1", "enabled": false }),
        )
        .await;
    assert_eq!(r.body["providers"][0]["enabled"], false, "{:?}", r.body);
    assert_eq!(write(&mut t).await.code(), "ai_unavailable");
    let _ = openai;
}

fn r_keys(page: &serde_json::Value, i: usize) -> Vec<String> {
    page["providers"][i]["keys"]
        .as_array()
        .unwrap()
        .iter()
        .map(|k| k["key_hint"].as_str().unwrap().to_owned())
        .collect()
}
