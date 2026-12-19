//! What an event's popover says and offers: the rows it shows, in what
//! words, which answers it fills, whether it asks a note of the guest and
//! where the focus starts. A window draws these; it decides none of them.

use chrono_tz::Tz;
use mailrs_domain::calendar::{Access, Calendar, Event, Guest, Occurrence};
use mailrs_domain::invitation::Answer;
use mailrs_domain::translate::{fill, gettext};
use mailrs_sync::AccountServices;

use super::draft::{self, Removal};
use super::{files, kinds};
use crate::calendar_words as words;
use crate::offered;

/// Guests past this many collapse behind "Show all", so a meeting of
/// forty does not fill the popover.
pub const MOST_GUESTS_SHOWN: usize = 5;

/// The order the approved design answers in: Yes, Maybe, No.
/// `Answer::ALL` orders Yes, No, Maybe, for the invitation card.
pub const ANSWER_ORDER: [Answer; 3] = [Answer::Yes, Answer::Maybe, Answer::No];

/// Who organized the event, by name where a guest row gives one,
/// otherwise the bare organizer address the event carries.
pub fn organizer_name(event: &Event) -> Option<String> {
    if let Some(guest) = event.guests.iter().find(|guest| guest.organizer) {
        return Some(guest.name.clone().unwrap_or_else(|| guest.email.clone()));
    }
    event.organizer.clone()
}

/// Up to `limit` of `guests`, and how many more there are past it, for
/// the popover's own list: the first few show, and a "Show all" button
/// covers the rest.
pub fn guests_shown(guests: &[Guest], limit: usize) -> (&[Guest], usize) {
    if guests.len() > limit {
        (&guests[..limit], guests.len() - limit)
    } else {
        (guests, 0)
    }
}

/// What the window knows that the event alone does not say.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Facts {
    /// Edit and Delete, or neither.
    pub buttons: Option<draft::Popover>,
    /// Whether the account's server sends the organizer the answer.
    pub organizer_hears: bool,
    /// Whether the account may propose another time for this event.
    pub proposable: bool,
}

/// The facts of `o` from its calendar's `access`, what its account's
/// provider offers and what the account withheld. `services` is the
/// running account, `None` while it has not started.
pub fn facts(
    o: &Occurrence,
    access: Access,
    offers_calendar: bool,
    withheld_calendar: bool,
    provider: Option<mailrs_domain::Provider>,
    services: Option<&AccountServices>,
) -> Facts {
    let buttons = draft::editing(&o.event, access, offers_calendar, withheld_calendar).popover();
    // A proposal moves a meeting's time, so a whole-day event and one
    // with nobody to ask get no door to it, and nor does an account
    // with no mail to send it.
    let proposable = !o.event.all_day
        && (o.event.organizer.is_some() || o.event.guests.iter().any(|g| g.organizer && !g.me))
        && offered::can_propose(provider, services);
    Facts {
        buttons,
        organizer_hears: offered::organizer_hears(provider, services),
        proposable,
    }
}

/// A row that opens an address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub title: String,
    pub url: String,
    /// What a screen reader hears.
    pub spoken: String,
}

/// One guest's row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuestLine {
    pub name: String,
    pub said: String,
    pub answer: Option<Answer>,
    pub spoken: String,
}

/// A run of the notes: plain text, or an address that opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteRun {
    pub text: String,
    pub link: Option<String>,
}

/// One file on the event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileLine {
    pub title: String,
    pub note: Option<String>,
    pub mime: String,
    /// Where it opens, for a file on Drive.
    pub url: Option<String>,
    pub spoken: String,
}

/// One of the guest's three answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnswerButton {
    pub answer: Answer,
    pub title: String,
    pub spoken: String,
    /// The answer given: only it is filled.
    pub filled: bool,
}

/// What a guest may answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answers {
    /// What a screen reader hears of the group: "Not answered yet" until
    /// there is an answer.
    pub hint: String,
    pub buttons: Vec<AnswerButton>,
    /// The field for words the organizer reads with the answer.
    pub takes_note: bool,
    /// That the organizer will not hear the answer.
    pub unheard: Option<String>,
    pub propose: bool,
}

