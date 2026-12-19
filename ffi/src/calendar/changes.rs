//! Changing events from the calendar: the question a change asks, the Undo
//! offer a held change waits under, and the answer to an invitation. The
//! owner holds them, so every calendar and every card shares one offer at
//! a time; [`mailrs_client::calendar::changes`] holds the rules.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::channel::oneshot;
use mailrs_client::calendar::changes::{self as rules, Act, Offers};
use mailrs_client::calendar::core_calendar::CoreCalendar;
use mailrs_client::calendar::scope::{self, Look};
use mailrs_client::calendar_words;
use mailrs_domain::AccountId;
use mailrs_domain::calendar::Event;
use mailrs_domain::translate::{gettext, with_reason};
use mailrs_sync::Permitted;
use mailrs_sync::calendar_copy::Held;
use mailrs_sync::calendar_copy::event_change::{Ask, Changed, EventChange, Question, Undo};

use super::page::{CalendarHandle, Closable, OpenCalendar};
use super::records::EventSpotData;
use crate::compose::LaterChoice;
use crate::owner::Owned;
use crate::thread::{InvitationAnswerKind, PermissionAskData};
use crate::{FfiError, PenguinMail};

/// How one of a question's buttons looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum EventResponseLook {
    Plain,
    Suggested,
    Destructive,
}

/// One of a question's buttons.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EventResponseData {
    pub id: String,
    pub title: String,
    pub look: EventResponseLook,
}

/// One occurrence choice of a question about a repeating event.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EventScopeData {
    pub index: u32,
    pub title: String,
}

/// The question a change asks before it is written.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EventQuestionData {
    pub token: u64,
    pub heading: String,
    pub body: String,
    pub responses: Vec<EventResponseData>,
    pub default_response: String,
    /// What Escape and closing the alert answer.
    pub close_response: String,
    /// The occurrences to pick from, none when the buttons say it all.
    pub scopes: Vec<EventScopeData>,
    /// The words of the check that sends the guests an update.
    pub send_check: Option<String>,
}

/// The Undo offer for a change, up for `seconds`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CalendarUndoData {
    pub token: u64,
    pub line: String,
    pub seconds: u32,
}

/// How a change of an event came out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum EventChangeOutcome {
    Done,
    Canceled,
    NeedsPermission,
    Failed,
    /// The calendar closed first. The change stands.
    Closed,
}

impl Closable for EventChangeOutcome {
    fn closed() -> Self {
        EventChangeOutcome::Closed
    }
}

impl Closable for Option<super::drag::EventSpanData> {
    fn closed() -> Self {
        None
    }
}

impl Closable for Vec<LaterChoice> {
    fn closed() -> Self {
        Vec::new()
    }
}

impl Closable for String {
    fn closed() -> Self {
        String::new()
    }
}

/// Who hears of the calendar's changes. The Mac app's main window is one.
#[uniffi::export(with_foreign)]
pub trait CalendarListener: Send + Sync {
    /// A change asks before it is written.
    fn ask(&self, question: EventQuestionData);
    /// A change waits under Undo.
    fn undo_offered(&self, undo: CalendarUndoData);
    /// The offer `token` is over, however it ended.
    fn undo_ended(&self, token: u64);
    /// Something to say at the foot of the window.
    fn toast(&self, line: String);
    /// An account has not allowed what the change needs.
    fn needs_permission(&self, ask: PermissionAskData);
    /// A change the provider turned down, with its event while the copy
    /// still holds it.
    fn turned_down(&self, line: String, spot: Option<EventSpotData>);
    /// The provider says the calendar API is switched off in the person's
    /// own project. Said once, not at every tick.
    fn api_off(&self, off: crate::thread::ApiOffData);
}

struct Pending {
    /// The calendar that asked.
    owner: u64,
    question: Question,
    answer: oneshot::Sender<Option<scope::Answer>>,
}

/// The owner's side of the calendar's changes.
pub(crate) struct OwnedChanges {
    listener: RefCell<Option<Arc<dyn CalendarListener>>>,
    offers: RefCell<Offers<Held>>,
    /// What an offer does besides taking its changes back, when Undo takes
    /// them: a card files its booking again.
    undone: RefCell<HashMap<u64, Box<dyn FnOnce()>>>,
    asked: RefCell<HashMap<u64, Pending>>,
    next: Cell<u64>,
    clock: Instant,
    ticking: Cell<bool>,
}

