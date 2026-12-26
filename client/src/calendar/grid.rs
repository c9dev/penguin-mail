//! How the calendar's grids are laid out, in numbers a view of any toolkit
//! reads.

use chrono::{Days, NaiveDate, TimeZone};
use mailrs_domain::EpochMillis;
use mailrs_domain::calendar::Occurrence;
use mailrs_domain::translate::fill_plural;

use super::block::is_compact;
use super::range::{Range, ViewKind};
use crate::calendar_layout as layout;

/// Height of one hour's row: 08:00 to 20:00 fill a 900-pixel window.
pub const HOUR: f32 = 62.0;

/// Whether the strip draws `o` rather than the grid: an all-day event,
/// or a timed entry that covers whole days (`layout::whole_days`).
pub fn in_strip<Z: TimeZone>(o: &Occurrence, zone: &Z) -> bool {
    o.event.all_day || layout::whole_days(o.start, o.end, zone).is_some()
}

/// Height of an all-day card.
pub const ALL_DAY_CARD: f32 = 24.0;

/// Space a card keeps from the hour lines and from its neighbours; also
/// the gap between two cards sharing a lane split.
pub const CARD_INSET: f32 = 3.0;

/// The tallest a short card in a shared column grows, in pixels: room for
/// two lines of its title and no time, which such a narrow lane has no
/// room for beside it.
pub const TWO_LINE_CARD: f32 = 42.0;

/// The shortest a timed event's card ever draws, however briefly the
/// event itself runs, so a five-minute meeting still keeps its title
/// readable: the same height an all-day card has, which the mockup
/// already treats as legible.
pub const MIN_HEIGHT: f32 = ALL_DAY_CARD;

/// The milliseconds [`MIN_HEIGHT`] pixels are at `hour_px` pixels an
/// hour, with `card_inset` trimmed off each card: how long an event
/// must run before its card is tall enough to draw at its own length
/// rather than the minimum. Two events shorter than this, close enough
/// together, would draw over each other once both stretch to the
/// minimum; [`stretch_for_lanes`] uses it to give them separate lanes
/// instead.
pub fn min_duration(min_height: f32, card_inset: f32, hour_px: f32) -> EpochMillis {
    let hours = f64::from((min_height + card_inset) / hour_px);
    (hours * 3_600_000.0).round() as EpochMillis
}

/// `spans`, each stretched to run at least `min` from its own start:
/// not what the cards draw (their real length still decides that; see
/// [`rect`]'s own floor), but what lane assignment reasons about, so two
/// short events close enough together that their minimum-height cards
/// would touch take separate lanes rather than sharing one and drawing
/// on top of each other.
pub fn stretch_for_lanes(
    spans: &[(EpochMillis, EpochMillis)],
    min: EpochMillis,
) -> Vec<(EpochMillis, EpochMillis)> {
    spans
        .iter()
        .map(|&(start, end)| (start, end.max(start + min)))
        .collect()
}

/// How many lines of title fit in a block running from `top` to `bottom`
/// hours: its height less the padding, the title's top margin and the
/// time line, in lines of the 12.5 px title.
pub fn title_lines(top: f64, bottom: f64) -> i32 {
    const ABOVE_AND_BELOW: f32 = 6.0 + 3.0 + 15.0;
    const TITLE_LINE: f32 = 16.0;
    let height = (bottom - top) as f32 * HOUR - CARD_INSET;
    (((height - ABOVE_AND_BELOW) / TITLE_LINE).floor() as i32).max(1)
}

/// How far down, in hours, a card from `top` to `bottom` may run: a card
/// sharing its column with others (`lanes` above one) may run on to
/// [`TWO_LINE_CARD`] so a title too wide for its lane can take a second
/// line, though never past `next`, the start of the next card in its
/// lane. The card takes that extra only when its title needs it (see
/// `size_allocate`).
pub fn reach(top: f64, bottom: f64, lanes: usize, next: Option<f64>) -> f64 {
    if lanes <= 1 {
        return bottom;
    }
    let two_lines = top + f64::from(TWO_LINE_CARD + CARD_INSET) / f64::from(HOUR);
    next.map_or(two_lines, |next| two_lines.min(next))
        .max(bottom)
}

