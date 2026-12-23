//! What the invitation card says, in words: the title and the time, who
//! organizes, who is coming, what else is on, what the message did to the
//! event, the answers offered and the times to propose. Both windows draw
//! this; neither words a line of its own.
//!
//! The card holds one invitation at a time and answers come back late.
//! Every setter on [`Held`] names the invitation it was asked for and
//! drops the answer when another is up.

use chrono::{DateTime, Days, Local, TimeDelta};
use mailrs_domain::invitation::{Answer, Card, Invitation, Method, When};
use mailrs_domain::translate::{fill, fill_plural, gettext};
use mailrs_domain::{AccountId, EpochMillis};
use mailrs_sync::{Change, Spot};

use super::strip::Strip;
use super::{AddTo, Proposal, Showing};
use crate::calendar_words as words;
use crate::format::{event_moved_from, event_when};

/// The calendars of one account a file's events can go on: the ones it
/// can write to, its own first. `account` is added to each label when
/// the person has several accounts.
pub fn targets_of(
    account_id: AccountId,
    calendars: Vec<mailrs_domain::calendar::Calendar>,
    account: Option<&str>,
) -> Vec<AddTo> {
    let mut found: Vec<AddTo> = calendars
        .into_iter()
        .filter(|calendar| calendar.access.can_write())
        .map(|calendar| AddTo {
            account_id,
            label: match account {
                Some(account) => fill(
                    &gettext("{calendar} ({account})"),
                    &[("calendar", &calendar.name), ("account", account)],
                ),
                None => calendar.name.clone(),
            },
            primary: calendar.primary,
            calendar: calendar.id,
        })
        .collect();
    found.sort_by_key(|target| !target.primary);
    found
}

/// One line of the guest list.
pub struct Attending {
    pub name: String,
    pub answer: Option<Answer>,
}

/// Whether a block on the strip draws dashed: the calendar's sign for a
/// meeting the person has not answered, so only this meeting, and only
/// until an answer exists.
pub fn dashed(this: bool, answer: Option<Answer>) -> bool {
    this && answer.is_none()
}

/// The link Join opens, from the invitation's own place and notes. A call
/// that was called off has nothing to join.
pub fn join_link(event: &Invitation) -> Option<String> {
    if event.cancelled() {
        return None;
    }
    words::meeting_link(
        None,
        event.location.as_deref().unwrap_or_default(),
        event.description.as_deref().unwrap_or_default(),
    )
}

/// What goes between two parts of one line on the card.
pub const DOT: &str = " · ";

/// The answers in the order the card offers them.
pub const ANSWERS: [Answer; 3] = [Answer::Yes, Answer::Maybe, Answer::No];

/// Whether an answer that names `uid` belongs to the invitation on
/// screen, `on_screen` being the UID the card holds and `None` meaning no
/// invitation is up. An answer to one invitation must never land on
/// another, and an invitation the organizer gave no UID answers for
/// nothing, since there is no telling it from the next one.
pub fn still_showing(on_screen: Option<&str>, uid: &str) -> bool {
    !uid.trim().is_empty() && on_screen == Some(uid)
}

