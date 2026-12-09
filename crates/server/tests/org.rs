//! Test HTTP cho chuỗi + chi nhánh + quyền (docs/09-core.md mục 4–5, 15). Cần Postgres dev đang chạy.

mod common;

use axum::http::{Method, StatusCode};
use common::*;
use serde_json::{Value, json};
use sqlx::PgPool;

fn week(open: &str, close: &str) -> Value {
    let day = json!({ "closed": false, "open": open, "close": close });
    Value::Array(vec![day; 7])
}

/// Thêm `email` làm nhân viên chuỗi thẳng trong DB (để thử cả quyền mà luồng mời không cho, vd menu chỉ chủ
/// chuỗi). Luồng mời thật: `tests/team.rs`.
async fn add_staff(
    pool: &PgPool,
    chain: &str,
    email: &str,
    branches: &[&str],
    perms: &[(&str, &str)],
) -> String {
    let member: String = sqlx::query_scalar(
        "INSERT INTO members (id, chain_id, kind, user_id, display_name, all_branches)
         SELECT gen_random_uuid(), $1::uuid, 'human', id, name, false FROM users WHERE email = $2
         RETURNING id::text",
    )
    .bind(chain)
    .bind(email)
    .fetch_one(pool)
    .await
    .unwrap();
    for b in branches {
        sqlx::query(
            "INSERT INTO member_branches (chain_id, member_id, branch_id) VALUES ($1::uuid, $2::uuid, $3::uuid)",
        )
        .bind(chain)
        .bind(&member)
        .bind(b)
        .execute(pool)
        .await
        .unwrap();
    }
    for (menu, level) in perms {
        sqlx::query(
            "INSERT INTO member_permissions (chain_id, member_id, menu_key, level) VALUES ($1::uuid, $2::uuid, $3, $4)",
        )
        .bind(chain)
        .bind(&member)
        .bind(menu)
        .bind(level)
        .execute(pool)
        .await
        .unwrap();
    }
    member
}

async fn first_branch(b: &mut Browser, chain: &str) -> String {
    let r = b.get(&format!("/api/chains/{chain}/branches")).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    r.body[0]["id"].as_str().unwrap().to_owned()
}

#[sqlx::test(migrations = false)]
async fn create_chain_and_read_it(pool: PgPool) {
    let app = app(pool.clone()).await;
    let mut owner = Browser::new(&app);
    owner.signup("chu@tiemhoa.test").await;

    let niches = owner.get("/api/niches").await;
    assert_eq!(niches.status, StatusCode::OK);
    assert_eq!(niches.body[0]["key"], "other");

    let chain = owner.create_chain("Tiệm Hoa Hồng").await;

    let list = owner.get("/api/chains").await;
    assert_eq!(list.status, StatusCode::OK);
    assert_eq!(list.body.as_array().unwrap().len(), 1);
    assert_eq!(list.body[0]["id"], chain.as_str());
    assert_eq!(list.body[0]["name"], "Tiệm Hoa Hồng");
    assert_eq!(list.body[0]["is_owner"], true);
    assert_eq!(list.body[0]["branch_count"], 1);
    assert_eq!(list.body[0]["status"], "active");

    let detail = owner.get(&format!("/api/chains/{chain}")).await;
    assert_eq!(detail.status, StatusCode::OK, "{:?}", detail.body);
    assert_eq!(detail.body["phone"], "0901234567");
    assert_eq!(detail.body["niche_name"], "Khác");
    assert_eq!(detail.body["me"]["is_owner"], true);
    let menus: Vec<&str> = detail.body["menus"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["key"].as_str().unwrap())
        .collect();
    assert!(menus.contains(&"apps") && menus.contains(&"settings"));

    let branches = owner.get(&format!("/api/chains/{chain}/branches")).await;
    assert_eq!(branches.body[0]["name"], "Tiệm Hoa Hồng - Quận 1");
    assert_eq!(
        branches.body[0]["opening_hours"].as_array().unwrap().len(),
        7
    );
    assert_eq!(branches.body[0]["opening_hours"][0]["open"], "08:00");

    // Tạo chuỗi được ghi nhật ký; có sẵn 2 vai mẫu.
    let logged: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_log WHERE action = 'chain.create' AND chain_id = $1::uuid",
    )
    .bind(&chain)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(logged, 1);
    let roles: i64 =
        sqlx::query_scalar("SELECT count(*) FROM role_templates WHERE chain_id = $1::uuid")
            .bind(&chain)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(roles, 2);
}

