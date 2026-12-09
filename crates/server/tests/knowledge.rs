//! Test HTTP cho Tri thức (docs/09-core.md mục 10, 15). Cần Postgres dev đang chạy.

mod common;

use axum::http::StatusCode;
use common::*;
use crewmate_apps::InstallCtx;
use crewmate_kernel::ids::{ChainId, MemberId};
use serde_json::{Value, json};
use sqlx::PgPool;

const POLICY: &str = "Tiệm mở cửa 7h–21h mỗi ngày.

# Giao hàng
Giao nội thành trong 2 giờ, phí 30.000đ. Đơn từ 500.000đ miễn phí giao.

# Đổi trả
Hoa héo trong 24 giờ đầu được đổi bó mới.";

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

fn kn(chain: &str, rest: &str) -> String {
    format!("/api/chains/{chain}/knowledge/{rest}")
}

async fn folder_named(b: &mut Browser, chain: &str, name: &str) -> String {
    let r = b.get(&kn(chain, "folders")).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    r.body
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["name"] == name)
        .unwrap_or_else(|| panic!("không có thư mục {name}: {:?}", r.body))["id"]
        .as_str()
        .unwrap()
        .to_owned()
}

async fn add_doc(b: &mut Browser, chain: &str, folder: &str, title: &str, content: &str) -> Value {
    let r = b
        .post(
            &kn(chain, "docs"),
            json!({ "folder_id": folder, "title": title, "kind": "policy", "content": content }),
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{:?}", r.body);
    r.body
}

async fn search(b: &mut Browser, chain: &str, q: &str) -> Vec<Value> {
    let r = b
        .get(&format!(
            "{}?q={}",
            kn(chain, "search"),
            q.replace(' ', "%20")
        ))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    r.body.as_array().unwrap().clone()
}

#[sqlx::test(migrations = false)]
async fn docs_are_chunked_and_searchable(pool: PgPool) {
    let app = app(pool).await;
    let mut owner = Browser::new(&app);
    owner.signup("chu@tiemhoa.test").await;
    let chain = owner.create_chain("Tiệm Hoa").await;

    // Cài app Tri thức tạo sẵn thư mục "Chung".
    let general = folder_named(&mut owner, &chain, "Chung").await;
    let doc = add_doc(&mut owner, &chain, &general, "Chính sách", POLICY).await;
    assert_eq!(doc["chunk_count"], 3);
    let doc_id = doc["id"].as_str().unwrap().to_owned();

    // Gõ không dấu vẫn ra đúng mục.
    let hits = search(&mut owner, &chain, "phi giao hang").await;
    assert_eq!(hits[0]["heading"], "Chính sách › Giao hàng", "{hits:?}");
    assert_eq!(hits[0]["doc_id"], doc_id.as_str());
    let hits = search(&mut owner, &chain, "hoa bi heo thi sao").await;
    assert_eq!(hits[0]["heading"], "Chính sách › Đổi trả", "{hits:?}");
    // Không liên quan → không có gì.
    assert!(search(&mut owner, &chain, "karaoke").await.is_empty());

    // Sửa nội dung → cắt lại đoạn, câu cũ không còn.
    let r = owner
        .patch(
            &kn(&chain, &format!("docs/{doc_id}")),
            json!({ "folder_id": general, "title": "Chính sách", "kind": "policy", "content": "Chỉ nhận đặt trước qua điện thoại." }),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["chunk_count"], 1);
    assert!(search(&mut owner, &chain, "giao hang").await.is_empty());
    assert_eq!(search(&mut owner, &chain, "dat truoc").await.len(), 1);

    let list = owner.get(&kn(&chain, "docs")).await;
    assert_eq!(list.body[0]["title"], "Chính sách");
    assert!(list.body[0].get("content").is_none());
    let one = owner.get(&kn(&chain, &format!("docs/{doc_id}"))).await;
    assert_eq!(one.body["content"], "Chỉ nhận đặt trước qua điện thoại.");

    // Xoá tài liệu → tìm không ra nữa.
    let r = owner.delete(&kn(&chain, &format!("docs/{doc_id}"))).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    assert!(search(&mut owner, &chain, "dat truoc").await.is_empty());
    let r = owner.get(&kn(&chain, &format!("docs/{doc_id}"))).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = false)]
