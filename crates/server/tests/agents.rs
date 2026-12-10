//! Agent: tạo / quản lý theo quyền, công cụ theo app ∩ quyền, Chạy thử (không để lại dữ liệu), vòng chạy
//! với LLM giả, hạn mức, nguồn việc, cách ly chuỗi. Đặc tả: docs/09-core.md mục 9 + 15.
mod common;

use std::sync::Arc;

use axum::{Router, http::StatusCode};
use common::*;
use crewmate_agents::{
    TestRunInput,
    run::{Outcome, run_live},
    sources,
};
use crewmate_ai::{ChatResponse, FakeLlm, LlmClient, LlmError};
use crewmate_apps::{
    AgentTemplate, AgentTool, App, AppManifest, Autonomy, BoxFuture, Category, Menu, SourceKind,
    ToolCtx, ToolOutput, ToolSchema,
};
use crewmate_kernel::{
    ApiResult,
    ids::{ChainId, MemberId},
};
use crewmate_server::{AppState, build_router, catalog_with};
use serde_json::{Value, json};
use sqlx::{PgConnection, PgPool};

const OWNER: &str = "chu@tiem.test";
const STAFF: &str = "nv@tiem.test";

// ---------- App giả "Cửa hàng thử": 1 công cụ ghi dữ liệu + 1 mẫu agent ----------

static SHOP: AppManifest = AppManifest {
    id: "shop",
    name: "Cửa hàng thử",
    summary: "",
    description_md: "",
    category: Category::Sales,
    core: false,
    depends_on: &[],
    menus: &[Menu {
        key: "shop",
        label: "Cửa hàng",
        owner_only: false,
    }],
};

static SHOP_TEMPLATES: [AgentTemplate; 1] = [AgentTemplate {
    key: "shop.helper",
    app_id: "shop",
    name: "Trợ lý cửa hàng",
    description: "Ghi chú cho tiệm.",
    sources: &[SourceKind::Test],
    tools: &["shop_note", "knowledge_search", "handoff"],
    base_prompt: "Ghi chú lại yêu cầu của khách.",
    default_autonomy: Autonomy::Auto,
}];

/// Ghi 1 dòng vào bảng `test_notes` (bảng của test).
struct NoteTool;

impl AgentTool for NoteTool {
    fn key(&self) -> &'static str {
        "shop_note"
    }
    fn label(&self) -> &'static str {
        "Ghi chú"
    }
    fn app_id(&self) -> &'static str {
        "shop"
    }
    fn menu(&self) -> Option<&'static str> {
        Some("shop")
    }
    fn writes(&self) -> bool {
        true
    }
    fn schema(&self) -> ToolSchema {
        ToolSchema {
            description: "Ghi chú",
            parameters: json!({ "type": "object" }),
        }
    }
    fn call<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        ctx: &'a ToolCtx,
        args: Value,
    ) -> BoxFuture<'a, ApiResult<ToolOutput>> {
        Box::pin(async move {
            sqlx::query("INSERT INTO test_notes (chain_id, note) VALUES ($1, $2)")
                .bind(ctx.chain_id)
                .bind(args["note"].as_str().unwrap_or_default())
                .execute(conn)
                .await?;
            Ok(ToolOutput::Data(json!({ "ok": true })))
        })
    }
}

struct ShopApp;

impl App for ShopApp {
    fn manifest(&self) -> &'static AppManifest {
        &SHOP
    }
    fn agent_templates(&self) -> &'static [AgentTemplate] {
        &SHOP_TEMPLATES
    }
    fn tools(&self) -> Vec<Arc<dyn AgentTool>> {
        vec![Arc::new(NoteTool)]
    }
}

// ---------- Dựng ----------

struct T {
    app: Router,
    st: AppState,
    fake: Arc<FakeLlm>,
    owner: Browser,
    chain: String,
}

async fn setup(pool: &PgPool) -> T {
    let mut st =
        state_with_catalog(pool.clone(), true, catalog_with(vec![Arc::new(ShopApp)])).await;
    let fake = Arc::new(FakeLlm::default());
    let f = fake.clone();
    st.ai = st
        .ai
        .with_client_factory(Arc::new(move |_| f.clone() as Arc<dyn LlmClient>));
    // Ollama tự host: không cần key.
    sqlx::query("UPDATE ai_providers SET base_url = 'http://localhost:11434'")
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("CREATE TABLE test_notes (chain_id uuid NOT NULL, note text NOT NULL)")
        .execute(pool)
        .await
        .unwrap();
    let app = build_router(st.clone());
    let mut owner = Browser::new(&app);
    owner.signup(OWNER).await;
    let chain = owner.create_chain("Tiệm A").await;
    T {
        app,
        st,
        fake,
        owner,
        chain,
    }
}

fn ag(chain: &str, rest: &str) -> String {
    if rest.is_empty() {
        format!("/api/chains/{chain}/agents")
    } else {
        format!("/api/chains/{chain}/agents/{rest}")
    }
}

fn settings(name: &str) -> Value {
    json!({
        "display_name": name,
        "persona": {
            "self_name": "em",
            "customer_term": "anh/chị",
            "voice": "lễ phép, ngắn gọn",
            "samples": ["Dạ hoa hồng đỏ 300k ạ"]
        },
        "knowledge_folder_ids": [],
        "autonomy": "draft",
        "daily_limit": null,
        "monthly_limit": null,
        "schedule": null
    })
}

