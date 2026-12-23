//! `store`'s tests, every file in one test binary.
//!
//! Each binary links the crate and its dependencies again, and cargo
//! keeps a new copy of every one after each change to a manifest, so
//! one binary rather than one per file keeps target/ smaller. None of
//! these files sets anything the whole process shares.

mod common;

mod accounts;
mod bodies;
mod bookings;
mod categories;
mod certificates;
mod contacts;
mod counts;
mod db;
mod drafts;
mod flags;
mod follow_ups;
mod golden;
mod image_senders;
mod local_rules;
mod measure;
mod measure_generated;
mod messages;
mod newsletters;
mod only_copy;
mod outbox;
mod pop3;
mod query;
mod receipts;
mod reminders;
mod servers;
mod sort;
mod switch;
mod tasks;
mod templates;
mod threading;
mod threads;
mod unsubscribes;
mod window;
