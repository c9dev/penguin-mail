//! Sending mail: the Undo Send delay, Send Later, the outbox a message
//! waits in when it cannot go out, and the loop that empties it.
//!
//! Everything a message needs to go out later lives in the store, so
//! closing the laptop mid-send loses nothing: the bytes as they were
//! built, and the draft the composer would reopen. `mailrs_sync::Outbox`
//! owns the sending and decides what is worth another try; this module
//! builds the message, hands it over, and says what happened.
//!
//! A frontend plugs in three things. A [`Clock`] runs the delay and the
//! work, on the GTK main loop or the frontend's own. [`SendSettings`]
//! reads what the person chose. [`SendNotices`] is the window: Undo, the
//! toasts, and the composer a message that could not go comes back in. A
//! send may name a window of its own ([`Sending::send_for`]), so two
//! frontends share one outbox loop and one Undo Send.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::Duration;

use futures::future::{Either, FutureExt, LocalBoxFuture};
use mailrs_domain::translate::{fill, gettext};
use mailrs_domain::{AccountId, Address, MessageMeta};
use mailrs_store::outbox::Queued;
use mailrs_sync::{Drained, Kept, Posted, Reheld, now_millis};

use crate::compose::{Built, Draft, SendWhen, build, build_protected, new_message_id, off_thread};
use crate::core::Core;
use crate::format::future_date;
use crate::protection::{self, Addressees, Standard};
use crate::tasks::{Done, Replied, tick_replied};
use crate::unsubscribe::RequestSent;

/// How often the scheduler looks for messages that are due.
pub const SCHEDULER_INTERVAL: Duration = Duration::from_secs(30);

/// The longest a quit waits for the messages it sends on the way out.
/// Fifteen seconds is far past a send that answers, and a person who
/// chose Quit should not watch the window much longer.
pub const QUIT_PATIENCE: Duration = Duration::from_secs(15);

/// A message a quit could not keep anywhere: not sent, not in the outbox,
/// not in Drafts. See [`Sending::flush_for_quit`].
pub struct Unkept {
    draft: Draft,
    problem: String,
    notices: Rc<dyn SendNotices>,
}

impl Unkept {
    pub fn draft(&self) -> &Draft {
        &self.draft
    }

    /// Why no place would take it.
    pub fn problem(&self) -> &str {
        &self.problem
    }

    /// Opens the message again where it was written, saying why, for an
    /// app that stayed open.
    pub fn hand_back(self) {
        self.notices.reopen(self.draft, Some(&self.problem));
    }
}

/// Waiting and running work, wherever the frontend keeps its loop.
pub trait Clock {
    /// Ends once `d` has passed.
    fn sleep(&self, d: Duration) -> LocalBoxFuture<'static, ()>;
    /// Runs `work` on the frontend's thread without waiting for it.
    fn spawn(&self, work: LocalBoxFuture<'static, ()>);
}

/// What the person chose that sending reads each time it sends.
pub trait SendSettings {
    /// Whether a reply may finish a task linked to the conversation.
    fn tasks_enabled(&self) -> bool;
    /// Their Undo Send delay. Zero sends at once.
    fn undo_delay(&self) -> Duration;
    /// `draft` with the signature of the address it comes from.
    fn signed(&self, draft: Draft) -> Draft;
}

/// What the window shows of sending, one method for each thing it says.
pub trait SendNotices {
    /// A message waits out `delay`, and Undo calls [`Sending::undo`] with
    /// `held`. False when nothing on screen can offer Undo; the message
    /// then goes at once.
    fn undo_offered(&self, held: HeldId, delay: Duration) -> bool;
    /// Opens the composer again on `draft`, with changes to save: one
    /// the person called back, or one that could not go out, which
    /// `problem` explains.
    fn reopen(&self, draft: Draft, problem: Option<&str>);
    /// A message went out.
    fn sent(&self, sent: Sent);
    /// A message another window sent went out, heard by the app's own
    /// notices beside that window's [`SendNotices::sent`], so what the
    /// app keeps about a send, such as the suggestions, follows it.
    fn sent_elsewhere(&self, _sent: &Sent) {}
    /// A line about the outbox: the message waits there, it goes at its
    /// hour, or the outbox stopped trying it.
    fn toast(&self, text: &str);
    /// The Send Later and Outbox lists changed.
    fn outbox_changed(&self);
    /// Conversations whose reminder fell due are back in the inbox; the
    /// newest message of each, for the notifications.
    fn reminders_returned(&self, newest: Vec<MessageMeta>);
    /// Replies that went out ticked these tasks, for the words and the
    /// Undo. The app's own notices hear it, whichever window sent.
    fn tasks_answered(&self, _done: Vec<Done>) {}
}

/// Whether a message gets the signature of the address it comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signature {
    /// A message Penguin Mail starts: a new one, a reply, a forward.
    Add,
    /// A message a composer opened before, which added the signature
    /// then: a saved draft, an undone send, one back from the outbox. And
    /// one the person never wrote, such as an unsubscribe request.
    AsWritten,
}

