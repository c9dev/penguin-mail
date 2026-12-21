//! What a saved settings change brings besides redrawing: the calendar's
//! week start and clock, and reading or forgetting an account's contacts.
//!
//! The GTK app and the Mac core both carry these out, each on its own
//! thread, so the decisions live here and the hosts add only their own
//! parts (the style, the windows, the permission dialog).

use mailrs_domain::calendar::clock::ClockFormat;
use mailrs_domain::{Account, AccountId};
use mailrs_sync::contacts::Refreshed;

use super::{AddressBooks, CalendarClock, Settings};

/// Applies the calendar's week start and clock for words printed on this
/// thread. Automatic leaves the clock to the reader the host installed.
pub fn calendar_words(settings: &Settings) {
    crate::locale_time::set_week_start_setting(settings.week_start);
    crate::clock_format::set_preference(match settings.calendar_clock {
        CalendarClock::Automatic => None,
        CalendarClock::Hour12 => Some(ClockFormat::Hour12),
        CalendarClock::Hour24 => Some(ClockFormat::Hour24),
    });
}

/// The accounts whose contacts are switched on.
pub fn reading(settings: &Settings, accounts: &[Account]) -> Vec<AccountId> {
    accounts
        .iter()
        .filter(|a| settings.reads_contacts(&a.email))
        .map(|a| a.id)
        .collect()
}

/// The account with this address, whatever its case.
pub fn account_of(accounts: &[Account], email: &str) -> Option<AccountId> {
    accounts
        .iter()
        .find(|a| a.email.eq_ignore_ascii_case(email))
        .map(|a| a.id)
}

/// Where the address books are kept and read from. The core's is the real
/// one; a test's records what it was asked.
#[allow(async_fn_in_trait)]
pub trait Books {
    async fn refresh_stale(&self, accounts: &[AccountId]) -> anyhow::Result<Refreshed>;
    async fn forget(&self, account: AccountId) -> anyhow::Result<()>;
}

/// The core's address books.
pub struct CoreBooks<'a>(pub &'a crate::core::Core);

impl Books for CoreBooks<'_> {
    async fn refresh_stale(&self, accounts: &[AccountId]) -> anyhow::Result<Refreshed> {
        let book = self.0.contacts();
        let accounts = accounts.to_vec();
        let now = mailrs_sync::now_millis();
        self.0
            .call(async move { book.refresh_stale(&accounts, now).await })
            .await
    }

    async fn forget(&self, account: AccountId) -> anyhow::Result<()> {
        let book = self.0.contacts();
        self.0.call(async move { book.forget(account).await }).await
    }
}

/// What reading the address books came to.
#[derive(Debug)]
pub struct Read {
    /// `None` when nothing was to be read.
    pub refreshed: Option<anyhow::Result<Refreshed>>,
}

impl Read {
    /// The accounts Google refused until the person grants the permission.
    pub fn needs_permission(&self) -> Vec<AccountId> {
        match &self.refreshed {
            Some(Ok(refreshed)) => refreshed.needs_permission.clone(),
            _ => Vec::new(),
        }
    }
}

/// Forgets the stored contacts of the accounts switched off. It waits for
/// nothing: a failure is logged and the next change tries again.
pub async fn forgetting(books: &impl Books, accounts: &[Account], asked: &AddressBooks) {
    for email in &asked.forget {
        let Some(id) = account_of(accounts, email) else {
            continue;
        };
        if let Err(err) = books.forget(id).await {
            tracing::warn!(error = %err, "could not delete the stored contacts");
        }
    }
}

/// Reads the address books of the accounts switched on when a change
/// asked for it, and forgets those switched off.
pub async fn contacts(
    books: &impl Books,
    settings: &Settings,
    accounts: &[Account],
    asked: &AddressBooks,
) -> Read {
    forgetting(books, accounts, asked).await;
    let on = reading(settings, accounts);
    let refreshed = if asked.read && !on.is_empty() {
        Some(books.refresh_stale(&on).await)
    } else {
        None
    };
    Read { refreshed }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use mailrs_domain::{AccountState, Provider};

    use super::*;
    use crate::settings::Change;

    #[derive(Default)]
    struct Fake {
        calls: RefCell<Vec<String>>,
        refused: Vec<AccountId>,
    }

    impl Books for Fake {
        async fn refresh_stale(&self, accounts: &[AccountId]) -> anyhow::Result<Refreshed> {
            self.calls.borrow_mut().push(format!("read {accounts:?}"));
            Ok(Refreshed {
                needs_permission: self.refused.clone(),
                ..Refreshed::default()
            })
        }

        async fn forget(&self, account: AccountId) -> anyhow::Result<()> {
            self.calls.borrow_mut().push(format!("forget {account}"));
            Ok(())
        }
    }

    fn accounts() -> Vec<Account> {
        ["a@example.com", "B@example.com"]
            .iter()
            .enumerate()
            .map(|(i, email)| Account {
                mail_off: false,
                id: i as i64 + 1,
                email: (*email).into(),
                state: AccountState::Ok,
                provider: Provider::Gmail,
                provider_name: None,
            })
            .collect()
    }

    fn after(change: Change, settings: &mut Settings) -> AddressBooks {
        change.apply(settings).address_books().clone()
    }

    #[test]
    fn turning_contacts_on_reads_that_account() {
        let mut settings = Settings::default();
        let asked = after(
            Change::AccountContacts {
                email: "b@example.com".into(),
                on: true,
            },
            &mut settings,
        );
        let books = Fake {
            refused: vec![2],
            ..Fake::default()
        };
        let read = futures::executor::block_on(contacts(&books, &settings, &accounts(), &asked));
        assert_eq!(*books.calls.borrow(), ["read [2]"]);
        assert_eq!(read.needs_permission(), [2]);
    }

    #[test]
    fn turning_contacts_off_forgets_them() {
        let mut settings = Settings::default();
        after(
            Change::AccountContacts {
                email: "a@example.com".into(),
                on: true,
            },
            &mut settings,
        );
        let asked = after(
            Change::AccountContacts {
                email: "a@example.com".into(),
                on: false,
            },
            &mut settings,
        );
        let books = Fake::default();
        let read = futures::executor::block_on(contacts(&books, &settings, &accounts(), &asked));
        assert_eq!(*books.calls.borrow(), ["forget 1"]);
        assert!(read.refreshed.is_none());
    }

    #[test]
    fn a_change_that_asks_nothing_touches_no_book() {
        let settings = Settings::default();
        let books = Fake::default();
        futures::executor::block_on(contacts(
            &books,
            &settings,
            &accounts(),
            &AddressBooks::default(),
        ));
        assert!(books.calls.borrow().is_empty());
    }

    #[test]
    fn the_week_start_reaches_the_calendar_words() {
        use mailrs_domain::calendar::week::WeekStart;
        let settings = Settings {
            week_start: WeekStart::Sunday,
            calendar_clock: CalendarClock::Hour24,
            ..Settings::default()
        };
        calendar_words(&settings);
        assert_eq!(
            crate::locale_time::week_start_weekday(),
            chrono::Weekday::Sun
        );
        assert_eq!(
            crate::clock_format::current(),
            ClockFormat::Hour24
        );
    }
}
