//! Test HTTP cho Danh mục app + ngách (docs/09-core.md mục 7, 15). Cần Postgres dev đang chạy.

mod common;

use axum::http::StatusCode;
use common::*;
use serde_json::{Value, json};
use sqlx::PgPool;

/// Thêm `email` làm nhân viên chuỗi thẳng trong DB, mọi chi nhánh, với quyền menu cho sẵn.
async fn add_staff(pool: &PgPool, chain: &str, email: &str, perms: &[(&str, &str)]) {
    let member: String = sqlx::query_scalar(
        "INSERT INTO members (id, chain_id, kind, user_id, display_name, all_branches)
         SELECT gen_random_uuid(), $1::uuid, 'human', id, name, true FROM users WHERE email = $2
         RETURNING id::text",
    )
    .bind(chain)
    .bind(email)
    .fetch_one(pool)
    .await
    .unwrap();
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
}

async fn create_chain_with(b: &mut Browser, niche: &str, app_ids: Option<Value>) -> Res {
    let mut input = chain_input("Tiệm A", &new_request_id());
    input["niche_key"] = json!(niche);
    if let Some(ids) = app_ids {
        input["app_ids"] = ids;
    }
    b.post("/api/chains", input).await
}

/// app_id → trạng thái của chuỗi.
async fn statuses(b: &mut Browser, chain: &str) -> Value {
    let r = b.get(&format!("/api/chains/{chain}/apps")).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    r.body
        .as_array()
        .unwrap()
        .iter()
        .map(|a| {
            (
                a["app_id"].as_str().unwrap().to_owned(),
                a["status"].clone(),
            )
        })
        .collect::<serde_json::Map<_, _>>()
        .into()
}

async fn menus(b: &mut Browser, chain: &str) -> Vec<String> {
    let r = b.get(&format!("/api/chains/{chain}")).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    r.body["menus"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["key"].as_str().unwrap().to_owned())
        .collect()
}

#[sqlx::test(migrations = false)]
async fn catalog_and_niches(pool: PgPool) {
    let app = app(pool).await;
    let mut user = Browser::new(&app);
    user.signup("chu@tiemhoa.test").await;

    let apps = user.get("/api/apps").await;
    assert_eq!(apps.status, StatusCode::OK);
    let orders = apps
        .body
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == "commerce.orders")
        .unwrap();
    assert_eq!(orders["depends_on"], json!(["commerce.catalog"]));
    assert_eq!(orders["core"], false);
    assert_eq!(orders["menus"][0]["key"], "orders");

    let niches = user.get("/api/niches").await;
    let keys: Vec<&str> = niches
        .body
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["key"].as_str().unwrap())
        .collect();
    assert_eq!(keys, ["other", "retail", "flower"]);
    assert_eq!(niches.body[0]["apps"], json!([]));
    assert_eq!(
        niches.body[2]["apps"],
        json!(["commerce.catalog", "commerce.orders"])
    );
}