/// A message waiting out its Undo Send delay in the outbox, where nothing
/// lists it yet. This names it for Undo until the delay runs out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct HeldId(u64);

/// When a message that went out was sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Went {
    /// As the person sent it, after any Undo delay.
    Now,
    /// From the outbox: at its hour, or once it could.
    Later,
}

/// A message that went out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sent {
    pub went: Went,
    /// The toast's first sentence.
    pub said: String,
    pub account_id: AccountId,
    pub recipients: Vec<Address>,
}

/// Sends what composers and the assistant hand it, and empties the
/// outbox as it falls due.
pub struct Sending {
    core: Rc<Core>,
    clock: Rc<dyn Clock>,
    settings: Rc<dyn SendSettings>,
    notices: Rc<dyn SendNotices>,
    /// Messages inside their Undo delay, each with the window that hears
    /// what becomes of it. Undo and the timer share each one, and
    /// whichever runs first takes it.
    held: RefCell<BTreeMap<HeldId, Held>>,
    next_held: Cell<u64>,
    /// Messages whose bytes are being built or written to the outbox,
    /// which a quit waits for however long they take.
    storing: Rc<Count>,
    /// Messages on their way to the server, which a quit waits for while
    /// its patience lasts.
    posting: Rc<Count>,
    /// A quit has begun, so no composer opens to take a message back.
    quitting: Cell<bool>,
    /// What the quit under way could keep nowhere.
    unkept: RefCell<Vec<Unkept>>,
    scheduler_running: Cell<bool>,
}

/// A message inside its Undo delay: its row in the outbox, the draft Undo
/// opens again, and who hears what becomes of it.
struct Held {
    row: i64,
    draft: Draft,
    notices: Rc<dyn SendNotices>,
}

/// How many pieces of one kind of work are under way, and who waits for
/// them all to end.
#[derive(Default)]
struct Count {
    running: Cell<usize>,
    waiting: RefCell<Vec<futures::channel::oneshot::Sender<()>>>,
}

impl Count {
    fn begin(self: &Rc<Self>) -> Busy {
        self.running.set(self.running.get() + 1);
        Busy(Rc::clone(self))
    }

    /// Ends once nothing of this kind is under way.
    async fn ended(&self) {
        while self.running.get() > 0 {
            let (done, told) = futures::channel::oneshot::channel();
            self.waiting.borrow_mut().push(done);
            let _ = told.await;
        }
    }
}

/// Work a quit waits for, for as long as this lives. See
/// [`Sending::storing`].
pub struct Busy(Rc<Count>);

impl Drop for Busy {
    fn drop(&mut self) {
        let left = self.0.running.get().saturating_sub(1);
        self.0.running.set(left);
        if left == 0 {
            for waiting in self.0.waiting.take() {
                let _ = waiting.send(());
            }
        }
    }
}

/// The reply a message sent in a conversation is, for the tasks that wait
/// for one.
fn replied(account_id: AccountId, thread_id: Option<String>) -> Vec<Replied> {
    thread_id
        .map(|thread_id| Replied {
            account_id,
            thread_id,
        })
        .into_iter()
        .collect()
}

/// What a send says when the account it names is not syncing.
fn not_connected() -> String {
    gettext("That account is not connected. Check its status in the sidebar.")
}

impl Sending {
    pub fn new(
        core: Rc<Core>,
        clock: Rc<dyn Clock>,
        settings: Rc<dyn SendSettings>,
        notices: Rc<dyn SendNotices>,
    ) -> Rc<Sending> {
        Rc::new(Sending {
            core,
            clock,
            settings,
            notices,
            held: RefCell::default(),
            next_held: Cell::new(0),
            storing: Rc::default(),
            posting: Rc::default(),
            quitting: Cell::new(false),
            unkept: RefCell::default(),
            scheduler_running: Cell::new(false),
        })
    }

