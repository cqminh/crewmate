//! Bọc chuỗi bí mật (mật khẩu, mã, key) để không lỡ in ra log: `Debug` chỉ hiện `[ẩn]`.

use serde::Deserialize;
use utoipa::ToSchema;

/// Chuỗi bí mật. Đọc giá trị thật bằng [`SecretString::expose`] — chỉ ở đúng chỗ cần dùng.
#[derive(Clone, Deserialize, ToSchema, PartialEq, Eq)]
#[serde(transparent)]
#[schema(value_type = String, format = Password)]
pub struct SecretString(String);

impl SecretString {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for SecretString {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("[ẩn]")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_hides_value() {
        let s = SecretString::new("mat-khau-bi-mat");
        assert_eq!(format!("{s:?}"), "[ẩn]");
        assert_eq!(s.expose(), "mat-khau-bi-mat");
    }
}