/// Like `still_showing`, but `owned_by_file` lets an empty id match: the
/// Calendar File window holds one file whose events may name no id. The mail
/// window reuses its card across messages, so it keeps the strict rule.
pub fn still_shows_target(on_screen: Option<&str>, uid: &str, owned_by_file: bool) -> bool {
    match owned_by_file {
        true => on_screen == Some(uid),
        false => still_showing(on_screen, uid),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalendarButton {
    /// Show in Calendar: the event is on a calendar the app shows.
    Show,
    /// Add to Calendar, which hands the `.ics` to the desktop.
    Add,
}

pub fn calendar_button(showing: &Showing) -> CalendarButton {
    match showing.on_calendar {
        Some(_) => CalendarButton::Show,
        None => CalendarButton::Add,
    }
}

/// The times the propose list offers, each the same meeting moved whole.
/// A day and a week go through the local calendar rather than through
/// arithmetic on the instant, so the hour stays put across a clock change.
pub fn nearby(starts_at: EpochMillis) -> Vec<(String, EpochMillis)> {
    let Some(start) = DateTime::from_timestamp_millis(starts_at).map(|at| at.with_timezone(&Local))
    else {
        return Vec::new();
    };
    [
        (
            gettext("Half an Hour Later"),
            Some(start + TimeDelta::minutes(30)),
        ),
        (gettext("An Hour Later"), Some(start + TimeDelta::hours(1))),
        (
            gettext("Same Time Tomorrow"),
            start.checked_add_days(Days::new(1)),
        ),
        (
            gettext("Same Time Next Week"),
            start.checked_add_days(Days::new(7)),
        ),
    ]
    .into_iter()
    .filter_map(|(label, at)| Some((label, at?.timestamp_millis())))
    .collect()
}

/// "You have Design crit then", for an event the user already has while
/// this one runs. Two clashes name both; more than two name the first and
/// count the rest, since the point is that the hour is taken.
pub fn clash(busy: &[String]) -> Option<String> {
    Some(match busy {
        [] => return None,
        [one] => fill(&gettext("You have {event} then"), &[("event", one)]),
        [one, two] => fill(
            &gettext("You have {event} and {other} then"),
            &[("event", one), ("other", two)],
        ),
        [one, rest @ ..] => fill_plural(
            "You have {event} and {count} more then",
            "You have {event} and {count} more then",
            rest.len(),
            &[("event", one), ("count", &rest.len().to_string())],
        ),
    })
}

/// Whether the organizer is one of the account's own addresses.
pub fn sent_by_me(showing: &Showing) -> bool {
    showing.invitation.organizer.as_ref().is_some_and(|who| {
        showing
            .me
            .iter()
            .any(|mine| mine.eq_ignore_ascii_case(&who.email))
    })
}

/// "Priya Raman, organizer", or nothing when the organizer is missing.
pub fn organizer_line(event: &Invitation) -> Option<String> {
    let who = event.organizer.as_ref()?;
    Some(match event.method {
        Method::Reply => fill(
            &gettext("Reply to the invitation from {organizer}"),
            &[("organizer", who.display())],
        ),
        // The calendar's popover words its people line the same way.
        _ => fill(&gettext("{name}, organizer"), &[("name", who.display())]),
    })
}

/// The parts of one line on the card that have words, with a dot
/// between each two.
pub fn joined(parts: &[Option<String>]) -> String {
    parts
        .iter()
        .flatten()
        .map(|part| part.trim())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(DOT)
}

/// "4 of 6 said yes", which opens the guest list, in the words the
/// calendar's event popover uses for the same event.
pub fn said_yes(guests: &[Attending]) -> String {
    words::said_yes_words(guests.iter().map(|g| g.answer))
}

/// The guest list as the card shows it: the user's own row reads "You"
/// and carries the answer they sent, which the organizer's copy of the
/// list predates.
pub fn attending(showing: &Showing) -> Vec<Attending> {
    let me = showing
        .invitation
        .me(&showing.me)
        .map(|guest| guest.who.email.clone());
    showing
        .invitation
        .guests
        .iter()
        .map(|guest| {
            let mine = me.as_deref() == Some(guest.who.email.as_str());
            Attending {
                name: if mine {
                    gettext("You")
                } else {
                    guest.who.display().to_string()
                },
                answer: if mine {
                    showing.answer.or(guest.answer)
                } else {
                    guest.answer
                },
            }
        })
        .collect()
}

/// "4 guests · 2 yes, 1 maybe, 1 awaiting".
pub fn guest_summary(guests: &[Attending]) -> String {
    let count = |wanted: Option<Answer>| guests.iter().filter(|g| g.answer == wanted).count();
    let (yes, no, maybe) = (
        count(Some(Answer::Yes)),
        count(Some(Answer::No)),
        count(Some(Answer::Maybe)),
    );
    let waiting = count(None);
    let mut parts = Vec::new();
    if yes > 0 {
        parts.push(fill_plural(
            "{count} yes",
            "{count} yes",
            yes,
            &[("count", &yes.to_string())],
        ));
    }
    if no > 0 {
        parts.push(fill_plural(
            "{count} no",
            "{count} no",
            no,
            &[("count", &no.to_string())],
        ));
    }
    if maybe > 0 {
        parts.push(fill_plural(
            "{count} maybe",
            "{count} maybe",
            maybe,
            &[("count", &maybe.to_string())],
        ));
    }
    if waiting > 0 {
        parts.push(fill_plural(
            "{count} awaiting",
            "{count} awaiting",
            waiting,
            &[("count", &waiting.to_string())],
        ));
    }
    let all = guests.len();
    let counted = fill_plural(
        "{count} guest",
        "{count} guests",
        all,
        &[("count", &all.to_string())],
    );
    fill(
        &gettext("{guests} · {answers}"),
        &[("guests", &counted), ("answers", &parts.join(", "))],
    )
}

/// The line above the card: what this message does to an event the user
/// already has, or that the organizer called it off.
pub fn news(showing: &Showing, now: chrono::DateTime<Local>) -> Option<String> {
    match showing.change {
        Some(Change::Moved { was, all_day }) => Some(fill(
            &gettext("This meeting moved from {when}"),
            &[("when", &event_moved_from(was, all_day, now))],
        )),
        Some(Change::Updated) => Some(gettext("The organizer changed this meeting")),
        Some(Change::Cancelled) => Some(gettext("The organizer canceled this meeting")),
        None if showing.invitation.cancelled() => Some(gettext("This meeting is canceled")),
        None if showing.invitation.method == Method::Counter => {
            showing.invitation.guests.first().map(|guest| {
                fill(
                    &gettext("{name} proposed this time"),
                    &[("name", guest.who.display())],
                )
            })
        }
        None if showing.invitation.method == Method::Reply => None,
        None => None,
    }
}

/// The colour the news line takes: a cancellation reads as a warning, an
/// update as a note.
pub fn news_tone(showing: &Showing) -> &'static str {
    match showing.change {
        Some(Change::Cancelled) => "cancelled",
        _ if showing.invitation.cancelled() => "cancelled",
        _ => "changed",
    }
}

/// One line of the guest list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Guest {
    pub name: String,
    /// What they answered, in words.
    pub said: String,
    /// The two as one sentence: "Ann Lee: Yes".
    pub line: String,
}

