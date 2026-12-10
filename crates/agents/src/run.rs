//! Vòng chạy agent (bản đầu). Đặc tả: `docs/09-core.md` mục 9 "Vòng chạy", "Chạy thử".
//!
//! 1. Lượt thật: kiểm agent đang bật, chuỗi không khoá, app của mẫu bật, tự chủ ≠ tắt, trong giờ hoạt động,
//!    còn hạn mức ngày / tháng. Không đạt → `skipped` (việc ở lại cho người).
//! 2. Lấy LLM qua `Ai::acquire`; không có → `handoff`, không gọi LLM.
//! 3. Prompt = nền chung + việc của mẫu + nhân cách + ≤ 5 đoạn tri thức + lịch sử hội thoại.
//! 4. LLM gọi công cụ (chỉ công cụ dùng được: mẫu ∩ app bật ∩ quyền), tối đa 6 lượt gọi LLM.
//! 5. Câu cuối bỏ markdown → `sent` (tự chủ) hoặc `draft` (chờ duyệt). LLM lỗi → `failed`.
//! 6. Mỗi lượt ghi `agent_runs` (cả Chạy thử). Chạy thử: công cụ chạy trong transaction bị huỷ cuối lượt.

use std::time::Instant;

use chrono::{DateTime, Datelike, FixedOffset, Timelike, Utc};
use crewmate_ai::{Ai, ChatRequest, Message, ToolCall, ToolSpec, UsageScope};
use crewmate_apps::{Autonomy, Level, ToolCtx, ToolOutput};
use crewmate_audit::{self as audit, Actor, Event};
use crewmate_kernel::{
    ApiError, ApiResult, define_id,
    ids::{ChainId, MemberId},
};
use crewmate_knowledge::DocId;
use crewmate_org::{DayHours, member_grants};
use crewmate_threads::{SystemThread, ThreadKind, ThreadPriority};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{PgExecutor, Postgres, Transaction, types::Json};
use utoipa::ToSchema;

use crate::{
    Agents, HANDOFF_TOOL,
    model::{self, AgentRow},
    prompt::{self, PromptParts},
};

define_id!(
    /// 1 lượt chạy agent.
    RunId
);

/// Số lượt gọi LLM tối đa mỗi lượt chạy.
pub const MAX_STEPS: usize = 6;
/// Số đoạn tri thức đưa sẵn vào prompt.
const KNOWLEDGE_HITS: i64 = 5;
const TEMPERATURE: f32 = 0.3;
/// Kết quả công cụ lưu vào nhật ký tối đa bấy nhiêu ký tự.
const MAX_LOGGED_RESULT: usize = 4_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum TurnRole {
    Customer,
    Agent,
}

/// 1 tin trong hội thoại trước đó.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct Turn {
    pub role: TurnRole,
    pub content: String,
}

/// Đầu vào 1 lượt: hội thoại trước đó + tin mới của khách.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct TestRunInput {
    #[serde(default)]
    pub history: Vec<Turn>,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    /// Đã trả lời (Chạy thử: sẽ trả lời).
    Sent,
    /// Soạn nháp chờ người duyệt.
    Draft,
    /// Chuyển người thật, không trả lời.
    Handoff,
    /// Không nhận việc (đang tắt, ngoài giờ, hết hạn mức…).
    Skipped,
    /// Lỗi (LLM / công cụ), không trả lời.
    Failed,
}

impl Outcome {
    fn as_str(self) -> &'static str {
        match self {
            Self::Sent => "sent",
            Self::Draft => "draft",
            Self::Handoff => "handoff",
            Self::Skipped => "skipped",
            Self::Failed => "failed",
        }
    }

    fn parse(s: &str) -> Self {
        match s {
            "sent" => Self::Sent,
            "draft" => Self::Draft,
            "handoff" => Self::Handoff,
            "skipped" => Self::Skipped,
            _ => Self::Failed,
        }
    }
}