async fn folder_rules_and_validation(pool: PgPool) {
    let app = app(pool.clone()).await;
    let mut owner = Browser::new(&app);
    owner.signup("chu@tiemhoa.test").await;
    let chain = owner.create_chain("Tiệm Hoa").await;
    let general = folder_named(&mut owner, &chain, "Chung").await;

    let r = owner
        .post(&kn(&chain, "folders"), json!({ "name": "Hỏi đáp" }))
        .await;
    assert_eq!(r.status, StatusCode::CREATED);
    let faq = r.body["id"].as_str().unwrap().to_owned();
    // Trùng tên (không phân biệt hoa thường).
    let r = owner
        .post(&kn(&chain, "folders"), json!({ "name": "hỏi ĐÁP" }))
        .await;
    assert_eq!(
        (r.status, r.code()),
        (StatusCode::CONFLICT, "folder_name_taken")
    );
    let r = owner
        .patch(
            &kn(&chain, &format!("folders/{general}")),
            json!({ "name": "HỎI ĐÁP" }),
        )
        .await;
    assert_eq!(r.code(), "folder_name_taken");
    let r = owner
        .patch(
            &kn(&chain, &format!("folders/{general}")),
            json!({ "name": "Thông tin tiệm" }),
        )
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);

    // Thư mục còn tài liệu → không xoá được; chuyển tài liệu đi rồi xoá được.
    let doc = add_doc(
        &mut owner,
        &chain,
        &faq,
        "Hỏi đáp",
        "Hỏi: Có giao không?\nĐáp: Có.",
    )
    .await;
    let r = owner.delete(&kn(&chain, &format!("folders/{faq}"))).await;
    assert_eq!(
        (r.status, r.code()),
        (StatusCode::CONFLICT, "folder_not_empty")
    );
    let r = owner
        .patch(
            &kn(&chain, &format!("docs/{}", doc["id"].as_str().unwrap())),
            json!({ "folder_id": general, "title": "Hỏi đáp", "kind": "faq", "content": "Hỏi: Có giao không?\nĐáp: Có." }),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.body["kind"], "faq");
    let r = owner.delete(&kn(&chain, &format!("folders/{faq}"))).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);

    // Dữ liệu sai.
    let bad = |content: Value| json!({ "folder_id": general, "title": "A", "kind": "info", "content": content });
    for body in [
        bad(json!("   \n ")),
        bad(json!("x".repeat(50_001))),
        bad(json!("có ký tự \u{0007} lạ")),
        json!({ "folder_id": general, "title": "", "kind": "info", "content": "abc" }),
    ] {
        let r = owner.post(&kn(&chain, "docs"), body).await;
        assert_eq!(r.status, StatusCode::BAD_REQUEST, "{:?}", r.body);
    }
    let r = owner
        .post(
            &kn(&chain, "docs"),
            json!({ "folder_id": general, "title": "A", "kind": "khac", "content": "abc" }),
        )
        .await;
    assert!(r.status.is_client_error());
    let r = owner.get(&format!("{}?q=a", kn(&chain, "search"))).await;
    assert_eq!(
        (r.status, r.code()),
        (StatusCode::BAD_REQUEST, "invalid_query")
    );

    // Mọi thay đổi ghi nhật ký.
    let logged: Vec<String> = sqlx::query_scalar(
        "SELECT action FROM audit_log WHERE chain_id = $1::uuid AND action LIKE 'knowledge.%' ORDER BY created_at",
    )
    .bind(&chain)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        logged,
        [
            "knowledge.folder.create",
            "knowledge.folder.rename",
            "knowledge.doc.create",
            "knowledge.doc.update",
            "knowledge.folder.delete",
        ]
    );
}

#[sqlx::test(migrations = false)]
async fn knowledge_permissions(pool: PgPool) {
    let app = app(pool.clone()).await;
    let mut owner = Browser::new(&app);
    owner.signup("chu@tiemhoa.test").await;
    let chain = owner.create_chain("Tiệm Hoa").await;
    let general = folder_named(&mut owner, &chain, "Chung").await;
    let doc = add_doc(&mut owner, &chain, &general, "Chính sách", POLICY).await;
    let doc_id = doc["id"].as_str().unwrap();

    // Quyền xem: đọc + tìm được, không sửa được.
    let mut viewer = Browser::new(&app);
    viewer.signup("xem@tiemhoa.test").await;
    add_staff(&pool, &chain, "xem@tiemhoa.test", &[("knowledge", "view")]).await;
    assert_eq!(
        viewer.get(&kn(&chain, "folders")).await.status,
        StatusCode::OK
    );
    assert_eq!(
        viewer
            .get(&kn(&chain, &format!("docs/{doc_id}")))
            .await
            .status,
        StatusCode::OK
    );
    assert_eq!(search(&mut viewer, &chain, "giao hang").await.len(), 1);
    for r in [
        viewer
            .post(&kn(&chain, "folders"), json!({ "name": "Mới" }))
            .await,
        viewer.delete(&kn(&chain, &format!("docs/{doc_id}"))).await,
        viewer
            .patch(
                &kn(&chain, &format!("folders/{general}")),
                json!({ "name": "Đổi" }),
            )
            .await,
    ] {
        assert_eq!(r.status, StatusCode::FORBIDDEN, "{:?}", r.body);
    }

    // Không có quyền menu → 403; người ngoài chuỗi → 404.
    let mut staff = Browser::new(&app);
    staff.signup("nv@tiemhoa.test").await;
    add_staff(&pool, &chain, "nv@tiemhoa.test", &[("team", "edit")]).await;
    assert_eq!(
        staff.get(&kn(&chain, "folders")).await.status,
        StatusCode::FORBIDDEN
    );
    let mut outsider = Browser::new(&app);
    outsider.signup("ngoai@tiemhoa.test").await;
    assert_eq!(
        outsider.get(&kn(&chain, "folders")).await.status,
        StatusCode::NOT_FOUND
    );

    // Người có quyền sửa: thêm được.
    let mut editor = Browser::new(&app);
    editor.signup("sua@tiemhoa.test").await;
    add_staff(&pool, &chain, "sua@tiemhoa.test", &[("knowledge", "edit")]).await;
    let d = add_doc(
        &mut editor,
        &chain,
        &general,
        "Giới thiệu",
        "Tiệm hoa nhỏ ở Quận 1.",
    )
    .await;
    assert_ne!(d["updated_by_name"], "");
}