fn access(perms: &[(&str, &str)]) -> Value {
    json!({
        "all_branches": true,
        "branch_ids": [],
        "permissions": perms.iter().map(|(m, l)| json!({ "menu": m, "level": l })).collect::<Vec<_>>(),
        "supervisor_id": null,
        "autonomy_cap": "auto",
        "daily_limit_cap": null,
        "monthly_limit_cap": null
    })
}

async fn create(b: &mut Browser, chain: &str, template: &str, perms: &[(&str, &str)]) -> Value {
    let r = b
        .post(
            &ag(chain, ""),
            json!({ "template_key": template, "settings": settings("Lan"), "access": access(perms) }),
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{:?}", r.body);
    r.body
}

async fn add_staff(pool: &PgPool, chain: &str, email: &str, perms: &[(&str, &str)]) -> String {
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
    set_perms(pool, &member, perms).await;
    member
}

async fn set_perms(pool: &PgPool, member: &str, perms: &[(&str, &str)]) {
    sqlx::query("DELETE FROM member_permissions WHERE member_id = $1::uuid")
        .bind(member)
        .execute(pool)
        .await
        .unwrap();
    for (menu, level) in perms {
        sqlx::query(
            "INSERT INTO member_permissions (chain_id, member_id, menu_key, level)
             SELECT chain_id, id, $2, $3 FROM members WHERE id = $1::uuid",
        )
        .bind(member)
        .bind(menu)
        .bind(level)
        .execute(pool)
        .await
        .unwrap();
    }
}

fn tool<'a>(agent: &'a Value, key: &str) -> &'a Value {
    agent["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["key"] == key)
        .unwrap_or_else(|| panic!("không có công cụ {key}: {agent:?}"))
}

fn text(s: &str) -> Result<ChatResponse, LlmError> {
    Ok(ChatResponse::text(s))
}

fn call(name: &str, args: Value) -> Result<ChatResponse, LlmError> {
    Ok(ChatResponse::tool(name, args))
}

fn ask(message: &str) -> Value {
    json!({ "history": [], "message": message })
}

async fn audit_actions(pool: &PgPool, chain: &str) -> Vec<String> {
    sqlx::query_scalar("SELECT action FROM audit_log WHERE chain_id = $1::uuid ORDER BY id")
        .bind(chain)
        .fetch_all(pool)
        .await
        .unwrap()
}

// ---------- Test ----------

