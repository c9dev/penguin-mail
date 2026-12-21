//! The words Tasks shows for a date and a repeat.

use chrono::{Days, NaiveDate};
use mailrs_domain::translate::{date_locale, fill, gettext};
use mailrs_store::tasks::Repeat;

use crate::format::short_date;

/// "Today", "Tomorrow", "Yesterday", the weekday within the coming week,
/// else "Thu, 3 Dec". `None` is "No date".
pub fn due_words(due: Option<NaiveDate>, today: NaiveDate) -> String {
    let Some(due) = due else {
        return gettext("No date");
    };
    let ahead = (due - today).num_days();
    match ahead {
        0 => gettext("Today"),
        1 => gettext("Tomorrow"),
        -1 => gettext("Yesterday"),
        2..=6 => due.format_localized("%A", date_locale()).to_string(),
        _ => short_date(due, today),
    }
}

/// "Every day", "Every Wednesday", "Every month", "Every year". A weekly
/// task names the weekday of its due date, or Monday with no date.
pub fn repeat_words(repeat: Repeat, due: Option<NaiveDate>) -> String {
    match repeat {
        Repeat::Daily => gettext("Every day"),
        Repeat::Weekly => {
            let day = due.unwrap_or(NaiveDate::from_ymd_opt(2026, 12, 7).unwrap_or_default());
            fill(
                &gettext("Every {weekday}"),
                &[("weekday", &day.format_localized("%A", date_locale()).to_string())],
            )
        }
        Repeat::Monthly => gettext("Every month"),
        Repeat::Yearly => gettext("Every year"),
    }
}

/// The date `days` after `today`.
pub fn after(today: NaiveDate, days: u64) -> NaiveDate {
    today.checked_add_days(Days::new(days)).unwrap_or(today)
}

/// The longest stretch of an hour or more left today inside the working
/// hours, as minutes from midnight. `busy` holds the events' spans in the
/// same minutes, in any order; `now` cuts off what has passed. Ties go to
/// the earlier stretch.
pub fn longest_gap(busy: &[(u16, u16)], now: u16, start: u16, end: u16) -> Option<(u16, u16)> {
    let mut busy = busy.to_vec();
    busy.sort_unstable();
    let mut best: Option<(u16, u16)> = None;
    let mut free = start.max(now);
    let mut consider = |from: u16, to: u16| {
        if to >= from + 60 && best.is_none_or(|(a, b)| to - from > b - a) {
            best = Some((from, to));
        }
    };
    for (from, to) in busy {
        if from > free {
            consider(free, from.min(end));
        }
        free = free.max(to);
    }
    if end > free {
        consider(free, end);
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(h: u16, m: u16) -> u16 {
        h * 60 + m
    }

    #[test]
    fn the_longest_gap_is_the_first_of_equal_ones() {
        let busy = [
            (at(8, 40), at(9, 40)),
            (at(11, 0), at(12, 0)),
            (at(12, 0), at(13, 0)),
            (at(15, 0), at(16, 0)),
        ];
        assert_eq!(longest_gap(&busy, at(8, 30), at(9, 0), at(18, 0)), Some((at(13, 0), at(15, 0))));
    }

    #[test]
    fn what_has_passed_and_gaps_under_an_hour_do_not_count() {
        let busy = [(at(10, 0), at(17, 30))];
        assert_eq!(longest_gap(&busy, at(9, 30), at(9, 0), at(18, 0)), None);
        assert_eq!(longest_gap(&[], at(19, 0), at(9, 0), at(18, 0)), None);
        assert_eq!(longest_gap(&[], at(14, 0), at(9, 0), at(18, 0)), Some((at(14, 0), at(18, 0))));
    }

    #[test]
    fn a_week_ahead_gets_a_weekday_and_a_far_date_gets_its_date() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 2).unwrap();
        let day = |d| NaiveDate::from_ymd_opt(2026, 12, d).unwrap();
        mailrs_domain::translate::set_date_locale("en_GB");
        assert_eq!(due_words(Some(day(2)), today), "Today");
        assert_eq!(due_words(Some(day(1)), today), "Yesterday");
        assert_eq!(due_words(Some(day(5)), today), "Saturday");
        assert_eq!(due_words(Some(day(10)), today), "Thu, 10 Dec");
        assert_eq!(due_words(None, today), "No date");
    }
}
