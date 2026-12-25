//! Carrying out what a mail action leaves stale in the window, and moving
//! on from mail that has left the list. What is stale is
//! `mailrs_client::press::aftermath`.

use std::rc::Rc;

use mailrs_domain::Target;
use mailrs_sync::{History, MailAction, Outcome};

use super::MainWindow;
use crate::ui::conversation::ConversationView;
use mailrs_client::press::aftermath::{Aftermath, Cause, Flag, covers};

impl MainWindow {
    /// Steps past the mail `view` shows. The main window opens the row
    /// in the last navigation direction when enabled in preferences, and
    /// hides the conversation pane when the list has no other row. A
    /// conversation in a window of its own has nowhere to go, so the
    /// window closes.
    pub(super) fn move_on(self: &Rc<Self>, view: &ConversationView) {
        if view.detached() {
            return view.close_detached();
        }
        let follow_direction = self.settings_with(|s| s.follow_selection_direction);
        let next = self.list.neighbour_of_selected(follow_direction);
        self.conversation.leave();
        match next {
            Some(next) => self
                .list
                .select(next.account_id, &next.id, next.message_id.as_deref()),
            None => {
                self.list.unselect();
                self.nav.set_show_content(false);
            }
        }
    }

    /// Redraws what a mail action from the assistant or a notification
    /// changed.
    pub(super) fn mail_changed(self: &Rc<Self>, action: &MailAction, outcome: &Outcome) {
        self.in_flight.forget_newest();
        self.after_mail(Cause::Did(action, History::Record), outcome, None);
    }

    /// Brings the window in line after the tray marked every inbox read.
    /// The store's change events redraw what the store lists; a listing
    /// the server answered asks again.
    pub(super) fn inboxes_read(self: &Rc<Self>) {
        if self.shown().is_remote() {
            self.core.forget_remote();
            self.listing.reload_remote();
            self.refresh_counts();
        }
    }

    /// Brings the window back in line after `cause`. `view` is the
    /// conversation the action was taken from, when there was one.
    pub(super) fn after_mail(
        self: &Rc<Self>,
        cause: Cause,
        outcome: &Outcome,
        view: Option<&ConversationView>,
    ) {
        let after = Aftermath::of(cause, &self.shown(), outcome);
        let done = &outcome.done;
        if after.move_on
            && let Some(view) = view
            && (view.detached() || self.selection_among(done))
        {
            self.move_on(view);
        }
        if after.drop_rows {
            self.list
                .retain(|row| !done.iter().any(|target| covers(target, row)));
        }
        if after.read {
            self.list.show_read(done);
        }
        if after.prune {
            self.listing.prune(done.to_vec());
        }
        if after.relist_remote {
            self.core.forget_remote();
            self.listing.reload_remote();
        }
        if after.refresh {
            self.listing.everything();
        }
        if after.counts {
            self.refresh_counts();
        }
        match after.flag {
            Flag::Keep => {}
            Flag::Paint(color) => {
                for view in self.views() {
                    if view.read(|o| o.among(done)) == Some(true) {
                        view.set_flag_color(color);
                    }
                }
            }
            Flag::Reread => self.refresh_flag_color(),
        }
        if after.reminders {
            self.reminders_changed();
        }
        if after.follow_ups {
            self.follow_ups_changed();
        }
    }

    /// Whether a selected row is among `done`. The reader may have moved
    /// to other mail while Gmail answered, and then there is nothing to
    /// step past.
    fn selection_among(&self, done: &[Target]) -> bool {
        self.list
            .selected_rows()
            .iter()
            .any(|row| done.iter().any(|target| covers(target, row)))
    }
}
