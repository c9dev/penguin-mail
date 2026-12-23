//! The invitation card above a message: what it says, as Swift draws it.
//!
//! `client::invitation::card` words every line and keeps what the calendar
//! told it since: whom else the person has on, the hours around the event,
//! where the event sits, how the series runs. This holds one [`Held`] per
//! conversation and tells Swift when the card changed. A reply that comes
//! back for an invitation no longer on screen is dropped by `Held`, which
//! asks the invitation's id of every setter.

use chrono::Local;
use mailrs_client::invitation::answers::{self, Imported};
use mailrs_client::invitation::card::{CalendarButton, Held, InvitationCard};
use mailrs_client::invitation::strip::{Strip, Verdict};
use mailrs_client::invitation::{AddTo, Proposal, Showing};
use mailrs_domain::invitation::{Answer, Scope};
use mailrs_sync::Spot;

use super::{OpenConversation, ThreadHandle, View};
use crate::FfiError;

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
    /// The two as one sentence, in Rust's words: "Ann Lee: Yes".
    pub line: String,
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
                        line: row.line,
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

    /// The event the card showed left the calendar: the card offers Add
    /// again.
    pub(crate) fn invitation_left_calendar(&self, uid: &str) {
        self.change_invitation(|held| held.set_off_calendar(uid));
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

/// What an answer to the invitation said and where the app goes from here.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct InvitationAnswerOutcome {
    /// The toast, empty when the conversation left before the answer
    /// came back: the answer went all the same, and says nothing.
    pub toast: String,
    /// Whether the account withholds the calendar permission, which an
    /// offer asks for.
    pub needs_permission: bool,
    /// The provider has the calendar switched off: its name and the page
    /// that turns it on.
    pub api_off: Option<ApiOffData>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ApiOffData {
    pub service: String,
    pub enable_url: String,
}

pub(crate) fn answer_of(kind: InvitationAnswerKind) -> Answer {
    match kind {
        InvitationAnswerKind::Yes => Answer::Yes,
        InvitationAnswerKind::Maybe => Answer::Maybe,
        InvitationAnswerKind::No => Answer::No,
    }
}

#[uniffi::export]
impl ThreadHandle {
    /// The question to put to the person before `answer_invitation` with the
    /// same answer, such as how many meetings a No to the whole series
    /// declines. None when nothing has to be asked.
    pub async fn decline_question(
        &self,
        kind: InvitationAnswerKind,
        series: bool,
    ) -> Result<Option<String>, FfiError> {
        let scope = match series {
            true => Scope::Series,
            false => Scope::Occurrence,
        };
        self.on_conversation(move |open| {
            Box::pin(async move { Ok(open.decline_question(answer_of(kind), scope).await) })
        })
        .await
    }

    /// Sends the answer to the organizer, for the one occurrence or the
    /// whole series, with the note written under the buttons. Fails with
    /// words for a toast.
    pub async fn answer_invitation(
        &self,
        kind: InvitationAnswerKind,
        series: bool,
        note: Option<String>,
    ) -> Result<InvitationAnswerOutcome, FfiError> {
        let scope = match series {
            true => Scope::Series,
            false => Scope::Occurrence,
        };
        self.on_conversation(move |open| {
            Box::pin(async move { open.answer_invitation(answer_of(kind), scope, note).await })
        })
        .await
    }

    /// Asks the organizer for another time, `at` milliseconds since the
    /// epoch: one of the card's proposals, or the one the person picked.
    /// The proposal is a question and leaves the answer buttons as they
    /// were. Says what went in words for a toast.
    pub async fn propose_invitation(&self, at: i64, series: bool) -> Result<String, FfiError> {
        let scope = match series {
            true => Scope::Series,
            false => Scope::Occurrence,
        };
        self.on_conversation(move |open| {
            Box::pin(async move { open.propose_invitation(at, scope).await })
        })
        .await
    }

    /// Adds the events of the file the card holds to `calendar` of
    /// `account`. `picked` names the events, by their place on the card,
    /// and none means every one. Says where they went, or fails with
    /// words for a toast.
    pub async fn add_invitation(
        &self,
        account: i64,
        calendar: String,
        picked: Vec<u32>,
    ) -> Result<String, FfiError> {
        self.on_conversation(move |open| {
            Box::pin(async move { open.add_invitation(account, calendar, picked).await })
        })
        .await
    }

    /// Shows the calendar on the event the card holds, with its popover
    /// open. False when the event has left the calendar, which the card
    /// then says by offering Add to Calendar again, and when the
    /// conversation left before the answer.
    pub async fn show_in_calendar(&self) -> Result<bool, FfiError> {
        self.on_conversation(move |open| Box::pin(async move { open.show_in_calendar().await }))
            .await
    }

    /// What Grant Access asks for the account of this conversation: none
    /// when the account has no calendar to read or has allowed it.
    pub async fn calendar_access(&self) -> Result<Option<crate::PermissionAskData>, FfiError> {
        self.on_conversation(move |open| Box::pin(async move { open.calendar_access().await }))
            .await
    }

    /// Writes the invitation to a `.ics` file and answers its path, for a
    /// frontend to hand to the desktop's calendar when no calendar account
    /// takes the event.
    pub async fn invitation_file(&self) -> Result<Option<String>, FfiError> {
        self.on_conversation(move |open| Box::pin(async move { open.invitation_file() }))
            .await
    }
}

impl ThreadHandle {
    /// Runs `call` on the conversation this handle names, on the owner.
    pub(super) async fn on_conversation<T: Send + 'static>(
        &self,
        call: impl FnOnce(
            std::rc::Rc<OpenConversation>,
        ) -> futures::future::LocalBoxFuture<'static, Result<T, FfiError>>
        + Send
        + 'static,
    ) -> Result<T, FfiError> {
        let mail = self.mail.upgrade().ok_or(FfiError::Closed)?;
        let key = self.key;
        mail.run(move |owned| {
            let open = owned.threads.borrow().get(&key).cloned();
            Box::pin(async move {
                match open {
                    Some(open) => call(open).await,
                    None => Err(FfiError::Closed),
                }
            })
        })
        .await?
    }
}

