//! Shared client logic without GTK or a dependency on the frontend.

pub mod add_account;
/// The assistant, as far as it has moved out of the GTK app.
pub mod assistant {
    pub mod language;
}
pub mod attachcheck;
pub mod booking_words;
pub mod calendar_layout;
pub mod calendar_words;
pub mod clock_format;
pub mod compose;
pub mod contacts;
pub mod diff;
pub mod event_reminders;
pub mod format;
pub mod gmail_password;
pub mod goa_notice;
pub mod images;
pub mod inline;
pub mod invitation;
pub mod keyring_plug;
pub mod language_names;
pub mod link_safety;
pub mod locale_time;
pub mod loose;
pub mod notify;
pub mod offered;
pub mod open_thread;
pub mod packaging;
pub mod permission;
pub mod pgp;
pub mod protection;
pub mod quoted;
pub mod render;
pub mod richtext;
pub mod route_choice;
pub mod rules;
pub mod sanitize;
pub mod search;
pub mod servers;
pub mod settings;
pub mod smime;
pub mod starting;
pub mod stray_markdown;
pub mod templates;
pub mod toolbar;
pub mod trackers;
pub mod translation;
pub mod wanted;
