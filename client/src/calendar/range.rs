//! A view's date range: which days it covers, and how it steps and
//! titles itself. No widget knows a date; each is handed the range the
//! window worked out.

use chrono::{Datelike, Days, Months, NaiveDate, TimeZone};
use mailrs_domain::EpochMillis;
use mailrs_domain::translate::{date_locale, fill, gettext};

/// How many months back the agenda keeps loading.
const AGENDA_BACK_MONTHS: u32 = 120;

/// How many days the agenda's first window covers.
const AGENDA_WINDOW: u64 = 60;

/// How many earlier days one scroll-to-top load adds.
const AGENDA_STEP: u64 = 30;

/// How many days ahead of today the agenda keeps loading.
const AGENDA_AHEAD: u64 = 730;

/// Which grid the calendar page shows. Kept in [`crate::settings`], not
/// here, so settings never has to import from `ui`.
pub use crate::settings::CalendarView as ViewKind;
use crate::settings::day_count;

/// The days one view of the calendar shows: a single day, a few days, a
/// week running from [`crate::locale_time::week_start_weekday`], or a
/// six-week month grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Range {
    pub kind: ViewKind,
    pub first: NaiveDate,
    pub days: u32,
}

impl Range {
    /// The range of `kind` that holds `day`. A week runs from
    /// [`crate::locale_time::week_start_weekday`] to the day before it
    /// comes round again; a month is the six weeks (42 days) starting on
    /// that same weekday on or before the 1st, so every row is a full
    /// week.
    pub fn around(kind: ViewKind, day: NaiveDate) -> Range {
        match kind {
            ViewKind::Day => Range {
                kind,
                first: day,
                days: 1,
            },
            ViewKind::Week => Range {
                kind,
                first: week_start_of(day),
                days: 7,
            },
            ViewKind::Days(count) => {
                let count = day_count(count);
                Range {
                    kind: ViewKind::Days(count),
                    first: day,
                    days: u32::from(count),
                }
            }
            // The agenda has no grid of its own; it keeps Month's range for
            // the title and the mini month.
            ViewKind::Month | ViewKind::Agenda => {
                let first_of_month = day.with_day(1).unwrap_or(day);
                Range {
                    kind: ViewKind::Month,
                    first: week_start_of(first_of_month),
                    days: 42,
                }
            }
        }
    }

    /// The range that follows this one: the next day, week, days or
    /// calendar month.
    pub fn next(self) -> Range {
        match self.kind {
            ViewKind::Day => Range::around(self.kind, self.first + Days::new(1)),
            ViewKind::Week | ViewKind::Days(_) => {
                Range::around(self.kind, self.first + Days::new(u64::from(self.days)))
            }
            ViewKind::Month | ViewKind::Agenda => {
                Range::around(self.kind, self.month() + Months::new(1))
            }
        }
    }

    /// The range before this one.
    pub fn previous(self) -> Range {
        match self.kind {
            ViewKind::Day => Range::around(self.kind, self.first - Days::new(1)),
            ViewKind::Week | ViewKind::Days(_) => {
                Range::around(self.kind, self.first - Days::new(u64::from(self.days)))
            }
            ViewKind::Month | ViewKind::Agenda => {
                Range::around(self.kind, self.month() - Months::new(1))
            }
        }
    }

    /// The month a [`ViewKind::Month`] range shows. `first` can sit up
    /// to six days into the month before, so a week ahead always lands
    /// in the month the grid is actually showing.
    pub fn month(self) -> NaiveDate {
        let inside = self.first + Days::new(7);
        inside.with_day(1).unwrap_or(inside)
    }

    /// Local midnight of `first` to local midnight after the last day.
    pub fn span<Z: TimeZone>(self, tz: &Z) -> (EpochMillis, EpochMillis) {
        let last = self.first + Days::new(u64::from(self.days - 1));
        (
            local_midnight(self.first, tz),
            local_midnight(last + Days::new(1), tz),
        )
    }