impl OpenConversation {
    /// Looks for the card's event on the calendar again, after the copy
    /// read the provider.
    pub(crate) fn calendar_read(&self) {
        let run = self.run();
        self.ports
            .spawn(Box::pin(async move { run.calendar_read().await }));
    }

    async fn decline_question(&self, answer: Answer, scope: Scope) -> Option<String> {
        let account_id = self.view.find(|open| Some(open.account_id))?;
        let invitation = self
            .view
            .invitation
            .borrow()
            .as_ref()
            .map(|held| held.showing().invitation.clone())?;
        answers::decline_question(&self.ports.core, account_id, &invitation, answer, scope).await
    }

    async fn answer_invitation(
        &self,
        answer: Answer,
        scope: Scope,
        note: Option<String>,
    ) -> Result<InvitationAnswerOutcome, FfiError> {
        let found = self
            .view
            .find(|open| Some((open.target(), open.account_id)));
        let held = self
            .view
            .invitation
            .borrow()
            .as_ref()
            .map(|held| held.showing().clone());
        let (Some((target, account_id)), Some(showing)) = (found, held) else {
            return Err(FfiError::failed("there is no invitation on screen"));
        };
        let uid = showing.invitation.uid.clone();
        let said = answers::answer(&self.ports.core, account_id, &showing, answer, scope, note)
            .await
            .map_err(|reason| FfiError::Failed {
                reason: answers::answer_failed_line(&reason),
            })?;
        self.ports.acted("invitation").await;
        self.ports.calendar_changed();
        // The answer went, whoever is looking at what. Only the card and
        // the words are for the conversation that asked.
        let here = self.view.is_showing(&target);
        if here {
            self.view.change_invitation(|held| {
                let shown = held.set_answer(&uid, said.stands);
                held.set_went(&uid, said.went.clone()) || shown
            });
        }
        Ok(InvitationAnswerOutcome {
            toast: if here { said.toast } else { String::new() },
            needs_permission: said.needs_permission,
            api_off: said.api_off.map(|(service, enable_url)| ApiOffData {
                service,
                enable_url,
            }),
        })
    }

    async fn propose_invitation(&self, at: i64, scope: Scope) -> Result<String, FfiError> {
        let found = self
            .view
            .find(|open| Some((open.target(), open.account_id)));
        let held = self
            .view
            .invitation
            .borrow()
            .as_ref()
            .map(|held| held.showing().clone());
        let (Some((target, account_id)), Some(showing)) = (found, held) else {
            return Err(FfiError::failed("there is no invitation on screen"));
        };
        let (Some(me), uid) = (showing.answering_as(), showing.invitation.uid.clone()) else {
            return Err(FfiError::failed(
                "this invitation names nobody to answer as",
            ));
        };
        let said = answers::propose(
            &self.ports.core,
            account_id,
            showing.invitation,
            me,
            scope,
            at,
        )
        .await
        .map_err(|reason| FfiError::Failed {
            reason: answers::proposal_failed_line(&reason),
        })?;
        self.ports.acted("invitation").await;
        self.ports.calendar_changed();
        if !self.view.is_showing(&target) {
            return Ok(String::new());
        }
        self.view
            .change_invitation(|held| held.set_went(&uid, said.went.clone()));
        Ok(said.toast)
    }