    /// How many messages wait out their Undo delay or are being stored for
    /// it. Quitting to restart waits for them.
    pub fn holding(&self) -> usize {
        self.held.borrow().len() + self.storing.running.get()
    }

    /// Counts something being written down that a quit must not cut short,
    /// until the answer drops: a message on its way into the outbox, or a
    /// frontend's own, such as a contact being deleted.
    pub fn storing(&self) -> Busy {
        self.storing.begin()
    }

    /// Hands the Send Later message `id`, opened and closed unchanged, back
    /// to the server for its hour. When the server will not take it, it
    /// stays in Send Later here, and the person hears so once. A quit gives
    /// this [`QUIT_PATIENCE`] to land.
    pub fn hold_unchanged(self: &Rc<Self>, id: i64) {
        let (this, posting) = (Rc::clone(self), self.posting.begin());
        self.clock.spawn(
            async move {
                let _posting = posting;
                let outbox = this.core.outbox();
                let reheld = this
                    .core
                    .call(async move { outbox.hold_unchanged(id).await })
                    .await;
                if !matches!(reheld, Ok(Reheld::Held)) {
                    this.notices.toast(&gettext(
                        "The server would not take this message back, so Penguin Mail sends it at its hour while it runs.",
                    ));
                }
                this.notices.outbox_changed();
            }
            .boxed_local(),
        );
    }

    /// Whether anything counted by [`Sending::storing`] is under way.
    pub fn is_storing(&self) -> bool {
        self.storing.running.get() > 0
    }

    /// Sends `draft`: now, after the Undo delay, or at a scheduled time.
    pub fn send(self: &Rc<Self>, draft: Draft, when: SendWhen, signature: Signature) {
        self.send_for(draft, when, signature, Rc::clone(&self.notices));
    }

    /// [`Sending::send`] for a window other than the one these notices
    /// speak through, such as a native composer beside the GTK app's:
    /// `window` offers its Undo, says it went or why it did not, and
    /// reopens it. The outbox lists stay the app's to tell.
    pub fn send_for(
        self: &Rc<Self>,
        draft: Draft,
        when: SendWhen,
        signature: Signature,
        window: Rc<dyn SendNotices>,
    ) {
        let draft = match signature {
            Signature::Add => self.settings.signed(draft),
            Signature::AsWritten => draft,
        };
        self.dispatch(draft, None, when, window);
    }

    /// Sends a message a composer finished and built, as it was written.
    pub fn send_built(self: &Rc<Self>, draft: Draft, built: Built, when: SendWhen) {
        self.dispatch(draft, Some(built), when, Rc::clone(&self.notices));
    }

    fn dispatch(
        self: &Rc<Self>,
        draft: Draft,
        built: Option<Built>,
        when: SendWhen,
        notices: Rc<dyn SendNotices>,
    ) {
        let delay = match when {
            SendWhen::At(at) => return self.schedule(draft, built, at, notices),
            SendWhen::Now => self.settings.undo_delay(),
        };
        if self.core.account(draft.account_id).is_none() {
            return notices.reopen(draft, Some(&not_connected()));
        }
        let (this, storing) = (Rc::clone(self), self.storing.begin());
        let work = async move {
            let stored = this.store_for_undo(&draft, built, delay).await;
            let row = match stored {
                Ok(Kept::Stored(row)) => row,
                // The message names a copy the server holds, which goes
                // through the path that calls the hold back, now.
                Ok(Kept::SendNow(item)) => {
                    let _posting = this.posting.begin();
                    drop(storing);
                    return this.post_held(*item, draft, notices).await;
                }
                Err(problem) => return this.hand_back(draft, Some(&problem), notices).await,
            };
            let held = HeldId(this.next_held.get());
            this.next_held.set(held.0 + 1);
            let offering = Rc::clone(&notices);
            this.held.borrow_mut().insert(
                held,
                Held {
                    row,
                    draft,
                    notices,
                },
            );
            drop(storing);
            // The quit waited for the row, and sends it with the others. One
            // stored too late for that goes here, if the app stays after
            // all, as when a restart fails.
            if this.quitting.get() {
                this.clock.sleep(QUIT_PATIENCE).await;
                return this.send_held(held).await;
            }
            if delay.is_zero() || !offering.undo_offered(held, delay) {
                return this.send_held(held).await;
            }
            this.clock.sleep(delay).await;
            this.send_held(held).await;
        };
        self.clock.spawn(work.boxed_local());
    }

