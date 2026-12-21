//! The band above the message list for an account whose server is nearly
//! full. It shows in All Inboxes and in that account's own mailboxes,
//! nowhere else. Review Storage opens Settings on the Accounts pane, where
//! each account shows its space on the server, and takes the band down
//! until the account's level changes: one dismissed while nearly full comes
//! back once the account is full, and the other way round. That dismissal
//! is kept in the settings, so a restart does not bring it back. The close
//! button hides it until the next launch.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};

use mailrs_domain::translate::{fill, gettext};
use mailrs_domain::{Account, AccountId};
use mailrs_sync::Storage;
use mailrs_sync::mailbox::{Mailbox, Standard};

/// What the band says about `address`, or `None` while it has room.
pub fn banner_line(address: &str, storage: Storage) -> Option<String> {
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

/// Whether a band the person took down stays down. `when_full` says
/// whether the account was full then. Any other level is new news: full
/// after nearly full, nearly full again after full, or room again.
pub fn stays_dismissed(when_full: bool, storage: Storage) -> bool {
    storage.past_warning() && storage.full() == when_full
}

/// Whether the band for `account` shows over `mailbox`: All Inboxes and
/// the account's own mailboxes, but not a search, which is about what
/// was asked for.
pub fn shows_in(mailbox: &Mailbox, account: AccountId) -> bool {
    match mailbox {
        Mailbox::Unified(Standard::Inbox) => true,
        Mailbox::Search { .. } => false,
        _ => mailbox.account() == Some(account),
    }
}

/// Whether the account was full when its band last changed, and whether
/// the person closed the band at that level. Closing lasts until the next
/// launch or the next level, as Review Storage's dismissal does: a band
/// closed while nearly full comes back once the account is full, and the
/// other way round.
#[derive(Default)]
pub struct Level {
    full: Cell<bool>,
    closed: Cell<bool>,
}

impl Level {
    pub fn set_full(&self, full: bool) {
        if self.full.replace(full) != full {
            self.closed.set(false);
        }
    }

    pub fn close(&self) {
        self.closed.set(true);
    }

    /// Whether the account was full when the band last changed.
    pub fn full(&self) -> bool {
        self.full.get()
    }

    pub fn closed(&self) -> bool {
        self.closed.get()
    }
}

/// One account's band.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Band {
    pub account: AccountId,
    pub email: String,
    /// Whether the account is full, rather than nearly.
    pub full: bool,
    pub line: String,
}

/// The bands wanted now, and the dismissals that a new level ended.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Rebuilt {
    pub bands: Vec<Band>,
    /// Addresses whose saved dismissal no longer holds. The settings
    /// forget them, so the next level is news again.
    pub lapsed: Vec<String>,
}

/// A band for each account past its warning that the person has not taken
/// down. `found` is each server's last answer; `dismissed` is the
/// settings' record, by lower-case address, of whether the account was
/// full when the person reviewed it.
pub fn rebuild(
    accounts: &[Account],
    found: &HashMap<AccountId, Storage>,
    dismissed: &BTreeMap<String, bool>,
) -> Rebuilt {
    let mut rebuilt = Rebuilt::default();
    for account in accounts {
        let Some(space) = found.get(&account.id).copied() else {
            continue;
        };
        match dismissed.get(&account.email.to_lowercase()) {
            Some(&full) if stays_dismissed(full, space) => continue,
            Some(_) => rebuilt.lapsed.push(account.email.clone()),
            None => {}
        }
        if let Some(line) = banner_line(&account.email, space) {
            rebuilt.bands.push(Band {
                account: account.id,
                email: account.email.clone(),
                full: space.full(),
                line,
            });
        }
    }
    rebuilt
}

/// Which bands the person closed since the app started.
#[derive(Default)]
pub struct Bands {
    levels: RefCell<HashMap<AccountId, Level>>,
}

impl Bands {
    /// Takes in the bands wanted now: an account that has none forgets
    /// its close, and one whose level changed has its band back.
    pub fn set(&self, bands: &[Band]) {
        let mut levels = self.levels.borrow_mut();
        levels.retain(|id, _| bands.iter().any(|band| band.account == *id));
        for band in bands {
            levels.entry(band.account).or_default().set_full(band.full);
        }
    }

    /// The close button: hides the account's band until the next launch
    /// or the next level.
    pub fn close(&self, account: AccountId) {
        if let Some(level) = self.levels.borrow().get(&account) {
            level.close();
        }
    }

