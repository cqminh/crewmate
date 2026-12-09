//! Menu = đơn vị phân quyền. Mỗi app khai báo menu của nó (docs/09-core.md mục 7).
//!
//! Tạm thời: danh sách menu của các app lõi nằm ở đây. Khi có crate `apps` (phần 3), menu lấy từ manifest
//! của các app đang bật; `org` chỉ còn giữ phần kiểm quyền.

use serde::Serialize;
use utoipa::ToSchema;

#[derive(Debug, Clone, Copy, Serialize, ToSchema)]
pub struct Menu {
    pub key: &'static str,
    pub label: &'static str,
    /// Chỉ chủ chuỗi thấy; không giao được cho ai.
    pub owner_only: bool,
}

pub const CORE_MENUS: &[Menu] = &[
    Menu {
        key: "team",
        label: "Đội ngũ",
        owner_only: false,
    },
    Menu {
        key: "agents",
        label: "Agent",
        owner_only: false,
    },
    Menu {
        key: "knowledge",
        label: "Tri thức",
        owner_only: false,
    },
    Menu {
        key: "apps",
        label: "Danh mục app",
        owner_only: true,
    },
    Menu {
        key: "settings",
        label: "Cài đặt",
        owner_only: false,
    },
];

pub fn all() -> &'static [Menu] {
    CORE_MENUS
}

pub fn find(key: &str) -> Option<&'static Menu> {
    all().iter().find(|m| m.key == key)
}
