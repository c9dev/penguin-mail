//! What a call from Swift can fail with.

use std::fmt;

/// Why a call gave no answer.
#[derive(Debug, PartialEq, Eq, uniffi::Error)]
pub enum FfiError {
    /// The owner of the core has gone, or went while the call waited:
    /// `close` ran, the handle was dropped, or the main loop ended.
    Closed,
    /// The core answered with an error, in words for a log.
    Failed { reason: String },
}

impl FfiError {
    pub(crate) fn failed(err: impl fmt::Display) -> FfiError {
        FfiError::Failed {
            reason: format!("{err:#}"),
        }
    }
}

impl fmt::Display for FfiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FfiError::Closed => f.write_str("the mail core is closed"),
            FfiError::Failed { reason } => f.write_str(reason),
        }
    }
}

impl std::error::Error for FfiError {}
