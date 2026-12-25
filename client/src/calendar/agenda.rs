//! How the agenda groups and words its rows: sorted into days, all-day
//! first, with each day's heading. The GTK list and the Mac app's draw
//! from it.

use chrono::{NaiveDate, TimeZone};
use mailrs_domain::calendar::Occurrence;
use mailrs_domain::translate::{fill, gettext};
use mailrs_domain::{AccountId, EpochMillis};

use crate::calendar_words as words;

/// The class that marks how the account stands with an event: an
/// unanswered invitation becomes a ring, as Week and Month draw such an
/// event dashed, and a declined or canceled one fades, as they strike it.
pub fn answer_mark(event: &mailrs_domain::calendar::Event) -> Option<&'static str> {
    use super::block::AnswerState;
    match super::block::answer_state(event) {
        AnswerState::Unanswered => Some("unanswered"),
        AnswerState::Declined | AnswerState::Cancelled => Some("faded"),
        AnswerState::Tentative | AnswerState::Answered => None,
    }
}

/// One row's data: the occurrence, the local date it groups under, and
/// the heading its section shares, computed once in [`Agenda::show`] or
/// [`Agenda::prepend`] so neither the row factory nor the header
/// factory needs the zone again. `date` is kept on the row, rather than
/// alongside it, so [`AgendaModel::prepend_rows`] can recompute every
/// section boundary after splicing old and new rows together.
#[derive(Debug, Clone)]
pub struct Row {
    pub occurrence: Occurrence,
    pub date: NaiveDate,
    pub heading: String,
}

/// Turns `occurrences` into rows in the order the agenda always shows
/// them: earliest date first, an all-day occurrence before a timed one
/// on the same date, then by start time. Shared by [`Agenda::show`],
/// which replaces every row, and [`Agenda::prepend`], which adds rows
/// before them.
pub fn sorted_rows<Z: TimeZone>(occurrences: &[Occurrence], zone: &Z) -> Vec<Row> {
    days_of(occurrences, zone)
        .into_iter()
        .flat_map(|(date, day)| {
            let heading = words::full_date_words(date);
            day.into_iter().map(move |occurrence| Row {
                heading: heading.clone(),
                date,
                occurrence,
            })
        })
        .collect()
}

/// `occurrences` grouped into days, earliest first; within a day an
/// all-day occurrence comes before a timed one, then by start time.
pub fn days_of<Z: TimeZone>(
    occurrences: &[Occurrence],
    zone: &Z,
) -> Vec<(NaiveDate, Vec<Occurrence>)> {
    let mut dated: Vec<(NaiveDate, Occurrence)> = occurrences
        .iter()
        .map(|o| (agenda_date(o, zone), o.clone()))
        .collect();
    dated.sort_by_key(|(date, o)| (*date, !o.event.all_day, o.start));
    let mut days: Vec<(NaiveDate, Vec<Occurrence>)> = Vec::new();
    for (date, o) in dated {
        match days.last_mut() {
            Some((last, day)) if *last == date => day.push(o),
            _ => days.push((date, vec![o])),
        }
    }
    days
}

/// The occurrences that group under `first` to `last`. A read of later
/// days also returns an event that began before them and runs into them,
/// which the list already shows under its own first day, and one that
/// begins after them, since a read ends at local midnight, which west of
/// UTC is after the UTC midnight an all-day event begins at.
pub fn starting_from<Z: TimeZone>(
    occurrences: &[Occurrence],
    first: NaiveDate,
    last: NaiveDate,
    zone: &Z,
) -> Vec<Occurrence> {
    occurrences
        .iter()
        .filter(|o| (first..=last).contains(&agenda_date(o, zone)))
        .cloned()
        .collect()
}

/// The local date a row groups under: an all-day occurrence by its own
/// UTC date, a timed one by local wall time. An all-day event's
/// midnights are UTC's, and read in local time west of UTC they would
/// land on the day before.
pub fn agenda_date<Z: TimeZone>(o: &Occurrence, zone: &Z) -> NaiveDate {
    let start: EpochMillis = o.start;
    let utc = chrono::DateTime::<chrono::Utc>::from_timestamp_millis(start).unwrap_or_default();
    if o.event.all_day {
        utc.date_naive()
    } else {
        utc.with_timezone(zone).date_naive()
    }
}

/// Drops a declined event unless `show_declined` keeps it or `pending`
/// names it, and logs once when `found` came back full: the read's limit
/// may have cut `first`..`last` short.
pub fn keep_agenda_events(
    found: Vec<Occurrence>,
    show_declined: bool,
    pending: Option<&(AccountId, String, String, EpochMillis)>,
    first: NaiveDate,
    last: NaiveDate,
) -> Vec<Occurrence> {
    if found.len() >= super::run::MOST_EVENTS {
        tracing::info!(
            %first,
            %last,
            "the calendar list holds more events than one read shows"
        );
    }
    found
        .into_iter()
        .filter(|o| super::shown::keep(o, show_declined, pending))
        .collect()
}

