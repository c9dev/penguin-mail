//! What an event's block says: its time, its answer state and the name a
//! screen reader speaks. The GTK block and the Mac app's both draw from it.

use chrono::{DateTime, NaiveDate, TimeZone, Utc};
use mailrs_domain::EpochMillis;
use mailrs_domain::calendar::{Event, Occurrence, Status};
use mailrs_domain::invitation::Answer;
use mailrs_domain::translate::{fill, gettext};

/// An occurrence under this many milliseconds puts its time on the
/// title's own line, right-aligned, rather than a line under it.
pub const COMPACT_MS: EpochMillis = 45 * 60_000;

/// Whether the occurrence's length puts its time beside the title rather
/// than under it.
pub fn is_compact(start: EpochMillis, end: EpochMillis) -> bool {
    end - start < COMPACT_MS
}

/// How `event` stands with the reader: cancelled, declined, not answered
/// yet or answered Maybe, each drawn its own way (the dashed outline, the
/// strike-through, the dashed bar).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnswerState {
    Unanswered,
    Declined,
    Cancelled,
    Tentative,
    Answered,
}

/// Cancelled: the event's status says so, whatever the reader answered.
/// Unanswered: the account is a guest, not the organizer, and has not
/// answered. Declined: the account's own answer was No. Tentative: it was
/// Maybe, or the event is marked tentative.
pub fn answer_state(event: &Event) -> AnswerState {
    if event.status == Status::Cancelled {
        return AnswerState::Cancelled;
    }
    if event.my_answer == Some(Answer::No) {
        return AnswerState::Declined;
    }
    let unanswered = event
        .guests
        .iter()
        .any(|guest| guest.me && !guest.organizer && guest.answer.is_none());
    if unanswered {
        AnswerState::Unanswered
    } else if event.my_answer == Some(Answer::Maybe) || event.status == Status::Tentative {
        AnswerState::Tentative
    } else {
        AnswerState::Answered
    }
}

/// The line a screen reader adds after the block's name: what the dashed
/// outline, the strike-through or the loading icon already say to a
/// sighted reader. A pending change takes the word over an answer state,
/// since it is the account's own event most of the time a card is both.
pub fn description(event: &Event) -> String {
    if event.pending {
        return gettext("Waiting to be sent");
    }
    match answer_state(event) {
        AnswerState::Unanswered => gettext("Not answered yet"),
        AnswerState::Declined => gettext("Declined"),
        AnswerState::Cancelled => gettext("Canceled"),
        AnswerState::Tentative => gettext("Tentative"),
        AnswerState::Answered => String::new(),
    }
}

/// "10:00" or "10:00 AM" in `zone`'s local time, in the clock
/// [`crate::clock_format::current`] names.
pub fn clock<Z: TimeZone>(at: EpochMillis, zone: &Z) -> String
where
    Z::Offset: std::fmt::Display,
{
    DateTime::<Utc>::from_timestamp_millis(at)
        .map(|utc| crate::clock_format::time_text(utc.with_timezone(zone).time()))
        .unwrap_or_default()
}

/// What a screen reader says for the block: the title, the day when a
/// view shows several, the time and the calendar, or "all day" in place
/// of the time for an all-day event. Without the day, a week's five
/// Stand-ups would read alike.
pub fn accessible_name<Z: TimeZone>(
    o: &Occurrence,
    calendar_name: &str,
    day: Option<NaiveDate>,
    zone: &Z,
) -> String
where
    Z::Offset: std::fmt::Display,
{
    // Out of office, focus time and a birthday say so after the title,
    // since the stripes and the icon that show it are not spoken. A
    // title that is already the type's name says it once.
    let named = match super::kinds::kind_words(&o.event.kind) {
        Some(kind) if !kind.eq_ignore_ascii_case(o.event.title.trim()) => fill(
            &gettext("{title}, {kind}"),
            &[("title", &o.event.title), ("kind", &kind)],
        ),
        _ => o.event.title.clone(),
    };
    let title = match day {
        Some(day) => fill(
            &gettext("{title}, {day}"),
            &[
                ("title", &named),
                ("day", &crate::calendar_words::day_words(day)),
            ],
        ),
        None => named,
    };
    if o.event.all_day || crate::calendar_layout::whole_days(o.start, o.end, zone).is_some() {
        fill(
            &gettext("{title}, all day, {calendar}"),
            &[("title", &title), ("calendar", calendar_name)],
        )
    } else {
        fill(
            &gettext("{title}, {start} to {end}, {calendar}"),
            &[
                ("title", &title),
                ("start", &clock(o.start, zone)),
                ("end", &clock(o.end, zone)),
                ("calendar", calendar_name),
            ],
        )
    }
}

/// The block's time as words: the full line, "10:00–11:30", and the start
/// alone, which a compact block and a lane too narrow for both show.
pub fn time_words<Z: TimeZone>(o: &Occurrence, zone: &Z) -> (String, String)
where
    Z::Offset: std::fmt::Display,
{
    let start = clock(o.start, zone);
    let full = fill(
        &gettext("{start}–{end}"),
        &[("start", &start), ("end", &clock(o.end, zone))],
    );
    (full, start)
}

