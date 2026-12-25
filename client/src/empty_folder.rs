//! Emptying one account's Trash or Junk, or every account's: the question
//! before it and the line after it, for every window that offers it.

use mailrs_domain::translate::{fill, fill_plural, gettext};
use mailrs_sync::{Emptiable, Emptied, Permitted, SyncError};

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

    /// The body of the question, naming the accounts it reaches.
    pub fn question(&self, emails: &[String]) -> String {
        fill(&self.body, &[("accounts", &emails.join("\n"))])
    }

    /// The line for one account's result, and whether that account needs
    /// the permission to delete before it can be emptied.
    pub fn line(
        &self,
        email: &str,
        result: &Result<Permitted<Emptied>, SyncError>,
    ) -> (String, bool) {
        let failed = |reason: &str| fill(&self.failed, &[("account", email), ("reason", reason)]);
        match result {
            Ok(Permitted::Done(outcome)) => (
                match outcome.error.as_deref() {
                    Some(error) => failed(error),
                    None => (self.deleted)(outcome.deleted, email),
                },
                outcome.needs_permission,
            ),
            Ok(Permitted::NeedsPermission) => (
                failed(&mailrs_sync::BackendError::NeedsPermission.to_string()),
                true,
            ),
            Err(error) => (failed(&error.to_string()), false),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_question_names_every_account_it_reaches() {
        let words = Words::of(Emptiable::Trash);
        assert_eq!(words.heading, "Empty Trash?");
        let body = words.question(&["a@example.com".into(), "b@example.com".into()]);
        assert!(body.ends_with("a@example.com\nb@example.com"), "{body}");
    }

    #[test]
    fn junk_and_trash_say_their_own_words() {
        assert_eq!(Words::of(Emptiable::Junk).verb, "Empty Junk");
        assert_eq!(Words::of(Emptiable::Trash).verb, "Empty Trash");
    }

    #[test]
    fn a_result_says_how_many_went_or_why_none_did() {
        let words = Words::of(Emptiable::Trash);
        let done = Ok(Permitted::Done(Emptied {
            deleted: 3,
            failed: 0,
            error: None,
            needs_permission: false,
        }));
        assert_eq!(
            words.line("a@example.com", &done),
            (
                "Deleted 3 messages from Trash for a@example.com".into(),
                false
            )
        );
        let refused: Result<Permitted<Emptied>, SyncError> = Ok(Permitted::NeedsPermission);
        let (line, needs) = words.line("a@example.com", &refused);
        assert!(
            line.starts_with("Could not empty Trash for a@example.com: "),
            "{line}"
        );
        assert!(needs, "a refusal for want of permission asks for it");
        let failed = Ok(Permitted::Done(Emptied {
            deleted: 0,
            failed: 1,
            error: Some("server said no".into()),
            needs_permission: false,
        }));
        assert_eq!(
            words.line("a@example.com", &failed).0,
            "Could not empty Trash for a@example.com: server said no"
        );
    }
}