/// What a row is named: its title, its kind when the title does not say
/// so (the stripes and the icon that show it are not spoken), when it
/// is and which calendar it is on.
pub fn row_words<Z: TimeZone>(o: &Occurrence, calendar_name: &str, zone: &Z) -> String
where
    Z::Offset: std::fmt::Display,
{
    let titled = match super::kinds::kind_words(&o.event.kind) {
        Some(kind) if !kind.eq_ignore_ascii_case(o.event.title.trim()) => fill(
            &gettext("{title}, {kind}"),
            &[("title", &o.event.title), ("kind", &kind)],
        ),
        _ => o.event.title.clone(),
    };
    fill(
        &gettext("{title}, {when}, {calendar}"),
        &[
            ("title", &titled),
            ("when", &words::when_words(o, zone)),
            ("calendar", calendar_name),
        ],
    )
}

/// The dim line that says the copy holds nothing earlier.
pub fn no_earlier_words() -> String {
    gettext("Nothing earlier on this computer")
}

/// The section boundaries [`model::AgendaModel`] answers with: one run
/// per stretch of consecutive equal dates in `dates`. [`Agenda::show`]
/// sorts occurrences by date first, so each date's rows are already
/// contiguous.
pub fn sections_of(dates: &[NaiveDate]) -> Vec<(u32, u32)> {
    let mut sections = Vec::new();
    let mut start = 0usize;
    for i in 1..=dates.len() {
        if i == dates.len() || dates[i] != dates[start] {
            sections.push((start as u32, i as u32));
            start = i;
        }
    }
    sections
}

