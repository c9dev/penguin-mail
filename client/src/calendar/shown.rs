//! What the calendar view shows and how its controls read, worked out
//! without a widget: which grid a window of a given width gets, what the
//! view switch offers, what the arrows are called, where a step lands,
//! which events stay out, and which days the mini month marks.

use std::collections::HashSet;

use chrono::{DateTime, Days, Months, NaiveDate, TimeZone, Utc};
use mailrs_domain::calendar::Occurrence;
use mailrs_domain::invitation::Answer;
use mailrs_domain::translate::{fill_plural, gettext};
use mailrs_domain::{AccountId, EpochMillis};

pub use super::range::ViewKind;
use crate::settings::day_count;

/// What the calendar page has on screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Showing {
    Day,
    Week,
    Month,
    /// A grid of this many days, in a window of either width.
    Days(u8),
    /// The agenda, which a narrow window shows in place of a week or a
    /// month.
    Agenda,
}

/// The view a window gets for the grid the person picked. A narrow
/// window has no room for seven columns, so a week or a month becomes the
/// agenda; a day, or a few days picked as such, still draw.
pub fn showing(kind: ViewKind, narrow: bool) -> Showing {
    match (kind, narrow) {
        (ViewKind::Day, _) => Showing::Day,
        (ViewKind::Days(count), _) => Showing::Days(day_count(count)),
        (ViewKind::Agenda, _) | (_, true) => Showing::Agenda,
        (ViewKind::Week, false) => Showing::Week,
        (ViewKind::Month, false) => Showing::Month,
    }
}

/// The view switch's toggles by name, in the order they sit. "days"
/// stands for the view of days, whatever its count. A narrow window has
/// no switch, only the drop-down ([`offered`]).
pub const SWITCH: [&str; 5] = ["day", "days", "week", "month", "agenda"];

/// The drop-down's entries by name, in order: Day, each count of days,
/// then what a window of this width can draw. A narrow window shows the
/// agenda for a week or a month, so it lists "list" in their place.
pub fn offered(narrow: bool) -> Vec<&'static str> {
    let mut names = vec!["day"];
    names.extend(DAY_NAMES);
    match narrow {
        true => names.push("list"),
        false => names.extend(["week", "month", "agenda"]),
    }
    names
}

/// The entry for each of [`crate::settings::DAY_CHOICES`], in its order.
pub const DAY_NAMES: [&str; 5] = ["2-days", "3-days", "4-days", "5-days", "7-days"];

/// The count a [`DAY_NAMES`] entry stands for.
fn count_of(name: &str) -> Option<u8> {
    let at = DAY_NAMES.iter().position(|n| *n == name)?;
    crate::settings::DAY_CHOICES.get(at).copied()
}

/// The name of the toggle that stands for `showing`.
pub fn toggle_name(showing: Showing) -> &'static str {
    match showing {
        Showing::Day => "day",
        Showing::Days(_) => "days",
        Showing::Week => "week",
        Showing::Month => "month",
        Showing::Agenda => "list",
    }
}

/// The drop-down's entry for what a window of this width shows: a view of
/// days names its count, the others their toggle.
pub fn choice_name(kind: ViewKind, narrow: bool) -> &'static str {
    match showing(kind, narrow) {
        Showing::Days(count) => crate::settings::DAY_CHOICES
            .iter()
            .position(|c| *c == count)
            .map_or(DAY_NAMES[0], |at| DAY_NAMES[at]),
        _ => active_toggle(kind, narrow),
    }
}

/// "3 Days".
pub fn days_label(count: u8) -> String {
    fill_plural(
        "{count} Day",
        "{count} Days",
        usize::from(count),
        &[("count", &count.to_string())],
    )
}

/// The words on the entry named `name`, and on the view menu while it
/// stands for that entry. Both "list", a narrow window's entry, and
/// "agenda" show the agenda, so both say Agenda.
pub fn toggle_label(name: &str) -> String {
    match name {
        "day" => gettext("Day"),
        "week" => gettext("Week"),
        "month" => gettext("Month"),
        _ => count_of(name).map_or_else(|| gettext("Agenda"), days_label),
    }
}

