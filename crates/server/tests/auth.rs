//! Test tài khoản + bảo mật API qua HTTP (router thật, Postgres thật — mỗi test 1 DB riêng do `sqlx::test` tạo).
//! Cần Postgres dev đang chạy (`npm run db:up`). Đặc tả: `docs/09-core.md` mục 15.

mod common;

use axum::http::{Method, StatusCode, header};
use common::*;
use crewmate_identity::Access;
use crewmate_server::{openapi, route_table};
use serde_json::json;
use sqlx::PgPool;

#[sqlx::test(migrations = false)]
async fn register_verify_login_logout(pool: PgPool) {
    let app = app(pool).await;
    let mut b = Browser::new(&app);

    let r = b.register("An@Example.vn").await;
    assert_eq!(r.status, StatusCode::ACCEPTED);
    assert!(b.cookie.is_none(), "đăng ký chưa đăng nhập");

    // Chưa xác minh: mật khẩu đúng vẫn chưa vào được.
    let r = b.login("an@example.vn", PASSWORD).await;
    assert_eq!(
        (r.status, r.code()),
        (StatusCode::FORBIDDEN, "email_unverified")
    );

    let r = b.verify("an@example.vn", "000000").await;
    assert_eq!(
        (r.status, r.code()),
        (StatusCode::BAD_REQUEST, "invalid_code")
    );

    let r = b.verify("an@example.vn", CODE).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.body["user"]["email"], "an@example.vn");
    assert_eq!(r.body["user"]["email_verified"], true);
    let set = r.headers[header::SET_COOKIE].to_str().unwrap();
    assert!(set.starts_with("cm_sid=") && set.contains("HttpOnly") && set.contains("SameSite=Lax"));

    // Mã đã dùng không dùng lại được.
    let mut other = Browser::new(&app);
    assert_eq!(
        other.verify("an@example.vn", CODE).await.status,
        StatusCode::BAD_REQUEST
    );

    let r = b.get("/api/me").await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.body["user"]["name"], "Chủ tiệm");
    assert_eq!(r.headers[header::CACHE_CONTROL], "no-store");

    let old_cookie = b.cookie.clone();
    assert_eq!(
        b.post("/api/auth/logout", json!({})).await.status,
        StatusCode::NO_CONTENT
    );
    assert!(b.cookie.is_none());
    // Token cũ bị huỷ ở server, không chỉ xoá cookie.
    b.cookie = old_cookie;
    assert_eq!(b.get("/api/me").await.status, StatusCode::UNAUTHORIZED);

    let r = b.login("an@example.vn", "sai-mat-khau-roi").await;
    assert_eq!(
        (r.status, r.code()),
        (StatusCode::BAD_REQUEST, "invalid_credentials")
    );
    let r = b.login(" AN@example.vn ", PASSWORD).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(b.get("/api/me").await.status, StatusCode::OK);
}

#[sqlx::test(migrations = false)]
async fn login_rotates_session_token(pool: PgPool) {
    let app = app(pool).await;
    let mut b = Browser::new(&app);
    b.signup("an@example.vn").await;
    let first = b.cookie.clone();
    assert_eq!(
        b.login("an@example.vn", PASSWORD).await.status,
        StatusCode::OK
    );
    assert_ne!(b.cookie, first, "đăng nhập phải cấp token mới");
    let mut stale = Browser::new(&app);
    stale.cookie = first;
    assert_eq!(stale.get("/api/me").await.status, StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrations = false)]
async fn no_email_enumeration(pool: PgPool) {
    let app = app(pool.clone()).await;
    let mut b = Browser::new(&app);
    b.signup("an@example.vn").await;
    clear_limits(&pool).await;

    // Đăng ký với email đã có vs email mới: cùng mã trạng thái + cùng nội dung.
    let existing = Browser::new(&app).register("an@example.vn").await;
    let fresh = Browser::new(&app).register("moi@example.vn").await;
    assert_eq!(existing.status, fresh.status);
    assert_eq!(existing.body, fresh.body);

    // Quên mật khẩu: email có vs không có.
    let existing = Browser::new(&app)
        .post("/api/auth/forgot", json!({ "email": "an@example.vn" }))
        .await;
    let unknown = Browser::new(&app)
        .post("/api/auth/forgot", json!({ "email": "khongco@example.vn" }))
        .await;
    assert_eq!(existing.status, StatusCode::ACCEPTED);
    assert_eq!(existing.status, unknown.status);
    assert_eq!(existing.body, unknown.body);

    // Đăng nhập: sai mật khẩu vs email không tồn tại → cùng câu.
    let wrong = Browser::new(&app)
        .login("an@example.vn", "sai-mat-khau-1")
        .await;
    let unknown = Browser::new(&app)
        .login("khongco@example.vn", "sai-mat-khau-1")
        .await;
    assert_eq!(wrong.status, unknown.status);
    assert_eq!(wrong.body, unknown.body);

    // Đăng ký lại email đã xác minh không đổi được mật khẩu của chủ email.
    assert_eq!(
        b.login("an@example.vn", PASSWORD).await.status,
        StatusCode::OK
    );
}