/// The guest count that opens the guest list, with the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Guests {
    /// "4 of 6 said yes".
    pub label: String,
    /// "4 guests · 2 yes, 1 maybe, 1 awaiting".
    pub summary: String,
    pub rows: Vec<Guest>,
}

/// One answer button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AnswerButton {
    pub answer: Answer,
    /// Whether it is the answer the person sent.
    pub pressed: bool,
    /// Whether it draws with the accent colour, as the calendar does.
    pub filled: bool,
}

/// What the card says now.
#[derive(Debug, Clone, PartialEq)]
pub struct InvitationCard {
    pub uid: String,
    pub message_id: String,
    pub title: String,
    /// The time and place on one line. None for a file of several events,
    /// whose list names each.
    pub when: Option<String>,
    /// One row per event of a file that holds several.
    pub events: Vec<String>,
    /// What the message did to the event, and the tone that colours it.
    pub news: Option<(String, &'static str)>,
    /// How the series runs and who organizes it.
    pub meta: Option<String>,
    pub guests: Option<Guests>,
    /// What else the person has on while the event runs.
    pub clash: Option<String>,
    /// The hours around the event, once the calendar's copy has them.
    pub strip: Option<Strip>,
    /// Whether answer buttons show at all: a cancellation, a reply from
    /// someone else and an invitation the person sent are news, not a
    /// question.
    pub answerable: bool,
    pub answers: Vec<AnswerButton>,
    /// Whether the card asks if an answer covers this occurrence or the
    /// series.
    pub reach: bool,
    /// The times offered to the organizer, and Pick a Time last.
    pub proposals: Vec<(String, Proposal)>,
    pub calendar: CalendarButton,
    /// Join, with the words on the button and the link it opens.
    pub join: Option<(String, String)>,
    /// The calendars a file's events can go on.
    pub targets: Vec<AddTo>,
    /// Where the last answer, or the add, went.
    pub went: Option<String>,
    /// Whether Grant Access is on offer.
    pub access: bool,
}

/// The invitation on the card, and what the calendar has told it since.
pub struct Held {
    showing: Showing,
    busy: Vec<String>,
    strip: Option<Strip>,
    targets: Vec<AddTo>,
    went: Option<String>,
    access: bool,
    /// A card of a Calendar File window holds one file, whose events may
    /// name no id.
    file_owned: bool,
}

impl Held {
    pub fn new(showing: Showing) -> Held {
        Held {
            showing,
            busy: Vec::new(),
            strip: None,
            targets: Vec::new(),
            went: None,
            access: false,
            file_owned: false,
        }
    }

