//! Test HTTP cho AI chung + lượng dùng (docs/09-core.md mục 8, 15). Cần Postgres dev đang chạy.

mod common;

use std::sync::Arc;

use axum::http::StatusCode;
use common::*;
use crewmate_ai::{
    ChatRequest, ChatResponse, ClientFactory, FakeLlm, LlmClient, LlmError, Message, TokenUsage,
    Unavailable, UsageScope,
};
use crewmate_kernel::ids::ChainId;
use crewmate_server::{AppState, build_router};
use serde_json::{Value, json};
use sqlx::PgPool;

const ADMIN: &str = "admin@crewmate.test";
const KEY: &str = "sk-ollama-bi-mat-9876";

fn settings(extra: Value) -> Value {
    let mut v = json!({
        "provider": "ollama",
        "base_url": "https://ollama.com",
        "model": "glm-5.3-flash",
        "base_prompt": "Luôn lịch sự.",
        "enabled": true,
        "monthly_limit": null,
    });
    v.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    v
}

/// State dùng LLM giả: mọi client dựng ra đều là `fake`.
async fn fake_state(pool: &PgPool, fake: Arc<FakeLlm>) -> AppState {
    let mut st = state(pool.clone(), true).await;
    let factory: ClientFactory = Arc::new(move |_| fake.clone() as Arc<dyn LlmClient>);
    st.ai = st.ai.with_client_factory(factory);
    st
}

fn reply(text: &str, tokens_in: i64, tokens_out: i64) -> Result<ChatResponse, LlmError> {
    Ok(ChatResponse {
        usage: TokenUsage {
            tokens_in,
            tokens_out,
        },
        ..ChatResponse::text(text)
    })
}

#[sqlx::test(migrations = false)]
async fn settings_keep_the_key_secret(pool: PgPool) {
    let app = app(pool.clone()).await;
    let mut admin = admin_browser(&app, &pool, ADMIN).await;

    let r = admin.get("/api/admin/ai").await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["has_key"], false);
    assert_eq!(r.body["encryption_ready"], true);

    let r = admin
        .put("/api/admin/ai", settings(json!({ "api_key": KEY })))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["has_key"], true);
    assert_eq!(r.body["key_hint"], "9876");
    assert_eq!(r.body["base_prompt"], "Luôn lịch sự.");
    assert!(!r.body.to_string().contains("bi-mat"));

    // DB chỉ có bản mã; nhật ký không có key.
    let enc: String = sqlx::query_scalar("SELECT api_key_enc FROM ai_settings")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(enc.starts_with("v1:") && !enc.contains("bi-mat"));
    let changes: Value = sqlx::query_scalar(
        "SELECT changes FROM audit_log WHERE action = 'admin.ai.update' ORDER BY id DESC LIMIT 1",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(changes["key"], "set");
    assert_eq!(changes["base_prompt_changed"], true);
    assert!(!changes.to_string().contains("bi-mat"));

    // Không gửi key = giữ key cũ.
    let r = admin
        .put(
            "/api/admin/ai",
            settings(json!({ "model": "qwen3:8b", "monthly_limit": 1000 })),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["key_hint"], "9876");
    assert_eq!(r.body["model"], "qwen3:8b");
    assert_eq!(r.body["monthly_limit"], 1000);

    // Xoá key.
    let r = admin
        .put("/api/admin/ai", settings(json!({ "clear_key": true })))
        .await;
    assert_eq!(r.body["has_key"], false);
    assert!(r.body["key_hint"].is_null());

    // Kiểm đầu vào.
    for (extra, code) in [
        (json!({ "base_url": "ftp://x.vn" }), "invalid_base_url"),
        (
            json!({ "base_url": "https://u:p@x.vn" }),
            "invalid_base_url",
        ),
        (json!({ "model": "a b" }), "invalid_model"),
        (json!({ "monthly_limit": 0 }), "invalid_limit"),
        (json!({ "api_key": "ngan" }), "invalid_key"),
        (
            json!({ "base_prompt": "x".repeat(10_001) }),
            "invalid_base_prompt",
        ),
    ] {
        let r = admin.put("/api/admin/ai", settings(extra)).await;
        assert_eq!(r.code(), code);
    }

    // Việc admin cần xác nhận lại mật khẩu.
    sqlx::query("UPDATE sessions SET reauth_at = now() - interval '20 minutes'")
        .execute(&pool)
        .await
        .unwrap();
    let r = admin.put("/api/admin/ai", settings(json!({}))).await;
    assert_eq!(r.code(), "reauth_required");
}