#[sqlx::test(migrations = false)]
async fn owner_creates_supervisor_manages_within_caps(pool: PgPool) {
    let T {
        app,
        mut owner,
        chain,
        ..
    } = setup(&pool).await;

    // Mẫu: "Trò chuyện" (lõi) dùng được ngay; mẫu của app chưa cài thì chưa tạo được.
    let r = owner
        .get(&format!("/api/chains/{chain}/agent-templates"))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    let chat = r
        .body
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["key"] == "core.chat")
        .unwrap();
    assert_eq!(chat["app_enabled"], true);
    assert_eq!(chat["tools"][0]["key"], "knowledge_search");
    assert_eq!(chat["tools"][0]["menu"], "knowledge");
    assert_eq!(chat["tools"][0]["level"], "view");
    assert_eq!(chat["tools"][1]["key"], "branch_info");
    assert_eq!(chat["tools"][1]["menu"], "branches");
    assert_eq!(chat["tools"][2]["menu"], Value::Null);
    let shop = r
        .body
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["key"] == "shop.helper")
        .unwrap();
    assert_eq!(shop["app_enabled"], false);
    let r = owner
        .post(
            &ag(&chain, ""),
            json!({ "template_key": "shop.helper", "settings": settings("X"), "access": access(&[]) }),
        )
        .await;
    assert_eq!((r.status, r.code()), (StatusCode::CONFLICT, "app_disabled"));

    // Tạo: ở trạng thái tạm dừng, chủ chuỗi phụ trách, công cụ đủ quyền thì dùng được.
    let agent = create(&mut owner, &chain, "core.chat", &[("knowledge", "view")]).await;
    let id = agent["id"].as_str().unwrap().to_owned();
    assert_eq!(agent["status"], "paused");
    assert_eq!(agent["template_name"], "Trò chuyện");
    assert_eq!(agent["persona"]["self_name"], "em");
    assert_eq!(agent["supervisor_name"], "Chủ tiệm");
    assert_eq!(agent["can_manage"], true);
    assert_eq!(tool(&agent, "knowledge_search")["available"], true);
    assert_eq!(tool(&agent, "handoff")["available"], true);

    // Dữ liệu sai.
    for (body, code) in [
        (
            json!({ "template_key": "khong-co", "settings": settings("X"), "access": access(&[]) }),
            "invalid_template",
        ),
        (
            json!({ "template_key": "core.chat", "settings": settings(" "), "access": access(&[]) }),
            "invalid_input",
        ),
        (
            json!({ "template_key": "core.chat", "settings": settings("X"), "access": access(&[("apps", "edit")]) }),
            "invalid_permission",
        ),
    ] {
        let r = owner.post(&ag(&chain, ""), body).await;
        assert_eq!((r.status, r.code()), (StatusCode::BAD_REQUEST, code));
    }
    let mut bad = settings("X");
    bad["knowledge_folder_ids"] = json!(["0190f000-0000-7000-8000-000000000000"]);
    let r = owner
        .post(
            &ag(&chain, ""),
            json!({ "template_key": "core.chat", "settings": bad, "access": access(&[]) }),
        )
        .await;
    assert_eq!(r.code(), "invalid_folder");
    let mut bad = access(&[]);
    bad["supervisor_id"] = json!(id); // agent không phụ trách agent
    let r = owner
        .post(
            &ag(&chain, ""),
            json!({ "template_key": "core.chat", "settings": settings("X"), "access": bad }),
        )
        .await;
    assert_eq!(r.code(), "invalid_supervisor");

    // Agent là thành viên kind=agent của Đội ngũ, nhưng sửa / xoá ở trang Agent.
    let r = owner.get(&format!("/api/chains/{chain}/members")).await;
    assert!(
        r.body
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["id"] == id.as_str() && m["kind"] == "agent")
    );
    let r = owner
        .patch(
            &format!("/api/chains/{chain}/members/{id}"),
            json!({ "all_branches": true, "permissions": [] }),
        )
        .await;
    assert_eq!((r.status, r.code()), (StatusCode::CONFLICT, "agent_member"));

    // Nhân viên chỉ có quyền xem Agent: xem được, không tạo / sửa / chạy thử được.
    let mut staff = Browser::new(&app);
    staff.signup(STAFF).await;
    let staff_id = add_staff(&pool, &chain, STAFF, &[("agents", "view")]).await;
    let r = staff.get(&ag(&chain, "")).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.body[0]["can_manage"], false);
    let r = staff
        .post(
            &ag(&chain, ""),
            json!({ "template_key": "core.chat", "settings": settings("X"), "access": access(&[]) }),
        )
        .await;
    assert_eq!(r.code(), "owner_only");
    let r = staff.patch(&ag(&chain, &id), settings("Lan 2")).await;
    assert_eq!(r.code(), "not_supervisor");
    let r = staff
        .post(&ag(&chain, &format!("{id}/test")), ask("chào"))
        .await;
    assert_eq!(r.code(), "not_supervisor");

    // Chủ chuỗi giao nhân viên phụ trách, đặt trần: tự chủ tối đa "nháp", ≤ 50 lượt / ngày.
    let mut acc = access(&[("knowledge", "view")]);
    acc["supervisor_id"] = json!(staff_id);
    acc["autonomy_cap"] = json!("draft");
    acc["daily_limit_cap"] = json!(50);
    let r = owner
        .put(&ag(&chain, &format!("{id}/access")), acc.clone())
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["supervisor_id"], staff_id.as_str());
    // Phụ trách nhưng chỉ có quyền xem menu Agent → chưa quản lý được.
    let r = staff.patch(&ag(&chain, &id), settings("Lan 2")).await;
    assert_eq!(r.code(), "not_supervisor");
    set_perms(&pool, &staff_id, &[("agents", "edit")]).await;

    let mut s = settings("Lan 2");
    s["daily_limit"] = json!(30);
    let r = staff.patch(&ag(&chain, &id), s.clone()).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["display_name"], "Lan 2");
    assert_eq!(r.body["can_manage"], true);
    // Vượt trần: tự chủ "tự làm", bỏ hạn mức, hạn mức > trần.
    for (k, v) in [
        ("autonomy", json!("auto")),
        ("daily_limit", json!(null)),
        ("daily_limit", json!(51)),
    ] {
        let mut over = s.clone();
        over[k] = v;
        let r = staff.patch(&ag(&chain, &id), over).await;
        assert_eq!(
            (r.status, r.code()),
            (StatusCode::FORBIDDEN, "over_cap"),
            "{k}"
        );
    }
    // Đổi tri thức cần quyền xem Tri thức.
    let folders = owner
        .get(&format!("/api/chains/{chain}/knowledge/folders"))
        .await;
    let folder = folders.body[0]["id"].as_str().unwrap().to_owned();
    let mut with_folder = s.clone();
    with_folder["knowledge_folder_ids"] = json!([folder]);
    let r = staff.patch(&ag(&chain, &id), with_folder.clone()).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    // Không đổi quyền / người phụ trách, không xoá.
    let r = staff.put(&ag(&chain, &format!("{id}/access")), acc).await;
    assert_eq!(r.code(), "owner_only");
    let r = staff.delete(&ag(&chain, &id)).await;
    assert_eq!(r.code(), "owner_only");
    // Bật / dừng được.
    let r = staff
        .post(&ag(&chain, &format!("{id}/enable")), json!({}))
        .await;
    assert_eq!(r.body["status"], "active", "{:?}", r.body);
    let r = staff
        .post(&ag(&chain, &format!("{id}/pause")), json!({}))
        .await;
    assert_eq!(r.body["status"], "paused");

    // Chủ chuỗi sửa không bị trần.
    let mut s = with_folder;
    s["autonomy"] = json!("auto");
    s["daily_limit"] = json!(null);
    let r = owner.patch(&ag(&chain, &id), s).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(r.body["knowledge_folder_ids"][0], folder.as_str());

    // Xoá: hết trong danh sách, id → 404; nhật ký đủ.
    let r = owner.delete(&ag(&chain, &id)).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    assert_eq!(
        owner.get(&ag(&chain, &id)).await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(owner.get(&ag(&chain, "")).await.body, json!([]));
    let actions = audit_actions(&pool, &chain).await;
    for a in [
        "agent.create",
        "agent.access",
        "agent.update",
        "agent.enable",
        "agent.pause",
        "agent.delete",
    ] {
        assert!(actions.iter().any(|x| x == a), "thiếu {a}: {actions:?}");
    }
}

