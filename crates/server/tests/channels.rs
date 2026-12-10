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

struct T {
    app: Router,
    zernio: Shared,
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
    let app = crewmate_server::build_router(state);
    let mut owner = Browser::new(&app);
    owner.signup(OWNER).await;
    let chain = owner.create_chain("Hoa Hồng Spa").await;
    T {
        app,
        zernio,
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