#[sqlx::test(migrations = false)]
async fn unverified_registration_can_be_overwritten_only_via_email(pool: PgPool) {
    let app = app(pool.clone()).await;
    // Kẻ xấu đăng ký trước bằng email của người khác, đặt mật khẩu của họ.
    let mut attacker = Browser::new(&app);
    attacker
        .post(
            "/api/auth/register",
            json!({ "email": "nannhan@example.vn", "name": "X", "password": "mat-khau-ke-xau" }),
        )
        .await;
    clear_limits(&pool).await;
    // Chủ email thật đăng ký lại → mật khẩu của chủ email thắng, mật khẩu kẻ xấu hết dùng.
    let mut owner = Browser::new(&app);
    owner.signup("nannhan@example.vn").await;
    assert_eq!(
        attacker
            .login("nannhan@example.vn", "mat-khau-ke-xau")
            .await
            .status,
        StatusCode::BAD_REQUEST
    );
}

#[sqlx::test(migrations = false)]
async fn code_voided_after_five_wrong_attempts(pool: PgPool) {
    let app = app(pool).await;
    let mut b = Browser::new(&app);
    b.register("an@example.vn").await;
    for _ in 0..5 {
        assert_eq!(
            b.verify("an@example.vn", "999999").await.status,
            StatusCode::BAD_REQUEST
        );
    }
    let r = b.verify("an@example.vn", CODE).await;
    assert_eq!(
        (r.status, r.code()),
        (StatusCode::BAD_REQUEST, "invalid_code")
    );
}

#[sqlx::test(migrations = false)]
async fn expired_code_rejected(pool: PgPool) {
    let app = app(pool.clone()).await;
    let mut b = Browser::new(&app);
    b.register("an@example.vn").await;
    sqlx::query("UPDATE email_codes SET expires_at = now() - interval '1 second'")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        b.verify("an@example.vn", CODE).await.status,
        StatusCode::BAD_REQUEST
    );
}

#[sqlx::test(migrations = false)]
async fn resend_within_60s_is_limited(pool: PgPool) {
    let app = app(pool).await;
    let mut b = Browser::new(&app);
    b.register("an@example.vn").await;
    let r = b
        .post(
            "/api/auth/resend-code",
            json!({ "email": "an@example.vn", "purpose": "verify" }),
        )
        .await;
    assert_eq!(
        (r.status, r.code()),
        (StatusCode::TOO_MANY_REQUESTS, "rate_limited")
    );
    let wait: u64 = r.headers[header::RETRY_AFTER]
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!((1..=60).contains(&wait));
}

#[sqlx::test(migrations = false)]
async fn repeated_wrong_passwords_lock_email_temporarily(pool: PgPool) {
    let app = app(pool).await;
    let mut b = Browser::new(&app);
    b.signup("an@example.vn").await;
    let mut attacker = Browser::new(&app);
    for _ in 0..10 {
        let r = attacker.login("an@example.vn", "doan-mat-khau").await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST);
    }
    // Tạm khoá: kể cả mật khẩu đúng cũng phải chờ.
    let r = attacker.login("an@example.vn", PASSWORD).await;
    assert_eq!(r.status, StatusCode::TOO_MANY_REQUESTS);
    assert!(r.headers.contains_key(header::RETRY_AFTER));
}

