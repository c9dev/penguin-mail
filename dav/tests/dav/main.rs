//! `dav`'s tests against fakes and fixtures, every file in one test
//! binary. `radicale.rs` points `SSL_CERT_FILE` at a root of its own and
//! keeps a binary of its own.
//!
//! Each binary links the crate and its dependencies again, and cargo
//! keeps a new copy of every one after each change to a manifest, so
//! one binary rather than one per file keeps target/ smaller. None of
//! these files sets anything the whole process shares.

mod bearer;
mod client;
mod floating;
mod ical;
mod self_signed;
mod vcard;
mod zone_times;