impl Default for OwnedChanges {
    fn default() -> Self {
        OwnedChanges {
            listener: RefCell::default(),
            offers: RefCell::new(Offers::new()),
            undone: RefCell::default(),
            asked: RefCell::default(),
            next: Cell::new(0),
            clock: Instant::now(),
            ticking: Cell::new(false),
        }
    }
}

impl OwnedChanges {
    pub(crate) fn listener(&self) -> Option<Arc<dyn CalendarListener>> {
        self.listener.borrow().clone()
    }

    pub(super) fn now(&self) -> u64 {
        u64::try_from(self.clock.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    /// Cancels every question `owner` asked and nobody answered: its
    /// calendar closed.
    pub(crate) fn cancel_for(&self, owner: u64) {
        let gone: Vec<u64> = self
            .asked
            .borrow()
            .iter()
            .filter(|(_, p)| p.owner == owner)
            .map(|(token, _)| *token)
            .collect();
        for token in gone {
            if let Some(pending) = self.asked.borrow_mut().remove(&token) {
                let _ = pending.answer.send(None);
            }
        }
    }

    /// The response `token`'s question was given.
    fn answered(&self, token: u64, response: &str, picked: Option<u32>, send: bool) {
        let Some(pending) = self.asked.borrow_mut().remove(&token) else {
            return;
        };
        let scope = picked.and_then(|i| pending.question.scopes.get(i as usize).copied());
        let _ = pending
            .answer
            .send(scope::answer(&pending.question, response, scope, send));
    }
}

fn question_data(
    token: u64,
    question: &Question,
    shown: &Event,
    when: Option<&str>,
) -> EventQuestionData {
    EventQuestionData {
        token,
        heading: scope::heading(question, &shown.title),
        body: scope::body(question, when).join("\n\n"),
        responses: scope::responses(question)
            .into_iter()
            .map(|r| EventResponseData {
                id: r.id.to_string(),
                title: r.label,
                look: match r.look {
                    Look::Plain => EventResponseLook::Plain,
                    Look::Suggested => EventResponseLook::Suggested,
                    Look::Destructive => EventResponseLook::Destructive,
                },
            })
            .collect(),
        default_response: scope::default_response(question).to_string(),
        close_response: scope::CLOSE_RESPONSE.to_string(),
        scopes: if scope::scope_options(question) {
            question
                .scopes
                .iter()
                .enumerate()
                .map(|(i, s)| EventScopeData {
                    index: u32::try_from(i).unwrap_or(u32::MAX),
                    title: scope::scope_label(*s),
                })
                .collect()
        } else {
            Vec::new()
        },
        send_check: scope::send_check(question).then(|| gettext("Send an update to the guests")),
    }
}

/// Puts `question` to the window and waits for what it answers. `None`
/// for Cancel, for a window that has nobody to ask, and for a calendar
/// that closed meanwhile.
async fn put(
    owned: &Rc<Owned>,
    owner: u64,
    question: Question,
    shown: &Event,
    when: Option<&str>,
) -> Option<scope::Answer> {
    let listener = owned.calendar_changes.listener()?;
    let (answer, answered) = oneshot::channel();
    let changes = &owned.calendar_changes;
    let token = changes.next.get() + 1;
    changes.next.set(token);
    let data = question_data(token, &question, shown, when);
    changes.asked.borrow_mut().insert(
        token,
        Pending {
            owner,
            question,
            answer,
        },
    );
    listener.ask(data);
    answered.await.ok().flatten()
}

/// What the person chose about `change`: the copy's question, or what it
/// settles on when nothing needs asking. `None` for Cancel.
pub(super) async fn choose(
    owned: &Rc<Owned>,
    owner: u64,
    account_id: AccountId,
    change: &EventChange,
    shown: Event,
    when: Option<String>,
) -> Result<Option<scope::Answer>, String> {
    let ask = owned
        .core
        .calendar_copy()
        .ask_before(account_id, change)
        .map_err(|err| err.to_string())?;
    Ok(match ask {
        Ask::Question(question) => put(owned, owner, question, &shown, when.as_deref()).await,
        Ask::Settled(choice) => Some(choice.into()),
    })
}

/// Writes `change`, keeping a held one under an id the offer names.
pub(super) async fn write(
    owned: &Rc<Owned>,
    account_id: AccountId,
    change: EventChange,
    answer: scope::Answer,
    undo: Undo,
) -> Result<Permitted<Option<u64>>, String> {
    let written = CoreCalendar(Rc::clone(&owned.core))
        .write(account_id, change, answer, undo)
        .await?;
    Ok(match written {
        Permitted::Done(Changed::Held(held)) => {
            Permitted::Done(Some(owned.calendar_changes.offers.borrow_mut().hold(held)))
        }
        Permitted::Done(Changed::Queued(_)) => Permitted::Done(None),
        Permitted::NeedsPermission => Permitted::NeedsPermission,
    })
}

/// Offers Undo over the held change `held`.
pub(super) fn offer(owned: &Rc<Owned>, said: String, held: u64) {
    let now = owned.calendar_changes.now();
    let acts = owned
        .calendar_changes
        .offers
        .borrow_mut()
        .offer(said, vec![held], now);
    apply(owned, acts);
    start_ticking(owned);
}

/// What taking events off the calendar for a card came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Deleted {
    /// The events went, under the Undo offer `token`.
    Offered(u64),
    /// The copy held none of them any longer.
    Nothing,
    /// The events stay: the person said no, or the account may not.
    Declined,
}

/// The changes of a batch, with their Undo offers kept back so the batch
/// makes one.
struct Batch {
    owned: Rc<Owned>,
    held: RefCell<Vec<(String, u64)>>,
}

impl mailrs_client::calendar::run::Changes for Batch {
    fn choose(
        &self,
        account_id: AccountId,
        change: EventChange,
        shown: Event,
        when: Option<String>,
    ) -> mailrs_client::calendar::run::Answer<'_, Result<Option<scope::Answer>, String>> {
        Box::pin(async move { choose(&self.owned, 0, account_id, &change, shown, when).await })
    }

