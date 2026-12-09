//! Test HTTP cho thành viên, lời mời, vai mẫu (docs/09-core.md mục 5–6, 15). Cần Postgres dev đang chạy.

mod common;

use axum::http::StatusCode;
use common::*;
use serde_json::{Value, json};
use sqlx::PgPool;

const OWNER: &str = "chu@tiemhoa.test";
const STAFF: &str = "nhanvien@tiemhoa.test";

/// Chủ chuỗi đăng ký + tạo chuỗi → (trình duyệt chủ, id chuỗi, id chi nhánh đầu).
async fn owner_with_chain(
    app: &axum::Router,
    email: &str,
    name: &str,
) -> (Browser, String, String) {
    let mut owner = Browser::new(app);
    owner.signup(email).await;
    let chain = owner.create_chain(name).await;
    let r = owner.get(&format!("/api/chains/{chain}/branches")).await;
    let branch = r.body[0]["id"].as_str().unwrap().to_owned();
    (owner, chain, branch)
}

fn invite_body(email: &str, branches: &[&str], perms: &[(&str, &str)]) -> Value {
    json!({
        "email": email,
        "all_branches": branches.is_empty(),
        "branch_ids": branches,
        "permissions": perms.iter().map(|(m, l)| json!({ "menu": m, "level": l })).collect::<Vec<_>>(),
    })
}

/// Mời → (id lời mời, token).
async fn invite(owner: &mut Browser, chain: &str, body: Value) -> (String, String) {
    let r = owner
        .post(&format!("/api/chains/{chain}/invitations"), body)
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{:?}", r.body);
    let path = r.body["invite_path"].as_str().unwrap();
    let token = path.strip_prefix("/invite/").unwrap().to_owned();
    assert_eq!(token.len(), 43);
    (
        r.body["invitation"]["id"].as_str().unwrap().to_owned(),
        token,
    )
}

async fn accept(b: &mut Browser, id: &str) -> Res {
    b.post(&format!("/api/me/invitations/{id}/accept"), json!({}))
        .await
}

#[sqlx::test(migrations = false)]
async fn invite_and_accept(pool: PgPool) {
    let app = app(pool.clone()).await;
    let (mut owner, chain, branch) = owner_with_chain(&app, OWNER, "Tiệm Hoa Hồng").await;
    let second = owner
        .post(
            &format!("/api/chains/{chain}/branches"),
            json!({ "name": "Quận 3" }),
        )
        .await;
    assert_eq!(second.status, StatusCode::CREATED);

    let (id, token) = invite(
        &mut owner,
        &chain,
        invite_body(
            " NhanVien@TiemHoa.test ",
            &[&branch],
            &[("team", "view"), ("settings", "view")],
        ),
    )
    .await;

    // Mở link khi chưa đăng nhập: biết chuỗi, người mời, email phải dùng.
    let mut staff = Browser::new(&app);
    let preview = staff.get(&format!("/api/invitations/{token}")).await;
    assert_eq!(preview.status, StatusCode::OK, "{:?}", preview.body);
    assert_eq!(preview.body["chain_name"], "Tiệm Hoa Hồng");
    assert_eq!(preview.body["email"], STAFF);
    assert_eq!(preview.body["status"], "pending");
    assert_eq!(preview.body["id"], id.as_str());
    assert_eq!(
        accept(&mut staff, &id).await.status,
        StatusCode::UNAUTHORIZED
    );

    staff.signup(STAFF).await;
    let mine = staff.get("/api/me/invitations").await;
    assert_eq!(mine.body.as_array().unwrap().len(), 1);
    let r = accept(&mut staff, &id).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["chain_id"], chain.as_str());

    // Thành viên với đúng phạm vi + quyền đã chọn lúc mời.
    let chains = staff.get("/api/chains").await;
    assert_eq!(chains.body[0]["id"], chain.as_str());
    assert_eq!(chains.body[0]["is_owner"], false);
    let detail = staff.get(&format!("/api/chains/{chain}")).await;
    let menus: Vec<&str> = detail.body["menus"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["key"].as_str().unwrap())
        .collect();
    assert_eq!(menus, ["team", "settings"]);
    let branches = staff.get(&format!("/api/chains/{chain}/branches")).await;
    assert_eq!(branches.body.as_array().unwrap().len(), 1);
    let members = staff.get(&format!("/api/chains/{chain}/members")).await;
    assert_eq!(members.status, StatusCode::OK);
    assert_eq!(members.body.as_array().unwrap().len(), 2);
    assert_eq!(members.body[0]["is_owner"], true);
    assert_eq!(members.body[1]["email"], STAFF);
    assert_eq!(members.body[1]["is_me"], true);

    // Dùng lại → 410; lời mời không còn trong danh sách chờ.
    let again = accept(&mut staff, &id).await;
    assert_eq!(again.status, StatusCode::GONE);
    assert_eq!(again.code(), "invitation_accepted");
    let pending = owner.get(&format!("/api/chains/{chain}/invitations")).await;
    assert_eq!(pending.body.as_array().unwrap().len(), 0);
    assert_eq!(
        staff.get(&format!("/api/invitations/{token}")).await.body["status"],
        "accepted"
    );

    // Nhân viên không làm được việc chỉ chủ chuỗi.
    let r = staff
        .post(
            &format!("/api/chains/{chain}/invitations"),
            invite_body("khac@tiemhoa.test", &[], &[]),
        )
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    assert_eq!(r.code(), "owner_only");
    let r = staff.get(&format!("/api/chains/{chain}/invitations")).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);

    for action in ["invitation.create", "invitation.accept"] {
        let logged: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM audit_log WHERE chain_id = $1::uuid AND action = $2",
        )
        .bind(&chain)
        .bind(action)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(logged, 1, "{action}");
    }
}

