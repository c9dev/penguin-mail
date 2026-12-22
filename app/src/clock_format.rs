//! GNOME's own `clock-format` setting, which
//! [`mailrs_client::clock_format`] follows in Automatic mode. A
//! Flatpak sandbox without the portal has no such schema, and a desktop
//! that is not GNOME counts the key only once someone has set it. There
//! the clock falls back to the system locale's own.

use gtk::gio;
use gtk::gio::prelude::SettingsExt;
use mailrs_client::clock_format;
use mailrs_domain::calendar::clock::ClockFormat;

use mailrs_client::settings::CalendarClock;

const SCHEMA_ID: &str = "org.gnome.desktop.interface";
const KEY: &str = "clock-format";

/// Has Automatic mode read GNOME's setting. `main` calls it before any
/// window prints a time.
pub fn follow_gnome() {
    clock_format::read_desktop_with(gnome_clock_format);
}

/// Applies the saved preference at startup and after a change in Preferences.
pub fn set_preference(preference: CalendarClock) {
    clock_format::set_preference(match preference {
        CalendarClock::Automatic => None,
        CalendarClock::Hour12 => Some(ClockFormat::Hour12),
        CalendarClock::Hour24 => Some(ClockFormat::Hour24),
    });
}

/// GNOME's own setting, when its schema is installed and the key means
/// something here. Asking `gio::Settings` for a key it does not have
/// prints a warning and answers every key with its type's default, which
/// would misread an empty string as 24-hour, so this asks the schema
/// source first and only opens the settings once it knows the schema is
/// there.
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

/// Watches GNOME's `clock-format` for changes while the app runs,
/// clearing the cached clock and calling `f` on each one so an open
/// calendar redraws in the new clock. The caller keeps the returned
/// `gio::Settings` alive for as long as it wants the watch to last;
/// `None` where the schema is not installed, which needs no watch since
/// [`clock_format::current`] can then only ever answer with the locale's
/// own.
pub fn watch(f: impl Fn() + 'static) -> Option<gio::Settings> {
    gio::SettingsSchemaSource::default()?.lookup(SCHEMA_ID, true)?;
    let settings = gio::Settings::new(SCHEMA_ID);
    settings.connect_changed(Some(KEY), move |_, _| {
        clock_format::forget();
        f();
    });
    Some(settings)
}

#[cfg(test)]
mod tests {
    use super::*;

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
