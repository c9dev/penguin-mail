//! What a call from Swift can fail with.

use std::fmt;

/// Why a call gave no answer.
#[derive(Debug, PartialEq, Eq, uniffi::Error)]
pub enum FfiError {
    /// The handle was closed, before the call or while it waited: `close`
    /// ran or the last handle was dropped. That ends every call, whether
    /// or not the owner ever ran its work. A call also ends this way when
    /// the owner drops its work unrun, as an executor that goes does; a
    /// main loop that stops without dropping it ends the call only at
    /// `close`.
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