    fn write(
        &self,
        account_id: AccountId,
        change: EventChange,
        answer: scope::Answer,
        undo: Undo,
    ) -> mailrs_client::calendar::run::Answer<'_, Result<Permitted<Option<u64>>, String>> {
        Box::pin(async move { write(&self.owned, account_id, change, answer, undo).await })
    }

    fn offer_undo(&self, said: String, held: u64) {
        self.held.borrow_mut().push((said, held));
    }

    fn needs_permission(&self, account_id: AccountId) {
        needs_permission(&self.owned, account_id);
    }

    fn toast(&self, text: String) {
        toast(&self.owned, text);
    }

    fn push(&self, _account_id: AccountId) {
        self.owned.calendars_now();
    }
}

/// Deletes the events `ids` of `account_id` for a card that put them there,
/// under one Undo offer that brings every one back and then calls
/// `after_undo`. An event the copy no longer holds, or the account may not
/// change, is skipped.
pub(crate) async fn delete_events(
    owned: &Rc<Owned>,
    account_id: AccountId,
    ids: &[String],
    after_undo: impl FnOnce() + 'static,
) -> Deleted {
    let batch = Batch {
        owned: Rc::clone(owned),
        held: RefCell::default(),
    };
    let mut found_any = false;
    for id in ids {
        let wanted = id.clone();
        let found = owned
            .core
            .read(move |c| mailrs_store::calendar::find_event(c, account_id, &wanted))
            .await;
        let Ok(Some(event)) = found else { continue };
        found_any = true;
        let (start, end) = (event.start, event.end);
        let o = mailrs_domain::calendar::Occurrence {
            account_id,
            event: Arc::new(event),
            start,
            end,
        };
        match owned.editing_of(&o).await {
            mailrs_client::calendar::draft::Editing::Whole
            | mailrs_client::calendar::draft::Editing::Guest => {
                mailrs_client::calendar::run::change_with(
                    &batch,
                    &|| owned.reload_calendars(),
                    rules::removing(&o),
                )
                .await;
            }
            mailrs_client::calendar::draft::Editing::NeedsPermission => {
                needs_permission(owned, account_id);
            }
            mailrs_client::calendar::draft::Editing::None => {}
        }
    }
    let held = batch.held.take();
    let Some((first, _)) = held.first().cloned() else {
        return match found_any {
            true => Deleted::Declined,
            false => Deleted::Nothing,
        };
    };
    let said = rules::removed_line(first, held.len());
    let now = owned.calendar_changes.now();
    let acts = owned.calendar_changes.offers.borrow_mut().offer(
        said,
        held.into_iter().map(|(_, id)| id).collect(),
        now,
    );
    let token = acts.iter().find_map(|act| match act {
        Act::Show(offered) => Some(offered.token),
        _ => None,
    });
    if let Some(token) = token {
        owned
            .calendar_changes
            .undone
            .borrow_mut()
            .insert(token, Box::new(after_undo));
    }
    apply(owned, acts);
    start_ticking(owned);
    token.map_or(Deleted::Declined, Deleted::Offered)
}