/// Đoạn tri thức được đưa vào prompt.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct KnowledgeRef {
    pub doc_id: DocId,
    pub doc_title: String,
    pub heading: String,
}

/// 1 bước trong lượt chạy (hiện ở Chạy thử + nhật ký agent).
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RunStep {
    /// Tri thức tìm sẵn theo tin của khách.
    Knowledge { hits: Vec<KnowledgeRef> },
    /// 1 lượt gọi LLM.
    Llm {
        tokens_in: i64,
        tokens_out: i64,
        elapsed_ms: i64,
        /// Công cụ LLM muốn gọi.
        tool_calls: Vec<String>,
    },
    /// 1 lần gọi công cụ.
    Tool {
        name: String,
        arguments: Value,
        result: Value,
    },
}

#[derive(Debug, Serialize, ToSchema)]
pub struct RunView {
    pub id: RunId,
    pub is_test: bool,
    pub source_key: Option<String>,
    pub run_by_name: Option<String>,
    pub input: TestRunInput,
    pub steps: Vec<RunStep>,
    /// Câu trả lời (đã bỏ markdown). Trống khi chuyển người / bỏ qua / lỗi.
    pub reply: Option<String>,
    pub model: Option<String>,
    pub tokens_in: i64,
    pub tokens_out: i64,
    pub elapsed_ms: i64,
    pub outcome: Outcome,
    /// Vì sao chuyển người / bỏ qua / lỗi.
    pub reason: Option<String>,
    pub created_at: DateTime<Utc>,
}

/// Lượt thật (từ nguồn việc) hay Chạy thử.
#[derive(Debug, Clone)]
pub enum Mode {
    Live { source_key: String },
    Test { by: MemberId },
}

impl Mode {
    fn is_test(&self) -> bool {
        matches!(self, Self::Test { .. })
    }
}

/// Kết quả đang dựng của 1 lượt.
struct Record {
    steps: Vec<RunStep>,
    reply: Option<String>,
    model: Option<String>,
    tokens_in: i64,
    tokens_out: i64,
    outcome: Outcome,
    reason: Option<String>,
}

impl Record {
    fn new() -> Self {
        Self {
            steps: Vec::new(),
            reply: None,
            model: None,
            tokens_in: 0,
            tokens_out: 0,
            outcome: Outcome::Failed,
            reason: None,
        }
    }

    fn end(mut self, outcome: Outcome, reason: impl Into<String>) -> Self {
        self.outcome = outcome;
        self.reason = Some(reason.into());
        self
    }
}

/// Chạy 1 lượt cho agent của chuỗi. Agent không có / đã xoá → 404.
pub async fn run(
    agents: &Agents,
    ai: &Ai,
    chain_id: ChainId,
    agent_id: MemberId,
    input: TestRunInput,
    mode: Mode,
) -> ApiResult<RunView> {
    let started = Instant::now();
    let db = agents.db();
    let row = model::load_row(db, chain_id, agent_id).await?;
    let record = match precheck(agents, chain_id, &row, &mode).await? {
        Some(reason) => Record::new().end(Outcome::Skipped, reason),
        None => execute(agents, ai, chain_id, &row, &input, &mode).await?,
    };
    let elapsed_ms = started.elapsed().as_millis().min(i32::MAX as u128) as i64;
    let id = save(db, chain_id, agent_id, &input, &mode, &record, elapsed_ms).await?;
    if !mode.is_test() {
        match record.outcome {
            Outcome::Sent | Outcome::Draft => notify_limit(agents, chain_id, &row).await?,
            Outcome::Handoff => {
                handoff_task(
                    agents,
                    chain_id,
                    &row,
                    &input,
                    &mode,
                    id,
                    record.reason.as_deref(),
                )
                .await?
            }
            _ => {}
        }
    }
    Ok(RunView {
        id,
        is_test: mode.is_test(),
        source_key: match &mode {
            Mode::Live { source_key } => Some(source_key.clone()),
            Mode::Test { .. } => None,
        },
        run_by_name: None,
        input,
        steps: record.steps,
        reply: record.reply,
        model: record.model,
        tokens_in: record.tokens_in,
        tokens_out: record.tokens_out,
        elapsed_ms,
        outcome: record.outcome,
        reason: record.reason,
        created_at: Utc::now(),
    })
}

