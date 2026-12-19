//! An event's details for the popover: Rust says every row and its words,
//! and Swift draws them. [`mailrs_client::calendar::details`] holds the
//! rules; this finds the event and the facts around it on the owner's
//! thread.

use std::rc::Rc;
use std::sync::Arc;

use chrono_tz::Tz;
use mailrs_client::calendar::details::{self, Details, Focus};
use mailrs_domain::calendar::{Access, Event, Occurrence};

use super::page::{CalendarHandle, OpenCalendar};
use super::records::{AgendaRowData, EventSpotData};
use crate::FfiError;
use crate::ThreadKey;
use crate::owner::Owned;
use crate::thread::InvitationAnswerKind;

/// A row that opens an address.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DetailsLinkData {
    pub title: String,
    pub url: String,
    pub spoken: String,
}

/// One guest's row, with the answer they gave.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DetailsGuestData {
    pub name: String,
    pub said: String,
    pub answer: Option<InvitationAnswerKind>,
    pub spoken: String,
}

/// A run of the notes: plain text, or an address that opens.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct NoteRunData {
    pub text: String,
    pub link: Option<String>,
}

/// One file on the event.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EventFileData {
    pub title: String,
    pub note: Option<String>,
    pub mime: String,
    /// Where it opens, for a file on Drive.
    pub url: Option<String>,
    pub spoken: String,
}

/// One of the three answers.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EventAnswerData {
    pub kind: InvitationAnswerKind,
    pub title: String,
    pub spoken: String,
    pub filled: bool,
}

/// What a guest may answer.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EventAnswersData {
    pub hint: String,
    pub buttons: Vec<EventAnswerData>,
    pub takes_note: bool,
    pub unheard: Option<String>,
    pub propose: bool,
}

/// Where the focus starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum DetailsFocusKind {
    Answer,
    Place,
    Join,
    Edit,
    Nothing,
}

/// Every row of an event's popover.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EventDetailsData {
    pub spot: EventSpotData,
    pub title: String,
    pub color: String,
    pub when: String,
    pub repeats: Option<String>,
    pub calendar: String,
    pub kind: Option<String>,
    pub place: Option<DetailsLinkData>,
    pub join: Option<DetailsLinkData>,
    pub people: Option<String>,
    pub guests: Vec<DetailsGuestData>,
    /// How many of `guests` show before Show All.
    pub guests_shown: u32,
    pub guests_more: Option<String>,
    pub notes: Vec<NoteRunData>,
    /// The notes cut short, with Show More to the whole.
    pub notes_short: Option<Vec<NoteRunData>>,
    pub files: Vec<EventFileData>,
    pub answers: Option<EventAnswersData>,
    pub edit: bool,
    /// The Delete button's words: Delete, or Remove from My Calendar.
    pub delete: Option<String>,
    pub focus: DetailsFocusKind,
}

fn link(link: details::Link) -> DetailsLinkData {
    DetailsLinkData {
        title: link.title,
        url: link.url,
        spoken: link.spoken,
    }
}

fn runs(runs: Vec<details::NoteRun>) -> Vec<NoteRunData> {
    runs.into_iter()
        .map(|run| NoteRunData {
            text: run.text,
            link: run.link,
        })
        .collect()
}

impl EventDetailsData {
    fn of(spot: EventSpotData, shown: Details) -> EventDetailsData {
        EventDetailsData {
            spot,
            title: shown.title,
            color: shown.color,
            when: shown.when,
            repeats: shown.repeats,
            calendar: shown.calendar,
            kind: shown.kind,
            place: shown.place.map(link),
            join: shown.join.map(link),
            people: shown.people,
            guests: shown
                .guests
                .into_iter()
                .map(|guest| DetailsGuestData {
                    name: guest.name,
                    said: guest.said,
                    answer: guest.answer.map(Into::into),
                    spoken: guest.spoken,
                })
                .collect(),
            guests_shown: u32::try_from(shown.guests_shown).unwrap_or(u32::MAX),
            guests_more: shown.guests_more,
            notes: runs(shown.notes),
            notes_short: shown.notes_short.map(runs),
            files: shown
                .files
                .into_iter()
                .map(|file| EventFileData {
                    title: file.title,
                    note: file.note,
                    mime: file.mime,
                    url: file.url,
                    spoken: file.spoken,
                })
                .collect(),
            answers: shown.answers.map(|answers| EventAnswersData {
                hint: answers.hint,
                buttons: answers
                    .buttons
                    .into_iter()
                    .map(|button| EventAnswerData {
                        kind: button.answer.into(),
                        title: button.title,
                        spoken: button.spoken,
                        filled: button.filled,
                    })
                    .collect(),
                takes_note: answers.takes_note,
                unheard: answers.unheard,
                propose: answers.propose,
            }),
            edit: shown.edit,
            delete: shown.delete,
            focus: match shown.focus {
                Focus::Answer => DetailsFocusKind::Answer,
                Focus::Place => DetailsFocusKind::Place,
                Focus::Join => DetailsFocusKind::Join,
                Focus::Edit => DetailsFocusKind::Edit,
                Focus::Nothing => DetailsFocusKind::Nothing,
            },
        }
    }
}

