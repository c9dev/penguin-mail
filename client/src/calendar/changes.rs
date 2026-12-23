//! Changing events from the calendar: the change a delete is, the question
//! an answer to a repeating invitation asks, and the Undo offer a held
//! change waits under. The offer is a state machine on a clock the caller
//! hands in, so a window's timer and a test's clock drive it the same way.

use chrono_tz::Tz;
use mailrs_domain::calendar::series;
use mailrs_domain::calendar::{Event, Occurrence};
use mailrs_domain::invitation::Answer;
use mailrs_domain::translate::{fill, fill_plural, gettext, with_reason};
use mailrs_sync::calendar_copy::event_change::{
    Action, Edit, EventChange, Facts, Question, Undo, question,
};
use mailrs_sync::calendar_copy::new_event_id;

use super::draft::{self, Draft};
use super::drag::Landing;
use super::holding::{Groups, Holding};
use super::run::Changing;
use crate::calendar_words as words;

/// How long an Undo offer stays up before the change goes out.
pub const UNDO_SECONDS: u64 = 10;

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

/// What a failed proposal says, with `{reason}` for why.
pub fn proposal_failed() -> String {
    gettext("Could not send your proposal: {reason}")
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

/// An Undo offer the window shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offered {
    pub token: u64,
    pub said: String,
    pub seconds: u64,
}

/// What an offer asks the owner to do.
#[derive(Debug, PartialEq, Eq)]
pub enum Act<H> {
    /// Show this offer.
    Show(Offered),
    /// The offer `token` is over, however it ended.
    Ended(u64),
    /// Queue this change: it was not taken back.
    Commit(H),
    /// Put this change back: Undo took it.
    Revert(H),
}

struct Current {
    token: u64,
    ids: Vec<u64>,
    started: u64,
}

/// The changes held under Undo: one offer at a time, and a new one sends
/// the one before. Each change is taken exactly once, by Undo, by the offer
/// running out, by a newer offer, or by the app quitting.
pub struct Offers<H> {
    holding: Holding<H>,
    groups: Groups<()>,
    current: Option<Current>,
    next: u64,
    seconds: u64,
}

impl<H> Default for Offers<H> {
    fn default() -> Self {
        Offers::new()
    }
}

impl<H> Offers<H> {
    pub fn new() -> Self {
        Offers {
            holding: Holding::new(),
            groups: Groups::new(),
            current: None,
            next: 0,
            seconds: UNDO_SECONDS,
        }
    }

    /// Runs the offer for `seconds`, for a test that cannot wait ten.
    pub fn lasting(mut self, seconds: u64) -> Self {
        self.seconds = seconds;
        self
    }

    /// Holds `change`, returning the id the offer names it by.
    pub fn hold(&mut self, change: H) -> u64 {
        self.holding.hold(change)
    }

    /// The held change `id`, to read without taking.
    pub fn peek(&self, id: u64) -> Option<&H> {
        self.holding.peek(id)
    }

    /// Offers Undo over the held changes `ids`, saying `said`. The offer
    /// before it, if one is up, goes out first.
    pub fn offer(&mut self, said: String, ids: Vec<u64>, now: u64) -> Vec<Act<H>> {
        if ids.is_empty() {
            return Vec::new();
        }
        let mut acts = self.end();
        self.next += 1;
        let token = self.next;
        if ids.len() > 1 {
            self.groups.add(ids.clone(), ());
        }
        self.current = Some(Current {
            token,
            ids,
            started: now,
        });
        acts.push(Act::Show(Offered {
            token,
            said,
            seconds: self.seconds,
        }));
        acts
    }

    /// Undo on the offer `token`, or the one up now for `None`. Takes every
    /// change of the offer back; nothing happens once it has ended.
    pub fn undo(&mut self, token: Option<u64>) -> Vec<Act<H>> {
        let Some(current) = self.current.take_if(|c| token.is_none_or(|t| t == c.token)) else {
            return Vec::new();
        };
        let mut acts = Vec::new();
        for id in &current.ids {
            if let Some(change) = self.holding.take(*id) {
                acts.push(Act::Revert(change));
            }
        }
        if let Some(first) = current.ids.first() {
            self.groups.take(*first);
        }
        acts.push(Act::Ended(current.token));
        acts
    }

    /// The clock reached `now`: an offer that has run its seconds goes out,
    /// and so does one whose change `waiting` says went another way, since
    /// an Undo that would do nothing is worse than none.
    pub fn tick(&mut self, now: u64, waiting: impl Fn(&H) -> bool) -> Vec<Act<H>> {
        let Some(current) = &self.current else {
            return Vec::new();
        };
        let ran_out = now.saturating_sub(current.started) >= self.seconds * 1000;
        let held: Vec<&H> = current
            .ids
            .iter()
            .filter_map(|id| self.holding.peek(*id))
            .collect();
        let gone = held.is_empty() || held.iter().all(|h| !waiting(h));
        if ran_out || gone {
            self.end()
        } else {
            Vec::new()
        }
    }

