//! Phần dùng chung cho mọi crate: cấu hình, DB, lỗi API, kiểu ID, bí mật, mã ngẫu nhiên,
//! giới hạn tần suất, gửi email.

pub mod cipher;
pub mod config;
pub mod crypto;
pub mod db;
pub mod error;
pub mod events;
pub mod http;
pub mod ids;
pub mod mail;
pub mod ratelimit;
pub mod secret;

pub use config::{AppEnv, Config};
pub use error::{ApiError, ApiResult};
pub use secret::SecretString;
