//! What the toast says after a mail action and after its Undo.
//!
//! The words depend on the action and how much it changed, never on the
//! window, so the GTK window and the Mac app word their toasts from here.

use mailrs_domain::FlagColor;
use mailrs_domain::translate::{fill, fill_plural, gettext};
use mailrs_sync::{MailAction, TriageAction, Undone};

/// The colour a flag toast names.
fn flagged(color: FlagColor) -> String {
    match color {
        FlagColor::Red => gettext("Flagged red"),
        FlagColor::Orange => gettext("Flagged orange"),
        FlagColor::Yellow => gettext("Flagged yellow"),
        FlagColor::Green => gettext("Flagged green"),
        FlagColor::Blue => gettext("Flagged blue"),
        FlagColor::Purple => gettext("Flagged purple"),
        FlagColor::Gray => gettext("Flagged gray"),
    }
}

/// The toast after an action, or `None` when the change speaks for itself.
pub fn done(action: &MailAction, count: usize, threaded: bool) -> Option<String> {
    let number = count.to_string();
    let values = [("count", number.as_str())];
    let action = match action {
        MailAction::Triage(action) => action,
        MailAction::Flag(color) => return color.map(flagged),
        MailAction::Label { .. } => return Some(gettext("Labels changed")),
        MailAction::Mute { muted } => {
            return Some(match (*muted, count > 1, threaded) {
                (true, false, _) => gettext("Muted"),
                (false, false, _) => gettext("Unmuted"),
                (true, true, true) => fill_plural(
                    "Muted {count} conversation",
                    "Muted {count} conversations",
                    count,
                    &values,
                ),
                (true, true, false) => fill_plural(
                    "Muted {count} message",
                    "Muted {count} messages",
                    count,
                    &values,
                ),
                (false, true, true) => fill_plural(
                    "Unmuted {count} conversation",
                    "Unmuted {count} conversations",
                    count,
                    &values,
                ),
                (false, true, false) => fill_plural(
                    "Unmuted {count} message",
                    "Unmuted {count} messages",
                    count,
                    &values,
                ),
            });
        }
        MailAction::Remind { .. } | MailAction::CancelReminder => return None,
        // The drop's own words name the mailbox it carried the mail to.
        MailAction::MoveTo { .. } => return None,
        MailAction::DismissFollowUp => {
            return Some(fill_plural(
                "Dismissed {count} follow-up",
                "Dismissed {count} follow-ups",
                count,
                &values,
            ));
        }
    };
    let many = count > 1;
    Some(match (action, many, threaded) {
        (TriageAction::Archive, false, _) => gettext("Archived"),
        (TriageAction::Archive, true, true) => fill_plural(
            "Archived {count} conversation",
            "Archived {count} conversations",
            count,
            &values,
        ),
        (TriageAction::Archive, true, false) => fill_plural(
            "Archived {count} message",
            "Archived {count} messages",
            count,
            &values,
        ),
        (TriageAction::Trash, false, _) => gettext("Moved to Trash"),
        (TriageAction::Trash, true, true) => fill_plural(
            "Moved {count} conversation to Trash",
            "Moved {count} conversations to Trash",
            count,
            &values,
        ),
        (TriageAction::Trash, true, false) => fill_plural(
            "Moved {count} message to Trash",
            "Moved {count} messages to Trash",
            count,
            &values,
        ),
        (TriageAction::Junk, false, _) => gettext("Marked as junk"),
        (TriageAction::Junk, true, true) => fill_plural(
            "Marked {count} conversation as junk",
            "Marked {count} conversations as junk",
            count,
            &values,
        ),
        (TriageAction::Junk, true, false) => fill_plural(
            "Marked {count} message as junk",
            "Marked {count} messages as junk",
            count,
            &values,
        ),
        (TriageAction::Untrash | TriageAction::NotJunk, false, _) => gettext("Moved to the Inbox"),
        (TriageAction::Untrash | TriageAction::NotJunk, true, true) => fill_plural(
            "Moved {count} conversation to the Inbox",
            "Moved {count} conversations to the Inbox",
            count,
            &values,
        ),
        (TriageAction::Untrash | TriageAction::NotJunk, true, false) => fill_plural(
            "Moved {count} message to the Inbox",
            "Moved {count} messages to the Inbox",
            count,
            &values,
        ),
        (
            TriageAction::AddLabel(_) | TriageAction::RemoveLabel(_) | TriageAction::Relabel { .. },
            ..,
        ) => gettext("Labels changed"),
        _ => return None,
    })
}

/// The toast after an undo: what it took back, or why it could not.
/// `undone` is `None` when there was nothing left to undo.
pub fn undone(undone: Option<&Undone>) -> String {
    let Some(undone) = undone else {
        return gettext("Nothing to undo");
    };
    match undone.outcome.first_error() {
        Some(error) => error.to_string(),
        None => fill(&gettext("{action} undone"), &[("action", &undone.words)]),
    }
}

/// The toast after erasing.
pub fn deleted_forever(count: usize, threaded: bool) -> String {
    let number = count.to_string();
    let values = [("count", number.as_str())];
    match (threaded, count) {
        (_, 1) => gettext("Deleted forever"),
        (true, _) => fill_plural(
            "Deleted {count} conversation forever",
            "Deleted {count} conversations forever",
            count,
            &values,
        ),
        (false, _) => fill_plural(
            "Deleted {count} message forever",
            "Deleted {count} messages forever",
            count,
            &values,
        ),
    }
}

/// The toast after adding or removing a VIP.
pub fn vip_changed(added: bool, who: &str) -> String {
    match added {
        true => fill(&gettext("Added {person} to VIPs"), &[("person", who)]),
        false => fill(&gettext("Removed {person} from VIPs"), &[("person", who)]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mute_toast_counts_the_conversations_it_covers() {
        let toast = |muted, count| done(&MailAction::Mute { muted }, count, true);
        assert_eq!(toast(true, 1).as_deref(), Some("Muted"));
        assert_eq!(toast(true, 3).as_deref(), Some("Muted 3 conversations"));
        assert_eq!(toast(false, 1).as_deref(), Some("Unmuted"));
        assert_eq!(toast(false, 2).as_deref(), Some("Unmuted 2 conversations"));
    }

    #[test]
    fn erasing_says_how_much_went() {
        assert_eq!(deleted_forever(1, true), "Deleted forever");
        assert_eq!(deleted_forever(3, true), "Deleted 3 conversations forever");
        assert_eq!(deleted_forever(2, false), "Deleted 2 messages forever");
    }

    #[test]
    fn a_vip_toast_names_the_person() {
        assert_eq!(vip_changed(true, "Ann"), "Added Ann to VIPs");
        assert_eq!(vip_changed(false, "Ann"), "Removed Ann from VIPs");
    }
}
