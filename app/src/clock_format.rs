//! Which clock the calendar prints times with: the grid's hour labels,
//! cards, popovers, the editor, search results, agenda rows,
//! notifications and the mail card all print a time of day through
//! [`time_text`], the one function, so GNOME's own `clock-format`
//! setting reaches every one of them alike in Automatic mode. Preferences
//! can override it with a fixed 12-hour or 24-hour clock. Falls back to the system
//! locale's own convention where the schema is missing, as in the
//! Flatpak, and on a desktop that is not GNOME unless someone set the
//! key there.

// windows-gnu's clippy misses that the initializer is already const.
#![cfg_attr(windows, allow(clippy::missing_const_for_thread_local))]

use std::cell::Cell;

use crate::settings::CalendarClock;

use chrono::NaiveTime;
use gtk::gio;
use gtk::gio::prelude::SettingsExt;
use mailrs_domain::calendar::clock::ClockFormat;
use mailrs_domain::translate::date_locale;

const SCHEMA_ID: &str = "org.gnome.desktop.interface";
const KEY: &str = "clock-format";

thread_local! {
    static PREFERENCE: Cell<CalendarClock> = const { Cell::new(CalendarClock::Automatic) };
    static CACHED: Cell<Option<ClockFormat>> = const { Cell::new(None) };
}

/// The clock to print times in, read once and cached the way
/// [`mailrs_domain::translate::date_locale`] caches the date's own
/// locale. [`watch`] clears the cache when GNOME's own setting changes.
pub fn current() -> ClockFormat {
    match PREFERENCE.with(Cell::get) {
        CalendarClock::Hour12 => return ClockFormat::Hour12,
        CalendarClock::Hour24 => return ClockFormat::Hour24,
        CalendarClock::Automatic => {}
    }
    CACHED.with(|cell| {
        cell.get().unwrap_or_else(|| {
            let format = gnome_clock_format().unwrap_or_else(locale_clock_format);
            cell.set(Some(format));
            format
        })
    })
}

/// Applies the saved preference at startup and after a change in Preferences.
pub fn set_preference(preference: CalendarClock) {
    PREFERENCE.with(|cell| cell.set(preference));
}

/// GNOME's own setting, when its schema is installed and the key means
/// something here. A Flatpak sandbox without the portal has no such
/// schema; asking `gio::Settings` for a key it does not have prints a
/// warning and answers every key with its type's default, which would
/// misread an empty string as 24-hour, so this asks the schema source
/// first and only opens the settings once it knows the schema is there.
fn gnome_clock_format() -> Option<ClockFormat> {
    gio::SettingsSchemaSource::default()?.lookup(SCHEMA_ID, true)?;
    let settings = gio::Settings::new(SCHEMA_ID);
    let desktops = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    key_clock(
        settings.string(KEY).as_str(),
        settings.user_value(KEY).is_some(),
        names_gnome(&desktops),
    )
}

/// The clock the key's `value` asks for, or `None` where it asks for
/// nothing. The schema comes with a package, not with the desktop, so a
/// desktop that is not GNOME often has the key too, at its default of
/// 24-hour, which nobody chose and its own clock does not read. There
/// the key counts only once someone has set it (`chosen`). On GNOME the
/// top bar reads the key, default included, and so does this.
fn key_clock(value: &str, chosen: bool, gnome: bool) -> Option<ClockFormat> {
    if !gnome && !chosen {
        return None;
    }
    match value {
        "12h" => Some(ClockFormat::Hour12),
        "24h" => Some(ClockFormat::Hour24),
        _ => None,
    }
}

/// Whether `desktops`, as `XDG_CURRENT_DESKTOP` lists them with colons
/// between, names GNOME: alone, or as what a session such as Ubuntu's or
/// Budgie's is built on.
fn names_gnome(desktops: &str) -> bool {
    desktops
        .split(':')
        .any(|desktop| desktop.eq_ignore_ascii_case("GNOME"))
}

fn locale_clock_format() -> ClockFormat {
    if crate::locale_time::prefers_12_hour() {
        ClockFormat::Hour12
    } else {
        ClockFormat::Hour24
    }
}

/// Watches GNOME's `clock-format` for changes while the app runs,
/// clearing the cache and calling `f` on each one so an open calendar
/// redraws in the new clock. The caller keeps the returned
/// `gio::Settings` alive for as long as it wants the watch to last;
/// `None` where the schema is not installed, which needs no watch since
/// [`current`] can then only ever answer with the locale's own.
pub fn watch(f: impl Fn() + 'static) -> Option<gio::Settings> {
    gio::SettingsSchemaSource::default()?.lookup(SCHEMA_ID, true)?;
    let settings = gio::Settings::new(SCHEMA_ID);
    settings.connect_changed(Some(KEY), move |_, _| {
        CACHED.with(|cell| cell.set(None));
        f();
    });
    Some(settings)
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
            set_preference(CalendarClock::Hour12);
            assert_eq!(current(), ClockFormat::Hour12);
            set_preference(CalendarClock::Hour24);
            assert_eq!(current(), ClockFormat::Hour24);
            set_preference(CalendarClock::Automatic);
            assert_eq!(current(), system);
        }
        CACHED.with(|cell| cell.set(None));
    }

    /// The schema comes with a package, not with the desktop, so KDE or
    /// Xfce can have the key at its default of 24-hour with nobody having
    /// asked for it. There the locale decides.
    #[test]
    fn outside_gnome_the_key_counts_only_once_someone_set_it() {
        assert_eq!(key_clock("24h", false, false), None);
        assert_eq!(key_clock("12h", false, false), None);
        assert_eq!(key_clock("24h", true, false), Some(ClockFormat::Hour24));
        assert_eq!(key_clock("12h", true, false), Some(ClockFormat::Hour12));
    }

    /// GNOME's own clock in the top bar reads the key, default included.
    #[test]
    fn on_gnome_the_key_counts_even_at_its_default() {
        assert_eq!(key_clock("24h", false, true), Some(ClockFormat::Hour24));
        assert_eq!(key_clock("12h", true, true), Some(ClockFormat::Hour12));
        assert_eq!(key_clock("", false, true), None);
    }

    #[test]
    fn gnome_is_found_among_the_desktops_a_session_names() {
        for desktops in [
            "GNOME",
            "ubuntu:GNOME",
            "GNOME-Classic:GNOME",
            "Budgie:gnome",
        ] {
            assert!(names_gnome(desktops), "{desktops}");
        }
        for desktops in ["", "KDE", "XFCE", "X-Cinnamon", "GNOME-Flashback"] {
            assert!(!names_gnome(desktops), "{desktops}");
        }
    }
}