#[sqlx::test(migrations = false)]
async fn reset_password_revokes_all_sessions(pool: PgPool) {
    let app = app(pool.clone()).await;
    let mut laptop = Browser::new(&app);
    laptop.signup("an@example.vn").await;
    clear_limits(&pool).await;

    let mut phone = Browser::new(&app);
    assert_eq!(
        phone
            .post("/api/auth/forgot", json!({ "email": "an@example.vn" }))
            .await
            .status,
        StatusCode::ACCEPTED
    );
    let r = phone
        .post(
            "/api/auth/reset",
            json!({ "email": "an@example.vn", "code": CODE, "password": "mat-khau-moi-2026" }),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);

    assert_eq!(laptop.get("/api/me").await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(phone.get("/api/me").await.status, StatusCode::OK);
    assert_eq!(
        Browser::new(&app)
            .login("an@example.vn", PASSWORD)
            .await
            .status,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        Browser::new(&app)
            .login("an@example.vn", "mat-khau-moi-2026")
            .await
            .status,
        StatusCode::OK
    );
}

#[sqlx::test(migrations = false)]
async fn change_password_revokes_other_sessions(pool: PgPool) {
    let app = app(pool).await;
    let mut laptop = Browser::new(&app);
    laptop.signup("an@example.vn").await;
    let mut phone = Browser::new(&app);
    assert_eq!(
        phone.login("an@example.vn", PASSWORD).await.status,
        StatusCode::OK
    );

    let r = laptop
        .post(
            "/api/auth/password",
            json!({ "current_password": "sai-roi-nhe", "new_password": "mat-khau-moi-2026" }),
        )
        .await;
    assert_eq!(
        (r.status, r.code()),
        (StatusCode::BAD_REQUEST, "wrong_password")
    );

    let r = laptop
        .post(
            "/api/auth/password",
            json!({ "current_password": PASSWORD, "new_password": "mat-khau-moi-2026" }),
        )
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    assert_eq!(laptop.get("/api/me").await.status, StatusCode::OK);
    assert_eq!(phone.get("/api/me").await.status, StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrations = false)]
async fn locked_user_loses_sessions_and_cannot_login(pool: PgPool) {
    let app = app(pool.clone()).await;
    let mut b = Browser::new(&app);
    b.signup("an@example.vn").await;
    sqlx::query("UPDATE users SET status = 'locked'")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(b.get("/api/me").await.status, StatusCode::UNAUTHORIZED);
    let r = Browser::new(&app).login("an@example.vn", PASSWORD).await;
    assert_eq!(
        (r.status, r.code()),
        (StatusCode::FORBIDDEN, "account_locked")
    );
}

#[sqlx::test(migrations = false)]
async fn idle_session_expires(pool: PgPool) {
    let app = app(pool.clone()).await;
    let mut b = Browser::new(&app);
    b.signup("an@example.vn").await;
    sqlx::query("UPDATE sessions SET last_seen_at = now() - interval '8 days'")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(b.get("/api/me").await.status, StatusCode::UNAUTHORIZED);
}

#[sqlx::test(migrations = false)]
async fn list_and_revoke_own_sessions_only(pool: PgPool) {
    let app = app(pool).await;
    let mut laptop = Browser::new(&app);
    laptop.signup("an@example.vn").await;
    let mut phone = Browser::new(&app);
    phone.login("an@example.vn", PASSWORD).await;
    let mut other_user = Browser::new(&app);
    other_user.signup("binh@example.vn").await;

    let r = laptop.get("/api/auth/sessions").await;
    let sessions = r.body.as_array().unwrap();
    assert_eq!(sessions.len(), 2);
    assert_eq!(sessions.iter().filter(|s| s["current"] == true).count(), 1);
    let phone_id = sessions.iter().find(|s| s["current"] == false).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();

    // Người khác không huỷ được phiên của mình (404, không lộ là có tồn tại).
    let r = other_user
        .call(
            Method::DELETE,
            &format!("/api/auth/sessions/{phone_id}"),
            None,
        )
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert_eq!(phone.get("/api/me").await.status, StatusCode::OK);

    let r = laptop
        .call(
            Method::DELETE,
            &format!("/api/auth/sessions/{phone_id}"),
            None,
        )
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    assert_eq!(phone.get("/api/me").await.status, StatusCode::UNAUTHORIZED);
    assert_eq!(laptop.get("/api/me").await.status, StatusCode::OK);
}

#[sqlx::test(migrations = false)]
async fn state_changing_requests_need_matching_origin(pool: PgPool) {
    let app = app(pool).await;
    let mut b = Browser::new(&app);
    b.signup("an@example.vn").await;

    // Trang lạ gửi form / fetch kèm cookie của mình.
    let mut evil = b.clone();
    evil.origin = Some("https://trang-la.example");
    let r = evil.post("/api/auth/logout", json!({})).await;
    assert_eq!((r.status, r.code()), (StatusCode::FORBIDDEN, "bad_origin"));

    let mut no_origin = b.clone();
    no_origin.origin = None;
    let r = no_origin
        .post(
            "/api/auth/login",
            json!({ "email": "an@example.vn", "password": PASSWORD }),
        )
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);

    // GET không đổi dữ liệu → không cần Origin.
    assert_eq!(no_origin.get("/api/me").await.status, StatusCode::OK);
    // Phiên vẫn còn (logout của trang lạ không có tác dụng).
    assert_eq!(b.get("/api/me").await.status, StatusCode::OK);
}

