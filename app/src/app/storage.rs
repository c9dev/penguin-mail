//! Server-space reads outlive windows and publish each account's latest answer.

use std::rc::Rc;

use gtk::glib;
use mailrs_sync::Storage;

use super::App;
use crate::ui::window::Notice;
use mailrs_client::storage::{DEMO_FIRST_LOOK, FIRST_LOOK};
pub(super) use mailrs_client::storage::{CoreStorage, ServerSpace};
use mailrs_domain::AccountId;
use std::collections::HashMap;

impl App {
    pub(super) fn start_storage_checks(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        let first = if self.core.demo {
            DEMO_FIRST_LOOK
        } else {
            FIRST_LOOK
        };
        glib::spawn_future_local(self.storage.start(first, glib::timeout_future, move || {
            if let Some(app) = weak.upgrade() {
                app.tell_window(Notice::StorageChanged);
            }
        }));
    }

    /// How full each account's server said it was at the last successful read.
    pub fn storage(&self) -> HashMap<AccountId, Storage> {
        self.storage.snapshot()
    }
}