#[sqlx::test(migrations = false)]
async fn invitation_rules(pool: PgPool) {
    let app = app(pool.clone()).await;
    let (mut owner, chain, _) = owner_with_chain(&app, OWNER, "Tiệm A").await;
    let mut staff = Browser::new(&app);
    staff.signup(STAFF).await;
    let mut other = Browser::new(&app);
    other.signup("nguoila@tiemhoa.test").await;

    // Đã là thành viên → 409.
    let r = owner
        .post(
            &format!("/api/chains/{chain}/invitations"),
            invite_body(OWNER, &[], &[]),
        )
        .await;
    assert_eq!(r.status, StatusCode::CONFLICT);
    assert_eq!(r.code(), "already_member");

    // Đầu vào sai.
    for (body, code) in [
        (invite_body("khong-phai-email", &[], &[]), "invalid_email"),
        (
            invite_body(STAFF, &[], &[("apps", "view")]),
            "invalid_permission",
        ),
        (
            invite_body(STAFF, &[], &[("team", "view"), ("team", "edit")]),
            "invalid_permission",
        ),
        (
            json!({ "email": STAFF, "all_branches": false, "branch_ids": [], "permissions": [] }),
            "no_branch",
        ),
        (
            invite_body(STAFF, &["0190a000-0000-7000-8000-000000000000"], &[]),
            "invalid_branch",
        ),
    ] {
        let r = owner
            .post(&format!("/api/chains/{chain}/invitations"), body)
            .await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{code}");
        assert_eq!(r.code(), code);
    }

    // Sai email → 404 (không lộ có lời mời).
    let (id, _) = invite(&mut owner, &chain, invite_body(STAFF, &[], &[])).await;
    assert_eq!(accept(&mut other, &id).await.status, StatusCode::NOT_FOUND);
    let r = other
        .post(&format!("/api/me/invitations/{id}/decline"), json!({}))
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert_eq!(other.get("/api/me/invitations").await.body, json!([]));

    // Mời lại cùng email → lời mời cũ bị huỷ, link cũ hết dùng.
    clear_limits(&pool).await;
    let (id2, token2) = invite(&mut owner, &chain, invite_body(STAFF, &[], &[])).await;
    assert_ne!(id, id2);
    assert_eq!(accept(&mut staff, &id).await.code(), "invitation_revoked");
    let pending = owner.get(&format!("/api/chains/{chain}/invitations")).await;
    assert_eq!(pending.body.as_array().unwrap().len(), 1);

    // Gửi lại → token mới; token cũ không mở được nữa.
    let r = owner
        .post(
            &format!("/api/chains/{chain}/invitations/{id2}/resend"),
            json!({}),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    let token3 = r.body["invite_path"]
        .as_str()
        .unwrap()
        .strip_prefix("/invite/")
        .unwrap()
        .to_owned();
    assert_eq!(
        staff
            .get(&format!("/api/invitations/{token2}"))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        staff
            .get(&format!("/api/invitations/{token3}"))
            .await
            .status,
        StatusCode::OK
    );
    assert_eq!(
        staff.get("/api/invitations/khong-dung").await.status,
        StatusCode::NOT_FOUND
    );

    // Hết hạn → 410.
    sqlx::query(
        "UPDATE invitations SET expires_at = now() - interval '1 minute' WHERE id = $1::uuid",
    )
    .bind(&id2)
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(
        staff.get(&format!("/api/invitations/{token3}")).await.body["status"],
        "expired"
    );
    let r = accept(&mut staff, &id2).await;
    assert_eq!(r.status, StatusCode::GONE);
    assert_eq!(r.code(), "invitation_expired");
    assert_eq!(staff.get("/api/me/invitations").await.body, json!([]));

    // Huỷ rồi mới bấm → 410.
    let (id3, _) = invite(&mut owner, &chain, invite_body(STAFF, &[], &[])).await;
    let r = owner
        .delete(&format!("/api/chains/{chain}/invitations/{id3}"))
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    assert_eq!(accept(&mut staff, &id3).await.code(), "invitation_revoked");
    let r = owner
        .delete(&format!("/api/chains/{chain}/invitations/{id3}"))
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);

    // Từ chối → không thành thành viên; bấm nhận sau đó → 410.
    clear_limits(&pool).await;
    let (id4, _) = invite(&mut owner, &chain, invite_body(STAFF, &[], &[])).await;
    let r = staff
        .post(&format!("/api/me/invitations/{id4}/decline"), json!({}))
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    assert_eq!(accept(&mut staff, &id4).await.code(), "invitation_declined");
    assert_eq!(staff.get("/api/chains").await.body, json!([]));
}