/// Lượt thật: agent có nhận việc không. `Some(lý do)` = bỏ qua. Chạy thử luôn chạy.
async fn precheck(
    agents: &Agents,
    chain_id: ChainId,
    row: &AgentRow,
    mode: &Mode,
) -> ApiResult<Option<String>> {
    if mode.is_test() {
        return Ok(None);
    }
    let chain_locked: bool =
        sqlx::query_scalar("SELECT status = 'locked' FROM chains WHERE id = $1")
            .bind(chain_id)
            .fetch_one(agents.db())
            .await?;
    if chain_locked {
        return Ok(Some("Doanh nghiệp đang bị khoá.".into()));
    }
    if !row.active() {
        return Ok(Some("Agent đang tạm dừng.".into()));
    }
    if row.autonomy() == Autonomy::Off {
        return Ok(Some("Agent đang để tự chủ: tắt.".into()));
    }
    if let Some(schedule) = &row.schedule
        && !within_schedule(&schedule.0, Utc::now())
    {
        return Ok(Some("Ngoài giờ hoạt động của agent.".into()));
    }
    if row
        .daily_limit
        .is_some_and(|l| row.replies_today >= l as i64)
    {
        return Ok(Some("Agent đã hết hạn mức hôm nay.".into()));
    }
    if row
        .monthly_limit
        .is_some_and(|l| row.replies_this_month >= l as i64)
    {
        return Ok(Some("Agent đã hết hạn mức tháng này.".into()));
    }
    Ok(None)
}

/// Giờ hiện tại (giờ VN, không đổi giờ mùa hè) nằm trong giờ hoạt động.
pub(crate) fn within_schedule(days: &[DayHours], now: DateTime<Utc>) -> bool {
    let vn = now.with_timezone(&FixedOffset::east_opt(7 * 3600).expect("+7 hợp lệ"));
    let Some(day) = days.get(vn.weekday().num_days_from_monday() as usize) else {
        return true;
    };
    if day.closed {
        return false;
    }
    let minutes = |s: &str| {
        s.split_once(':')
            .and_then(|(h, m)| Some(h.parse::<u32>().ok()? * 60 + m.parse::<u32>().ok()?))
    };
    let now_min = vn.hour() * 60 + vn.minute();
    match (minutes(&day.open), minutes(&day.close)) {
        (Some(o), Some(c)) => o <= now_min && now_min < c,
        _ => true,
    }
}