#[sqlx::test(migrations = false)]
async fn same_request_id_creates_one_chain(pool: PgPool) {
    let app = app(pool.clone()).await;
    let mut owner = Browser::new(&app);
    owner.signup("chu@tiemhoa.test").await;

    let req = new_request_id();
    let first = owner.post("/api/chains", chain_input("Tiệm A", &req)).await;
    assert_eq!(first.status, StatusCode::CREATED);
    let again = owner.post("/api/chains", chain_input("Tiệm A", &req)).await;
    assert_eq!(again.status, StatusCode::OK);
    assert_eq!(first.body["id"], again.body["id"]);

    let other = owner
        .post("/api/chains", chain_input("Tiệm B", &new_request_id()))
        .await;
    assert_eq!(other.status, StatusCode::CREATED);
    assert_ne!(other.body["id"], first.body["id"]);

    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM chains")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count, 2);
}

#[sqlx::test(migrations = false)]
async fn invalid_chain_input_creates_nothing(pool: PgPool) {
    let app = app(pool.clone()).await;
    let mut owner = Browser::new(&app);
    owner.signup("chu@tiemhoa.test").await;

    let mut bad_niche = chain_input("Tiệm A", &new_request_id());
    bad_niche["niche_key"] = json!("khong-co");
    let r = owner.post("/api/chains", bad_niche).await;
    assert_eq!(
        (r.status, r.code()),
        (StatusCode::BAD_REQUEST, "invalid_niche")
    );

    let mut bad_hours = chain_input("Tiệm A", &new_request_id());
    bad_hours["branch"]["opening_hours"] = week("21:00", "08:00");
    let r = owner.post("/api/chains", bad_hours).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert!(r.body["message"].as_str().unwrap().contains("Thứ Hai"));

    let r = owner
        .post("/api/chains", chain_input("   ", &new_request_id()))
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);

    let mut bad_phone = chain_input("Tiệm A", &new_request_id());
    bad_phone["phone"] = json!("123");
    let r = owner.post("/api/chains", bad_phone).await;
    assert_eq!(
        (r.status, r.code()),
        (StatusCode::BAD_REQUEST, "invalid_phone")
    );

    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM chains")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count, 0);
}

#[sqlx::test(migrations = false)]
async fn chains_are_isolated(pool: PgPool) {
    let app = app(pool.clone()).await;
    let mut a = Browser::new(&app);
    a.signup("a@tiemhoa.test").await;
    let mut b = Browser::new(&app);
    b.signup("b@tiemhoa.test").await;
    let chain_a = a.create_chain("Tiệm A").await;
    let chain_b = b.create_chain("Tiệm B").await;
    let branch_a = first_branch(&mut a, &chain_a).await;
    let branch_b = first_branch(&mut b, &chain_b).await;

    // B gọi API của chuỗi A → 404 như chuỗi không tồn tại.
    for (method, path, body) in [
        (Method::GET, format!("/api/chains/{chain_a}"), None),
        (
            Method::PATCH,
            format!("/api/chains/{chain_a}"),
            Some(json!({ "name": "Chiếm" })),
        ),
        (Method::GET, format!("/api/chains/{chain_a}/branches"), None),
        (
            Method::POST,
            format!("/api/chains/{chain_a}/branches"),
            Some(json!({ "name": "Lạ" })),
        ),
        (
            Method::POST,
            format!("/api/chains/{chain_a}/branches/{branch_a}/close"),
            Some(json!({})),
        ),
    ] {
        let r = b.call(method.clone(), &path, body).await;
        assert_eq!(r.status, StatusCode::NOT_FOUND, "{method} {path}");
    }

    // A dùng id chi nhánh của chuỗi B trong URL chuỗi A → 404.
    let r = a
        .patch(
            &format!("/api/chains/{chain_a}/branches/{branch_b}"),
            json!({ "name": "Đổi" }),
        )
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = a
        .post(
            &format!("/api/chains/{chain_a}/branches/{branch_b}/close"),
            json!({}),
        )
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);

    // Id lạ / sai dạng → 404.
    for path in [
        "/api/chains/0190a000-0000-7000-8000-000000000000",
        "/api/chains/khong-phai-uuid",
    ] {
        let r = a.get(path).await;
        assert_eq!(r.status, StatusCode::NOT_FOUND, "{path}");
    }
    let r = a
        .patch(
            &format!("/api/chains/{chain_a}/branches/khong-phai-uuid"),
            json!({ "name": "X" }),
        )
        .await;
    assert_eq!((r.status, r.code()), (StatusCode::NOT_FOUND, "not_found"));

    // Danh sách của mỗi người chỉ có chuỗi của mình; chi nhánh B không bị đổi.
    let list = a.get("/api/chains").await;
    assert_eq!(list.body.as_array().unwrap().len(), 1);
    let bb = b.get(&format!("/api/chains/{chain_b}/branches")).await;
    assert_eq!(bb.body[0]["name"], "Tiệm B - Quận 1");
    assert_eq!(bb.body[0]["status"], "open");
}

