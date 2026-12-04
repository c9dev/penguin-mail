//! Exchange Web Services over one signed-in connection per account.
//! NTLM (with channel binding), Negotiate carrying NTLM, or Basic over
//! TLS sign in; the SOAP types come from Thunderbird's `ews` crate.

mod auth;
mod connection;
mod error;
pub mod ntlm;

pub use auth::Scheme;
pub use connection::{Connection, Endpoint, connect};
pub use error::EwsError;
pub use ntlm::Credentials;
