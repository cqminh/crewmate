//! Hộp thư nội bộ: tin nhắn riêng tư (chủ cũng không đọc được luồng mình không tham gia), chưa đọc,
//! việc được giao (xong / mở lại / chuyển người), kiểm người nhận, cách ly doanh nghiệp.
mod common;

use std::time::Duration;

use axum::{body::Body, http::StatusCode};
use common::*;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sqlx::PgPool;

const OWNER: &str = "chu@tiem.test";
const LAN: &str = "lan@tiem.test";
const MAI: &str = "mai@tiem.test";

/// Thêm người (đã đăng ký) vào doanh nghiệp với tên riêng.
async fn add_member(pool: &PgPool, chain: &str, email: &str, name: &str) -> String {
    sqlx::query_scalar(
        "INSERT INTO members (id, chain_id, kind, user_id, display_name, all_branches)
         SELECT gen_random_uuid(), $1::uuid, 'human', id, $3, true FROM users WHERE email = $2
         RETURNING id::text",
    )
    .bind(chain)
    .bind(email)
    .bind(name)
    .fetch_one(pool)
    .await
    .unwrap()
}

fn th(chain: &str, rest: &str) -> String {
    if rest.is_empty() {
        format!("/api/chains/{chain}/threads")
    } else {
        format!("/api/chains/{chain}/threads/{rest}")
    }
}

fn ids(list: &Value) -> Vec<String> {
    list.as_array()
        .unwrap()
        .iter()
        .map(|t| t["id"].as_str().unwrap().to_owned())
        .collect()
}

async fn unread(b: &mut Browser, chain: &str) -> i64 {
    b.get(&th(chain, "unread")).await.body["count"]
        .as_i64()
        .unwrap()
}

struct T {
    owner: Browser,
    lan: Browser,
    mai: Browser,
    chain: String,
    lan_id: String,
    mai_id: String,
}

async fn setup(pool: &PgPool) -> T {
    let app = app(pool.clone()).await;
    let mut owner = Browser::new(&app);
    owner.signup(OWNER).await;
    let chain = owner.create_chain("Hoa Hồng Spa").await;
    let mut lan = Browser::new(&app);
    lan.signup(LAN).await;
    let mut mai = Browser::new(&app);
    mai.signup(MAI).await;
    let lan_id = add_member(pool, &chain, LAN, "Lan").await;
    let mai_id = add_member(pool, &chain, MAI, "Mai").await;
    T {
        owner,
        lan,
        mai,
        chain,
        lan_id,
        mai_id,
    }
}

#[sqlx::test(migrations = false)]
async fn messages_are_private_to_participants(pool: PgPool) {
    let T {
        mut owner,
        mut lan,
        mut mai,
        chain,
        mai_id,
        ..
    } = setup(&pool).await;

    // Người nhận: mọi người đang hoạt động (chủ đứng đầu).
    let r = lan.get(&th(&chain, "recipients")).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    let names: Vec<&str> = r
        .body
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["display_name"].as_str().unwrap())
        .collect();
    assert_eq!(names.len(), 3);
    assert_eq!(names[1..], ["Lan", "Mai"]);

    // Lan nhắn Mai.
    let r = lan
        .post(
            &th(&chain, ""),
            json!({ "kind": "message", "subject": "Ca chiều", "body": "Mai đổi ca giúp chị nhé",
                    "member_ids": [mai_id] }),
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{:?}", r.body);
    let id = r.body["thread"]["id"].as_str().unwrap().to_owned();
    assert_eq!(r.body["thread"]["unread"], false); // tin của chính mình
    assert_eq!(r.body["messages"][0]["author"]["display_name"], "Lan");

    // Mai thấy, có 1 luồng chưa đọc.
    let list = mai.get(&th(&chain, "")).await;
    assert_eq!(ids(&list.body), std::slice::from_ref(&id));
    assert_eq!(list.body[0]["unread"], true);
    assert_eq!(
        list.body[0]["last_message"]["preview"],
        "Mai đổi ca giúp chị nhé"
    );
    assert_eq!(unread(&mut mai, &chain).await, 1);
    assert_eq!(unread(&mut lan, &chain).await, 0);

    // Chủ không tham gia → không thấy, mở thẳng cũng 404.
    assert_eq!(owner.get(&th(&chain, "")).await.body, json!([]));
    let r = owner.get(&th(&chain, &id)).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = owner
        .post(
            &th(&chain, &format!("{id}/messages")),
            json!({ "body": "chen vao" }),
        )
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = owner
        .post(&th(&chain, &format!("{id}/read")), json!({}))
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);

    // Mai đọc rồi trả lời → Lan có tin chưa đọc.
    let r = mai
        .post(&th(&chain, &format!("{id}/read")), json!({}))
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    assert_eq!(unread(&mut mai, &chain).await, 0);
    let r = mai
        .post(
            &th(&chain, &format!("{id}/messages")),
            json!({ "body": "Dạ được chị" }),
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{:?}", r.body);
    assert_eq!(r.body["messages"].as_array().unwrap().len(), 2);
    assert_eq!(unread(&mut lan, &chain).await, 1);
    assert_eq!(unread(&mut mai, &chain).await, 0);

    // Người nhận sai: chính mình / trống / agent / người ngoài.
    for bad in [json!([]), json!([lan_self(&pool, &chain).await])] {
        let r = lan
            .post(
                &th(&chain, ""),
                json!({ "kind": "message", "subject": "x", "body": "x", "member_ids": bad }),
            )
            .await;
        assert_eq!(r.code(), "invalid_recipient");
    }
    let agent: String = sqlx::query_scalar(
        "INSERT INTO members (id, chain_id, kind, display_name) VALUES (gen_random_uuid(), $1::uuid, 'agent', 'Bot')
         RETURNING id::text",
    )
    .bind(&chain)
    .fetch_one(&pool)
    .await
    .unwrap();
    let r = lan
        .post(
            &th(&chain, ""),
            json!({ "kind": "message", "subject": "x", "body": "x", "member_ids": [agent] }),
        )
        .await;
    assert_eq!(r.code(), "invalid_recipient");
    // Cảnh báo chỉ hệ thống tạo.
    let r = lan
        .post(
            &th(&chain, ""),
            json!({ "kind": "alert", "subject": "x", "body": "x", "assignee_id": mai_id }),
        )
        .await;
    assert_eq!(r.code(), "invalid_kind");
    // Nội dung trống.
    let r = lan
        .post(
            &th(&chain, ""),
            json!({ "kind": "message", "subject": "x", "body": "  ", "member_ids": [mai_id] }),
        )
        .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
}