impl Owned {
    /// What the view lets a person do to `o`, read from the copy and what the
    /// account's provider offers, for a change no calendar page is open for.
    pub(crate) async fn editing_of(
        self: &Rc<Self>,
        o: &mailrs_domain::calendar::Occurrence,
    ) -> mailrs_client::calendar::draft::Editing {
        let (account_id, calendar) = (o.account_id, o.event.calendar.clone());
        let access = self
            .core
            .read(move |c| mailrs_store::calendar::calendars(c, account_id))
            .await
            .unwrap_or_default()
            .into_iter()
            .find(|c| c.id == calendar)
            .map_or(mailrs_domain::calendar::Access::Reader, |c| c.access);
        let running = self.core.account(account_id);
        let offers =
            mailrs_client::offered::offers_for(running.as_ref().map(|sync| sync.services()));
        let withheld =
            mailrs_client::offered::withheld_for(running.as_ref().map(|sync| sync.services()));
        mailrs_client::calendar::draft::editing(
            &o.event,
            access,
            offers.calendar,
            withheld.calendar,
        )
    }
}

pub(super) fn toast(owned: &Rc<Owned>, line: String) {
    if let Some(listener) = owned.calendar_changes.listener() {
        listener.toast(line);
    }
}

/// Tells the window a change was turned down, with its event while the
/// copy still holds it, so the toast can offer Show Event.
pub(super) fn turned_down(owned: &Rc<Owned>, turned: mailrs_sync::calendar_copy::TurnedDown) {
    let work = Rc::clone(owned);
    owned.tasks.spawner().spawn(Box::pin(async move {
        let line = mailrs_client::calendar::keeper::turned_down_words(&turned);
        let (account, calendar, id) = (
            turned.account_id,
            turned.calendar.clone(),
            turned.event.clone(),
        );
        let held = work
            .core
            .read(move |c| mailrs_store::calendar::event(c, account, &calendar, &id))
            .await
            .ok()
            .flatten();
        let spot = held.map(|event| EventSpotData {
            account: turned.account_id,
            calendar: turned.calendar.clone(),
            id: turned.event.clone(),
            start: event.start,
        });
        if let Some(listener) = work.calendar_changes.listener() {
            listener.turned_down(line, spot);
        }
    }));
}

/// Asks the window to take the person to Grant Access for `account_id`.
pub(super) fn needs_permission(owned: &Rc<Owned>, account_id: AccountId) {
    needs_permission_for(
        owned,
        account_id,
        mailrs_client::permission::Permission::Calendar,
    );
}

/// Asks the window to take the person to Grant Access for `account_id`,
/// for what `permission` names.
pub(super) fn needs_permission_for(
    owned: &Rc<Owned>,
    account_id: AccountId,
    permission: mailrs_client::permission::Permission,
) {
    let owned = Rc::clone(owned);
    let work = Rc::clone(&owned);
    owned.tasks.spawner().spawn(Box::pin(async move {
        let ask = crate::thread::permission_ask_for(&work, account_id, permission).await;
        if let (Some(ask), Some(listener)) = (ask, work.calendar_changes.listener()) {
            listener.needs_permission(ask);
        }
    }));
}

