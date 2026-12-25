//! The notice for an account whose server is nearly full. Review Storage
//! opens Preferences on the Accounts page, where each account shows its space on the server, and takes the
//! notice down until the account's level changes: one dismissed while
//! nearly full comes back once the account is full, and the other way
//! round. That dismissal is kept in the settings, so a restart does not
//! bring it back. Hide covers the rest, until the next launch. Which
//! accounts get a notice, and its words, are decided in
//! `mailrs_client::storage::bands`, which the Mac app shares.

use std::rc::Rc;

use super::MainWindow;
use crate::ui::notices;
use mailrs_client::settings::Change;
use mailrs_client::storage::bands::rebuild;

impl MainWindow {
    /// Puts up a notice for each account past its warning that the person
    /// has not taken down for good, and takes down the rest. Hide lasts
    /// until the next launch or the next level, which `Items` keeps.
    pub(super) fn rebuild_storage_banners(self: &Rc<Self>) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let rebuilt = rebuild(
            &app.accounts(),
            &app.storage(),
            &app.settings().storage_dismissed,
        );
        for account in rebuilt.lapsed {
            app.change_settings(Change::StorageDismissed {
                account,
                full: None,
            });
        }
        let wanted = rebuilt
            .bands
            .into_iter()
            .map(|band| notices::Item::storage(band.account, &band.email, &band.line, band.full))
            .collect();
        self.notices
            .borrow_mut()
            .replace_group(|k| matches!(k, notices::Kind::Storage(_)), wanted);
        self.redraw_notices();
    }
}
