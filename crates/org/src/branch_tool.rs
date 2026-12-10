//! Công cụ agent `branch_info`: địa chỉ, số điện thoại, giờ mở cửa của các chi nhánh trong phạm vi agent.
//! Đọc thẳng bảng `branches` (không qua tri thức) để luôn đúng với dữ liệu chủ doanh nghiệp vừa sửa.
//! "Đang mở cửa" do code tính theo giờ Việt Nam, LLM chỉ đọc lại.

use chrono::{Datelike, FixedOffset, NaiveTime, Timelike, Utc};
use crewmate_apps::{AgentTool, BoxFuture, ToolCtx, ToolOutput, ToolSchema};
use crewmate_kernel::ApiResult;
use serde_json::{Value, json};
use sqlx::{PgConnection, types::Json as DbJson};
use uuid::Uuid;

use crate::{core_apps, validate::DayHours};

pub const KEY: &str = "branch_info";
/// Số chi nhánh tối đa trả về mỗi lần (chuỗi lớn thì agent lọc bằng `query`).
const LIMIT: i64 = 20;
const DAYS: [&str; 7] = [
    "Thứ Hai",
    "Thứ Ba",
    "Thứ Tư",
    "Thứ Năm",
    "Thứ Sáu",
    "Thứ Bảy",
    "Chủ nhật",
];

pub struct BranchInfoTool;

#[derive(sqlx::FromRow)]
struct Row {
    name: String,
    address: String,
    phone: Option<String>,
    opening_hours: DbJson<Vec<DayHours>>,
}

impl AgentTool for BranchInfoTool {
    fn key(&self) -> &'static str {
        KEY
    }

    fn label(&self) -> &'static str {
        "Xem thông tin chi nhánh"
    }

    fn app_id(&self) -> &'static str {
        core_apps::BRANCHES
    }

    fn menu(&self) -> Option<&'static str> {
        Some(core_apps::BRANCHES_MENU)
    }

    fn writes(&self) -> bool {
        false
    }

    fn schema(&self) -> ToolSchema {
        ToolSchema {
            description: "Xem địa chỉ, số điện thoại, giờ mở cửa từng ngày và hiện có đang mở cửa không của các chi \
                nhánh đang hoạt động. Dùng khi khách hỏi địa chỉ, giờ mở cửa, chi nhánh gần nhất.",
            parameters: json!({
                "type": "object",
                "properties": {
                    "query": {
                        "type": "string",
                        "description": "Lọc theo tên hoặc địa chỉ chi nhánh (vd quận, đường). Bỏ trống = tất cả."
                    }
                }
            }),
        }
    }

    fn call<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        ctx: &'a ToolCtx,
        args: Value,
    ) -> BoxFuture<'a, ApiResult<ToolOutput>> {
        Box::pin(async move {
            let query = args["query"].as_str().unwrap_or_default().trim();
            if query.chars().count() > 100 {
                return Ok(ToolOutput::Data(
                    json!({ "error": "query tối đa 100 ký tự" }),
                ));
            }
            let ids: Option<Vec<Uuid>> = ctx
                .branch_ids
                .as_ref()
                .map(|b| b.iter().map(|id| id.0).collect());
            let rows: Vec<Row> = sqlx::query_as(
                "SELECT name, address, phone, opening_hours FROM branches
                 WHERE chain_id = $1 AND status = 'open'
                   AND ($2::uuid[] IS NULL OR id = ANY($2))
                   AND ($3 = '' OR strpos(lower(name || ' ' || address), lower($3)) > 0)
                 ORDER BY created_at LIMIT $4",
            )
            .bind(ctx.chain_id)
            .bind(ids)
            .bind(query)
            .bind(LIMIT)
            .fetch_all(conn)
            .await?;

            let now = Utc::now().with_timezone(&vn());
            let today = now.weekday().num_days_from_monday() as usize;
            let time = NaiveTime::from_hms_opt(now.hour(), now.minute(), 0).unwrap_or_default();
            let branches: Vec<Value> = rows
                .into_iter()
                .map(|r| {
                    let hours = &r.opening_hours.0;
                    json!({
                        "name": r.name,
                        "address": if r.address.is_empty() { None } else { Some(r.address) },
                        "phone": r.phone,
                        "opening_hours": hours.iter().zip(DAYS).map(|(d, day)| {
                            format!("{day}: {}", if d.closed { "nghỉ".to_string() } else { format!("{}–{}", d.open, d.close) })
                        }).collect::<Vec<_>>(),
                        "open_now": hours.get(today).is_some_and(|d| is_open(d, time)),
                    })
                })
                .collect();
            let mut out = json!({
                "now": format!("{} {}", DAYS[today], now.format("%H:%M %d/%m/%Y")),
                "branches": branches,
            });
            if out["branches"].as_array().is_some_and(Vec::is_empty) {
                out["note"] = json!(if query.is_empty() {
                    "Không có chi nhánh nào đang hoạt động trong phạm vi của agent."
                } else {
                    "Không có chi nhánh nào khớp. Thử bỏ trống query để xem tất cả."
                });
            }
            Ok(ToolOutput::Data(out))
        })
    }
}

/// Giờ Việt Nam (UTC+7, không đổi giờ mùa hè).
fn vn() -> FixedOffset {
    FixedOffset::east_opt(7 * 3600).expect("UTC+7 hợp lệ")
}

/// Đang trong giờ mở cửa của ngày `d`. `close = 24:00` = tới nửa đêm.
fn is_open(d: &DayHours, now: NaiveTime) -> bool {
    if d.closed {
        return false;
    }
    let parse = |s: &str| NaiveTime::parse_from_str(s, "%H:%M").ok();
    match (parse(&d.open), d.close.as_str()) {
        (Some(open), "24:00") => now >= open,
        (Some(open), close) => parse(close).is_some_and(|close| now >= open && now < close),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(closed: bool, open: &str, close: &str) -> DayHours {
        DayHours {
            closed,
            open: open.into(),
            close: close.into(),
        }
    }

    fn t(h: u32, m: u32) -> NaiveTime {
        NaiveTime::from_hms_opt(h, m, 0).unwrap()
    }

    #[test]
    fn open_now_follows_hours() {
        let d = day(false, "08:00", "21:00");
        assert!(!is_open(&d, t(7, 59)));
        assert!(is_open(&d, t(8, 0)));
        assert!(is_open(&d, t(20, 59)));
        assert!(!is_open(&d, t(21, 0)));
        assert!(is_open(&day(false, "18:00", "24:00"), t(23, 59)));
        assert!(!is_open(&day(true, "08:00", "21:00"), t(10, 0)));
    }
}
