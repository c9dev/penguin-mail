//! The booking and account cards in the page, and what their buttons do.
//!
//! The page draws the cards and each button is a `mailrs:card/...` link.
//! Swift hands the link back to [`ThreadHandle::card`], which looks the
//! booking up in the store by its id, so a link never carries the facts.
//! `client::cards::run` does the work and words it; this carries it to
//! the open conversation and tells what it left on screen.
//!
//! An act that went through stays done when the person has moved on: only
//! the answer, and the page it would change, are for the conversation
//! that asked.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use mailrs_client::cards::run;
use mailrs_client::invitation::{AddTo, answers};
use mailrs_client::render::cards::{Act, Card, action_of};
use mailrs_domain::Target;
use mailrs_sync::Permitted;

use super::invitation::AddTargetData;
use super::{OpenConversation, ThreadHandle, View};
use crate::FfiError;

/// One leg of a boarding pass: a square code, modules row by row.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PassLegData {
    pub name: String,
    /// Modules on a side.
    pub width: u32,
    pub modules: Vec<bool>,
    /// The name as a screen reader says it.
    pub label: String,
}

/// What a card's button asks Swift to do next.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum CardAnswer {
    /// Say `line`, with an Undo (`undo_card`) when `undo` names one.
    Said { line: String, undo: Option<u64> },
    /// Put `text` on the clipboard and say `line`.
    Copy { text: String, line: String },
    /// Open this address, or this file, with the desktop.
    Open { url: String },
    /// Show the boarding pass: the codes, with the quiet zone around each.
    Pass { legs: Vec<PassLegData>, quiet: u32 },
    /// Open attachment `id` of the conversation, as a click on the file does.
    Preview { id: String },
    /// The events can go on more than one calendar: ask which, then call
    /// `add_booking`.
    ChooseCalendar {
        booking: i64,
        targets: Vec<AddTargetData>,
    },
    /// The account withholds the calendar permission.
    NeedsPermission,
    /// The calendar shows the booking's event, with its popover open. The
    /// window comes forward on it and reads the switch again.
    Shown,
    /// An action ran on the conversation, as a command does: say its words,
    /// offer its Undo (`PenguinMail::undo`) and step past the conversation
    /// when the mail left.
    Acted { outcome: crate::ActOutcome },
    /// Nothing more to do.
    Nothing,
}

/// A report that can be taken back: the card as it was, and where.
pub(super) struct Reported {
    account: i64,
    message: String,
    id: i64,
    hid: bool,
    card: Card,
    target: Target,
}

impl View {
    /// Puts the cards the thread's message carries on the page.
    pub(crate) fn bookings_known(&self, message_id: String, cards: Vec<Card>) {
        if self
            .change(|open| open.take_cards(message_id, cards))
            .is_some()
        {
            self.render();
        }
    }

    /// Redraws booking `id`'s card for its events now filed from version
    /// `synced`, or gone with `None`.
    pub(crate) fn card_synced(&self, id: i64, synced: Option<i64>) {
        if self.change(|open| open.card_synced(id, synced)) == Some(true) {
            self.render();
        }
    }

    pub(crate) fn hide_card(&self, id: i64) {
        if self.change(|open| open.hide_card(id)) == Some(true) {
            self.render();
        }
    }

    pub(crate) fn take_card(&self, id: i64) -> Option<(String, Card)> {
        let taken = self.change(|open| open.take_card(id)).flatten();
        if taken.is_some() {
            self.render();
        }
        taken
    }

    /// Puts a reported card back, only while the thread it came from is on
    /// screen.
    pub(crate) fn restore_card(&self, target: &Target, message_id: String, card: Card) {
        if !self.is_showing(target) {
            return;
        }
        if self
            .change(|open| open.restore_card(message_id, card))
            .is_some()
        {
            self.render();
        }
    }
}

#[uniffi::export]
impl ThreadHandle {
    /// What a card's button does: the `mailrs:card/...` link the page sent.
    /// Fails with words for a toast.
    pub async fn card(&self, link: String) -> Result<CardAnswer, FfiError> {
        self.on_conversation(move |open| Box::pin(async move { open.card(&link).await }))
            .await
    }

    /// Adds booking `booking`'s events to the calendar of `account` named
    /// `calendar`, one of the choices `card` offered. Says where they went.
    pub async fn add_booking(
        &self,
        booking: i64,
        account: i64,
        calendar: String,
    ) -> Result<CardAnswer, FfiError> {
        self.on_conversation(move |open| {
            Box::pin(async move { open.add_booking(booking, account, calendar).await })
        })
        .await
    }