/// Whether the block covers whole days, so it shows no clock: an all-day
/// event, or a timed entry from midnight to midnight such as a whole-day
/// out of office.
pub fn is_whole_days<Z: TimeZone>(o: &Occurrence, zone: &Z) -> bool {
    o.event.all_day || crate::calendar_layout::whole_days(o.start, o.end, zone).is_some()
}

/// What a screen reader adds after the block's name: its state, and for a
/// block the person may move, the keys that move it.
pub fn drag_hint(event: &Event, movable: bool) -> String {
    let base = description(event);
    if !movable {
        return base;
    }
    let hint = gettext(
        "Shift+Up or Shift+Down moves it; Shift+Alt+Up or Shift+Alt+Down changes when it ends.",
    );
    if base.is_empty() {
        hint
    } else {
        fill(
            &gettext("{base} {hint}"),
            &[("base", &base), ("hint", &hint)],
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(all_day: bool, my_answer: Option<Answer>) -> Event {
        Event {
            title: "Quarterly review".into(),
            all_day,
            my_answer,
            ..Event::default()
        }
    }

    #[test]
    fn an_occurrence_under_forty_five_minutes_is_compact() {
        assert!(is_compact(0, 44 * 60_000));
        assert!(!is_compact(0, 45 * 60_000));
    }

    #[test]
    fn a_guest_with_no_answer_is_unanswered() {
        let mut event = event(false, None);
        event.guests.push(mailrs_domain::calendar::Guest {
            me: true,
            organizer: false,
            answer: None,
            ..Default::default()
        });
        assert_eq!(answer_state(&event), AnswerState::Unanswered);
        assert_eq!(description(&event), "Not answered yet");
    }

    #[test]
    fn declining_wins_over_an_empty_guest_answer() {
        let event = event(false, Some(Answer::No));
        assert_eq!(answer_state(&event), AnswerState::Declined);
        assert_eq!(description(&event), "Declined");
    }

    #[test]
    fn answering_maybe_is_tentative() {
        let event = event(false, Some(Answer::Maybe));
        assert_eq!(answer_state(&event), AnswerState::Tentative);
        assert_eq!(description(&event), "Tentative");
    }

    #[test]
    fn a_cancelled_event_is_named_over_the_answer() {
        let mut event = event(false, Some(Answer::No));
        event.status = Status::Cancelled;
        assert_eq!(answer_state(&event), AnswerState::Cancelled);
        assert_eq!(description(&event), "Canceled");
    }

    #[test]
    fn an_event_the_account_organizes_needs_no_answer() {
        let mut event = event(false, None);
        event.guests.push(mailrs_domain::calendar::Guest {
            me: true,
            organizer: true,
            answer: None,
            ..Default::default()
        });
        assert_eq!(answer_state(&event), AnswerState::Answered);
        assert_eq!(description(&event), "");
    }

    #[test]
    fn a_pending_change_is_named_over_an_answer_state() {
        let mut event = event(false, None);
        event.pending = true;
        event.guests.push(mailrs_domain::calendar::Guest {
            me: true,
            organizer: false,
            answer: None,
            ..Default::default()
        });
        assert_eq!(description(&event), "Waiting to be sent");
    }

    #[test]
    fn the_accessible_name_reads_the_time_and_the_calendar() {
        mailrs_domain::translate::set_date_locale("en_US");
        crate::locale_time::set_prefers_12_hour_for_test(false);
        let event = std::sync::Arc::new(event(false, None));
        let o = Occurrence {
            account_id: 1,
            event,
            start: 15 * 3_600_000,
            end: 16 * 3_600_000,
        };
        assert_eq!(
            accessible_name(&o, "Design team", None, &Utc),
            "Quarterly review, 15:00 to 16:00, Design team"
        );
    }

    #[test]
    fn a_block_in_a_week_names_its_day() {
        mailrs_domain::translate::set_date_locale("en_US");
        crate::locale_time::set_prefers_12_hour_for_test(false);
        let event = std::sync::Arc::new(event(false, None));
        let o = Occurrence {
            account_id: 1,
            event,
            start: 15 * 3_600_000,
            end: 16 * 3_600_000,
        };
        let monday = chrono::NaiveDate::from_ymd_opt(2026, 9, 21).unwrap();
        assert_eq!(
            accessible_name(&o, "Design team", Some(monday), &Utc),
            "Quarterly review, Monday 21, 15:00 to 16:00, Design team"
        );
    }

    #[test]
    fn an_all_day_block_in_a_week_names_its_day() {
        mailrs_domain::translate::set_date_locale("en_US");
        crate::locale_time::set_prefers_12_hour_for_test(false);
        let event = std::sync::Arc::new(event(true, None));
        let o = Occurrence {
            account_id: 1,
            event,
            start: 0,
            end: 24 * 3_600_000,
        };
        let monday = chrono::NaiveDate::from_ymd_opt(2026, 9, 21).unwrap();
        assert_eq!(
            accessible_name(&o, "Family", Some(monday), &Utc),
            "Quarterly review, Monday 21, all day, Family"
        );
    }

    #[test]
    fn an_out_of_office_block_says_what_it_is() {
        use mailrs_domain::calendar::{Decline, Kind};
        mailrs_domain::translate::set_date_locale("en_US");
        crate::locale_time::set_prefers_12_hour_for_test(false);
        let event = Event {
            kind: Kind::OutOfOffice(Decline::default()),
            ..event(false, None)
        };
        let o = Occurrence {
            account_id: 1,
            event: std::sync::Arc::new(event),
            start: 9 * 3_600_000,
            end: 17 * 3_600_000,
        };
        assert_eq!(
            accessible_name(&o, "Work", None, &Utc),
            "Quarterly review, Out of office, 09:00 to 17:00, Work"
        );
    }

    #[test]
    fn a_block_titled_with_its_type_says_it_once() {
        use mailrs_domain::calendar::{Decline, Kind};
        mailrs_domain::translate::set_date_locale("en_US");
        crate::locale_time::set_prefers_12_hour_for_test(false);
        let event = Event {
            kind: Kind::Focus(Decline::default()),
            title: "Focus time".into(),
            ..event(false, None)
        };
        let o = Occurrence {
            account_id: 1,
            event: std::sync::Arc::new(event),
            start: 9 * 3_600_000,
            end: 11 * 3_600_000,
        };
        assert_eq!(
            accessible_name(&o, "Work", None, &Utc),
            "Focus time, 09:00 to 11:00, Work"
        );
    }

    #[test]
    fn a_birthday_chip_says_it_is_a_birthday() {
        use mailrs_domain::calendar::Kind;
        mailrs_domain::translate::set_date_locale("en_US");
        crate::locale_time::set_prefers_12_hour_for_test(false);
        let event = Event {
            kind: Kind::Birthday,
            title: "Ana".into(),
            ..event(true, None)
        };
        let o = Occurrence {
            account_id: 1,
            event: std::sync::Arc::new(event),
            start: 0,
            end: 24 * 3_600_000,
        };
        assert_eq!(
            accessible_name(&o, "Birthdays", None, &Utc),
            "Ana, Birthday, all day, Birthdays"
        );
    }

    #[test]
    fn an_out_of_office_from_midnight_to_midnight_reads_all_day() {
        use mailrs_domain::calendar::{Decline, Kind};
        let event = Event {
            kind: Kind::OutOfOffice(Decline::default()),
            title: "Out of office".into(),
            ..event(false, None)
        };
        let o = Occurrence {
            account_id: 1,
            event: std::sync::Arc::new(event),
            start: 0,
            end: 24 * 3_600_000,
        };
        assert_eq!(
            accessible_name(&o, "Work", None, &Utc),
            "Out of office, all day, Work"
        );
    }

    #[test]
    fn an_all_day_event_reads_all_day() {
        mailrs_domain::translate::set_date_locale("en_US");
        crate::locale_time::set_prefers_12_hour_for_test(false);
        let event = std::sync::Arc::new(event(true, None));
        let o = Occurrence {
            account_id: 1,
            event,
            start: 0,
            end: 24 * 3_600_000,
        };
        assert_eq!(
            accessible_name(&o, "Family", None, &Utc),
            "Quarterly review, all day, Family"
        );
    }

    #[test]
    fn a_movable_block_adds_the_keys_to_its_description() {
        let pending = Event {
            pending: true,
            ..Event::default()
        };
        let hint = drag_hint(&pending, true);
        assert!(hint.starts_with("Waiting to be sent Shift+Up"));
        assert_eq!(drag_hint(&Event::default(), true), "Shift+Up or Shift+Down moves it; Shift+Alt+Up or Shift+Alt+Down changes when it ends.");
    }

    #[test]
    fn a_block_that_stays_put_says_only_its_state() {
        let pending = Event {
            pending: true,
            ..Event::default()
        };
        assert_eq!(drag_hint(&pending, false), "Waiting to be sent");
        assert_eq!(drag_hint(&Event::default(), false), "");
    }

    #[test]
    fn a_whole_day_entry_has_no_time_line() {
        let all_day = Occurrence {
            account_id: 1,
            event: std::sync::Arc::new(Event {
                all_day: true,
                ..Event::default()
            }),
            start: 0,
            end: 86_400_000,
        };
        assert!(is_whole_days(&all_day, &chrono::Utc));
        let meeting = Occurrence {
            end: 3_600_000,
            ..all_day.clone()
        };
        let timed = Occurrence {
            event: std::sync::Arc::new(Event::default()),
            ..meeting
        };
        assert!(!is_whole_days(&timed, &chrono::Utc));
    }
}
