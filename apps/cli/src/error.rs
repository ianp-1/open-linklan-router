use serde_json::{json, Value};
use thiserror::Error;

pub const EXIT_OK: u8 = 0;
pub const EXIT_ERROR: u8 = 1;
pub const EXIT_USAGE: u8 = 2;
pub const EXIT_AUTH: u8 = 3;
pub const EXIT_UNREACHABLE: u8 = 4;
pub const EXIT_CONFLICT: u8 = 5;
pub const EXIT_GUARD_REFUSED: u8 = 6;
pub const EXIT_SIGINT: u8 = 130;

#[derive(Debug, Error)]
pub enum CliError {
    #[error("{message}")]
    Api {
        status: u16,
        code: String,
        message: String,
        retryable: bool,
        details: Option<String>,
        request_id: Option<String>,
    },

    #[error("{0}")]
    Usage(String),

    #[error("{0}")]
    Auth(String),

    #[error("{0}")]
    Unreachable(String),

    #[error("{0}")]
    Conflict(String),

    #[error("{0}")]
    GuardRefused(String),

    #[error("{0}")]
    Server(String),

    #[error("interrupted")]
    Interrupted,
}

impl CliError {
    pub fn from_api(status: u16, err: linklan_types::ApiError) -> Self {
        Self::Api {
            status,
            code: err.code,
            message: err.message,
            retryable: err.retryable,
            details: err.details,
            request_id: err.request_id,
        }
    }

    pub fn exit_code(&self) -> u8 {
        match self {
            Self::Api { status, .. } => status_to_exit_code(*status),
            Self::Usage(_) => EXIT_USAGE,
            Self::Auth(_) => EXIT_AUTH,
            Self::Unreachable(_) => EXIT_UNREACHABLE,
            Self::Conflict(_) => EXIT_CONFLICT,
            Self::GuardRefused(_) => EXIT_GUARD_REFUSED,
            Self::Server(_) => EXIT_ERROR,
            Self::Interrupted => EXIT_SIGINT,
        }
    }

    pub fn code(&self) -> &str {
        match self {
            Self::Api { code, .. } => code.as_str(),
            Self::Usage(_) => "usage_error",
            Self::Auth(_) => "auth_required",
            Self::Unreachable(_) => "unreachable",
            Self::Conflict(_) => "conflict",
            Self::GuardRefused(_) => "guard_refused",
            Self::Server(_) => "internal_error",
            Self::Interrupted => "interrupted",
        }
    }

    pub fn retryable(&self) -> bool {
        match self {
            Self::Api { retryable, .. } => *retryable,
            Self::Unreachable(_) => true,
            _ => false,
        }
    }

    pub fn details(&self) -> Option<&str> {
        match self {
            Self::Api { details, .. } => details.as_deref(),
            _ => None,
        }
    }

    pub fn request_id(&self) -> Option<&str> {
        match self {
            Self::Api { request_id, .. } => request_id.as_deref(),
            _ => None,
        }
    }

    pub fn to_error_json(&self) -> Value {
        json!({
            "code": self.code(),
            "message": self.to_string(),
            "retryable": self.retryable(),
            "details": self.details(),
            "request_id": self.request_id(),
            "exit_code": self.exit_code(),
        })
    }
}

pub fn status_to_exit_code(status: u16) -> u8 {
    match status {
        400 | 422 => EXIT_USAGE,
        401 | 403 => EXIT_AUTH,
        409 => EXIT_CONFLICT,
        421 => EXIT_UNREACHABLE,
        _ => EXIT_ERROR,
    }
}

pub type CliResult<T> = std::result::Result<T, CliError>;