/// Does what the offers decided: tells the window, sends or takes back.
fn apply(owned: &Rc<Owned>, acts: Vec<Act<Held>>) {
    let listener = owned.calendar_changes.listener();
    // Only Undo takes changes back, so a batch with a revert is Undo's.
    let taken_back = acts.iter().any(|act| matches!(act, Act::Revert(_)));
    for act in acts {
        match act {
            Act::Show(offered) => {
                if let Some(listener) = &listener {
                    listener.undo_offered(CalendarUndoData {
                        token: offered.token,
                        line: offered.said,
                        seconds: u32::try_from(offered.seconds).unwrap_or(u32::MAX),
                    });
                }
            }
            Act::Ended(token) => {
                if let Some(listener) = &listener {
                    listener.undo_ended(token);
                }
                let after = owned.calendar_changes.undone.borrow_mut().remove(&token);
                if let (true, Some(after)) = (taken_back, after) {
                    after();
                }
            }
            Act::Commit(held) => {
                let work = Rc::clone(owned);
                owned.tasks.spawner().spawn(Box::pin(async move {
                    let copy = work.core.calendar_copy();
                    match work.core.call(async move { copy.commit(held).await }).await {
                        Ok(()) => work.calendars_now(),
                        Err(err) => tracing::warn!(%err, "could not queue a calendar change"),
                    }
                }));
            }
            Act::Revert(held) => {
                let work = Rc::clone(owned);
                owned.tasks.spawner().spawn(Box::pin(async move {
                    let copy = work.core.calendar_copy();
                    if let Err(err) = work.core.call(async move { copy.revert(held).await }).await {
                        tracing::warn!(%err, "could not take a calendar change back");
                        toast(&work, calendar_words::undo_failed(&err));
                    }
                    work.reload_calendars();
                }));
            }
        }
    }
}

/// Watches the offer on a clock until it ends: it runs out, or the copy
/// finds its change went another way.
fn start_ticking(owned: &Rc<Owned>) {
    if owned.calendar_changes.ticking.replace(true) {
        return;
    }
    let work = Rc::clone(owned);
    owned.tasks.spawner().spawn(Box::pin(async move {
        loop {
            let _ = work
                .core
                .call(async {
                    tokio::time::sleep(Duration::from_millis(250)).await;
                    Ok::<(), mailrs_sync::SyncError>(())
                })
                .await;
            let copy = work.core.calendar_copy();
            let now = work.calendar_changes.now();
            let acts = work
                .calendar_changes
                .offers
                .borrow_mut()
                .tick(now, |held| copy.still_waiting(held));
            apply(&work, acts);
            if work.calendar_changes.offers.borrow().up().is_none() {
                break;
            }
        }
        work.calendar_changes.ticking.set(false);
    }));
}

/// Sends every held change before the app quits.
pub(crate) async fn commit_all(owned: &Rc<Owned>) {
    let acts = owned.calendar_changes.offers.borrow_mut().commit_all();
    let listener = owned.calendar_changes.listener();
    for act in acts {
        match act {
            Act::Commit(held) => {
                let copy = owned.core.calendar_copy();
                if let Err(err) = owned
                    .core
                    .call(async move { copy.commit(held).await })
                    .await
                {
                    tracing::warn!(%err, "could not queue a calendar change on the way out");
                }
            }
            Act::Ended(token) => {
                if let Some(listener) = &listener {
                    listener.undo_ended(token);
                }
            }
            Act::Show(_) | Act::Revert(_) => {}
        }
    }
}

pub(super) fn outcome(done: mailrs_client::calendar::run::Outcome) -> EventChangeOutcome {
    use mailrs_client::calendar::run::Outcome;
    match done {
        Outcome::Done => EventChangeOutcome::Done,
        Outcome::Canceled => EventChangeOutcome::Canceled,
        Outcome::NeedsPermission => EventChangeOutcome::NeedsPermission,
        Outcome::Failed => EventChangeOutcome::Failed,
    }
}

#[uniffi::export]
impl PenguinMail {
    /// Sets who hears of the calendar's questions, Undo offers and
    /// toasts, in place of any before.
    pub fn on_calendar(&self, listener: Arc<dyn CalendarListener>) {
        self.post(move |owned| {
            owned.calendar_changes.listener.replace(Some(listener));
        });
    }