#[sqlx::test(migrations = false)]
async fn saving_a_key_needs_encryption_keys(pool: PgPool) {
    let app = build_router(state(pool.clone(), false).await);
    let mut admin = admin_browser(&app, &pool, ADMIN).await;
    assert_eq!(
        admin.get("/api/admin/ai").await.body["encryption_ready"],
        false
    );
    let r = admin
        .put("/api/admin/ai", settings(json!({ "api_key": KEY })))
        .await;
    assert_eq!(r.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(r.code(), "encryption_unavailable");
    // Sửa phần khác vẫn được.
    let r = admin
        .put("/api/admin/ai", settings(json!({ "enabled": false })))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
}

#[sqlx::test(migrations = false)]
async fn acquire_follows_switch_key_and_limit(pool: PgPool) {
    let fake = Arc::new(FakeLlm::default());
    let st = fake_state(&pool, fake.clone()).await;
    let app = build_router(st.clone());
    let mut admin = admin_browser(&app, &pool, ADMIN).await;
    let mut owner = Browser::new(&app);
    owner.signup("chu@tiem.test").await;
    let chain: ChainId = owner.create_chain("Tiệm A").await.parse().unwrap();
    let scope = UsageScope {
        chain_id: chain,
        branch_id: None,
        agent: None,
        is_test: false,
    };

    // Chưa có key (Ollama Cloud) → không cấp, không gọi LLM.
    assert_eq!(
        st.ai.acquire(scope).await.unwrap().unwrap_err(),
        Unavailable::NoKey
    );
    // Ollama tự host không cần key.
    admin
        .put(
            "/api/admin/ai",
            settings(json!({ "base_url": "http://localhost:11434" })),
        )
        .await;
    assert!(st.ai.acquire(scope).await.unwrap().is_ok());

    admin
        .put(
            "/api/admin/ai",
            settings(json!({ "api_key": KEY, "monthly_limit": 2 })),
        )
        .await;
    let llm = st.ai.acquire(scope).await.unwrap().unwrap();
    assert_eq!(llm.base_prompt(), "Luôn lịch sự.");
    fake.push(reply("Chào anh/chị", 100, 20));
    fake.push(Err(LlmError {
        status: Some(500),
        message: "lỗi".into(),
    }));
    let req = ChatRequest {
        messages: vec![Message::User {
            content: "Chào".into(),
        }],
        ..ChatRequest::default()
    };
    assert_eq!(llm.chat(&req).await.unwrap().content, "Chào anh/chị");
    assert!(llm.chat(&req).await.is_err());
    llm.count_reply().await;
    assert_eq!(fake.requests().len(), 2);

    // Lượt lỗi vẫn tính lượt gọi; đủ hạn mức 2 → hết.
    let row: (i64, i64, i64, i64) = sqlx::query_as(
        "SELECT replies, calls, tokens_in, tokens_out FROM ai_usage WHERE chain_id = $1",
    )
    .bind(chain)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(row, (1, 2, 100, 20));
    assert_eq!(
        st.ai.acquire(scope).await.unwrap().unwrap_err(),
        Unavailable::LimitReached
    );
    let r = admin.get("/api/admin/ai").await;
    assert_eq!(r.body["calls_this_month"], 2);

    // Công tắc tổng tắt.
    admin
        .put("/api/admin/ai", settings(json!({ "enabled": false })))
        .await;
    assert_eq!(
        st.ai.acquire(scope).await.unwrap().unwrap_err(),
        Unavailable::Disabled
    );

    // Admin thấy lượng dùng ở danh sách chuỗi.
    let r = admin.get("/api/admin/chains").await;
    assert_eq!(r.body["items"][0]["ai_calls_this_month"], 2);
    assert_eq!(r.body["items"][0]["ai_tokens_this_month"], 120);
}

#[sqlx::test(migrations = false)]
async fn test_connection(pool: PgPool) {
    let fake = Arc::new(FakeLlm::default());
    let app = build_router(fake_state(&pool, fake.clone()).await);
    let mut admin = admin_browser(&app, &pool, ADMIN).await;

    let r = admin.post("/api/admin/ai/test", json!({})).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["ok"], false);
    assert_eq!(r.body["error"], "Chưa nhập key.");

    admin
        .put(
            "/api/admin/ai",
            settings(json!({ "api_key": KEY, "enabled": false })),
        )
        .await;
    fake.push(reply("OK", 5, 1));
    let r = admin.post("/api/admin/ai/test", json!({})).await;
    assert_eq!(r.body["ok"], true, "{:?}", r.body);
    assert_eq!(r.body["reply"], "OK");

    fake.push(Err(LlmError {
        status: Some(401),
        message: "unauthorized".into(),
    }));
    let r = admin.post("/api/admin/ai/test", json!({})).await;
    assert_eq!(r.body["ok"], false);
    assert!(r.body["error"].as_str().unwrap().contains("Key không đúng"));

    // Thử kết nối không tính vào lượng dùng.
    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM ai_usage")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(n, 0);
}

