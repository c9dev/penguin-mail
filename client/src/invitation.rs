//! An invitation as plain data: what the card above a message shows, the
//! calendars it offers to add events to, the events a calendar file
//! holds, and the hours around the event for the card's strip. The card
//! that draws them belongs to the frontend.

pub mod answers;
pub mod card;
pub mod strip;

use mailrs_domain::invitation::{Answer, Invitation, Method, Scope};
use mailrs_domain::{AccountId, Address, EpochMillis};
use mailrs_sync::{Change, Spot};

/// A calendar the card offers to add a file's events to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddTo {
    pub account_id: AccountId,
    /// The provider's id for the calendar.
    pub calendar: String,
    /// What the picker says: the calendar's name, with the account's
    /// address after it when the person has more than one.
    pub label: String,
    /// The account's own calendar, which the picker starts on.
    pub primary: bool,
}

/// What the card asks the window to do.
pub enum Action {
    /// Send this answer to the organizer, for the one occurrence the
    /// invitation names or for the whole series, with the note the user
    /// wrote under the buttons.
    Answer(Answer, Scope, Option<String>),
    /// Ask the organizer for another time.
    Propose(Proposal),
    /// Hand the `.ics` to the desktop, which files it in GNOME Calendar.
    /// The card asks this only where it knows no calendar of the
    /// account's to add to.
    AddToCalendar,
    /// Add these events of the file to a calendar of the account.
    Import(Vec<Invitation>, AddTo),
    /// Switch the main window to the calendar, on the event's day, with
    /// its popover open.
    ShowInCalendar,
    /// Ask for the calendar permission the account withheld, so the event
    /// can show in Calendar.
    GrantAccess,
}

/// Which time to propose to the organizer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Proposal {
    /// One of the times the card offered, worked out from the one the
    /// organizer asked for.
    At(EpochMillis),
    /// Whatever the user picks from a calendar.
    Pick,
}

/// One invitation as the card shows it.
#[derive(Clone)]
pub struct Showing {
    /// The message that carries the invitation, which the card sits in.
    pub message_id: String,
    pub invitation: Invitation,
    /// The other events of the same file, for a card that adds them.
    pub also: Vec<Invitation>,
    pub change: Option<Change>,
    /// The answer the user already sent, if any. It wins over the guest
    /// list the organizer sent, which was written before the user answered.
    pub answer: Option<Answer>,
    /// The addresses of the account the message arrived in, so the card can
    /// find the user among the guests and call them "You".
    pub me: Vec<String>,
    /// Where the event sits in the calendar's copy on this computer, once
    /// the thread run has looked. `None` until then, and for an event the
    /// copy lacks.
    pub on_calendar: Option<Spot>,
}

impl Showing {
    /// The address an answer goes out as: the one the invitation reached,
    /// under the name the organizer put on the guest list, so a reply
    /// matches the guest it answers for. An invitation that lists none of
    /// the account's addresses answers as the account itself.
    pub fn answering_as(&self) -> Option<Address> {
        let guest = self.invitation.me(&self.me);
        Some(Address {
            name: guest.and_then(|guest| guest.who.name.clone()),
            email: match guest {
                Some(guest) => guest.who.email.clone(),
                None => self.me.first()?.clone(),
            },
        })
    }
}

/// The events of a file, as the card offers them. A request asks somebody
/// to answer it, and a file has nobody to answer to, so it reads as an
/// event to keep like the rest. `Err` holds the parser's reason for a file
/// it refused, which is not the same as a file with no events.
pub fn events_of(text: &str) -> Result<Vec<Invitation>, String> {
    Ok(mailrs_domain::invitation::try_read_all(text)?
        .into_iter()
        .map(|event| match event.method {
            Method::Request => Invitation {
                method: Method::Publish,
                ..event
            },
            _ => event,
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use mailrs_domain::invitation;

    use super::*;

    const REQUEST: &str = "BEGIN:VCALENDAR\r\nMETHOD:REQUEST\r\nBEGIN:VEVENT\r\nUID:a@x\r\n\
        DTSTART:20261105T083000Z\r\nSUMMARY:Review\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

    /// A booking tool's itinerary: no METHOD, and no UID on its events,
    /// which is what stops the import from adding them twice.
    const BOOKING: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\n\
        SUMMARY:PLANE to London\r\nDTSTART:20261130T161000Z\r\n\
        DTEND:20261130T174500Z\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

    /// The file from issue 265: a line that continues the description
    /// without a leading space.
    const BAD_CONTINUATION: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\n\
        PRODID:-//Example//Calendar Test//EN\r\nBEGIN:VEVENT\r\nUID:calendar-test@example.invalid\r\n\
        DTSTAMP:20270101T120000Z\r\nDTSTART:20270102T120000Z\r\nDTEND:20270102T130000Z\r\n\
        SUMMARY:Example event\r\nDESCRIPTION:First paragraph\r\n\
        \\nWir wünschen Ihnen eine gute Fahrt.\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

    #[test]
    fn a_saved_invitation_reads_as_an_event_to_keep() {
        let events = events_of(REQUEST).unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].card(), invitation::Card::Add);
    }

    #[test]
    fn a_booking_with_no_ids_still_reads_as_events_to_add() {
        let events = events_of(BOOKING).unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].uid, "");
        assert_eq!(events[0].card(), invitation::Card::Add);
    }

    #[test]
    fn a_cancellation_stays_news() {
        let events = events_of(&REQUEST.replace("REQUEST", "CANCEL")).unwrap();
        assert_eq!(events[0].card(), invitation::Card::News);
    }

    #[test]
    fn text_that_is_no_calendar_is_unreadable_not_empty() {
        assert!(events_of("just some words").is_err());
    }

    #[test]
    fn a_calendar_with_no_events_is_readable_and_empty() {
        let empty = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nEND:VCALENDAR\r\n";
        assert_eq!(events_of(empty).unwrap().len(), 0);
    }

    #[test]
    fn a_bad_continuation_line_is_unreadable() {
        assert!(events_of(BAD_CONTINUATION).is_err());
    }
}