    /// Answers a question the listener was asked: the button pressed, the
    /// occurrence picked from the list (its index), and the state of the
    /// check that sends the guests an update.
    pub async fn answer_event_question(
        &self,
        token: u64,
        response: String,
        scope: Option<u32>,
        send: bool,
    ) -> Result<(), FfiError> {
        self.run(
            move |owned| -> futures::future::LocalBoxFuture<'static, ()> {
                Box::pin(async move {
                    owned
                        .calendar_changes
                        .answered(token, &response, scope, send);
                })
            },
        )
        .await
    }

    /// The line that says the calendar API is switched off for `service`.
    pub fn api_off_line(&self, service: String) -> String {
        mailrs_client::own_project::api_off_body(&service)
    }

    /// Takes back the change an Undo offer holds: the offer `token`, or
    /// the one up now. Nothing happens once the offer has ended.
    pub async fn undo_calendar(&self, token: Option<u64>) -> Result<(), FfiError> {
        self.run(
            move |owned| -> futures::future::LocalBoxFuture<'static, ()> {
                Box::pin(async move {
                    let acts = owned.calendar_changes.offers.borrow_mut().undo(token);
                    apply(&owned, acts);
                })
            },
        )
        .await
    }

    /// Shows the calendar and opens the event `spot` names on the open
    /// calendar. False when no calendar is open to show it.
    pub async fn show_event(&self, spot: EventSpotData) -> Result<bool, FfiError> {
        self.run(
            move |owned| -> futures::future::LocalBoxFuture<'static, bool> {
                Box::pin(async move {
                    let open = owned.calendars_open.borrow().values().next().cloned();
                    let Some(open) = open else { return false };
                    open.show_event(&spot);
                    true
                })
            },
        )
        .await
    }
}

#[cfg(feature = "fake")]
impl PenguinMail {
    /// Makes an Undo offer last `seconds`, for this crate's tests.
    pub fn calendar_undo_seconds_for_tests(&self, seconds: u32) {
        self.post(move |owned| {
            let mut offers = owned.calendar_changes.offers.borrow_mut();
            let held = std::mem::take(&mut *offers);
            *offers = held.lasting(u64::from(seconds));
        });
    }
}

impl OpenCalendar {
    /// Goes to the event's day and opens its popover.
    pub(super) fn show_event(&self, spot: &EventSpotData) {
        if let Some(run) = self.run() {
            run.open(
                (spot.account, spot.calendar.clone(), spot.id.clone()),
                spot.start,
            );
        }
    }
}

#[uniffi::export]
impl CalendarHandle {
    /// Deletes an event, or takes a guest's copy off their calendar, and
    /// offers Undo.
    pub async fn delete(&self, spot: EventSpotData) -> Result<EventChangeOutcome, FfiError> {
        self.on_open(move |owned, open| {
            Box::pin(async move {
                let Some(o) = open.occurrence_of(&spot).await else {
                    return EventChangeOutcome::Failed;
                };
                match open.editing_of(&o) {
                    mailrs_client::calendar::draft::Editing::Whole
                    | mailrs_client::calendar::draft::Editing::Guest => {}
                    mailrs_client::calendar::draft::Editing::NeedsPermission => {
                        needs_permission(&owned, o.account_id);
                        return EventChangeOutcome::NeedsPermission;
                    }
                    mailrs_client::calendar::draft::Editing::None => {
                        return EventChangeOutcome::Canceled;
                    }
                }
                let Some(run) = open.run() else {
                    return EventChangeOutcome::Closed;
                };
                let done = run.change(rules::removing(&o)).await;
                let done = open.held("delete", Box::pin(async move { done })).await;
                if !open.live() {
                    return EventChangeOutcome::Closed;
                }
                outcome(done)
            })
        })
        .await
    }

