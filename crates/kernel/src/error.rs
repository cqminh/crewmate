use axum::{
    Json,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::Serialize;
use utoipa::ToSchema;

/// Thân lỗi trả về web: `{ "error": "<mã>", "message": "<tiếng Việt>" }`.
#[derive(Debug, Serialize, ToSchema)]
pub struct ErrorBody {
    /// Mã lỗi ổn định để web xử lý (vd `not_found`, `forbidden`).
    pub error: String,
    /// Câu tiếng Việt hiện cho người dùng.
    pub message: String,
}

#[derive(Debug, thiserror::Error)]
pub enum ApiError {
    #[error("{message}")]
    Client {
        status: StatusCode,
        code: &'static str,
        message: String,
    },
    /// Lỗi nội bộ: ghi log đầy đủ, chỉ trả câu chung cho web (không lộ chi tiết).
    #[error(transparent)]
    Internal(#[from] anyhow::Error),
}

pub type ApiResult<T> = Result<T, ApiError>;

impl ApiError {
    pub fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self::Client {
            status,
            code,
            message: message.into(),
        }
    }

    pub fn bad_request(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, code, message)
    }

    /// Dùng cả khi đối tượng thuộc chuỗi khác: không lộ là nó có tồn tại.
    pub fn not_found() -> Self {
        Self::new(StatusCode::NOT_FOUND, "not_found", "Không tìm thấy.")
    }

    pub fn forbidden() -> Self {
        Self::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "Bạn không có quyền làm việc này.",
        )
    }

    pub fn unauthorized() -> Self {
        Self::new(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "Vui lòng đăng nhập.",
        )
    }

    pub fn conflict(code: &'static str, message: impl Into<String>) -> Self {
        Self::new(StatusCode::CONFLICT, code, message)
    }
}

impl From<sqlx::Error> for ApiError {
    fn from(e: sqlx::Error) -> Self {
        Self::Internal(e.into())
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let (status, body) = match self {
            Self::Client {
                status,
                code,
                message,
            } => (
                status,
                ErrorBody {
                    error: code.into(),
                    message,
                },
            ),
            Self::Internal(e) => {
                tracing::error!(error = ?e, "lỗi nội bộ");
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    ErrorBody {
                        error: "internal".into(),
                        message: "Có lỗi xảy ra, vui lòng thử lại.".into(),
                    },
                )
            }
        };
        (status, Json(body)).into_response()
    }
}
