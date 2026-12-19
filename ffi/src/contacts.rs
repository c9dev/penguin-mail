//! Contacts for Swift: the address books kept read, and the space's own
//! handle.

mod form;
mod handle;
pub(crate) mod keep;
mod records;
mod writes;

#[cfg(feature = "fake")]
pub use handle::ContactsHold;
pub use handle::{ContactsHandle, ContactsSink};
pub(crate) use handle::OpenContacts;
pub use records::*;
