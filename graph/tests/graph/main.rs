//! `graph`'s tests, every file in one test binary.
//!
//! Each binary links the crate and its dependencies again, and cargo
//! keeps a new copy of every one after each change to a manifest, so
//! one binary rather than one per file keeps target/ smaller. None of
//! these files sets anything the whole process shares.

mod common;

mod auth;
mod calendar;
mod http;
mod mail;
mod people;
mod settings;
mod shared;
