//! Phần dùng chung cho mọi crate: cấu hình, kết nối DB, lỗi API, kiểu ID.

pub mod config;
pub mod db;
pub mod error;
pub mod ids;

pub use config::{AppEnv, Config};
pub use error::{ApiError, ApiResult};
