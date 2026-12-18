//! The invitation card above a message: what it says, as Swift draws it.
//!
//! `client::invitation::card` words every line and keeps what the calendar
//! told it since: whom else the person has on, the hours around the event,
//! where the event sits, how the series runs. This holds one [`Held`] per
//! conversation and tells Swift when the card changed. A reply that comes
//! back for an invitation no longer on screen is dropped by `Held`, which
//! asks the invitation's id of every setter.

use chrono::Local;
use mailrs_client::invitation::card::{CalendarButton, Held, InvitationCard};
use mailrs_client::invitation::strip::{Strip, Verdict};
use mailrs_client::invitation::{AddTo, Proposal, Showing};
use mailrs_domain::invitation::Answer;
use mailrs_sync::Spot;

use super::View;

/// Which answer a button sends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum InvitationAnswerKind {
    Yes,
    Maybe,
    No,
}

impl From<Answer> for InvitationAnswerKind {
    fn from(answer: Answer) -> Self {
        match answer {
            Answer::Yes => InvitationAnswerKind::Yes,
            Answer::Maybe => InvitationAnswerKind::Maybe,
            Answer::No => InvitationAnswerKind::No,
        }
    }
}

/// One answer button.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct InvitationAnswerData {
    pub kind: InvitationAnswerKind,
    pub pressed: bool,
    /// Whether it draws with the accent colour.
    pub filled: bool,
}

/// How the line about the message's news is coloured.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum NewsTone {
    Changed,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct NewsData {
    pub line: String,
    pub tone: NewsTone,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct GuestRowData {
    pub name: String,
    pub said: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct GuestsData {
    pub label: String,
    pub summary: String,
    pub rows: Vec<GuestRowData>,
}

/// A time to propose to the organizer.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ProposalData {
    pub label: String,
    /// Milliseconds since the epoch, or none for Pick a Time, which the
    /// person picks from a calendar.
    pub at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct JoinData {
    pub label: String,
    pub link: String,
}

/// A calendar a file's events can go on.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AddTargetData {
    pub account: i64,
    pub calendar: String,
    pub label: String,
    pub primary: bool,
}

/// One event on the day strip, as fractions of the strip's width.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct StripBlockData {
    pub title: String,
    pub from: f64,
    pub to: f64,
    pub lane: u32,
    /// `#rrggbb`, or empty for the accent.
    pub colour: String,
    /// The invitation's own event, drawn dashed until answered.
    pub this: bool,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct StripHourData {
    pub at: f64,
    pub label: String,
}

/// The hours around the event.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct DayStripData {
    pub heading: String,
    pub hours: Vec<StripHourData>,
    pub blocks: Vec<StripBlockData>,
    pub lanes: u32,
    /// "Nothing else at that hour", or what clashes.
    pub verdict: String,
    pub clashes: bool,
}

impl From<&Strip> for DayStripData {
    fn from(strip: &Strip) -> Self {
        DayStripData {
            heading: strip.heading.clone(),
            hours: strip
                .hours
                .iter()
                .map(|(at, label)| StripHourData {
                    at: *at,
                    label: label.clone(),
                })
                .collect(),
            blocks: strip
                .blocks
                .iter()
                .map(|block| StripBlockData {
                    title: block.title.clone(),
                    from: block.from,
                    to: block.to,
                    lane: block.lane as u32,
                    colour: block.colour.clone(),
                    this: block.this,
                })
                .collect(),
            lanes: strip.lanes as u32,
            verdict: strip.verdict.words(),
            clashes: matches!(strip.verdict, Verdict::Clashes(_)),
        }
    }
}

/// Which calendar button the card offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum CalendarButtonKind {
    /// The event is on a calendar the app shows.
    Show,
    /// Add to Calendar.
    Add,
}

