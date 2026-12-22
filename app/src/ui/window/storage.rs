//! The notice for an account whose server is nearly full. Review Storage
//! opens Preferences on the Accounts page, where each account shows its space on the server, and takes the
//! notice down until the account's level changes: one dismissed while
//! nearly full comes back once the account is full, and the other way
//! round. That dismissal is kept in the settings, so a restart does not
//! bring it back. Hide covers the rest, until the next launch.

use std::rc::Rc;

use mailrs_domain::translate::{fill, gettext};
use mailrs_sync::Storage;

use super::MainWindow;
use crate::ui::notices;
use mailrs_client::settings::Change;

/// What the notice says about `address`, or `None` while it has room.
pub(super) fn banner_line(address: &str, storage: Storage) -> Option<String> {
    if !storage.past_warning() {
        return None;
    }
    Some(if storage.full() {
        fill(
            &gettext("{address} is full and may refuse new mail"),
            &[("address", address)],
        )
    } else {
        fill(
            &gettext("{address} is {percent}% full"),
            &[
                ("address", address),
                ("percent", &storage.percent().to_string()),
            ],
        )
    })
}

/// Whether a notice the person took down stays down. `when_full` says
/// whether the account was full then. Any other level is new news: full
/// after nearly full, nearly full again after full, or room again.
pub(super) fn stays_dismissed(when_full: bool, storage: Storage) -> bool {
    storage.past_warning() && storage.full() == when_full
}

impl MainWindow {
    /// Puts up a notice for each account past its warning that the person
    /// has not taken down for good, and takes down the rest. Hide lasts
    /// until the next launch or the next level, which `Items` keeps.
    pub(super) fn rebuild_storage_banners(self: &Rc<Self>) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let storage = app.storage();
        let dismissed = app.settings().storage_dismissed;
        let mut lapsed = Vec::new();
        let mut wanted = Vec::new();
        for account in app.accounts() {
            let Some(space) = storage.get(&account.id).copied() else {
                continue;
            };
            match dismissed.get(&account.email.to_lowercase()) {
                Some(&full) if stays_dismissed(full, space) => continue,
                Some(_) => lapsed.push(account.email.clone()),
                None => {}
            }
            if let Some(line) = banner_line(&account.email, space) {
                wanted.push(notices::Item::storage(
                    account.id,
                    &account.email,
                    &line,
                    space.full(),
                ));
            }
        }
        for account in lapsed {
            app.change_settings(Change::StorageDismissed {
                account,
                full: None,
            });
        }
        self.notices
            .borrow_mut()
            .replace_group(|k| matches!(k, notices::Kind::Storage(_)), wanted);
        self.redraw_notices();
    }
}

#[cfg(test)]
mod tests {
    use mailrs_sync::Storage;

    use super::{banner_line, stays_dismissed};

    fn used(used: u64) -> Storage {
        Storage::new(used, 100, None).unwrap()
    }

    #[test]
    fn the_banner_waits_for_the_warning() {
        assert_eq!(banner_line("dana@fastmail.example", used(50)), None);
    }

    #[test]
    fn the_banner_says_how_full_past_the_warning() {
        assert_eq!(
            banner_line("dana.reyes@work.example", used(95)).as_deref(),
            Some("dana.reyes@work.example is 95% full")
        );
    }

    #[test]
    fn the_banner_takes_the_servers_own_warning_mark() {
        let storage = Storage::new(85, 100, Some(80)).unwrap();
        assert_eq!(
            banner_line("dana@fastmail.example", storage).as_deref(),
            Some("dana@fastmail.example is 85% full")
        );
    }

    #[test]
    fn the_banner_says_a_full_account_may_refuse_mail() {
        assert_eq!(
            banner_line("dana@home.example", used(100)).as_deref(),
            Some("dana@home.example is full and may refuse new mail")
        );
    }

    #[test]
    fn a_banner_dismissed_while_nearly_full_comes_back_once_full() {
        assert!(stays_dismissed(false, used(97)));
        assert!(!stays_dismissed(false, used(100)));
    }

    #[test]
    fn a_banner_dismissed_while_full_stays_down() {
        assert!(stays_dismissed(true, used(100)));
    }

    #[test]
    fn a_banner_dismissed_while_full_comes_back_at_the_next_level() {
        assert!(
            !stays_dismissed(true, used(97)),
            "full to nearly full is a new level"
        );
        assert!(
            !stays_dismissed(false, used(50)),
            "room again ends the dismissal"
        );
    }
}