/// Phần gọi LLM + công cụ.
async fn execute(
    agents: &Agents,
    ai: &Ai,
    chain_id: ChainId,
    row: &AgentRow,
    input: &TestRunInput,
    mode: &Mode,
) -> ApiResult<Record> {
    let mut rec = Record::new();
    let catalog = agents.catalog();
    let Some(template) = catalog.template(&row.template_key) else {
        return Ok(rec.end(Outcome::Failed, "Mẫu agent không còn trong hệ thống."));
    };
    let Some(grants) = member_grants(agents.db(), catalog, chain_id, row.member_id).await? else {
        return Err(ApiError::not_found());
    };

    // Công cụ dùng được: mẫu ∩ app bật ∩ quyền (tính lại mỗi lượt).
    let tools: Vec<&dyn crewmate_apps::AgentTool> = template
        .tools
        .iter()
        .filter_map(|k| catalog.tool(k))
        .filter(|t| model::tool_blocker(catalog, *t, Some(&grants)).is_none())
        .collect();

    let llm = match ai
        .acquire(UsageScope {
            chain_id,
            branch_id: None,
            agent: Some(row.member_id),
            is_test: mode.is_test(),
        })
        .await?
    {
        Ok(llm) => llm,
        Err(why) => return Ok(rec.end(Outcome::Handoff, why.message())),
    };
    rec.model = Some(llm.model().to_owned());

    // Tri thức: chỉ thư mục được gán, và agent phải có quyền xem Tri thức (như nhân viên).
    let knowledge =
        if !row.folder_ids.is_empty() && grants.can(crewmate_knowledge::MENU, Level::View) {
            let hits = crewmate_knowledge::search(
                agents.db(),
                chain_id,
                &input.message,
                Some(&row.folder_ids),
                KNOWLEDGE_HITS,
            )
            .await?;
            rec.steps.push(RunStep::Knowledge {
                hits: hits
                    .iter()
                    .map(|h| KnowledgeRef {
                        doc_id: h.doc_id,
                        doc_title: h.doc_title.clone(),
                        heading: h.heading.clone(),
                    })
                    .collect(),
            });
            Some(hits)
        } else {
            None
        };

    let system = prompt::system_prompt(&PromptParts {
        base: llm.base_prompt(),
        template: template.base_prompt,
        display_name: &row.display_name,
        persona: &row.persona.0,
        knowledge: knowledge.as_deref(),
        has_handoff: tools.iter().any(|t| t.key() == HANDOFF_TOOL),
    });
    let mut messages = vec![Message::System { content: system }];
    for t in &input.history {
        messages.push(match t.role {
            TurnRole::Customer => Message::User {
                content: t.content.clone(),
            },
            TurnRole::Agent => Message::Assistant {
                content: t.content.clone(),
                tool_calls: Vec::new(),
                raw: None,
            },
        });
    }
    messages.push(Message::User {
        content: input.message.clone(),
    });
    let specs: Vec<ToolSpec> = tools
        .iter()
        .map(|t| {
            let s = t.schema();
            ToolSpec {
                name: t.key().to_owned(),
                description: s.description.to_owned(),
                parameters: s.parameters,
            }
        })
        .collect();

    let tool_ctx = ToolCtx {
        chain_id,
        agent_id: row.member_id,
        branch_ids: (!grants.all_branches).then(|| grants.branch_ids.clone()),
        knowledge_folders: if grants.can(crewmate_knowledge::MENU, Level::View) {
            row.folder_ids.iter().map(|f| f.0).collect()
        } else {
            Vec::new()
        },
        is_test: mode.is_test(),
    };
    // Chạy thử: mọi thứ công cụ ghi nằm trong 1 transaction, huỷ cuối lượt.
    let mut test_tx: Option<Transaction<'_, Postgres>> = if mode.is_test() {
        Some(agents.db().begin().await?)
    } else {
        None
    };

    let mut final_text: Option<String> = None;
    'steps: for _ in 0..MAX_STEPS {
        let t0 = Instant::now();
        let res = llm
            .chat(&ChatRequest {
                messages: messages.clone(),
                tools: specs.clone(),
                temperature: TEMPERATURE,
            })
            .await;
        let res = match res {
            Ok(r) => r,
            Err(e) => {
                tracing::warn!(error = %e, agent = %row.member_id, "LLM lỗi");
                rec.outcome = Outcome::Failed;
                rec.reason = Some(format!("AI lỗi, chuyển nhân viên ({e})."));
                break 'steps;
            }
        };
        rec.tokens_in += res.usage.tokens_in;
        rec.tokens_out += res.usage.tokens_out;
        rec.steps.push(RunStep::Llm {
            tokens_in: res.usage.tokens_in,
            tokens_out: res.usage.tokens_out,
            elapsed_ms: t0.elapsed().as_millis() as i64,
            tool_calls: res.tool_calls.iter().map(|c| c.name.clone()).collect(),
        });
        if res.tool_calls.is_empty() {
            final_text = Some(res.content);
            break;
        }
        messages.push(Message::Assistant {
            content: res.content,
            tool_calls: res.tool_calls.clone(),
            raw: res.raw,
        });
        for ToolCall { name, arguments } in res.tool_calls {
            let Some(tool) = tools.iter().find(|t| t.key() == name) else {
                let result = json!({ "error": "Công cụ không có hoặc agent không được dùng." });
                push_tool(&mut rec, &mut messages, name, arguments, result);
                continue;
            };
            let output = match &mut test_tx {
                Some(tx) => tool.call(tx, &tool_ctx, arguments.clone()).await,
                None => {
                    let mut tx = agents.db().begin().await?;
                    let out = tool.call(&mut tx, &tool_ctx, arguments.clone()).await;
                    if out.is_ok() {
                        tx.commit().await?;
                    }
                    out
                }
            };
            match output {
                Ok(ToolOutput::Data(result)) => {
                    push_tool(&mut rec, &mut messages, name, arguments, result);
                }
                Ok(ToolOutput::Handoff { reason }) => {
                    let result = json!({ "handoff": reason });
                    push_tool(&mut rec, &mut messages, name, arguments, result);
                    rec.outcome = Outcome::Handoff;
                    rec.reason = Some(reason);
                    break 'steps;
                }
                Err(e) => {
                    tracing::warn!(error = ?e, tool = %name, "công cụ agent lỗi");
                    let result = json!({ "error": "lỗi hệ thống" });
                    push_tool(&mut rec, &mut messages, name.clone(), arguments, result);
                    rec.outcome = Outcome::Failed;
                    rec.reason = Some(format!("Công cụ {name} lỗi, chuyển nhân viên."));
                    break 'steps;
                }
            }
        }
    }
    if let Some(tx) = test_tx {
        tx.rollback().await?;
    }

    if rec.reason.is_some() {
        return Ok(rec);
    }
    let Some(text) = final_text else {
        return Ok(rec.end(
            Outcome::Handoff,
            format!("Agent cần quá {MAX_STEPS} bước, chuyển nhân viên."),
        ));
    };
    let reply = prompt::strip_markdown(&text);
    if reply.is_empty() {
        return Ok(rec.end(Outcome::Handoff, "Agent không soạn được câu trả lời."));
    }
    llm.count_reply().await;
    rec.reply = Some(reply);
    rec.outcome = if row.autonomy() == Autonomy::Auto {
        Outcome::Sent
    } else {
        Outcome::Draft
    };
    Ok(rec)
}

