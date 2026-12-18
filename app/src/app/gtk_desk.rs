//! What the new-mail notification flow asks of the GTK app: its settings,
//! the conversation on screen, and the desktop's notifications.

use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};

use mailrs_client::core::Core;
use mailrs_client::notify::Notice;
use mailrs_client::notify::run::{Desk, Reads};
use mailrs_client::settings::Settings;
use mailrs_domain::{AccountId, MessageMeta, Target};

use super::App;

pub(super) struct GtkDesk {
    app: Weak<App>,
    pub(super) reads: Reads,
}

impl GtkDesk {
    pub(super) fn new(app: Weak<App>, core: Rc<Core>) -> Self {
        GtkDesk {
            app,
            reads: Reads(core),
        }
    }
}

impl Desk for GtkDesk {
    fn on(&self) -> bool {
        self.app
            .upgrade()
            .is_some_and(|app| !app.core.demo && app.settings().notifications)
    }

    fn settings(&self) -> Settings {
        self.app
            .upgrade()
            .map(|app| app.settings())
            .unwrap_or_default()
    }

    fn viewed(&self) -> Vec<Target> {
        self.app
            .upgrade()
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
            app.notifications.mail(token, notice);
        }
    }

    fn withdraw(&self, token: &str) {
        if let Some(app) = self.app.upgrade() {
            app.notifications.withdraw(token);
        }
    }
}
