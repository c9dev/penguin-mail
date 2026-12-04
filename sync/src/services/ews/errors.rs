//! Exchange's errors as the backend errors every provider shares.

use std::time::Duration;

use mailrs_ews::EwsError;

use crate::BackendError;

pub(crate) fn backend(err: EwsError) -> BackendError {
    match err {
        EwsError::Unauthorized => BackendError::NeedsReauth,
        EwsError::Network(detail) | EwsError::Tls(detail) => BackendError::Offline(detail),
        EwsError::Certificate(issue) => BackendError::Certificate(issue),
        EwsError::Busy { back_off_ms } => {
            BackendError::RateLimited(Some(Duration::from_millis(back_off_ms)))
        }
        EwsError::Server { ref code, .. } => match code.as_str() {
            "ErrorInvalidSyncStateData" => BackendError::StateLost,
            "ErrorItemNotFound" | "ErrorFolderNotFound" => BackendError::NotFound,
            "ErrorAccessDenied" => BackendError::Forbidden(err.to_string()),
            _ => BackendError::Refused(err.to_string()),
        },
        other => BackendError::Refused(other.to_string()),
    }
}
