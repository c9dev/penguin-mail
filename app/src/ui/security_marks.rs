//! The icons of the security marks in the message list. Their words are
//! `mailrs_client::security_words`.

use mailrs_domain::security::Level;

pub use mailrs_client::security_words::{details, level, protection_word};

/// The shield's icon and style class for what the checks add up to.
pub fn shield(level: Level) -> (&'static str, &'static str) {
    match level {
        Level::Full => ("penguin-mail-shield-symbolic", "auth-full"),
        Level::Partial => ("penguin-mail-shield-half-symbolic", "auth-partial"),
        Level::Warning => ("penguin-mail-shield-alert-symbolic", "auth-warning"),
    }
}
