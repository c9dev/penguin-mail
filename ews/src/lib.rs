//! Exchange Web Services over one signed-in connection per account.
//! NTLM (with channel binding), Negotiate carrying NTLM, or Basic over
//! TLS sign in; the SOAP types come from Thunderbird's `ews` crate.

mod error;
pub mod ntlm;

pub use error::EwsError;
pub use ntlm::Credentials;
