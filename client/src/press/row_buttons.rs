//! Move to Trash and Flag on the row under the pointer.
//!
//! A click acts on that row alone, whatever is selected, and leaves the
//! selection and the open conversation as they are. Only when the row is
//! the open conversation and leaves the list does the window step on, as
//! it does for the toolbar's buttons.

use mailrs_domain::ThreadSummary;
use mailrs_sync::{Mailbox, TriageAction, outbox_id};

use super::Button;
use super::action::Action;
use super::triage::{Decision, Marks, decide};

/// One of the buttons a row shows under the pointer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowButton {
    Trash,
    /// Flags the row, or takes its flag off.
    Flag,
}

/// Which of its buttons a row shows under the pointer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RowButtons {
    pub trash: bool,
    pub flag: bool,
}

impl RowButtons {
    /// The press `button` stands for, or `None` when the row does not
    /// offer it.
    pub fn press(self, button: RowButton) -> Option<Button> {
        match button {
            RowButton::Trash if self.trash => Some(Button::Trash),
            RowButton::Flag if self.flag => Some(Button::ToggleStar),
            _ => None,
        }
    }
}

/// The buttons `row` shows in `mailbox`. Trash shows only where it moves
/// mail to the Trash, which Undo brings back: one click on a row is too
/// little to erase mail or call off a message waiting to go. A message
/// waiting to go takes no flag either.
pub fn offered(mailbox: &Mailbox, row: &ThreadSummary) -> RowButtons {
    if row.scheduled || outbox_id(&row.id).is_some() {
        return RowButtons::default();
    }
    let trash = decide(&Action::Trash, mailbox, Marks::from_row(row), true);
    RowButtons {
        trash: trash == Some(Decision::Triage(TriageAction::Trash)),
        flag: true,
    }
}

#[cfg(test)]
mod tests {
    use mailrs_domain::Folder;
    use mailrs_sync::mailbox::Standard;

    use super::*;

    fn row() -> ThreadSummary {
        ThreadSummary {
            account_id: 1,
            id: "a".into(),
            ..ThreadSummary::default()
        }
    }

    const BOTH: RowButtons = RowButtons {
        trash: true,
        flag: true,
    };
    const FLAG: RowButtons = RowButtons {
        trash: false,
        flag: true,
    };

    #[test]
    fn trash_shows_only_where_it_moves_mail_to_the_trash() {
        let folder = |folder| Mailbox::Folder {
            account_id: None,
            folder,
        };
        for (mailbox, buttons) in [
            (Mailbox::Unified(Standard::Inbox), BOTH),
            (folder(Folder::Archive), BOTH),
            (folder(Folder::Trash), FLAG),
            (Mailbox::Reminders, FLAG),
            (Mailbox::FollowUp, FLAG),
        ] {
            assert_eq!(offered(&mailbox, &row()), buttons, "{mailbox:?}");
        }
    }

    #[test]
    fn a_message_waiting_to_go_shows_no_buttons() {
        let scheduled = ThreadSummary {
            scheduled: true,
            ..row()
        };
        let queued = ThreadSummary {
            id: mailrs_sync::mailbox::outbox_row(1),
            ..row()
        };
        assert_eq!(
            offered(&Mailbox::Scheduled, &scheduled),
            RowButtons::default()
        );
        assert_eq!(offered(&Mailbox::Outbox, &queued), RowButtons::default());
    }

    #[test]
    fn a_button_the_row_does_not_offer_presses_nothing() {
        assert_eq!(BOTH.press(RowButton::Trash), Some(Button::Trash));
        assert_eq!(FLAG.press(RowButton::Flag), Some(Button::ToggleStar));
        assert_eq!(FLAG.press(RowButton::Trash), None);
        assert_eq!(RowButtons::default().press(RowButton::Flag), None);
    }
}