/// `days`' first and last index an all-day occurrence covers, clipped to
/// the days on screen; `None` when it falls entirely outside them.
/// `event.end` is UTC midnight after the last day, so the last day shown
/// is the one before it; both come from the event's own UTC date, never
/// converted to local time, which would move them a day west of UTC.
pub fn all_day_span<Z: TimeZone>(
    o: &Occurrence,
    days: &[NaiveDate],
    zone: &Z,
) -> Option<(usize, usize)> {
    strip_columns(o.start, o.end, o.event.all_day, days, zone)
}

/// [`all_day_span`] for a span from `start` to `end`: UTC dates for an
/// all-day one, local dates for a timed one that covers whole days.
pub fn strip_columns<Z: TimeZone>(
    start: EpochMillis,
    end: EpochMillis,
    all_day: bool,
    days: &[NaiveDate],
    zone: &Z,
) -> Option<(usize, usize)> {
    if all_day {
        return all_day_columns(start, end, days);
    }
    let (first, last) = layout::whole_days(start, end, zone)?;
    date_columns(first, last, days)
}

/// [`all_day_span`] for an all-day span from `start` to `end`.
pub fn all_day_columns(
    start: EpochMillis,
    end: EpochMillis,
    days: &[NaiveDate],
) -> Option<(usize, usize)> {
    date_columns(
        utc_date(start)?,
        utc_date(end)?.checked_sub_days(Days::new(1))?,
        days,
    )
}

/// The columns from `start_date` through `end_date` among `days`, clipped
/// to them.
pub fn date_columns(
    start_date: NaiveDate,
    end_date: NaiveDate,
    days: &[NaiveDate],
) -> Option<(usize, usize)> {
    let (&first, &last) = (days.first()?, days.last()?);
    if end_date < first || start_date > last {
        return None;
    }
    let clipped_start = start_date.max(first);
    let clipped_end = end_date.min(last);
    let start_day = (clipped_start - first).num_days() as usize;
    let end_day = (clipped_end - first).num_days() as usize + 1;
    Some((start_day, end_day))
}

/// Today's column among `days` and how many hours past its midnight
/// `now` is, when today is one of them.
pub fn now_column<Z: TimeZone>(
    now: EpochMillis,
    days: &[NaiveDate],
    zone: &Z,
) -> Option<(usize, f64)> {
    // Today is the local date of now. The UTC date is a different day
    // for part of every day anywhere east or west of UTC.
    let today = chrono::DateTime::<chrono::Utc>::from_timestamp_millis(now)?
        .with_timezone(zone)
        .date_naive();
    let column = days.iter().position(|&d| d == today)?;
    let midnight = today.and_hms_opt(0, 0, 0)?;
    Some((column, layout::wall_offset(now, midnight, zone)))
}

pub fn utc_date(at: EpochMillis) -> Option<NaiveDate> {
    chrono::DateTime::<chrono::Utc>::from_timestamp_millis(at).map(|d| d.date_naive())
}

/// The words `fill_plural`'s "{count} more event(s)" pattern makes of
/// `count`.
pub fn more_label(count: usize) -> String {
    fill_plural(
        "{count} more event",
        "{count} more events",
        count,
        &[("count", &count.to_string())],
    )
}

/// "09:00" or "9:00 AM" at `hour`, in the clock
/// [`mailrs_client::clock_format::current`] names.
pub fn hour_text(hour: u32) -> String {
    chrono::NaiveTime::from_hms_opt(hour, 0, 0)
        .map(crate::clock_format::time_text)
        .unwrap_or_default()
}

/// One timed event's card in a day's column. Hours count from the
/// column's midnight; `index` points into the occurrences placed.
#[derive(Debug, Clone, PartialEq)]
pub struct Card {
    pub index: usize,
    /// The part of the event this column holds, an event across midnight
    /// holds one part in each column.
    pub start: EpochMillis,
    pub end: EpochMillis,
    pub lane: usize,
    pub lanes: usize,
    pub top: f64,
    pub bottom: f64,
    /// How far down, in hours, the card may run on for a second line.
    pub reach: f64,
    /// How many lines of title fit.
    pub lines: i32,
    /// The time sits beside the title rather than under it.
    pub compact: bool,
    /// The day the card names, when the view shows several.
    pub named_day: Option<NaiveDate>,
}

