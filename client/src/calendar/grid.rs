//! How the calendar's grids are laid out, in numbers a view of any toolkit
//! reads.

use mailrs_domain::calendar::Occurrence;

use crate::calendar_layout as layout;

/// Height of one hour's row: 08:00 to 20:00 fill a 900-pixel window.
pub const HOUR: f32 = 62.0;

/// Whether the strip draws `o` rather than the grid: an all-day event,
/// or a timed entry that covers whole days (`layout::whole_days`).
pub fn in_strip(o: &Occurrence) -> bool {
    o.event.all_day || layout::whole_days(o.start, o.end, &chrono::Local).is_some()
}