#[sqlx::test(migrations = false)]
async fn sensitive_actions_need_recent_password(pool: PgPool) {
    let app = app(pool.clone()).await;
    let (mut owner, chain, _) = owner_with_chain(&app, OWNER, "Tiệm A").await;
    sqlx::query(
        "UPDATE sessions SET reauth_at = now() - interval '1 hour'
         WHERE user_id = (SELECT id FROM users WHERE email = $1)",
    )
    .bind(OWNER)
    .execute(&pool)
    .await
    .unwrap();

    let r = owner
        .post(
            &format!("/api/chains/{chain}/invitations"),
            invite_body(STAFF, &[], &[]),
        )
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    assert_eq!(r.code(), "reauth_required");

    let r = owner
        .post("/api/auth/reauth", json!({ "password": "sai-mat-khau" }))
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.code(), "wrong_password");
    let r = owner
        .post("/api/auth/reauth", json!({ "password": PASSWORD }))
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);

    let r = owner
        .post(
            &format!("/api/chains/{chain}/invitations"),
            invite_body(STAFF, &[], &[]),
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{:?}", r.body);
}

#[sqlx::test(migrations = false)]
async fn owner_changes_and_removes_members(pool: PgPool) {
    let app = app(pool.clone()).await;
    let (mut owner, chain, branch) = owner_with_chain(&app, OWNER, "Tiệm A").await;
    owner
        .post(
            &format!("/api/chains/{chain}/branches"),
            json!({ "name": "Quận 3" }),
        )
        .await;
    let (_, _, other_branch) = owner_with_chain(&app, "chu2@tiemhoa.test", "Tiệm B").await;

    let mut staff = Browser::new(&app);
    staff.signup(STAFF).await;
    let (id, _) = invite(
        &mut owner,
        &chain,
        invite_body(STAFF, &[&branch], &[("team", "view")]),
    )
    .await;
    accept(&mut staff, &id).await;
    let members = owner.get(&format!("/api/chains/{chain}/members")).await;
    let owner_member = members.body[0]["id"].as_str().unwrap().to_owned();
    let member = members.body[1]["id"].as_str().unwrap().to_owned();
    assert_eq!(members.body[1]["branch_ids"], json!([branch]));
    assert_eq!(
        members.body[1]["permissions"],
        json!([{ "menu": "team", "level": "view" }])
    );
    let url = format!("/api/chains/{chain}/members/{member}");

    // Nhân viên không đổi được quyền (kể cả của chính mình).
    let r = staff
        .patch(&url, json!({ "all_branches": true, "permissions": [] }))
        .await;
    assert_eq!(r.code(), "owner_only");

    // Đổi quyền → có hiệu lực ngay ở request tiếp theo.
    assert_eq!(
        staff
            .get(&format!("/api/chains/{chain}/branches"))
            .await
            .body
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let r = owner
        .patch(
            &url,
            json!({ "all_branches": true, "permissions": [{ "menu": "settings", "level": "edit" }] }),
        )
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{:?}", r.body);
    assert_eq!(
        staff
            .get(&format!("/api/chains/{chain}/branches"))
            .await
            .body
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        staff
            .get(&format!("/api/chains/{chain}/members"))
            .await
            .status,
        StatusCode::FORBIDDEN
    );

    // Chi nhánh của chuỗi khác, menu chỉ chủ chuỗi, sửa chủ chuỗi → bị chặn.
    let r = owner
        .patch(
            &url,
            json!({ "all_branches": false, "branch_ids": [other_branch], "permissions": [] }),
        )
        .await;
    assert_eq!(r.code(), "invalid_branch");
    let r = owner
        .patch(
            &url,
            json!({ "all_branches": true, "permissions": [{ "menu": "apps", "level": "edit" }] }),
        )
        .await;
    assert_eq!(r.code(), "invalid_permission");
    let r = owner
        .patch(
            &format!("/api/chains/{chain}/members/{owner_member}"),
            json!({ "all_branches": true, "permissions": [] }),
        )
        .await;
    assert_eq!(r.code(), "owner_fixed");
    let r = owner
        .delete(&format!("/api/chains/{chain}/members/{owner_member}"))
        .await;
    assert_eq!(r.code(), "owner_fixed");

    // Gỡ → mất quyền ngay; mời lại → dùng lại dòng thành viên cũ.
    let r = owner.delete(&url).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{:?}", r.body);
    assert_eq!(
        staff.get(&format!("/api/chains/{chain}")).await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(owner.delete(&url).await.status, StatusCode::NOT_FOUND);
    let members = owner.get(&format!("/api/chains/{chain}/members")).await;
    assert_eq!(members.body.as_array().unwrap().len(), 1);

    let (id, _) = invite(&mut owner, &chain, invite_body(STAFF, &[], &[])).await;
    let r = accept(&mut staff, &id).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    let members = owner.get(&format!("/api/chains/{chain}/members")).await;
    assert_eq!(members.body[1]["id"], member.as_str());
    assert_eq!(members.body[1]["permissions"], json!([]));

    let logged: Vec<String> = sqlx::query_scalar(
        "SELECT action FROM audit_log WHERE chain_id = $1::uuid AND action LIKE 'member.%' ORDER BY id",
    )
    .bind(&chain)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(logged, ["member.update", "member.remove"]);
}

#[sqlx::test(migrations = false)]
async fn role_templates(pool: PgPool) {
    let app = app(pool.clone()).await;
    let (mut owner, chain, _) = owner_with_chain(&app, OWNER, "Tiệm A").await;
    let url = format!("/api/chains/{chain}/roles");

    let roles = owner.get(&url).await;
    assert_eq!(roles.status, StatusCode::OK);
    let names: Vec<&str> = roles
        .body
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Quản lý", "Nhân viên"]);
    // Vai mẫu không chứa menu chỉ chủ chuỗi.
    assert!(
        !roles.body[0]["permissions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["menu"] == "apps")
    );

    let body = json!({ "name": "Thu ngân", "all_branches": false, "permissions": [{ "menu": "settings", "level": "view" }] });
    let r = owner.post(&url, body.clone()).await;
    assert_eq!(r.status, StatusCode::CREATED, "{:?}", r.body);
    let id = r.body["id"].as_str().unwrap().to_owned();
    assert_eq!(owner.post(&url, body).await.code(), "role_name_taken");
    let r = owner
        .patch(
            &format!("{url}/{id}"),
            json!({ "name": "Thu ngân ca tối", "all_branches": true, "permissions": [] }),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["name"], "Thu ngân ca tối");
    let r = owner
        .patch(
            &format!("{url}/{id}"),
            json!({ "name": "Quản lý", "all_branches": true, "permissions": [] }),
        )
        .await;
    assert_eq!(r.code(), "role_name_taken");

    // Nhân viên có quyền xem Đội ngũ: xem được, không sửa được.
    let mut staff = Browser::new(&app);
    staff.signup(STAFF).await;
    let (inv, _) = invite(
        &mut owner,
        &chain,
        invite_body(STAFF, &[], &[("team", "edit")]),
    )
    .await;
    accept(&mut staff, &inv).await;
    assert_eq!(staff.get(&url).await.body.as_array().unwrap().len(), 3);
    assert_eq!(
        staff.delete(&format!("{url}/{id}")).await.code(),
        "owner_only"
    );

    assert_eq!(
        owner.delete(&format!("{url}/{id}")).await.status,
        StatusCode::NO_CONTENT
    );
    assert_eq!(
        owner.delete(&format!("{url}/{id}")).await.status,
        StatusCode::NOT_FOUND
    );
}

/// Id thành viên / lời mời / vai mẫu của chuỗi B dùng trong URL của chuỗi A → 404.
#[sqlx::test(migrations = false)]
async fn team_ids_are_isolated(pool: PgPool) {
    let app = app(pool.clone()).await;
    let (mut a, chain_a, _) = owner_with_chain(&app, OWNER, "Tiệm A").await;
    let (mut b, chain_b, _) = owner_with_chain(&app, "chu2@tiemhoa.test", "Tiệm B").await;

    let mut staff = Browser::new(&app);
    staff.signup(STAFF).await;
    let (inv, _) = invite(&mut b, &chain_b, invite_body(STAFF, &[], &[])).await;
    accept(&mut staff, &inv).await;
    let (pending, _) = invite(&mut b, &chain_b, invite_body("khac@tiemhoa.test", &[], &[])).await;
    let member_b = b.get(&format!("/api/chains/{chain_b}/members")).await.body[1]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let role_b = b.get(&format!("/api/chains/{chain_b}/roles")).await.body[0]["id"]
        .as_str()
        .unwrap()
        .to_owned();

    let access = json!({ "all_branches": true, "permissions": [] });
    let role = json!({ "name": "X", "all_branches": true, "permissions": [] });
    for r in [
        a.patch(&format!("/api/chains/{chain_a}/members/{member_b}"), access)
            .await,
        a.delete(&format!("/api/chains/{chain_a}/members/{member_b}"))
            .await,
        a.delete(&format!("/api/chains/{chain_a}/invitations/{pending}"))
            .await,
        a.post(
            &format!("/api/chains/{chain_a}/invitations/{pending}/resend"),
            json!({}),
        )
        .await,
        a.patch(&format!("/api/chains/{chain_a}/roles/{role_b}"), role)
            .await,
        a.delete(&format!("/api/chains/{chain_a}/roles/{role_b}"))
            .await,
        a.get(&format!("/api/chains/{chain_b}/members")).await,
    ] {
        assert_eq!(r.status, StatusCode::NOT_FOUND, "{:?}", r.body);
    }
    // Không có gì của chuỗi B bị đổi.
    assert_eq!(
        b.get(&format!("/api/chains/{chain_b}/members"))
            .await
            .body
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        b.get(&format!("/api/chains/{chain_b}/invitations"))
            .await
            .body
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        b.get(&format!("/api/chains/{chain_b}/roles"))
            .await
            .body
            .as_array()
            .unwrap()
            .len(),
        2
    );

    // DB chặn nối lời mời của chuỗi A với chi nhánh của chuỗi B.
    let branch_b: String =
        sqlx::query_scalar("SELECT id::text FROM branches WHERE chain_id = $1::uuid")
            .bind(&chain_b)
            .fetch_one(&pool)
            .await
            .unwrap();
    let (inv_a, _) = invite(&mut a, &chain_a, invite_body("khac@tiemhoa.test", &[], &[])).await;
    let err = sqlx::query(
        "INSERT INTO invitation_branches (chain_id, invitation_id, branch_id) VALUES ($1::uuid, $2::uuid, $3::uuid)",
    )
    .bind(&chain_a)
    .bind(&inv_a)
    .bind(&branch_b)
    .execute(&pool)
    .await;
    assert!(err.is_err());
}
