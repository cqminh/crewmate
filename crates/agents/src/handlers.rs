//! API agent. Quyền:
//! - xem (mẫu, danh sách, chi tiết, nhật ký): menu Agent `xem`;
//! - tạo / xoá / đổi quyền + phạm vi + người phụ trách + trần: chỉ chủ chuỗi;
//! - sửa cài đặt, bật / dừng, Chạy thử: chủ chuỗi hoặc người phụ trách có menu Agent `sửa`
//!   (không vượt trần chủ chuỗi đặt).
//!
//! Mọi thay đổi ghi nhật ký chuỗi.

use axum::{
    Json,
    extract::{Path, Query, State, rejection::PathRejection, rejection::QueryRejection},
    http::StatusCode,
};
use crewmate_ai::Ai;
use crewmate_apps::{Autonomy, Level, SourceKind};
use crewmate_audit::{self as audit, Actor, Event};
use crewmate_identity::CurrentUser;
use crewmate_kernel::{
    ApiError, ApiResult,
    error::ErrorBody,
    http::ClientInfo,
    ids::{ChainId, MemberId},
    ratelimit::{self, Limit},
};
use crewmate_org::{ChainCtx, Scope, access_snapshot, clear_access, member_grants};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgConnection;
use utoipa::{IntoParams, ToSchema};

use crate::{
    Agents, MENU,
    model::{
        self, AgentAccessInput, AgentSettingsInput, AgentView, Caps, CreateAgentInput, Settings,
    },
    run::{self, Mode, RunId, RunView, TestRunInput, Turn},
};

/// Chạy thử: tối đa 20 lượt / phút / thành viên (mỗi lượt tốn lượt gọi AI thật).
const TEST_PER_MEMBER: Limit = Limit::new(20, 60);
const MAX_MESSAGE: usize = 2_000;
const MAX_HISTORY: usize = 20;
const RUNS_PAGE: i64 = 20;

/// Công cụ trong 1 mẫu agent.
#[derive(Serialize, ToSchema)]
pub struct ToolView {
    pub key: String,
    pub label: String,
    pub app_id: String,
    /// Menu agent cần quyền (trống = luôn dùng được).
    pub menu: Option<String>,
    pub menu_label: Option<String>,
    /// Mức quyền cần trên menu.
    pub level: Level,
    /// Có ghi dữ liệu / gửi ra ngoài.
    pub writes: bool,
}

#[derive(Serialize, ToSchema)]
pub struct TemplateView {
    pub key: String,
    pub name: String,
    pub description: String,
    pub app_id: String,
    pub app_name: String,
    /// App của mẫu đang bật (chỉ tạo agent từ mẫu của app đang bật).
    pub app_enabled: bool,
    pub sources: Vec<SourceKind>,
    pub default_autonomy: Autonomy,
    pub tools: Vec<ToolView>,
}