fn push_tool(
    rec: &mut Record,
    messages: &mut Vec<Message>,
    name: String,
    arguments: Value,
    result: Value,
) {
    messages.push(Message::Tool {
        name: name.clone(),
        content: result.to_string(),
    });
    let logged = if result.to_string().chars().count() > MAX_LOGGED_RESULT {
        json!({ "truncated": result.to_string().chars().take(MAX_LOGGED_RESULT).collect::<String>() })
    } else {
        result
    };
    rec.steps.push(RunStep::Tool {
        name,
        arguments,
        result: logged,
    });
}

async fn save<'e>(
    db: impl PgExecutor<'e>,
    chain_id: ChainId,
    agent_id: MemberId,
    input: &TestRunInput,
    mode: &Mode,
    rec: &Record,
    elapsed_ms: i64,
) -> sqlx::Result<RunId> {
    let id = RunId::new();
    let (source_key, run_by) = match mode {
        Mode::Live { source_key } => (Some(source_key.as_str()), None),
        Mode::Test { by } => (None, Some(*by)),
    };
    sqlx::query(
        "INSERT INTO agent_runs (id, chain_id, agent_member_id, source_key, is_test, run_by, input, steps,
             reply, model, tokens_in, tokens_out, elapsed_ms, outcome, reason)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15)",
    )
    .bind(id)
    .bind(chain_id)
    .bind(agent_id)
    .bind(source_key)
    .bind(mode.is_test())
    .bind(run_by)
    .bind(Json(input))
    .bind(Json(&rec.steps))
    .bind(&rec.reply)
    .bind(&rec.model)
    .bind(rec.tokens_in)
    .bind(rec.tokens_out)
    .bind(elapsed_ms as i32)
    .bind(rec.outcome.as_str())
    .bind(&rec.reason)
    .execute(db)
    .await?;
    Ok(id)
}

