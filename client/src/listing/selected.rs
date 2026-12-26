//! What the reading pane says while several conversations are selected,
//! and what its buttons do.

use mailrs_domain::ThreadSummary;
use mailrs_domain::translate::{fill_plural, gettext};

/// The page for a multiple selection: its title, and what each of its
/// buttons does, which follows what the rows are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Many {
    pub title: String,
    pub any_unread: bool,
    pub all_flagged: bool,
    pub all_muted: bool,
    pub read_title: String,
    pub flag_title: String,
    pub mute_title: String,
}

/// `rows` as the selection's page words them. `threading` says a row
/// stands for a conversation and not a message.
pub fn many(rows: &[ThreadSummary], threading: bool) -> Many {
    let count = rows.len();
    let any_unread = rows.iter().any(|row| row.unread);
    let all_flagged = rows.iter().all(|row| row.starred);
    let all_muted = rows.iter().all(|row| row.muted);
    let values = [("count", count.to_string())];
    let values: Vec<(&str, &str)> = values.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let title = match threading {
        true => fill_plural(
            "{count} Conversation Selected",
            "{count} Conversations Selected",
            count,
            &values,
        ),
        false => fill_plural(
            "{count} Message Selected",
            "{count} Messages Selected",
            count,
            &values,
        ),
    };
    Many {
        title,
        any_unread,
        all_flagged,
        all_muted,
        read_title: if any_unread {
            gettext("Mark as Read")
        } else {
            gettext("Mark as Unread")
        },
        flag_title: if all_flagged {
            gettext("Unflag")
        } else {
            gettext("Flag")
        },
        mute_title: if all_muted {
            gettext("Unmute")
        } else {
            gettext("Mute")
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(unread: bool, starred: bool, muted: bool) -> ThreadSummary {
        ThreadSummary {
            unread,
            starred,
            muted,
            ..Default::default()
        }
    }

    #[test]
    fn three_selected_with_one_unread_offer_mark_as_read() {
        let rows = [
            row(true, false, false),
            row(false, false, false),
            row(false, false, false),
        ];
        let many = many(&rows, true);
        assert_eq!(many.title, "3 Conversations Selected");
        assert!(many.any_unread);
        assert_eq!(many.read_title, "Mark as Read");
        assert_eq!(many.flag_title, "Flag");
        assert_eq!(many.mute_title, "Mute");
    }

    #[test]
    fn all_read_flagged_and_muted_offer_the_opposites() {
        let rows = [row(false, true, true), row(false, true, true)];
        let many = many(&rows, false);
        assert_eq!(many.title, "2 Messages Selected");
        assert_eq!(many.read_title, "Mark as Unread");
        assert_eq!(many.flag_title, "Unflag");
        assert_eq!(many.mute_title, "Unmute");
        assert!(many.all_flagged && many.all_muted && !many.any_unread);
    }

    #[test]
    fn one_unflagged_row_keeps_the_flag_button_flagging() {
        let rows = [row(false, true, false), row(false, false, false)];
        let many = many(&rows, true);
        assert!(!many.all_flagged);
        assert_eq!(many.flag_title, "Flag");
    }
}