    /// Builds the message and writes its row, hidden from every list while
    /// the delay runs, so no moment is left in which a quit or a crash
    /// loses it. The error is what to tell the person.
    async fn store_for_undo(
        &self,
        draft: &Draft,
        built: Option<Built>,
        delay: Duration,
    ) -> Result<Kept, String> {
        let raw = self.raw_for(draft, built).await?;
        let (outbox, kept) = (self.core.outbox(), draft.clone());
        let due = now_millis() + i64::try_from(delay.as_millis()).unwrap_or(i64::MAX / 2);
        let not_sent = |what: &str| fill(&gettext("Not sent: {reason}"), &[("reason", what)]);
        // Writing the draft down encodes its files, so it happens on a
        // thread of its own, not the frontend's or the runtime.
        let item = off_thread(move || queued_to_send(&kept, raw, due))
            .await
            .map_err(|problem| not_sent(&problem))?;
        self.core
            .call(async move { outbox.keep_for_undo(item).await })
            .await
            .map_err(|err| not_sent(&err.to_string()))
    }

    /// Sends a stored message whose delay is over, unless Undo or a quit
    /// took it first.
    async fn send_held(&self, held: HeldId) {
        let taken = self.held.borrow_mut().remove(&held);
        let Some(Held {
            row,
            draft,
            notices,
        }) = taken
        else {
            return;
        };
        let _posting = self.posting.begin();
        let outbox = self.core.outbox();
        let posted = self
            .core
            .call(async move { outbox.send_one(row).await })
            .await;
        self.sent_or_waiting(draft, posted, notices).await;
    }

    /// Sends a message whose draft the server holds for Send Later, which
    /// calls the hold back first.
    async fn post_held(&self, item: Queued, draft: Draft, notices: Rc<dyn SendNotices>) {
        let outbox = self.core.outbox();
        let posted = self.core.call(async move { outbox.post(item).await }).await;
        self.sent_or_waiting(draft, posted, notices).await;
    }

    /// Gives a message back to the person: in a composer, saying the
    /// `problem` when there is one, or in Drafts when the app is quitting
    /// and no composer can open.
    async fn hand_back(&self, draft: Draft, problem: Option<&str>, notices: Rc<dyn SendNotices>) {
        if !self.quitting.get() {
            return notices.reopen(draft, problem);
        }
        let _storing = self.storing.begin();
        let unkept = self
            .keep_as_draft(draft, problem.unwrap_or_default(), notices)
            .await;
        self.unkept.borrow_mut().extend(unkept);
    }

    /// Calls back a message inside its Undo delay and opens it again, in
    /// the window that sent it, or says there that it is on its way when a
    /// try has its row already. False when it is no longer held: it went,
    /// or Undo ran already.
    pub fn undo(self: &Rc<Self>, held: HeldId) -> bool {
        let taken = self.held.borrow_mut().remove(&held);
        let Some(Held {
            row,
            draft,
            notices,
        }) = taken
        else {
            return false;
        };
        let (this, storing) = (Rc::clone(self), self.storing.begin());
        let work = async move {
            let _storing = storing;
            let outbox = this.core.outbox();
            match this
                .core
                .call(async move { outbox.undo(row).await })
                .await
            {
                Ok(true) => {
                    this.notices.outbox_changed();
                    this.hand_back(draft, None, notices).await;
                }
                Ok(false) => {
                    notices.toast(&gettext("Too late to undo. It is already being sent."));
                }
                Err(err) => notices.toast(&fill(
                    &gettext("Could not undo: {reason}"),
                    &[("reason", &err.to_string())],
                )),
            }
        };
        self.clock.spawn(work.boxed_local());
        true
    }

