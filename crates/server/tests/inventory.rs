//! Sản phẩm + Kho: thêm / sửa / ẩn sản phẩm, SKU không trùng, điều chỉnh tồn theo chi nhánh (quyền chi nhánh,
//! không điều chỉnh 2 lần), Haravan (kiểm token, đồng bộ sản phẩm + tồn, nối sản phẩm tự nhập trùng SKU,
//! chỉ ẩn khi Haravan xác nhận đã xoá, sửa tồn ghi lên Haravan, gỡ kết nối), cách ly doanh nghiệp.
//!
//! Haravan giả = server HTTP nhỏ trong test (như Zernio giả). Chạy thật gọi `https://apis.haravan.com`.
mod common;

use std::sync::{Arc, Mutex};

use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode, header},
    routing::{get, post},
};
use common::*;
use crewmate_apps::{AgentTool, ToolCtx, ToolOutput};
use crewmate_inventory::{Haravan, Inventory, StockCheckTool, sync_chain};
use crewmate_kernel::ids::{ChainId, MemberId};
use serde_json::{Value, json};
use sqlx::PgPool;

const OWNER: &str = "chu@kho.test";
const LAN: &str = "lan@kho.test";
const TOKEN: &str = "hv_private_token_1234";

// ---------- Haravan giả ----------

#[derive(Default)]
struct Fake {
    products: Vec<Value>,
    /// (location_id, variant_id, product_id, on_hand, committed)
    stock: Vec<(i64, i64, i64, i64, i64)>,
    /// Sản phẩm vẫn còn nhưng không hiện trong danh sách (shop xoá giữa lúc đọc → trang dồn lên).
    unlisted: Vec<Value>,
    adjusts: Vec<Value>,
}

type Shared = Arc<Mutex<Fake>>;
type R = (StatusCode, Json<Value>);

fn authed(h: &HeaderMap) -> bool {
    h.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()) == Some(&format!("Bearer {TOKEN}"))
}

fn denied() -> R {
    (
        StatusCode::UNAUTHORIZED,
        Json(json!({ "errors": "Unauthorized" })),
    )
}

fn ids(q: &std::collections::HashMap<String, String>, key: &str) -> Vec<i64> {
    q.get(key)
        .map(|s| s.split(',').filter_map(|x| x.parse().ok()).collect())
        .unwrap_or_default()
}