    /// The bands that show over `mailbox`.
    pub fn visible(&self, bands: &[Band], mailbox: &Mailbox) -> Vec<Band> {
        let levels = self.levels.borrow();
        bands
            .iter()
            .filter(|band| {
                shows_in(mailbox, band.account)
                    && !levels.get(&band.account).is_some_and(Level::closed)
            })
            .cloned()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use mailrs_domain::{Account, AccountState, Provider};
    use mailrs_sync::Storage;
    use mailrs_sync::mailbox::{Mailbox, Standard};

    use super::*;

    fn used(used: u64) -> Storage {
        Storage::new(used, 100, None).unwrap()
    }

    fn account(id: i64, email: &str) -> Account {
        Account {
            mail_off: false,
            id,
            email: email.into(),
            state: AccountState::Ok,
            provider: Provider::Imap,
            provider_name: None,
        }
    }

    #[test]
    fn a_closed_band_comes_back_when_the_account_fills_up() {
        let level = Level::default();
        level.set_full(false);
        level.close();
        level.set_full(false);
        assert!(level.closed(), "the same level keeps it closed");
        level.set_full(true);
        assert!(!level.closed(), "full is new news");
    }

    #[test]
    fn the_band_shows_in_all_inboxes_and_the_accounts_own_mailboxes() {
        assert!(shows_in(&Mailbox::Unified(Standard::Inbox), 3));
        assert!(shows_in(
            &Mailbox::Standard {
                account_id: 3,
                which: Standard::Sent
            },
            3
        ));
        assert!(!shows_in(
            &Mailbox::Standard {
                account_id: 4,
                which: Standard::Inbox
            },
            3
        ));
    }

    #[test]
    fn the_band_stays_out_of_mailboxes_that_are_not_the_accounts() {
        assert!(!shows_in(&Mailbox::Outbox, 3));
        assert!(!shows_in(&Mailbox::Scheduled, 3));
        assert!(!shows_in(&Mailbox::Unified(Standard::Sent), 3));
        assert!(!shows_in(
            &Mailbox::Search {
                query: "kites".into(),
                account_id: Some(3)
            },
            3
        ));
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

    fn found(entries: &[(i64, u64)]) -> HashMap<i64, Storage> {
        entries.iter().map(|(id, u)| (*id, used(*u))).collect()
    }

    #[test]
    fn only_an_account_past_its_warning_gets_a_band() {
        let accounts = [account(1, "a@x.example"), account(2, "b@x.example")];
        let rebuilt = rebuild(&accounts, &found(&[(1, 95), (2, 40)]), &BTreeMap::new());
        assert_eq!(rebuilt.bands.len(), 1);
        let band = &rebuilt.bands[0];
        assert_eq!((band.account, band.email.as_str()), (1, "a@x.example"));
        assert_eq!(band.line, "a@x.example is 95% full");
        assert!(!band.full);
        assert!(rebuilt.lapsed.is_empty());
    }

    #[test]
    fn an_account_the_server_has_not_answered_for_has_no_band() {
        let accounts = [account(1, "a@x.example")];
        assert!(
            rebuild(&accounts, &HashMap::new(), &BTreeMap::new())
                .bands
                .is_empty()
        );
    }

    #[test]
    fn a_dismissal_that_still_holds_leaves_the_band_out() {
        let accounts = [account(1, "A@x.example")];
        // The settings keep addresses in lower case.
        let dismissed = BTreeMap::from([("a@x.example".to_string(), false)]);
        let rebuilt = rebuild(&accounts, &found(&[(1, 95)]), &dismissed);
        assert!(rebuilt.bands.is_empty());
        assert!(rebuilt.lapsed.is_empty());
    }

    #[test]
    fn a_dismissal_a_new_level_ended_is_lapsed_and_the_band_comes_back() {
        let accounts = [account(1, "a@x.example"), account(2, "b@x.example")];
        let dismissed = BTreeMap::from([
            ("a@x.example".to_string(), false),
            ("b@x.example".to_string(), true),
        ]);
        // a was dismissed nearly full and is now full; b was dismissed full
        // and has room again.
        let rebuilt = rebuild(&accounts, &found(&[(1, 100), (2, 10)]), &dismissed);
        assert_eq!(rebuilt.bands.len(), 1);
        assert!(rebuilt.bands[0].full);
        assert_eq!(rebuilt.lapsed, vec!["a@x.example", "b@x.example"]);
    }

    fn band(account: i64, full: bool) -> Band {
        Band {
            account,
            email: format!("{account}@x.example"),
            line: String::new(),
            full,
        }
    }

    #[test]
    fn the_bands_that_show_follow_the_mailbox() {
        let bands = [band(1, false), band(2, false)];
        let held = Bands::default();
        held.set(&bands);
        let ids = |mailbox: &Mailbox| -> Vec<i64> {
            held.visible(&bands, mailbox)
                .iter()
                .map(|b| b.account)
                .collect()
        };
        assert_eq!(ids(&Mailbox::Unified(Standard::Inbox)), vec![1, 2]);
        assert_eq!(
            ids(&Mailbox::Standard {
                account_id: 2,
                which: Standard::Sent
            }),
            vec![2]
        );
        assert!(ids(&Mailbox::Outbox).is_empty());
    }

    #[test]
    fn a_closed_band_stays_closed_until_its_level_changes() {
        let held = Bands::default();
        let nearly = [band(1, false)];
        held.set(&nearly);
        held.close(1);
        assert!(
            held.visible(&nearly, &Mailbox::Unified(Standard::Inbox))
                .is_empty()
        );
        held.set(&nearly);
        assert!(
            held.visible(&nearly, &Mailbox::Unified(Standard::Inbox))
                .is_empty(),
            "the same level keeps it down"
        );
        let full = [band(1, true)];
        held.set(&full);
        assert_eq!(
            held.visible(&full, &Mailbox::Unified(Standard::Inbox))
                .len(),
            1
        );
    }

    #[test]
    fn an_account_that_leaves_forgets_its_close() {
        let held = Bands::default();
        let nearly = [band(1, false)];
        held.set(&nearly);
        held.close(1);
        held.set(&[]);
        held.set(&nearly);
        assert_eq!(
            held.visible(&nearly, &Mailbox::Unified(Standard::Inbox))
                .len(),
            1
        );
    }
}
