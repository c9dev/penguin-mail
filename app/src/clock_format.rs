//! GNOME's own `clock-format` setting, which
//! [`mailrs_client::clock_format`] follows in Automatic mode. A desktop
//! that is not GNOME, or a Flatpak sandbox without the portal, has no
//! such schema, and the clock falls back to the system locale's own.

use gtk::gio;
use gtk::gio::prelude::SettingsExt;
use mailrs_client::clock_format;
use mailrs_domain::calendar::clock::ClockFormat;

use crate::settings::CalendarClock;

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

/// GNOME's own setting, when its schema is installed. Asking
/// `gio::Settings` for a key it does not have prints a warning and
/// answers every key with its type's default, which would misread an
/// empty string as 24-hour, so this asks the schema source first and only
/// opens the settings once it knows the schema is there.
fn gnome_clock_format() -> Option<ClockFormat> {
    gio::SettingsSchemaSource::default()?.lookup(SCHEMA_ID, true)?;
    match gio::Settings::new(SCHEMA_ID).string(KEY).as_str() {
        "12h" => Some(ClockFormat::Hour12),
        "24h" => Some(ClockFormat::Hour24),
        _ => None,
    }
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