/// Where the focus starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    Answer,
    Place,
    Join,
    Edit,
    Nothing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Details {
    pub title: String,
    /// The event's own color, or its calendar's.
    pub color: String,
    pub when: String,
    pub repeats: Option<String>,
    pub calendar: String,
    pub kind: Option<String>,
    pub place: Option<Link>,
    pub join: Option<Link>,
    pub people: Option<String>,
    pub guests: Vec<GuestLine>,
    pub guests_shown: usize,
    pub guests_more: Option<String>,
    pub notes: Vec<NoteRun>,
    pub notes_short: Option<Vec<NoteRun>>,
    pub files: Vec<FileLine>,
    pub answers: Option<Answers>,
    pub edit: bool,
    /// The Delete button's words, or none for an event nobody here may
    /// delete.
    pub delete: Option<String>,
    pub focus: Focus,
}

fn runs(notes: &str) -> Vec<NoteRun> {
    words::notes_runs(notes)
        .into_iter()
        .map(|(text, link)| NoteRun { text, link })
        .collect()
}

/// Everything the popover of `o` shows. `calendar` is the one it is on,
/// and `desktop_zone` the zone the computer is set to.
pub fn details(o: &Occurrence, calendar: &Calendar, facts: &Facts, desktop_zone: Tz) -> Details {
    let event = &o.event;
    let zone: Tz = event.zone.parse().unwrap_or(desktop_zone);
    let mut when = words::when_words(o, &chrono::Local);
    // Names the event's own zone beside the desktop's when they differ
    // ("15:00-16:00, 09:00 New York"), so a meeting in another zone does
    // not read as if it ran in this one.
    if !event.all_day
        && let Some(own_zone) = words::own_zone_words(o.start, zone, desktop_zone)
    {
        when = fill(
            &gettext("{when}, {zone}"),
            &[("when", &when), ("zone", &own_zone)],
        );
    }
    let kind = if event.calendar == mailrs_sync::calendar_copy::birthdays::ID {
        Some(gettext(
            "Birthday from your contacts. Edit the contact to change it.",
        ))
    } else {
        kinds::popover_words(&event.kind)
    };
    let place = (!event.place.is_empty()).then(|| Link {
        title: event.place.clone(),
        url: words::maps_url(&event.place),
        spoken: words::open_place_words(&event.place),
    });
    let notes = mailrs_mime::notes::text(&event.description);
    let notes_short = (!notes.is_empty() && words::notes_need_more(&notes))
        .then(|| runs(&words::notes_collapsed(&notes)));
    let organizer = organizer_name(event);
    let people = words::people_words(organizer.as_deref(), &event.guests);
    let join = words::meeting_link(
        event.conference.as_deref(),
        &event.place,
        &event.description,
    )
    .map(|url| {
        let title = words::join_words(&url);
        Link {
            spoken: title.clone(),
            title,
            url,
        }
    });
    let (_, hidden) = guests_shown(&event.guests, MOST_GUESTS_SHOWN);
    let guests = event
        .guests
        .iter()
        .map(|guest| {
            let (name, said) = (
                words::guest_name_words(guest),
                words::guest_answer_words(guest),
            );
            GuestLine {
                spoken: format!("{name}, {said}"),
                name,
                said,
                answer: guest.answer,
            }
        })
        .collect();
    let files = event
        .attachments
        .as_deref()
        .unwrap_or_default()
        .iter()
        .map(|file| {
            let (title, note) = (files::title(file), files::note(file));
            let url = file.link().map(str::to_string);
            FileLine {
                spoken: match &url {
                    Some(_) => files::open_words(file),
                    None => match &note {
                        Some(note) => format!("{title}, {note}"),
                        None => title.clone(),
                    },
                },
                title,
                note,
                mime: file.mime_type.clone(),
                url,
            }
        })
        .collect();

    let guest = draft::limited(event);
    let answered = event.my_answer.is_some();
    let answers = guest.then(|| Answers {
        hint: if answered {
            String::new()
        } else {
            gettext("Not answered yet")
        },
        buttons: ANSWER_ORDER
            .iter()
            .map(|&answer| {
                let filled = words::answer_filled(answer, event.my_answer);
                AnswerButton {
                    answer,
                    title: answer.label(),
                    spoken: if filled {
                        format!("{}, {}", answer.label(), gettext("Your answer"))
                    } else {
                        answer.label()
                    },
                    filled,
                }
            })
            .collect(),
        takes_note: facts.organizer_hears,
        unheard: (!facts.organizer_hears).then(|| {
            gettext(
                "This calendar's server sends no replies, so the organizer will not hear your answer.",
            )
        }),
        propose: facts.proposable,
    });
    let edit = facts.buttons.is_some_and(|b| b.edit);
    let delete = facts.buttons.map(|b| match b.removal {
        Removal::Event => gettext("Delete"),
        Removal::OwnCopy => gettext("Remove from My Calendar"),
    });
    // A guest opens the popover to answer, so the focus starts on the
    // current answer; anyone else starts on the first row they can press.
    let focus = if guest {
        Focus::Answer
    } else if place.is_some() {
        Focus::Place
    } else if join.is_some() {
        Focus::Join
    } else if edit {
        Focus::Edit
    } else {
        Focus::Nothing
    };
    Details {
        title: event.title.clone(),
        color: event
            .color
            .clone()
            .unwrap_or_else(|| calendar.color.clone()),
        when,
        repeats: words::series_words(&event.rules, o.start, zone),
        calendar: calendar.name.clone(),
        kind,
        place,
        join,
        people: (!people.is_empty()).then_some(people),
        guests,
        guests_shown: event.guests.len().min(MOST_GUESTS_SHOWN),
        guests_more: (hidden > 0).then(|| words::more_guests_words(hidden)),
        notes: runs(&notes),
        notes_short,
        files,
        answers,
        edit,
        delete,
        focus,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use mailrs_domain::calendar::{Calendar, Event, Guest, Occurrence};

    use super::*;

    fn guest(email: &str) -> Guest {
        Guest {
            email: email.to_string(),
            ..Guest::default()
        }
    }

    #[test]
    fn guests_shown_gives_every_guest_under_the_cap() {
        let guests = vec![guest("a@example.com"), guest("b@example.com")];
        let (shown, more) = guests_shown(&guests, 5);
        assert_eq!(shown.len(), 2);
        assert_eq!(more, 0);
    }

    #[test]
    fn guests_shown_caps_the_list_and_counts_the_rest() {
        let guests: Vec<Guest> = (0..7).map(|n| guest(&format!("{n}@example.com"))).collect();
        let (shown, more) = guests_shown(&guests, 5);
        assert_eq!(shown.len(), 5);
        assert_eq!(shown[0].email, "0@example.com");
        assert_eq!(shown[4].email, "4@example.com");
        assert_eq!(more, 2);
    }

    #[test]
    fn organizer_name_prefers_the_marked_guest_over_the_bare_organizer_field() {
        let event = Event {
            organizer: Some("bare@example.com".to_string()),
            guests: vec![Guest {
                name: Some("Rita Lopes".to_string()),
                organizer: true,
                ..Guest::default()
            }],
            ..Event::default()
        };
        assert_eq!(organizer_name(&event), Some("Rita Lopes".to_string()));
    }

    #[test]
    fn organizer_name_falls_back_to_the_bare_field_with_no_guest_marked() {
        let event = Event {
            organizer: Some("bare@example.com".to_string()),
            ..Event::default()
        };
        assert_eq!(organizer_name(&event), Some("bare@example.com".to_string()));
    }

    const HOUR: i64 = 3_600_000;
    /// 2026-12-22 15:00 UTC.
    const AT: i64 = 1_797_951_600_000;

    fn invited(my_answer: Option<Answer>) -> Occurrence {
        let event = Event {
            title: "Planning".into(),
            zone: "UTC".into(),
            start: AT,
            end: AT + HOUR,
            organizer: Some("rita@example.com".into()),
            my_answer,
            guests: vec![
                Guest {
                    email: "rita@example.com".into(),
                    name: Some("Rita Lopes".into()),
                    organizer: true,
                    answer: Some(Answer::Yes),
                    ..Guest::default()
                },
                Guest {
                    email: "me@example.com".into(),
                    me: true,
                    answer: my_answer,
                    ..Guest::default()
                },
            ],
            ..Event::default()
        };
        Occurrence {
            account_id: 1,
            event: Arc::new(event),
            start: AT,
            end: AT + HOUR,
        }
    }

    fn seen(propose: bool, hears: bool, own: bool) -> Facts {
        Facts {
            buttons: Some(draft::Popover {
                edit: true,
                removal: if own {
                    Removal::OwnCopy
                } else {
                    Removal::Event
                },
            }),
            organizer_hears: hears,
            proposable: propose,
        }
    }

    fn calendar() -> Calendar {
        Calendar {
            name: "Work".into(),
            color: "#4285f4".into(),
            ..Calendar::default()
        }
    }

    #[test]
    fn a_guest_gets_three_answers_with_the_given_one_filled() {
        let o = invited(Some(Answer::Maybe));
        let shown = details(&o, &calendar(), &seen(true, true, true), Tz::UTC);
        let answers = shown.answers.expect("a guest answers");
        let order: Vec<_> = answers.buttons.iter().map(|b| b.answer).collect();
        assert_eq!(order, [Answer::Yes, Answer::Maybe, Answer::No]);
        let filled: Vec<_> = answers.buttons.iter().map(|b| b.filled).collect();
        assert_eq!(filled, [false, true, false]);
        assert!(answers.hint.is_empty(), "an answer is given");
        assert!(answers.propose);
        assert_eq!(shown.focus, Focus::Answer);

        let before = details(
            &invited(None),
            &calendar(),
            &seen(true, true, true),
            Tz::UTC,
        )
        .answers
        .unwrap();
        assert_eq!(before.hint, "Not answered yet");
        assert!(before.buttons.iter().all(|b| !b.filled));
    }

    #[test]
    fn an_organizer_who_will_not_hear_gets_no_note_field() {
        let o = invited(None);
        let hears = details(&o, &calendar(), &seen(false, true, true), Tz::UTC)
            .answers
            .unwrap();
        assert!(hears.takes_note && hears.unheard.is_none());
        let deaf = details(&o, &calendar(), &seen(false, false, true), Tz::UTC)
            .answers
            .unwrap();
        assert!(!deaf.takes_note);
        assert!(deaf.unheard.unwrap().contains("will not hear"));
    }

    #[test]
    fn an_event_in_another_zone_names_it_beside_the_time() {
        let mut o = invited(None);
        Arc::make_mut(&mut o.event).zone = "America/New_York".into();
        let shown = details(&o, &calendar(), &seen(false, true, true), Tz::UTC);
        assert!(shown.when.contains("New York"), "{}", shown.when);
        let same = details(
            &invited(None),
            &calendar(),
            &seen(false, true, true),
            Tz::UTC,
        );
        assert!(!same.when.contains("New York"), "{}", same.when);
    }

    #[test]
    fn a_guests_own_copy_says_remove_from_my_calendar() {
        let o = invited(None);
        let own = details(&o, &calendar(), &seen(false, true, true), Tz::UTC);
        assert_eq!(own.delete.as_deref(), Some("Remove from My Calendar"));
        let whole = details(&o, &calendar(), &seen(false, true, false), Tz::UTC);
        assert_eq!(whole.delete.as_deref(), Some("Delete"));
        let none = details(
            &o,
            &calendar(),
            &Facts {
                buttons: None,
                ..seen(false, true, false)
            },
            Tz::UTC,
        );
        assert!(none.delete.is_none() && !none.edit);
    }

    #[test]
    fn the_guests_collapse_past_five_and_say_how_many_more() {
        let mut o = invited(None);
        Arc::make_mut(&mut o.event).guests =
            (0..8).map(|n| guest(&format!("{n}@example.com"))).collect();
        let shown = details(&o, &calendar(), &seen(false, true, false), Tz::UTC);
        assert_eq!((shown.guests.len(), shown.guests_shown), (8, 5));
        assert_eq!(shown.guests_more.as_deref(), Some("and 3 more"));
    }

    #[test]
    fn the_focus_starts_on_the_first_row_a_person_can_press() {
        let mut o = invited(None);
        let event = Arc::make_mut(&mut o.event);
        event.guests.clear();
        let edit = details(&o, &calendar(), &seen(false, true, false), Tz::UTC);
        assert_eq!(edit.focus, Focus::Edit);
        Arc::make_mut(&mut o.event).conference = Some("https://meet.google.com/abc".into());
        let join = details(&o, &calendar(), &seen(false, true, false), Tz::UTC);
        assert_eq!(join.focus, Focus::Join);
        Arc::make_mut(&mut o.event).place = "Rua Augusta 1".into();
        let place = details(&o, &calendar(), &seen(false, true, false), Tz::UTC);
        assert_eq!(place.focus, Focus::Place);
        assert_eq!(place.join.unwrap().title, "Join with Google Meet");
        let nothing = details(
            &o,
            &calendar(),
            &Facts {
                buttons: None,
                ..seen(false, true, false)
            },
            Tz::UTC,
        );
        assert_eq!(nothing.focus, Focus::Place, "a place still opens");
    }

    #[test]
    fn an_event_takes_its_own_color_over_its_calendars() {
        let mut o = invited(None);
        assert_eq!(
            details(&o, &calendar(), &seen(false, true, false), Tz::UTC).color,
            "#4285f4"
        );
        Arc::make_mut(&mut o.event).color = Some("#33b679".into());
        assert_eq!(
            details(&o, &calendar(), &seen(false, true, false), Tz::UTC).color,
            "#33b679"
        );
    }
}
