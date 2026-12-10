//! Kiểu dữ liệu agent: đầu vào (kiểm + chuẩn hoá), dạng trả web, đọc từ DB.

use std::collections::BTreeSet;

use chrono::{DateTime, Utc};
use crewmate_apps::{AgentTemplate, Autonomy, Catalog, Level};
use crewmate_kernel::{
    ApiError, ApiResult,
    ids::{BranchId, ChainId, MemberId},
};
use crewmate_knowledge::FolderId;
use crewmate_org::{ChainCtx, DayHours, Grants, Permission, validate};
use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, PgExecutor, types::Json};
use utoipa::ToSchema;

use crate::MENU;

/// Giới hạn hạn mức lượt trả lời (ngày / tháng).
const MAX_LIMIT: i32 = 1_000_000;
const MAX_SAMPLES: usize = 10;

/// Bắt đầu ngày / tháng hiện tại theo giờ Việt Nam (timestamptz).
macro_rules! vn_day_start {
    () => {
        "(date_trunc('day', now() AT TIME ZONE 'Asia/Ho_Chi_Minh') AT TIME ZONE 'Asia/Ho_Chi_Minh')"
    };
}
macro_rules! vn_month_start {
    () => {
        "(date_trunc('month', now() AT TIME ZONE 'Asia/Ho_Chi_Minh') AT TIME ZONE 'Asia/Ho_Chi_Minh')"
    };
}

/// Nhân cách: cách agent nói chuyện. Câu mẫu chỉ để học cách viết, không phải dữ kiện.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct Persona {
    /// Agent tự xưng (vd "em").
    #[serde(default)]
    pub self_name: String,
    /// Gọi khách (vd "anh/chị").
    #[serde(default)]
    pub customer_term: String,
    /// Giọng văn, mô tả ngắn (vd "thân thiện, lễ phép, hay dùng 'dạ'").
    #[serde(default)]
    pub voice: String,
    /// Vài tin nhắn mẫu để học cách viết (tối đa 10).
    #[serde(default)]
    pub samples: Vec<String>,
}

/// Phần người phụ trách sửa được (chủ chuỗi sửa tất cả).
#[derive(Debug, Deserialize, ToSchema)]
pub struct AgentSettingsInput {
    pub display_name: String,
    pub persona: Persona,
    /// Thư mục tri thức agent được đọc.
    #[serde(default)]
    pub knowledge_folder_ids: Vec<FolderId>,
    pub autonomy: Autonomy,
    /// Lượt trả lời tối đa / ngày; trống = không giới hạn.
    pub daily_limit: Option<i32>,
    /// Lượt trả lời tối đa / tháng; trống = không giới hạn.
    pub monthly_limit: Option<i32>,
    /// Giờ hoạt động (7 ngày, giờ VN); trống = luôn hoạt động.
    pub schedule: Option<Vec<DayHours>>,
}