    pub fn file_owned(mut self) -> Held {
        self.file_owned = true;
        self
    }

    pub fn showing(&self) -> &Showing {
        &self.showing
    }

    /// Whether the card still shows the invitation `uid` names.
    pub fn shows(&self, uid: &str) -> bool {
        still_showing(Some(self.showing.invitation.uid.as_str()), uid)
    }

    /// Like `shows`, for a calendar's result.
    pub fn shows_target(&self, uid: &str) -> bool {
        still_shows_target(
            Some(self.showing.invitation.uid.as_str()),
            uid,
            self.file_owned,
        )
    }

    /// What else the person has on while the event runs.
    pub fn set_busy(&mut self, uid: &str, busy: Vec<String>) -> bool {
        let shown = self.shows(uid);
        if shown {
            self.busy = busy;
        }
        shown
    }

    pub fn set_strip(&mut self, uid: &str, strip: Strip) -> bool {
        let shown = self.shows(uid);
        if shown {
            self.strip = Some(strip);
        }
        shown
    }

    /// How the series runs, in the place the repeat rule held.
    pub fn set_series(&mut self, uid: &str, line: String) -> bool {
        let shown = self.shows(uid);
        if shown {
            self.showing.invitation.repeats = Some(line);
        }
        shown
    }

    pub fn set_on_calendar(&mut self, uid: &str, spot: Spot) -> bool {
        let shown = self.shows_target(uid);
        if shown {
            self.showing.on_calendar = Some(spot);
        }
        shown
    }

    /// The event the card showed left the calendar, since the person deleted
    /// it there: the card offers Add to Calendar again.
    pub fn set_off_calendar(&mut self, uid: &str) -> bool {
        let shown = self.shows_target(uid);
        if shown {
            self.showing.on_calendar = None;
        }
        shown
    }

    /// Says the events went on `calendar` and turns Add to Calendar into
    /// Show in Calendar, which opens the first of them. `calendar` is
    /// empty when the account never named it.
    pub fn set_added(&mut self, uid: &str, calendar: &str, spots: &[Spot]) -> bool {
        let Some(first) = spots.first() else {
            return false;
        };
        if !self.shows_target(uid) {
            return false;
        }
        self.went = Some(match (calendar.is_empty(), spots.len()) {
            (true, 1) => gettext("Added to your calendar"),
            (true, count) => fill_plural(
                "Added {count} events to your calendar",
                "Added {count} events to your calendar",
                count,
                &[("count", &count.to_string())],
            ),
            (false, 1) => fill(&gettext("Added to {calendar}"), &[("calendar", calendar)]),
            (false, count) => fill_plural(
                "Added {count} events to {calendar}",
                "Added {count} events to {calendar}",
                count,
                &[("count", &count.to_string()), ("calendar", calendar)],
            ),
        });
        self.showing.on_calendar = Some(first.clone());
        true
    }

    pub fn set_targets(&mut self, uid: &str, targets: Vec<AddTo>) -> bool {
        let shown = self.shows_target(uid);
        if shown {
            self.targets = targets;
        }
        shown
    }

    pub fn targets(&self) -> &[AddTo] {
        &self.targets
    }

    pub fn set_went(&mut self, uid: &str, went: Option<String>) -> bool {
        let shown = self.shows(uid);
        if shown {
            self.went = went;
        }
        shown
    }

    /// Puts the card back where an answer left it.
    pub fn set_answer(&mut self, uid: &str, answer: Option<Answer>) -> bool {
        let shown = self.shows(uid);
        if shown {
            self.showing.answer = answer;
        }
        shown
    }

    pub fn offer_access(&mut self) {
        self.access = true;
    }