#[sqlx::test(migrations = false)]
async fn chain_creation_installs_chosen_apps(pool: PgPool) {
    let app = app(pool).await;
    let mut owner = Browser::new(&app);
    owner.signup("chu@tiemhoa.test").await;

    // Không gửi app_ids → app của ngách.
    let r = create_chain_with(&mut owner, "flower", None).await;
    assert_eq!(r.status, StatusCode::CREATED, "{:?}", r.body);
    let flower = r.body["id"].as_str().unwrap().to_owned();
    let s = statuses(&mut owner, &flower).await;
    assert_eq!(s["commerce.catalog"], "enabled");
    assert_eq!(s["commerce.orders"], "enabled");
    assert_eq!(s["core.team"], "enabled");
    // Menu app nghiệp vụ trước, app lõi sau.
    assert_eq!(
        menus(&mut owner, &flower).await,
        [
            "products",
            "orders",
            "branches",
            "team",
            "agents",
            "knowledge",
            "conversations",
            "channels",
            "posts",
            "apps",
            "settings"
        ]
    );
    // Vai mẫu có sẵn gồm menu của app vừa cài, không gồm menu chỉ chủ chuỗi.
    let roles = owner.get(&format!("/api/chains/{flower}/roles")).await;
    let manager = &roles.body[0];
    assert_eq!(manager["name"], "Quản lý");
    let menus_of_role: Vec<&str> = manager["permissions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["menu"].as_str().unwrap())
        .collect();
    assert_eq!(
        menus_of_role,
        [
            "products",
            "orders",
            "branches",
            "team",
            "agents",
            "knowledge",
            "conversations",
            "channels",
            "posts",
            "settings"
        ]
    );

    // Ngách "Khác" + chọn Đơn hàng → tự cài kèm Sản phẩm.
    let r = create_chain_with(&mut owner, "other", Some(json!(["commerce.orders"]))).await;
    assert_eq!(r.status, StatusCode::CREATED);
    let s = statuses(&mut owner, r.body["id"].as_str().unwrap()).await;
    assert_eq!(s["commerce.catalog"], "enabled");
    assert_eq!(s["commerce.orders"], "enabled");

    // Bỏ hết app của ngách → chỉ app lõi.
    let r = create_chain_with(&mut owner, "retail", Some(json!([]))).await;
    let s = statuses(&mut owner, r.body["id"].as_str().unwrap()).await;
    assert_eq!(s["commerce.catalog"], "not_installed");
    assert_eq!(s["core.settings"], "enabled");

    // App lạ → 400, không tạo gì.
    let before = owner
        .get("/api/chains")
        .await
        .body
        .as_array()
        .unwrap()
        .len();
    let r = create_chain_with(&mut owner, "other", Some(json!(["khong-co"]))).await;
    assert_eq!(
        (r.status, r.code()),
        (StatusCode::BAD_REQUEST, "invalid_app")
    );
    let after = owner
        .get("/api/chains")
        .await
        .body
        .as_array()
        .unwrap()
        .len();
    assert_eq!(before, after);
}

#[sqlx::test(migrations = false)]
async fn install_and_disable_follow_dependencies(pool: PgPool) {
    let app = app(pool.clone()).await;
    let mut owner = Browser::new(&app);
    owner.signup("chu@tiemhoa.test").await;
    let chain = owner.create_chain("Tiệm A").await;
    let mut staff = Browser::new(&app);
    staff.signup("nv@tiemhoa.test").await;
    add_staff(
        &pool,
        &chain,
        "nv@tiemhoa.test",
        &[("orders", "edit"), ("team", "view")],
    )
    .await;
    let url = |app: &str, action: &str| format!("/api/chains/{chain}/apps/{app}/{action}");

    // Chưa cài: quyền "orders" có trong DB nhưng menu không hiện.
    assert_eq!(menus(&mut staff, &chain).await, ["team"]);

    // Cài Đơn hàng → kéo theo Sản phẩm, theo thứ tự phụ thuộc.
    let r = owner
        .post(&url("commerce.orders", "install"), json!({}))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(
        r.body["enabled"],
        json!(["commerce.catalog", "commerce.orders"])
    );
    assert_eq!(menus(&mut staff, &chain).await, ["orders", "team"]);
    // Cài lại: không làm gì.
    let r = owner
        .post(&url("commerce.orders", "install"), json!({}))
        .await;
    assert_eq!(r.body["enabled"], json!([]));

    // Tắt Sản phẩm khi Đơn hàng đang cần → chặn.
    let r = owner
        .post(&url("commerce.catalog", "disable"), json!({}))
        .await;
    assert_eq!((r.status, r.code()), (StatusCode::CONFLICT, "app_required"));
    assert!(r.body["message"].as_str().unwrap().contains("Đơn hàng"));
    // App lõi không tắt được; app lạ → 404.
    let r = owner.post(&url("core.team", "disable"), json!({})).await;
    assert_eq!((r.status, r.code()), (StatusCode::CONFLICT, "core_app"));
    let r = owner.post(&url("khong-co", "disable"), json!({})).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = owner.post(&url("khong-co", "install"), json!({})).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);

    // Tắt Đơn hàng: menu biến mất với mọi người, quyền vẫn giữ trong DB.
    let r = owner
        .post(&url("commerce.orders", "disable"), json!({}))
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{:?}", r.body);
    assert_eq!(menus(&mut staff, &chain).await, ["team"]);
    assert!(!menus(&mut owner, &chain).await.contains(&"orders".into()));
    let s = statuses(&mut owner, &chain).await;
    assert_eq!(s["commerce.orders"], "disabled");
    assert_eq!(s["commerce.catalog"], "enabled");
    let kept: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM member_permissions WHERE chain_id = $1::uuid AND menu_key = 'orders'",
    )
    .bind(&chain)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(kept, 1);
    // Tắt lại: không lỗi.
    let r = owner
        .post(&url("commerce.orders", "disable"), json!({}))
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    // Giờ tắt Sản phẩm được.
    let r = owner
        .post(&url("commerce.catalog", "disable"), json!({}))
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);

    // Bật lại Đơn hàng → bật lại cả Sản phẩm; nhân viên có lại quyền cũ.
    let r = owner
        .post(&url("commerce.orders", "install"), json!({}))
        .await;
    assert_eq!(
        r.body["enabled"],
        json!(["commerce.catalog", "commerce.orders"])
    );
    assert_eq!(menus(&mut staff, &chain).await, ["orders", "team"]);
    // Bật lại không cài lại (vẫn 1 dòng mỗi app).
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM chain_apps WHERE chain_id = $1::uuid")
        .bind(&chain)
        .fetch_one(&pool)
        .await
        .unwrap();
    let core = 9;
    assert_eq!(rows, core + 2);

    let logged: Vec<String> = sqlx::query_scalar(
        "SELECT action FROM audit_log WHERE chain_id = $1::uuid AND action LIKE 'app.%' ORDER BY created_at",
    )
    .bind(&chain)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        logged,
        ["app.install", "app.disable", "app.disable", "app.install"]
    );
}