/// The "N more" card that stands for events a crowded run had no lane for.
#[derive(Debug, Clone, PartialEq)]
pub struct MoreAt {
    pub top: f64,
    pub bottom: f64,
    /// The occurrences it hides, by index.
    pub hidden: Vec<usize>,
}

/// One day's column of the time grid.
#[derive(Debug, Clone, PartialEq)]
pub struct Column {
    pub day: NaiveDate,
    pub cards: Vec<Card>,
    pub more: Vec<MoreAt>,
}

/// Where each timed occurrence sits in `days`' columns: the lane it takes,
/// its hours, how far it may run on and how many lines of title it has.
/// An event across midnight has a card in each column it touches; an
/// all-day one or a timed one that covers whole days belongs to the strip.
pub fn place<Z: TimeZone>(days: &[NaiveDate], occurrences: &[Occurrence], zone: &Z) -> Vec<Column> {
    let bounds: Vec<(EpochMillis, EpochMillis)> = days
        .iter()
        .map(|&day| Range::around(ViewKind::Day, day).span(zone))
        .collect();
    let mut by_day: Vec<Vec<(usize, EpochMillis, EpochMillis)>> = vec![Vec::new(); days.len()];
    for (index, o) in occurrences.iter().enumerate() {
        if in_strip(o, zone) {
            continue;
        }
        for (column, start, end) in layout::clip_to_days(o.start, o.end, &bounds) {
            by_day[column].push((index, start, end));
        }
    }
    let min = min_duration(MIN_HEIGHT, CARD_INSET, HOUR);
    days.iter()
        .zip(by_day.iter())
        .map(|(&day, pieces)| {
            let Some(midnight) = day.and_hms_opt(0, 0, 0) else {
                return Column {
                    day,
                    cards: Vec::new(),
                    more: Vec::new(),
                };
            };
            let spans: Vec<(EpochMillis, EpochMillis)> =
                pieces.iter().map(|&(_, s, e)| (s, e)).collect();
            let (placed, more) = layout::lanes(&stretch_for_lanes(&spans, min));
            // Where each lane's cards start, for how far a card above
            // another may run on.
            let starts: Vec<(usize, f64)> = placed
                .iter()
                .map(|p| {
                    (
                        p.lane,
                        layout::wall_offset(pieces[p.index].1, midnight, zone),
                    )
                })
                .chain(more.iter().map(|group| {
                    (
                        layout::MOST_LANES - 1,
                        layout::wall_offset(group.from, midnight, zone),
                    )
                }))
                .collect();
            let cards = placed
                .iter()
                .map(|p| {
                    let (index, start, end) = pieces[p.index];
                    let compact = is_compact(start, end);
                    let top = layout::wall_offset(start, midnight, zone);
                    let bottom = layout::wall_offset(end, midnight, zone);
                    let next = starts
                        .iter()
                        .filter(|&&(lane, start)| lane == p.lane && start > top)
                        .map(|&(_, start)| start)
                        .reduce(f64::min);
                    let reach = reach(top, bottom, p.lanes, next);
                    // A short card that may run on gets its second line.
                    let lines = match compact && reach > bottom {
                        true => 2,
                        false => title_lines(top, bottom),
                    };
                    Card {
                        index,
                        start,
                        end,
                        lane: p.lane,
                        lanes: p.lanes,
                        top,
                        bottom,
                        reach,
                        lines,
                        compact,
                        named_day: (days.len() > 1).then_some(day),
                    }
                })
                .collect();
            let more = more
                .iter()
                .map(|group| MoreAt {
                    top: layout::wall_offset(group.from, midnight, zone),
                    bottom: layout::wall_offset(group.to, midnight, zone),
                    hidden: group.hidden.iter().map(|&i| pieces[i].0).collect(),
                })
                .collect();
            Column { day, cards, more }
        })
        .collect()
}

/// One all-day card in the strip above the grid, from column `first` to
/// `end` (exclusive) in the lane `lane`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StripCard {
    pub index: usize,
    pub first: usize,
    pub end: usize,
    pub lane: usize,
}

/// The "N more" card of a crowded strip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StripMore {
    pub first: usize,
    pub end: usize,
    pub lane: usize,
    pub hidden: Vec<usize>,
}

/// The strip above the grid: all-day events and whole-day entries.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Strip {
    pub cards: Vec<StripCard>,
    pub more: Vec<StripMore>,
    /// How many lanes the strip needs.
    pub rows: usize,
}

