//! Contacts for Swift: the address books kept read, and the space's own
//! handle.

mod commands;
mod form;
mod handle;
pub(crate) mod keep;
mod records;
mod writes;

pub use commands::{ContactsBannerData, ContactsCommandData, ContactsCommandKind, ContactsKeyKind};
#[cfg(feature = "fake")]
pub use handle::ContactsHold;
pub(crate) use handle::OpenContacts;
pub use handle::{ContactsHandle, ContactsSink};
pub use records::*;