    /// Ends the offer up now, sending what it holds.
    fn end(&mut self) -> Vec<Act<H>> {
        let Some(current) = self.current.take() else {
            return Vec::new();
        };
        let mut acts = Vec::new();
        for id in &current.ids {
            if let Some(change) = self.holding.take(*id) {
                acts.push(Act::Commit(change));
            }
        }
        if let Some(first) = current.ids.first() {
            self.groups.take(*first);
        }
        acts.push(Act::Ended(current.token));
        acts
    }

    /// Every change still held, for the app quitting: nothing is left to
    /// offer Undo over any of them.
    pub fn commit_all(&mut self) -> Vec<Act<H>> {
        let mut acts: Vec<Act<H>> = self.holding.drain().into_iter().map(Act::Commit).collect();
        if let Some(current) = self.current.take() {
            acts.push(Act::Ended(current.token));
        }
        acts
    }

    /// The token of the offer that is up.
    pub fn up(&self) -> Option<u64> {
        self.current.as_ref().map(|c| c.token)
    }
}

/// The answer a window sends for an occurrence, kept for the owner's call.
pub type Given = (Answer, Option<String>);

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

    fn offers() -> Offers<&'static str> {
        Offers::new()
    }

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

    #[test]
    fn a_second_held_change_sends_the_first() {
        let mut offers = offers();
        let a = offers.hold("delete lunch");
        let first = offers.offer("Deleted lunch".into(), vec![a], 0);
        assert!(matches!(first.as_slice(), [Act::Show(o)] if o.seconds == UNDO_SECONDS));
        let b = offers.hold("move review");
        let second = offers.offer("Moved review".into(), vec![b], 1_000);
        assert_eq!(second.len(), 3);
        assert_eq!(second[0], Act::Commit("delete lunch"));
        assert_eq!(second[1], Act::Ended(1));
        assert!(matches!(&second[2], Act::Show(o) if o.token == 2));
        assert_eq!(offers.up(), Some(2));
    }

    #[test]
    fn undo_takes_back_every_event_of_one_offer() {
        let mut offers = offers();
        let ids = vec![offers.hold("a"), offers.hold("b")];
        offers.offer("Removed 2 events".into(), ids, 0);
        let acts = offers.undo(None);
        assert_eq!(
            acts,
            vec![Act::Revert("a"), Act::Revert("b"), Act::Ended(1)]
        );
        assert!(offers.undo(None).is_empty(), "undo goes once");
        assert!(
            offers.tick(60_000, |_| true).is_empty(),
            "nothing is left to send"
        );
    }

    #[test]
    fn an_offer_ends_early_once_its_change_went_another_way() {
        let mut offers = offers();
        let a = offers.hold("delete lunch");
        offers.offer("Deleted lunch".into(), vec![a], 0);
        assert!(offers.tick(500, |_| true).is_empty(), "still waiting");
        let acts = offers.tick(1_000, |_| false);
        assert_eq!(acts, vec![Act::Commit("delete lunch"), Act::Ended(1)]);
    }

    #[test]
    fn the_offer_ends_after_its_seconds_and_the_change_is_sent() {
        let mut offers = offers();
        let a = offers.hold("delete lunch");
        offers.offer("Deleted lunch".into(), vec![a], 5_000);
        assert!(offers.tick(14_999, |_| true).is_empty());
        assert_eq!(
            offers.tick(15_000, |_| true),
            vec![Act::Commit("delete lunch"), Act::Ended(1)]
        );
        assert!(offers.undo(Some(1)).is_empty(), "too late to undo");
    }

    #[test]
    fn commit_all_sends_what_is_held() {
        let mut offers = offers();
        let a = offers.hold("delete lunch");
        offers.hold("answer yes");
        offers.offer("Deleted lunch".into(), vec![a], 0);
        let acts = offers.commit_all();
        assert_eq!(
            acts,
            vec![
                Act::Commit("delete lunch"),
                Act::Commit("answer yes"),
                Act::Ended(1)
            ]
        );
        assert!(offers.commit_all().is_empty());
    }

    #[test]
    fn undo_of_an_old_token_leaves_the_new_offer_alone() {
        let mut offers = offers();
        let a = offers.hold("a");
        offers.offer("one".into(), vec![a], 0);
        let b = offers.hold("b");
        offers.offer("two".into(), vec![b], 100);
        assert!(offers.undo(Some(1)).is_empty());
        assert_eq!(offers.up(), Some(2));
    }
}