async fn lan_self(pool: &PgPool, chain: &str) -> String {
    sqlx::query_scalar(
        "SELECT m.id::text FROM members m JOIN users u ON u.id = m.user_id
         WHERE m.chain_id = $1::uuid AND u.email = $2",
    )
    .bind(chain)
    .bind(LAN)
    .fetch_one(pool)
    .await
    .unwrap()
}

#[sqlx::test(migrations = false)]
async fn tasks_can_be_done_reopened_and_reassigned(pool: PgPool) {
    let T {
        mut owner,
        mut lan,
        mut mai,
        chain,
        lan_id,
        mai_id,
    } = setup(&pool).await;

    let r = owner
        .post(
            &th(&chain, ""),
            json!({ "kind": "task", "subject": "Gọi lại khách Hà", "body": "Khách hỏi lịch tuần sau",
                    "assignee_id": lan_id, "priority": "high" }),
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{:?}", r.body);
    let id = r.body["thread"]["id"].as_str().unwrap().to_owned();
    assert_eq!(r.body["thread"]["kind"], "task");
    assert_eq!(r.body["thread"]["priority"], "high");
    assert_eq!(r.body["thread"]["assignee"]["display_name"], "Lan");

    // Lan xong việc → luồng sang "Đã xong", có dòng sự kiện.
    let r = lan
        .post(&th(&chain, &format!("{id}/done")), json!({}))
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    assert_eq!(lan.get(&th(&chain, "")).await.body, json!([]));
    let done = lan
        .get(&format!("/api/chains/{chain}/threads?status=done"))
        .await;
    assert_eq!(ids(&done.body), std::slice::from_ref(&id));
    let detail = owner.get(&th(&chain, &id)).await.body;
    assert_eq!(detail["thread"]["status"], "done");
    let last = detail["messages"]
        .as_array()
        .unwrap()
        .last()
        .unwrap()
        .clone();
    assert_eq!(last["kind"], "event");
    assert_eq!(last["body"], "Lan đã đánh dấu xong.");
    // Bấm lại không ghi thêm.
    lan.post(&th(&chain, &format!("{id}/done")), json!({}))
        .await;
    assert_eq!(
        owner.get(&th(&chain, &id)).await.body["messages"]
            .as_array()
            .unwrap()
            .len(),
        2
    );

    // Mở lại rồi chuyển cho Mai → Mai thấy luồng.
    owner
        .post(&th(&chain, &format!("{id}/reopen")), json!({}))
        .await;
    assert_eq!(
        mai.get(&th(&chain, &id)).await.status,
        StatusCode::NOT_FOUND
    );
    let r = lan
        .post(
            &th(&chain, &format!("{id}/assign")),
            json!({ "member_id": mai_id }),
        )
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{:?}", r.body);
    let detail = mai.get(&th(&chain, &id)).await;
    assert_eq!(detail.status, StatusCode::OK);
    assert_eq!(detail.body["thread"]["assignee"]["display_name"], "Mai");
    assert_eq!(detail.body["thread"]["status"], "open");
    assert_eq!(unread(&mut mai, &chain).await, 1);

    // Tin nhắn thì không chuyển người được.
    let r = lan
        .post(
            &th(&chain, ""),
            json!({ "kind": "message", "subject": "x", "body": "x", "member_ids": [mai_id] }),
        )
        .await;
    let msg = r.body["thread"]["id"].as_str().unwrap().to_owned();
    let r = lan
        .post(
            &th(&chain, &format!("{msg}/assign")),
            json!({ "member_id": mai_id }),
        )
        .await;
    assert_eq!(r.code(), "not_assignable");
}

#[sqlx::test(migrations = false)]
async fn threads_are_isolated_between_chains(pool: PgPool) {
    let T {
        mut owner,
        chain,
        lan_id,
        ..
    } = setup(&pool).await;
    let r = owner
        .post(
            &th(&chain, ""),
            json!({ "kind": "task", "subject": "Việc", "body": "x", "assignee_id": lan_id }),
        )
        .await;
    let id = r.body["thread"]["id"].as_str().unwrap().to_owned();

    // Chủ doanh nghiệp khác: không vào được doanh nghiệp A; luồng A cũng không mở được qua doanh nghiệp B.
    let app = app(pool.clone()).await;
    let mut other = Browser::new(&app);
    other.signup("khac@tiem.test").await;
    let chain_b = other.create_chain("Garage B").await;
    assert_eq!(
        other.get(&th(&chain, "")).await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        other.get(&th(&chain_b, &id)).await.status,
        StatusCode::NOT_FOUND
    );
    // Người nhận thuộc doanh nghiệp khác → bị từ chối.
    let r = other
        .post(
            &th(&chain_b, ""),
            json!({ "kind": "task", "subject": "x", "body": "x", "assignee_id": lan_id }),
        )
        .await;
    assert_eq!(r.code(), "invalid_recipient");
}

/// Đọc thân SSE tới khi gặp `event: <name>` hoặc hết `wait`. Trả dữ liệu của sự kiện.
async fn next_event(body: &mut Body, name: &str, wait: Duration) -> Option<String> {
    let deadline = tokio::time::Instant::now() + wait;
    let mut buf = String::new();
    loop {
        let frame = tokio::time::timeout_at(deadline, body.frame())
            .await
            .ok()??
            .ok()?;
        if let Ok(data) = frame.into_data() {
            buf.push_str(&String::from_utf8_lossy(&data));
        }
        if let Some(at) = buf.find(&format!("event: {name}\n")) {
            let rest = &buf[at..];
            if let Some(end) = rest.find("\n\n") {
                return rest[..end]
                    .lines()
                    .find_map(|l| l.strip_prefix("data: ").or(l.strip_prefix("data:")))
                    .map(|d| d.trim().to_owned());
            }
        }
    }
}

#[sqlx::test(migrations = false)]
async fn events_reach_only_participants(pool: PgPool) {
    let T {
        owner,
        mut lan,
        mai,
        chain,
        mai_id,
        ..
    } = setup(&pool).await;
    let events = format!("/api/chains/{chain}/events");
    let res = mai.open_stream(&events).await;
    assert_eq!(res.status(), StatusCode::OK);
    assert!(
        res.headers()[axum::http::header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("text/event-stream")
    );
    let mut mai_stream = res.into_body();
    let mut owner_stream = owner.open_stream(&events).await.into_body();

    let r = lan
        .post(
            &th(&chain, ""),
            json!({ "kind": "message", "subject": "Ca chiều", "body": "Đổi ca nhé", "member_ids": [mai_id] }),
        )
        .await;
    let id = r.body["thread"]["id"].as_str().unwrap().to_owned();

    // Mai (người nhận) có tín hiệu kèm id luồng; chủ (không tham gia) không có.
    assert_eq!(
        next_event(&mut mai_stream, "threads", Duration::from_secs(3)).await,
        Some(id)
    );
    assert_eq!(
        next_event(&mut owner_stream, "threads", Duration::from_millis(300)).await,
        None
    );

    // Chưa đăng nhập / người ngoài không mở được luồng.
    let app = app(pool.clone()).await;
    assert_eq!(
        Browser::new(&app).open_stream(&events).await.status(),
        StatusCode::UNAUTHORIZED
    );
    let mut other = Browser::new(&app);
    other.signup("khac@tiem.test").await;
    assert_eq!(
        other.open_stream(&events).await.status(),
        StatusCode::NOT_FOUND
    );
}