/// Whether the row at `position` is the first of its date in `sections`,
/// and so draws the date's heading above itself.
pub fn opens_section(sections: &[(u32, u32)], position: u32) -> bool {
    sections.iter().any(|&(start, _)| start == position)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    #[test]
    fn sections_of_groups_consecutive_equal_dates() {
        let dates = [
            d(2026, 9, 23),
            d(2026, 9, 23),
            d(2026, 9, 24),
            d(2026, 9, 25),
            d(2026, 9, 25),
        ];
        assert_eq!(sections_of(&dates), vec![(0, 2), (2, 3), (3, 5)]);
    }

    fn timed(start: i64) -> Occurrence {
        Occurrence {
            account_id: 1,
            event: std::sync::Arc::new(mailrs_domain::calendar::Event {
                start,
                end: start + 3_600_000,
                ..Default::default()
            }),
            start,
            end: start + 3_600_000,
        }
    }

    fn invitation(
        answer: Option<mailrs_domain::invitation::Answer>,
    ) -> mailrs_domain::calendar::Event {
        mailrs_domain::calendar::Event {
            guests: vec![mailrs_domain::calendar::Guest {
                me: true,
                organizer: false,
                answer,
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    #[test]
    fn a_row_says_its_kind_unless_its_title_already_does() {
        let mut o = timed(1_000);
        let mut event = (*o.event).clone();
        event.title = "Deep work".into();
        event.kind = mailrs_domain::calendar::Kind::Focus(Default::default());
        o.event = std::sync::Arc::new(event.clone());
        let said = row_words(&o, "Work", &chrono::Utc);
        assert!(said.starts_with("Deep work, Focus time, "), "{said}");
        assert!(said.ends_with(", Work"), "{said}");
        event.title = "Focus time".into();
        o.event = std::sync::Arc::new(event);
        assert!(row_words(&o, "Work", &chrono::Utc).starts_with("Focus time, "));
        assert!(!row_words(&o, "Work", &chrono::Utc).contains("Focus time, Focus time"));
    }

    #[test]
    fn a_declined_event_stays_out_of_the_agenda_unless_asked_for() {
        let day = d(2026, 9, 24);
        let mut declined = timed(1_000);
        let mut event = (*declined.event).clone();
        event.my_answer = Some(mailrs_domain::invitation::Answer::No);
        declined.event = std::sync::Arc::new(event);
        let kept = timed(2_000);
        let found = vec![declined.clone(), kept.clone()];
        let shown = keep_agenda_events(found.clone(), false, None, day, day);
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].start, 2_000);
        assert_eq!(
            keep_agenda_events(found.clone(), true, None, day, day).len(),
            2
        );
        // The one a reminder or a search result is about to open stays.
        let pending = (
            declined.account_id,
            declined.event.calendar.clone(),
            declined.event.id.clone(),
            declined.start,
        );
        assert_eq!(
            keep_agenda_events(found, false, Some(&pending), day, day).len(),
            2
        );
    }

    #[test]
    fn an_unanswered_invitation_takes_the_ring_the_grids_dash_stands_for() {
        assert_eq!(answer_mark(&invitation(None)), Some("unanswered"));
    }

    #[test]
    fn a_declined_or_canceled_event_fades_its_dot() {
        let mut event = timed(0).event;
        std::sync::Arc::make_mut(&mut event).status = mailrs_domain::calendar::Status::Cancelled;
        assert_eq!(answer_mark(&event), Some("faded"));
    }

    #[test]
    fn an_answered_or_own_event_takes_no_ring() {
        assert_eq!(
            answer_mark(&invitation(Some(mailrs_domain::invitation::Answer::Yes))),
            None
        );
        assert_eq!(answer_mark(&timed(0).event), None);
    }

    #[test]
    fn events_group_into_days_earliest_first_with_all_day_ahead_of_timed() {
        let zone = chrono_tz::Europe::Lisbon;
        let at = |day, hour| {
            zone.with_ymd_and_hms(2026, 9, day, hour, 0, 0)
                .unwrap()
                .timestamp_millis()
        };
        let mut all_day = timed(
            chrono::Utc
                .with_ymd_and_hms(2026, 9, 24, 0, 0, 0)
                .unwrap()
                .timestamp_millis(),
        );
        std::sync::Arc::make_mut(&mut all_day.event).all_day = true;
        let found = [
            timed(at(25, 9)),
            timed(at(24, 15)),
            all_day,
            timed(at(24, 8)),
        ];
        let days = days_of(&found, &zone);
        let shape: Vec<(NaiveDate, Vec<bool>)> = days
            .iter()
            .map(|(d, os)| (*d, os.iter().map(|o| o.event.all_day).collect()))
            .collect();
        assert_eq!(
            shape,
            vec![
                (d(2026, 9, 24), vec![true, false, false]),
                (d(2026, 9, 25), vec![false])
            ]
        );
        assert!(days[0].1[1].start < days[0].1[2].start);
    }

    #[test]
    fn a_later_read_drops_what_an_earlier_day_already_listed() {
        let zone = chrono_tz::Europe::Lisbon;
        let at = |day, hour| {
            zone.with_ymd_and_hms(2026, 9, day, hour, 0, 0)
                .unwrap()
                .timestamp_millis()
        };
        // The store returns a multi-day event again when a later read
        // overlaps it; its own start still sits before that read.
        let found = [timed(at(23, 22)), timed(at(24, 9))];
        let kept = starting_from(&found, d(2026, 9, 24), d(2026, 9, 30), &zone);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].start, at(24, 9));
    }

    #[test]
    fn an_all_day_event_on_the_next_read_s_first_day_is_not_in_this_read_west_of_utc() {
        // The first read ends at local midnight, which is 05:00 UTC in
        // New York, so it also takes an all-day event that starts at
        // 00:00 UTC of the day after it.
        let new_york = chrono_tz::America::New_York;
        let midnight = chrono::Utc
            .with_ymd_and_hms(2026, 9, 25, 0, 0, 0)
            .unwrap()
            .timestamp_millis();
        let mut all_day = timed(midnight);
        all_day.event = std::sync::Arc::new(mailrs_domain::calendar::Event {
            all_day: true,
            start: midnight,
            end: midnight + 86_400_000,
            ..Default::default()
        });
        let kept = starting_from(&[all_day], d(2026, 9, 1), d(2026, 9, 24), &new_york);
        assert!(kept.is_empty());
    }

    #[test]
    fn rows_appended_on_the_last_date_join_its_section() {
        // The model recomputes every boundary from all its dates after an
        // append, so a later read that starts on the day the list ended
        // on adds to that day's section rather than opening a new one.
        let mut dates = vec![d(2026, 9, 23), d(2026, 9, 24)];
        dates.extend([d(2026, 9, 24), d(2026, 9, 25)]);
        assert_eq!(sections_of(&dates), vec![(0, 1), (1, 3), (3, 4)]);
    }

    #[test]
    fn the_first_row_of_each_day_carries_its_heading() {
        let sections = [(0, 2), (2, 3), (3, 5)];
        let heads: Vec<u32> = (0..5).filter(|&p| opens_section(&sections, p)).collect();
        assert_eq!(heads, vec![0, 2, 3]);
    }

    #[test]
    fn sections_of_an_empty_list_is_empty() {
        assert_eq!(sections_of(&[]), Vec::new());
    }

    #[test]
    fn an_all_day_occurrence_groups_by_its_utc_date() {
        // Lisbon is UTC-1 in winter, so 23:30 UTC on the 30th is already
        // the 31st in local time; an all-day occurrence must not follow
        // it there.
        let start = chrono::Utc
            .with_ymd_and_hms(2026, 1, 31, 0, 0, 0)
            .unwrap()
            .timestamp_millis();
        let o = Occurrence {
            account_id: 1,
            event: std::sync::Arc::new(mailrs_domain::calendar::Event {
                all_day: true,
                start,
                end: start + 86_400_000,
                ..Default::default()
            }),
            start,
            end: start + 86_400_000,
        };
        assert_eq!(agenda_date(&o, &chrono_tz::Europe::Lisbon), d(2026, 1, 31));
    }
}