    /// Answers an invitation from the calendar. A repeating one asks which
    /// occurrences first.
    pub async fn answer_event(
        &self,
        spot: EventSpotData,
        answer: InvitationAnswerKind,
        note: Option<String>,
    ) -> Result<EventChangeOutcome, FfiError> {
        self.on_open(move |owned, open| {
            Box::pin(async move {
                let Some(o) = open.occurrence_of(&spot).await else {
                    return EventChangeOutcome::Failed;
                };
                let scope = match rules::answer_question(&o) {
                    Some(question) => match put(&owned, open.key, question, &o.event, None).await {
                        Some(picked) => picked
                            .scope
                            .unwrap_or(mailrs_domain::calendar::series::RepeatScope::All),
                        None => return EventChangeOutcome::Canceled,
                    },
                    None => mailrs_domain::calendar::series::RepeatScope::All,
                };
                let invitations = owned.core.invitations();
                let (account, given) = (o.account_id, crate::thread::answer_of(answer));
                let sent = owned
                    .core
                    .call(async move {
                        invitations
                            .answer_event(account, &o, given, scope, note)
                            .await
                    })
                    .await;
                let sent = open.held("answer", Box::pin(async move { sent })).await;
                let live = open.live();
                match sent {
                    Ok(Permitted::Done(())) => {
                        if live && let Some(run) = open.run() {
                            run.reload();
                        }
                        owned.calendars_now();
                        if live {
                            EventChangeOutcome::Done
                        } else {
                            EventChangeOutcome::Closed
                        }
                    }
                    Ok(Permitted::NeedsPermission) => {
                        needs_permission(&owned, account);
                        EventChangeOutcome::NeedsPermission
                    }
                    Err(err) => {
                        toast(&owned, with_reason(&rules::answer_failed(), &err, &[]));
                        EventChangeOutcome::Failed
                    }
                }
            })
        })
        .await
    }

    /// The times to propose instead of an event's own, a day or a week
    /// on, the organizer reads in mail.
    pub async fn propose_times(&self, spot: EventSpotData) -> Result<Vec<LaterChoice>, FfiError> {
        self.on_open(move |_, open| {
            Box::pin(async move {
                let Some(o) = open.occurrence_of(&spot).await else {
                    return Vec::new();
                };
                mailrs_client::invitation::card::nearby(o.start)
                    .into_iter()
                    .map(|(label, at)| LaterChoice { label, at })
                    .collect()
            })
        })
        .await
    }

    /// Mails the organizer a proposal to move the event to `at`. Says
    /// where it went, in words for a toast.
    pub async fn propose_event(&self, spot: EventSpotData, at: i64) -> Result<String, FfiError> {
        let found = self
            .on_open(
                move |owned,
                      open|
                      -> futures::future::LocalBoxFuture<
                    'static,
                    Option<Result<String, String>>,
                > {
                    Box::pin(async move {
                        let o = open.occurrence_of(&spot).await?;
                        let account = o.account_id;
                        let invitations = owned.core.invitations();
                        let read = owned
                            .core
                            .call(async move { invitations.for_event(account, &o).await })
                            .await;
                        Some(match read {
                            Ok((invitation, me, scope)) => {
                                mailrs_client::invitation::answers::propose(
                                    &owned.core,
                                    account,
                                    invitation,
                                    me,
                                    scope,
                                    at,
                                )
                                .await
                                .map(|said| said.toast)
                                .map_err(|reason| {
                                    mailrs_client::invitation::answers::proposal_failed_line(
                                        &reason,
                                    )
                                })
                            }
                            Err(err) => Err(with_reason(&rules::proposal_failed(), &err, &[])),
                        })
                    })
                },
            )
            .await?;
        match found {
            Some(Ok(line)) => Ok(line),
            Some(Err(reason)) => Err(FfiError::Failed { reason }),
            None => Ok(String::new()),
        }
    }
}

impl Closable for Option<Result<String, String>> {
    fn closed() -> Self {
        None
    }
}

impl OpenCalendar {
    /// What the view lets a person do to `o`.
    pub(super) fn editing_of(
        &self,
        o: &mailrs_domain::calendar::Occurrence,
    ) -> mailrs_client::calendar::draft::Editing {
        let access = self
            .calendars
            .borrow()
            .get(&(o.account_id, o.event.calendar.clone()))
            .map_or(mailrs_domain::calendar::Access::Reader, |c| c.access);
        let (offers, withheld) = self
            .accounts
            .borrow()
            .iter()
            .find(|(a, _, _)| a.id == o.account_id)
            .map_or((false, true), |(_, offers, withheld)| {
                (offers.calendar, withheld.calendar)
            });
        mailrs_client::calendar::draft::editing(&o.event, access, offers, withheld)
    }
}