/// The zone the Mac is set to, UTC when it names none the app knows.
pub(super) fn desktop_zone() -> Tz {
    iana_time_zone::get_timezone()
        .ok()
        .and_then(|name| name.parse().ok())
        .unwrap_or(Tz::UTC)
}

impl OpenCalendar {
    /// The details of `o`, with what the view knows around it.
    pub(super) fn details_of(&self, o: &Occurrence) -> EventDetailsData {
        let calendar = self
            .calendars
            .borrow()
            .get(&(o.account_id, o.event.calendar.clone()))
            .cloned()
            .unwrap_or_default();
        let (offers, withheld, provider) = self
            .accounts
            .borrow()
            .iter()
            .find(|(a, _, _)| a.id == o.account_id)
            .map_or((false, true, None), |(a, offers, withheld)| {
                (offers.calendar, withheld.calendar, Some(a.provider))
            });
        let running = self
            .owned_now()
            .and_then(|owned| owned.core.account(o.account_id));
        let facts = details::facts(
            o,
            if calendar.id.is_empty() {
                Access::Reader
            } else {
                calendar.access
            },
            offers,
            withheld,
            provider,
            running.as_deref().map(|sync| sync.services()),
        );
        EventDetailsData::of(
            EventSpotData::of(o),
            details::details(o, &calendar, &facts, desktop_zone()),
        )
    }

    /// The occurrence `spot` names: the one the page last read, or the
    /// event from the copy with the length it has.
    pub(super) fn occurrence_found(&self, spot: &EventSpotData) -> Option<Occurrence> {
        self.found
            .borrow()
            .iter()
            .find(|o| {
                o.account_id == spot.account
                    && o.event.calendar == spot.calendar
                    && o.event.id == spot.id
                    && o.start == spot.start
            })
            .cloned()
    }

    pub(super) async fn occurrence_of(&self, spot: &EventSpotData) -> Option<Occurrence> {
        if let Some(found) = self.occurrence_found(spot) {
            return Some(found);
        }
        let calendar = self.core_calendar()?;
        let key = (spot.account, spot.calendar.clone(), spot.id.clone());
        let event: Event = calendar
            .event(self.birthday_accounts(), key)
            .await
            .ok()
            .flatten()?;
        let length = event.end - event.start;
        Some(Occurrence {
            account_id: spot.account,
            start: spot.start,
            end: spot.start + length,
            event: Arc::new(event),
        })
    }
}

#[uniffi::export]
impl CalendarHandle {
    /// The rows of an event's popover, or none once the copy has lost it.
    pub async fn details(&self, spot: EventSpotData) -> Result<Option<EventDetailsData>, FfiError> {
        self.on_open(move |_, open: Rc<OpenCalendar>| {
            Box::pin(async move {
                let o = open.occurrence_of(&spot).await?;
                let o = open.held("details", Box::pin(async move { o })).await;
                // The calendar closed while the event was read: the details
                // come to a window that is gone.
                open.live().then(|| open.details_of(&o))
            })
        })
        .await
    }

    /// The conversation an event's invitation came in, once Rust finds it.
    pub async fn invitation_mail(
        &self,
        spot: EventSpotData,
    ) -> Result<Option<ThreadKey>, FfiError> {
        self.on_open(move |owned: Rc<Owned>, open: Rc<OpenCalendar>| {
            Box::pin(async move {
                let o = open.occurrence_of(&spot).await?;
                if o.event.uid.is_empty() {
                    return None;
                }
                let (account, uid) = (spot.account, o.event.uid.clone());
                let invitations = owned.core.invitations();
                let found = owned
                    .core
                    .call(async move { invitations.mail_thread(account, &uid).await })
                    .await
                    .ok()
                    .flatten();
                let found = open.held("mail", Box::pin(async move { found })).await?;
                if !open.live() {
                    return None;
                }
                Some(ThreadKey {
                    account,
                    thread_id: found,
                    message_id: None,
                })
            })
        })
        .await
    }

    /// The agenda rows of `spots`, for a "N more" card that lists what it
    /// hides.
    pub async fn rows(&self, spots: Vec<EventSpotData>) -> Result<Vec<AgendaRowData>, FfiError> {
        self.on_open(move |_, open: Rc<OpenCalendar>| {
            Box::pin(async move {
                spots
                    .iter()
                    .filter_map(|spot| open.occurrence_found(spot))
                    .map(|o| open.agenda_row(&o))
                    .collect()
            })
        })
        .await
    }
}