#[sqlx::test(migrations = false)]
async fn knowledge_is_isolated(pool: PgPool) {
    let app = app(pool).await;
    let mut a = Browser::new(&app);
    a.signup("chu-a@tiemhoa.test").await;
    let chain_a = a.create_chain("Tiệm A").await;
    let folder_a = folder_named(&mut a, &chain_a, "Chung").await;
    let mut b = Browser::new(&app);
    b.signup("chu-b@tiemhoa.test").await;
    let chain_b = b.create_chain("Tiệm B").await;
    let folder_b = folder_named(&mut b, &chain_b, "Chung").await;
    let doc_b = add_doc(
        &mut b,
        &chain_b,
        &folder_b,
        "Bí mật B",
        "Giá nhập hoa hồng 5.000đ.",
    )
    .await;
    let doc_b = doc_b["id"].as_str().unwrap();

    // Id của chuỗi B trong URL chuỗi A → 404.
    let input = json!({ "folder_id": folder_a, "title": "X", "kind": "info", "content": "x" });
    for r in [
        a.get(&kn(&chain_a, &format!("docs/{doc_b}"))).await,
        a.patch(&kn(&chain_a, &format!("docs/{doc_b}")), input.clone())
            .await,
        a.delete(&kn(&chain_a, &format!("docs/{doc_b}"))).await,
        a.patch(
            &kn(&chain_a, &format!("folders/{folder_b}")),
            json!({ "name": "Y" }),
        )
        .await,
        a.delete(&kn(&chain_a, &format!("folders/{folder_b}")))
            .await,
        a.get(&kn(&chain_b, "folders")).await,
        a.get(&format!("{}?q=gia%20nhap", kn(&chain_b, "search")))
            .await,
    ] {
        assert_eq!(r.status, StatusCode::NOT_FOUND, "{:?}", r.body);
    }
    // Thư mục chuỗi B làm thư mục cho tài liệu chuỗi A → 400.
    let r = a
        .post(
            &kn(&chain_a, "docs"),
            json!({ "folder_id": folder_b, "title": "X", "kind": "info", "content": "x" }),
        )
        .await;
    assert_eq!(
        (r.status, r.code()),
        (StatusCode::BAD_REQUEST, "invalid_folder")
    );
    // Tìm trong chuỗi A không thấy tài liệu chuỗi B; lọc theo thư mục B cũng không.
    assert!(
        search(&mut a, &chain_a, "gia nhap hoa hong")
            .await
            .is_empty()
    );
    let r = a
        .get(&format!(
            "{}?q=gia%20nhap&folder_id={folder_b}",
            kn(&chain_a, "search")
        ))
        .await;
    assert_eq!(r.body, json!([]));
    let r = a
        .get(&format!("{}?folder_id={folder_b}", kn(&chain_a, "docs")))
        .await;
    assert_eq!(r.body, json!([]));
}

#[sqlx::test(migrations = false)]
async fn install_step_is_idempotent(pool: PgPool) {
    let app = app(pool.clone()).await;
    let mut owner = Browser::new(&app);
    owner.signup("chu@tiemhoa.test").await;
    let chain = owner.create_chain("Tiệm Hoa").await;
    let (chain_id, member_id): (ChainId, MemberId) =
        sqlx::query_as("SELECT chain_id, id FROM members WHERE chain_id = $1::uuid AND is_owner")
            .bind(&chain)
            .fetch_one(&pool)
            .await
            .unwrap();

    let knowledge = crewmate_knowledge::apps().remove(0);
    let mut conn = pool.acquire().await.unwrap();
    let ctx = InstallCtx {
        chain_id,
        member_id,
    };
    knowledge.on_install(&mut conn, &ctx).await.unwrap();
    knowledge.on_install(&mut conn, &ctx).await.unwrap();
    let folders: i64 =
        sqlx::query_scalar("SELECT count(*) FROM knowledge_folders WHERE chain_id = $1")
            .bind(chain_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(folders, 1);
}