    /// Takes back a report, as its toast offered.
    pub async fn undo_card(&self, token: u64) -> Result<(), FfiError> {
        self.on_conversation(move |open| Box::pin(async move { open.undo_card(token).await }))
            .await
    }
}

impl OpenConversation {
    async fn card(&self, link: &str) -> Result<CardAnswer, FfiError> {
        let Some(act) = action_of(link) else {
            return Ok(CardAnswer::Nothing);
        };
        let Some((target, account_id)) = self
            .view
            .find(|open| Some((open.target(), open.account_id)))
        else {
            return Ok(CardAnswer::Nothing);
        };
        let core = &self.ports.core;
        let answer = match act {
            Act::Copy(text) => CardAnswer::Copy {
                text,
                line: run::copied_line(),
            },
            Act::Hide(id) => {
                self.view.hide_card(id);
                run::hide(core, account_id, id).await;
                CardAnswer::Nothing
            }
            Act::Report(id) => self.report(target.clone(), account_id, id).await,
            Act::Pass(id) => match run::booking(core, account_id, id).await {
                None => CardAnswer::Nothing,
                Some(booking) => match run::pass(&booking) {
                    legs if legs.is_empty() => CardAnswer::Said {
                        line: run::pass_missing_line(),
                        undo: None,
                    },
                    legs => CardAnswer::Pass {
                        quiet: run::QUIET_ZONE,
                        legs: legs
                            .into_iter()
                            .map(|leg| PassLegData {
                                label: run::pass_label(&leg.name),
                                name: leg.name,
                                width: leg.width,
                                modules: leg.modules,
                            })
                            .collect(),
                    },
                },
            },
            Act::Directions(id) => match run::booking(core, account_id, id).await {
                // macOS has no `geo:` handler, so the maps page it is.
                Some(booking) => run::directions(&booking)
                    .map(|where_to| CardAnswer::Open { url: where_to.map })
                    .unwrap_or(CardAnswer::Nothing),
                None => CardAnswer::Nothing,
            },
            Act::File(message, index) => CardAnswer::Preview {
                id: format!("{message}/{index}"),
            },
            Act::Calendar(id) => self.calendar(account_id, id).await?,
            Act::Show(id) => self.show_booking(&target, account_id, id).await,
            Act::Remove(id) => self.remove_booking(&target, account_id, id).await,
            Act::Remind(id) => self.remind_booking(&target, account_id, id).await,
        };
        self.ports.acted("card").await;
        // The act is done whoever is looking at what; the answer is only
        // for the conversation that asked.
        match self.view.is_showing(&target) {
            true => Ok(answer),
            false => Ok(CardAnswer::Nothing),
        }
    }

    /// Opens the first filed event of the booking in the calendar. An event
    /// the person deleted there takes the link with it, and the card offers
    /// Add to Calendar again.
    async fn show_booking(&self, target: &Target, account_id: i64, id: i64) -> CardAnswer {
        let core = &self.ports.core;
        let filed = run::filed_events(core, account_id, id).await;
        let spots = run::spots_of(core, account_id, &filed).await;
        let turned_off = run::turned_off_line(core, account_id).await;
        // The conversation may have left while the copy was read.
        if !self.view.is_showing(target) {
            return CardAnswer::Nothing;
        }
        let Some(first) = spots.first() else {
            run::unfile(core, account_id, id).await;
            self.view.card_synced(id, None);
            return CardAnswer::Nothing;
        };
        if let Some(line) = turned_off {
            return CardAnswer::Said { line, undo: None };
        }
        let spot = crate::calendar::EventSpotData {
            account: first.account_id,
            calendar: first.calendar.clone(),
            id: first.id.clone(),
            start: first.start,
        };
        match self.ports.show_event(&spot).await {
            true => CardAnswer::Shown,
            false => CardAnswer::Nothing,
        }
    }

