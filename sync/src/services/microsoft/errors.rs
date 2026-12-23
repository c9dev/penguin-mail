//! Graph's errors as the backend errors every provider shares.

use mailrs_domain::translate::gettext;
use mailrs_graph::GraphError;

use crate::BackendError;

/// A 403 on one calendar or contact, which only that item answers for.
pub(crate) fn not_allowed() -> BackendError {
    BackendError::Forbidden(gettext("The server does not allow this."))
}

pub(crate) fn backend(err: GraphError) -> BackendError {
    match err {
        GraphError::NeedsReauth => BackendError::NeedsReauth,
        GraphError::Network(detail) => BackendError::Offline(detail),
        GraphError::Throttled { retry_after } => BackendError::RateLimited(retry_after),
        GraphError::NotFound => BackendError::NotFound,
        GraphError::SyncStateLost => BackendError::StateLost,
        GraphError::PreconditionFailed | GraphError::Conflict => BackendError::Changed,
        GraphError::AccessDenied { .. } => BackendError::NeedsPermission,
        GraphError::MailboxOnPremises => BackendError::Refused(gettext(
            "This mailbox is on your organization's own Exchange server, which Penguin Mail cannot reach.",
        )),
        // The server is down or a proxy found nothing behind it.
        down @ GraphError::Http {
            status: 502..=504, ..
        } => BackendError::Offline(down.to_string()),
        other if other.is_transient() => BackendError::ServerFault(other.to_string()),
        other => BackendError::Refused(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use mailrs_graph::GraphError;

    use super::backend;
    use crate::BackendError;

    #[test]
    fn a_server_error_is_worth_another_try() {
        for (status, down) in [(500, false), (502, true), (504, true)] {
            let err = GraphError::Http {
                status,
                code: String::new(),
                message: String::new(),
            };
            // Only the server failing on the request itself counts against it.
            assert!(
                match backend(err) {
                    BackendError::ServerFault(_) => !down,
                    BackendError::Offline(_) => down,
                    _ => false,
                },
                "{status}"
            );
        }
        let bad = GraphError::Http {
            status: 400,
            code: String::new(),
            message: String::new(),
        };
        assert!(matches!(backend(bad), BackendError::Refused(_)));
    }
}
