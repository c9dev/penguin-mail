//! The event draft lives in `client`; the zone the desktop is set to needs GLib.

use chrono_tz::Tz;

pub use mailrs_client::calendar::draft::*;

/// The zone the desktop is set to, for a new draft nothing else names one
/// for. `Tz::UTC` when GLib's own identifier does not parse as one.
pub fn local_zone() -> Tz {
    gtk::glib::TimeZone::local()
        .identifier()
        .as_str()
        .parse()
        .unwrap_or(Tz::UTC)
}