    /// Takes the filed events of a cancelled booking off the calendar under
    /// one Undo, and forgets the link. Undo brings every event back and
    /// files the link again.
    async fn remove_booking(&self, target: &Target, account_id: i64, id: i64) -> CardAnswer {
        let core = &self.ports.core;
        let (Some(owned), Some(booking)) =
            (self.ports.owner(), run::booking(core, account_id, id).await)
        else {
            return CardAnswer::Nothing;
        };
        let filed = run::filed_events(core, account_id, id).await;
        let spots = run::spots_of(core, account_id, &filed).await;
        if !spots.is_empty()
            && let Some(line) = run::turned_off_line(core, account_id).await
        {
            return CardAnswer::Said { line, undo: None };
        }
        let ids: Vec<String> = spots.into_iter().map(|spot| spot.id).collect();
        let at = booking.version_at;
        let (core, view, target_back) = (Rc::clone(core), Rc::clone(&self.view), target.clone());
        let work = Rc::clone(&owned);
        let again = move || {
            work.tasks.spawner().spawn(Box::pin(async move {
                let filed_again = run::refile(&core, account_id, id, at, filed).await;
                // The card changes only where the conversation still is.
                if filed_again && view.is_showing(&target_back) {
                    view.card_synced(id, Some(at));
                }
            }));
        };
        match crate::calendar::delete_events(&owned, account_id, &ids, again).await {
            crate::calendar::Deleted::Offered(_) | crate::calendar::Deleted::Nothing => {
                run::unfile(&self.ports.core, account_id, id).await;
                if self.view.is_showing(target) {
                    self.view.card_synced(id, None);
                }
            }
            crate::calendar::Deleted::Declined => {}
        }
        CardAnswer::Nothing
    }

    /// Brings the conversation back to the inbox shortly before the booking
    /// is due: the press Remind Me makes, at the time the booking names.
    async fn remind_booking(&self, target: &Target, account_id: i64, id: i64) -> CardAnswer {
        let core = &self.ports.core;
        let Some(booking) = run::booking(core, account_id, id).await else {
            return CardAnswer::Nothing;
        };
        let Some(at) =
            mailrs_domain::booking::calendar::remind_at(&booking, mailrs_sync::now_millis())
        else {
            return CardAnswer::Nothing;
        };
        let Some(owned) = self.ports.owner() else {
            return CardAnswer::Nothing;
        };
        let key = crate::ThreadKey {
            account: account_id,
            thread_id: target.thread_id.clone(),
            message_id: None,
        };
        let listener = Arc::clone(&owned.listener);
        let outcome = crate::actions::act(
            owned,
            listener,
            crate::MailCommand::Remind { at },
            vec![key],
            crate::MailboxKey::Unified {
                standard: crate::StandardBox::Inbox,
            },
        )
        .await;
        match outcome {
            Ok(outcome) => CardAnswer::Acted { outcome },
            Err(err) => CardAnswer::Said {
                line: err.to_string(),
                undo: None,
            },
        }
    }

    /// The card says the assistant got it wrong: it goes off the page, the
    /// store keeps the assistant from reading the mail again, and the
    /// answer offers Undo. Nothing is sent anywhere.
    async fn report(&self, target: Target, account_id: i64, id: i64) -> CardAnswer {
        let Some((message, card)) = self.view.take_card(id) else {
            return CardAnswer::Nothing;
        };
        let Some(hid) = run::report(&self.ports.core, account_id, &message, id).await else {
            self.view.restore_card(&target, message, card);
            return CardAnswer::Said {
                line: run::report_failed_line(),
                undo: None,
            };
        };
        let token = self.next_report();
        self.reported.borrow_mut().insert(
            token,
            Reported {
                account: account_id,
                message,
                id,
                hid,
                card,
                target,
            },
        );
        CardAnswer::Said {
            line: run::reported_line(),
            undo: Some(token),
        }
    }

    async fn undo_card(&self, token: u64) -> Result<(), FfiError> {
        let Some(report) = self.reported.borrow_mut().remove(&token) else {
            return Ok(());
        };
        if run::unreport(
            &self.ports.core,
            report.account,
            &report.message,
            report.id,
            report.hid,
        )
        .await
        {
            self.view
                .restore_card(&report.target, report.message, report.card);
        }
        Ok(())
    }