/// The toggle to mark for the view the person picked in a window of this
/// width: the agenda is the "list" toggle in a narrow window and the
/// "agenda" toggle in a wide one.
pub fn active_toggle(kind: ViewKind, narrow: bool) -> &'static str {
    match showing(kind, narrow) {
        Showing::Agenda if !narrow => "agenda",
        other => toggle_name(other),
    }
}

/// The grid a toggle or a drop-down entry picks. "days" alone names no
/// count, which its caller remembers. "list" is not a grid of its own: it stands for
/// the week or month the person had before Day, `before_day`, which a
/// wider window shows again.
pub fn kind_for(name: &str, before_day: ViewKind) -> Option<ViewKind> {
    match name {
        "day" => Some(ViewKind::Day),
        "week" => Some(ViewKind::Week),
        "month" => Some(ViewKind::Month),
        "agenda" => Some(ViewKind::Agenda),
        "list" => Some(before_day),
        _ => count_of(name).map(ViewKind::Days),
    }
}

/// Whether a scrolled list has come within `margin` of its bottom, so
/// the next days should load. `value` is the scroll offset, `page` the
/// viewport's height and `upper` the content's. Content shorter than the
/// viewport is at its end.
pub fn near_end(value: f64, page: f64, upper: f64, margin: f64) -> bool {
    value + page >= upper - margin
}

/// The accessible names of the back and forward arrows, which are icons
/// alone.
pub fn arrow_names(showing: Showing) -> (String, String) {
    match showing {
        Showing::Day => (gettext("Previous Day"), gettext("Next Day")),
        Showing::Days(count) => {
            let number = count.to_string();
            let values = [("count", number.as_str())];
            let count = usize::from(count);
            (
                fill_plural(
                    "Previous {count} Day",
                    "Previous {count} Days",
                    count,
                    &values,
                ),
                fill_plural("Next {count} Day", "Next {count} Days", count, &values),
            )
        }
        Showing::Week => (gettext("Previous Week"), gettext("Next Week")),
        Showing::Month | Showing::Agenda => (gettext("Previous Month"), gettext("Next Month")),
    }
}

/// The day the view holds after `by` steps of `kind` from `day`. A week
/// keeps its weekday and a month its date where the month has one, so
/// switching to Day after a few steps lands where the person was looking.
pub fn stepped(kind: ViewKind, day: NaiveDate, by: i32) -> NaiveDate {
    let count = by.unsigned_abs();
    let back = by < 0;
    let each = match kind {
        ViewKind::Day => 1,
        // A view of days steps by its count.
        ViewKind::Days(days) => day_count(days),
        ViewKind::Week => 7,
        ViewKind::Month | ViewKind::Agenda => {
            let months = Months::new(count);
            let moved = if back {
                day.checked_sub_months(months)
            } else {
                day.checked_add_months(months)
            };
            return moved.unwrap_or(day);
        }
    };
    let days = Days::new(u64::from(each) * u64::from(count));
    let moved = if back {
        day.checked_sub_days(days)
    } else {
        day.checked_add_days(days)
    };
    moved.unwrap_or(day)
}

/// Whether an occurrence shows as an event: a working location never
/// does, and one the person declined stays out unless they asked to see
/// declined events, or `pending` names it. `pending` is the account,
/// calendar, event id and start of the occurrence Show
/// in Calendar (or a reminder, or a turned-down toast) asked the view to
/// open, drawn even declined so the popover has something to point at.
pub fn keep(
    o: &Occurrence,
    show_declined: bool,
    pending: Option<&(AccountId, String, String, EpochMillis)>,
) -> bool {
    // A working location is a word under its day's heading, never a
    // block, a list row or a dot.
    if !super::kinds::on_grid(&o.event.kind) {
        return false;
    }
    show_declined
        || o.event.my_answer != Some(Answer::No)
        || pending.is_some_and(|(account_id, calendar, id, start)| {
            *account_id == o.account_id
                && *calendar == o.event.calendar
                && *id == o.event.id
                && *start == o.start
        })
}

