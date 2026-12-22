pub mod auth;
pub mod clients;
pub mod controls;
pub mod core;
pub mod dataplane;
pub mod error;
pub mod net;
pub mod net_plane;
pub mod platform;
pub mod plugins;
pub mod power;
pub mod profiles;
pub mod push;
pub mod radio;
pub mod redact;
pub mod rf;
pub mod services;
pub mod sms;
pub mod sse;
pub mod tier3;
pub mod wan;

pub use auth::*;
pub use clients::*;
pub use controls::*;
pub use core::*;
pub use dataplane::*;
pub use error::{DomainError, DomainResult};
pub use net::*;
pub use net_plane::*;
pub use platform::*;
pub use plugins::*;
pub use power::*;
pub use profiles::*;
pub use push::*;
pub use radio::*;
pub use rf::*;
pub use services::*;
pub use sms::*;
pub use sse::*;
pub use tier3::*;
pub use wan::*;

pub(crate) fn default_true() -> bool {
    true
}
