//! Hợp đồng agent mà app khai báo: mẫu agent + công cụ. Đặc tả: `docs/09-core.md` mục 9.
//!
//! - **Mẫu agent** ([`AgentTemplate`]): việc của agent, công cụ mẫu được dùng, prompt riêng.
//! - **Công cụ** ([`AgentTool`]): agent gọi để đọc / ghi dữ liệu của app. Mỗi công cụ cần 1 quyền menu
//!   (công cụ `writes` cần quyền `sửa`): agent không làm được gì mà nhân viên cùng quyền không làm được.
//! - Công cụ agent dùng được = công cụ của mẫu ∩ app chuỗi đang bật ∩ quyền của agent; tính lại mỗi lượt.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::PgConnection;
use utoipa::ToSchema;
use uuid::Uuid;

use crewmate_kernel::{
    ApiResult,
    ids::{BranchId, ChainId, MemberId},
};

use crate::BoxFuture;

/// Mức quyền trên 1 menu. Không có quyền = không thấy menu.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, ToSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    /// Xem.
    View,
    /// Xem + sửa.
    Edit,
}

impl Level {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::View => "view",
            Self::Edit => "edit",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "view" => Some(Self::View),
            "edit" => Some(Self::Edit),
            _ => None,
        }
    }
}

/// Mức tự chủ của agent. Thứ tự: `Off` < `Draft` < `Auto`.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, ToSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum Autonomy {
    /// Không trả lời, việc chuyển cho người.
    Off,
    /// Soạn nháp, chờ người duyệt.
    Draft,
    /// Tự trả lời.
    Auto,
}

impl Autonomy {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Draft => "draft",
            Self::Auto => "auto",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "off" => Some(Self::Off),
            "draft" => Some(Self::Draft),
            "auto" => Some(Self::Auto),
            _ => None,
        }
    }
}

/// Loại nguồn việc agent nhận được.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    /// Tin nhắn khách (khi có kênh).
    CustomerMessage,
    /// Bình luận dưới bài viết.
    Comment,
    /// Đánh giá (Google…).
    Review,
    /// Theo lịch.
    Schedule,
    /// Chạy thử trong trang agent.
    Test,
}

/// Mẫu agent do app khai báo. Chủ chuỗi tạo agent từ mẫu của app đang bật.
#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
pub struct AgentTemplate {
    /// "core.chat", "commerce.order_taker"…
    pub key: &'static str,
    /// App khai báo mẫu này (tắt app → agent tạo từ mẫu chuyển tạm dừng).
    pub app_id: &'static str,
    /// "Trò chuyện".
    pub name: &'static str,
    /// Làm việc gì, hiện ở trang tạo agent.
    pub description: &'static str,
    #[schema(value_type = Vec<SourceKind>)]
    pub sources: &'static [SourceKind],
    /// Công cụ mẫu được dùng (key của [`AgentTool`]).
    #[schema(value_type = Vec<String>)]
    pub tools: &'static [&'static str],
    /// Việc của agent, quy tắc riêng (ghép sau prompt nền chung).
    #[serde(skip)]
    pub base_prompt: &'static str,
    pub default_autonomy: Autonomy,
}

/// Agent đang dùng công cụ.
#[derive(Debug, Clone)]
pub struct ToolCtx {
    pub chain_id: ChainId,
    pub agent_id: MemberId,
    /// Chi nhánh agent được vào; `None` = mọi chi nhánh.
    pub branch_ids: Option<Vec<BranchId>>,
    /// Thư mục tri thức được gán cho agent.
    pub knowledge_folders: Vec<Uuid>,
    /// Chạy thử: mọi thứ công cụ ghi bị huỷ cuối lượt, không gửi gì ra ngoài.
    pub is_test: bool,
}

/// Kết quả 1 lần gọi công cụ.
#[derive(Debug, Clone, PartialEq)]
pub enum ToolOutput {
    /// Dữ liệu trả cho LLM đọc. Lỗi do tham số sai cũng trả ở đây (`{"error": "…"}`) để LLM sửa.
    Data(Value),
    /// Chuyển người thật: dừng lượt, agent không trả lời khách.
    Handoff { reason: String },
}

/// Mô tả công cụ cho LLM.
#[derive(Debug, Clone)]
pub struct ToolSchema {
    pub description: &'static str,
    /// JSON Schema của tham số.
    pub parameters: Value,
}

/// 1 công cụ agent dùng được. Gọi trong transaction của lượt chạy (Chạy thử: huỷ cuối lượt).
pub trait AgentTool: Send + Sync + 'static {
    /// Tên cho LLM: chữ thường, số, `_` (vd `knowledge_search`). Duy nhất trong danh mục.
    fn key(&self) -> &'static str;
    /// Tên hiện cho người.
    fn label(&self) -> &'static str;
    fn app_id(&self) -> &'static str;
    /// Quyền menu agent phải có để dùng (công cụ [`writes`](Self::writes) cần `Edit`). `None` = luôn dùng được.
    fn menu(&self) -> Option<&'static str>;
    /// Có ghi dữ liệu / gửi gì ra ngoài không.
    fn writes(&self) -> bool;
    fn schema(&self) -> ToolSchema;
    fn call<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        ctx: &'a ToolCtx,
        args: Value,
    ) -> BoxFuture<'a, ApiResult<ToolOutput>>;

    /// Mức quyền cần trên [`menu`](Self::menu).
    fn level(&self) -> Level {
        if self.writes() {
            Level::Edit
        } else {
            Level::View
        }
    }
}
