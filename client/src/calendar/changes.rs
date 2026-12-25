//! Changing events from the calendar: the change a delete is, the question
//! an answer to a repeating invitation asks, and the Undo offer a held
//! change waits under. The offer is a state machine on a clock the caller
//! hands in, so a window's timer and a test's clock drive it the same way.

use chrono_tz::Tz;
use mailrs_domain::calendar::series;
use mailrs_domain::calendar::{Event, Occurrence};
use mailrs_domain::translate::{fill, fill_plural, gettext, with_reason};
use mailrs_sync::calendar_copy::event_change::{
    Action, Edit, EventChange, Facts, Question, Undo, question,
};
use mailrs_sync::calendar_copy::new_event_id;

use super::draft::{self, Draft};
use super::drag::Landing;
use super::run::Changing;
use crate::calendar_words as words;

/// The delete of `o`: for a guest, its own copy off their calendar.
pub fn removing(o: &Occurrence) -> Changing {
    let said = match draft::limited(&o.event) {
        true => gettext("Removed “{title}” from your calendar"),
        false => gettext("Deleted “{title}”"),
    };
    Changing {
        account_id: o.account_id,
        change: EventChange::Remove(o.clone()),
        kept_time: None,
        shown: Event::clone(&o.event),
        when: None,
        undo: Undo::Offer,
        said,
        failed: gettext("Could not delete the event: {reason}"),
    }
}

/// The move of `o` to `landing`, written through the draft so a weekly
/// series moved to another day moves its day in the rule. `rules` are the
/// series' own, `zone` the one the person reads times in. The move always
/// asks, and the card stays where it landed until the write is held.
pub fn moving(o: &Occurrence, rules: &[String], landing: Landing, zone: Tz) -> Changing {
    let Landing {
        start,
        end,
        all_day,
    } = landing;
    let mut draft = Draft::open(o, rules, zone);
    draft.land(start, end, all_day);
    let when = words::landing_words(start, end, all_day, &zone);
    let edited = draft.to_event(&new_event_id(), &new_event_id());
    Changing {
        account_id: o.account_id,
        change: EventChange::Edit {
            occurrence: o.clone(),
            edited,
            how: Edit {
                moves: true,
                ..Edit::default()
            },
        },
        kept_time: None,
        shown: Event::clone(&o.event),
        when: Some(when),
        undo: Undo::Offer,
        said: gettext("Moved “{title}”"),
        failed: gettext("Could not move the event: {reason}"),
    }
}

/// The write of a new or changed event. A new time is confirmed first, and
/// so is a change the guests of a meeting would see; Keep Old Time writes
/// the other edits at the time the event had.
pub fn saving(draft: &Draft, zone: Tz) -> Changing {
    Changing {
        account_id: draft.account_id,
        change: draft::change_of(draft),
        kept_time: Some(draft::change_of(&draft.without_move())),
        shown: draft.base.clone().unwrap_or_default(),
        when: draft
            .moved()
            .then(|| words::span_words(draft.start, draft.end, draft.all_day, &zone)),
        undo: Undo::Skip,
        said: String::new(),
        failed: gettext("Could not save the event: {reason}"),
    }
}

/// The question an answer to `o` asks: this event or all of them, for an
/// occurrence of a series. `None` for an event that does not repeat.
pub fn answer_question(o: &Occurrence) -> Option<Question> {
    let offered = series::answer_scopes(&o.event);
    question(Action::Answer, &offered, &[], Facts::default())
}

/// What a failed answer says, with `{reason}` for why.
pub fn answer_failed() -> String {
    gettext("Could not send your answer: {reason}")
}

/// What a removal of the events a card put on the calendar says, all of
/// them under one Undo. `None` when none goes.
pub fn removed_line(gone: &[Occurrence]) -> Option<String> {
    Some(match gone {
        [] => return None,
        [one] => {
            let said = match draft::limited(&one.event) {
                true => gettext("Removed “{title}” from your calendar"),
                false => gettext("Deleted “{title}”"),
            };
            fill(&said, &[("title", &one.event.title)])
        }
        many => fill_plural(
            "Removed {count} events from your calendar",
            "Removed {count} events from your calendar",
            many.len(),
            &[("count", &many.len().to_string())],
        ),
    })
}

/// What a failed delete says, with `{reason}` for why.
pub fn remove_failed(reason: &str) -> String {
    with_reason(
        &gettext("Could not delete the event: {reason}"),
        &reason,
        &[],
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn several_removals_say_how_many_went_under_one_undo() {
        let flight = mailrs_domain::calendar::Occurrence {
            account_id: 1,
            event: std::sync::Arc::new(mailrs_domain::calendar::Event {
                title: "Flight".into(),
                ..Default::default()
            }),
            start: 0,
            end: 0,
        };
        assert_eq!(super::removed_line(&[]), None);
        assert_eq!(
            super::removed_line(std::slice::from_ref(&flight)).as_deref(),
            Some("Deleted “Flight”")
        );
        assert_eq!(
            super::removed_line(&[flight.clone(), flight.clone(), flight]).as_deref(),
            Some("Removed 3 events from your calendar")
        );
    }

    use super::*;

    const H: i64 = 3_600_000;

    fn lunch() -> Occurrence {
        Occurrence {
            account_id: 1,
            start: 12 * H,
            end: 13 * H,
            event: std::sync::Arc::new(Event {
                id: "lunch".into(),
                calendar: "me".into(),
                title: "Lunch".into(),
                start: 12 * H,
                end: 13 * H,
                zone: "UTC".into(),
                ..Event::default()
            }),
        }
    }

    #[test]
    fn a_move_always_asks_and_names_the_new_time() {
        let changing = moving(
            &lunch(),
            &[],
            Landing {
                start: 14 * H,
                end: 15 * H,
                all_day: false,
            },
            Tz::UTC,
        );
        assert_eq!(changing.undo, Undo::Offer);
        assert!(changing.when.is_some_and(|when| !when.is_empty()));
        assert_eq!(changing.said, "Moved “{title}”");
        let EventChange::Edit { how, edited, .. } = changing.change else {
            panic!("a move is an edit");
        };
        assert!(how.moves);
        assert_eq!((edited.start, edited.end), (14 * H, 15 * H));
    }

    #[test]
    fn a_save_is_written_at_once_and_says_when_it_moves() {
        let draft = Draft::open(&lunch(), &[], Tz::UTC);
        let still = saving(&draft, Tz::UTC);
        assert_eq!(still.undo, Undo::Skip);
        assert_eq!(still.when, None, "nothing moved");
        let mut later = draft.clone();
        later.land(14 * H, 15 * H, false);
        assert!(saving(&later, Tz::UTC).when.is_some());
    }
}