#[sqlx::test(migrations = false)]
async fn staff_see_only_what_they_are_given(pool: PgPool) {
    let app = app(pool.clone()).await;
    let mut owner = Browser::new(&app);
    owner.signup("chu@tiemhoa.test").await;
    let chain = owner.create_chain("Tiệm Hoa").await;
    let b1 = first_branch(&mut owner, &chain).await;
    let r = owner
        .post(
            &format!("/api/chains/{chain}/branches"),
            json!({ "name": "Chi nhánh 2", "address": "2 Hai Bà Trưng" }),
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED);

    let mut staff = Browser::new(&app);
    staff.signup("nv@tiemhoa.test").await;
    let member = add_staff(
        &pool,
        &chain,
        "nv@tiemhoa.test",
        &[&b1],
        &[("settings", "view"), ("apps", "edit")],
    )
    .await;

    let list = staff.get("/api/chains").await;
    assert_eq!(list.body[0]["is_owner"], false);

    let detail = staff.get(&format!("/api/chains/{chain}")).await;
    assert_eq!(detail.status, StatusCode::OK);
    // "apps" là menu chỉ chủ chuỗi: có dòng quyền cũng không thấy.
    assert_eq!(
        detail.body["menus"],
        json!([{ "key": "settings", "label": "Cài đặt", "level": "view", "owner_only": false }])
    );
    assert_eq!(detail.body["me"]["branch_ids"], json!([b1]));

    // Chỉ thấy chi nhánh được phân công.
    let branches = staff.get(&format!("/api/chains/{chain}/branches")).await;
    assert_eq!(branches.body.as_array().unwrap().len(), 1);
    assert_eq!(branches.body[0]["id"], b1.as_str());

    // Việc chỉ chủ chuỗi → 403, kể cả khi có quyền sửa menu.
    sqlx::query("UPDATE member_permissions SET level = 'edit' WHERE member_id = $1::uuid")
        .bind(&member)
        .execute(&pool)
        .await
        .unwrap();
    for (method, path, body) in [
        (
            Method::PATCH,
            format!("/api/chains/{chain}"),
            json!({ "name": "Đổi tên" }),
        ),
        (
            Method::POST,
            format!("/api/chains/{chain}/branches"),
            json!({ "name": "Thêm" }),
        ),
        (
            Method::PATCH,
            format!("/api/chains/{chain}/branches/{b1}"),
            json!({ "name": "Sửa" }),
        ),
        (
            Method::POST,
            format!("/api/chains/{chain}/branches/{b1}/close"),
            json!({}),
        ),
    ] {
        let r = staff.call(method.clone(), &path, Some(body)).await;
        assert_eq!(
            (r.status, r.code()),
            (StatusCode::FORBIDDEN, "owner_only"),
            "{method} {path}"
        );
    }

    // Bị gỡ → mất quyền ngay ở request tiếp theo.
    sqlx::query("UPDATE members SET status = 'removed' WHERE id = $1::uuid")
        .bind(&member)
        .execute(&pool)
        .await
        .unwrap();
    let r = staff.get(&format!("/api/chains/{chain}")).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert_eq!(staff.get("/api/chains").await.body, json!([]));
}

#[sqlx::test(migrations = false)]
async fn locked_chain_returns_423(pool: PgPool) {
    let app = app(pool.clone()).await;
    let mut owner = Browser::new(&app);
    owner.signup("chu@tiemhoa.test").await;
    let chain = owner.create_chain("Tiệm Hoa").await;

    sqlx::query("UPDATE chains SET status = 'locked' WHERE id = $1::uuid")
        .bind(&chain)
        .execute(&pool)
        .await
        .unwrap();
    for path in [
        format!("/api/chains/{chain}"),
        format!("/api/chains/{chain}/branches"),
    ] {
        let r = owner.get(&path).await;
        assert_eq!((r.status, r.code()), (StatusCode::LOCKED, "chain_locked"));
    }
    let r = owner
        .patch(
            &format!("/api/chains/{chain}"),
            json!({ "name": "Mở khoá" }),
        )
        .await;
    assert_eq!(r.status, StatusCode::LOCKED);
    // Vẫn thấy trong danh sách, kèm trạng thái.
    assert_eq!(owner.get("/api/chains").await.body[0]["status"], "locked");
}