    /// Sends every message still inside its Undo delay now, for a quit or a
    /// restart, and every other one whose hour has come. Each has its row in
    /// the outbox already, so what is not out after [`QUIT_PATIENCE`] goes at
    /// the next start, which looks in Sent before it sends. A message still
    /// being built or written is waited for past that, and one that cannot be
    /// built is saved to Drafts, which may wait on the server: losing the
    /// message is worse than a slow quit.
    ///
    /// The answer holds the messages that could be neither sent, nor kept
    /// in the outbox, nor saved to Drafts. An app that goes anyway, as the
    /// GTK app does, lets them go; one that stays open hands them back to
    /// their composers with [`Unkept::hand_back`].
    pub fn flush_for_quit(self: &Rc<Self>) -> LocalBoxFuture<'static, Vec<Unkept>> {
        self.quitting.set(true);
        let (this, patience) = (Rc::clone(self), self.clock.sleep(QUIT_PATIENCE));
        async move {
            let leaving = async {
                this.storing.ended().await;
                let held = std::mem::take(&mut *this.held.borrow_mut());
                let outbox = this.core.outbox();
                let drained = this
                    .core
                    .call(async move { outbox.send_all_now(now_millis()).await })
                    .await;
                match drained {
                    Ok(drained) => this.drained(&drained, held.into_values().collect()).await,
                    Err(err) => tracing::warn!(error = %err, "the outbox waits for the next start"),
                }
                this.posting.ended().await;
            };
            if let Either::Right(_) =
                futures::future::select(leaving.boxed_local(), patience).await
            {
                tracing::info!("a message is still on its way; it goes at the next start");
                this.storing.ended().await;
            }
            this.quitting.set(false);
            this.unkept.take()
        }
        .boxed_local()
    }

    /// Saves a message that could not be built as the app quit to Drafts,
    /// as its composer would, since no composer can open to take it back.
    /// The message itself comes back when Drafts will not have it either.
    async fn keep_as_draft(
        &self,
        draft: Draft,
        problem: &str,
        notices: Rc<dyn SendNotices>,
    ) -> Option<Unkept> {
        tracing::warn!(%problem, "a message could not be sent as the app quit; saving it to Drafts");
        let saved = protection::saving::save(&self.core, &draft, draft.encrypt, draft.standard);
        match saved.await {
            Ok(_) => None,
            Err(err) => {
                tracing::warn!(error = %err, "could not save the unsent message to Drafts either");
                Some(Unkept {
                    draft,
                    problem: format!("{problem} ({err:#})"),
                    notices,
                })
            }
        }
    }

    /// Sends a request the person never wrote, the mail that leaves a
    /// mailing list. It has no signature and no Undo delay, since nothing
    /// in it is theirs to take back.
    ///
    /// The answer waits for the outbox, so "Unsubscribed" is said only
    /// once the mail has left. A request that fails reopens no composer:
    /// the person never wrote it, and the caller says why it failed.
    pub async fn send_request(
        &self,
        draft: Draft,
        to: &str,
        subject: String,
        body: String,
    ) -> Result<RequestSent, String> {
        let account_id = draft.account_id;
        if self.core.account(account_id).is_none() {
            return Err(not_connected());
        }
        let draft = crate::compose::request_draft(draft, to, subject, body)?;
        // Plain text, built here rather than through `raw_for`: the words
        // are the list's, and the composer's path would read them as
        // Markdown and send an HTML part beside them.
        let message_id = new_message_id(&draft.from.email);
        let raw = crate::compose::build_request(&draft, now_millis() / 1000, &message_id).map_err(
            |err| {
                fill(
                    &gettext("Could not build the message: {reason}"),
                    &[("reason", &err)],
                )
            },
        )?;
        let outbox = self.core.outbox();
        let message = queued(&draft, raw, now_millis());
        let posted = self
            .core
            .call(async move { outbox.post(message).await })
            .await;
        match posted {
            Ok(Posted::Sent(_)) => {
                self.core.poke(account_id);
                self.notices.outbox_changed();
                Ok(RequestSent::Sent)
            }
            Ok(Posted::Waiting(_)) => {
                self.notices.outbox_changed();
                Ok(RequestSent::Waiting)
            }
            // A request has no Undo delay, so its row is not there only
            // when something else sent it.
            Ok(Posted::Gone) => Ok(RequestSent::Sent),
            Ok(Posted::Refused(problem)) => Err(problem),
            Err(err) => Err(err.to_string()),
        }
    }

    /// The bytes to send: the message as it was written, or what the
    /// engine the draft names made of it when the writer asked to sign or
    /// encrypt. Either engine may put a pinentry in front of them and
    /// wait, so this runs off the frontend's thread and holds nothing up
    /// but this message.
    async fn raw_for(&self, draft: &Draft, built: Option<Built>) -> Result<Vec<u8>, String> {
        let message_id = new_message_id(&draft.from.email);
        let date = now_millis() / 1000;
        let failed = |what: &str| {
            fill(
                &gettext("Could not build the message: {reason}"),
                &[("reason", what)],
            )
        };
        // Building base64-encodes every file, so it runs on a worker
        // thread; the copy shares the files' bytes.
        let (kept, id) = (draft.clone(), message_id.clone());
        let prepared = off_thread(move || prepared(&kept, built, date, &id))
            .await
            .and_then(|prepared| prepared);
        let part = match prepared.map_err(|err| failed(&err))? {
            Built::Message(raw) => return Ok(raw),
            Built::Body(part) => part,
        };
        let from = draft.from.email.clone();
        let addressees = Addressees::of(draft);
        let (sign, encrypt) = (draft.sign, draft.encrypt);
        if encrypt && draft.standard == Standard::Smime && addressees.has_blind_copy() {
            // The composer never offers this, but a draft that comes back
            // from the outbox was chosen before anyone checked.
            return Err(fill(
                &gettext("Not encrypted, so not sent: {reason}"),
                &[("reason", &protection::smime_names_everyone())],
            ));
        }
        let entity = match draft.standard {
            Standard::Pgp => {
                self.core
                    .gpg(move |pgp| {
                        if !encrypt {
                            return pgp.sign(&part, &from);
                        }
                        // The sender reads their own copy in Sent only if
                        // gpg encrypts to them as well, which it can when
                        // it holds a key of theirs.
                        let own = pgp
                            .keys_for(std::slice::from_ref(&from))?
                            .iter()
                            .any(|held| held.key.is_some());
                        // A signature goes inside the encryption, which
                        // is the only place one on encrypted mail means
                        // anything.
                        pgp.encrypt(
                            &part,
                            &addressees.readers(own),
                            sign.then_some(from.as_str()),
                        )
                    })
                    .await
            }
            Standard::Smime => {
                self.core
                    .gpgsm(move |smime| {
                        if !encrypt {
                            return smime.sign(&part, &from);
                        }
                        let own = smime
                            .certificates_for(std::slice::from_ref(&from))?
                            .iter()
                            .any(|held| held.certificate.is_some());
                        smime.encrypt(
                            &part,
                            &addressees.certificates(own),
                            sign.then_some(from.as_str()),
                        )
                    })
                    .await
            }
        };
        let entity = entity.map_err(|err| {
            let values = [("reason", err.to_string())];
            let values = [("reason", values[0].1.as_str())];
            match encrypt {
                true => fill(&gettext("Not encrypted, so not sent: {reason}"), &values),
                false => fill(&gettext("Not signed, so not sent: {reason}"), &values),
            }
        })?;
        let kept = draft.clone();
        off_thread(move || build_protected(&kept, date, &message_id, entity))
            .await
            .and_then(|built| built)
            .map_err(|err| failed(&err))
    }

    /// Tells the window what the outbox did with `draft`: it went, it
    /// waits, or it comes back with the reason.
    async fn sent_or_waiting(
        &self,
        draft: Draft,
        posted: anyhow::Result<Posted>,
        notices: Rc<dyn SendNotices>,
    ) {
        let problem = match posted {
            Ok(Posted::Sent(_)) => {
                self.notices.outbox_changed();
                return self.went(draft, notices).await;
            }
            Ok(Posted::Waiting(row)) => {
                self.remember_encrypted(&draft, row).await;
                self.notices.outbox_changed();
                return notices.toast(&gettext(
                    "Waiting in the Outbox. It goes out as soon as it can.",
                ));
            }
            // The row is gone: the message went out, or the pass sent it.
            // Nothing is left to reopen.
            Ok(Posted::Gone) => return self.notices.outbox_changed(),
            Ok(Posted::Refused(problem)) => problem,
            Err(err) => err.to_string(),
        };
        let said = fill(&gettext("Not sent: {reason}"), &[("reason", &problem)]);
        self.hand_back(draft, Some(&said), notices).await;
    }

    /// Says a message went out as the person sent it, and ticks the tasks
    /// that waited for it.
    async fn went(&self, draft: Draft, notices: Rc<dyn SendNotices>) {
        self.core.poke(draft.account_id);
        let sent = Sent {
            went: Went::Now,
            said: gettext("Message sent"),
            account_id: draft.account_id,
            recipients: crate::contacts::recipients_of(&draft),
        };
        if !Rc::ptr_eq(&notices, &self.notices) {
            self.notices.sent_elsewhere(&sent);
        }
        notices.sent(sent);
        self.answered(replied(draft.account_id, draft.thread_id))
            .await;
    }

    /// Writes what the composer reopens into the row of an encrypted message
    /// that now waits in the Outbox. It was left out while the message was on
    /// its way, so its text is not on disk in the clear, and the Outbox needs
    /// it to edit the message. A crash before this leaves the row without it.
    async fn remember_encrypted(&self, draft: &Draft, row: i64) {
        if !draft.encrypt {
            return;
        }
        let kept = draft.clone();
        let Ok(composer) = off_thread(move || composer_of(&kept)).await else {
            return;
        };
        let outbox = self.core.outbox();
        let kept = self
            .core
            .call(async move { outbox.set_composer(row, composer).await })
            .await;
        if let Err(err) = kept {
            tracing::warn!(error = %err, "could not keep an encrypted draft for editing");
        }
    }

    /// Ticks the tasks that waited for one of `replies`, with or without a
    /// window: a Send Later reply goes out with none open too. The notices
    /// say so and offer Undo.
    async fn answered(&self, replies: Vec<Replied>) {
        if replies.is_empty() || !self.settings.tasks_enabled() {
            return;
        }
        let today = chrono::Local::now().date_naive();
        match self
            .core
            .write(move |c| tick_replied(c, &replies, today, now_millis()))
            .await
        {
            Ok(done) if done.is_empty() => {}
            Ok(done) => self.notices.tasks_answered(done),
            Err(err) => tracing::warn!(%err, "could not tick the tasks a reply finished"),
        }
    }

    /// Says what a pass over the outbox did. A message in `held` went as the
    /// person sent it, and its own window hears so.
    async fn drained(&self, drained: &Drained, mut held: Vec<Held>) {
        let mut answered = Vec::new();
        for message in &drained.sent {
            if let Some(at) = held.iter().position(|held| held.row == message.id) {
                let Held { draft, notices, .. } = held.swap_remove(at);
                self.went(draft, notices).await;
                continue;
            }
            self.core.poke(message.account_id);
            answered.extend(replied(message.account_id, message.thread_id.clone()));
            self.notices.sent(Sent {
                went: Went::Later,
                said: fill(
                    &gettext("Sent {message}"),
                    &[("message", &named(&message.subject))],
                ),
                account_id: message.account_id,
                recipients: crate::contacts::queued_recipients(message),
            });
        }
        self.answered(answered).await;
        for message in &drained.stuck {
            if let Some(held) = held.iter().find(|held| held.row == message.id) {
                self.remember_encrypted(&held.draft, held.row).await;
            }
            self.notices.toast(&fill(
                &gettext("Still in the Outbox: {message}"),
                &[("message", &named(&message.subject))],
            ));
        }
        if drained.changed {
            self.notices.outbox_changed();
        }
    }

    /// Saves `draft` to Gmail and records when to send it.
    fn schedule(
        self: &Rc<Self>,
        draft: Draft,
        built: Option<Built>,
        at: i64,
        notices: Rc<dyn SendNotices>,
    ) {
        if self.core.account(draft.account_id).is_none() {
            return notices.reopen(draft, Some(&not_connected()));
        }
        let (this, storing) = (Rc::clone(self), self.storing.begin());
        let work = async move {
            // A scheduled message is signed now rather than at its hour,
            // since the person is here to answer the pinentry now.
            let raw = match this.raw_for(&draft, built).await {
                Ok(raw) => raw,
                Err(problem) => return this.hand_back(draft, Some(&problem), notices).await,
            };
            let (outbox, kept) = (this.core.outbox(), draft.clone());
            let item = off_thread(move || queued(&kept, raw, at)).await;
            let _posting = this.posting.begin();
            drop(storing);
            let posted = match item {
                Ok(item) => {
                    this.core
                        .call(async move { outbox.schedule(item).await })
                        .await
                }
                Err(problem) => Ok(Posted::Refused(problem)),
            };
            let problem = match posted {
                Ok(Posted::Refused(problem)) => problem,
                Ok(_) => {
                    this.core.poke(draft.account_id);
                    this.notices.outbox_changed();
                    return notices.toast(&fill(
                        &gettext("Will send {when}"),
                        &[("when", &future_date(at, chrono::Local::now()))],
                    ));
                }
                Err(err) => err.to_string(),
            };
            let said = fill(&gettext("Not scheduled: {reason}"), &[("reason", &problem)]);
            this.hand_back(draft, Some(&said), notices).await;
        };
        self.clock.spawn(work.boxed_local());
    }

    /// Checks for due messages every half minute. Anything that fell due
    /// while Penguin Mail was not running goes out on the first check.
    pub fn start_scheduler(self: &Rc<Self>) {
        let (weak, clock) = (Rc::downgrade(self), Rc::clone(&self.clock));
        let ticking = async move {
            loop {
                clock.sleep(SCHEDULER_INTERVAL).await;
                let Some(this) = weak.upgrade() else {
                    return;
                };
                this.send_due();
            }
        };
        self.clock.spawn(ticking.boxed_local());
    }

    /// Empties the outbox as far as Gmail will let it, and brings back the
    /// conversations whose reminder is due.
    pub fn send_due(self: &Rc<Self>) {
        if self.scheduler_running.replace(true) {
            return;
        }
        let this = Rc::clone(self);
        let work = async move {
            let outbox = this.core.outbox();
            let drained = this
                .core
                .call(async move { outbox.send_due(now_millis()).await })
                .await;
            match drained {
                Ok(drained) => this.drained(&drained, Vec::new()).await,
                Err(err) => {
                    tracing::warn!(error = %err, "the outbox could not be emptied; will retry");
                }
            }
            if this.return_reminders().await {
                this.notices.outbox_changed();
            }
            this.scheduler_running.set(false);
        };
        self.clock.spawn(work.boxed_local());
    }

    /// Tries the outbox again without waiting out the rest of an interval,
    /// which is what the network coming back calls for.
    pub fn wake_outbox(self: &Rc<Self>) {
        let this = Rc::clone(self);
        let work = async move {
            let outbox = this.core.outbox();
            if let Err(err) = this.core.call(async move { outbox.try_now().await }).await {
                return tracing::warn!(error = %err, "could not bring the outbox forward");
            }
            this.send_due();
        };
        self.clock.spawn(work.boxed_local());
    }

    /// Puts conversations whose reminder is due back in the inbox, unread,
    /// and announces them. Returns whether any came back.
    async fn return_reminders(&self) -> bool {
        let actions = self.core.actions();
        let returned = match self
            .core
            .call(async move { actions.return_due(now_millis()).await })
            .await
        {
            Ok(returned) => returned,
            Err(err) => {
                tracing::warn!(error = %err, "could not read the reminders that are due");
                return false;
            }
        };
        let newest: Vec<MessageMeta> = returned.iter().filter_map(|r| r.newest.clone()).collect();
        if !newest.is_empty() {
            self.notices.reminders_returned(newest);
        }
        !returned.is_empty()
    }
}

