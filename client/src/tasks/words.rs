//! The words Tasks shows for a date and a repeat.

use chrono::{Days, NaiveDate};
use mailrs_domain::translate::{date_locale, fill, gettext};
use mailrs_store::tasks::Repeat;

use crate::calendar_words;
use crate::format::short_date;
use mailrs_domain::calendar::repeat::Repeat as Every;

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
        // The calendar already says these four, as plurals, so they come from it.
        Repeat::Daily => calendar_words::repeat_words(&Every::EveryDay),
        Repeat::Weekly => {
            let day = due.unwrap_or(NaiveDate::from_ymd_opt(2026, 12, 7).unwrap_or_default());
            fill(
                &gettext("Every {weekday}"),
                &[(
                    "weekday",
                    &day.format_localized("%A", date_locale()).to_string(),
                )],
            )
        }
        Repeat::Monthly => calendar_words::repeat_words(&Every::EveryMonth),
        Repeat::Yearly => calendar_words::repeat_words(&Every::EveryYear),
    }
}

/// Who a task's message names: the sender, or for a message the person
/// wrote, "To {name}".
pub fn party_words(link: &mailrs_store::tasks::Link) -> String {
    let name = link.from.display();
    match link.outgoing {
        true => fill(&gettext("To {name}"), &[("name", name)]),
        false => name.to_string(),
    }
}

/// What the lane says after a task moved to `due`: a whole sentence for each
/// case, so a language can decline the day.
pub fn moved_words(title: &str, due: Option<NaiveDate>, today: NaiveDate) -> String {
    let title = [("title", title)];
    match due {
        None => fill(&gettext("Removed the date from “{title}”"), &title),
        Some(d) if d == today => fill(&gettext("Moved “{title}” to today"), &title),
        Some(d) if d == after(today, 1) => fill(&gettext("Moved “{title}” to tomorrow"), &title),
        Some(d) => fill(
            &gettext("Moved “{title}” to {date}"),
            &[("title", title[0].1), ("date", &short_date(d, today))],
        ),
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
        assert_eq!(
            longest_gap(&busy, at(8, 30), at(9, 0), at(18, 0)),
            Some((at(13, 0), at(15, 0)))
        );
    }

    #[test]
    fn what_has_passed_and_gaps_under_an_hour_do_not_count() {
        let busy = [(at(10, 0), at(17, 30))];
        assert_eq!(longest_gap(&busy, at(9, 30), at(9, 0), at(18, 0)), None);
        assert_eq!(longest_gap(&[], at(19, 0), at(9, 0), at(18, 0)), None);
        assert_eq!(
            longest_gap(&[], at(14, 0), at(9, 0), at(18, 0)),
            Some((at(14, 0), at(18, 0)))
        );
    }

    #[test]
    fn a_task_from_a_message_the_person_sent_names_who_it_went_to() {
        use mailrs_domain::Address;
        let mut link = mailrs_store::tasks::Link {
            account_id: Some(1),
            thread_id: "t".into(),
            message_id: "m".into(),
            from: Address {
                name: Some("Harbor Lane Lettings".into()),
                email: "o@h.example".into(),
            },
            subject: String::new(),
            snippet: String::new(),
            sent_at: None,
            outgoing: true,
        };
        assert_eq!(party_words(&link), "To Harbor Lane Lettings");
        link.outgoing = false;
        assert_eq!(party_words(&link), "Harbor Lane Lettings");
    }

    #[test]
    fn a_move_says_a_whole_sentence_for_each_case() {
        mailrs_domain::translate::set_date_locale("en_GB");
        let today = NaiveDate::from_ymd_opt(2026, 12, 2).unwrap();
        let on = |d| Some(NaiveDate::from_ymd_opt(2026, 12, d).unwrap());
        assert_eq!(moved_words("Call", on(2), today), "Moved “Call” to today");
        assert_eq!(
            moved_words("Call", on(3), today),
            "Moved “Call” to tomorrow"
        );
        assert_eq!(
            moved_words("Call", on(10), today),
            "Moved “Call” to Thu, 10 Dec"
        );
        assert_eq!(
            moved_words("Call", None, today),
            "Removed the date from “Call”"
        );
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
