//! The hidden page's run lives in `mailrs_client::unsubscribe_page::hidden`;
//! the engines in this folder plug into it.

pub use mailrs_client::unsubscribe_page::hidden::{Engine, Hidden, State};
#[cfg(test)]
pub use mailrs_client::unsubscribe_page::hidden::Waits;