/// Lượt vừa rồi chạm hạn mức ngày / tháng → ghi nhật ký `agent.limit_reached` (báo người phụ trách
/// qua Hộp thư nội bộ khi có). Các lượt sau bị bỏ qua, việc ở lại cho người.
async fn notify_limit(agents: &Agents, chain_id: ChainId, row: &AgentRow) -> ApiResult<()> {
    let db = agents.db();
    let hit = |limit: Option<i32>, used: i64| limit.is_some_and(|l| used + 1 == l as i64);
    let period = if hit(row.daily_limit, row.replies_today) {
        Some(("day", row.daily_limit))
    } else if hit(row.monthly_limit, row.replies_this_month) {
        Some(("month", row.monthly_limit))
    } else {
        None
    };
    if let Some((period, limit)) = period {
        audit::record(
            db,
            Event::new(Actor::System, "agent.limit_reached")
                .chain(chain_id)
                .target("member", row.member_id.0)
                .changes(json!({
                    "display_name": row.display_name,
                    "period": period,
                    "limit": limit,
                    "supervisor_id": row.supervisor_id,
                })),
        )
        .await?;
        let label = if period == "day" {
            "hôm nay"
        } else {
            "tháng này"
        };
        let mut tx = db.begin().await?;
        let created = crewmate_threads::post(
            &mut tx,
            chain_id,
            SystemThread {
                kind: ThreadKind::Alert,
                subject: format!("Agent {} đã hết hạn mức {label}", row.display_name),
                body: format!(
                    "Agent {} đã trả lời đủ {} lượt {label}. Từ giờ agent không nhận việc mới; \
                     việc mới chờ người xử lý. Muốn agent làm tiếp thì tăng hạn mức trong trang agent.",
                    row.display_name,
                    limit.unwrap_or_default(),
                ),
                priority: ThreadPriority::High,
                author: None,
                assignee: row.supervisor_id,
                reference: Some(("agent", row.member_id.to_string())),
            },
        )
        .await?;
        tx.commit().await?;
        agents.threads().announce(chain_id, &created);
    }
    Ok(())
}

/// Lượt thật agent chuyển người → *Việc được giao* cho người phụ trách (không có → chủ doanh nghiệp),
/// kèm lý do + tin khách + liên kết tới lượt chạy.
async fn handoff_task(
    agents: &Agents,
    chain_id: ChainId,
    row: &AgentRow,
    input: &TestRunInput,
    mode: &Mode,
    run_id: RunId,
    reason: Option<&str>,
) -> ApiResult<()> {
    let reason = reason.unwrap_or("Agent cần người xử lý.");
    let source = match mode {
        Mode::Live { source_key } => source_key.as_str(),
        Mode::Test { .. } => return Ok(()),
    };
    let mut tx = agents.db().begin().await?;
    let created = crewmate_threads::post(
        &mut tx,
        chain_id,
        SystemThread {
            kind: ThreadKind::Task,
            subject: format!("{}: {}", row.display_name, reason),
            body: format!(
                "Em chuyển việc này cho anh/chị.\nLý do: {reason}\nNguồn: {source}\nTin khách: {}",
                input.message
            ),
            priority: ThreadPriority::Normal,
            author: Some(row.member_id),
            assignee: row.supervisor_id,
            reference: Some(("agent_run", run_id.to_string())),
        },
    )
    .await?;
    tx.commit().await?;
    agents.threads().announce(chain_id, &created);
    Ok(())
}

