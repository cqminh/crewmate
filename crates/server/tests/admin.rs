//! Test HTTP cho Admin (docs/09-core.md mục 11, 15). Cần Postgres dev đang chạy.

mod common;

use axum::http::StatusCode;
use common::*;
use serde_json::json;
use sqlx::PgPool;

const ADMIN: &str = "admin@crewmate.test";
const OWNER: &str = "chu@tiem.test";

async fn user_id(pool: &PgPool, email: &str) -> String {
    sqlx::query_scalar("SELECT id::text FROM users WHERE email = $1")
        .bind(email)
        .fetch_one(pool)
        .await
        .unwrap()
}

#[sqlx::test(migrations = false)]
async fn non_admins_get_404(pool: PgPool) {
    let app = app(pool.clone()).await;
    let mut anon = Browser::new(&app);
    let mut user = Browser::new(&app);
    user.signup(OWNER).await;
    let uid = user_id(&pool, OWNER).await;
    let chain = user.create_chain("Tiệm A").await;

    let gets = [
        "/api/admin/users".to_owned(),
        format!("/api/admin/users/{uid}"),
        "/api/admin/chains".to_owned(),
        "/api/admin/audit".to_owned(),
        "/api/admin/ai/settings".to_owned(),
        "/api/admin/ai/providers".to_owned(),
        "/api/admin/ai/usage".to_owned(),
    ];
    let posts = [
        format!("/api/admin/users/{uid}/lock"),
        format!("/api/admin/chains/{chain}/lock"),
        "/api/admin/ai/providers".to_owned(),
    ];
    for b in [&mut anon, &mut user] {
        for p in &gets {
            assert_eq!(b.get(p).await.status, StatusCode::NOT_FOUND, "{p}");
        }
        for p in &posts {
            assert_eq!(
                b.post(p, json!({})).await.status,
                StatusCode::NOT_FOUND,
                "{p}"
            );
        }
        let r = b.put("/api/admin/ai/settings", json!({})).await;
        assert_eq!(r.status, StatusCode::NOT_FOUND);
    }
    // Không có gì bị khoá.
    assert_eq!(
        user.get(&format!("/api/chains/{chain}")).await.status,
        StatusCode::OK
    );
}

#[sqlx::test(migrations = false)]
async fn admin_locks_and_unlocks_users(pool: PgPool) {
    let app = app(pool.clone()).await;
    let mut admin = admin_browser(&app, &pool, ADMIN).await;
    let mut owner = Browser::new(&app);
    owner.signup(OWNER).await;
    let chain = owner.create_chain("Tiệm Hoa Mai").await;
    let uid = user_id(&pool, OWNER).await;
    let admin_id = user_id(&pool, ADMIN).await;

    // Danh sách + tìm.
    let r = admin.get("/api/admin/users?q=chu@").await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["page"]["total"], 1);
    let u = &r.body["items"][0];
    assert_eq!(u["email"], OWNER);
    assert_eq!(u["owned_chains"], 1);
    assert_eq!(u["email_verified"], true);
    let r = admin.get("/api/admin/users").await;
    assert_eq!(r.body["page"]["total"], 2);
    // Ký tự đại diện trong ô tìm được hiểu là chữ thường.
    assert_eq!(
        admin.get("/api/admin/users?q=%25").await.body["page"]["total"],
        0
    );

    let r = admin.get(&format!("/api/admin/users/{uid}")).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.body["chains"][0]["chain_id"], chain.as_str());
    assert_eq!(r.body["chains"][0]["is_owner"], true);
    assert_eq!(
        admin.get("/api/admin/users/khong-phai-uuid").await.status,
        StatusCode::NOT_FOUND
    );

    // Không khoá chính mình / admin khác.
    let r = admin
        .post(&format!("/api/admin/users/{admin_id}/lock"), json!({}))
        .await;
    assert_eq!(r.code(), "cannot_lock_self");
    let mut admin2 = admin_browser(&app, &pool, "admin2@crewmate.test").await;
    let r = admin2
        .post(&format!("/api/admin/users/{admin_id}/lock"), json!({}))
        .await;
    assert_eq!(r.code(), "cannot_lock_admin");

    // Khoá → phiên cũ hết hiệu lực ngay, không đăng nhập được; chuỗi vẫn còn.
    let r = admin
        .post(&format!("/api/admin/users/{uid}/lock"), json!({}))
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{:?}", r.body);
    assert_eq!(owner.get("/api/me").await.status, StatusCode::UNAUTHORIZED);
    clear_limits(&pool).await;
    let r = owner.login(OWNER, PASSWORD).await;
    assert_eq!(r.code(), "account_locked");
    let status: String = sqlx::query_scalar("SELECT status FROM chains WHERE id = $1::uuid")
        .bind(&chain)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(status, "active");
    // Khoá lại lần nữa: không đổi gì.
    let r = admin
        .post(&format!("/api/admin/users/{uid}/lock"), json!({}))
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);

    // Mở → đăng nhập lại được.
    let r = admin
        .post(&format!("/api/admin/users/{uid}/unlock"), json!({}))
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    let r = owner.login(OWNER, PASSWORD).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);

    // Nhật ký admin: CLI cấp quyền (hệ thống) + khoá / mở (admin, đúng người làm).
    let r = admin.get("/api/admin/audit").await;
    assert_eq!(r.status, StatusCode::OK);
    let actions: Vec<&str> = r.body["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["action"].as_str().unwrap())
        .collect();
    assert_eq!(
        actions,
        [
            "admin.user.unlock",
            "admin.user.lock",
            "admin.grant",
            "admin.grant"
        ]
    );
    assert_eq!(r.body["items"][0]["actor_email"], ADMIN);
    assert_eq!(r.body["items"][0]["target_label"], OWNER);
    assert_eq!(r.body["items"][1]["changes"]["sessions_revoked"], 1);
}