#[sqlx::test(migrations = false)]
async fn security_headers_present(pool: PgPool) {
    let app = app(pool).await;
    let r = Browser::new(&app).get("/api/health").await;
    assert_eq!(r.status, StatusCode::OK);
    for h in [
        "content-security-policy",
        "x-content-type-options",
        "x-frame-options",
        "referrer-policy",
    ] {
        assert!(r.headers.contains_key(h), "thiếu header {h}");
    }
    assert!(
        r.headers.get("access-control-allow-origin").is_none(),
        "không bật CORS"
    );
}

/// Mọi route trong router đều khai báo mức bảo vệ, có trong OpenAPI, và route cần đăng nhập trả 401 khi chưa đăng nhập.
#[sqlx::test(migrations = false)]
async fn every_route_is_guarded(pool: PgPool) {
    let app = app(pool).await;
    let mut stranger = Browser::new(&app);
    stranger.signup("nguoi-la@tiemhoa.test").await;
    let table = route_table();
    let doc = openapi();
    let documented: Vec<String> = doc.paths.paths.keys().cloned().collect();

    for route in &table {
        let full = format!("/api{}", route.path);
        if route.path != "/openapi.json" {
            assert!(documented.contains(&full), "{full} chưa có trong OpenAPI");
        }
    }
    for (path, item) in &doc.paths.paths {
        let rel = path.strip_prefix("/api").unwrap();
        let route = table
            .iter()
            .find(|r| r.path == rel)
            .unwrap_or_else(|| panic!("{path} có trong OpenAPI nhưng không có trong router"));
        let methods = [
            (Method::GET, item.get.is_some()),
            (Method::POST, item.post.is_some()),
            (Method::PUT, item.put.is_some()),
            (Method::PATCH, item.patch.is_some()),
            (Method::DELETE, item.delete.is_some()),
        ];
        let concrete = fill_params(path);
        for (method, present) in methods {
            if !present {
                continue;
            }
            let body = (method != Method::GET).then(|| json!({}));
            let r = Browser::new(&app)
                .call(method.clone(), &concrete, body.clone())
                .await;
            match route.access {
                Access::User | Access::Chain => {
                    assert_eq!(r.status, StatusCode::UNAUTHORIZED, "{method} {path}")
                }
                Access::Admin => assert_eq!(r.status, StatusCode::NOT_FOUND, "{method} {path}"),
                Access::Public => assert_ne!(r.status, StatusCode::UNAUTHORIZED, "{method} {path}"),
            }
            // Đã đăng nhập nhưng không phải thành viên chuỗi → 404 ở mọi route trong chuỗi.
            if route.access == Access::Chain {
                let r = stranger.call(method.clone(), &concrete, body).await;
                assert_eq!(
                    r.status,
                    StatusCode::NOT_FOUND,
                    "{method} {path} (không phải thành viên)"
                );
            }
        }
    }
}

/// `{chain_id}`, `{id}`… → 1 UUID không tồn tại.
fn fill_params(path: &str) -> String {
    let mut out = String::new();
    let mut rest = path;
    while let Some(start) = rest.find('{') {
        let end = rest[start..].find('}').expect("đóng ngoặc") + start;
        out.push_str(&rest[..start]);
        out.push_str("0190a000-0000-7000-8000-000000000000");
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out
}