#[derive(Serialize, ToSchema)]
pub struct AgentRunPage {
    pub runs: Vec<RunView>,
    /// Gửi lại làm `before` để xem tiếp; trống = hết.
    pub next_before: Option<RunId>,
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct RunsQuery {
    /// Lấy các lượt cũ hơn lượt này.
    pub before: Option<RunId>,
    /// Số lượt mỗi trang (mặc định 20, tối đa 50).
    pub limit: Option<i64>,
}

#[derive(Deserialize)]
pub struct AgentPath {
    #[allow(dead_code)]
    chain_id: ChainId,
    agent_id: MemberId,
}

fn agent_id(path: Result<Path<AgentPath>, PathRejection>) -> ApiResult<MemberId> {
    path.map(|Path(p)| p.agent_id)
        .map_err(|_| ApiError::not_found())
}

async fn agent_view(agents: &Agents, ctx: &ChainCtx, id: MemberId) -> ApiResult<AgentView> {
    let row = model::load_row(agents.db(), ctx.chain_id, id).await?;
    let grants = member_grants(agents.db(), agents.catalog(), ctx.chain_id, id).await?;
    Ok(model::view(agents.catalog(), ctx, row, grants.as_ref()))
}

/// Khoá dòng agent trong transaction (các lần sửa 1 agent chạy lần lượt).
async fn lock_agent(conn: &mut PgConnection, chain_id: ChainId, id: MemberId) -> ApiResult<()> {
    sqlx::query_scalar::<_, i32>(
        "SELECT 1 FROM agents WHERE chain_id = $1 AND member_id = $2 FOR UPDATE",
    )
    .bind(chain_id)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?
    .map(|_| ())
    .ok_or_else(ApiError::not_found)
}

/// Phần cài đặt hiện tại (ghi nhật ký trước / sau).
fn settings_snapshot(v: &AgentView) -> Value {
    json!({
        "display_name": v.display_name,
        "persona": v.persona,
        "knowledge_folder_ids": v.knowledge_folder_ids,
        "autonomy": v.autonomy,
        "daily_limit": v.daily_limit,
        "monthly_limit": v.monthly_limit,
        "schedule": v.schedule,
    })
}

async fn access_snapshot_of(
    conn: &mut PgConnection,
    chain_id: ChainId,
    id: MemberId,
) -> ApiResult<Value> {
    let mut snap = access_snapshot(conn, chain_id, id).await?;
    let caps: (Option<MemberId>, String, Option<i32>, Option<i32>) = sqlx::query_as(
        "SELECT m.supervisor_id, a.autonomy_cap, a.daily_limit_cap, a.monthly_limit_cap
         FROM agents a JOIN members m ON m.chain_id = a.chain_id AND m.id = a.member_id
         WHERE a.chain_id = $1 AND a.member_id = $2",
    )
    .bind(chain_id)
    .bind(id)
    .fetch_one(&mut *conn)
    .await?;
    snap["supervisor_id"] = json!(caps.0);
    snap["autonomy_cap"] = json!(caps.1);
    snap["daily_limit_cap"] = json!(caps.2);
    snap["monthly_limit_cap"] = json!(caps.3);
    Ok(snap)
}

fn audit_event(ctx: &ChainCtx, action: &'static str, id: MemberId, client: &ClientInfo) -> Event {
    Event::new(Actor::Member(ctx.member_id.0), action)
        .chain(ctx.chain_id)
        .target("member", id.0)
        .ip(client.ip_string())
}

// ---------- Mẫu ----------

/// Mẫu agent của mọi app (kèm app có đang bật không + công cụ + quyền cần).
#[utoipa::path(get, path = "/api/chains/{chain_id}/agent-templates", tag = "agents",
    params(("chain_id" = ChainId, Path)),
    responses((status = 200, body = Vec<TemplateView>), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn list_templates(
    State(agents): State<Agents>,
    ctx: ChainCtx,
) -> ApiResult<Json<Vec<TemplateView>>> {
    ctx.require(MENU, Level::View, None)?;
    let catalog = agents.catalog();
    Ok(Json(
        catalog
            .templates()
            .map(|t| TemplateView {
                key: t.key.to_owned(),
                name: t.name.to_owned(),
                description: t.description.to_owned(),
                app_id: t.app_id.to_owned(),
                app_name: catalog
                    .manifest(t.app_id)
                    .map_or(t.app_id, |m| m.name)
                    .to_owned(),
                app_enabled: ctx.app_enabled(t.app_id),
                sources: t.sources.to_vec(),
                default_autonomy: t.default_autonomy,
                tools: t
                    .tools
                    .iter()
                    .filter_map(|k| catalog.tool(k))
                    .map(|tool| ToolView {
                        key: tool.key().to_owned(),
                        label: tool.label().to_owned(),
                        app_id: tool.app_id().to_owned(),
                        menu: tool.menu().map(str::to_owned),
                        menu_label: tool
                            .menu()
                            .and_then(|m| catalog.menu(m))
                            .map(|(_, m)| m.label.to_owned()),
                        level: tool.level(),
                        writes: tool.writes(),
                    })
                    .collect(),
            })
            .collect(),
    ))
}

// ---------- Agent ----------

/// Agent của chuỗi (chưa xoá).
#[utoipa::path(get, path = "/api/chains/{chain_id}/agents", tag = "agents",
    params(("chain_id" = ChainId, Path)),
    responses((status = 200, body = Vec<AgentView>), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn list_agents(
    State(agents): State<Agents>,
    ctx: ChainCtx,
) -> ApiResult<Json<Vec<AgentView>>> {
    ctx.require(MENU, Level::View, None)?;
    let rows = model::load_rows(agents.db(), ctx.chain_id, None).await?;
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let grants =
            member_grants(agents.db(), agents.catalog(), ctx.chain_id, row.member_id).await?;
        out.push(model::view(agents.catalog(), &ctx, row, grants.as_ref()));
    }
    Ok(Json(out))
}

#[utoipa::path(get, path = "/api/chains/{chain_id}/agents/{agent_id}", tag = "agents",
    params(("chain_id" = ChainId, Path), ("agent_id" = MemberId, Path)),
    responses((status = 200, body = AgentView), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn get_agent(
    State(agents): State<Agents>,
    ctx: ChainCtx,
    path: Result<Path<AgentPath>, PathRejection>,
) -> ApiResult<Json<AgentView>> {
    let id = agent_id(path)?;
    ctx.require(MENU, Level::View, None)?;
    Ok(Json(agent_view(&agents, &ctx, id).await?))
}

/// Tạo agent từ mẫu (chỉ chủ chuỗi). Agent tạo xong ở trạng thái tạm dừng: chạy thử rồi mới bật.
#[utoipa::path(post, path = "/api/chains/{chain_id}/agents", tag = "agents",
    params(("chain_id" = ChainId, Path)), request_body = CreateAgentInput,
    responses((status = 201, body = AgentView), (status = 400, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody), (status = 409, body = ErrorBody, description = "`app_disabled`"), (status = 423, body = ErrorBody)))]
pub async fn create_agent(
    State(agents): State<Agents>,
    client: ClientInfo,
    ctx: ChainCtx,
    Json(input): Json<CreateAgentInput>,
) -> ApiResult<(StatusCode, Json<AgentView>)> {
    ctx.require_owner()?;
    let catalog = agents.catalog();
    let template = catalog
        .template(&input.template_key)
        .ok_or_else(|| ApiError::bad_request("invalid_template", "Mẫu agent không có."))?;
    if !ctx.app_enabled(template.app_id) {
        return Err(app_disabled(catalog, template.app_id));
    }
    let id = MemberId::new();
    let mut tx = agents.db().begin().await?;
    let settings = Settings::validate(&mut tx, ctx.chain_id, input.settings).await?;
    let scope = Scope::validate(
        &mut tx,
        catalog,
        ctx.chain_id,
        input.access.all_branches,
        &input.access.branch_ids,
        &input.access.permissions,
    )
    .await?;
    let caps = Caps::validate(&mut tx, ctx.chain_id, &input.access).await?;
    sqlx::query(
        "INSERT INTO members (id, chain_id, kind, display_name, status, supervisor_id, created_by)
         VALUES ($1, $2, 'agent', $3, 'paused', $4, $5)",
    )
    .bind(id)
    .bind(ctx.chain_id)
    .bind(&settings.display_name)
    .bind(ctx.member_id)
    .bind(ctx.user_id)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO agents (member_id, chain_id, template_key, autonomy) VALUES ($1, $2, $3, $4)",
    )
    .bind(id)
    .bind(ctx.chain_id)
    .bind(template.key)
    .bind(settings.autonomy.as_str())
    .execute(&mut *tx)
    .await?;
    settings.write(&mut tx, ctx.chain_id, id).await?;
    scope.write(&mut tx, ctx.chain_id, id).await?;
    caps.write(&mut tx, ctx.chain_id, id, ctx.member_id).await?;
    let access = access_snapshot_of(&mut tx, ctx.chain_id, id).await?;
    audit::record(
        &mut *tx,
        audit_event(&ctx, "agent.create", id, &client).changes(json!({
            "display_name": settings.display_name,
            "template": template.key,
            "access": access,
        })),
    )
    .await?;
    tx.commit().await?;
    Ok((
        StatusCode::CREATED,
        Json(agent_view(&agents, &ctx, id).await?),
    ))
}