#[derive(sqlx::FromRow)]
pub(crate) struct RunRow {
    id: RunId,
    is_test: bool,
    source_key: Option<String>,
    run_by_name: Option<String>,
    input: Json<TestRunInput>,
    steps: Json<Vec<RunStep>>,
    reply: Option<String>,
    model: Option<String>,
    tokens_in: i64,
    tokens_out: i64,
    elapsed_ms: i32,
    outcome: String,
    reason: Option<String>,
    created_at: DateTime<Utc>,
}

impl From<RunRow> for RunView {
    fn from(r: RunRow) -> Self {
        Self {
            id: r.id,
            is_test: r.is_test,
            source_key: r.source_key,
            run_by_name: r.run_by_name,
            input: r.input.0,
            steps: r.steps.0,
            reply: r.reply,
            model: r.model,
            tokens_in: r.tokens_in,
            tokens_out: r.tokens_out,
            elapsed_ms: r.elapsed_ms as i64,
            outcome: Outcome::parse(&r.outcome),
            reason: r.reason,
            created_at: r.created_at,
        }
    }
}

/// Nhật ký lượt chạy của agent, mới nhất trước (phân trang theo id).
pub(crate) async fn list<'e>(
    db: impl PgExecutor<'e>,
    chain_id: ChainId,
    agent_id: MemberId,
    before: Option<RunId>,
    limit: i64,
) -> sqlx::Result<Vec<RunView>> {
    let rows: Vec<RunRow> = sqlx::query_as(
        "SELECT r.id, r.is_test, r.source_key, m.display_name AS run_by_name, r.input, r.steps, r.reply,
             r.model, r.tokens_in, r.tokens_out, r.elapsed_ms, r.outcome, r.reason, r.created_at
         FROM agent_runs r
         LEFT JOIN members m ON m.chain_id = r.chain_id AND m.id = r.run_by
         WHERE r.chain_id = $1 AND r.agent_member_id = $2 AND ($3::uuid IS NULL OR r.id < $3)
         ORDER BY r.id DESC
         LIMIT $4",
    )
    .bind(chain_id)
    .bind(agent_id)
    .bind(before)
    .bind(limit)
    .fetch_all(db)
    .await?;
    Ok(rows.into_iter().map(RunView::from).collect())
}

/// Lượt thật thử qua code (chưa có kênh): dùng trong test, sau này nguồn việc gọi.
pub async fn run_live(
    agents: &Agents,
    ai: &Ai,
    chain_id: ChainId,
    agent_id: MemberId,
    source_key: &str,
    input: TestRunInput,
) -> ApiResult<RunView> {
    run(
        agents,
        ai,
        chain_id,
        agent_id,
        input,
        Mode::Live {
            source_key: source_key.to_owned(),
        },
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn day(open: &str, close: &str, closed: bool) -> DayHours {
        DayHours {
            closed,
            open: open.into(),
            close: close.into(),
        }
    }

    #[test]
    fn schedule_uses_vietnam_time() {
        let mut week = vec![day("08:00", "17:00", false); 7];
        week[6] = day("00:00", "00:00", true); // Chủ nhật nghỉ
        // Thứ Hai 7/12/2026 lúc 02:00 UTC = 09:00 giờ VN → trong giờ.
        let mon_9h = Utc.with_ymd_and_hms(2026, 12, 7, 2, 0, 0).unwrap();
        assert!(within_schedule(&week, mon_9h));
        // 10:30 UTC = 17:30 VN → ngoài giờ.
        assert!(!within_schedule(
            &week,
            Utc.with_ymd_and_hms(2026, 12, 7, 10, 30, 0).unwrap()
        ));
        // Thứ Bảy 23:30 UTC = Chủ nhật 06:30 VN → nghỉ.
        assert!(!within_schedule(
            &week,
            Utc.with_ymd_and_hms(2026, 12, 12, 23, 30, 0).unwrap()
        ));
    }
}
