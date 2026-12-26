//! The month grid's rules: which days an event covers and what a day
//! holds. The GTK grid and the Mac app's draw from it.

use chrono::{Days, NaiveDate, TimeZone};
use mailrs_domain::EpochMillis;
use mailrs_domain::calendar::Occurrence;

use super::range::{Range, ViewKind};
use crate::calendar_layout as layout;

/// Week rows in a month: enough for any month on any first weekday.
pub const WEEKS: usize = 6;

/// The occurrences that touch `day`: an all-day one by its own UTC date,
/// a timed one by local wall time.
pub fn day_occurrences(occurrences: &[Occurrence], day: NaiveDate) -> Vec<&Occurrence> {
    let (local_start, local_end) = Range::around(ViewKind::Day, day).span(&chrono::Local);
    let (utc_start, utc_end) = Range::around(ViewKind::Day, day).span(&chrono::Utc);
    occurrences
        .iter()
        .filter(|o| {
            let (start, end): (EpochMillis, EpochMillis) = if o.event.all_day {
                (utc_start, utc_end)
            } else {
                (local_start, local_end)
            };
            o.start < end && o.end > start
        })
        .collect()
}

/// The days `o` covers, counted from the grid's `first` day, end
/// exclusive: an all-day occurrence by its own UTC dates, a timed one by
/// the wall dates in `zone` of its start and of its last instant, so a
/// meeting that ends at midnight stays on one day.
pub fn grid_days<Z: chrono::TimeZone>(o: &Occurrence, first: NaiveDate, zone: &Z) -> (i64, i64) {
    let date = |at: EpochMillis, local: bool| {
        let utc = chrono::DateTime::<chrono::Utc>::from_timestamp_millis(at).unwrap_or_default();
        if local {
            utc.with_timezone(zone).date_naive()
        } else {
            utc.date_naive()
        }
    };
    let (start, end) = if o.event.all_day {
        let start = date(o.start, false);
        (start, date(o.end, false).max(start + Days::new(1)))
    } else {
        let start = date(o.start, true);
        (
            start,
            date(o.end.saturating_sub(1).max(o.start), true) + Days::new(1),
        )
    };
    ((start - first).num_days(), (end - first).num_days())
}

/// One event's piece in a week row: columns count from the row's first
/// day, `first` and `first + span`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bar {
    /// The occurrence, by index.
    pub index: usize,
    pub first: usize,
    pub span: usize,
    /// The line of the row it sits on.
    pub line: usize,
    /// It runs over more than one day, so it draws as a bar.
    pub multi_day: bool,
    /// The span carries on past either end: into the row before, the row
    /// after, or off the grid.
    pub starts_before: bool,
    pub ends_after: bool,
}

/// One week row of the month.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Week {
    pub first: NaiveDate,
    /// What the row shows.
    pub bars: Vec<Bar>,
    /// For each column that hides something behind "N more", the
    /// occurrences it hides.
    pub more: Vec<(usize, Vec<usize>)>,
    /// How many lines the row would need to show everything.
    pub needs: usize,
}