/// The days among `count` days from `first` that hold an event, for the
/// mini month's dots. A timed event marks each local day it touches; an
/// all-day event its own UTC dates, never shifted by the zone.
pub fn busy_days<Z: TimeZone>(
    occurrences: &[Occurrence],
    first: NaiveDate,
    count: u32,
    zone: &Z,
) -> HashSet<NaiveDate> {
    let last = first + Days::new(u64::from(count.max(1) - 1));
    let mut busy = HashSet::new();
    for o in occurrences {
        let (Some(start), Some(end)) = (date_of(o.start, o.event.all_day, zone), {
            // The end is exclusive: an event that stops at midnight has
            // left the day that starts there.
            let end = if o.end > o.start { o.end - 1 } else { o.end };
            date_of(end, o.event.all_day, zone)
        }) else {
            continue;
        };
        let mut day = start.max(first);
        let stop = end.min(last);
        while day <= stop {
            busy.insert(day);
            day = day + Days::new(1);
        }
    }
    busy
}

/// The date `at` falls on: the UTC date for an all-day event, the local
/// date otherwise.
fn date_of<Z: TimeZone>(at: EpochMillis, all_day: bool, zone: &Z) -> Option<NaiveDate> {
    let utc = DateTime::<Utc>::from_timestamp_millis(at)?;
    Some(match all_day {
        true => utc.date_naive(),
        false => utc.with_timezone(zone).date_naive(),
    })
}

/// Whether Tab and a screen reader reach the carousel page at
/// `position`. The pages either side hold the ranges a swipe would
/// bring in; they sit off screen, so they are neither focusable nor
/// read out.
pub fn reachable(position: usize) -> bool {
    position == 1
}

/// The carousel's pages after a step `by` one range, as the positions
/// they held before: forward, the far left page goes round to the right
/// end; back, the far right page goes round to the left.
pub fn after_step(by: i32) -> [usize; 3] {
    match by {
        1 => [1, 2, 0],
        _ => [2, 0, 1],
    }
}

/// Where the keyboard focus goes once the calendar has taken away the
/// widget that held it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refocus {
    /// The first event of the range now on screen.
    FirstEvent,
    /// The event the popover was opened from.
    Anchor,
    /// The Today button, which is always there.
    Today,
}

/// Where the focus goes when a range's page replaces the one that held
/// it: `had_focus` says the old page held it, `has_event` that the new
/// one has an event to take it. Focus that was elsewhere stays there.
pub fn refocus(had_focus: bool, has_event: bool) -> Option<Refocus> {
    match (had_focus, has_event) {
        (false, _) => None,
        (true, true) => Some(Refocus::FirstEvent),
        (true, false) => Some(Refocus::Today),
    }
}

/// Whether a carousel step that lands on a page still reading owes it
/// the focus, rather than moving the focus to Today at once: true when
/// the old page held the focus and the page it steps onto has no event
/// yet, since its read may simply not have answered. Landing on a page
/// that already has an event, or that never held the focus, decides at
/// once through [`refocus`] instead.
pub fn owed_after_step(had_focus: bool, has_event: bool) -> bool {
    had_focus && !has_event
}

/// Where the focus goes when the event popover closes: back to the event
/// it came from while that is still on screen, else to Today, so the
/// calendar's keys still answer.
pub fn after_popover(anchor_on_screen: bool) -> Refocus {
    match anchor_on_screen {
        true => Refocus::Anchor,
        false => Refocus::Today,
    }
}

/// Where a press outside the open event popover landed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pressed {
    /// On an event in the calendar's views.
    OnEvent,
    /// Anywhere else in the calendar's views, such as empty time.
    InCalendar,
    /// Outside the views: the Mail and Calendar switch, the sidebar, the
    /// header's buttons.
    Elsewhere,
}

