//! ID kiểu riêng cho từng loại đối tượng: không truyền nhầm `BranchId` vào chỗ cần `ChainId`.

/// Khai báo 1 kiểu ID bọc `Uuid` (v7, sắp theo thời gian tạo).
#[macro_export]
macro_rules! define_id {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(
            Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord,
            serde::Serialize, serde::Deserialize, sqlx::Type, utoipa::ToSchema,
        )]
        #[serde(transparent)]
        #[sqlx(transparent)]
        pub struct $name(pub uuid::Uuid);

        impl $name {
            pub fn new() -> Self {
                Self(uuid::Uuid::now_v7())
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                self.0.fmt(f)
            }
        }

        impl std::str::FromStr for $name {
            type Err = uuid::Error;
            fn from_str(s: &str) -> Result<Self, Self::Err> {
                s.parse().map(Self)
            }
        }
    };
}

define_id!(
    /// Tài khoản đăng nhập.
    UserId
);
define_id!(
    /// Chuỗi (= workspace). Đơn vị tách dữ liệu.
    ChainId
);
define_id!(
    /// Chi nhánh thuộc 1 chuỗi.
    BranchId
);
define_id!(
    /// Thành viên của chuỗi: người hoặc agent.
    MemberId
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_distinct_types_and_roundtrip() {
        let id = ChainId::new();
        let parsed: ChainId = id.to_string().parse().unwrap();
        assert_eq!(id, parsed);
        assert_eq!(serde_json::to_string(&id).unwrap(), format!("\"{id}\""));
    }
}
