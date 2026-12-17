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
use mailrs_sync::{Posted, now_millis};

use crate::compose::{Built, Draft, SendWhen, build, build_protected, new_message_id, off_thread};
use crate::core::Core;
use crate::format::future_date;
use crate::protection::{self, Addressees, Standard};
use crate::unsubscribe::RequestSent;

/// How often the scheduler looks for messages that are due.
pub const SCHEDULER_INTERVAL: Duration = Duration::from_secs(30);

/// How long quitting waits for the messages still inside their Undo
/// delay to reach Gmail. Twenty seconds is far past a send that answers,
/// and a person who chose Quit should not watch the window much longer.
pub const QUIT_PATIENCE: Duration = Duration::from_secs(20);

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

/// A message waiting out its Undo Send delay. Nothing is stored until
/// the delay runs out, so it has no outbox row yet; this names it until
/// then.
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
    /// whichever runs first takes it. Cloning it for Undo cost a copy of
    /// every attachment on every send.
    held: RefCell<BTreeMap<HeldId, Held>>,
    next_held: Cell<u64>,
    scheduler_running: Cell<bool>,
}

/// A message inside its Undo delay: what it is, what the composer built
/// of it, and who hears what becomes of it.
struct Held {
    draft: Draft,
    built: Option<Built>,
    notices: Rc<dyn SendNotices>,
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
            scheduler_running: Cell::new(false),
        })
    }

    /// How many messages wait out their Undo delay. Quitting to restart
    /// waits for them.
    pub fn holding(&self) -> usize {
        self.held.borrow().len()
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
        if delay.is_zero() {
            return self.send_now(draft, built, notices);
        }
        let held = HeldId(self.next_held.get());
        self.next_held.set(held.0 + 1);
        let offering = Rc::clone(&notices);
        self.held.borrow_mut().insert(
            held,
            Held {
                draft,
                built,
                notices,
            },
        );
        if !offering.undo_offered(held, delay) {
            let taken = self.held.borrow_mut().remove(&held);
            if let Some(Held {
                draft,
                built,
                notices,
            }) = taken
            {
                self.send_now(draft, built, notices);
            }
            return;
        }
        // Nothing reaches the outbox until the delay runs out, so a
        // message being undone is still only a message in hand.
        let (this, wait) = (Rc::clone(self), self.clock.sleep(delay));
        self.clock.spawn(
            async move {
                wait.await;
                let taken = this.held.borrow_mut().remove(&held);
                if let Some(Held {
                    draft,
                    built,
                    notices,
                }) = taken
                {
                    this.send_now(draft, built, notices);
                }
            }
            .boxed_local(),
        );
    }

    /// Calls back a message inside its Undo delay and opens it again, in
    /// the window that sent it. False when it is no longer held: it went,
    /// or Undo ran already.
    pub fn undo(&self, held: HeldId) -> bool {
        let taken = self.held.borrow_mut().remove(&held);
        let Some(Held { draft, notices, .. }) = taken else {
            return false;
        };
        notices.reopen(draft, None);
        true
    }

    /// Hands every message still inside its Undo delay to the outbox now,
    /// for a quit or a restart that would otherwise drop them. Ends once
    /// each has gone or waits in the outbox, which sends it on the next
    /// run, or after [`QUIT_PATIENCE`], whichever comes first. An account
    /// that is not connected yet leaves its message waiting there too,
    /// rather than in a composer about to close.
    ///
    /// The answer holds the messages that could be neither sent, nor kept
    /// in the outbox, nor saved to Drafts. An app that goes anyway, as the
    /// GTK app does, lets them go; one that stays open hands them back to
    /// their composers with [`Unkept::hand_back`].
    pub fn flush_for_quit(self: &Rc<Self>) -> LocalBoxFuture<'static, Vec<Unkept>> {
        let held = std::mem::take(&mut *self.held.borrow_mut());
        if held.is_empty() {
            return async { Vec::new() }.boxed_local();
        }
        let leaving = futures::future::join_all(held.into_values().map(|held| {
            let Held {
                draft,
                built,
                notices,
            } = held;
            Rc::clone(self).leave(draft, built, notices)
        }));
        let patience = self.clock.sleep(QUIT_PATIENCE);
        async move {
            match futures::future::select(leaving.boxed_local(), patience).await {
                Either::Left((left, _)) => left.into_iter().flatten().collect(),
                Either::Right(_) => {
                    tracing::warn!("quitting before every held message reached Gmail");
                    Vec::new()
                }
            }
        }
        .boxed_local()
    }

    /// [`Sending::deliver`] for an app that is closing. The message is
    /// written to the outbox before Gmail hears of it, so a quit that
    /// stops waiting leaves it there for the next run rather than nowhere,
    /// and a message Gmail refuses stays there saying why. No composer
    /// opens: the window it would open in is going away.
    async fn leave(
        self: Rc<Self>,
        draft: Draft,
        built: Option<Built>,
        notices: Rc<dyn SendNotices>,
    ) -> Option<Unkept> {
        let raw = match self.raw_for(&draft, built).await {
            Ok(raw) => raw,
            Err(problem) => return self.keep_as_draft(draft, &problem, notices).await,
        };
        let (kept, at) = (draft.clone(), now_millis());
        let item = match off_thread(move || queued(&kept, raw, at)).await {
            Ok(item) => item,
            Err(problem) => return self.keep_as_draft(draft, &problem, notices).await,
        };
        let (outbox, copy) = (self.core.outbox(), item.clone());
        let written = self
            .core
            .write(move |c| mailrs_store::outbox::put(c, &copy))
            .await;
        let posted = match written {
            Ok(id) => {
                self.core
                    .call(async move { outbox.send_one(id).await })
                    .await
            }
            // The store will not write over a Send Later message the
            // server holds, and only `post` calls that hold back before
            // sending this one in its place.
            Err(_) => self.core.call(async move { outbox.post(item).await }).await,
        };
        let problem = self.heard(posted, &draft, notices.as_ref())?;
        if written.is_err() {
            return self.keep_as_draft(draft, &problem, notices).await;
        }
        // The outbox keeps a refused message and lists it with the
        // problem, for the person to open next time.
        self.notices.outbox_changed();
        tracing::warn!(%problem, "a message sent as the app quit waits in the outbox");
        None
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

    /// Sends at once, or puts the message in the outbox when it cannot go,
    /// and says so in the window.
    fn send_now(self: &Rc<Self>, draft: Draft, built: Option<Built>, notices: Rc<dyn SendNotices>) {
        if self.core.account(draft.account_id).is_none() {
            return notices.reopen(draft, Some(&not_connected()));
        }
        let this = Rc::clone(self);
        self.clock
            .spawn(this.deliver(draft, built, notices).boxed_local());
    }

    /// Builds the message and hands it to the outbox, which sends it or
    /// keeps it for another try.
    async fn deliver(
        self: Rc<Self>,
        draft: Draft,
        built: Option<Built>,
        notices: Rc<dyn SendNotices>,
    ) {
        let raw = match self.raw_for(&draft, built).await {
            Ok(raw) => raw,
            Err(problem) => return notices.reopen(draft, Some(&problem)),
        };
        let (outbox, kept, at) = (self.core.outbox(), draft.clone(), now_millis());
        // Writing the draft down encodes its files, so it happens on a
        // thread of its own, not the frontend's or the runtime.
        let item = match off_thread(move || queued(&kept, raw, at)).await {
            Ok(item) => item,
            Err(problem) => {
                let said = fill(&gettext("Not sent: {reason}"), &[("reason", &problem)]);
                return notices.reopen(draft, Some(&said));
            }
        };
        let posted = self.core.call(async move { outbox.post(item).await }).await;
        if let Some(problem) = self.heard(posted, &draft, notices.as_ref()) {
            let said = fill(&gettext("Not sent: {reason}"), &[("reason", &problem)]);
            notices.reopen(draft, Some(&said));
        }
    }

    /// Tells the window what the outbox did with `draft`, when it went or
    /// waits. A refusal comes back, for the caller to deal with.
    fn heard(
        &self,
        posted: anyhow::Result<Posted>,
        draft: &Draft,
        notices: &dyn SendNotices,
    ) -> Option<String> {
        match posted {
            Ok(Posted::Sent(_)) => {
                self.core.poke(draft.account_id);
                self.notices.outbox_changed();
                let sent = Sent {
                    went: Went::Now,
                    said: gettext("Message sent"),
                    account_id: draft.account_id,
                    recipients: crate::contacts::recipients_of(draft),
                };
                if !std::ptr::addr_eq(notices, Rc::as_ptr(&self.notices)) {
                    self.notices.sent_elsewhere(&sent);
                }
                notices.sent(sent);
                None
            }
            Ok(Posted::Waiting(_)) => {
                self.notices.outbox_changed();
                notices.toast(&gettext(
                    "Waiting in the Outbox. It goes out as soon as it can.",
                ));
                None
            }
            Ok(Posted::Refused(problem)) => Some(problem),
            Err(err) => Some(err.to_string()),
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
        let this = Rc::clone(self);
        let work = async move {
            // A scheduled message is signed now rather than at its hour,
            // since the person is here to answer the pinentry now.
            let raw = match this.raw_for(&draft, built).await {
                Ok(raw) => raw,
                Err(problem) => return notices.reopen(draft, Some(&problem)),
            };
            let (outbox, kept) = (this.core.outbox(), draft.clone());
            let posted = match off_thread(move || queued(&kept, raw, at)).await {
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
            notices.reopen(draft, Some(&said));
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
            let mut changed = match drained {
                Ok(drained) => {
                    for message in &drained.sent {
                        this.core.poke(message.account_id);
                    }
                    for message in &drained.sent {
                        this.notices.sent(Sent {
                            went: Went::Later,
                            said: fill(
                                &gettext("Sent {message}"),
                                &[("message", &named(&message.subject))],
                            ),
                            account_id: message.account_id,
                            recipients: crate::contacts::queued_recipients(message),
                        });
                    }
                    for message in &drained.stuck {
                        this.notices.toast(&fill(
                            &gettext("Still in the Outbox: {message}"),
                            &[("message", &named(&message.subject))],
                        ));
                    }
                    drained.changed
                }
                Err(err) => {
                    tracing::warn!(error = %err, "the outbox could not be emptied; will retry");
                    false
                }
            };
            if this.return_reminders().await {
                changed = true;
            }
            if changed {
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
        composer: serde_json::to_string(draft).unwrap_or_default(),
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