fn app_disabled(catalog: &crewmate_apps::Catalog, app_id: &str) -> ApiError {
    let name = catalog.manifest(app_id).map_or(app_id, |m| m.name);
    ApiError::conflict(
        "app_disabled",
        format!("App {name} đang tắt: bật lại trong Danh mục app trước."),
    )
}

/// Sửa nhân cách, tri thức, tự chủ, hạn mức, giờ hoạt động (chủ chuỗi / người phụ trách).
/// Người phụ trách: không vượt trần chủ chuỗi đặt (403 `over_cap`); đổi tri thức cần quyền xem Tri thức.
#[utoipa::path(patch, path = "/api/chains/{chain_id}/agents/{agent_id}", tag = "agents",
    params(("chain_id" = ChainId, Path), ("agent_id" = MemberId, Path)), request_body = AgentSettingsInput,
    responses((status = 200, body = AgentView), (status = 400, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn update_agent(
    State(agents): State<Agents>,
    client: ClientInfo,
    ctx: ChainCtx,
    path: Result<Path<AgentPath>, PathRejection>,
    Json(input): Json<AgentSettingsInput>,
) -> ApiResult<Json<AgentView>> {
    let id = agent_id(path)?;
    ctx.require(MENU, Level::View, None)?;
    let mut tx = agents.db().begin().await?;
    lock_agent(&mut tx, ctx.chain_id, id).await?;
    let row = model::load_row(&mut *tx, ctx.chain_id, id).await?;
    model::require_manage(&ctx, &row)?;
    let settings = Settings::validate(&mut tx, ctx.chain_id, input).await?;
    if !ctx.is_owner {
        settings.check_caps(&row)?;
        if settings.folders != row.folder_ids {
            ctx.require(crewmate_knowledge::MENU, Level::View, None)?;
        }
    }
    let before = agent_view(&agents, &ctx, id).await?;
    settings.write(&mut tx, ctx.chain_id, id).await?;
    let after_row = model::load_row(&mut *tx, ctx.chain_id, id).await?;
    let grants = member_grants(agents.db(), agents.catalog(), ctx.chain_id, id).await?;
    let after = model::view(agents.catalog(), &ctx, after_row, grants.as_ref());
    audit::record(
        &mut *tx,
        audit_event(&ctx, "agent.update", id, &client).changes(json!({
            "display_name": after.display_name,
            "before": settings_snapshot(&before),
            "after": settings_snapshot(&after),
        })),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(after))
}

/// Đổi phạm vi chi nhánh, quyền menu, người phụ trách, trần cho người phụ trách (chỉ chủ chuỗi).
#[utoipa::path(put, path = "/api/chains/{chain_id}/agents/{agent_id}/access", tag = "agents",
    params(("chain_id" = ChainId, Path), ("agent_id" = MemberId, Path)), request_body = AgentAccessInput,
    responses((status = 200, body = AgentView), (status = 400, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn update_agent_access(
    State(agents): State<Agents>,
    client: ClientInfo,
    ctx: ChainCtx,
    path: Result<Path<AgentPath>, PathRejection>,
    Json(input): Json<AgentAccessInput>,
) -> ApiResult<Json<AgentView>> {
    let id = agent_id(path)?;
    ctx.require_owner()?;
    let mut tx = agents.db().begin().await?;
    lock_agent(&mut tx, ctx.chain_id, id).await?;
    let name = model::load_row(&mut *tx, ctx.chain_id, id)
        .await?
        .display_name;
    let scope = Scope::validate(
        &mut tx,
        agents.catalog(),
        ctx.chain_id,
        input.all_branches,
        &input.branch_ids,
        &input.permissions,
    )
    .await?;
    let caps = Caps::validate(&mut tx, ctx.chain_id, &input).await?;
    let before = access_snapshot_of(&mut tx, ctx.chain_id, id).await?;
    scope.write(&mut tx, ctx.chain_id, id).await?;
    caps.write(&mut tx, ctx.chain_id, id, ctx.member_id).await?;
    let after = access_snapshot_of(&mut tx, ctx.chain_id, id).await?;
    audit::record(
        &mut *tx,
        audit_event(&ctx, "agent.access", id, &client).changes(json!({
            "display_name": name,
            "before": before,
            "after": after,
        })),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(agent_view(&agents, &ctx, id).await?))
}

/// Xoá agent (chỉ chủ chuỗi, cần xác nhận lại mật khẩu). Giữ nhật ký; nguồn việc được gỡ.
#[utoipa::path(delete, path = "/api/chains/{chain_id}/agents/{agent_id}", tag = "agents",
    params(("chain_id" = ChainId, Path), ("agent_id" = MemberId, Path)),
    responses((status = 204), (status = 403, body = ErrorBody, description = "`owner_only` hoặc `reauth_required`"),
        (status = 404, body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn delete_agent(
    State(agents): State<Agents>,
    client: ClientInfo,
    user: CurrentUser,
    ctx: ChainCtx,
    path: Result<Path<AgentPath>, PathRejection>,
) -> ApiResult<StatusCode> {
    let id = agent_id(path)?;
    ctx.require_owner()?;
    user.require_recent_auth()?;
    let mut tx = agents.db().begin().await?;
    lock_agent(&mut tx, ctx.chain_id, id).await?;
    let row = model::load_row(&mut *tx, ctx.chain_id, id).await?;
    let before = access_snapshot_of(&mut tx, ctx.chain_id, id).await?;
    sqlx::query(
        "UPDATE members SET status = 'removed', updated_at = now() WHERE chain_id = $1 AND id = $2",
    )
    .bind(ctx.chain_id)
    .bind(id)
    .execute(&mut *tx)
    .await?;
    clear_access(&mut tx, ctx.chain_id, id).await?;
    sqlx::query("DELETE FROM agent_sources WHERE chain_id = $1 AND agent_member_id = $2")
        .bind(ctx.chain_id)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    audit::record(
        &mut *tx,
        audit_event(&ctx, "agent.delete", id, &client).changes(json!({
            "display_name": row.display_name,
            "template": row.template_key,
            "sources": row.sources,
            "before": before,
        })),
    )
    .await?;
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn set_status(
    agents: &Agents,
    client: &ClientInfo,
    ctx: &ChainCtx,
    id: MemberId,
    active: bool,
) -> ApiResult<AgentView> {
    ctx.require(MENU, Level::View, None)?;
    let mut tx = agents.db().begin().await?;
    lock_agent(&mut tx, ctx.chain_id, id).await?;
    let row = model::load_row(&mut *tx, ctx.chain_id, id).await?;
    model::require_manage(ctx, &row)?;
    if active {
        let app = agents
            .catalog()
            .template(&row.template_key)
            .map(|t| t.app_id)
            .ok_or_else(|| ApiError::conflict("invalid_template", "Mẫu agent không còn."))?;
        if !ctx.app_enabled(app) {
            return Err(app_disabled(agents.catalog(), app));
        }
    }
    if row.active() != active {
        sqlx::query(
            "UPDATE members SET status = $3, updated_at = now() WHERE chain_id = $1 AND id = $2",
        )
        .bind(ctx.chain_id)
        .bind(id)
        .bind(if active { "active" } else { "paused" })
        .execute(&mut *tx)
        .await?;
        audit::record(
            &mut *tx,
            audit_event(
                ctx,
                if active {
                    "agent.enable"
                } else {
                    "agent.pause"
                },
                id,
                client,
            )
            .changes(json!({ "display_name": row.display_name })),
        )
        .await?;
    }
    tx.commit().await?;
    agent_view(agents, ctx, id).await
}

/// Bật agent (chủ chuỗi / người phụ trách). App của mẫu đang tắt → 409 `app_disabled`.
#[utoipa::path(post, path = "/api/chains/{chain_id}/agents/{agent_id}/enable", tag = "agents",
    params(("chain_id" = ChainId, Path), ("agent_id" = MemberId, Path)),
    responses((status = 200, body = AgentView), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn enable_agent(
    State(agents): State<Agents>,
    client: ClientInfo,
    ctx: ChainCtx,
    path: Result<Path<AgentPath>, PathRejection>,
) -> ApiResult<Json<AgentView>> {
    let id = agent_id(path)?;
    Ok(Json(set_status(&agents, &client, &ctx, id, true).await?))
}

/// Tạm dừng agent (chủ chuỗi / người phụ trách).
#[utoipa::path(post, path = "/api/chains/{chain_id}/agents/{agent_id}/pause", tag = "agents",
    params(("chain_id" = ChainId, Path), ("agent_id" = MemberId, Path)),
    responses((status = 200, body = AgentView), (status = 403, body = ErrorBody), (status = 404, body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn pause_agent(
    State(agents): State<Agents>,
    client: ClientInfo,
    ctx: ChainCtx,
    path: Result<Path<AgentPath>, PathRejection>,
) -> ApiResult<Json<AgentView>> {
    let id = agent_id(path)?;
    Ok(Json(set_status(&agents, &client, &ctx, id, false).await?))
}

fn check_text(s: &str, label: &str) -> ApiResult<()> {
    let n = s.trim().chars().count();
    if n == 0 || n > MAX_MESSAGE {
        return Err(ApiError::bad_request(
            "invalid_input",
            format!("{label}: 1–{MAX_MESSAGE} ký tự."),
        ));
    }
    if s.chars()
        .any(|c| c.is_control() && c != '\n' && c != '\t' && c != '\r')
    {
        return Err(ApiError::bad_request(
            "invalid_input",
            format!("{label} có ký tự không hợp lệ."),
        ));
    }
    Ok(())
}

/// 1 lượt Chạy thử: gõ như khách (kèm lịch sử thử từ web), xem từng bước. Dùng dữ liệu thật của chuỗi;
/// công cụ ghi chạy trong transaction bị huỷ cuối lượt. Có đếm lượng dùng AI (ghi riêng "chạy thử"),
/// không tính vào hạn mức của agent.
#[utoipa::path(post, path = "/api/chains/{chain_id}/agents/{agent_id}/test", tag = "agents",
    params(("chain_id" = ChainId, Path), ("agent_id" = MemberId, Path)), request_body = TestRunInput,
    responses((status = 200, body = RunView), (status = 400, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody), (status = 423, body = ErrorBody), (status = 429, body = ErrorBody)))]
pub async fn test_agent(
    State(agents): State<Agents>,
    State(ai): State<Ai>,
    ctx: ChainCtx,
    path: Result<Path<AgentPath>, PathRejection>,
    Json(input): Json<TestRunInput>,
) -> ApiResult<Json<RunView>> {
    let id = agent_id(path)?;
    ctx.require(MENU, Level::View, None)?;
    let row = model::load_row(agents.db(), ctx.chain_id, id).await?;
    model::require_manage(&ctx, &row)?;
    check_text(&input.message, "Tin nhắn")?;
    if input.history.len() > MAX_HISTORY {
        return Err(ApiError::bad_request(
            "invalid_input",
            format!("Lịch sử thử tối đa {MAX_HISTORY} tin."),
        ));
    }
    for Turn { content, .. } in &input.history {
        check_text(content, "Lịch sử")?;
    }
    ratelimit::hit(
        agents.db(),
        &format!("agent-test:member:{}", ctx.member_id),
        TEST_PER_MEMBER,
    )
    .await?;
    let input = TestRunInput {
        history: input
            .history
            .into_iter()
            .map(|t| Turn {
                role: t.role,
                content: t.content.trim().to_owned(),
            })
            .collect(),
        message: input.message.trim().to_owned(),
    };
    let mut view = run::run(
        &agents,
        &ai,
        ctx.chain_id,
        id,
        input,
        Mode::Test { by: ctx.member_id },
    )
    .await?;
    view.run_by_name = sqlx::query_scalar("SELECT display_name FROM members WHERE id = $1")
        .bind(ctx.member_id)
        .fetch_optional(agents.db())
        .await?;
    Ok(Json(view))
}

/// Nhật ký lượt chạy của agent (cả Chạy thử), mới nhất trước.
#[utoipa::path(get, path = "/api/chains/{chain_id}/agents/{agent_id}/runs", tag = "agents",
    params(("chain_id" = ChainId, Path), ("agent_id" = MemberId, Path), RunsQuery),
    responses((status = 200, body = AgentRunPage), (status = 400, body = ErrorBody), (status = 403, body = ErrorBody),
        (status = 404, body = ErrorBody), (status = 423, body = ErrorBody)))]
pub async fn list_runs(
    State(agents): State<Agents>,
    ctx: ChainCtx,
    path: Result<Path<AgentPath>, PathRejection>,
    query: Result<Query<RunsQuery>, QueryRejection>,
) -> ApiResult<Json<AgentRunPage>> {
    let id = agent_id(path)?;
    ctx.require(MENU, Level::View, None)?;
    let Query(q) = query.map_err(|_| ApiError::bad_request("invalid_query", "Tham số sai."))?;
    // Agent phải thuộc chuỗi này (id chuỗi khác → 404).
    model::load_row(agents.db(), ctx.chain_id, id).await?;
    let limit = q.limit.unwrap_or(RUNS_PAGE).clamp(1, 50);
    let runs = run::list(agents.db(), ctx.chain_id, id, q.before, limit).await?;
    let next_before = (runs.len() as i64 == limit)
        .then(|| runs.last().map(|r| r.id))
        .flatten();
    Ok(Json(AgentRunPage { runs, next_before }))
}
