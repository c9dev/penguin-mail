//! What a saved settings change brings besides redrawing: the calendar's
//! week start and clock, and reading or forgetting an account's contacts.
//!
//! The GTK app and the Mac core both carry these out, each on its own
//! thread, so the decisions live here and the hosts add only their own
//! parts (the style, the windows, the permission dialog).

use mailrs_domain::calendar::clock::ClockFormat;
use mailrs_domain::{Account, AccountId};
use mailrs_sync::contacts::Refreshed;

use super::{CalendarClock, Settings};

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
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(crate::clock_format::current(), ClockFormat::Hour24);
    }
}
