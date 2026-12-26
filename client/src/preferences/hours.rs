//! Working hours in words, and the hours a day may start and end at.

use mailrs_domain::calendar::hours::WorkingHours;
use mailrs_domain::translate::{date_locale, fill, gettext};

/// The seven weekdays in `Settings::working_hours.days`' own storage
/// order, Monday first. Preferences shows the week starting on Monday
/// whatever the desktop's own locale does: this is a settings row, not
/// the calendar's own grid, and the storage order it edits is fixed.
pub const WEEK_MONDAY_FIRST: [chrono::Weekday; 7] = [
    chrono::Weekday::Mon,
    chrono::Weekday::Tue,
    chrono::Weekday::Wed,
    chrono::Weekday::Thu,
    chrono::Weekday::Fri,
    chrono::Weekday::Sat,
    chrono::Weekday::Sun,
];

/// `day` in `pattern`'s words: `Weekday` carries no date of its own, so
/// this pairs it with a known Monday.
pub fn weekday_words(day: chrono::Weekday, pattern: &str) -> String {
    let monday = chrono::NaiveDate::from_ymd_opt(2024, 1, 1).expect("2024-01-01 is a Monday");
    (monday + chrono::Days::new(u64::from(day.num_days_from_monday())))
        .format_localized(pattern, date_locale())
        .to_string()
}

/// "09:00–18:00, Monday to Friday": [`WorkingHours`]'s hours and days in
/// words, for the row's subtitle.
pub fn words(hours: &WorkingHours) -> String {
    let time = fill(
        &gettext("{start}–{end}"),
        &[
            ("start", &crate::clock_format::time_text(hours.start_time())),
            ("end", &crate::clock_format::time_text(hours.end_time())),
        ],
    );
    let days = match hours.days {
        [true, true, true, true, true, false, false] => gettext("Monday to Friday"),
        [true, true, true, true, true, true, true] => gettext("Every day of the week"),
        [false, false, false, false, false, false, false] => gettext("No days"),
        _ => WEEK_MONDAY_FIRST
            .iter()
            .zip(hours.days)
            .filter(|(_, worked)| *worked)
            .map(|(&day, _)| weekday_words(day, &gettext("%a")))
            .collect::<Vec<_>>()
            .join(&gettext(", ")),
    };
    fill(
        &gettext("{time}, {days}"),
        &[("time", &time), ("days", &days)],
    )
}

/// One day of the week as a toggle names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Day {
    /// The short form on the toggle ("M").
    pub initial: String,
    /// The full name, for a screen reader ("Monday").
    pub name: String,
}

pub fn days() -> Vec<Day> {
    WEEK_MONDAY_FIRST
        .iter()
        .map(|&day| Day {
            initial: weekday_words(day, &gettext("%a"))
                .chars()
                .next()
                .map(String::from)
                .unwrap_or_default(),
            name: weekday_words(day, &gettext("%A")),
        })
        .collect()
}

/// The hours the working day may start at.
pub fn start_hours() -> Vec<u32> {
    (0..24).collect()
}

/// The hours the working day may end at: an hour after midnight at the
/// earliest, and midnight at the day's end at the latest.
pub fn end_hours() -> Vec<u32> {
    (1..=24).collect()
}

/// An hour as the clock the person reads shows it. Hour 24 is midnight at
/// the day's end and reads as midnight does.
pub fn hour_label(hour: u32) -> String {
    crate::clock_format::time_text(
        chrono::NaiveTime::from_hms_opt(hour % 24, 0, 0).unwrap_or_default(),
    )
}

/// `hours` starting at `hour`. An end at or before it moves to an hour
/// after it, so the working day never runs backwards, which would shade
/// the whole day.
pub fn starting_at(mut hours: WorkingHours, hour: u32) -> WorkingHours {
    let start = u16::try_from(hour.min(23) * 60).unwrap_or(0);
    hours.start_minutes = start;
    if hours.end_minutes <= start {
        hours.end_minutes = start + 60;
    }
    hours
}

/// `hours` ending at `hour`. A start at or after it moves to an hour
/// before it.
pub fn ending_at(mut hours: WorkingHours, hour: u32) -> WorkingHours {
    let end = u16::try_from(hour.clamp(1, 24) * 60).unwrap_or(24 * 60);
    hours.end_minutes = end;
    if hours.start_minutes >= end {
        hours.start_minutes = end - 60;
    }
    hours
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nine_to_six() -> WorkingHours {
        WorkingHours::default()
    }

    #[test]
    fn a_start_past_the_end_moves_the_end_an_hour_after_it() {
        let hours = starting_at(nine_to_six(), 19);
        assert_eq!((hours.start_minutes, hours.end_minutes), (19 * 60, 20 * 60));
    }

    #[test]
    fn a_start_at_the_last_hour_ends_the_day_at_midnight() {
        let hours = starting_at(nine_to_six(), 23);
        assert_eq!((hours.start_minutes, hours.end_minutes), (23 * 60, 24 * 60));
    }

    #[test]
    fn an_end_before_the_start_moves_the_start_an_hour_before_it() {
        let hours = ending_at(nine_to_six(), 8);
        assert_eq!((hours.start_minutes, hours.end_minutes), (7 * 60, 8 * 60));
    }

    #[test]
    fn a_change_that_keeps_the_order_moves_nothing_else() {
        let hours = ending_at(starting_at(nine_to_six(), 8), 17);
        assert_eq!((hours.start_minutes, hours.end_minutes), (8 * 60, 17 * 60));
    }

    #[test]
    fn the_day_can_end_at_midnight_and_not_at_its_first_hour() {
        assert_eq!(end_hours(), (1..=24).collect::<Vec<u32>>());
        assert_eq!(start_hours().len(), 24);
    }

    #[test]
    fn the_week_has_seven_named_days_starting_on_monday() {
        let days = days();
        assert_eq!(days.len(), 7);
        assert!(days.iter().all(|d| !d.name.is_empty() && !d.initial.is_empty()));
    }

    #[test]
    fn the_default_hours_read_as_a_working_week() {
        assert!(words(&nine_to_six()).ends_with("Monday to Friday"));
    }
}
