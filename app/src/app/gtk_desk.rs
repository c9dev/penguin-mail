//! What the new-mail notification flow asks of the GTK app: its settings,
//! the conversation on screen, and the desktop's notifications.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};

use mailrs_client::core::Core;
use mailrs_client::lock;
use mailrs_client::notify::Notice;
use mailrs_client::notify::run::{Desk, Reads};
use mailrs_client::settings::Settings;
use mailrs_domain::{AccountId, MessageMeta, Target};

use super::App;

pub(super) struct GtkDesk {
    app: Weak<App>,
    pub(super) reads: Reads,
    /// The token of the one notice standing for the mail that came in while
    /// locked, which goes when its mail is read.
    locked_token: RefCell<String>,
}

impl GtkDesk {
    pub(super) fn new(app: Weak<App>, core: Rc<Core>) -> Self {
        GtkDesk {
            app,
            reads: Reads(core),
            locked_token: RefCell::default(),
        }
    }
}

impl Desk for GtkDesk {
    fn on(&self) -> bool {
        self.app
            .upgrade()
            .is_some_and(|app| !app.core.demo && app.settings().notifications)
    }

    fn locked(&self) -> bool {
        self.app.upgrade().is_some_and(|app| app.is_locked())
    }

    fn settings(&self) -> Settings {
        self.app
            .upgrade()
            .map(|app| app.settings())
            .unwrap_or_default()
    }

    fn viewed(&self) -> Vec<Target> {
        // Locked, nothing is on screen to make a notice a repeat.
        self.app
            .upgrade()
            .filter(|app| !app.is_locked())
            .and_then(|app| app.window())
            .and_then(|window| window.viewed())
            .into_iter()
            .collect()
    }

    async fn announced(
        &self,
        account_id: AccountId,
        ids: Vec<String>,
    ) -> Result<Vec<MessageMeta>, String> {
        self.reads.announced(account_id, ids).await
    }

    async fn previews(&self, targets: Vec<Target>, length: usize) -> HashMap<String, String> {
        self.reads.previews(targets, length).await
    }

    async fn code(&self, account_id: AccountId, message_id: String) -> Option<String> {
        self.reads.code(account_id, message_id).await
    }

    async fn unread_among(
        &self,
        account_id: AccountId,
        ids: Vec<String>,
    ) -> Result<HashSet<String>, String> {
        self.reads.unread_among(account_id, ids).await
    }

    async fn message(&self, account_id: AccountId, message_id: String) -> Option<MessageMeta> {
        self.reads.message(account_id, message_id).await
    }

    fn post(&self, token: &str, notice: &Notice) {
        if let Some(app) = self.app.upgrade() {
            let id = if app.is_locked() {
                self.locked_token.replace(token.to_string());
                lock::MAIL_NOTICE
            } else {
                token
            };
            app.notifications.mail(id, token, notice);
        }
    }

    fn withdraw(&self, token: &str) {
        if let Some(app) = self.app.upgrade() {
            if *self.locked_token.borrow() == token {
                app.notifications.withdraw(lock::MAIL_NOTICE);
            }
            app.notifications.withdraw(token);
        }
    }
}
