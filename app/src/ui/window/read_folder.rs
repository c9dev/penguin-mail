//! Mark All as Read from a sidebar row's menu: every unread message of one
//! folder, or of the same folder in every account, as one Undo.

use super::*;
use mailrs_client::sidebar::customize;

impl MainWindow {
    pub(super) fn install_read_folder(self: &Rc<Self>) {
        let action = gio::SimpleAction::new(
            "folder-read",
            Some(&glib::VariantType::new("(mxs)").expect("valid type")),
        );
        let weak = Rc::downgrade(self);
        action.connect_activate(move |_, parameter| {
            let Some((account, token)) =
                parameter.and_then(|p| p.get::<(Option<AccountId>, String)>())
            else {
                return;
            };
            if let (Some(win), Some(set)) = (weak.upgrade(), crate::ui::sidebar::folder_of(&token))
            {
                win.read_folder(account, token, set);
            }
        });
        self.actions.add_action(&action);
    }

    /// Mute Notifications and Unmute Notifications on an account's Inbox row.
    pub(super) fn install_inbox_mute(self: &Rc<Self>) {
        let action = gio::SimpleAction::new(
            "inbox-mute",
            Some(&glib::VariantType::new("(xb)").expect("valid type")),
        );
        let weak = Rc::downgrade(self);
        action.connect_activate(move |_, parameter| {
            let Some((account, muted)) = parameter.and_then(|p| p.get::<(AccountId, bool)>())
            else {
                return;
            };
            if let Some(app) = weak.upgrade().and_then(|win| win.app.upgrade()) {
                app.change_settings(Change::InboxMuted { account, muted });
            }
        });
        self.actions.add_action(&action);
    }

    /// Add to Favorites and Remove from Favorites on a sidebar row.
    pub(super) fn install_favorite(self: &Rc<Self>) {
        let action = gio::SimpleAction::new(
            "favorite",
            Some(&glib::VariantType::new("(sb)").expect("valid type")),
        );
        let weak = Rc::downgrade(self);
        action.connect_activate(move |_, parameter| {
            let Some((key, add)) = parameter.and_then(|p| p.get::<(String, bool)>()) else {
                return;
            };
            let Some(win) = weak.upgrade() else { return };
            let change = customize::set_favorite(&win.settings(), &key, add);
            if let (Some(app), Some(change)) = (win.app.upgrade(), change) {
                app.change_settings(change);
            }
        });
        self.actions.add_action(&action);
    }

    fn read_folder(
        self: &Rc<Self>,
        account: Option<AccountId>,
        token: String,
        set: mailrs_domain::MailSet,
    ) {
        // A second click while the first run goes would start a second run
        // and a second Undo entry.
        if !self.reading.borrow_mut().insert((account, token.clone())) {
            return;
        }
        let folders: Vec<_> = self
            .mail_accounts()
            .into_iter()
            .filter(|a| account.is_none_or(|id| id == a.id))
            .map(|a| (a.id, set.clone()))
            .collect();
        // Held until the run ends, since a large folder takes minutes.
        let working = adw::Toast::builder()
            .title(toast_title(&gettext("Marking as read…")))
            .timeout(0)
            .build();
        self.toast_overlay().add_toast(working.clone());
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            let read = this.core.read_folders(folders).await;
            working.dismiss();
            this.reading.borrow_mut().remove(&(account, token));
            for (account, error) in &read.failed {
                tracing::warn!(account, error, "could not mark all mail in a folder read");
            }
            let failure = read.failed.first().map(|(_, reason)| {
                fill(
                    &gettext("Could not mark all mail as read: {reason}"),
                    &[("reason", reason)],
                )
            });
            if read.read > 0 {
                this.inboxes_read();
                let marked = fill_plural(
                    "Marked {count} message as read",
                    "Marked {count} messages as read",
                    read.read,
                    &[("count", &read.read.to_string())],
                );
                // One toast with the Undo button, so a later toast cannot
                // cover it.
                let message = match failure {
                    Some(failure) => fill(
                        &gettext("{marked}. {failure}"),
                        &[("marked", &marked), ("failure", &failure)],
                    ),
                    None => marked,
                };
                this.announce_done(message, read.recorded);
            } else if let Some(failure) = failure {
                this.toast(&failure);
            } else {
                this.toast(&gettext("No unread messages"));
            }
        });
    }
}
