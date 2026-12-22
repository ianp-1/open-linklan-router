use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;

use crate::types::ApiError;

#[derive(Clone, Debug)]
pub struct ErrorLogDetail {
    pub code: &'static str,
    pub message: String,
}

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("bad request: {0}")]
    BadRequest(String),
    #[error("unauthorized: {0}")]
    Unauthorized(String),
    #[error("forbidden: {0}")]
    Forbidden(String),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("conflict: {0}")]
    Conflict(String),
    #[error("misdirected request: {0}")]
    Misdirected(String),
    #[error("rate limited: {0}")]
    RateLimited(String),
    #[error("not implemented: {0}")]
    NotImplemented(String),
    #[error("internal error: {0}")]
    Internal(String),
}

impl AppError {
    pub fn bad_request(msg: impl Into<String>) -> Self {
        Self::BadRequest(msg.into())
    }

    pub fn unauthorized(msg: impl Into<String>) -> Self {
        Self::Unauthorized(msg.into())
    }

    pub fn forbidden(msg: impl Into<String>) -> Self {
        Self::Forbidden(msg.into())
    }

    pub fn not_found(msg: impl Into<String>) -> Self {
        Self::NotFound(msg.into())
    }

    pub fn conflict(msg: impl Into<String>) -> Self {
        Self::Conflict(msg.into())
    }

    pub fn not_implemented(msg: impl Into<String>) -> Self {
        Self::NotImplemented(msg.into())
    }

    pub fn internal(msg: impl Into<String>) -> Self {
        Self::Internal(msg.into())
    }

    pub fn status_and_code(&self) -> (StatusCode, &'static str, bool) {
        match self {
            Self::BadRequest(_) => (StatusCode::BAD_REQUEST, "bad_request", false),
            Self::Unauthorized(_) => (StatusCode::UNAUTHORIZED, "unauthorized", false),
            Self::Forbidden(_) => (StatusCode::FORBIDDEN, "forbidden", false),
            Self::NotFound(_) => (StatusCode::NOT_FOUND, "not_found", false),
            Self::Conflict(_) => (StatusCode::CONFLICT, "conflict", false),
            Self::Misdirected(_) => (
                StatusCode::MISDIRECTED_REQUEST,
                "misdirected_request",
                false,
            ),
            Self::RateLimited(_) => (StatusCode::TOO_MANY_REQUESTS, "rate_limited", true),
            Self::NotImplemented(_) => (StatusCode::NOT_IMPLEMENTED, "not_implemented", false),
            Self::Internal(_) => (StatusCode::INTERNAL_SERVER_ERROR, "internal_error", true),
        }
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let (status, code, retryable) = self.status_and_code();
        let message = self.to_string();
        let body = ApiError {
            code: code.to_string(),
            message: message.clone(),
            retryable,
            details: None,
            request_id: crate::otel::current_trace_id(),
        };
        let mut resp = (status, Json(body)).into_response();
        resp.extensions_mut()
            .insert(ErrorLogDetail { code, message });
        resp
    }
}

impl From<std::io::Error> for AppError {
    fn from(err: std::io::Error) -> Self {
        Self::Internal(err.to_string())
    }
}

impl From<serde_json::Error> for AppError {
    fn from(err: serde_json::Error) -> Self {
        Self::BadRequest(err.to_string())
    }
}

impl From<linklan_types::DomainError> for AppError {
    fn from(err: linklan_types::DomainError) -> Self {
        match err {
            linklan_types::DomainError::BadRequest(msg) => Self::BadRequest(msg),
            linklan_types::DomainError::Unauthorized(msg) => Self::Unauthorized(msg),
            linklan_types::DomainError::Forbidden(msg) => Self::Forbidden(msg),
            linklan_types::DomainError::NotFound(msg) => Self::NotFound(msg),
            linklan_types::DomainError::Conflict(msg) => Self::Conflict(msg),
            linklan_types::DomainError::Misdirected(msg) => Self::Misdirected(msg),
            linklan_types::DomainError::RateLimited(msg) => Self::RateLimited(msg),
            linklan_types::DomainError::Internal(msg) => Self::Internal(msg),
        }
    }
}

pub type AppResult<T> = std::result::Result<T, AppError>;
