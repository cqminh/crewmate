//! Công cụ agent `knowledge_search`: tìm trong các thư mục tri thức được gán cho agent.

use crewmate_apps::{AgentTool, BoxFuture, ToolCtx, ToolOutput, ToolSchema};
use crewmate_kernel::ApiResult;
use serde_json::{Value, json};
use sqlx::PgConnection;

use crate::{APP_ID, FolderId, MENU, search};

pub const KEY: &str = "knowledge_search";
/// Số đoạn tối đa mỗi lần agent tìm.
const LIMIT: i64 = 5;

pub struct SearchTool;

impl AgentTool for SearchTool {
    fn key(&self) -> &'static str {
        KEY
    }

    fn label(&self) -> &'static str {
        "Tìm trong tri thức"
    }

    fn app_id(&self) -> &'static str {
        APP_ID
    }

    fn menu(&self) -> Option<&'static str> {
        Some(MENU)
    }

    fn writes(&self) -> bool {
        false
    }

    fn schema(&self) -> ToolSchema {
        ToolSchema {
            description: "Tìm thông tin của doanh nghiệp (chính sách, câu hỏi thường gặp, giờ mở cửa, địa chỉ…) \
                trong tri thức được giao. Dùng khi đoạn tri thức có sẵn chưa đủ để trả lời.",
            parameters: json!({
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Từ khoá hoặc câu hỏi cần tìm" }
                },
                "required": ["query"]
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
            let len = query.chars().count();
            if !(2..=200).contains(&len) {
                return Ok(ToolOutput::Data(
                    json!({ "error": "query cần 2–200 ký tự" }),
                ));
            }
            if ctx.knowledge_folders.is_empty() {
                return Ok(ToolOutput::Data(
                    json!({ "results": [], "note": "Agent chưa được gán thư mục tri thức nào." }),
                ));
            }
            let folders: Vec<FolderId> = ctx
                .knowledge_folders
                .iter()
                .copied()
                .map(FolderId)
                .collect();
            let hits = search(conn, ctx.chain_id, query, Some(&folders), LIMIT).await?;
            Ok(ToolOutput::Data(json!({
                "results": hits
                    .iter()
                    .map(|h| json!({ "heading": h.heading, "content": h.content }))
                    .collect::<Vec<_>>()
            })))
        })
    }
}
