pub mod control;
pub mod euicc;
pub mod fixtures;
pub mod ota;
pub mod rild;
pub mod rild_signal;
pub mod shims;
pub mod smdp;
pub mod sysfs;

use thiserror::Error;

#[derive(Debug, Error)]
pub enum SimError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("JSON parse error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("fixture error: {0}")]
    Fixture(String),
    #[error("protocol error: {0}")]
    Protocol(String),
    #[error("TLS/certificate error: {0}")]
    Tls(String),
    #[error("invalid argument: {0}")]
    InvalidArg(String),
    #[error("internal state lock error: {0}")]
    Internal(String),
}

pub type Result<T> = std::result::Result<T, SimError>;
