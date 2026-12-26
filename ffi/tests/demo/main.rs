//! `PenguinMail` against the demo core, every file in one test binary.
//!
//! Each test binary links the whole stack, about 160 MB in a debug build,
//! and cargo keeps a new copy of each one after every change to a
//! manifest. One binary for the set rather than one per file is what
//! keeps that in bounds.
//!
//! Every test here takes `common::demo_lock` before it starts a core, so
//! the files that set a variable the demo reads still run alone, as they
//! did in binaries of their own. `words.rs` stays apart: it binds a
//! language for the whole process and holds no lock.

mod about;
mod common;

mod account_menu;
mod actions;
mod ai_settings;
mod assistant;
mod auto_reply;
mod body;
mod calendar;
mod calendar_changes;
mod calendar_editor;
mod calendar_file;
mod calendar_link;
mod calendar_next;
mod commands;
mod compose;
mod contacts;
mod destinations;
mod drafts;
mod faces;
mod follow_up;
mod gmail_signature;
mod hidden;
mod keychain;
mod keys;
mod labels;
mod listing;
mod loose;
mod message_actions;
mod notices;
mod notify;
mod offline;
mod organize;
mod owners;
mod protection;
mod queued;
mod recipients;
mod reminders;
mod row_buttons;
mod rules;
mod seasonal;
mod settings;
mod setup;
mod setup_jmap;
mod shared;
mod sidebar;
mod signature;
mod smart;
mod smart_trash;
mod space;
mod spelling;
mod storage_bands;
mod switch;
mod tasks;
mod tasks_mail;
mod templates;
mod thread;
mod wake;
mod welcome;
mod writing;