/// Whether a press outside the open event popover, which closes it, goes
/// on to the widget under the pointer. A press on an event does, so a
/// double click still opens the editor and a press on another event
/// opens that one's popover, and so does a press outside the calendar's
/// views, which would otherwise take a second press to do its work. On
/// empty time the grid would open quick add on the release, and the next
/// click would go to closing that, so a press there only closes.
pub fn press_goes_on(pressed: Pressed) -> bool {
    pressed != Pressed::InCalendar
}

/// What a read of the days before the narrow list leaves to add: the
/// occurrences that end by `listed_from`, where the list's own reads
/// begin. The store returns every occurrence that overlaps a read, so
/// one that runs on into the listed days came back with those days
/// already, and adding it again would list it twice.
pub fn not_yet_listed(found: Vec<Occurrence>, listed_from: EpochMillis) -> Vec<Occurrence> {
    found.into_iter().filter(|o| o.end <= listed_from).collect()
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use chrono::{NaiveDate, TimeZone};
    use mailrs_domain::calendar::{Event, Occurrence};
    use mailrs_domain::invitation::Answer;

    use super::*;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    fn lisbon(y: i32, m: u32, day: u32, h: u32, min: u32) -> i64 {
        chrono_tz::Europe::Lisbon
            .with_ymd_and_hms(y, m, day, h, min, 0)
            .unwrap()
            .timestamp_millis()
    }

    fn utc_midnight(date: NaiveDate) -> i64 {
        date.and_hms_opt(0, 0, 0)
            .unwrap()
            .and_utc()
            .timestamp_millis()
    }

    #[test]
    fn an_earlier_read_drops_an_event_that_runs_into_the_listed_days() {
        // The list starts on the 25th; Lisbon offsite runs 24 to 25 and
        // came back with the first read already.
        let listed_from = lisbon(2026, 9, 25, 0, 0);
        let offsite = occurrence(
            true,
            utc_midnight(d(2026, 9, 24)),
            utc_midnight(d(2026, 9, 26)),
            None,
        );
        let workshop = occurrence(
            false,
            lisbon(2026, 9, 24, 11, 0),
            lisbon(2026, 9, 24, 13, 0),
            None,
        );
        let kept = not_yet_listed(vec![offsite, workshop.clone()], listed_from);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].start, workshop.start);
    }

    #[test]
    fn an_earlier_read_keeps_an_event_that_ends_as_the_list_begins() {
        let listed_from = lisbon(2026, 9, 25, 0, 0);
        let late = occurrence(false, lisbon(2026, 9, 24, 23, 0), listed_from, None);
        assert_eq!(not_yet_listed(vec![late], listed_from).len(), 1);
    }

    #[test]
    fn tab_reaches_only_the_middle_page() {
        let reached: Vec<bool> = (0..3).map(reachable).collect();
        assert_eq!(reached, vec![false, true, false]);
    }

    #[test]
    fn a_step_forward_puts_the_right_page_in_the_middle() {
        let order = after_step(1);
        assert_eq!(order, [1, 2, 0]);
        assert!(reachable(order.iter().position(|&old| old == 2).unwrap()));
    }

    #[test]
    fn a_step_back_puts_the_left_page_in_the_middle() {
        let order = after_step(-1);
        assert_eq!(order, [2, 0, 1]);
        assert!(reachable(order.iter().position(|&old| old == 0).unwrap()));
    }

    #[test]
    fn a_new_page_takes_the_focus_it_replaced_on_its_first_event() {
        assert_eq!(refocus(true, true), Some(Refocus::FirstEvent));
    }

    #[test]
    fn a_new_page_with_no_events_gives_the_focus_to_today() {
        assert_eq!(refocus(true, false), Some(Refocus::Today));
    }

    #[test]
    fn a_new_page_leaves_the_focus_alone_when_it_was_elsewhere() {
        assert_eq!(refocus(false, true), None);
    }

    #[test]
    fn a_step_onto_a_page_still_reading_owes_the_focus() {
        assert!(owed_after_step(true, false));
        assert!(
            !owed_after_step(true, true),
            "an event already there decides at once"
        );
        assert!(
            !owed_after_step(false, false),
            "focus that was elsewhere is not owed anything"
        );
    }

    #[test]
    fn a_closed_popover_gives_the_focus_back_to_its_event() {
        assert_eq!(after_popover(true), Refocus::Anchor);
    }

    #[test]
    fn a_closed_popover_whose_event_went_gives_the_focus_to_today() {
        assert_eq!(after_popover(false), Refocus::Today);
    }

    #[test]
    fn a_press_on_empty_time_that_closes_the_popover_does_nothing_more() {
        assert!(
            !press_goes_on(Pressed::InCalendar),
            "the grid would open quick add on the release"
        );
    }

    #[test]
    fn a_press_on_an_event_that_closes_the_popover_still_reaches_the_event() {
        // The second press of a double click lands on the event while its
        // popover is open, and has to reach it to open the editor.
        assert!(press_goes_on(Pressed::OnEvent));
    }

    #[test]
    fn a_press_outside_the_calendar_that_closes_the_popover_still_does_its_work() {
        // The Mail switch, the sidebar and the header's buttons took a
        // second press while the first only closed the popover.
        assert!(press_goes_on(Pressed::Elsewhere));
    }

    fn occurrence(all_day: bool, start: i64, end: i64, my_answer: Option<Answer>) -> Occurrence {
        Occurrence {
            account_id: 1,
            event: Arc::new(Event {
                all_day,
                start,
                end,
                my_answer,
                ..Default::default()
            }),
            start,
            end,
        }
    }

    #[test]
    fn a_wide_window_shows_the_grid_it_was_asked_for() {
        assert_eq!(showing(ViewKind::Week, false), Showing::Week);
        assert_eq!(showing(ViewKind::Month, false), Showing::Month);
        assert_eq!(showing(ViewKind::Day, false), Showing::Day);
    }

    #[test]
    fn a_narrow_window_lists_in_place_of_the_week_and_the_month() {
        assert_eq!(showing(ViewKind::Week, true), Showing::Agenda);
        assert_eq!(showing(ViewKind::Month, true), Showing::Agenda);
        assert_eq!(showing(ViewKind::Day, true), Showing::Day);
    }

    #[test]
    fn a_narrow_drop_down_offers_day_the_counts_and_the_agenda() {
        assert_eq!(
            offered(true),
            [
                "day", "2-days", "3-days", "4-days", "5-days", "7-days", "list"
            ]
        );
    }

    #[test]
    fn a_wide_drop_down_offers_every_view() {
        assert_eq!(
            offered(false),
            [
                "day", "2-days", "3-days", "4-days", "5-days", "7-days", "week", "month", "agenda"
            ]
        );
    }

    #[test]
    fn a_view_of_days_draws_its_grid_in_either_window() {
        for narrow in [false, true] {
            assert_eq!(showing(ViewKind::Days(7), narrow), Showing::Days(7));
            assert_eq!(active_toggle(ViewKind::Days(5), narrow), "days");
            assert_eq!(choice_name(ViewKind::Days(5), narrow), "5-days");
        }
        assert_eq!(showing(ViewKind::Days(0), false), Showing::Days(3));
    }

    #[test]
    fn each_count_has_its_entry_its_words_and_its_view() {
        for (name, count) in DAY_NAMES.into_iter().zip(crate::settings::DAY_CHOICES) {
            assert_eq!(toggle_label(name), format!("{count} Days"));
            assert_eq!(kind_for(name, ViewKind::Week), Some(ViewKind::Days(count)));
            assert_eq!(choice_name(ViewKind::Days(count), false), name);
        }
        assert_eq!(
            arrow_names(Showing::Days(3)),
            ("Previous 3 Days".to_string(), "Next 3 Days".to_string())
        );
    }

    #[test]
    fn a_view_of_days_steps_by_its_count() {
        let from = d(2026, 12, 28);
        assert_eq!(stepped(ViewKind::Days(3), from, 2), d(2027, 1, 3));
        assert_eq!(stepped(ViewKind::Days(3), from, -1), d(2026, 12, 25));
    }

    #[test]
    fn a_wide_window_shows_the_agenda_as_the_list() {
        assert_eq!(showing(ViewKind::Agenda, false), Showing::Agenda);
        assert_eq!(showing(ViewKind::Agenda, true), Showing::Agenda);
    }

    #[test]
    fn both_toggles_that_show_the_agenda_say_agenda() {
        // A narrow window's "list" toggle shows the same view the wide
        // switch calls Agenda, so it carries the same word.
        assert_eq!(toggle_label("list"), "Agenda");
        assert_eq!(toggle_label("agenda"), "Agenda");
    }

    #[test]
    fn the_grid_toggles_name_their_grid() {
        assert_eq!(toggle_label("day"), "Day");
        assert_eq!(toggle_label("week"), "Week");
        assert_eq!(toggle_label("month"), "Month");
    }

    #[test]
    fn the_agenda_toggle_picks_the_agenda_and_the_list_toggle_keeps_the_grid() {
        assert_eq!(kind_for("agenda", ViewKind::Month), Some(ViewKind::Agenda));
        assert_eq!(kind_for("list", ViewKind::Week), Some(ViewKind::Week));
    }

    #[test]
    fn the_agenda_marks_its_own_toggle_in_a_wide_window_and_list_in_a_narrow_one() {
        assert_eq!(active_toggle(ViewKind::Agenda, false), "agenda");
        assert_eq!(active_toggle(ViewKind::Agenda, true), "list");
        assert_eq!(active_toggle(ViewKind::Week, false), "week");
    }

    #[test]
    fn stepping_the_agenda_moves_by_months() {
        assert_eq!(stepped(ViewKind::Agenda, d(2026, 3, 15), 1), d(2026, 4, 15));
    }

    #[test]
    fn the_end_is_near_within_the_margin_of_the_bottom() {
        // 1000px of content in a 400px window, 200px margin.
        assert!(!near_end(300.0, 400.0, 1000.0, 200.0));
        assert!(near_end(400.0, 400.0, 1000.0, 200.0));
        assert!(near_end(600.0, 400.0, 1000.0, 200.0));
    }

    #[test]
    fn content_that_fits_the_window_is_at_its_end() {
        assert!(near_end(0.0, 400.0, 250.0, 200.0));
    }

    #[test]
    fn each_view_names_the_toggle_that_shows_it() {
        for view in [
            Showing::Day,
            Showing::Days(3),
            Showing::Week,
            Showing::Month,
        ] {
            assert!(SWITCH.contains(&toggle_name(view)));
        }
        assert!(offered(true).contains(&toggle_name(Showing::Agenda)));
    }

    #[test]
    fn list_goes_back_to_the_grid_that_was_there_before_day() {
        assert_eq!(kind_for("list", ViewKind::Month), Some(ViewKind::Month));
        assert_eq!(kind_for("day", ViewKind::Month), Some(ViewKind::Day));
        assert_eq!(kind_for("week", ViewKind::Month), Some(ViewKind::Week));
        assert_eq!(kind_for("nothing", ViewKind::Month), None);
    }

    #[test]
    fn the_arrows_name_the_range_they_move_by() {
        mailrs_domain::translate::set_date_locale("en_US");
        assert_eq!(
            arrow_names(Showing::Week),
            ("Previous Week".to_string(), "Next Week".to_string())
        );
        assert_eq!(arrow_names(Showing::Day).0, "Previous Day");
        assert_eq!(arrow_names(Showing::Month).1, "Next Month");
    }

    #[test]
    fn a_step_keeps_the_weekday_and_a_month_keeps_the_date() {
        assert_eq!(stepped(ViewKind::Week, d(2026, 9, 23), 1), d(2026, 9, 30));
        assert_eq!(stepped(ViewKind::Day, d(2026, 9, 23), -1), d(2026, 9, 22));
        assert_eq!(stepped(ViewKind::Month, d(2026, 1, 31), 1), d(2026, 2, 28));
        assert_eq!(stepped(ViewKind::Month, d(2026, 3, 15), -2), d(2026, 1, 15));
    }

    #[test]
    fn a_working_location_is_never_drawn_as_an_event() {
        use mailrs_domain::calendar::{Kind, Workplace};
        let mut home = occurrence(true, 0, 1, None);
        Arc::make_mut(&mut home.event).kind = Kind::WorkingLocation(Workplace::Home);
        assert!(
            !keep(&home, true, None),
            "it shows under the day's heading instead"
        );
    }

    #[test]
    fn a_declined_event_stays_out_unless_asked_for() {
        let declined = occurrence(false, 0, 1, Some(Answer::No));
        let maybe = occurrence(false, 0, 1, Some(Answer::Maybe));
        assert!(!keep(&declined, false, None));
        assert!(keep(&declined, true, None));
        assert!(keep(&maybe, false, None));
    }

    #[test]
    fn a_declined_event_being_opened_stays_drawn() {
        let declined = occurrence(false, 1_000, 2_000, Some(Answer::No));
        let pending = (
            declined.account_id,
            declined.event.calendar.clone(),
            declined.event.id.clone(),
            declined.start,
        );
        assert!(
            keep(&declined, false, Some(&pending)),
            "the occurrence being opened is drawn even when declined"
        );

        const WEEK: EpochMillis = 7 * 24 * 3_600_000;
        let later = occurrence(false, 1_000 + WEEK, 2_000 + WEEK, Some(Answer::No));
        assert!(
            !keep(&later, false, Some(&pending)),
            "a later occurrence of the same series is not the one being opened"
        );

        let other_account = Occurrence {
            account_id: declined.account_id + 1,
            ..declined
        };
        assert!(
            !keep(&other_account, false, Some(&pending)),
            "the same event on another account is not the one being opened"
        );
    }

    #[test]
    fn busy_days_mark_each_local_day_a_timed_event_touches() {
        let late = occurrence(
            false,
            lisbon(2026, 9, 23, 22, 0),
            lisbon(2026, 9, 24, 1, 0),
            None,
        );
        let days = busy_days(&[late], d(2026, 9, 21), 42, &chrono_tz::Europe::Lisbon);
        let mut days: Vec<NaiveDate> = days.into_iter().collect();
        days.sort();
        assert_eq!(days, [d(2026, 9, 23), d(2026, 9, 24)]);
    }

    #[test]
    fn an_event_ending_at_midnight_leaves_the_next_day_free() {
        let evening = occurrence(
            false,
            lisbon(2026, 9, 23, 20, 0),
            lisbon(2026, 9, 24, 0, 0),
            None,
        );
        let days = busy_days(&[evening], d(2026, 9, 21), 42, &chrono_tz::Europe::Lisbon);
        assert_eq!(days.len(), 1);
        assert!(days.contains(&d(2026, 9, 23)));
    }

    #[test]
    fn busy_days_read_an_all_day_event_by_its_utc_dates() {
        // A two-day all-day event, which a zone west of UTC must not move
        // a day early.
        let trip = occurrence(
            true,
            utc_midnight(d(2026, 9, 24)),
            utc_midnight(d(2026, 9, 26)),
            None,
        );
        let days = busy_days(&[trip], d(2026, 9, 21), 42, &chrono_tz::America::New_York);
        let mut days: Vec<NaiveDate> = days.into_iter().collect();
        days.sort();
        assert_eq!(days, [d(2026, 9, 24), d(2026, 9, 25)]);
    }

    #[test]
    fn busy_days_stay_inside_the_days_asked_about() {
        let long = occurrence(
            true,
            utc_midnight(d(2026, 1, 1)),
            utc_midnight(d(2027, 1, 1)),
            None,
        );
        let days = busy_days(&[long], d(2026, 9, 21), 42, &chrono::Utc);
        assert_eq!(days.len(), 42);
    }
}