#[sqlx::test(migrations = false)]
async fn admin_locks_chains(pool: PgPool) {
    let app = app(pool.clone()).await;
    let mut admin = admin_browser(&app, &pool, ADMIN).await;
    let mut owner = Browser::new(&app);
    owner.signup(OWNER).await;
    let chain = owner.create_chain("Tiệm Hoa Mai").await;
    let mut other = Browser::new(&app);
    other.signup("khac@tiem.test").await;
    other.create_chain("Tiệm Khác").await;

    let r = admin.get("/api/admin/chains?q=hoa%20mai").await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["page"]["total"], 1);
    let c = &r.body["items"][0];
    assert_eq!(c["owner_email"], OWNER);
    assert_eq!(c["niche_name"], "Khác");
    assert_eq!(c["branch_count"], 1);
    assert_eq!(c["member_count"], 1);
    assert_eq!(c["agent_count"], 0);
    assert_eq!(c["ai_calls_this_month"], 0);
    assert_eq!(c["status"], "active");
    assert_eq!(
        admin.get("/api/admin/chains").await.body["page"]["total"],
        2
    );

    let r = admin
        .post(&format!("/api/admin/chains/{chain}/lock"), json!({}))
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{:?}", r.body);
    let r = owner.get(&format!("/api/chains/{chain}")).await;
    assert_eq!(r.status, StatusCode::LOCKED);
    // Chủ chuỗi vẫn đăng nhập được, chỉ chuỗi bị khoá.
    assert_eq!(owner.get("/api/me").await.status, StatusCode::OK);

    let r = admin
        .post(&format!("/api/admin/chains/{chain}/unlock"), json!({}))
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    assert_eq!(
        owner.get(&format!("/api/chains/{chain}")).await.status,
        StatusCode::OK
    );

    // Chủ chuỗi thấy việc admin khoá / mở trong nhật ký chuỗi (không có tên admin).
    let r = owner
        .get(&format!("/api/chains/{chain}/audit?limit=2"))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["items"][0]["action"], "admin.chain.unlock");
    assert_eq!(r.body["items"][0]["actor_kind"], "admin");
    assert!(r.body["items"][0]["actor_name"].is_null());
    assert_eq!(r.body["items"][1]["action"], "admin.chain.lock");
    let before = r.body["next_before"].as_str().unwrap().to_owned();
    let r = owner
        .get(&format!("/api/chains/{chain}/audit?before={before}"))
        .await;
    assert_eq!(r.body["items"][0]["action"], "chain.create");
    assert!(r.body["next_before"].is_null());

    let r = admin
        .post(
            &format!("/api/admin/chains/{}/lock", new_request_id()),
            json!({}),
        )
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = false)]
async fn admin_sessions_are_short_and_need_reauth(pool: PgPool) {
    let app = app(pool.clone()).await;
    let mut admin = admin_browser(&app, &pool, ADMIN).await;
    let mut owner = Browser::new(&app);
    owner.signup(OWNER).await;
    let uid = user_id(&pool, OWNER).await;

    // Quá 15' kể từ lần nhập mật khẩu → phải nhập lại.
    sqlx::query("UPDATE sessions SET reauth_at = now() - interval '20 minutes'")
        .execute(&pool)
        .await
        .unwrap();
    let r = admin
        .post(&format!("/api/admin/users/{uid}/lock"), json!({}))
        .await;
    assert_eq!(r.code(), "reauth_required");
    let r = admin
        .post(
            &format!("/api/admin/chains/{}/lock", new_request_id()),
            json!({}),
        )
        .await;
    assert_eq!(r.code(), "reauth_required");

    // Admin không hoạt động 30' → hết phiên; người dùng thường thì chưa.
    sqlx::query("UPDATE sessions SET last_seen_at = now() - interval '31 minutes'")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(admin.get("/api/me").await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(owner.get("/api/me").await.status, StatusCode::OK);

    // Tối đa 12 giờ dù vẫn hoạt động.
    clear_limits(&pool).await;
    assert_eq!(admin.login(ADMIN, PASSWORD).await.status, StatusCode::OK);
    assert_eq!(admin.get("/api/me").await.status, StatusCode::OK);
    sqlx::query(
        "UPDATE sessions SET created_at = now() - interval '13 hours'
         WHERE user_id = (SELECT id FROM users WHERE email = $1)",
    )
    .bind(ADMIN)
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(admin.get("/api/me").await.status, StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrations = false)]
async fn cli_grant_and_revoke(pool: PgPool) {
    let app = app(pool.clone()).await;
    let set = crewmate_admin::cli::set_admin;
    assert!(set(&pool, "khong-co@x.test", true).await.is_err());
    assert!(set(&pool, "sai email", true).await.is_err());

    // Chưa xác minh email → không cấp.
    let mut b = Browser::new(&app);
    assert_eq!(b.register("moi@x.test").await.status, StatusCode::ACCEPTED);
    assert!(set(&pool, "moi@x.test", true).await.is_err());

    let mut admin = admin_browser(&app, &pool, ADMIN).await;
    assert!(
        set(&pool, " ADMIN@crewmate.test ", true)
            .await
            .unwrap()
            .contains("đã là")
    );
    assert_eq!(admin.get("/api/admin/users").await.status, StatusCode::OK);
    set(&pool, ADMIN, false).await.unwrap();
    // Quyền đọc từ DB mỗi request → thu quyền có hiệu lực ngay.
    assert_eq!(
        admin.get("/api/admin/users").await.status,
        StatusCode::NOT_FOUND
    );
}
