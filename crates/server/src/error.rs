//! HTTP 错误面：领域错误 → 统一错误体 `{code, message, details}`（ADR 0001 D5、S0001 §6）。

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use rimsort_core::CoreError;
use serde::Serialize;
use serde_json::{Value, json};

#[derive(Debug)]
pub struct ApiError {
    pub status: StatusCode,
    pub code: &'static str,
    pub message: String,
    pub details: Option<Value>,
}

impl ApiError {
    pub fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
            details: None,
        }
    }

    pub fn invalid_request(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "invalid_request", message)
    }

    pub fn unauthorized() -> Self {
        Self::new(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "缺少或错误的 X-RimSort-Token",
        )
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, "not_found", message)
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, "internal", message)
    }

    pub fn conflict(message: impl Into<String>) -> Self {
        Self::new(StatusCode::CONFLICT, "conflict", message)
    }

    /// 上游（Steam / GitHub）失败：网络、401 / 429 / 5xx 或响应无法解析。
    pub fn upstream(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_GATEWAY, "upstream_error", message)
    }

    pub fn with_details(mut self, details: Value) -> Self {
        self.details = Some(details);
        self
    }
}

impl From<rimsort_core::migration::MigrationError> for ApiError {
    fn from(err: rimsort_core::migration::MigrationError) -> Self {
        use rimsort_core::migration::MigrationError as M;
        match err {
            M::Locked { .. } | M::AlreadyInitialized { .. } | M::TargetNotEmpty { .. } => {
                ApiError::conflict(err.to_string())
            }
            M::SourceMissing { .. } => ApiError::not_found(err.to_string()),
            M::InvalidSettings { .. } => Self::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "parse_error",
                err.to_string(),
            ),
            M::Io { .. } | M::Settings { .. } | M::Json { .. } | M::Verify { .. } => {
                ApiError::internal(err.to_string())
            }
        }
    }
}

impl From<CoreError> for ApiError {
    fn from(err: CoreError) -> Self {
        match &err {
            CoreError::Xml { path, line, .. } => Self::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                err.kind(),
                err.to_string(),
            )
            .with_details(json!({ "path": path, "line": line })),
            CoreError::MissingField { path, field } => Self::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                err.kind(),
                err.to_string(),
            )
            .with_details(json!({ "path": path, "field": field })),
            CoreError::InstanceLocked { path } => {
                Self::new(StatusCode::CONFLICT, err.kind(), err.to_string())
                    .with_details(json!({ "path": path }))
            }
            CoreError::Io { path, source } if source.kind() == std::io::ErrorKind::NotFound => {
                Self::new(StatusCode::NOT_FOUND, err.kind(), err.to_string())
                    .with_details(json!({ "path": path }))
            }
            CoreError::Io { .. } => Self::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal",
                err.to_string(),
            ),
        }
    }
}

#[derive(Debug, Serialize)]
struct ErrorBody {
    code: &'static str,
    message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    details: Option<Value>,
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let body = ErrorBody {
            code: self.code,
            message: self.message,
            details: self.details,
        };
        (self.status, Json(body)).into_response()
    }
}