#[sqlx::test(migrations = false)]
async fn tools_follow_enabled_apps_and_permissions(pool: PgPool) {
    let T {
        mut owner,
        chain,
        fake,
        ..
    } = setup(&pool).await;
    let r = owner
        .post(&format!("/api/chains/{chain}/apps/shop/install"), json!({}))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);

    // Không quyền: chỉ còn "chuyển người".
    let agent = create(&mut owner, &chain, "shop.helper", &[]).await;
    let id = agent["id"].as_str().unwrap().to_owned();
    assert_eq!(tool(&agent, "shop_note")["available"], false);
    assert_eq!(
        tool(&agent, "shop_note")["reason"],
        "Cần quyền sửa menu Cửa hàng."
    );
    assert_eq!(
        tool(&agent, "knowledge_search")["reason"],
        "Cần quyền xem menu Tri thức."
    );
    assert_eq!(tool(&agent, "handoff")["available"], true);
    // Công cụ ghi cần quyền sửa, xem thôi chưa đủ.
    let r = owner
        .put(
            &ag(&chain, &format!("{id}/access")),
            access(&[("shop", "view")]),
        )
        .await;
    assert_eq!(tool(&r.body, "shop_note")["available"], false);
    let r = owner
        .put(
            &ag(&chain, &format!("{id}/access")),
            access(&[("shop", "edit"), ("knowledge", "view")]),
        )
        .await;
    assert_eq!(tool(&r.body, "shop_note")["available"], true);
    assert_eq!(tool(&r.body, "knowledge_search")["available"], true);

    // LLM chỉ được đưa công cụ dùng được.
    fake.push(text("Dạ"));
    let r = owner
        .post(&ag(&chain, &format!("{id}/test")), ask("ghi giúp"))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    let names = |i: usize| -> Vec<String> {
        fake.requests()[i]
            .tools
            .iter()
            .map(|t| t.name.clone())
            .collect()
    };
    assert_eq!(names(0), ["shop_note", "knowledge_search", "handoff"]);

    // Bật agent rồi tắt app: agent tạm dừng, công cụ của app biến mất, không bật lại được.
    let r = owner
        .post(&ag(&chain, &format!("{id}/enable")), json!({}))
        .await;
    assert_eq!(r.body["status"], "active");
    let r = owner
        .post(&format!("/api/chains/{chain}/apps/shop/disable"), json!({}))
        .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    let a = owner.get(&ag(&chain, &id)).await.body;
    assert_eq!(a["status"], "paused");
    assert_eq!(a["app_enabled"], false);
    assert_eq!(
        tool(&a, "shop_note")["reason"],
        "App Cửa hàng thử đang tắt."
    );
    let r = owner
        .post(&ag(&chain, &format!("{id}/enable")), json!({}))
        .await;
    assert_eq!((r.status, r.code()), (StatusCode::CONFLICT, "app_disabled"));
    fake.push(text("Dạ"));
    owner
        .post(&ag(&chain, &format!("{id}/test")), ask("ghi giúp"))
        .await;
    assert_eq!(names(1), ["knowledge_search", "handoff"]);

    // Bật lại app: quyền còn nguyên, agent không tự chạy lại (chủ bật tay).
    owner
        .post(&format!("/api/chains/{chain}/apps/shop/install"), json!({}))
        .await;
    let a = owner.get(&ag(&chain, &id)).await.body;
    assert_eq!(a["status"], "paused");
    assert_eq!(tool(&a, "shop_note")["available"], true);
    let r = owner
        .post(&ag(&chain, &format!("{id}/enable")), json!({}))
        .await;
    assert_eq!(r.body["status"], "active");
}