    /// The range's title as a bold part, a dimmed part, and a week tag
    /// ("W39"), empty for a month.
    pub fn title(self) -> (String, String, String) {
        match self.kind {
            ViewKind::Day => (
                self.first
                    .format_localized(&gettext("%A %-d"), date_locale())
                    .to_string(),
                self.first
                    .format_localized(&gettext("%B %Y"), date_locale())
                    .to_string(),
                week_tag(self.first),
            ),
            ViewKind::Week | ViewKind::Days(_) => {
                let last = self.first + Days::new(u64::from(self.days - 1));
                let bold = if self.first.month() == last.month() {
                    self.first
                        .format_localized(&gettext("%B"), date_locale())
                        .to_string()
                } else {
                    fill(
                        &gettext("{first} – {last}"),
                        &[
                            (
                                "first",
                                &self
                                    .first
                                    .format_localized(&gettext("%b"), date_locale())
                                    .to_string(),
                            ),
                            (
                                "last",
                                &last
                                    .format_localized(&gettext("%b"), date_locale())
                                    .to_string(),
                            ),
                        ],
                    )
                };
                let dim = last
                    .format_localized(&gettext("%Y"), date_locale())
                    .to_string();
                (bold, dim, week_tag(self.first))
            }
            ViewKind::Month | ViewKind::Agenda => {
                let month = self.month();
                (
                    month
                        .format_localized(&gettext("%B"), date_locale())
                        .to_string(),
                    month
                        .format_localized(&gettext("%Y"), date_locale())
                        .to_string(),
                    String::new(),
                )
            }
        }
    }
}

/// The narrow agenda's first window: `today` and the 59 days after it,
/// 60 in all.
pub fn agenda_window(today: NaiveDate) -> (NaiveDate, NaiveDate) {
    (today, today + Days::new(AGENDA_WINDOW - 1))
}

/// The furthest day ahead the agenda loads: two years from `today`.
pub fn latest_agenda_day(today: NaiveDate) -> NaiveDate {
    today + Days::new(AGENDA_AHEAD)
}

/// The days the agenda reads next when the reader scrolls to its end:
/// the 30 days after `last`, cut at [`latest_agenda_day`]. `None` once
/// `last` has reached it.
pub fn agenda_later(last: NaiveDate, today: NaiveDate) -> Option<(NaiveDate, NaiveDate)> {
    let furthest = latest_agenda_day(today);
    if last >= furthest {
        return None;
    }
    Some((
        last + Days::new(1),
        (last + Days::new(AGENDA_STEP)).min(furthest),
    ))
}

/// The next earlier day the narrow agenda loads once the reader scrolls
/// to the top of what it already holds: 30 days before `first`.
pub fn earlier(first: NaiveDate) -> NaiveDate {
    first - Days::new(AGENDA_STEP)
}

/// The earliest day the agenda loads: ten years before `today`. The copy
/// fetches older months from Google as the list scrolls up, so this only
/// stops a list that could otherwise scroll back for ever.
pub fn earliest_agenda_day(today: NaiveDate) -> NaiveDate {
    today - Months::new(AGENDA_BACK_MONTHS)
}

/// The first day, on or before `day`, of the week
/// [`crate::locale_time::week_start_weekday`] starts.
fn week_start_of(day: NaiveDate) -> NaiveDate {
    mailrs_domain::calendar::week::week_start_on_or_before(
        day,
        crate::locale_time::week_start_weekday(),
    )
}

/// The week tag a range's title carries, such as "W39": the number of
/// the week holding `date` under the week start in use
/// ([`mailrs_domain::calendar::week::week_number`]), so the Week view and
/// the Day view of any day inside it agree.
fn week_tag(date: NaiveDate) -> String {
    let week = mailrs_domain::calendar::week::week_number(
        date,
        crate::locale_time::week_start_weekday(),
    );
    fill(&gettext("W{week}"), &[("week", &week.to_string())])
}