    /// Hands the booking's events to a calendar: where they went before,
    /// the only one there is, or the person's choice among several.
    async fn calendar(&self, account_id: i64, id: i64) -> Result<CardAnswer, FfiError> {
        let core = &self.ports.core;
        let Some(booking) = run::booking(core, account_id, id).await else {
            return Ok(CardAnswer::Nothing);
        };
        let now = mailrs_sync::now_millis();
        let Some(text) = mailrs_domain::booking::calendar::ics(&booking, now) else {
            return Ok(CardAnswer::Nothing);
        };
        let events = mailrs_client::invitation::events_of(&text).unwrap_or_default();
        let filed = run::filed_events(core, account_id, id).await;
        if !filed.is_empty()
            && let Some(line) = run::turned_off_line(core, account_id).await
        {
            return Ok(CardAnswer::Said { line, undo: None });
        }
        let (target, update) = match filed.first() {
            Some(first) => (
                AddTo {
                    account_id,
                    calendar: first.calendar.clone(),
                    label: String::new(),
                    primary: false,
                },
                true,
            ),
            None => match run::targets(core, account_id).await {
                Permitted::NeedsPermission => return Ok(CardAnswer::NeedsPermission),
                Permitted::Done(targets) => match targets.len() {
                    0 => return self.hand_to_desktop(&text),
                    1 => (targets.into_iter().next().expect("one target"), false),
                    _ => {
                        return Ok(CardAnswer::ChooseCalendar {
                            booking: id,
                            targets: targets.into_iter().map(AddTargetData::from).collect(),
                        });
                    }
                },
            },
        };
        self.file_booking(id, &booking, events, target, update)
            .await
    }

    async fn add_booking(
        &self,
        id: i64,
        account: i64,
        calendar: String,
    ) -> Result<CardAnswer, FfiError> {
        let core = &self.ports.core;
        let Some((target, _)) = self.view.find(|open| Some((open.target(), ()))) else {
            return Ok(CardAnswer::Nothing);
        };
        let Some(booking) = run::booking(core, account, id).await else {
            return Ok(CardAnswer::Nothing);
        };
        let now = mailrs_sync::now_millis();
        let Some(text) = mailrs_domain::booking::calendar::ics(&booking, now) else {
            return Ok(CardAnswer::Nothing);
        };
        let events = mailrs_client::invitation::events_of(&text).unwrap_or_default();
        // Only a calendar the account really offers.
        let offered = match run::targets(core, account).await {
            Permitted::Done(targets) => targets,
            Permitted::NeedsPermission => return Ok(CardAnswer::NeedsPermission),
        };
        let Some(chosen) = offered
            .into_iter()
            .find(|t| t.account_id == account && t.calendar == calendar)
        else {
            return Err(FfiError::failed("the account offers no such calendar"));
        };
        let answer = self
            .file_booking(id, &booking, events, chosen, false)
            .await?;
        self.ports.acted("card").await;
        match self.view.is_showing(&target) {
            true => Ok(answer),
            false => Ok(CardAnswer::Nothing),
        }
    }

    async fn file_booking(
        &self,
        id: i64,
        booking: &mailrs_domain::booking::Booking,
        events: Vec<mailrs_domain::invitation::Invitation>,
        target: AddTo,
        update: bool,
    ) -> Result<CardAnswer, FfiError> {
        match run::file(&self.ports.core, id, booking, events, target, update).await {
            Ok(run::Filing::Nothing(line)) => Ok(CardAnswer::Said { line, undo: None }),
            Ok(run::Filing::Done { line, at }) => {
                if at.is_some() {
                    self.view.card_synced(id, at);
                }
                Ok(CardAnswer::Said { line, undo: None })
            }
            Ok(run::Filing::NeedsPermission) => Ok(CardAnswer::NeedsPermission),
            Err(reason) => Err(FfiError::Failed {
                reason: answers::add_failed_line(&reason),
            }),
        }
    }

    /// An account with no calendar to add to gets the events as an `.ics`
    /// file for the desktop, which is all an IMAP account can offer.
    fn hand_to_desktop(&self, text: &str) -> Result<CardAnswer, FfiError> {
        let dir = answers::file_folder(self.ports.core.demo_folder());
        let path = dir.join("booking.ics");
        std::fs::create_dir_all(&dir)
            .and_then(|()| std::fs::write(&path, text))
            .map_err(FfiError::failed)?;
        Ok(CardAnswer::Open {
            url: path.to_string_lossy().into_owned(),
        })
    }

    fn next_report(&self) -> u64 {
        let token = self.report_tokens.get() + 1;
        self.report_tokens.set(token);
        token
    }
}

impl From<AddTo> for AddTargetData {
    fn from(target: AddTo) -> Self {
        AddTargetData {
            account: target.account_id,
            calendar: target.calendar,
            label: target.label,
            primary: target.primary,
        }
    }
}

/// Which reports are waiting for an Undo.
pub(super) type Reports = HashMap<u64, Reported>;
