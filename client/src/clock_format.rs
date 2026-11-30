//! Which clock the calendar prints times with: the grid's hour labels,
//! cards, popovers, the editor, search results, agenda rows,
//! notifications and the mail card all print a time of day through
//! [`time_text`], the one function, so the desktop's own clock setting
//! reaches every one of them alike in Automatic mode. Preferences can
//! override it with a fixed 12-hour or 24-hour clock. Falls back to the
//! system locale's own convention where the frontend reads no desktop
//! setting, or the desktop has none.

// windows-gnu's clippy misses that the initializer is already const.
#![cfg_attr(windows, allow(clippy::missing_const_for_thread_local))]

use std::cell::Cell;
use std::sync::OnceLock;

use chrono::NaiveTime;
use mailrs_domain::calendar::clock::ClockFormat;
use mailrs_domain::translate::date_locale;

thread_local! {
    static PREFERENCE: Cell<Option<ClockFormat>> = const { Cell::new(None) };
    static CACHED: Cell<Option<ClockFormat>> = const { Cell::new(None) };
}

/// Reads the desktop's own clock setting. Shared by every thread, as the
/// setting itself is.
static DESKTOP: OnceLock<fn() -> Option<ClockFormat>> = OnceLock::new();

/// The clock to print times in, read once and cached the way
/// [`mailrs_domain::translate::date_locale`] caches the date's own
/// locale. [`forget`] clears the cache when the desktop's setting changes.
pub fn current() -> ClockFormat {
    if let Some(fixed) = PREFERENCE.with(Cell::get) {
        return fixed;
    }
    CACHED.with(|cell| {
        cell.get().unwrap_or_else(|| {
            let format = DESKTOP
                .get()
                .and_then(|read| read())
                .unwrap_or_else(locale_clock_format);
            cell.set(Some(format));
            format
        })
    })
}

/// Applies the saved preference at startup and after a change in
/// Preferences: a fixed clock, or `None` for Automatic.
pub fn set_preference(fixed: Option<ClockFormat>) {
    PREFERENCE.with(|cell| cell.set(fixed));
}

/// Names how Automatic mode reads the desktop's own clock setting. The
/// frontend calls it once at startup, before any time is printed; a
/// second call changes nothing.
pub fn read_desktop_with(read: fn() -> Option<ClockFormat>) {
    let _ = DESKTOP.set(read);
}

/// Drops the cached clock, so the next [`current`] reads the desktop's
/// setting again. The frontend calls it when that setting changes.
pub fn forget() {
    CACHED.with(|cell| cell.set(None));
}

fn locale_clock_format() -> ClockFormat {
    if crate::locale_time::prefers_12_hour() {
        ClockFormat::Hour12
    } else {
        ClockFormat::Hour24
    }
}

/// "15:05" or "3:05 PM": `at`'s time of day in the clock [`current`]
/// names.
pub fn time_text(at: NaiveTime) -> String {
    mailrs_domain::calendar::clock::format_time(at, current(), date_locale())
}

/// Reads `text` back as a time of day, in either clock: a dropdown a
/// person may have typed into as well as picked from.
pub fn parse_time_text(text: &str) -> Option<NaiveTime> {
    mailrs_domain::calendar::clock::parse_time(text, date_locale())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_explicit_clock_wins_and_automatic_restores_the_system_clock() {
        for system in [ClockFormat::Hour12, ClockFormat::Hour24] {
            CACHED.with(|cell| cell.set(Some(system)));
            set_preference(Some(ClockFormat::Hour12));
            assert_eq!(current(), ClockFormat::Hour12);
            set_preference(Some(ClockFormat::Hour24));
            assert_eq!(current(), ClockFormat::Hour24);
            set_preference(None);
            assert_eq!(current(), system);
        }
        forget();
    }
}