#[sqlx::test(migrations = false)]
async fn test_run_shows_steps_and_leaves_no_data(pool: PgPool) {
    let T {
        mut owner,
        chain,
        fake,
        st,
        ..
    } = setup(&pool).await;
    owner
        .post(&format!("/api/chains/{chain}/apps/shop/install"), json!({}))
        .await;
    let folders = owner
        .get(&format!("/api/chains/{chain}/knowledge/folders"))
        .await;
    let folder = folders.body[0]["id"].as_str().unwrap().to_owned();
    let r = owner
        .post(
            &format!("/api/chains/{chain}/knowledge/docs"),
            json!({ "folder_id": folder, "title": "Giờ mở cửa", "kind": "info",
                    "content": "Tiệm mở cửa từ 8 giờ sáng tới 21 giờ mỗi ngày." }),
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{:?}", r.body);
    let agent = create(
        &mut owner,
        &chain,
        "shop.helper",
        &[("shop", "edit"), ("knowledge", "view")],
    )
    .await;
    let id = agent["id"].as_str().unwrap().to_owned();
    let mut s = settings("Lan");
    s["knowledge_folder_ids"] = json!([folder]);
    owner.patch(&ag(&chain, &id), s).await;

    fake.push(call("shop_note", json!({ "note": "khách hỏi giờ" })));
    fake.push(call("knowledge_search", json!({ "query": "giờ mở cửa" })));
    fake.push(Ok(ChatResponse {
        usage: crewmate_ai::TokenUsage {
            tokens_in: 100,
            tokens_out: 20,
        },
        ..ChatResponse::text("## Giờ\n**Dạ** tiệm mở cửa 8h tới 21h ạ")
    }));
    let r = owner
        .post(
            &ag(&chain, &format!("{id}/test")),
            json!({
                "history": [
                    { "role": "customer", "content": "chào shop" },
                    { "role": "agent", "content": "Dạ em chào anh/chị" }
                ],
                "message": "Mấy giờ mở cửa vậy?"
            }),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    let run = r.body;
    assert_eq!(run["is_test"], true);
    assert_eq!(run["outcome"], "draft"); // tự chủ của agent: nháp
    assert_eq!(run["reply"], "Giờ\nDạ tiệm mở cửa 8h tới 21h ạ");
    assert_eq!(run["tokens_in"], 100);
    assert_eq!(run["run_by_name"], "Chủ tiệm");
    let kinds: Vec<&str> = run["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["type"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["knowledge", "llm", "tool", "llm", "tool", "llm"]);
    assert_eq!(run["steps"][0]["hits"][0]["doc_title"], "Giờ mở cửa");
    assert_eq!(run["steps"][2]["name"], "shop_note");
    assert_eq!(run["steps"][2]["result"]["ok"], true);
    assert!(
        run["steps"][4]["result"]["results"][0]["content"]
            .as_str()
            .unwrap()
            .contains("8 giờ")
    );

    // Prompt: nhân cách + câu mẫu chỉ để học cách viết + tri thức; lịch sử hội thoại đúng thứ tự.
    let req = &fake.requests()[0];
    let crewmate_ai::Message::System { content: system } = &req.messages[0] else {
        panic!("tin đầu phải là system");
    };
    assert!(system.contains("Ghi chú lại yêu cầu của khách."));
    assert!(system.contains("Tên của bạn: Lan. Bạn tự xưng là \"em\". Gọi khách là \"anh/chị\"."));
    assert!(system.contains("KHÔNG phải dữ kiện"));
    assert!(system.contains("8 giờ sáng"));
    assert_eq!(req.messages.len(), 4);
    assert!(
        matches!(&req.messages[2], crewmate_ai::Message::Assistant { content, .. } if content == "Dạ em chào anh/chị")
    );
    assert!(
        matches!(&req.messages[3], crewmate_ai::Message::User { content } if content == "Mấy giờ mở cửa vậy?")
    );
    // Kết quả công cụ được đưa lại cho LLM.
    assert!(
        fake.requests()[1]
            .messages
            .iter()
            .any(|m| matches!(m, crewmate_ai::Message::Tool { name, .. } if name == "shop_note"))
    );

    // Công cụ ghi chạy thật trong lượt thử nhưng không để lại gì.
    let notes: i64 = sqlx::query_scalar("SELECT count(*) FROM test_notes")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(notes, 0);
    // Lượng dùng AI: có đếm, ghi riêng "chạy thử".
    let usage: (bool, i64, i64) = sqlx::query_as(
        "SELECT is_test, calls, replies FROM ai_usage WHERE chain_id = $1::uuid AND agent_member_id = $2::uuid",
    )
    .bind(&chain)
    .bind(&id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(usage, (true, 3, 1));
    let report = owner.get(&format!("/api/chains/{chain}/usage")).await;
    assert_eq!(report.body["rows"][0]["is_test"], true);
    // Nhật ký agent có lượt thử; không tính vào hạn mức.
    let runs = owner.get(&ag(&chain, &format!("{id}/runs"))).await;
    assert_eq!(runs.status, StatusCode::OK, "{:?}", runs.body);
    assert_eq!(runs.body["runs"][0]["outcome"], "draft");
    assert_eq!(
        runs.body["runs"][0]["input"]["message"],
        "Mấy giờ mở cửa vậy?"
    );
    assert_eq!(owner.get(&ag(&chain, &id)).await.body["replies_today"], 0);

    // Lượt thật (agent bật, tự chủ "tự làm"): công cụ ghi được lưu.
    let mut s = settings("Lan");
    s["autonomy"] = json!("auto");
    owner.patch(&ag(&chain, &id), s).await;
    owner
        .post(&ag(&chain, &format!("{id}/enable")), json!({}))
        .await;
    fake.push(call("shop_note", json!({ "note": "thật" })));
    fake.push(text("Dạ em ghi rồi ạ"));
    let live = run_live(
        &st.agents,
        &st.ai,
        chain_id(&chain),
        member_id(&id),
        "test:page",
        input("ghi giúp em"),
    )
    .await
    .unwrap();
    assert_eq!(live.outcome, Outcome::Sent);
    let notes: i64 = sqlx::query_scalar("SELECT count(*) FROM test_notes")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(notes, 1);
    assert_eq!(owner.get(&ag(&chain, &id)).await.body["replies_today"], 1);
}

fn chain_id(s: &str) -> ChainId {
    s.parse().unwrap()
}

fn member_id(s: &str) -> MemberId {
    s.parse().unwrap()
}

fn input(message: &str) -> TestRunInput {
    TestRunInput {
        history: vec![],
        message: message.into(),
    }
}

#[sqlx::test(migrations = false)]
async fn handoff_errors_and_unavailable_ai(pool: PgPool) {
    let T {
        mut owner,
        chain,
        fake,
        ..
    } = setup(&pool).await;
    let agent = create(&mut owner, &chain, "core.chat", &[("knowledge", "view")]).await;
    let id = agent["id"].as_str().unwrap().to_owned();
    let test = format!("{id}/test");

    // LLM chuyển người: không trả lời, ghi lý do.
    fake.push(call(
        "handoff",
        json!({ "reason": "Khách muốn gặp chủ tiệm" }),
    ));
    let r = owner.post(&ag(&chain, &test), ask("cho gặp chủ")).await;
    assert_eq!(r.body["outcome"], "handoff", "{:?}", r.body);
    assert_eq!(r.body["reason"], "Khách muốn gặp chủ tiệm");
    assert_eq!(r.body["reply"], Value::Null);

    // Gọi công cụ không có → LLM nhận lỗi rồi trả lời tiếp.
    fake.push(call("xoa_het_du_lieu", json!({})));
    fake.push(text("Dạ em chưa có thông tin ạ"));
    let r = owner.post(&ag(&chain, &test), ask("xoá hết")).await;
    assert_eq!(r.body["outcome"], "draft");
    assert!(
        r.body["steps"][1]["result"]["error"]
            .as_str()
            .unwrap()
            .contains("không")
    );

    // LLM lỗi → không trả lời.
    fake.push(Err(LlmError {
        status: Some(500),
        message: "hỏng".into(),
    }));
    let r = owner.post(&ag(&chain, &test), ask("alo")).await;
    assert_eq!(r.body["outcome"], "failed");
    assert!(r.body["reason"].as_str().unwrap().starts_with("AI lỗi"));

    // Gọi công cụ mãi → dừng sau 6 lượt gọi LLM, chuyển người.
    for _ in 0..6 {
        fake.push(call("knowledge_search", json!({ "query": "giá" })));
    }
    let before = fake.requests().len();
    let r = owner.post(&ag(&chain, &test), ask("giá?")).await;
    assert_eq!(r.body["outcome"], "handoff");
    assert_eq!(fake.requests().len() - before, 6);

    // Câu trả lời rỗng → chuyển người.
    fake.push(text("  "));
    let r = owner.post(&ag(&chain, &test), ask("?")).await;
    assert_eq!(r.body["outcome"], "handoff");

    // Admin tắt AI → không gọi LLM.
    sqlx::query("UPDATE ai_settings SET enabled = false")
        .execute(&pool)
        .await
        .unwrap();
    let before = fake.requests().len();
    let r = owner.post(&ag(&chain, &test), ask("alo")).await;
    assert_eq!(r.body["outcome"], "handoff");
    assert_eq!(r.body["reason"], "AI đang tạm tắt trên toàn hệ thống.");
    assert_eq!(fake.requests().len(), before);

    // Tin nhắn sai.
    let r = owner.post(&ag(&chain, &test), ask("  ")).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
}

#[sqlx::test(migrations = false)]
async fn live_runs_respect_status_schedule_limits_and_lock(pool: PgPool) {
    let T {
        mut owner,
        chain,
        fake,
        st,
        ..
    } = setup(&pool).await;
    let agent = create(&mut owner, &chain, "core.chat", &[("knowledge", "view")]).await;
    let id = agent["id"].as_str().unwrap().to_owned();
    let mut s = settings("Lan");
    s["autonomy"] = json!("auto");
    s["daily_limit"] = json!(2);
    owner.patch(&ag(&chain, &id), s.clone()).await;
    let live = |msg: &'static str| {
        let st = st.clone();
        let (c, a) = (chain_id(&chain), member_id(&id));
        async move {
            run_live(&st.agents, &st.ai, c, a, "page:1", input(msg))
                .await
                .unwrap()
        }
    };

    // Đang tạm dừng → bỏ qua, không gọi LLM.
    let r = live("alo").await;
    assert_eq!(
        (r.outcome, r.reason.as_deref()),
        (Outcome::Skipped, Some("Agent đang tạm dừng."))
    );
    assert!(fake.requests().is_empty());

    owner
        .post(&ag(&chain, &format!("{id}/enable")), json!({}))
        .await;
    fake.push(text("Dạ 1"));
    fake.push(text("Dạ 2"));
    assert_eq!(live("1").await.outcome, Outcome::Sent);
    assert!(
        !audit_actions(&pool, &chain)
            .await
            .contains(&"agent.limit_reached".to_owned())
    );
    assert_eq!(live("2").await.outcome, Outcome::Sent);
    // Chạm hạn mức → báo (nhật ký); lượt sau bị bỏ qua, không gọi LLM.
    assert!(
        audit_actions(&pool, &chain)
            .await
            .contains(&"agent.limit_reached".to_owned())
    );
    // … và cảnh báo trong Hộp thư nội bộ của chủ (agent chưa có người phụ trách).
    let alerts = owner
        .get(&format!("/api/chains/{chain}/threads"))
        .await
        .body;
    assert_eq!(alerts[0]["kind"], "alert");
    assert_eq!(alerts[0]["subject"], "Agent Lan đã hết hạn mức hôm nay");
    assert_eq!(alerts[0]["priority"], "high");
    assert_eq!(alerts[0]["created_by"], Value::Null);
    let r = live("3").await;
    assert_eq!(r.outcome, Outcome::Skipped);
    assert_eq!(r.reason.as_deref(), Some("Agent đã hết hạn mức hôm nay."));
    assert_eq!(fake.requests().len(), 2);
    // Chạy thử vẫn chạy được (không tính hạn mức).
    fake.push(text("Dạ thử"));
    let r = owner
        .post(&ag(&chain, &format!("{id}/test")), ask("thử"))
        .await;
    assert_eq!(r.body["outcome"], "sent");
    let usage: Vec<(bool, i64)> = sqlx::query_as(
        "SELECT is_test, replies FROM ai_usage WHERE chain_id = $1::uuid ORDER BY is_test",
    )
    .bind(&chain)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(usage, [(false, 2), (true, 1)]);

    // Ngoài giờ hoạt động (nghỉ cả tuần).
    s["daily_limit"] = json!(null);
    s["schedule"] = json!(
        (0..7)
            .map(|_| json!({ "closed": true, "open": "08:00", "close": "17:00" }))
            .collect::<Vec<_>>()
    );
    let r = owner.patch(&ag(&chain, &id), s.clone()).await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    assert_eq!(
        live("4").await.reason.as_deref(),
        Some("Ngoài giờ hoạt động của agent.")
    );

    // Tự chủ "tắt" → bỏ qua.
    s["schedule"] = json!(null);
    s["autonomy"] = json!("off");
    owner.patch(&ag(&chain, &id), s).await;
    assert_eq!(live("5").await.outcome, Outcome::Skipped);

    // Chuỗi bị khoá → agent dừng.
    sqlx::query("UPDATE chains SET status = 'locked' WHERE id = $1::uuid")
        .bind(&chain)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        live("6").await.reason.as_deref(),
        Some("Doanh nghiệp đang bị khoá.")
    );
    assert_eq!(fake.requests().len(), 3);
}

#[sqlx::test(migrations = false)]
async fn one_agent_per_source(pool: PgPool) {
    let T {
        mut owner, chain, ..
    } = setup(&pool).await;
    let a = create(&mut owner, &chain, "core.chat", &[]).await;
    let b = create(&mut owner, &chain, "core.chat", &[]).await;
    let (a, b) = (
        member_id(a["id"].as_str().unwrap()),
        member_id(b["id"].as_str().unwrap()),
    );
    let c = chain_id(&chain);
    let mut conn = pool.acquire().await.unwrap();

    sources::assign(&mut conn, c, "page:1", a).await.unwrap();
    sources::assign(&mut conn, c, "page:1", a).await.unwrap(); // giao lại: không sao
    let err = sources::assign(&mut conn, c, "page:1", b)
        .await
        .unwrap_err();
    let crewmate_kernel::ApiError::Client { code, message, .. } = err else {
        panic!("phải là lỗi 409: {err:?}");
    };
    assert_eq!(code, "source_taken");
    assert!(message.contains("Lan"), "{message}");
    assert_eq!(
        sources::holder(&mut conn, c, "page:1").await.unwrap(),
        Some(a)
    );
    sources::release(&mut conn, c, "page:1", b).await.unwrap(); // không phải agent giữ: bỏ qua
    assert_eq!(
        sources::holder(&mut conn, c, "page:1").await.unwrap(),
        Some(a)
    );
    sources::release(&mut conn, c, "page:1", a).await.unwrap();
    sources::assign(&mut conn, c, "page:1", b).await.unwrap();
    let view = owner.get(&ag(&chain, &b.to_string())).await;
    assert_eq!(view.body["sources"], json!(["page:1"]));

    // Xoá agent → nguồn được gỡ.
    owner.delete(&ag(&chain, &b.to_string())).await;
    assert_eq!(sources::holder(&mut conn, c, "page:1").await.unwrap(), None);
}

#[sqlx::test(migrations = false)]
async fn agents_are_isolated_between_chains(pool: PgPool) {
    let T {
        app,
        mut owner,
        chain,
        ..
    } = setup(&pool).await;
    let agent = create(&mut owner, &chain, "core.chat", &[]).await;
    let id = agent["id"].as_str().unwrap().to_owned();
    let folders = owner
        .get(&format!("/api/chains/{chain}/knowledge/folders"))
        .await;
    let folder_a = folders.body[0]["id"].as_str().unwrap().to_owned();
    let me_a: String =
        sqlx::query_scalar("SELECT id::text FROM members WHERE chain_id = $1::uuid AND is_owner")
            .bind(&chain)
            .fetch_one(&pool)
            .await
            .unwrap();

    let mut other = Browser::new(&app);
    other.signup("chu-b@tiem.test").await;
    let chain_b = other.create_chain("Tiệm B").await;

    // Người ngoài gọi bằng id chuỗi A → 404.
    for path in [
        ag(&chain, ""),
        ag(&chain, &id),
        ag(&chain, &format!("{id}/runs")),
    ] {
        assert_eq!(
            other.get(&path).await.status,
            StatusCode::NOT_FOUND,
            "{path}"
        );
    }
    // Id agent của chuỗi A trong URL của chuỗi B → 404.
    assert_eq!(
        other.get(&ag(&chain_b, &id)).await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        other.get(&ag(&chain_b, &format!("{id}/runs"))).await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        other.patch(&ag(&chain_b, &id), settings("X")).await.status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        other
            .put(&ag(&chain_b, &format!("{id}/access")), access(&[]))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        other
            .post(&ag(&chain_b, &format!("{id}/enable")), json!({}))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        other
            .post(&ag(&chain_b, &format!("{id}/test")), ask("alo"))
            .await
            .status,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        other.delete(&ag(&chain_b, &id)).await.status,
        StatusCode::NOT_FOUND
    );
    // Thư mục tri thức / người phụ trách của chuỗi A không gán được cho agent chuỗi B.
    let mut s = settings("X");
    s["knowledge_folder_ids"] = json!([folder_a]);
    let r = other
        .post(
            &ag(&chain_b, ""),
            json!({ "template_key": "core.chat", "settings": s, "access": access(&[]) }),
        )
        .await;
    assert_eq!(r.code(), "invalid_folder");
    let mut acc = access(&[]);
    acc["supervisor_id"] = json!(me_a);
    let r = other
        .post(
            &ag(&chain_b, ""),
            json!({ "template_key": "core.chat", "settings": settings("X"), "access": acc }),
        )
        .await;
    assert_eq!(r.code(), "invalid_supervisor");
    // Agent chuỗi A vẫn nguyên.
    assert_eq!(
        owner.get(&ag(&chain, &id)).await.body["display_name"],
        "Lan"
    );
}

#[sqlx::test(migrations = false)]
async fn branch_info_reads_branches_in_scope(pool: PgPool) {
    let T {
        mut owner,
        chain,
        fake,
        ..
    } = setup(&pool).await;
    let r = owner
        .post(
            &format!("/api/chains/{chain}/branches"),
            json!({ "name": "Chi nhánh Quận 7", "address": "12 Nguyễn Thị Thập, Quận 7" }),
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{:?}", r.body);
    let q7 = r.body["id"].as_str().unwrap().to_owned();

    // Agent chỉ được vào chi nhánh Quận 7.
    let mut acc = access(&[("branches", "view")]);
    acc["all_branches"] = json!(false);
    acc["branch_ids"] = json!([q7]);
    let r = owner
        .post(
            &ag(&chain, ""),
            json!({ "template_key": "core.chat", "settings": settings("Lan"), "access": acc }),
        )
        .await;
    assert_eq!(r.status, StatusCode::CREATED, "{:?}", r.body);
    let id = r.body["id"].as_str().unwrap().to_owned();

    let tool_result = |run: &Value| {
        run["steps"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["type"] == "tool")
            .unwrap()["result"]
            .clone()
    };

    fake.push(call("branch_info", json!({})));
    fake.push(text("Dạ"));
    let r = owner
        .post(&ag(&chain, &format!("{id}/test")), ask("địa chỉ ở đâu?"))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{:?}", r.body);
    let out = tool_result(&r.body);
    let branches = out["branches"].as_array().unwrap();
    assert_eq!(branches.len(), 1, "chỉ thấy chi nhánh trong phạm vi: {out}");
    assert_eq!(branches[0]["name"], "Chi nhánh Quận 7");
    assert_eq!(branches[0]["address"], "12 Nguyễn Thị Thập, Quận 7");
    assert_eq!(branches[0]["opening_hours"].as_array().unwrap().len(), 7);
    assert!(branches[0]["open_now"].is_boolean());

    // Lọc không khớp → danh sách rỗng + ghi chú cho LLM.
    fake.push(call("branch_info", json!({ "query": "Quận 1" })));
    fake.push(text("Dạ"));
    let r = owner
        .post(
            &ag(&chain, &format!("{id}/test")),
            ask("có chi nhánh quận 1 không?"),
        )
        .await;
    let out = tool_result(&r.body);
    assert_eq!(out["branches"], json!([]));
    assert!(out["note"].is_string());

    // Đóng chi nhánh → agent không còn thấy.
    owner
        .post(
            &format!("/api/chains/{chain}/branches/{q7}/close"),
            json!({}),
        )
        .await;
    fake.push(call("branch_info", json!({})));
    fake.push(text("Dạ"));
    let r = owner
        .post(&ag(&chain, &format!("{id}/test")), ask("địa chỉ?"))
        .await;
    assert_eq!(tool_result(&r.body)["branches"], json!([]));
}

#[sqlx::test(migrations = false)]
async fn live_handoff_creates_task_for_people(pool: PgPool) {
    let T {
        mut owner,
        chain,
        fake,
        st,
        ..
    } = setup(&pool).await;
    let agent = create(&mut owner, &chain, "core.chat", &[("knowledge", "view")]).await;
    let id = agent["id"].as_str().unwrap().to_owned();
    let mut s = settings("Lan");
    s["autonomy"] = json!("auto");
    owner.patch(&ag(&chain, &id), s).await;
    owner
        .post(&ag(&chain, &format!("{id}/enable")), json!({}))
        .await;

    // Chạy thử chuyển người → không tạo việc (Chạy thử không để lại dữ liệu).
    fake.push(call("handoff", json!({ "reason": "Khách muốn gặp chủ" })));
    owner
        .post(&ag(&chain, &format!("{id}/test")), ask("cho gặp chủ"))
        .await;
    assert_eq!(
        owner
            .get(&format!("/api/chains/{chain}/threads"))
            .await
            .body,
        json!([])
    );

    // Lượt thật → việc được giao cho chủ (agent chưa có người phụ trách), có liên kết tới lượt chạy.
    fake.push(call("handoff", json!({ "reason": "Khách muốn gặp chủ" })));
    let run = run_live(
        &st.agents,
        &st.ai,
        chain_id(&chain),
        member_id(&id),
        "page:1",
        input("cho em gặp chủ shop"),
    )
    .await
    .unwrap();
    assert_eq!(run.outcome, Outcome::Handoff);
    let list = owner
        .get(&format!("/api/chains/{chain}/threads"))
        .await
        .body;
    let task = &list[0];
    assert_eq!(task["kind"], "task");
    assert_eq!(task["subject"], "Lan: Khách muốn gặp chủ");
    assert_eq!(task["created_by"]["display_name"], "Lan");
    assert_eq!(task["created_by"]["kind"], "agent");
    assert_eq!(task["unread"], true);
    assert_eq!(task["reference"]["type"], "agent_run");
    assert_eq!(task["reference"]["id"], run.id.to_string());
    assert!(
        task["last_message"]["preview"]
            .as_str()
            .unwrap()
            .contains("cho em gặp chủ shop")
    );
}
