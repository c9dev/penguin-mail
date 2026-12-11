//! Exchange Web Services over one signed-in connection per account.
//! NTLM (with channel binding), Negotiate carrying NTLM, or Basic over
//! TLS sign in; the SOAP types come from Thunderbird's `ews` crate.

mod auth;
mod client;
mod connection;
mod error;
#[cfg(any(test, feature = "fake"))]
pub mod fake;
pub mod ntlm;

pub use auth::Scheme;
pub use client::{EwsClient, FolderChange, FolderInfo, HitsPage, ItemChange, ItemsPage, Listing};
pub use connection::{Connection, Endpoint, connect};
pub use error::EwsError;
pub use ews::{FlagStatus, ItemId, Message, Recipient};
pub use ntlm::Credentials;

#[cfg(test)]
mod tests;
