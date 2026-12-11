//! Công cụ agent `stock_check`: còn hàng không, ở chi nhánh nào (chỉ chi nhánh trong phạm vi agent).
//! Đọc thẳng DB; "còn / hết" do code tính, LLM chỉ đọc lại. Không trả giá (giá do app Sản phẩm / Đơn báo).

use crewmate_apps::{AgentTool, BoxFuture, ToolCtx, ToolOutput, ToolSchema};
use crewmate_kernel::ApiResult;
use serde_json::{Value, json};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::{APP_ID, MENU};

pub const KEY: &str = "stock_check";
const LIMIT: i64 = 10;

pub struct StockCheckTool;

#[derive(sqlx::FromRow)]
struct Row {
    variant_id: Uuid,
    product_name: String,
    variant_name: String,
    sku: Option<String>,
    unit: String,
    tracked: bool,
}

impl AgentTool for StockCheckTool {
    fn key(&self) -> &'static str {
        KEY
    }

    fn label(&self) -> &'static str {
        "Xem tồn kho"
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
            description: "Xem sản phẩm còn hàng hay hết, còn ở chi nhánh nào. Dùng khi khách hỏi còn hàng không, \
                còn size / màu nào. Chỉ nói còn / hết theo kết quả này, không tự đoán.",
            parameters: json!({
                "type": "object",
                "properties": {
                    "query": {
                        "type": "string",
                        "description": "Tên sản phẩm, phiên bản (size, màu) hoặc mã SKU khách hỏi."
                    }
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
            if query.is_empty() || query.chars().count() > 100 {
                return Ok(ToolOutput::Data(json!({ "error": "query 1–100 ký tự" })));
            }
            let rows: Vec<Row> = sqlx::query_as(
                "SELECT v.id AS variant_id, p.name AS product_name, v.name AS variant_name, v.sku, p.unit,
                    coalesce(si.tracked, true) AS tracked
                 FROM product_variants v
                 JOIN products p ON p.chain_id = v.chain_id AND p.id = v.product_id
                 LEFT JOIN stock_items si ON si.variant_id = v.id
                 WHERE v.chain_id = $1 AND v.status = 'active' AND p.status = 'active'
                   AND (strpos(kn_normalize(p.name || ' ' || v.name), kn_normalize($2)) > 0
                        OR lower(coalesce(v.sku, '')) = lower($2)
                        OR word_similarity(kn_normalize($2), kn_normalize(p.name || ' ' || v.name)) > 0.4)
                 ORDER BY word_similarity(kn_normalize($2), kn_normalize(p.name || ' ' || v.name)) DESC, p.name, v.position
                 LIMIT $3",
            )
            .bind(ctx.chain_id)
            .bind(query)
            .bind(LIMIT)
            .fetch_all(&mut *conn)
            .await?;
            let branch_ids: Option<Vec<Uuid>> = ctx
                .branch_ids
                .as_ref()
                .map(|b| b.iter().map(|id| id.0).collect());
            let ids: Vec<Uuid> = rows.iter().map(|r| r.variant_id).collect();
            let levels: Vec<(Uuid, String, i32)> = sqlx::query_as(
                "SELECT l.variant_id, b.name, l.on_hand - l.committed
                 FROM stock_levels l JOIN branches b ON b.chain_id = l.chain_id AND b.id = l.branch_id
                 WHERE l.chain_id = $1 AND l.variant_id = ANY($2) AND b.status = 'open'
                   AND ($3::uuid[] IS NULL OR b.id = ANY($3))
                 ORDER BY b.created_at",
            )
            .bind(ctx.chain_id)
            .bind(&ids)
            .bind(branch_ids)
            .fetch_all(&mut *conn)
            .await?;
            let items: Vec<Value> = rows
                .iter()
                .map(|r| {
                    let name = if r.variant_name.is_empty() {
                        r.product_name.clone()
                    } else {
                        format!("{} – {}", r.product_name, r.variant_name)
                    };
                    if !r.tracked {
                        return json!({ "name": name, "sku": r.sku, "in_stock": true, "note": "không giới hạn số lượng" });
                    }
                    let at: Vec<Value> = levels
                        .iter()
                        .filter(|(v, _, avail)| *v == r.variant_id && *avail > 0)
                        .map(|(_, b, avail)| json!({ "branch": b, "available": avail, "unit": r.unit }))
                        .collect();
                    json!({ "name": name, "sku": r.sku, "in_stock": !at.is_empty(), "branches": at })
                })
                .collect();
            let mut out = json!({ "items": items });
            if rows.is_empty() {
                out["note"] =
                    json!("Không tìm thấy sản phẩm khớp. Hỏi lại khách tên / mã sản phẩm.");
            }
            Ok(ToolOutput::Data(out))
        })
    }
}
