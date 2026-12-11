//! What went wrong talking to Exchange, as kinds the adapter in
//! `mailrs-sync` maps onto the backend errors every provider shares. The
//! words are for the log; whatever a person reads is written in the app.

use std::sync::Arc;

#[derive(Debug, Clone, thiserror::Error)]
pub enum EwsError {
    /// The server refused the user name or the password (HTTP 401).
    #[error("the server refused the sign-in")]
    Unauthorized,
    #[error("network error: {0}")]
    Network(String),
    #[error("TLS error: {0}")]
    Tls(String),
    /// The server's certificate is not trusted; the person may review it.
    #[error("the server's certificate is not trusted")]
    Certificate(Arc<mailrs_tls::CertIssue>),
    /// An answer that is not the SOAP the call expects.
    #[error("could not read the server's answer: {0}")]
    BadAnswer(String),
    /// A response code from Exchange, such as `ErrorInvalidSyncStateData`.
    #[error("{code}: {message}")]
    Server { code: String, message: String },
    /// `ErrorServerBusy`: wait this long before the next call.
    #[error("the server is busy; back off {back_off_ms} ms")]
    Busy { back_off_ms: u64 },
    /// The server offers only Basic and the address is `http://`.
    #[error("the server would get the password unencrypted")]
    InsecureBasic,
    /// A server address Penguin Mail does not use.
    #[error("{0} is not an Exchange address Penguin Mail uses")]
    BadUrl(String),
}
