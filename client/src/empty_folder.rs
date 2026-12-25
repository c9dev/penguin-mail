//! Emptying one account's Trash or Junk, or every account's: the question
//! before it and the line after it, for every window that offers it.

use mailrs_domain::translate::{fill_plural, gettext};
use mailrs_sync::Emptiable;

/// The words of one emptying, since each string needs its own literal for
/// translation.
pub struct Words {
    pub heading: String,
    pub body: String,
    pub verb: String,
    pub working: String,
    pub failed: String,
    pub deleted: fn(usize, &str) -> String,
}

impl Words {
    pub fn of(which: Emptiable) -> Words {
        match which {
            Emptiable::Junk => Words {
                heading: gettext("Empty Junk?"),
                body: gettext(
                    "Permanently delete every message in Junk for these accounts, including older mail not stored on this computer? This cannot be undone.\n\n{accounts}",
                ),
                verb: gettext("Empty Junk"),
                working: gettext("Emptying Junk…"),
                failed: gettext("Could not empty Junk for {account}: {reason}"),
                deleted: |count, account| {
                    fill_plural(
                        "Deleted {count} message from Junk for {account}",
                        "Deleted {count} messages from Junk for {account}",
                        count,
                        &[("account", account), ("count", &count.to_string())],
                    )
                },
            },
            Emptiable::Trash => Words {
                heading: gettext("Empty Trash?"),
                body: gettext(
                    "Permanently delete every message in Trash for these accounts, including older mail not stored on this computer? This cannot be undone.\n\n{accounts}",
                ),
                verb: gettext("Empty Trash"),
                working: gettext("Emptying Trash…"),
                failed: gettext("Could not empty Trash for {account}: {reason}"),
                deleted: |count, account| {
                    fill_plural(
                        "Deleted {count} message from Trash for {account}",
                        "Deleted {count} messages from Trash for {account}",
                        count,
                        &[("account", account), ("count", &count.to_string())],
                    )
                },
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn junk_and_trash_say_their_own_words() {
        assert_eq!(Words::of(Emptiable::Junk).verb, "Empty Junk");
        assert_eq!(Words::of(Emptiable::Trash).verb, "Empty Trash");
    }
}
