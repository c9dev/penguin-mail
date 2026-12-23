//! Move to Trash and Flag on the row under the pointer.
//!
//! A click acts on that row alone, whatever is selected, and leaves the
//! selection and the open conversation as they are. Only when the row is
//! the open conversation and leaves the list does the window step on, as
//! it does for the toolbar's buttons.

use std::rc::Rc;

use mailrs_domain::ThreadSummary;
use mailrs_sync::{TriageAction, outbox_id};

use super::MainWindow;
use super::press::{Button, Press, Scope};
use super::reach::Reach;
use super::triage::{Decision, Marks, decide};
use crate::ui::Mailbox;
use crate::ui::conversation::Action;
use crate::ui::thread_row::{RowButton, RowButtons};

/// The buttons `row` shows in `mailbox`. Trash shows only where it moves
/// mail to the Trash, which Undo brings back: one click on a row is too
/// little to erase mail or call off a message waiting to go. A message
/// waiting to go takes no flag either.
fn offered(mailbox: &Mailbox, row: &ThreadSummary) -> RowButtons {
    if row.scheduled || outbox_id(&row.id).is_some() {
        return RowButtons::default();
    }
    let trash = decide(&Action::Trash, mailbox, Marks::from_row(row), true);
    RowButtons {
        trash: trash == Some(Decision::Triage(TriageAction::Trash)),
        flag: true,
    }
}

impl MainWindow {
    pub(super) fn row_buttons(&self, row: &ThreadSummary) -> RowButtons {
        offered(&self.shown(), row)
    }

    pub(super) fn press_row(self: &Rc<Self>, row: &ThreadSummary, button: RowButton) {
        let offers = self.row_buttons(row);
        let button = match button {
            RowButton::Trash if offers.trash => Button::Trash,
            RowButton::Flag if offers.flag => Button::ToggleStar,
            _ => return,
        };
        let view = Rc::clone(&self.conversation);
        let reach = Reach::row(row, self.shown());
        // Several selected rows reach more than this one, so losing one
        // of them moves nothing on.
        let open = self.reach(&view).targets == reach.targets;
        self.press_on(&view, reach, Scope::Carried { open }, Press::Button(button));
    }
}

#[cfg(test)]
mod tests {
    use mailrs_domain::Folder;

    use super::*;
    use crate::ui::Standard;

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
}