/// Phần chỉ chủ chuỗi sửa: phạm vi, quyền menu, người phụ trách, trần cho người phụ trách.
#[derive(Debug, Deserialize, ToSchema)]
pub struct AgentAccessInput {
    pub all_branches: bool,
    #[serde(default)]
    pub branch_ids: Vec<BranchId>,
    pub permissions: Vec<Permission>,
    /// Trống = chủ chuỗi phụ trách.
    pub supervisor_id: Option<MemberId>,
    /// Mức tự chủ cao nhất người phụ trách được chọn.
    pub autonomy_cap: Autonomy,
    /// Hạn mức / ngày cao nhất người phụ trách được đặt; trống = không trần.
    pub daily_limit_cap: Option<i32>,
    pub monthly_limit_cap: Option<i32>,
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CreateAgentInput {
    pub template_key: String,
    pub settings: AgentSettingsInput,
    pub access: AgentAccessInput,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum AgentStatus {
    /// Đang nhận việc.
    Active,
    /// Tạm dừng (mới tạo, bị dừng tay, hoặc app của mẫu bị tắt).
    Paused,
}

/// 1 công cụ của mẫu và agent có dùng được không.
#[derive(Debug, Serialize, ToSchema)]
pub struct AgentToolView {
    pub key: String,
    pub label: String,
    pub available: bool,
    /// Vì sao không dùng được (app tắt / thiếu quyền).
    pub reason: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct AgentView {
    pub id: MemberId,
    pub display_name: String,
    pub status: AgentStatus,
    pub template_key: String,
    pub template_name: String,
    /// App của mẫu đang bật (tắt → không bật được agent).
    pub app_enabled: bool,
    pub persona: Persona,
    pub knowledge_folder_ids: Vec<FolderId>,
    pub autonomy: Autonomy,
    pub daily_limit: Option<i32>,
    pub monthly_limit: Option<i32>,
    pub schedule: Option<Vec<DayHours>>,
    pub autonomy_cap: Autonomy,
    pub daily_limit_cap: Option<i32>,
    pub monthly_limit_cap: Option<i32>,
    pub all_branches: bool,
    pub branch_ids: Vec<BranchId>,
    pub permissions: Vec<Permission>,
    pub supervisor_id: Option<MemberId>,
    pub supervisor_name: Option<String>,
    pub tools: Vec<AgentToolView>,
    /// Nguồn việc đang phụ trách (chưa có kênh: rỗng, chỉ Chạy thử).
    pub sources: Vec<String>,
    /// Tôi quản lý được agent này (chủ chuỗi / người phụ trách có quyền `sửa`).
    pub can_manage: bool,
    /// Lượt trả lời thật hôm nay / tháng này (giờ VN), để so hạn mức.
    pub replies_today: i64,
    pub replies_this_month: i64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(sqlx::FromRow)]
pub(crate) struct AgentRow {
    pub member_id: MemberId,
    pub display_name: String,
    pub status: String,
    pub supervisor_id: Option<MemberId>,
    pub supervisor_name: Option<String>,
    pub template_key: String,
    pub persona: Json<Persona>,
    pub autonomy: String,
    pub daily_limit: Option<i32>,
    pub monthly_limit: Option<i32>,
    pub autonomy_cap: String,
    pub daily_limit_cap: Option<i32>,
    pub monthly_limit_cap: Option<i32>,
    pub schedule: Option<Json<Vec<DayHours>>>,
    pub folder_ids: Vec<FolderId>,
    pub sources: Vec<String>,
    pub replies_today: i64,
    pub replies_this_month: i64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl AgentRow {
    pub fn autonomy(&self) -> Autonomy {
        Autonomy::parse(&self.autonomy).unwrap_or(Autonomy::Off)
    }

    pub fn autonomy_cap(&self) -> Autonomy {
        Autonomy::parse(&self.autonomy_cap).unwrap_or(Autonomy::Off)
    }

    pub fn active(&self) -> bool {
        self.status == "active"
    }
}

/// Agent (chưa xoá) của chuỗi; `agent = None` → mọi agent.
pub(crate) async fn load_rows<'e>(
    db: impl PgExecutor<'e>,
    chain_id: ChainId,
    agent: Option<MemberId>,
) -> sqlx::Result<Vec<AgentRow>> {
    sqlx::query_as(concat!(
        "SELECT m.id AS member_id, m.display_name, m.status, m.supervisor_id, s.display_name AS supervisor_name,
             a.template_key, a.persona, a.autonomy, a.daily_limit, a.monthly_limit, a.autonomy_cap,
             a.daily_limit_cap, a.monthly_limit_cap, a.schedule, a.created_at, a.updated_at,
             ARRAY(SELECT k.folder_id FROM agent_knowledge k
                   WHERE k.chain_id = a.chain_id AND k.agent_member_id = a.member_id ORDER BY k.folder_id) AS folder_ids,
             ARRAY(SELECT src.source_key FROM agent_sources src
                   WHERE src.chain_id = a.chain_id AND src.agent_member_id = a.member_id ORDER BY src.source_key) AS sources,
             (SELECT count(*) FROM agent_runs r WHERE r.agent_member_id = a.member_id AND NOT r.is_test
                  AND r.outcome IN ('sent', 'draft') AND r.created_at >= ",
        vn_day_start!(),
        ") AS replies_today,
             (SELECT count(*) FROM agent_runs r WHERE r.agent_member_id = a.member_id AND NOT r.is_test
                  AND r.outcome IN ('sent', 'draft') AND r.created_at >= ",
        vn_month_start!(),
        ") AS replies_this_month
         FROM agents a
         JOIN members m ON m.chain_id = a.chain_id AND m.id = a.member_id
         LEFT JOIN members s ON s.chain_id = m.chain_id AND s.id = m.supervisor_id
         WHERE a.chain_id = $1 AND m.status <> 'removed' AND ($2::uuid IS NULL OR a.member_id = $2)
         ORDER BY m.created_at"
    ))
    .bind(chain_id)
    .bind(agent)
    .fetch_all(db)
    .await
}

/// 1 agent của chuỗi; không có / đã xoá / chuỗi khác → 404.
pub(crate) async fn load_row<'e>(
    db: impl PgExecutor<'e>,
    chain_id: ChainId,
    agent: MemberId,
) -> ApiResult<AgentRow> {
    load_rows(db, chain_id, Some(agent))
        .await?
        .into_iter()
        .next()
        .ok_or_else(ApiError::not_found)
}

/// Tôi quản lý được agent: chủ chuỗi, hoặc người phụ trách có quyền menu Agent `sửa`.
pub(crate) fn can_manage(ctx: &ChainCtx, row: &AgentRow) -> bool {
    ctx.is_owner || (ctx.can(MENU, Level::Edit) && row.supervisor_id == Some(ctx.member_id))
}

pub(crate) fn require_manage(ctx: &ChainCtx, row: &AgentRow) -> ApiResult<()> {
    if can_manage(ctx, row) {
        Ok(())
    } else {
        Err(ApiError::new(
            axum::http::StatusCode::FORBIDDEN,
            "not_supervisor",
            "Chỉ chủ doanh nghiệp hoặc người phụ trách agent này làm được việc này.",
        ))
    }
}

/// Công cụ của mẫu + agent dùng được không: app đang bật ∩ quyền menu của agent.
pub(crate) fn tool_views(
    catalog: &Catalog,
    template: Option<&AgentTemplate>,
    grants: Option<&Grants>,
) -> Vec<AgentToolView> {
    let Some(template) = template else {
        return Vec::new();
    };
    template
        .tools
        .iter()
        .filter_map(|key| catalog.tool(key))
        .map(|tool| {
            let reason = tool_blocker(catalog, tool, grants);
            AgentToolView {
                key: tool.key().to_owned(),
                label: tool.label().to_owned(),
                available: reason.is_none(),
                reason,
            }
        })
        .collect()
}

/// Vì sao agent không dùng được công cụ (`None` = dùng được).
pub(crate) fn tool_blocker(
    catalog: &Catalog,
    tool: &dyn crewmate_apps::AgentTool,
    grants: Option<&Grants>,
) -> Option<String> {
    let Some(g) = grants else {
        return Some("Agent đã bị xoá.".into());
    };
    if !g.app_enabled(tool.app_id()) {
        let name = catalog.manifest(tool.app_id()).map_or("?", |m| m.name);
        return Some(format!("App {name} đang tắt."));
    }
    if let Some(menu) = tool.menu()
        && !g.can(menu, tool.level())
    {
        let label = catalog.menu(menu).map_or(menu, |(_, m)| m.label);
        let level = match tool.level() {
            Level::View => "xem",
            Level::Edit => "sửa",
        };
        return Some(format!("Cần quyền {level} menu {label}."));
    }
    None
}

pub(crate) fn view(
    catalog: &Catalog,
    ctx: &ChainCtx,
    row: AgentRow,
    grants: Option<&Grants>,
) -> AgentView {
    let template = catalog.template(&row.template_key);
    let permissions = grants
        .map(|g| {
            catalog
                .menus()
                .filter(|(_, m)| !m.owner_only)
                .filter_map(|(_, m)| {
                    g.permissions()
                        .find(|(k, _)| *k == m.key)
                        .map(|(_, level)| Permission {
                            menu: m.key.to_owned(),
                            level,
                        })
                })
                .collect()
        })
        .unwrap_or_default();
    AgentView {
        can_manage: can_manage(ctx, &row),
        status: if row.active() {
            AgentStatus::Active
        } else {
            AgentStatus::Paused
        },
        template_name: template.map_or_else(|| row.template_key.clone(), |t| t.name.to_owned()),
        app_enabled: template.is_some_and(|t| ctx.app_enabled(t.app_id)),
        tools: tool_views(catalog, template, grants),
        autonomy: row.autonomy(),
        autonomy_cap: row.autonomy_cap(),
        all_branches: grants.is_some_and(|g| g.all_branches),
        branch_ids: grants
            .filter(|g| !g.all_branches)
            .map(|g| g.branch_ids.clone())
            .unwrap_or_default(),
        permissions,
        id: row.member_id,
        display_name: row.display_name,
        template_key: row.template_key,
        persona: row.persona.0,
        knowledge_folder_ids: row.folder_ids,
        daily_limit: row.daily_limit,
        monthly_limit: row.monthly_limit,
        schedule: row.schedule.map(|s| s.0),
        daily_limit_cap: row.daily_limit_cap,
        monthly_limit_cap: row.monthly_limit_cap,
        supervisor_id: row.supervisor_id,
        supervisor_name: row.supervisor_name,
        sources: row.sources,
        replies_today: row.replies_today,
        replies_this_month: row.replies_this_month,
        created_at: row.created_at,
        updated_at: row.updated_at,
    }
}

// ---------- Kiểm đầu vào ----------

/// Chữ nhiều dòng: bỏ khoảng trắng 2 đầu, giới hạn độ dài, chỉ cho xuống dòng / tab.
fn multiline(value: &str, label: &str, max: usize) -> ApiResult<String> {
    let v = value.trim().replace("\r\n", "\n");
    if v.chars().count() > max {
        return Err(invalid(format!("{label} tối đa {max} ký tự.")));
    }
    if v.chars().any(|c| c.is_control() && c != '\n' && c != '\t') {
        return Err(invalid(format!("{label} có ký tự không hợp lệ.")));
    }
    Ok(v)
}

fn invalid(message: String) -> ApiError {
    ApiError::bad_request("invalid_input", message)
}

fn limit(value: Option<i32>, label: &str) -> ApiResult<Option<i32>> {
    match value {
        Some(v) if !(1..=MAX_LIMIT).contains(&v) => Err(invalid(format!(
            "{label} phải từ 1 tới {MAX_LIMIT} (bỏ trống = không giới hạn)."
        ))),
        v => Ok(v),
    }
}

/// Phần cài đặt đã kiểm.
pub(crate) struct Settings {
    pub display_name: String,
    pub persona: Persona,
    pub folders: Vec<FolderId>,
    pub autonomy: Autonomy,
    pub daily_limit: Option<i32>,
    pub monthly_limit: Option<i32>,
    pub schedule: Option<Vec<DayHours>>,
}

impl Settings {
    /// Kiểm + chuẩn hoá; thư mục tri thức phải thuộc chuỗi.
    pub async fn validate(
        conn: &mut PgConnection,
        chain_id: ChainId,
        input: AgentSettingsInput,
    ) -> ApiResult<Self> {
        let p = input.persona;
        if p.samples.len() > MAX_SAMPLES {
            return Err(invalid(format!("Tối đa {MAX_SAMPLES} câu mẫu.")));
        }
        let samples = p
            .samples
            .iter()
            .map(|s| multiline(s, "Câu mẫu", 500))
            .filter(|s| !matches!(s, Ok(s) if s.is_empty()))
            .collect::<ApiResult<Vec<_>>>()?;
        let persona = Persona {
            self_name: validate::text(&p.self_name, "Cách tự xưng", 30, false)?,
            customer_term: validate::text(&p.customer_term, "Cách gọi khách", 30, false)?,
            voice: multiline(&p.voice, "Giọng văn", 500)?,
            samples,
        };
        let folders: Vec<FolderId> = input
            .knowledge_folder_ids
            .into_iter()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let found: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM knowledge_folders WHERE chain_id = $1 AND id = ANY($2)",
        )
        .bind(chain_id)
        .bind(&folders)
        .fetch_one(&mut *conn)
        .await?;
        if found != folders.len() as i64 {
            return Err(ApiError::bad_request(
                "invalid_folder",
                "Thư mục tri thức không hợp lệ.",
            ));
        }
        Ok(Self {
            display_name: validate::text(&input.display_name, "Tên agent", 100, true)?,
            persona,
            folders,
            autonomy: input.autonomy,
            daily_limit: limit(input.daily_limit, "Hạn mức ngày")?,
            monthly_limit: limit(input.monthly_limit, "Hạn mức tháng")?,
            schedule: input.schedule.map(validate::opening_hours).transpose()?,
        })
    }

    /// Người phụ trách (không phải chủ) không vượt trần chủ chuỗi đặt.
    pub fn check_caps(&self, row: &AgentRow) -> ApiResult<()> {
        let over = |value: Option<i32>, cap: Option<i32>| match cap {
            None => false,
            Some(c) => value.is_none_or(|v| v > c),
        };
        if self.autonomy > row.autonomy_cap()
            || over(self.daily_limit, row.daily_limit_cap)
            || over(self.monthly_limit, row.monthly_limit_cap)
        {
            return Err(ApiError::new(
                axum::http::StatusCode::FORBIDDEN,
                "over_cap",
                "Vượt mức chủ doanh nghiệp cho phép (tự chủ / hạn mức).",
            ));
        }
        Ok(())
    }

    /// Ghi phần cài đặt (gọi trong transaction).
    pub async fn write(
        &self,
        conn: &mut PgConnection,
        chain_id: ChainId,
        agent: MemberId,
    ) -> sqlx::Result<()> {
        sqlx::query(
            "UPDATE members SET display_name = $3, updated_at = now() WHERE chain_id = $1 AND id = $2",
        )
        .bind(chain_id)
        .bind(agent)
        .bind(&self.display_name)
        .execute(&mut *conn)
        .await?;
        sqlx::query(
            "UPDATE agents SET persona = $3, autonomy = $4, daily_limit = $5, monthly_limit = $6,
                 schedule = $7, updated_at = now()
             WHERE chain_id = $1 AND member_id = $2",
        )
        .bind(chain_id)
        .bind(agent)
        .bind(Json(&self.persona))
        .bind(self.autonomy.as_str())
        .bind(self.daily_limit)
        .bind(self.monthly_limit)
        .bind(self.schedule.as_ref().map(Json))
        .execute(&mut *conn)
        .await?;
        sqlx::query("DELETE FROM agent_knowledge WHERE chain_id = $1 AND agent_member_id = $2")
            .bind(chain_id)
            .bind(agent)
            .execute(&mut *conn)
            .await?;
        sqlx::query(
            "INSERT INTO agent_knowledge (chain_id, agent_member_id, folder_id)
             SELECT $1, $2, unnest($3::uuid[])",
        )
        .bind(chain_id)
        .bind(agent)
        .bind(&self.folders)
        .execute(&mut *conn)
        .await?;
        Ok(())
    }
}

/// Phần quyền đã kiểm (trừ phạm vi + quyền menu, kiểm bằng `org::Scope`).
pub(crate) struct Caps {
    pub supervisor: Option<MemberId>,
    pub autonomy_cap: Autonomy,
    pub daily_limit_cap: Option<i32>,
    pub monthly_limit_cap: Option<i32>,
}

impl Caps {
    /// Người phụ trách phải là người (không phải agent) đang hoạt động của chuỗi.
    pub async fn validate(
        conn: &mut PgConnection,
        chain_id: ChainId,
        input: &AgentAccessInput,
    ) -> ApiResult<Self> {
        if let Some(s) = input.supervisor_id {
            let ok: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM members WHERE chain_id = $1 AND id = $2
                     AND kind = 'human' AND status = 'active')",
            )
            .bind(chain_id)
            .bind(s)
            .fetch_one(&mut *conn)
            .await?;
            if !ok {
                return Err(ApiError::bad_request(
                    "invalid_supervisor",
                    "Người phụ trách phải là nhân viên đang hoạt động của doanh nghiệp.",
                ));
            }
        }
        Ok(Self {
            supervisor: input.supervisor_id,
            autonomy_cap: input.autonomy_cap,
            daily_limit_cap: limit(input.daily_limit_cap, "Trần hạn mức ngày")?,
            monthly_limit_cap: limit(input.monthly_limit_cap, "Trần hạn mức tháng")?,
        })
    }

    pub async fn write(
        &self,
        conn: &mut PgConnection,
        chain_id: ChainId,
        agent: MemberId,
        owner: MemberId,
    ) -> sqlx::Result<()> {
        sqlx::query(
            "UPDATE members SET supervisor_id = $3, updated_at = now() WHERE chain_id = $1 AND id = $2",
        )
        .bind(chain_id)
        .bind(agent)
        .bind(self.supervisor.unwrap_or(owner))
        .execute(&mut *conn)
        .await?;
        sqlx::query(
            "UPDATE agents SET autonomy_cap = $3, daily_limit_cap = $4, monthly_limit_cap = $5, updated_at = now()
             WHERE chain_id = $1 AND member_id = $2",
        )
        .bind(chain_id)
        .bind(agent)
        .bind(self.autonomy_cap.as_str())
        .bind(self.daily_limit_cap)
        .bind(self.monthly_limit_cap)
        .execute(&mut *conn)
        .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multiline_keeps_newlines_rejects_controls() {
        assert_eq!(multiline("  a\r\nb  ", "x", 10).unwrap(), "a\nb");
        assert!(multiline("a\u{0}b", "x", 10).is_err());
        assert!(multiline(&"x".repeat(11), "x", 10).is_err());
    }

    #[test]
    fn limits() {
        assert_eq!(limit(None, "x").unwrap(), None);
        assert_eq!(limit(Some(5), "x").unwrap(), Some(5));
        assert!(limit(Some(0), "x").is_err());
        assert!(limit(Some(MAX_LIMIT + 1), "x").is_err());
    }
}
