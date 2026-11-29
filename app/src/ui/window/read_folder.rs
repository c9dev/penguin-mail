//! Mark All as Read from a sidebar row's menu: every unread message of one
//! folder, or of the same folder in every account, as one Undo.

use super::*;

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
                win.read_folder(account, set);
            }
        });
        self.actions.add_action(&action);
    }

    fn read_folder(self: &Rc<Self>, account: Option<AccountId>, set: mailrs_domain::MailSet) {
        let folders: Vec<_> = self
            .mail_accounts()
            .into_iter()
            .filter(|a| account.is_none_or(|id| id == a.id))
            .map(|a| (a.id, set.clone()))
            .collect();
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            let read = this.core.read_folders(folders).await;
            if read.read > 0 {
                this.inboxes_read();
                this.announce_done(
                    fill_plural(
                        "Marked {count} message as read",
                        "Marked {count} messages as read",
                        read.read,
                        &[("count", &read.read.to_string())],
                    ),
                    read.recorded,
                );
            }
            for (account, error) in &read.failed {
                tracing::warn!(account, error, "could not mark all mail in a folder read");
            }
            if let Some((_, reason)) = read.failed.first() {
                this.toast(&fill(
                    &gettext("Could not mark all mail as read: {reason}"),
                    &[("reason", reason)],
                ));
            } else if read.read == 0 {
                this.toast(&gettext("No unread messages"));
            }
        });
    }
}