/// What the composer built of `draft`, or the same built here for a
/// message that came from somewhere else, such as the assistant.
fn prepared(
    draft: &Draft,
    built: Option<Built>,
    date_secs: i64,
    message_id: &str,
) -> Result<Built, String> {
    match built {
        Some(built) => Ok(built),
        None => build(draft, date_secs, message_id),
    }
}

/// What the composer reopens, as the draft written down.
fn composer_of(draft: &Draft) -> String {
    serde_json::to_string(draft).unwrap_or_default()
}

/// [`queued`] for a message that goes out now or after its Undo delay. An
/// encrypted one leaves what the composer reopens empty, so the text the
/// person asked to encrypt is not on disk in the clear while it waits.
fn queued_to_send(draft: &Draft, raw: Vec<u8>, send_at: i64) -> Queued {
    let mut item = queued(draft, raw, send_at);
    if draft.encrypt {
        item.composer = String::new();
    }
    item
}

/// A message for the outbox: the bytes that go out, and the draft the
/// composer reopens if the person wants to change it before it does.
fn queued(draft: &Draft, raw: Vec<u8>, send_at: i64) -> Queued {
    let recipients = draft
        .to
        .iter()
        .chain(&draft.cc)
        .map(|a| a.display().to_string())
        .collect::<Vec<_>>()
        .join(", ");
    Queued {
        account_id: draft.account_id,
        draft_id: draft.draft_id.clone(),
        thread_id: draft.thread_id.clone(),
        subject: draft.subject.clone(),
        recipients,
        send_at,
        raw: Some(raw),
        composer: composer_of(draft),
        ..Queued::default()
    }
}

/// A message by its subject, or by name when it has none.
fn named(subject: &str) -> String {
    if subject.is_empty() {
        return gettext("your message");
    }
    fill(&gettext("“{subject}”"), &[("subject", subject)])
}

#[cfg(test)]
mod tests;
