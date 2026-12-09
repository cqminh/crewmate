//! Ngách = cấu hình (app cài sẵn + agent mẫu + dữ liệu mẫu), nằm trong code, không phải trong DB.
//! Danh sách app / agent của ngách thêm ở phần `apps`.

use serde::Serialize;
use utoipa::ToSchema;

#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
pub struct Niche {
    pub key: &'static str,
    pub name: &'static str,
    /// 1 câu mô tả cho thẻ chọn ngách.
    pub summary: &'static str,
}

pub const NICHES: &[Niche] = &[Niche {
    key: "other",
    name: "Khác",
    summary: "Hộp thư khách + AI. Muốn dùng thêm gì thì cài app trong Danh mục app.",
}];

pub fn find(key: &str) -> Option<&'static Niche> {
    NICHES.iter().find(|n| n.key == key)
}