#[sqlx::test(migrations = false)]
async fn only_owner_manages_apps(pool: PgPool) {
    let app = app(pool.clone()).await;
    let mut owner = Browser::new(&app);
    owner.signup("chu@tiemhoa.test").await;
    let chain = owner.create_chain("Tiệm A").await;
    let mut other = Browser::new(&app);
    other.signup("chu-b@tiemhoa.test").await;
    let chain_b = other.create_chain("Tiệm B").await;

    // Nhân viên có mọi quyền sửa (kể cả dòng quyền "apps" chèn thẳng DB) vẫn 403.
    let mut staff = Browser::new(&app);
    staff.signup("nv@tiemhoa.test").await;
    add_staff(
        &pool,
        &chain,
        "nv@tiemhoa.test",
        &[("apps", "edit"), ("team", "edit"), ("settings", "edit")],
    )
    .await;
    let r = staff.get(&format!("/api/chains/{chain}/apps")).await;
    assert_eq!((r.status, r.code()), (StatusCode::FORBIDDEN, "owner_only"));
    for action in ["install", "disable"] {
        let r = staff
            .post(
                &format!("/api/chains/{chain}/apps/commerce.catalog/{action}"),
                json!({}),
            )
            .await;
        assert_eq!(r.status, StatusCode::FORBIDDEN, "{action}");
    }

    // Người ngoài chuỗi → 404; chủ chuỗi B không cài được vào chuỗi A.
    let r = other.get(&format!("/api/chains/{chain}/apps")).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = other
        .post(
            &format!("/api/chains/{chain}/apps/commerce.catalog/install"),
            json!({}),
        )
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    // Cài ở chuỗi B không ảnh hưởng chuỗi A.
    let r = other
        .post(
            &format!("/api/chains/{chain_b}/apps/commerce.catalog/install"),
            json!({}),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK);
    let s = statuses(&mut owner, &chain).await;
    assert_eq!(s["commerce.catalog"], "not_installed");
}