    async fn add_invitation(
        &self,
        account: i64,
        calendar: String,
        picked: Vec<u32>,
    ) -> Result<String, FfiError> {
        let found = self.view.find(|open| Some(open.target()));
        let held = self.view.invitation.borrow().as_ref().map(|held| {
            let showing = held.showing();
            let target = held
                .targets()
                .iter()
                .find(|t| t.account_id == account && t.calendar == calendar)
                .cloned();
            let all: Vec<_> = std::iter::once(&showing.invitation)
                .chain(&showing.also)
                .cloned()
                .collect();
            (showing.invitation.uid.clone(), target, all)
        });
        let (Some(target_screen), Some((uid, Some(target), all))) = (found, held) else {
            return Err(FfiError::failed("the card offers no such calendar"));
        };
        let events: Vec<_> = match picked.is_empty() {
            true => all,
            false => all
                .into_iter()
                .enumerate()
                .filter(|(index, _)| picked.contains(&(*index as u32)))
                .map(|(_, event)| event)
                .collect(),
        };
        let done = answers::import(&self.ports.core, target, events)
            .await
            .map_err(|reason| FfiError::Failed {
                reason: answers::add_failed_line(&reason),
            })?;
        self.ports.acted("invitation").await;
        self.ports.calendar_changed();
        if !self.view.is_showing(&target_screen) {
            return Ok(String::new());
        }
        match done {
            Imported::Nothing(line) => Ok(line),
            Imported::NeedsPermission => Ok(String::new()),
            Imported::Added {
                calendar,
                spots,
                toast,
            } => {
                self.view
                    .change_invitation(|held| held.set_added(&uid, &calendar, &spots));
                Ok(toast.unwrap_or_default())
            }
        }
    }

    async fn show_in_calendar(&self) -> Result<bool, FfiError> {
        let found = self
            .view
            .find(|open| Some((open.target(), open.account_id)));
        let held = self.view.invitation.borrow().as_ref().map(|held| {
            let showing = held.showing();
            (showing.invitation.uid.clone(), showing.on_calendar.clone())
        });
        let (Some((target, account_id)), Some((uid, Some(spot)))) = (found, held) else {
            return Ok(false);
        };
        let id = spot.id.clone();
        let held = self
            .ports
            .core
            .read(move |c| mailrs_store::calendar::find_event(c, account_id, &id))
            .await;
        // A test holds the answer here to close the conversation under it.
        self.ports.acted("show_in_calendar").await;
        // The conversation may have left while the copy was read.
        if !self.view.is_showing(&target) {
            return Ok(false);
        }
        if !matches!(held, Ok(Some(_))) {
            self.view.invitation_left_calendar(&uid);
            return Ok(false);
        }
        let spot = crate::calendar::EventSpotData {
            account: spot.account_id,
            calendar: spot.calendar,
            id: spot.id,
            start: spot.start,
        };
        Ok(self.ports.show_event(&spot).await)
    }

    async fn calendar_access(&self) -> Result<Option<crate::PermissionAskData>, FfiError> {
        let Some(account_id) = self.view.find(|open| Some(open.account_id)) else {
            return Ok(None);
        };
        Ok(self.ports.calendar_access(account_id).await)
    }

    fn invitation_file(&self) -> Result<Option<String>, FfiError> {
        let found = self
            .view
            .find(|open| open.invitation().map(|(_, ics)| ics.to_string()));
        let Some(ics) = found else {
            return Ok(None);
        };
        let name = self
            .view
            .invitation
            .borrow()
            .as_ref()
            .map(|held| answers::file_name(&held.showing().invitation.summary))
            .unwrap_or_else(|| "invitation.ics".to_string());
        let dir = answers::file_folder(self.ports.core.demo_folder());
        let path = dir.join(name);
        std::fs::create_dir_all(&dir)
            .and_then(|()| std::fs::write(&path, ics))
            .map_err(FfiError::failed)?;
        Ok(Some(path.to_string_lossy().into_owned()))
    }
}