#[sqlx::test(migrations = false)]
async fn chain_usage_is_owner_only_and_isolated(pool: PgPool) {
    let fake = Arc::new(FakeLlm::default());
    let st = fake_state(&pool, fake.clone()).await;
    let app = build_router(st.clone());
    let mut admin = admin_browser(&app, &pool, ADMIN).await;
    admin
        .put("/api/admin/ai", settings(json!({ "api_key": KEY })))
        .await;

    let mut a = Browser::new(&app);
    a.signup("a@tiem.test").await;
    let chain_a = a.create_chain("Tiệm A").await;
    let mut b = Browser::new(&app);
    b.signup("b@tiem.test").await;
    let chain_b = b.create_chain("Tiệm B").await;

    let branch: String =
        sqlx::query_scalar("SELECT id::text FROM branches WHERE chain_id = $1::uuid")
            .bind(&chain_a)
            .fetch_one(&pool)
            .await
            .unwrap();
    let scope = UsageScope {
        chain_id: chain_a.parse().unwrap(),
        branch_id: Some(branch.parse().unwrap()),
        agent: None,
        is_test: false,
    };
    let llm = st.ai.acquire(scope).await.unwrap().unwrap();
    fake.push(reply("1", 10, 2));
    fake.push(reply("2", 30, 4));
    let req = ChatRequest::default();
    llm.chat(&req).await.unwrap();
    llm.chat(&req).await.unwrap();
    llm.count_reply().await;

    let r = a.get(&format!("/api/chains/{chain_a}/usage")).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["totals"]["calls"], 2);
    assert_eq!(r.body["totals"]["tokens_in"], 40);
    assert_eq!(r.body["totals"]["replies"], 1);
    assert_eq!(r.body["rows"][0]["branch_name"], "Tiệm A - Quận 1");
    assert!(r.body["rows"][0]["agent_member_id"].is_null());
    assert_eq!(r.body["months"].as_array().unwrap().len(), 1);
    let month = r.body["month"].as_str().unwrap().to_owned();
    assert_eq!(r.body["months"][0]["month"], month.as_str());

    // Tháng khác: trống. Sai dạng: 400.
    let r = a
        .get(&format!("/api/chains/{chain_a}/usage?month=2020-01"))
        .await;
    assert_eq!(r.body["totals"]["calls"], 0);
    assert_eq!(r.body["months"].as_array().unwrap().len(), 1);
    let r = a
        .get(&format!("/api/chains/{chain_a}/usage?month=2020-13"))
        .await;
    assert_eq!(r.code(), "invalid_month");

    // Chuỗi B không thấy số của A; người ngoài → 404.
    let r = b.get(&format!("/api/chains/{chain_b}/usage")).await;
    assert_eq!(r.body["totals"]["calls"], 0);
    assert_eq!(
        b.get(&format!("/api/chains/{chain_a}/usage")).await.status,
        StatusCode::NOT_FOUND
    );

    // Nhân viên (không phải chủ) → 403.
    sqlx::query(
        "INSERT INTO members (id, chain_id, kind, user_id, display_name, all_branches)
         SELECT gen_random_uuid(), $1::uuid, 'human', id, name, true FROM users WHERE email = 'b@tiem.test'",
    )
    .bind(&chain_a)
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(
        b.get(&format!("/api/chains/{chain_a}/usage")).await.status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        b.get(&format!("/api/chains/{chain_a}/audit")).await.status,
        StatusCode::FORBIDDEN
    );
}
