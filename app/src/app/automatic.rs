//! Message actions that new mail runs. The queue and its rules are
//! `mailrs_client::message_actions::new_mail`; this gives it the GTK
//! app's settings, its toasts and its main loop.

use std::rc::{Rc, Weak};

use futures::future::LocalBoxFuture;
use gtk::glib;
use mailrs_client::message_actions::MessageAction;
use mailrs_client::message_actions::new_mail::{Host, NewMail};

use super::App;

pub(super) type Automatic = Rc<NewMail<GtkHost>>;

pub(super) struct GtkHost(Weak<App>);

impl GtkHost {
    pub(super) fn new(app: Weak<App>) -> Self {
        GtkHost(app)
    }
}

impl Host for GtkHost {
    fn actions(&self) -> Vec<MessageAction> {
        self.0
            .upgrade()
            .map(|app| app.settings_with(|s| s.message_actions.clone()))
            .unwrap_or_default()
    }

    /// In the window when there is one; from the tray nobody would read it.
    fn say(&self, words: &str) {
        if let Some(window) = self.0.upgrade().and_then(|app| app.window()) {
            window.toast(words);
        }
    }

    fn spawn(&self, work: LocalBoxFuture<'static, ()>) {
        glib::spawn_future_local(work);
    }
}

impl App {
    /// For the demo, which gets no new mail: treats the messages
    /// `message_ids` names as just arrived, as a new-mail event does.
    pub(crate) fn demo_new_mail(self: &Rc<Self>, message_ids: &[String]) {
        if !self.core.demo {
            return;
        }
        for account in self.mail_accounts() {
            self.after_rules(account.id, message_ids.to_vec());
        }
    }
}
