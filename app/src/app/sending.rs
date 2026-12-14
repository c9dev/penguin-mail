//! The GTK half of sending. `mailrs_client::sending::Sending` builds the
//! message, waits out the Undo Send delay and empties the outbox; this
//! gives it the GLib main loop to wait on, the person's settings, and the
//! window and composers to speak through.

use std::rc::{Rc, Weak};
use std::time::Duration;

use futures::future::{FutureExt, LocalBoxFuture};
use gtk::glib;
use mailrs_domain::{AccountId, MessageMeta};

use super::{App, Signature};
use crate::ui::window::Notice;
use mailrs_client::compose::{Built, Draft, SendWhen};
use mailrs_client::sending::{Clock, HeldId, SendNotices, SendSettings, Sending, Sent, Went};
use mailrs_client::unsubscribe::RequestSent;

/// The GLib main loop as sending's clock.
pub(crate) struct GlibClock;

impl Clock for GlibClock {
    fn sleep(&self, d: Duration) -> LocalBoxFuture<'static, ()> {
        // Whole seconds wake on GLib's seconds timer, which batches
        // wakeups, as the Undo delay and the scheduler always have.
        match (d.subsec_nanos(), u32::try_from(d.as_secs())) {
            (0, Ok(seconds)) => glib::timeout_future_seconds(seconds).boxed_local(),
            _ => glib::timeout_future(d).boxed_local(),
        }
    }

    fn spawn(&self, work: LocalBoxFuture<'static, ()>) {
        glib::spawn_future_local(work);
    }
}

/// The app's settings, window and composers, as sending sees them.
pub(super) struct AppSide(pub(super) Weak<App>);

impl SendSettings for AppSide {
    fn undo_delay(&self) -> Duration {
        let seconds = self
            .0
            .upgrade()
            .map_or(0, |app| app.settings().undo_send.seconds());
        Duration::from_secs(seconds.into())
    }

    fn signed(&self, draft: Draft) -> Draft {
        match self.0.upgrade() {
            Some(app) => app.signed_when(draft, Signature::Add),
            None => draft,
        }
    }
}

impl SendNotices for AppSide {
    fn undo_offered(&self, held: HeldId, delay: Duration) -> bool {
        let Some(window) = self.0.upgrade().and_then(|app| app.window()) else {
            return false;
        };
        let app = Weak::clone(&self.0);
        window.notice(Notice::UndoSend {
            seconds: u32::try_from(delay.as_secs()).unwrap_or(u32::MAX),
            undo: Box::new(move || {
                if let Some(app) = app.upgrade() {
                    app.sending.undo(held);
                }
            }),
        });
        true
    }

    fn reopen(&self, draft: Draft, problem: Option<&str>) {
        let Some(app) = self.0.upgrade() else { return };
        if let Some(composer) = app.open_composer(draft, Signature::AsWritten) {
            composer.mark_unsaved();
            if let Some(problem) = problem {
                composer.toast(problem);
            }
        }
    }

    fn sent(&self, sent: Sent) {
        let Some(app) = self.0.upgrade() else { return };
        // The person just wrote to these addresses, so the suggestions
        // should offer them next time.
        if sent.went == Went::Now {
            app.contacts_stale.set(true);
        }
        app.tell_window(Notice::Sent {
            said: sent.said,
            account_id: sent.account_id,
            recipients: sent.recipients,
        });
    }

    /// A native composer's message went: its recipients belong in the
    /// suggestions as much as those of a message sent from GTK.
    fn sent_elsewhere(&self, sent: &Sent) {
        if sent.went == Went::Now
            && let Some(app) = self.0.upgrade()
        {
            app.contacts_stale.set(true);
        }
    }

    fn toast(&self, text: &str) {
        if let Some(app) = self.0.upgrade() {
            app.tell_window(Notice::Toast(text.to_string()));
        }
    }

    fn outbox_changed(&self) {
        if let Some(app) = self.0.upgrade() {
            app.tell_window(Notice::OutboxChanged);
        }
    }

    fn reminders_returned(&self, newest: Vec<MessageMeta>) {
        let Some(app) = self.0.upgrade() else { return };
        let settings = app.settings();
        if settings.notifications {
            for message in newest {
                app.announce_mail(vec![message], &settings, &Default::default());
            }
        }
    }
}

impl App {
    /// Sending as `app` set it up, on GTK's main loop.
    pub(super) fn new_sending(
        core: &Rc<mailrs_client::core::Core>,
        app: &Weak<App>,
    ) -> Rc<Sending> {
        let side = Rc::new(AppSide(Weak::clone(app)));
        Sending::new(
            Rc::clone(core),
            Rc::new(GlibClock),
            Rc::clone(&side) as Rc<dyn SendSettings>,
            side,
        )
    }

    /// Sends `draft`: now, after the Undo delay, or at a scheduled time.
    pub fn send(self: &Rc<Self>, draft: Draft, when: SendWhen, signature: Signature) {
        self.sending.send(draft, when, signature);
    }

    /// Sends a message a composer finished and built, as it was written.
    pub fn send_built(self: &Rc<Self>, draft: Draft, built: Built, when: SendWhen) {
        self.sending.send_built(draft, built, when);
    }

    /// Sends a request the person never wrote, the mail that leaves a
    /// mailing list, from `from` when it is one of the account's
    /// addresses. See `Sending::send_request`.
    pub async fn send_request(
        self: &Rc<Self>,
        account_id: AccountId,
        from: &str,
        to: &str,
        subject: String,
        body: String,
    ) -> Result<RequestSent, String> {
        let mut draft = self.blank_draft(account_id);
        // The list knows the person by the address it writes to, and a
        // request from another of their addresses may not match anyone
        // on it.
        let alias = self.identities().into_iter().find(|identity| {
            identity.account_id == account_id && identity.address.email.eq_ignore_ascii_case(from)
        });
        if let Some(identity) = alias {
            draft.from = identity.address;
        }
        let sending = Rc::clone(&self.sending);
        sending.send_request(draft, to, subject, body).await
    }

    /// Checks for due messages every half minute.
    pub(super) fn start_scheduler(self: &Rc<Self>) {
        self.sending.start_scheduler();
    }

    /// Tries the outbox again without waiting out the rest of an interval,
    /// which is what the network coming back calls for.
    pub(super) fn wake_outbox(self: &Rc<Self>) {
        self.sending.wake_outbox();
    }

    /// Whether a message still waits out its Undo Send delay.
    pub(super) fn sending_held(&self) -> bool {
        self.sending.holding() > 0
    }
}
