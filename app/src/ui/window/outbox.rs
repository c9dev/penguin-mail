//! The Outbox mailbox: what a person does with a message that has not
//! gone out. Edit reopens the composer on the draft the outbox kept, Send
//! Now skips the rest of its wait, and Delete drops it, as the Delete key
//! does. The three actions are off everywhere else, which keeps them out
//! of the row menu of ordinary mail.
//!
//! They act on what their view reaches, as the mail buttons do: the
//! selected rows in the main window, and the one message in a window of
//! its own opened from the Outbox.

use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};
use mailrs_sync::{Posted, outbox_id};

use super::MainWindow;
use crate::ui::conversation::ConversationView;
use mailrs_client::compose::Draft;
use mailrs_domain::Target;
use mailrs_domain::translate::gettext;

/// What one of the Outbox's actions runs.
struct OutboxAction(fn(&Rc<MainWindow>, &Rc<ConversationView>));

impl MainWindow {
    /// Adds the Outbox's actions to `group`, acting on what `view`
    /// reaches. The main window's start off and follow the mailbox on
    /// screen through [`MainWindow::follow_outbox`]. A window of its own
    /// keeps the mailbox it was opened from, so its actions are on for
    /// good when that was the Outbox.
    pub(super) fn install_outbox_actions(
        self: &Rc<Self>,
        group: &gio::SimpleActionGroup,
        view: &Rc<ConversationView>,
    ) {
        let each = [
            OutboxAction(MainWindow::send_queued),
            OutboxAction(MainWindow::edit_queued),
            OutboxAction(MainWindow::drop_queued),
        ];
        let on = view.detached() && super::gates::outbox(&self.mailbox_of(view));
        for (name, OutboxAction(run)) in super::gates::OUTBOX.into_iter().zip(each) {
            let action = gio::SimpleAction::new(name, None);
            action.set_enabled(on);
            let (win, target) = (Rc::downgrade(self), Rc::downgrade(view));
            action.connect_activate(move |_, _| {
                if let (Some(win), Some(view)) = (win.upgrade(), target.upgrade()) {
                    run(&win, &view);
                }
            });
            group.add_action(&action);
        }
    }

    /// The waiting messages an action on `view` reaches.
    fn queued_in(&self, view: &ConversationView) -> Vec<i64> {
        self.reach(view)
            .targets
            .iter()
            .filter_map(|target| outbox_id(&target.thread_id))
            .collect()
    }

    /// The conversation `view` shows, to hand to [`Self::left_queue`]
    /// before an await.
    pub(super) fn shown_in(view: &ConversationView) -> Option<Target> {
        view.read(|open| open.target())
    }

    /// Puts away what `view` showed (`was`, noted before the wait) once it
    /// has left the queue. A window of its own has nothing else to show,
    /// so it closes. The main view is left alone when the person has
    /// opened something else since.
    pub(super) fn left_queue(&self, view: &ConversationView, was: &Option<Target>) {
        match view.detached() {
            true => view.close_detached(),
            false if was.as_ref().is_none_or(|t| self.conversation.is_showing(t)) => {
                self.conversation.leave()
            }
            false => {}
        }
    }

    /// Sends the waiting messages now rather than at the end of their wait.
    fn send_queued(self: &Rc<Self>, view: &Rc<ConversationView>) {
        let waiting = self.queued_in(view);
        if waiting.is_empty() {
            return;
        }
        let (this, view) = (Rc::clone(self), Rc::clone(view));
        let was = Self::shown_in(&view);
        glib::spawn_future_local(async move {
            for id in waiting {
                // Read before it goes, since a sent message leaves the
                // outbox: its draft names who to offer to save.
                let outbox = this.core.outbox();
                let message = this.core.call(async move { outbox.find(id).await }).await;
                let outbox = this.core.outbox();
                let posted = this
                    .core
                    .call(async move { outbox.send_one(id).await })
                    .await;
                match posted {
                    Ok(Posted::Sent(_)) => match message {
                        Ok(Some(message)) => this.sent(
                            gettext("Message sent"),
                            message.account_id,
                            mailrs_client::contacts::queued_recipients(&message),
                        ),
                        _ => this.toast(&gettext("Message sent")),
                    },
                    Ok(Posted::Waiting(_)) => {
                        this.toast(&gettext("Still not sent. It stays in the Outbox."))
                    }
                    // Another try sent it first.
                    Ok(Posted::Gone) => this.toast(&gettext("That message is no longer waiting.")),
                    Ok(Posted::Refused(problem)) => {
                        this.failed(&gettext("Not sent: {reason}"), &problem)
                    }
                    Err(err) => this.failed(&gettext("Not sent: {reason}"), &err),
                }
            }
            this.left_queue(&view, &was);
            this.scheduled_changed();
        });
    }

    /// Opens the waiting message in a composer and takes it out of the
    /// outbox, so the writer decides again when it goes.
    fn edit_queued(self: &Rc<Self>, view: &Rc<ConversationView>) {
        let Some(id) = self.queued_in(view).first().copied() else {
            return;
        };
        let (this, view) = (Rc::clone(self), Rc::clone(view));
        let was = Self::shown_in(&view);
        glib::spawn_future_local(async move {
            let outbox = this.core.outbox();
            let found = this.core.call(async move { outbox.find(id).await }).await;
            let Ok(Some(message)) = found else {
                return this.toast(&gettext("That message is no longer waiting."));
            };
            // An encrypted message is stored without its text, which stays
            // out of the file in the clear, so it cannot be opened again.
            if message.composer.is_empty() {
                return this.toast(&gettext(
                    "This message is encrypted, so it can be sent or deleted, but not edited.",
                ));
            }
            let Ok(draft) = serde_json::from_str::<Draft>(&message.composer) else {
                return this.toast(&gettext(
                    "Penguin Mail cannot reopen this message. Send it as it is.",
                ));
            };
            let outbox = this.core.outbox();
            if let Err(err) = this
                .core
                .call(async move { outbox.take_for_edit(id).await })
                .await
            {
                return this.failed(&gettext("Could not open it: {reason}"), &err);
            }
            this.left_queue(&view, &was);
            this.scheduled_changed();
            this.open_unsent(draft);
        });
    }

    /// Drops the waiting messages. Nothing goes out and nothing is kept.
    pub(super) fn drop_queued(self: &Rc<Self>, view: &Rc<ConversationView>) {
        let waiting = self.queued_in(view);
        if waiting.is_empty() {
            return;
        }
        let (this, view) = (Rc::clone(self), Rc::clone(view));
        let was = Self::shown_in(&view);
        glib::spawn_future_local(async move {
            let count = waiting.len();
            for id in waiting {
                let outbox = this.core.outbox();
                if let Err(err) = this
                    .core
                    .call(async move { outbox.drop_one(id).await })
                    .await
                {
                    return this.failed(&gettext("Could not delete: {reason}"), &err);
                }
            }
            this.left_queue(&view, &was);
            this.scheduled_changed();
            this.toast(&if count == 1 {
                gettext("Deleted. It will not be sent.")
            } else {
                gettext("Deleted. They will not be sent.")
            });
        });
    }
}