    /// The card, worded for `now`.
    pub fn card(&self, now: DateTime<Local>) -> InvitationCard {
        let showing = &self.showing;
        let event = &showing.invitation;
        let answerable = event.card() == Card::Answer && !sent_by_me(showing);
        let several = !showing.also.is_empty();
        let title = match (several, event.summary.is_empty()) {
            (true, _) => fill_plural(
                "{count} events",
                "{count} events",
                showing.also.len() + 1,
                &[("count", &(showing.also.len() + 1).to_string())],
            ),
            (false, true) => gettext("Untitled event"),
            (false, false) => event.summary.clone(),
        };
        let when = event.when.as_ref().map(|when| event_when(when, now));
        let attending = attending(showing);
        let guests = (!attending.is_empty()).then(|| Guests {
            label: said_yes(&attending),
            summary: guest_summary(&attending),
            rows: attending
                .iter()
                .map(|guest| {
                    let said = match guest.answer {
                        Some(answer) => answer.said(),
                        None => gettext("No reply yet"),
                    };
                    Guest {
                        line: fill(
                            &gettext("{name}: {said}"),
                            &[("name", &guest.name), ("said", &said)],
                        ),
                        name: guest.name.clone(),
                        said,
                    }
                })
                .collect(),
        });
        let mut meta = joined(&[event.repeats.clone(), organizer_line(event)]);
        if guests.is_some() && !meta.is_empty() {
            meta.push_str(DOT.trim_end());
        }
        let proposals = match event.when {
            Some(When::At { starts_at, .. }) if answerable => {
                let mut offered: Vec<(String, Proposal)> = nearby(starts_at)
                    .into_iter()
                    .map(|(label, at)| (label, Proposal::At(at)))
                    .collect();
                offered.push((gettext("Pick a Time…"), Proposal::Pick));
                offered
            }
            _ => Vec::new(),
        };
        InvitationCard {
            uid: event.uid.clone(),
            message_id: showing.message_id.clone(),
            title,
            when: match several {
                true => None,
                false => {
                    Some(joined(&[when, event.location.clone()])).filter(|line| !line.is_empty())
                }
            },
            events: match several {
                true => std::iter::once(event)
                    .chain(&showing.also)
                    .map(|event| {
                        let title = match event.summary.is_empty() {
                            true => gettext("Untitled event"),
                            false => event.summary.clone(),
                        };
                        let when = event.when.as_ref().map(|when| event_when(when, now));
                        joined(&[Some(title), when])
                    })
                    .collect(),
                false => Vec::new(),
            },
            news: news(showing, now).map(|line| (line, news_tone(showing))),
            meta: Some(meta).filter(|line| !line.is_empty()),
            guests,
            clash: clash(&self.busy),
            strip: self.strip.clone(),
            answerable,
            answers: ANSWERS
                .into_iter()
                .map(|answer| AnswerButton {
                    answer,
                    pressed: showing.answer == Some(answer),
                    filled: words::answer_filled(answer, showing.answer),
                })
                .collect(),
            reach: answerable && event.occurrence.is_some(),
            proposals,
            calendar: calendar_button(showing),
            join: join_link(event).map(|link| (words::join_words(&link), link)),
            targets: self.targets.clone(),
            went: self.went.clone(),
            access: self.access,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One event, written as a mail client writes it. `extra` holds the
    /// attendees and whatever else a test needs in the `VEVENT`.
    fn ics(method: &str, extra: &[&str]) -> String {
        let mut lines = vec![
            "BEGIN:VCALENDAR".to_string(),
            format!("METHOD:{method}"),
            "BEGIN:VEVENT".to_string(),
            "UID:design@example.com".to_string(),
            "SUMMARY:Design review".to_string(),
            "DTSTART:20240610T090000Z".to_string(),
            "ORGANIZER;CN=Priya Raman:mailto:priya@example.com".to_string(),
        ];
        lines.extend(extra.iter().map(|line| line.to_string()));
        lines.push("END:VEVENT".to_string());
        lines.push("END:VCALENDAR".to_string());
        lines.push(String::new());
        lines.join("\r\n")
    }

    fn showing(method: &str, extra: &[&str]) -> Showing {
        Showing {
            message_id: "m1".to_string(),
            invitation: mailrs_domain::invitation::read(&ics(method, extra))
                .expect("the part holds an event"),
            also: Vec::new(),
            change: None,
            answer: None,
            me: vec!["me@example.com".to_string()],
            on_calendar: None,
        }
    }

    #[test]
    fn join_comes_from_the_invitations_place_or_notes_and_not_from_a_cancelled_one() {
        let on_zoom = showing(
            "REQUEST",
            &["DESCRIPTION:Dial in at https://us02web.zoom.us/j/123?pwd=ab\\, then wait"],
        );
        assert_eq!(
            join_link(&on_zoom.invitation).as_deref(),
            Some("https://us02web.zoom.us/j/123?pwd=ab")
        );
        let in_place = showing("REQUEST", &["LOCATION:https://meet.jit.si/Standup"]);
        assert_eq!(
            join_link(&in_place.invitation).as_deref(),
            Some("https://meet.jit.si/Standup")
        );
        let plain = showing("REQUEST", &["LOCATION:Room 2.04"]);
        assert_eq!(join_link(&plain.invitation), None);
        let cancelled = showing("CANCEL", &["LOCATION:https://meet.jit.si/Standup"]);
        assert_eq!(join_link(&cancelled.invitation), None);
    }

    #[test]
    fn this_meeting_is_dashed_until_answered() {
        assert!(dashed(true, None));
        for answer in Answer::ALL {
            assert!(!dashed(true, Some(answer)), "{answer:?}");
        }
    }

    #[test]
    fn other_events_are_never_dashed() {
        assert!(!dashed(false, None));
        assert!(!dashed(false, Some(Answer::Yes)));
    }

    #[test]
    fn an_event_on_the_calendar_offers_show_in_place_of_add() {
        let mut showing = showing("REQUEST", &[]);
        assert_eq!(calendar_button(&showing), CalendarButton::Add);
        showing.on_calendar = Some(Spot {
            account_id: 1,
            calendar: "primary".to_string(),
            id: "design".to_string(),
            start: 1_718_010_000_000,
        });
        assert_eq!(calendar_button(&showing), CalendarButton::Show);
    }

    #[test]
    fn an_invitation_from_one_of_my_own_addresses_is_not_answerable() {
        let mut mine = showing("REQUEST", &[]);
        assert!(!sent_by_me(&mine));
        mine.me.push("PRIYA@example.com".to_string());
        assert!(sent_by_me(&mine));
    }

    #[test]
    fn an_answer_lands_only_on_the_invitation_it_answers() {
        assert!(still_showing(
            Some("design@example.com"),
            "design@example.com"
        ));
        assert!(!still_showing(
            Some("budget@example.com"),
            "design@example.com"
        ));
        assert!(!still_showing(None, "design@example.com"));
    }

    #[test]
    fn an_invitation_with_no_uid_answers_for_nothing() {
        assert!(!still_showing(Some(""), ""));
        assert!(!still_showing(Some("   "), "   "));
        assert!(!still_showing(Some("design@example.com"), ""));
    }

    #[test]
    fn calendars_land_only_on_the_invitation_they_went_for() {
        for owned in [false, true] {
            assert!(still_shows_target(Some("a@x"), "a@x", owned));
            assert!(!still_shows_target(Some("b@x"), "a@x", owned));
            assert!(!still_shows_target(None, "a@x", owned));
            assert!(!still_shows_target(Some("a@x"), "", owned));
        }
    }

    #[test]
    fn only_a_calendar_file_window_matches_an_empty_id() {
        assert!(still_shows_target(Some(""), "", true));
        assert!(!still_shows_target(None, "", true));
        assert!(!still_shows_target(Some(""), "", false));
    }

    #[test]
    fn a_taken_hour_names_what_takes_it() {
        assert_eq!(clash(&[]), None);
        assert_eq!(
            clash(&["Design crit".to_string()]).as_deref(),
            Some("You have Design crit then")
        );
        assert_eq!(
            clash(&["Design crit".to_string(), "Standup".to_string()]).as_deref(),
            Some("You have Design crit and Standup then")
        );
        assert_eq!(
            clash(&[
                "Design crit".to_string(),
                "Standup".to_string(),
                "One to one".to_string(),
            ])
            .as_deref(),
            Some("You have Design crit and 2 more then")
        );
    }

    #[test]
    fn the_organizer_line_follows_who_is_speaking() {
        assert_eq!(
            organizer_line(&showing("REQUEST", &[]).invitation).as_deref(),
            Some("Priya Raman, organizer")
        );
        assert_eq!(
            organizer_line(&showing("REPLY", &[]).invitation).as_deref(),
            Some("Reply to the invitation from Priya Raman")
        );
        let mut anonymous = showing("REQUEST", &[]).invitation;
        anonymous.organizer = None;
        assert_eq!(organizer_line(&anonymous), None);
    }

    #[test]
    fn the_guest_list_calls_the_user_you_and_carries_their_answer() {
        let mut showing = showing(
            "REQUEST",
            &[
                "ATTENDEE;PARTSTAT=ACCEPTED;CN=Ann Lee:mailto:ann@example.com",
                "ATTENDEE;PARTSTAT=NEEDS-ACTION;CN=Me:mailto:me@example.com",
            ],
        );
        showing.answer = Some(Answer::Yes);
        let guests = attending(&showing);
        assert_eq!(guests[0].name, "Ann Lee");
        assert_eq!(guests[0].answer, Some(Answer::Yes));
        assert_eq!(guests[1].name, "You");
        assert_eq!(guests[1].answer, Some(Answer::Yes));
    }

    #[test]
    fn the_guest_summary_counts_each_answer() {
        let showing = showing(
            "REQUEST",
            &[
                "ATTENDEE;PARTSTAT=ACCEPTED;CN=Ann Lee:mailto:ann@example.com",
                "ATTENDEE;PARTSTAT=ACCEPTED;CN=Bo Chen:mailto:bo@example.com",
                "ATTENDEE;PARTSTAT=TENTATIVE;CN=Cal Diaz:mailto:cal@example.com",
                "ATTENDEE;PARTSTAT=NEEDS-ACTION;CN=Me:mailto:me@example.com",
            ],
        );
        assert_eq!(
            guest_summary(&attending(&showing)),
            "4 guests · 2 yes, 1 maybe, 1 awaiting"
        );
    }

    /// Phase D review M10: the name and the answer are one sentence from
    /// Rust, so a frontend joins nothing.
    #[test]
    fn a_guests_line_names_them_and_what_they_said() {
        let held = Held::new(showing(
            "REQUEST",
            &[
                "ATTENDEE;PARTSTAT=ACCEPTED;CN=Ann Lee:mailto:ann@example.com",
                "ATTENDEE;PARTSTAT=NEEDS-ACTION;CN=Bo Chen:mailto:bo@example.com",
            ],
        ));
        let card = held.card(Local::now());
        let rows = card.guests.expect("guests").rows;
        assert_eq!(rows[0].line, format!("Ann Lee: {}", rows[0].said));
        assert_eq!(rows[1].line, "Bo Chen: No reply yet");
    }

    #[test]
    fn a_card_whose_event_left_the_calendar_offers_add_again() {
        let mut held = Held::new(showing("REQUEST", &[]));
        let uid = held.showing().invitation.uid.clone();
        assert!(held.set_on_calendar(
            &uid,
            Spot {
                account_id: 1,
                calendar: "primary".into(),
                id: "e".into(),
                start: 1,
            }
        ));
        assert_eq!(held.card(Local::now()).calendar, CalendarButton::Show);
        assert!(held.set_off_calendar(&uid));
        assert_eq!(held.card(Local::now()).calendar, CalendarButton::Add);
        // A card for another invitation is left alone.
        assert!(!held.set_off_calendar("another"));
    }

    #[test]
    fn the_guest_line_counts_who_said_yes() {
        let showing = showing(
            "REQUEST",
            &[
                "ATTENDEE;PARTSTAT=ACCEPTED;CN=Ann Lee:mailto:ann@example.com",
                "ATTENDEE;PARTSTAT=ACCEPTED;CN=Bo Chen:mailto:bo@example.com",
                "ATTENDEE;PARTSTAT=TENTATIVE;CN=Cal Diaz:mailto:cal@example.com",
                "ATTENDEE;PARTSTAT=NEEDS-ACTION;CN=Me:mailto:me@example.com",
            ],
        );
        assert_eq!(said_yes(&attending(&showing)), "2 of 4 said yes");
    }

    #[test]
    fn the_second_line_gives_the_time_then_the_place() {
        let mut event = showing("REQUEST", &[]).invitation;
        event.location = Some("Room 2.04".to_string());
        assert_eq!(
            joined(&[Some("Wednesday".to_string()), event.location.clone()]),
            "Wednesday · Room 2.04"
        );
        assert_eq!(joined(&[Some("Wednesday".to_string()), None]), "Wednesday");
        assert_eq!(joined(&[None, Some(" ".to_string())]), "");
    }

    #[test]
    fn the_answers_run_yes_maybe_no_and_only_the_one_given_is_filled() {
        let order: Vec<Answer> = ANSWERS.to_vec();
        assert_eq!(order, [Answer::Yes, Answer::Maybe, Answer::No]);
        for answer in ANSWERS {
            assert!(
                !words::answer_filled(answer, None),
                "{answer:?} before any answer"
            );
        }
        assert!(words::answer_filled(Answer::Maybe, Some(Answer::Maybe)));
        assert!(!words::answer_filled(Answer::Yes, Some(Answer::Maybe)));
    }

    #[test]
    fn the_news_line_says_what_the_message_did_to_the_event() {
        let now = Local::now();
        let mut showing = showing("REQUEST", &[]);
        assert_eq!(news(&showing, now), None);
        showing.change = Some(Change::Updated);
        assert_eq!(
            news(&showing, now).as_deref(),
            Some("The organizer changed this meeting")
        );
        assert_eq!(news_tone(&showing), "changed");
        showing.change = Some(Change::Moved {
            was: 1_717_924_800_000,
            all_day: false,
        });
        assert!(
            news(&showing, now).is_some_and(|line| line.starts_with("This meeting moved from "))
        );
        showing.change = Some(Change::Cancelled);
        assert_eq!(
            news(&showing, now).as_deref(),
            Some("The organizer canceled this meeting")
        );
        assert_eq!(news_tone(&showing), "cancelled");
    }

    #[test]
    fn a_cancellation_reads_as_one_without_a_change_behind_it() {
        let showing = showing("CANCEL", &[]);
        assert_eq!(
            news(&showing, Local::now()).as_deref(),
            Some("This meeting is canceled")
        );
        assert_eq!(news_tone(&showing), "cancelled");
    }

    #[test]
    fn the_times_offered_move_the_meeting_whole() {
        let starts_at = 1_717_924_800_000;
        let offered = nearby(starts_at);
        assert_eq!(offered.len(), 4);
        assert_eq!(offered[0].1, starts_at + 30 * 60 * 1_000);
        assert_eq!(offered[1].1, starts_at + 60 * 60 * 1_000);
        assert!(offered[2].1 > offered[1].1);
        assert!(offered[3].1 > offered[2].1);
        assert!(nearby(EpochMillis::MAX).is_empty());
    }

    #[test]
    fn a_request_offers_three_answers_and_five_ways_to_propose() {
        let held = Held::new(showing(
            "REQUEST",
            &["ATTENDEE;CN=Me:mailto:me@example.com"],
        ));
        let card = held.card(Local::now());
        assert!(card.answerable);
        assert_eq!(card.answers.len(), 3);
        assert!(card.answers.iter().all(|a| !a.pressed));
        // Four times near the asked one, and a way to pick another.
        assert_eq!(card.proposals.len(), 5);
        assert_eq!(card.proposals.last().map(|p| p.1), Some(Proposal::Pick));
        assert_eq!(card.title, "Design review");
    }

    #[test]
    fn four_nearby_times_are_offered() {
        let labels: Vec<String> = nearby(1_718_010_000_000)
            .into_iter()
            .map(|(label, _)| label)
            .collect();
        assert_eq!(
            labels,
            [
                "Half an Hour Later",
                "An Hour Later",
                "Same Time Tomorrow",
                "Same Time Next Week"
            ]
        );
    }

    #[test]
    fn an_invitation_the_person_sent_has_no_answers() {
        let mut mine = showing("REQUEST", &[]);
        mine.me = vec!["priya@example.com".to_string()];
        let card = Held::new(mine).card(Local::now());
        assert!(!card.answerable);
        assert!(card.proposals.is_empty());
        assert!(!card.reach);
    }

    #[test]
    fn a_late_answer_for_another_invitation_changes_nothing() {
        let mut held = Held::new(showing("REQUEST", &[]));
        assert!(!held.set_busy("other@example.com", vec!["Lunch".into()]));
        assert!(!held.set_went("", Some("Sent".into())));
        assert!(!held.set_answer("other@example.com", Some(Answer::Yes)));
        let card = held.card(Local::now());
        assert!(card.clash.is_none() && card.went.is_none());
        assert!(card.answers.iter().all(|a| !a.pressed));
        // The one on screen takes them.
        assert!(held.set_busy("design@example.com", vec!["Lunch".into()]));
        assert!(held.set_answer("design@example.com", Some(Answer::Yes)));
        let card = held.card(Local::now());
        assert_eq!(card.clash.as_deref(), Some("You have Lunch then"));
        assert!(
            card.answers
                .iter()
                .any(|a| a.pressed && a.answer == Answer::Yes)
        );
    }
}