/// The grid's weeks for `range`: each occurrence cut into the pieces its
/// week rows draw, laid out in lines, and folded into "N more" once a row
/// holds only `fits[week]` lines (a row with no entry in `fits` holds what
/// it needs).
pub fn weeks<Z: TimeZone>(
    range: Range,
    occurrences: &[Occurrence],
    fits: &[usize],
    zone: &Z,
) -> Vec<Week> {
    let mut sorted: Vec<(usize, &Occurrence)> = occurrences.iter().enumerate().collect();
    sorted.sort_by_key(|(_, o)| (!o.event.all_day, o.start));
    let mut rows: Vec<Vec<(usize, bool, layout::Segment)>> = vec![Vec::new(); WEEKS];
    for (index, o) in sorted {
        let (first, end) = grid_days(o, range.first, zone);
        let multi_day = end - first > 1;
        for segment in layout::week_segments(first, end, WEEKS) {
            rows[segment.week].push((index, multi_day, segment));
        }
    }
    rows.iter()
        .enumerate()
        .map(|(week, entries)| {
            let spans: Vec<(EpochMillis, EpochMillis)> = entries
                .iter()
                .map(|(_, _, s)| (s.start as EpochMillis, s.end as EpochMillis))
                .collect();
            let (placed, _) = layout::lanes_within(&spans, usize::MAX);
            let lines: Vec<usize> = placed.iter().map(|p| p.lane).collect();
            let needs = lines.iter().max().map_or(0, |l| l + 1);
            let fit = fits.get(week).copied().unwrap_or(needs).max(1);
            let columns: Vec<(usize, usize)> =
                entries.iter().map(|(_, _, s)| (s.start, s.end)).collect();
            let (shown, hidden_counts) = layout::fold_week(&columns, &lines, fit);
            let mut bars = Vec::new();
            let mut hidden: Vec<Vec<usize>> = vec![Vec::new(); 7];
            for (((index, multi_day, segment), line), shown) in
                entries.iter().zip(&lines).zip(shown)
            {
                if shown {
                    bars.push(Bar {
                        index: *index,
                        first: segment.start,
                        span: segment.end - segment.start,
                        line: *line,
                        multi_day: *multi_day,
                        starts_before: segment.squared_start,
                        ends_after: segment.squared_end,
                    });
                } else {
                    let to = segment.end.min(7);
                    for column in &mut hidden[segment.start..to] {
                        column.push(*index);
                    }
                }
            }
            debug_assert!(hidden.iter().zip(hidden_counts).all(|(h, n)| h.len() == n));
            let more = hidden
                .into_iter()
                .enumerate()
                .filter(|(_, h)| !h.is_empty())
                .collect();
            Week {
                first: range.first + Days::new(week as u64 * 7),
                bars,
                more,
                needs,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use chrono::{TimeZone, Utc};
    use mailrs_domain::calendar::Event;

    use super::*;

    fn at(d: u32, h: u32) -> EpochMillis {
        Utc.with_ymd_and_hms(2026, 10, d, h, 0, 0)
            .unwrap()
            .timestamp_millis()
    }

    fn occurrence(all_day: bool, start: EpochMillis, end: EpochMillis) -> Occurrence {
        Occurrence {
            account_id: 1,
            event: Arc::new(Event {
                all_day,
                start,
                end,
                ..Event::default()
            }),
            start,
            end,
        }
    }

    fn first() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 9, 28).unwrap()
    }

    #[test]
    fn an_all_day_event_covers_its_own_utc_dates() {
        // 2 to 4 October, the grid starting on 28 September.
        assert_eq!(
            grid_days(&occurrence(true, at(2, 0), at(5, 0)), first(), &Utc),
            (4, 7)
        );
    }

    #[test]
    fn a_timed_event_past_midnight_covers_both_days() {
        assert_eq!(
            grid_days(&occurrence(false, at(2, 22), at(3, 2)), first(), &Utc),
            (4, 6)
        );
    }

    #[test]
    fn a_timed_event_ending_at_midnight_stays_on_its_day() {
        assert_eq!(
            grid_days(&occurrence(false, at(2, 22), at(3, 0)), first(), &Utc),
            (4, 5)
        );
    }

    #[test]
    fn a_timed_event_of_no_length_still_takes_its_day() {
        assert_eq!(
            grid_days(&occurrence(false, at(2, 9), at(2, 9)), first(), &Utc),
            (4, 5)
        );
    }

    #[test]
    fn an_event_from_before_the_grid_counts_back_from_it() {
        assert_eq!(
            grid_days(
                &occurrence(true, at(1, 0), at(3, 0)),
                NaiveDate::from_ymd_opt(2026, 10, 2).unwrap(),
                &Utc
            ),
            (-1, 1)
        );
    }

    fn grid_first() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 9, 28).unwrap()
    }

    #[test]
    fn a_crowded_month_day_folds_into_more_with_what_it_hides() {
        let day = at(1, 9);
        let crowd: Vec<Occurrence> = (0..5)
            .map(|i| occurrence(false, day + i * 60_000, day + 3_600_000))
            .collect();
        let range = Range::around(ViewKind::Month, grid_first() + Days::new(7));
        let weeks = weeks(range, &crowd, &[3, 3, 3, 3, 3, 3], &chrono::Utc);
        let week = weeks
            .iter()
            .find(|w| !w.more.is_empty())
            .expect("a week folds");
        assert_eq!(week.more.len(), 1);
        assert_eq!(
            week.more[0].1.len(),
            3,
            "five events, two lines left, two shown and one more"
        );
        assert_eq!(week.needs, 5);
    }

    #[test]
    fn a_bar_that_runs_past_saturday_continues_on_the_next_week() {
        // Friday 2 October to Tuesday 6 October covers a week's end.
        let long = occurrence(true, at(2, 0), at(7, 0));
        let range = Range::around(ViewKind::Month, grid_first() + Days::new(7));
        let weeks = weeks(range, &[long], &[3, 3, 3, 3, 3, 3], &chrono::Utc);
        let firsts: Vec<&Bar> = weeks.iter().flat_map(|w| w.bars.iter()).collect();
        assert_eq!(firsts.len(), 2, "one piece in each week it touches");
        assert!(!firsts[0].starts_before && firsts[0].ends_after);
        assert!(firsts[1].starts_before && !firsts[1].ends_after);
    }
}
