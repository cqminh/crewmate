//! Thông tin người gọi lấy từ kết nối (IP, trình duyệt). Middleware của server điền vào; handler đọc bằng extractor.

use std::net::IpAddr;

use axum::{extract::FromRequestParts, http::request::Parts};

#[derive(Debug, Clone, Default)]
pub struct ClientInfo {
    pub ip: Option<IpAddr>,
    pub user_agent: Option<String>,
}

impl ClientInfo {
    /// IP dạng chữ (để ghi nhật ký / khoá giới hạn tần suất); không rõ thì "unknown".
    pub fn ip_string(&self) -> String {
        self.ip
            .map_or_else(|| "unknown".into(), |ip| ip.to_string())
    }
}

impl<S: Send + Sync> FromRequestParts<S> for ClientInfo {
    type Rejection = std::convert::Infallible;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        Ok(parts
            .extensions
            .get::<ClientInfo>()
            .cloned()
            .unwrap_or_default())
    }
}
