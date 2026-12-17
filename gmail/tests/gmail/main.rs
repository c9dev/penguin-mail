//! `gmail`'s tests, every file in one test binary.
//!
//! Each binary links the crate and its dependencies again, and cargo
//! keeps a new copy of every one after each change to a manifest, so
//! one binary rather than one per file keeps target/ smaller. None of
//! these files sets anything the whole process shares.

mod calendar;
mod calendar_list;
mod client;
mod convert;
mod drive;
mod limiter;
mod model;
mod oauth;
mod outbox;
mod query_golden;
mod source;
mod structure;
mod token_store;