/// Local midnight at the start of `date`, or the first hour of it that
/// exists: a clock change can push local midnight into a gap that never
/// happens.
fn local_midnight<Z: TimeZone>(date: NaiveDate, tz: &Z) -> EpochMillis {
    (0..24)
        .find_map(|hour| {
            date.and_hms_opt(hour, 0, 0)
                .and_then(|naive| tz.from_local_datetime(&naive).earliest())
        })
        .map(|at| at.timestamp_millis())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    #[test]
    fn a_week_runs_monday_to_sunday() {
        crate::locale_time::set_first_weekday_for_test(chrono::Weekday::Mon);
        let week = Range::around(ViewKind::Week, d(2026, 9, 23));
        assert_eq!((week.first, week.days), (d(2026, 9, 21), 7));
        assert_eq!(week.next().first, d(2026, 9, 28));
        assert_eq!(week.previous().first, d(2026, 9, 14));
    }

    #[test]
    fn a_week_follows_the_locales_own_first_weekday() {
        crate::locale_time::set_first_weekday_for_test(chrono::Weekday::Sun);
        let week = Range::around(ViewKind::Week, d(2026, 9, 23));
        assert_eq!((week.first, week.days), (d(2026, 9, 20), 7));
    }

    #[test]
    fn the_week_starts_on_setting_overrides_the_locale() {
        crate::locale_time::set_first_weekday_for_test(chrono::Weekday::Sun);
        crate::locale_time::set_week_start_setting(
            mailrs_domain::calendar::week::WeekStart::Monday,
        );
        let week = Range::around(ViewKind::Week, d(2026, 9, 23));
        assert_eq!((week.first, week.days), (d(2026, 9, 21), 7));
        crate::locale_time::set_week_start_setting(
            mailrs_domain::calendar::week::WeekStart::Automatic,
        );
    }

    #[test]
    fn a_month_is_six_weeks_from_the_monday_before_the_first() {
        crate::locale_time::set_first_weekday_for_test(chrono::Weekday::Mon);
        let month = Range::around(ViewKind::Month, d(2026, 9, 23));
        assert_eq!((month.first, month.days), (d(2026, 8, 31), 42));
        assert_eq!(month.month(), d(2026, 9, 1));
        assert_eq!(month.next().month(), d(2026, 10, 1));
        assert_eq!(month.previous().month(), d(2026, 8, 1));
    }

    #[test]
    fn the_week_title_names_the_month_the_year_and_the_week() {
        crate::locale_time::set_first_weekday_for_test(chrono::Weekday::Mon);
        let (bold, dim, tag) = Range::around(ViewKind::Week, d(2026, 9, 23)).title();
        assert_eq!(
            (bold.as_str(), dim.as_str(), tag.as_str()),
            ("September", "2026", "W39")
        );
    }

    #[test]
    fn a_week_across_two_months_names_both() {
        crate::locale_time::set_first_weekday_for_test(chrono::Weekday::Mon);
        let (bold, _, _) = Range::around(ViewKind::Week, d(2026, 10, 1)).title();
        assert_eq!(bold, "Sep – Oct");
    }

    #[test]
    fn the_day_title_names_the_weekday_the_month_and_the_week() {
        let (bold, dim, tag) = Range::around(ViewKind::Day, d(2026, 9, 23)).title();
        assert_eq!(
            (bold.as_str(), dim.as_str(), tag.as_str()),
            ("Wednesday 23", "September 2026", "W39")
        );
    }

    #[test]
    fn week_and_day_give_a_day_the_same_week_number_when_weeks_start_on_sunday() {
        crate::locale_time::set_first_weekday_for_test(chrono::Weekday::Sun);
        let (_, _, week) = Range::around(ViewKind::Week, d(2026, 9, 30)).title();
        let (_, _, day) = Range::around(ViewKind::Day, d(2026, 9, 30)).title();
        let (_, _, sunday) = Range::around(ViewKind::Day, d(2026, 9, 27)).title();
        assert_eq!(
            (week.as_str(), day.as_str(), sunday.as_str()),
            ("W40", "W40", "W40")
        );
    }

    #[test]
    fn the_month_title_carries_no_week_tag() {
        crate::locale_time::set_first_weekday_for_test(chrono::Weekday::Mon);
        let (bold, dim, tag) = Range::around(ViewKind::Month, d(2026, 9, 23)).title();
        assert_eq!(
            (bold.as_str(), dim.as_str(), tag.as_str()),
            ("September", "2026", "")
        );
    }

    #[test]
    fn the_agenda_window_covers_sixty_days_from_today() {
        assert_eq!(
            agenda_window(d(2026, 9, 23)),
            (d(2026, 9, 23), d(2026, 11, 21))
        );
    }

    #[test]
    fn later_reads_the_thirty_days_after_the_last_one_held() {
        assert_eq!(
            agenda_later(d(2026, 11, 21), d(2026, 9, 23)),
            Some((d(2026, 11, 22), d(2026, 12, 21)))
        );
    }

    #[test]
    fn later_stops_at_the_furthest_day_ahead() {
        let today = d(2026, 9, 23);
        let furthest = latest_agenda_day(today);
        let (first, last) = agenda_later(furthest - Days::new(10), today).unwrap();
        assert_eq!((first, last), (furthest - Days::new(9), furthest));
        assert_eq!(agenda_later(furthest, today), None);
    }

    #[test]
    fn earlier_steps_back_thirty_days() {
        assert_eq!(earlier(d(2026, 9, 23)), d(2026, 8, 24));
    }

    #[test]
    fn the_agenda_stops_loading_ten_years_before_today() {
        assert_eq!(earliest_agenda_day(d(2026, 9, 23)), d(2016, 9, 23));
    }

    #[test]
    fn a_day_range_spans_local_midnight_to_the_next() {
        use chrono::TimeZone;
        let day = Range::around(ViewKind::Day, d(2026, 9, 23));
        let (from, to) = day.span(&chrono::Utc);
        assert_eq!(
            from,
            chrono::Utc
                .from_utc_datetime(&d(2026, 9, 23).and_hms_opt(0, 0, 0).unwrap())
                .timestamp_millis()
        );
        assert_eq!(
            to,
            chrono::Utc
                .from_utc_datetime(&d(2026, 9, 24).and_hms_opt(0, 0, 0).unwrap())
                .timestamp_millis()
        );
    }

    #[test]
    fn three_days_start_on_the_day_and_step_by_three() {
        // 23 September 2026 is a Wednesday.
        let days = Range::around(ViewKind::Days(3), d(2026, 9, 23));
        assert_eq!((days.first, days.days), (d(2026, 9, 23), 3));
        assert_eq!(days.next().first, d(2026, 9, 26));
        assert_eq!(days.previous().first, d(2026, 9, 20));
    }

    #[test]
    fn a_view_of_days_crosses_a_month_and_a_year() {
        mailrs_domain::translate::set_date_locale("en_US");
        let across = Range::around(ViewKind::Days(3), d(2026, 9, 30));
        assert_eq!(across.title().0, "Sep – Oct");
        assert_eq!(across.next().first, d(2026, 10, 3));
        let year = Range::around(ViewKind::Days(5), d(2026, 12, 30));
        assert_eq!(
            (year.title().0.as_str(), year.title().1.as_str()),
            ("Dec – Jan", "2027")
        );
        assert_eq!(year.next().first, d(2027, 1, 4));
        assert_eq!(year.previous().first, d(2026, 12, 25));
    }

    #[test]
    fn a_view_of_days_spans_both_clock_changes() {
        let zone = chrono_tz::Europe::Lisbon;
        let hours = |first| {
            let (from, to) = Range::around(ViewKind::Days(2), first).span(&zone);
            (to - from) / 3_600_000
        };
        assert_eq!(hours(d(2026, 3, 28)), 47);
        assert_eq!(hours(d(2026, 10, 24)), 49);
    }

    #[test]
    fn a_count_outside_the_choices_reads_as_three() {
        for count in [0, 1, 6, 200] {
            let range = Range::around(ViewKind::Days(count), d(2026, 9, 23));
            assert_eq!((range.kind, range.days), (ViewKind::Days(3), 3));
        }
    }
}