async fn fake_haravan() -> (String, Shared) {
    let shared: Shared = Arc::default();
    let app = Router::new()
        .route(
            "/com/shop.json",
            get(|h: HeaderMap| async move {
                if !authed(&h) {
                    return denied();
                }
                (StatusCode::OK, Json(json!({ "shop": { "id": 5000, "name": "Shop Hoa Haravan", "domain": "shophoa.myharavan.com" } })))
            }),
        )
        .route(
            "/com/locations.json",
            get(|h: HeaderMap| async move {
                if !authed(&h) {
                    return denied();
                }
                (StatusCode::OK, Json(json!({ "locations": [
                    { "id": 901, "name": "Kho chính", "is_primary": true },
                    { "id": 902, "name": "Kho phụ", "is_primary": false },
                ] })))
            }),
        )
        .route(
            "/com/products.json",
            get(
                |State(s): State<Shared>, h: HeaderMap, Query(q): Query<std::collections::HashMap<String, String>>| async move {
                    if !authed(&h) {
                        return denied();
                    }
                    let page: usize = q.get("page").and_then(|p| p.parse().ok()).unwrap_or(1);
                    let limit: usize = q.get("limit").and_then(|p| p.parse().ok()).unwrap_or(50);
                    let mut all = s.lock().unwrap().products.clone();
                    // Như Haravan thật: id giảm dần.
                    all.sort_by_key(|p| -p["id"].as_i64().unwrap());
                    let items: Vec<Value> = all.into_iter().skip((page - 1) * limit).take(limit).collect();
                    (StatusCode::OK, Json(json!({ "products": items })))
                },
            ),
        )
        .route(
            "/com/products/{id}",
            get(|State(s): State<Shared>, h: HeaderMap, Path(file): Path<String>| async move {
                if !authed(&h) {
                    return denied();
                }
                let id: i64 = file.trim_end_matches(".json").parse().unwrap_or(0);
                let f = s.lock().unwrap();
                match f.products.iter().chain(f.unlisted.iter()).find(|p| p["id"] == id) {
                    Some(p) => (StatusCode::OK, Json(json!({ "product": p }))),
                    None => (StatusCode::NOT_FOUND, Json(json!({ "errors": "Not Found" }))),
                }
            }),
        )
        .route(
            "/com/inventory_locations.json",
            get(
                |State(s): State<Shared>, h: HeaderMap, Query(q): Query<std::collections::HashMap<String, String>>| async move {
                    if !authed(&h) {
                        return denied();
                    }
                    let locs = ids(&q, "location_ids");
                    let vars = ids(&q, "variant_ids");
                    let rows: Vec<Value> = s
                        .lock()
                        .unwrap()
                        .stock
                        .iter()
                        .enumerate()
                        .filter(|(_, (l, v, ..))| locs.contains(l) && (vars.is_empty() || vars.contains(v)))
                        .map(|(i, (l, v, p, on, com))| json!({
                            "id": i + 1, "loc_id": l, "variant_id": v, "product_id": p,
                            "qty_onhand": on, "qty_commited": com, "qty_incoming": 0, "qty_available": on - com,
                        }))
                        .collect();
                    (StatusCode::OK, Json(json!({ "inventory_locations": rows })))
                },
            ),
        )
        .route(
            "/com/inventories/adjustorset.json",
            post(|State(s): State<Shared>, h: HeaderMap, Json(body): Json<Value>| async move {
                if !authed(&h) {
                    return denied();
                }
                let inv = &body["inventory"];
                let loc = inv["location_id"].as_i64().unwrap();
                let mut f = s.lock().unwrap();
                f.adjusts.push(body.clone());
                for li in inv["line_items"].as_array().unwrap() {
                    let v = li["product_variant_id"].as_i64().unwrap();
                    let p = li["product_id"].as_i64().unwrap();
                    let qty = li["quantity"].as_i64().unwrap();
                    assert_eq!(inv["type"], "adjust");
                    match f.stock.iter_mut().find(|(l, vv, ..)| *l == loc && *vv == v) {
                        Some(row) => row.3 += qty,
                        None => f.stock.push((loc, v, p, qty, 0)),
                    }
                }
                (StatusCode::CREATED, Json(json!({ "inventory": { "id": 1, "location_id": loc } })))
            }),
        )
        .with_state(shared.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (format!("http://{addr}"), shared)
}

fn hv_product(id: i64, title: &str, published: bool, variants: Value) -> Value {
    json!({
        "id": id, "title": title, "product_type": "Hoa bó", "body_html": "<p>Hoa <b>tươi</b> mỗi ngày</p>",
        "published_at": if published { json!("2026-12-01T00:00:00Z") } else { Value::Null },
        "variants": variants,
    })
}

fn hv_variant(id: i64, title: &str, sku: &str, price: f64, tracked: bool) -> Value {
    json!({ "id": id, "title": title, "sku": sku, "price": price,
            "inventory_management": if tracked { json!("haravan") } else { Value::Null } })
}

// ---------- Khung test ----------

struct T {
    app: Router,
    pool: PgPool,
    state: crewmate_server::AppState,
    owner: Browser,
    chain: String,
    branch: String,
    fake: Shared,
}

async fn setup(pool: &PgPool) -> T {
    let (base, fake) = fake_haravan().await;
    let mut state = state(pool.clone(), true).await;
    state.inventory = Inventory::with_haravan(
        pool.clone(),
        state.config.cipher.clone(),
        Haravan::new(base),
    );
    let app = crewmate_server::build_router(state.clone());
    let mut owner = Browser::new(&app);
    owner.signup(OWNER).await;
    let chain = owner.create_chain("Shop Hoa").await;
    let branch: String =
        sqlx::query_scalar("SELECT id::text FROM branches WHERE chain_id = $1::uuid")
            .bind(&chain)
            .fetch_one(pool)
            .await
            .unwrap();
    T {
        app,
        pool: pool.clone(),
        state,
        owner,
        chain,
        branch,
        fake,
    }
}

fn url(chain: &str, rest: &str) -> String {
    format!("/api/chains/{chain}/{rest}")
}

async fn install(b: &mut Browser, chain: &str, app: &str) {
    let r = b
        .post(&url(chain, &format!("apps/{app}/install")), json!({}))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
}

async fn add_product(b: &mut Browser, chain: &str, body: Value) -> Value {
    let r = b.post(&url(chain, "products"), body).await;
    assert_eq!(r.status, StatusCode::CREATED, "{:?}", r.body);
    r.body
}

async fn add_branch(b: &mut Browser, chain: &str, name: &str) -> String {
    let day = json!({ "closed": false, "open": "08:00", "close": "21:00" });
    let r = b
        .post(
            &url(chain, "branches"),
            json!({ "name": name, "opening_hours": vec![day; 7] }),
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{:?}", r.body);
    r.body["id"].as_str().unwrap().to_owned()
}

/// Nhân viên với quyền menu + chi nhánh (thẳng trong DB).
async fn add_staff(t: &T, email: &str, perms: &[(&str, &str)], branches: &[&str]) -> Browser {
    let mut b = Browser::new(&t.app);
    b.signup(email).await;
    let member: String = sqlx::query_scalar(
        "INSERT INTO members (id, chain_id, kind, user_id, display_name, all_branches)
         SELECT gen_random_uuid(), $1::uuid, 'human', id, name, false FROM users WHERE email = $2
         RETURNING id::text",
    )
    .bind(&t.chain)
    .bind(email)
    .fetch_one(&t.pool)
    .await
    .unwrap();
    for (menu, level) in perms {
        sqlx::query("INSERT INTO member_permissions (chain_id, member_id, menu_key, level) VALUES ($1::uuid, $2::uuid, $3, $4)")
            .bind(&t.chain)
            .bind(&member)
            .bind(menu)
            .bind(level)
            .execute(&t.pool)
            .await
            .unwrap();
    }
    for br in branches {
        sqlx::query("INSERT INTO member_branches (chain_id, member_id, branch_id) VALUES ($1::uuid, $2::uuid, $3::uuid)")
            .bind(&t.chain)
            .bind(&member)
            .bind(br)
            .execute(&t.pool)
            .await
            .unwrap();
    }
    b
}

async fn stock(b: &mut Browser, chain: &str, query: &str) -> Value {
    let r = b.get(&url(chain, &format!("inventory?{query}"))).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    r.body
}

fn adjust_body(variant: &str, branch: &str, mode: &str, qty: i64, reason: &str) -> Value {
    json!({ "request_id": new_request_id(), "variant_id": variant, "branch_id": branch,
            "mode": mode, "quantity": qty, "reason": reason, "note": "" })
}

// ---------- Sản phẩm ----------

#[sqlx::test(migrations = false)]
async fn products_crud_sku_and_isolation(pool: PgPool) {
    let mut t = setup(&pool).await;
    let chain = t.chain.clone();

    // App chưa cài → như route không tồn tại.
    let r = t.owner.get(&url(&chain, "products")).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    install(&mut t.owner, &chain, "commerce.catalog").await;

    let rid = new_request_id();
    let body = json!({
        "request_id": rid, "name": "Áo thun cổ tròn", "category": "Áo", "unit": "cái",
        "variants": [
            { "name": "Đỏ / M", "sku": "AO-DO-M", "price": 150000 },
            { "name": "Đỏ / L", "sku": "AO-DO-L", "price": 160000 },
        ],
    });
    let p = add_product(&mut t.owner, &chain, body.clone()).await;
    let pid = p["id"].as_str().unwrap().to_owned();
    assert_eq!(p["variants"].as_array().unwrap().len(), 2);
    // Gửi lại cùng request_id → không tạo trùng.
    let again = t.owner.post(&url(&chain, "products"), body).await;
    assert_eq!(
        (again.status, again.body["id"].as_str()),
        (StatusCode::OK, Some(pid.as_str()))
    );

    // SKU không trùng giữa các sản phẩm (không phân biệt hoa thường); 2 phiên bản không trùng tên.
    let r = t
        .owner
        .post(
            &url(&chain, "products"),
            json!({ "name": "Áo khác", "variants": [{ "sku": "ao-do-m", "price": 1 }] }),
        )
        .await;
    assert_eq!((r.status, r.code()), (StatusCode::CONFLICT, "sku_taken"));
    let r = t
        .owner
        .post(&url(&chain, "products"), json!({ "name": "X", "variants": [{ "name": "A", "price": 1 }, { "name": "a", "price": 2 }] }))
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    let r = t
        .owner
        .post(
            &url(&chain, "products"),
            json!({ "name": "X", "variants": [] }),
        )
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);

    // Tìm không dấu, tìm theo SKU.
    let r = t.owner.get(&url(&chain, "products?q=ao%20thun")).await;
    assert_eq!(r.body["total"], 1, "{:?}", r.body);
    let r = t.owner.get(&url(&chain, "products?q=DO-L")).await;
    assert_eq!(r.body["total"], 1);

    // Sửa: bỏ 1 phiên bản → ẩn (không xoá), đổi mã chéo giữa 2 phiên bản được.
    let v0 = p["variants"][0]["id"].as_str().unwrap();
    let v1 = p["variants"][1]["id"].as_str().unwrap();
    let r = t
        .owner
        .put(
            &url(&chain, &format!("products/{pid}")),
            json!({ "name": "Áo thun", "category": "Áo", "variants": [
                { "id": v0, "name": "Đỏ / M", "sku": "AO-DO-L", "price": 155000 },
                { "id": v1, "name": "Đỏ / L", "sku": "AO-DO-M", "price": 160000 },
                { "name": "Đỏ / XL", "sku": "AO-DO-XL", "price": 170000 },
            ] }),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["variants"][0]["sku"], "AO-DO-L");
    let r = t
        .owner
        .put(
            &url(&chain, &format!("products/{pid}")),
            json!({ "name": "Áo thun", "variants": [{ "id": v0, "name": "Đỏ / M", "sku": "AO-DO-L", "price": 155000 }] }),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    let statuses: Vec<&str> = r.body["variants"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["status"].as_str().unwrap())
        .collect();
    assert_eq!(statuses, ["active", "hidden", "hidden"]);

    // Ẩn sản phẩm → không có trong danh sách đang bán.
    let r = t
        .owner
        .post(
            &url(&chain, &format!("products/{pid}/status")),
            json!({ "status": "hidden" }),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(t.owner.get(&url(&chain, "products")).await.body["total"], 0);
    assert_eq!(
        t.owner
            .get(&url(&chain, "products?status=hidden"))
            .await
            .body["total"],
        1
    );

    // Nhân viên chỉ xem: không sửa được. Không có quyền: 403.
    let mut viewer = add_staff(&t, LAN, &[("products", "view")], &[&t.branch]).await;
    assert_eq!(
        viewer.get(&url(&chain, "products?status=all")).await.status,
        StatusCode::OK
    );
    let r = viewer
        .post(
            &url(&chain, &format!("products/{pid}/status")),
            json!({ "status": "active" }),
        )
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);

    // Doanh nghiệp khác: không thấy sản phẩm của doanh nghiệp này (dùng id trong URL của mình → 404).
    let mut other = Browser::new(&t.app);
    other.signup("chu2@kho.test").await;
    let chain2 = other.create_chain("Shop Khác").await;
    install(&mut other, &chain2, "commerce.catalog").await;
    assert_eq!(
        other
            .get(&url(&chain2, &format!("products/{pid}")))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        other.get(&url(&chain, "products")).await.status,
        StatusCode::NOT_FOUND
    );
    // SKU chỉ duy nhất trong 1 doanh nghiệp.
    add_product(
        &mut other,
        &chain2,
        json!({ "name": "Áo", "variants": [{ "sku": "AO-DO-L", "price": 1 }] }),
    )
    .await;
}

// ---------- Kho (không Haravan) ----------

#[sqlx::test(migrations = false)]
async fn stock_adjust_by_branch(pool: PgPool) {
    let mut t = setup(&pool).await;
    let chain = t.chain.clone();
    let b1 = t.branch.clone();
    // Cài Kho tự cài kèm Sản phẩm.
    install(&mut t.owner, &chain, "inventory").await;
    let b2 = add_branch(&mut t.owner, &chain, "Chi nhánh 2").await;
    let p = add_product(&mut t.owner, &chain, json!({ "name": "Hoa hồng đỏ", "unit": "bó", "variants": [{ "sku": "HH-01", "price": 300000 }] })).await;
    let v = p["variants"][0]["id"].as_str().unwrap().to_owned();

    let page = stock(&mut t.owner, &chain, "").await;
    assert_eq!(page["branches"].as_array().unwrap().len(), 2);
    assert_eq!(page["rows"][0]["levels"][0]["on_hand"], 0);

    // Kiểm kê: đặt 10; rồi bán lẻ -3; trừ quá → 400.
    let r = t
        .owner
        .post(
            &url(&chain, "inventory/adjust"),
            adjust_body(&v, &b1, "set", 10, "count"),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(
        (r.body["delta"].as_i64(), r.body["haravan"].as_bool()),
        (Some(10), Some(false))
    );
    let body = adjust_body(&v, &b1, "delta", -3, "damaged");
    let r = t
        .owner
        .post(&url(&chain, "inventory/adjust"), body.clone())
        .await;
    assert_eq!(r.body["level"]["on_hand"], 7, "{:?}", r.body);
    // Gửi lại cùng request_id → không trừ lần 2.
    let r = t.owner.post(&url(&chain, "inventory/adjust"), body).await;
    assert_eq!(
        (r.status, r.body["level"]["on_hand"].as_i64()),
        (StatusCode::OK, Some(7))
    );
    let r = t
        .owner
        .post(
            &url(&chain, "inventory/adjust"),
            adjust_body(&v, &b1, "delta", -8, "damaged"),
        )
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    let r = t
        .owner
        .post(
            &url(&chain, "inventory/adjust"),
            adjust_body(&v, &b1, "delta", 1, "sync"),
        )
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);

    // Lịch sử: 2 lần, mới trước.
    let r = t.owner.get(&url(&chain, "inventory/moves")).await;
    let moves = r.body.as_array().unwrap();
    assert_eq!(moves.len(), 2, "{moves:?}");
    assert_eq!(
        (moves[0]["delta"].as_i64(), moves[0]["reason"].as_str()),
        (Some(-3), Some("damaged"))
    );
    assert_eq!(moves[0]["member_name"], "Chủ tiệm");

    // Ngưỡng sắp hết ở chi nhánh 1 = 7 → lọc "sắp hết" ra; chi nhánh 2 = 0 → "hết hàng".
    let r = t
        .owner
        .put(
            &url(&chain, "inventory/settings"),
            json!({ "variant_id": v, "reorder": { "branch_id": b1, "reorder_point": 7 } }),
        )
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{:?}", r.body);
    assert_eq!(stock(&mut t.owner, &chain, "filter=low").await["total"], 1);
    assert_eq!(
        stock(&mut t.owner, &chain, &format!("filter=out&branch_id={b1}")).await["total"],
        0
    );
    assert_eq!(stock(&mut t.owner, &chain, "filter=out").await["total"], 1);

    // Nhân viên kho chỉ chi nhánh 2: thấy 1 chi nhánh, không sửa được chi nhánh 1.
    let mut lan = add_staff(&t, LAN, &[("inventory", "edit")], &[&b2]).await;
    let page = stock(&mut lan, &chain, "").await;
    assert_eq!(page["branches"].as_array().unwrap().len(), 1);
    assert_eq!(page["branches"][0]["id"], b2.as_str());
    let r = lan
        .post(
            &url(&chain, "inventory/adjust"),
            adjust_body(&v, &b1, "delta", 5, "newproduct"),
        )
        .await;
    assert_eq!(
        (r.status, r.code()),
        (StatusCode::FORBIDDEN, "forbidden_branch")
    );
    let r = lan
        .get(&url(&chain, &format!("inventory?branch_id={b1}")))
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    let r = lan
        .post(
            &url(&chain, "inventory/adjust"),
            adjust_body(&v, &b2, "delta", 5, "newproduct"),
        )
        .await;
    assert_eq!(r.body["level"]["on_hand"], 5, "{:?}", r.body);
    // Lịch sử của nhân viên chỉ có chi nhánh 2.
    assert_eq!(
        lan.get(&url(&chain, "inventory/moves"))
            .await
            .body
            .as_array()
            .unwrap()
            .len(),
        1
    );

    // Tắt theo dõi tồn → không điều chỉnh được, nằm ở lọc "không theo dõi".
    let r = t
        .owner
        .put(
            &url(&chain, "inventory/settings"),
            json!({ "variant_id": v, "tracked": false }),
        )
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    let r = t
        .owner
        .post(
            &url(&chain, "inventory/adjust"),
            adjust_body(&v, &b1, "delta", 1, "newproduct"),
        )
        .await;
    assert_eq!((r.status, r.code()), (StatusCode::CONFLICT, "not_tracked"));
    assert_eq!(
        stock(&mut t.owner, &chain, "filter=untracked").await["total"],
        1
    );
    t.owner
        .put(
            &url(&chain, "inventory/settings"),
            json!({ "variant_id": v, "tracked": true }),
        )
        .await;

    // Công cụ agent: chỉ chi nhánh trong phạm vi agent; còn / hết do code tính.
    let mut conn = pool.acquire().await.unwrap();
    let chain_id: ChainId = chain.parse().unwrap();
    let ctx = |branches: Option<Vec<&str>>| ToolCtx {
        chain_id,
        agent_id: MemberId::new(),
        branch_ids: branches.map(|b| b.iter().map(|x| x.parse().unwrap()).collect()),
        knowledge_folders: vec![],
        is_test: true,
    };
    let out = StockCheckTool
        .call(&mut conn, &ctx(None), json!({ "query": "hoa hong" }))
        .await
        .unwrap();
    let ToolOutput::Data(d) = out else { panic!() };
    assert_eq!(d["items"][0]["in_stock"], true, "{d:?}");
    assert_eq!(d["items"][0]["branches"].as_array().unwrap().len(), 2);
    let out = StockCheckTool
        .call(
            &mut conn,
            &ctx(Some(vec![&b1])),
            json!({ "query": "HH-01" }),
        )
        .await
        .unwrap();
    let ToolOutput::Data(d) = out else { panic!() };
    assert_eq!(d["items"][0]["branches"][0]["available"], 7, "{d:?}");

    // Doanh nghiệp khác dùng id phiên bản / chi nhánh của doanh nghiệp này → 404 / 403.
    let mut other = Browser::new(&t.app);
    other.signup("chu2@kho.test").await;
    let chain2 = other.create_chain("Shop Khác").await;
    install(&mut other, &chain2, "inventory").await;
    let b_other: String =
        sqlx::query_scalar("SELECT id::text FROM branches WHERE chain_id = $1::uuid")
            .bind(&chain2)
            .fetch_one(&pool)
            .await
            .unwrap();
    let r = other
        .post(
            &url(&chain2, "inventory/adjust"),
            adjust_body(&v, &b_other, "delta", 1, "newproduct"),
        )
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = other.get(&url(&chain2, "inventory/moves")).await;
    assert!(r.body.as_array().unwrap().is_empty());
}

// ---------- Haravan ----------

#[sqlx::test(migrations = false)]
async fn haravan_sync_and_push(pool: PgPool) {
    let mut t = setup(&pool).await;
    let chain = t.chain.clone();
    let b1 = t.branch.clone();
    install(&mut t.owner, &chain, "inventory").await;
    // Sản phẩm tự nhập trước, trùng SKU với Haravan → được nối vào, không tạo trùng.
    let local = add_product(
        &mut t.owner,
        &chain,
        json!({ "name": "Hoa cúc (tự nhập)", "variants": [{ "sku": "CUC-01", "price": 90000 }] }),
    )
    .await;
    {
        let mut f = t.fake.lock().unwrap();
        f.products = vec![
            hv_product(
                101,
                "Hoa hồng",
                true,
                json!([
                    hv_variant(1011, "Đỏ", "HONG-DO", 300000.0, true),
                    hv_variant(1012, "Trắng", "", 320000.0, true),
                ]),
            ),
            hv_product(
                102,
                "Hoa cúc",
                true,
                json!([hv_variant(1021, "Default Title", "CUC-01", 120000.0, true)]),
            ),
            hv_product(
                103,
                "Thiệp",
                false,
                json!([hv_variant(1031, "Default Title", "THIEP", 10000.0, false)]),
            ),
        ];
        f.stock = vec![
            (901, 1011, 101, 12, 2),
            (901, 1021, 102, 5, 0),
            (902, 1011, 101, 99, 0),
        ];
    }

    // Chỉ chủ doanh nghiệp; token sai → không lưu.
    let mut lan = add_staff(&t, LAN, &[("inventory", "edit")], &[&b1]).await;
    let r = lan
        .put(&url(&chain, "haravan"), json!({ "token": TOKEN }))
        .await;
    assert_eq!((r.status, r.code()), (StatusCode::FORBIDDEN, "owner_only"));
    let r = t
        .owner
        .put(
            &url(&chain, "haravan"),
            json!({ "token": "sai_token_khong_dung" }),
        )
        .await;
    assert_eq!(
        (r.status, r.code()),
        (StatusCode::BAD_REQUEST, "invalid_token")
    );
    let r = t
        .owner
        .put(&url(&chain, "haravan"), json!({ "token": TOKEN }))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["shop_name"], "Shop Hoa Haravan");
    assert_eq!(r.body["token_hint"], "1234");
    assert!(r.body.get("token").is_none());
    // Kho chính tự gắn chi nhánh đầu tiên.
    let locs = r.body["locations"].as_array().unwrap();
    assert_eq!(
        (locs[0]["id"].as_i64(), locs[0]["branch_id"].as_str()),
        (Some(901), Some(b1.as_str()))
    );
    assert!(locs[1]["branch_id"].is_null());
    let stored: String = sqlx::query_scalar("SELECT token_enc FROM haravan_shops")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(!stored.contains(TOKEN));

    let chain_id: ChainId = chain.parse().unwrap();
    let report = sync_chain(&t.state.inventory, chain_id).await.unwrap();
    assert_eq!(report.products, 3);

    let r = t
        .owner
        .get(&url(&chain, "products?status=all&source=haravan"))
        .await;
    assert_eq!(r.body["total"], 3, "{:?}", r.body);
    let hong = r.body["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "Hoa hồng")
        .unwrap()
        .clone();
    assert_eq!(hong["category"], "Hoa bó");
    assert_eq!(hong["description"], "Hoa tươi mỗi ngày");
    assert_eq!(hong["variants"][0]["price"], 300000);
    assert!(hong["variants"][1]["sku"].is_null());
    // Sản phẩm tự nhập trùng SKU được nối (vẫn 1 sản phẩm, tên theo Haravan).
    let cuc = t
        .owner
        .get(&url(
            &chain,
            &format!("products/{}", local["id"].as_str().unwrap()),
        ))
        .await;
    assert_eq!(
        (cuc.body["name"].as_str(), cuc.body["managed_by"].as_str()),
        (Some("Hoa cúc"), Some("haravan"))
    );
    assert_eq!(cuc.body["variants"][0]["price"], 120000);
    // Chưa đăng bán trên Haravan → ẩn.
    let thiep = r.body["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "Thiệp")
        .unwrap();
    assert_eq!(thiep["status"], "hidden");

    // Tồn: chỉ kho đã gắn (901 → chi nhánh 1); có thể bán = tồn - đang giữ.
    let page = stock(&mut t.owner, &chain, "q=hong").await;
    let red = page["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["variant_name"] == "Đỏ")
        .unwrap();
    assert_eq!(
        (
            red["haravan"].as_bool(),
            red["levels"][0]["on_hand"].as_i64(),
            red["levels"][0]["available"].as_i64()
        ),
        (Some(true), Some(12), Some(10))
    );

    // Tên / giá do Haravan quản → khoá; nhóm, mô tả sửa được.
    let pid = hong["id"].as_str().unwrap();
    let mut edit = json!({
        "name": "Hoa hồng Đà Lạt", "category": "Hoa", "description": "", "unit": "bó", "status": "active",
        "variants": hong["variants"].as_array().unwrap().iter().map(|v| json!({ "id": v["id"], "name": v["name"], "sku": v["sku"], "price": v["price"], "status": v["status"] })).collect::<Vec<_>>(),
    });
    let r = t
        .owner
        .put(&url(&chain, &format!("products/{pid}")), edit.clone())
        .await;
    assert_eq!(
        (r.status, r.code()),
        (StatusCode::CONFLICT, "managed_externally")
    );
    edit["name"] = json!("Hoa hồng");
    let r = t
        .owner
        .put(&url(&chain, &format!("products/{pid}")), edit)
        .await;
    assert_eq!(
        (r.status, r.body["category"].as_str()),
        (StatusCode::OK, Some("Hoa")),
        "{:?}",
        r.body
    );
    let r = t
        .owner
        .post(
            &url(&chain, &format!("products/{pid}/status")),
            json!({ "status": "hidden" }),
        )
        .await;
    assert_eq!(r.code(), "managed_externally");
    let red_id = red["variant_id"].as_str().unwrap().to_owned();
    let r = t
        .owner
        .put(
            &url(&chain, "inventory/settings"),
            json!({ "variant_id": red_id, "tracked": false }),
        )
        .await;
    assert_eq!(r.code(), "managed_externally");

    // Sửa tồn ở chi nhánh đã gắn → ghi lên Haravan (chênh lệch từ số đọc lại), rồi đọc lại.
    t.fake.lock().unwrap().stock[0].3 = 15; // ai đó vừa nhập thêm trên Haravan
    let body = adjust_body(&red_id, &b1, "set", 20, "count");
    let r = t
        .owner
        .post(&url(&chain, "inventory/adjust"), body.clone())
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(
        (
            r.body["delta"].as_i64(),
            r.body["haravan"].as_bool(),
            r.body["level"]["on_hand"].as_i64()
        ),
        (Some(5), Some(true), Some(20))
    );
    {
        let f = t.fake.lock().unwrap();
        assert_eq!(f.adjusts.len(), 1);
        let a = &f.adjusts[0]["inventory"];
        assert_eq!(
            (a["location_id"].as_i64(), a["reason"].as_str()),
            (Some(901), Some("newproduct"))
        );
        assert_eq!(a["line_items"][0]["quantity"], 5);
        assert_eq!(a["line_items"][0]["product_id"], 101);
    }
    // Gửi lại cùng request_id → không ghi lên Haravan lần 2.
    let r = t.owner.post(&url(&chain, "inventory/adjust"), body).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(t.fake.lock().unwrap().adjusts.len(), 1);
    // Trừ: lý do giữ nguyên.
    let r = t
        .owner
        .post(
            &url(&chain, "inventory/adjust"),
            adjust_body(&red_id, &b1, "delta", -2, "damaged"),
        )
        .await;
    assert_eq!(r.body["level"]["on_hand"], 18, "{:?}", r.body);
    assert_eq!(
        t.fake.lock().unwrap().adjusts[1]["inventory"]["reason"],
        "damaged"
    );

    // Haravan: sản phẩm 102 không còn trong danh sách nhưng vẫn còn (hỏi lại) → giữ; 101 bị xoá thật → ẩn.
    {
        let mut f = t.fake.lock().unwrap();
        let cuc = f.products.remove(1);
        f.unlisted.push(cuc);
        f.products.remove(0);
        f.stock[1].3 = 3;
    }
    let report = sync_chain(&t.state.inventory, chain_id).await.unwrap();
    assert_eq!(report.hidden, 1);
    let r = t.owner.get(&url(&chain, &format!("products/{pid}"))).await;
    assert_eq!(r.body["status"], "hidden");
    let r = t
        .owner
        .get(&url(
            &chain,
            &format!("products/{}", local["id"].as_str().unwrap()),
        ))
        .await;
    assert_eq!(r.body["status"], "active");
    // Tồn đổi trên Haravan → ghi lịch sử "đồng bộ".
    let moves = t.owner.get(&url(&chain, "inventory/moves")).await;
    let sync_move = moves
        .body
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["reason"] == "sync")
        .unwrap();
    assert_eq!(
        (
            sync_move["delta"].as_i64(),
            sync_move["on_hand_after"].as_i64()
        ),
        (Some(-2), Some(3))
    );
    assert!(sync_move["member_name"].is_null());

    // Gắn kho phụ vào chi nhánh đã gắn → 409; vào chi nhánh mới → được.
    let r = t
        .owner
        .put(
            &url(&chain, "haravan/locations/902"),
            json!({ "branch_id": b1 }),
        )
        .await;
    assert_eq!((r.status, r.code()), (StatusCode::CONFLICT, "branch_taken"));
    let b2 = add_branch(&mut t.owner, &chain, "Chi nhánh 2").await;
    let r = t
        .owner
        .put(
            &url(&chain, "haravan/locations/902"),
            json!({ "branch_id": b2 }),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);

    // Nhân viên kho bấm đồng bộ ngay được; xem trạng thái được, không thấy token.
    let r = lan.post(&url(&chain, "haravan/sync"), json!({})).await;
    assert_eq!(r.status, StatusCode::ACCEPTED, "{:?}", r.body);
    let r = lan.get(&url(&chain, "haravan")).await;
    assert_eq!(r.body["connected"], true);

    // Gỡ kết nối: sản phẩm giữ, thành tự quản lý (sửa tên được).
    let r = lan.delete(&url(&chain, "haravan")).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    let r = t.owner.delete(&url(&chain, "haravan")).await;
    assert_eq!(
        (r.status, r.body["connected"].as_bool()),
        (StatusCode::OK, Some(false))
    );
    let r = t
        .owner
        .get(&url(
            &chain,
            &format!("products/{}", local["id"].as_str().unwrap()),
        ))
        .await;
    assert!(r.body["managed_by"].is_null());
    let page = stock(&mut t.owner, &chain, &format!("q=cuc&branch_id={b1}")).await;
    assert_eq!(
        (
            page["rows"][0]["haravan"].as_bool(),
            page["rows"][0]["levels"][0]["on_hand"].as_i64()
        ),
        (Some(false), Some(3))
    );
    let audit: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM audit_log WHERE action LIKE 'inventory.haravan.%'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(audit, 3);
}