#[sqlx::test(migrations = false)]
async fn branch_lifecycle(pool: PgPool) {
    let app = app(pool.clone()).await;
    let mut owner = Browser::new(&app);
    owner.signup("chu@tiemhoa.test").await;
    let chain = owner.create_chain("Tiệm Hoa").await;
    let b1 = first_branch(&mut owner, &chain).await;

    // Không đóng được chi nhánh mở cuối cùng.
    let r = owner
        .post(
            &format!("/api/chains/{chain}/branches/{b1}/close"),
            json!({}),
        )
        .await;
    assert_eq!(
        (r.status, r.code()),
        (StatusCode::CONFLICT, "last_open_branch")
    );

    let r = owner
        .post(
            &format!("/api/chains/{chain}/branches"),
            json!({ "name": "Chi nhánh 2", "opening_hours": week("7:30", "22:00") }),
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{:?}", r.body);
    assert_eq!(r.body["opening_hours"][0]["open"], "07:30");
    let b2 = r.body["id"].as_str().unwrap().to_owned();

    let r = owner
        .patch(
            &format!("/api/chains/{chain}/branches/{b2}"),
            json!({ "name": "CN Bình Thạnh", "address": "3 Điện Biên Phủ", "phone": "028 3812 3456" }),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["name"], "CN Bình Thạnh");
    assert_eq!(r.body["phone"], "02838123456");

    let r = owner
        .patch(
            &format!("/api/chains/{chain}/branches/{b2}"),
            json!({ "name": "X", "opening_hours": week("25:00", "26:00") }),
        )
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);

    let r = owner
        .post(
            &format!("/api/chains/{chain}/branches/{b1}/close"),
            json!({}),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.body["status"], "closed");
    let r = owner
        .post(
            &format!("/api/chains/{chain}/branches/{b2}/close"),
            json!({}),
        )
        .await;
    assert_eq!(r.status, StatusCode::CONFLICT);

    // Chi nhánh đóng vẫn hiện (cuối danh sách), mở lại được.
    let list = owner.get(&format!("/api/chains/{chain}/branches")).await;
    assert_eq!(list.body[1]["id"], b1.as_str());
    assert_eq!(owner.get("/api/chains").await.body[0]["branch_count"], 1);
    let r = owner
        .post(
            &format!("/api/chains/{chain}/branches/{b1}/reopen"),
            json!({}),
        )
        .await;
    assert_eq!(r.body["status"], "open");

    // Đổi tên chuỗi.
    let r = owner
        .patch(
            &format!("/api/chains/{chain}"),
            json!({ "name": "Tiệm Hoa Mới", "phone": null }),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.body["name"], "Tiệm Hoa Mới");
    let actions: Vec<String> =
        sqlx::query_scalar("SELECT action FROM audit_log WHERE chain_id = $1::uuid ORDER BY id")
            .bind(&chain)
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(
        actions,
        [
            "chain.create",
            "branch.create",
            "branch.update",
            "branch.close",
            "branch.reopen",
            "chain.update"
        ]
    );
}

/// Khoá ngoại kép: DB không cho gắn chi nhánh của chuỗi B vào thành viên chuỗi A.
#[sqlx::test(migrations = false)]
async fn database_refuses_cross_chain_links(pool: PgPool) {
    let app = app(pool.clone()).await;
    let mut a = Browser::new(&app);
    a.signup("a@tiemhoa.test").await;
    let mut b = Browser::new(&app);
    b.signup("b@tiemhoa.test").await;
    let chain_a = a.create_chain("Tiệm A").await;
    let chain_b = b.create_chain("Tiệm B").await;
    let branch_b = first_branch(&mut b, &chain_b).await;
    let member_a: String =
        sqlx::query_scalar("SELECT id::text FROM members WHERE chain_id = $1::uuid")
            .bind(&chain_a)
            .fetch_one(&pool)
            .await
            .unwrap();

    for chain in [&chain_a, &chain_b] {
        let r = sqlx::query(
            "INSERT INTO member_branches (chain_id, member_id, branch_id) VALUES ($1::uuid, $2::uuid, $3::uuid)",
        )
        .bind(chain)
        .bind(&member_a)
        .bind(&branch_b)
        .execute(&pool)
        .await;
        assert!(r.is_err(), "gắn chéo chuỗi phải bị DB chặn");
    }
}
