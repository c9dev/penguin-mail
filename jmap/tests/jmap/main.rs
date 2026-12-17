//! `jmap`'s tests against a fake server, every file in one test binary.
//! `servers.rs` starts real servers in Docker and keeps a binary of its
//! own, as every Docker test does.
//!
//! Each binary links the crate and its dependencies again, and cargo
//! keeps a new copy of every one after each change to a manifest, so
//! one binary rather than one per file keeps target/ smaller. None of
//! these files sets anything the whole process shares.

mod common;

mod blob;
mod calendars;
mod check;
mod http;
mod mail;
mod oauth;
mod push;
mod services;
mod services6;
mod submission;