/// Lays the strip's occurrences out over `days`' columns.
pub fn strip<Z: TimeZone>(days: &[NaiveDate], occurrences: &[Occurrence], zone: &Z) -> Strip {
    // (occurrence index, first column, end column)
    let mut spanning: Vec<(usize, usize, usize)> = Vec::new();
    for (index, o) in occurrences.iter().enumerate() {
        if !in_strip(o, zone) {
            continue;
        }
        if let Some((first, end)) = all_day_span(o, days, zone) {
            spanning.push((index, first, end));
        }
    }
    let spans: Vec<(EpochMillis, EpochMillis)> = spanning
        .iter()
        .map(|&(_, s, e)| (s as EpochMillis, e as EpochMillis))
        .collect();
    let (placed, more) = layout::lanes(&spans);
    let mut rows = 0usize;
    let cards = placed
        .iter()
        .map(|p| {
            let (index, first, end) = spanning[p.index];
            rows = rows.max(p.lane + 1);
            StripCard {
                index,
                first,
                end,
                lane: p.lane,
            }
        })
        .collect();
    let more = more
        .iter()
        .map(|group| {
            let lane = layout::MOST_LANES - 1;
            rows = rows.max(lane + 1);
            StripMore {
                first: group.from as usize,
                end: group.to as usize,
                lane,
                hidden: group.hidden.iter().map(|&i| spanning[i].0).collect(),
            }
        })
        .collect();
    Strip { cards, more, rows }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn min_duration_is_how_long_an_event_runs_before_its_card_clears_the_floor() {
        let min = min_duration(24.0, 3.0, 62.0);
        // 27 px at 62 px an hour is 26 minutes 8 seconds, rounded to the
        // millisecond.
        assert_eq!(min, 1_567_742);
    }

    #[test]
    fn two_short_events_close_together_take_separate_lanes() {
        // Two five-minute events ten minutes apart do not overlap in
        // real time, but once both stretch to the minimum card height
        // they would draw on top of each other in one lane.
        let five_min = 5 * 60_000;
        let ten_min = 10 * 60_000;
        let spans = [(0, five_min), (ten_min, ten_min + five_min)];
        let stretched = stretch_for_lanes(&spans, 20 * 60_000);
        let (placed, _) = layout::lanes(&stretched);
        assert_eq!(placed[0].lane, 0);
        assert_eq!(placed[1].lane, 1);
        assert_eq!(placed[0].lanes, 2);
    }

    #[test]
    fn events_well_apart_share_a_lane_even_after_stretching() {
        let five_min = 5 * 60_000;
        let spans = [(0, five_min), (30 * 60_000, 30 * 60_000 + five_min)];
        let stretched = stretch_for_lanes(&spans, 20 * 60_000);
        let (placed, _) = layout::lanes(&stretched);
        assert_eq!(placed[0].lane, 0);
        assert_eq!(placed[1].lane, 0);
        assert_eq!(placed[0].lanes, 1);
    }

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    fn all_day_event(start: EpochMillis, end: EpochMillis) -> Occurrence {
        Occurrence {
            account_id: 1,
            event: std::sync::Arc::new(mailrs_domain::calendar::Event {
                all_day: true,
                start,
                end,
                ..Default::default()
            }),
            start,
            end,
        }
    }

    #[test]
    fn a_one_day_event_spans_only_its_own_column() {
        let days = [d(2026, 9, 21), d(2026, 9, 22), d(2026, 9, 23)];
        let start = Range::around(ViewKind::Day, d(2026, 9, 22))
            .span(&chrono::Utc)
            .0;
        let end = Range::around(ViewKind::Day, d(2026, 9, 22))
            .span(&chrono::Utc)
            .1;
        let o = all_day_event(start, end);
        assert_eq!(all_day_span(&o, &days, &chrono::Utc), Some((1, 2)));
    }

    #[test]
    fn a_two_day_event_spans_both_columns() {
        let days = [d(2026, 9, 21), d(2026, 9, 22), d(2026, 9, 23)];
        let start = Range::around(ViewKind::Day, d(2026, 9, 22))
            .span(&chrono::Utc)
            .0;
        let end = Range::around(ViewKind::Day, d(2026, 9, 23))
            .span(&chrono::Utc)
            .1;
        let o = all_day_event(start, end);
        assert_eq!(all_day_span(&o, &days, &chrono::Utc), Some((1, 3)));
    }

    #[test]
    fn an_event_outside_the_days_shown_spans_none() {
        let days = [d(2026, 9, 21), d(2026, 9, 22)];
        let start = Range::around(ViewKind::Day, d(2026, 9, 30))
            .span(&chrono::Utc)
            .0;
        let end = Range::around(ViewKind::Day, d(2026, 9, 30))
            .span(&chrono::Utc)
            .1;
        let o = all_day_event(start, end);
        assert_eq!(all_day_span(&o, &days, &chrono::Utc), None);
    }

    #[test]
    fn an_hour_label_reads_the_clock() {
        mailrs_domain::translate::set_date_locale("en_US");
        crate::locale_time::set_prefers_12_hour_for_test(false);
        assert_eq!(hour_text(9), "09:00");
    }

    fn at<Z: TimeZone>(zone: &Z, y: i32, m: u32, day: u32, h: u32, min: u32) -> EpochMillis {
        zone.with_ymd_and_hms(y, m, day, h, min, 0)
            .single()
            .unwrap()
            .timestamp_millis()
    }

    #[test]
    fn the_now_line_stays_in_today_s_column_before_utc_reaches_today() {
        // 08:00 in Tokyo is 23:00 the day before in UTC.
        let tokyo = chrono_tz::Asia::Tokyo;
        let days = [d(2026, 9, 24), d(2026, 9, 25), d(2026, 9, 26)];
        let now = at(&tokyo, 2026, 9, 25, 8, 0);
        assert_eq!(now_column(now, &days, &tokyo), Some((1, 8.0)));
    }

    #[test]
    fn the_now_line_in_lisbon_just_after_midnight_is_near_the_top() {
        let lisbon = chrono_tz::Europe::Lisbon;
        let days = [d(2026, 9, 24), d(2026, 9, 25)];
        let now = at(&lisbon, 2026, 9, 25, 0, 30);
        assert_eq!(now_column(now, &days, &lisbon), Some((1, 0.5)));
    }

    #[test]
    fn an_hour_long_block_has_room_for_two_lines_of_title() {
        assert_eq!(title_lines(10.0, 11.0), 2);
    }

    #[test]
    fn a_ninety_minute_block_lets_sprint_planning_wrap() {
        assert!(title_lines(10.0, 11.5) >= 2);
    }

    #[test]
    fn a_short_block_keeps_its_title_on_one_line() {
        assert_eq!(title_lines(9.0, 9.75), 1);
    }

    /// Sprint planning at 13:10 and Call with Rita at 13:15, half an hour
    /// each, share a column and cut to "Sprint p…" and "Call wit…".
    #[test]
    fn a_short_card_in_a_shared_column_may_run_on_for_a_second_line() {
        let top = 13.0 + 10.0 / 60.0;
        let reach = reach(top, top + 0.5, 2, None);
        assert!((reach - top) * f64::from(HOUR) >= f64::from(TWO_LINE_CARD));
    }

    #[test]
    fn a_card_alone_in_its_column_keeps_its_own_length() {
        assert_eq!(reach(13.0, 13.5, 1, None), 13.5);
    }

    #[test]
    fn a_card_runs_on_no_further_than_the_next_card_in_its_lane() {
        assert_eq!(reach(13.0, 13.5, 2, Some(13.6)), 13.6);
    }

    #[test]
    fn a_card_already_tall_enough_keeps_its_own_length() {
        assert_eq!(reach(13.0, 15.0, 2, None), 15.0);
    }

    #[test]
    fn more_events_take_the_plural_they_need() {
        assert_eq!(more_label(1), "1 more event");
        assert_eq!(more_label(3), "3 more events");
    }

    fn timed(start: EpochMillis, end: EpochMillis) -> Occurrence {
        Occurrence {
            account_id: 1,
            event: std::sync::Arc::new(mailrs_domain::calendar::Event {
                start,
                end,
                ..Default::default()
            }),
            start,
            end,
        }
    }

    fn utc_at(day: u32, hour: u32, minute: u32) -> EpochMillis {
        use chrono::Utc;
        Utc.with_ymd_and_hms(2026, 9, day, hour, minute, 0)
            .single()
            .unwrap()
            .timestamp_millis()
    }

    const HOUR_MS: EpochMillis = 3_600_000;

    #[test]
    fn an_event_across_midnight_gets_a_card_in_both_columns() {
        let days = [d(2026, 9, 22), d(2026, 9, 23)];
        let late = timed(utc_at(22, 22, 0), utc_at(23, 1, 0));
        let columns = place(&days, &[late], &chrono::Utc);
        assert_eq!(columns[0].cards.len(), 1);
        assert_eq!(columns[1].cards.len(), 1);
        assert_eq!(
            (columns[0].cards[0].top, columns[0].cards[0].bottom),
            (22.0, 24.0)
        );
        assert_eq!(
            (columns[1].cards[0].top, columns[1].cards[0].bottom),
            (0.0, 1.0)
        );
        assert_eq!(columns[1].cards[0].index, 0);
    }

    #[test]
    fn a_fifth_overlapping_event_folds_into_more() {
        let days = [d(2026, 9, 22)];
        let five: Vec<Occurrence> = (0..5)
            .map(|i| timed(utc_at(22, 9, i), utc_at(22, 11, i)))
            .collect();
        let columns = place(&days, &five, &chrono::Utc);
        assert_eq!(columns[0].cards.len(), layout::MOST_LANES - 1);
        assert_eq!(columns[0].more.len(), 1);
        assert_eq!(columns[0].more[0].hidden.len(), 2);
    }

    #[test]
    fn a_short_card_beside_others_may_run_on_to_two_lines() {
        let days = [d(2026, 9, 22)];
        let beside = [
            timed(utc_at(22, 13, 10), utc_at(22, 13, 40)),
            timed(utc_at(22, 13, 15), utc_at(22, 13, 45)),
        ];
        let card = &place(&days, &beside, &chrono::Utc)[0].cards[0];
        assert!(card.compact);
        assert!(card.reach > card.bottom);
        assert_eq!(card.lines, 2);
        let alone = place(&days, &beside[..1], &chrono::Utc);
        assert_eq!(alone[0].cards[0].reach, alone[0].cards[0].bottom);
        assert_eq!(alone[0].cards[0].lines, 1);
    }

    #[test]
    fn a_week_with_several_days_names_the_day_on_each_card() {
        let two = [d(2026, 9, 22), d(2026, 9, 23)];
        let one = [d(2026, 9, 22)];
        let meeting = [timed(utc_at(22, 9, 0), utc_at(22, 10, 0))];
        assert_eq!(
            place(&two, &meeting, &chrono::Utc)[0].cards[0].named_day,
            Some(d(2026, 9, 22))
        );
        assert_eq!(
            place(&one, &meeting, &chrono::Utc)[0].cards[0].named_day,
            None
        );
    }

    #[test]
    fn a_whole_day_timed_entry_goes_to_the_strip() {
        let days = [d(2026, 9, 22), d(2026, 9, 23)];
        let whole = timed(utc_at(22, 0, 0), utc_at(23, 0, 0));
        let meeting = timed(utc_at(22, 9, 0), utc_at(22, 9, 0) + HOUR_MS);
        let all = [whole, meeting];
        let columns = place(&days, &all, &chrono::Utc);
        assert_eq!(columns[0].cards.len(), 1, "only the meeting is on the grid");
        assert_eq!(columns[0].cards[0].index, 1);
        let strip = strip(&days, &all, &chrono::Utc);
        assert_eq!(strip.cards.len(), 1);
        assert_eq!(strip.cards[0].index, 0);
        assert_eq!((strip.cards[0].first, strip.cards[0].end), (0, 1));
        assert_eq!(strip.rows, 1);
    }

    #[test]
    fn five_all_day_events_fold_into_one_more_card_on_the_strip() {
        let days = [d(2026, 9, 22)];
        let all_day: Vec<Occurrence> = (0..5)
            .map(|_| {
                let mut o = timed(utc_at(22, 0, 0), utc_at(23, 0, 0));
                std::sync::Arc::make_mut(&mut o.event).all_day = true;
                o
            })
            .collect();
        let strip = strip(&days, &all_day, &chrono::Utc);
        assert_eq!(strip.cards.len(), layout::MOST_LANES - 1);
        assert_eq!(strip.more.len(), 1);
        assert_eq!(strip.more[0].hidden.len(), 2);
        assert_eq!(strip.rows, layout::MOST_LANES);
    }
}