/// The invitation card, as every line of it reads.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct InvitationCardData {
    pub uid: String,
    pub message_id: String,
    pub title: String,
    pub when: Option<String>,
    pub events: Vec<String>,
    pub news: Option<NewsData>,
    pub meta: Option<String>,
    pub guests: Option<GuestsData>,
    pub clash: Option<String>,
    pub strip: Option<DayStripData>,
    pub answerable: bool,
    pub answers: Vec<InvitationAnswerData>,
    /// Whether the card asks if an answer covers this occurrence or the
    /// whole series.
    pub reach: bool,
    pub proposals: Vec<ProposalData>,
    pub calendar: CalendarButtonKind,
    pub join: Option<JoinData>,
    pub targets: Vec<AddTargetData>,
    pub went: Option<String>,
    /// Whether Grant Access is on offer.
    pub access: bool,
}

impl From<InvitationCard> for InvitationCardData {
    fn from(card: InvitationCard) -> Self {
        InvitationCardData {
            uid: card.uid,
            message_id: card.message_id,
            title: card.title,
            when: card.when,
            events: card.events,
            news: card.news.map(|(line, tone)| NewsData {
                line,
                tone: match tone {
                    "cancelled" => NewsTone::Cancelled,
                    _ => NewsTone::Changed,
                },
            }),
            meta: card.meta,
            guests: card.guests.map(|guests| GuestsData {
                label: guests.label,
                summary: guests.summary,
                rows: guests
                    .rows
                    .into_iter()
                    .map(|row| GuestRowData {
                        name: row.name,
                        said: row.said,
                    })
                    .collect(),
            }),
            clash: card.clash,
            strip: card.strip.as_ref().map(DayStripData::from),
            answerable: card.answerable,
            answers: card
                .answers
                .into_iter()
                .map(|button| InvitationAnswerData {
                    kind: button.answer.into(),
                    pressed: button.pressed,
                    filled: button.filled,
                })
                .collect(),
            reach: card.reach,
            proposals: card
                .proposals
                .into_iter()
                .map(|(label, proposal)| ProposalData {
                    label,
                    at: match proposal {
                        Proposal::At(at) => Some(at),
                        Proposal::Pick => None,
                    },
                })
                .collect(),
            calendar: match card.calendar {
                CalendarButton::Show => CalendarButtonKind::Show,
                CalendarButton::Add => CalendarButtonKind::Add,
            },
            join: card.join.map(|(label, link)| JoinData { label, link }),
            targets: card
                .targets
                .into_iter()
                .map(
                    |AddTo {
                         account_id,
                         calendar,
                         label,
                         primary,
                     }| AddTargetData {
                        account: account_id,
                        calendar,
                        label,
                        primary,
                    },
                )
                .collect(),
            went: card.went,
            access: card.access,
        }
    }
}

impl View {
    /// Puts up the card for `showing`, or takes it down.
    pub(crate) fn show_invitation(&self, showing: Option<Showing>) {
        let message_id = showing.as_ref().map(|showing| showing.message_id.clone());
        self.invitation.replace(showing.map(Held::new));
        self.take_invitation_place(message_id);
        self.draw_invitation();
    }

    /// The invitation on the card, when its place on the calendar is not
    /// known yet.
    pub(crate) fn invitation_off_calendar(&self) -> Option<mailrs_domain::invitation::Invitation> {
        self.invitation
            .borrow()
            .as_ref()
            .map(Held::showing)
            .filter(|showing| showing.on_calendar.is_none())
            .map(|showing| showing.invitation.clone())
    }

    /// Changes what the card holds, and draws it again when the change took.
    pub(crate) fn change_invitation(&self, change: impl FnOnce(&mut Held) -> bool) {
        let took = self.invitation.borrow_mut().as_mut().is_some_and(change);
        if took {
            self.draw_invitation();
        }
    }

    pub(crate) fn offer_calendar_access(&self) {
        self.change_invitation(|held| {
            held.offer_access();
            true
        });
    }

    pub(crate) fn invitation_spot(&self, uid: &str, spot: Spot) {
        self.change_invitation(|held| held.set_on_calendar(uid, spot));
    }

    /// Tells Swift what the card says, when that changed since it last did.
    pub(super) fn draw_invitation(&self) {
        let card = self
            .invitation
            .borrow()
            .as_ref()
            .map(|held| InvitationCardData::from(held.card(Local::now())));
        if self.invited.borrow().as_ref() != Some(&card) {
            self.invited.replace(Some(card.clone()));
            self.sink.invitation(card);
        }
    }
}
