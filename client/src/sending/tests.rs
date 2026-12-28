//! Sending against the demo core, with a clock the test moves by hand
//! and a window that writes down what it was told.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::{Arc, MutexGuard, PoisonError};
use std::time::Duration;

use futures::channel::oneshot;
use futures::executor::LocalPool;
use futures::future::{FutureExt, LocalBoxFuture};
use futures::task::LocalSpawnExt;
use mailrs_domain::{AccountId, Address, MessageMeta};
use mailrs_store::outbox::Queued;
use mailrs_sync::fake::FakeGmail;
use mailrs_sync::now_millis;

use super::{
    Clock, HeldId, SendNotices, SendSettings, Sending, Sent, Signature, Went, prepared,
    queued_to_send,
};
use crate::compose::{Built, Draft, SendWhen};
use crate::core::Core;
// Each test opens a demo core of its own, and takes turns with the
// core's own tests that do.
use crate::core::tests::DEMO;

/// Time that moves only when the test says so. Work spawned on it runs
/// on the test's own pool.
struct HandClock {
    now: Cell<Duration>,
    sleepers: RefCell<Vec<(Duration, oneshot::Sender<()>)>>,
    spawner: futures::executor::LocalSpawner,
}

impl HandClock {
    fn advance(&self, by: Duration) {
        let now = self.now.get() + by;
        self.now.set(now);
        let sleepers = std::mem::take(&mut *self.sleepers.borrow_mut());
        let (due, later): (Vec<_>, Vec<_>) = sleepers.into_iter().partition(|(at, _)| *at <= now);
        *self.sleepers.borrow_mut() = later;
        for (_, wake) in due {
            let _ = wake.send(());
        }
    }
}

impl Clock for HandClock {
    fn sleep(&self, d: Duration) -> LocalBoxFuture<'static, ()> {
        let (wake, woken) = oneshot::channel();
        self.sleepers.borrow_mut().push((self.now.get() + d, wake));
        async move {
            let _ = woken.await;
        }
        .boxed_local()
    }

    fn spawn(&self, work: LocalBoxFuture<'static, ()>) {
        self.spawner.spawn_local(work).expect("the pool is running");
    }
}

/// The person's Undo Send delay, and no signature to add.
struct Delay(Duration);

impl SendSettings for Delay {
    fn tasks_enabled(&self) -> bool {
        true
    }

    fn undo_delay(&self) -> Duration {
        self.0
    }

    fn signed(&self, draft: Draft) -> Draft {
        draft
    }
}

/// What the window was told, in order.
#[derive(Debug, Clone, PartialEq)]
enum Told {
    UndoOffered(HeldId, Duration),
    Reopened(String, Option<String>),
    Sent(Went, AccountId),
    SentElsewhere(Went, AccountId),
    Toast(String),
    OutboxChanged,
    Reminders(usize),
    /// The titles of the tasks a reply ticked.
    Ticked(Vec<String>),
}

#[derive(Default)]
struct Window {
    told: RefCell<Vec<Told>>,
}

impl Window {
    fn told(&self) -> Vec<Told> {
        self.told.borrow().clone()
    }

    fn sent(&self) -> Vec<Went> {
        self.told()
            .into_iter()
            .filter_map(|told| match told {
                Told::Sent(went, _) => Some(went),
                _ => None,
            })
            .collect()
    }

    fn offered(&self) -> Vec<HeldId> {
        self.told()
            .into_iter()
            .filter_map(|told| match told {
                Told::UndoOffered(held, _) => Some(held),
                _ => None,
            })
            .collect()
    }
}

impl SendNotices for Window {
    fn undo_offered(&self, held: HeldId, delay: Duration) -> bool {
        self.told.borrow_mut().push(Told::UndoOffered(held, delay));
        true
    }

    fn reopen(&self, draft: Draft, problem: Option<&str>) {
        self.told
            .borrow_mut()
            .push(Told::Reopened(draft.subject, problem.map(str::to_string)));
    }

    fn sent(&self, sent: Sent) {
        self.told
            .borrow_mut()
            .push(Told::Sent(sent.went, sent.account_id));
    }

    fn sent_elsewhere(&self, sent: &Sent) {
        self.told
            .borrow_mut()
            .push(Told::SentElsewhere(sent.went, sent.account_id));
    }

    fn toast(&self, text: &str) {
        self.told.borrow_mut().push(Told::Toast(text.to_string()));
    }

    fn outbox_changed(&self) {
        self.told.borrow_mut().push(Told::OutboxChanged);
    }

    fn reminders_returned(&self, newest: Vec<MessageMeta>) {
        self.told.borrow_mut().push(Told::Reminders(newest.len()));
    }

    fn tasks_answered(&self, done: Vec<crate::tasks::Done>) {
        let titles = done.into_iter().map(|(task, _)| task.title).collect();
        self.told.borrow_mut().push(Told::Ticked(titles));
    }
}

struct Rig {
    sending: Rc<Sending>,
    clock: Rc<HandClock>,
    window: Rc<Window>,
    pool: RefCell<LocalPool>,
    gmail: Arc<FakeGmail>,
    account: AccountId,
    email: String,
    core: Rc<Core>,
    _demo: MutexGuard<'static, ()>,
}

impl Rig {
    fn new(delay: Duration) -> Rig {
        let demo = DEMO.lock().unwrap_or_else(PoisonError::into_inner);
        let core = Core::open(true).expect("the demo core opens");
        let accounts =
            futures::executor::block_on(core.read(mailrs_store::accounts::list_accounts))
                .expect("the demo lists its accounts");
        let (account, email, gmail) = accounts
            .iter()
            .find_map(|a| Some((a.id, a.email.clone(), core.demo_gmail(a.id)?)))
            .expect("the demo has a Gmail account");
        for _ in 0..400 {
            if core.account(account).is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        assert!(core.account(account).is_some(), "the account never started");
        let pool = LocalPool::new();
        let clock = Rc::new(HandClock {
            now: Cell::new(Duration::ZERO),
            sleepers: RefCell::default(),
            spawner: pool.spawner(),
        });
        let window = Rc::new(Window::default());
        let sending = Sending::new(
            Rc::clone(&core),
            Rc::clone(&clock) as Rc<dyn Clock>,
            Rc::new(Delay(delay)),
            Rc::clone(&window) as Rc<dyn SendNotices>,
        );
        Rig {
            sending,
            clock,
            window,
            pool: RefCell::new(pool),
            gmail,
            account,
            email,
            core,
            _demo: demo,
        }
    }

    fn draft(&self, subject: &str) -> Draft {
        let mut draft = Draft::new(
            self.account,
            Address {
                name: None,
                email: self.email.clone(),
            },
        );
        draft.to = vec![Address {
            name: None,
            email: "ann@example.com".into(),
        }];
        draft.subject = subject.into();
        draft.markdown = "Hello".into();
        draft
    }

    /// Messages Gmail has taken to send.
    fn gone_out(&self) -> usize {
        self.gmail.with(|state| state.sent.len())
    }

    /// The outbox's rows for the message with `subject`. The demo keeps
    /// samples of its own there.
    fn outbox(&self, subject: &str) -> Vec<Queued> {
        let rows = futures::executor::block_on(self.core.read(mailrs_store::outbox::list))
            .expect("the outbox reads");
        rows.into_iter()
            .filter(|row| row.subject == subject)
            .collect()
    }

    /// Runs what is ready, waiting on the engine's thread in between,
    /// until `done` holds.
    fn until(&self, what: &str, done: impl Fn(&Rig) -> bool) {
        for _ in 0..1_000 {
            self.pool.borrow_mut().run_until_stalled();
            if done(self) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("never: {what}; told {:?}", self.window.told());
    }

    /// Runs what is ready for a while, for a check that nothing happens.
    fn idle(&self) {
        for _ in 0..20 {
            self.pool.borrow_mut().run_until_stalled();
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

#[test]
fn a_send_waits_out_the_undo_delay_then_reaches_the_outbox() {
    let rig = Rig::new(Duration::from_secs(5));
    rig.sending
        .send(rig.draft("Lunch"), SendWhen::Now, Signature::AsWritten);
    rig.until("Undo is offered", |rig| rig.window.offered().len() == 1);
    assert_eq!(rig.sending.holding(), 1);
    rig.clock.advance(Duration::from_secs(4));
    rig.idle();
    assert_eq!(rig.gone_out(), 0, "still inside the delay");
    assert!(rig.window.sent().is_empty());
    rig.clock.advance(Duration::from_secs(1));
    rig.until("the message goes out", |rig| rig.gone_out() == 1);
    rig.until("the window hears", |rig| rig.window.sent() == [Went::Now]);
    assert_eq!(rig.sending.holding(), 0);
    assert!(rig.window.told().contains(&Told::OutboxChanged));
    assert!(
        !rig.window
            .told()
            .iter()
            .any(|told| matches!(told, Told::SentElsewhere(..))),
        "the window's own send is not another window's"
    );
}

#[test]
fn a_send_for_another_window_is_told_there_and_the_outbox_here() {
    let rig = Rig::new(Duration::from_secs(5));
    let native = Rc::new(Window::default());
    rig.sending.send_for(
        rig.draft("Native"),
        SendWhen::Now,
        Signature::AsWritten,
        Rc::clone(&native) as Rc<dyn SendNotices>,
    );
    rig.until("Undo offered in the sending window", |_| {
        native.offered().len() == 1
    });
    assert!(rig.sending.undo(native.offered()[0]));
    rig.until("the sending window reopens it", |_| {
        native
            .told()
            .contains(&Told::Reopened("Native".into(), None))
    });
    rig.sending.send_for(
        rig.draft("Native"),
        SendWhen::Now,
        Signature::AsWritten,
        Rc::clone(&native) as Rc<dyn SendNotices>,
    );
    rig.until("Undo is offered again", |_| native.offered().len() == 2);
    rig.clock.advance(Duration::from_secs(5));
    rig.until("the sending window hears it went", |_| {
        native.sent() == [Went::Now]
    });
    assert!(
        !native.told().contains(&Told::OutboxChanged),
        "the outbox lists are the app's"
    );
    assert_eq!(
        rig.window.told(),
        [
            Told::OutboxChanged,
            Told::OutboxChanged,
            Told::SentElsewhere(Went::Now, rig.account)
        ],
        "the app's window hears that its outbox lists changed, at the Undo \
         and at the send, and that another window's message went"
    );
}

#[test]
fn undo_inside_the_delay_sends_nothing() {
    let rig = Rig::new(Duration::from_secs(5));
    rig.sending
        .send(rig.draft("Oops"), SendWhen::Now, Signature::AsWritten);
    rig.until("one Undo offered", |rig| rig.window.offered().len() == 1);
    let held = rig.window.offered()[0];
    rig.clock.advance(Duration::from_secs(2));
    assert!(rig.sending.undo(held), "the message was still in hand");
    assert!(!rig.sending.undo(held), "a second Undo has nothing to take");
    rig.until("the composer comes back without a complaint", |rig| {
        rig.window
            .told()
            .contains(&Told::Reopened("Oops".into(), None))
    });
    rig.clock.advance(Duration::from_secs(10));
    rig.idle();
    assert_eq!(rig.gone_out(), 0);
    assert!(rig.window.sent().is_empty());
    assert!(rig.outbox("Oops").is_empty());
    assert_eq!(rig.sending.holding(), 0);
}

#[test]
fn a_message_that_cannot_be_built_comes_back_at_once() {
    // No gpg, so signing fails the same way on every computer.
    crate::core::WITHOUT_ENGINES.set(true);
    let rig = Rig::new(Duration::from_secs(5));
    crate::core::WITHOUT_ENGINES.set(false);
    let mut draft = rig.draft("Unsigned");
    draft.sign = true;
    rig.sending.send(draft, SendWhen::Now, Signature::AsWritten);
    rig.until("the composer comes back, saying why", |rig| {
        rig.window
            .told()
            .iter()
            .any(|told| matches!(told, Told::Reopened(_, Some(_))))
    });
    assert!(rig.window.offered().is_empty(), "there is nothing to undo");
    assert!(rig.outbox("Unsigned").is_empty());
    assert_eq!(rig.sending.holding(), 0);
}

#[test]
fn undo_says_so_when_the_message_is_already_being_sent() {
    let rig = Rig::new(Duration::from_secs(5));
    rig.sending
        .send(rig.draft("Racing"), SendWhen::Now, Signature::AsWritten);
    rig.until("Undo is offered", |rig| rig.window.offered().len() == 1);
    // Another pass over the outbox takes the message before Undo does.
    let outbox = rig.core.outbox();
    futures::executor::block_on(
        rig.core
            .call(async move { outbox.send_all_now(now_millis()).await }),
    )
    .expect("the pass runs");
    assert_eq!(rig.gone_out(), 1);
    assert!(rig.sending.undo(rig.window.offered()[0]));
    rig.until("the window says it is too late", |rig| {
        rig.window
            .told()
            .contains(&Told::Toast("Too late to undo. It is already being sent.".into()))
    });
    assert!(
        !rig.window
            .told()
            .iter()
            .any(|told| matches!(told, Told::Reopened(..))),
        "a message that went does not come back to be sent twice"
    );
}

#[test]
fn quit_inside_the_delay_sends_at_once() {
    let rig = Rig::new(Duration::from_secs(5));
    rig.sending.send(
        rig.draft("Before I go"),
        SendWhen::Now,
        Signature::AsWritten,
    );
    rig.until("Undo is offered", |rig| rig.window.offered().len() == 1);
    rig.clock.advance(Duration::from_secs(1));
    let flushed = Rc::new(Cell::new(false));
    let done = Rc::clone(&flushed);
    let flush = rig.sending.flush_for_quit();
    rig.pool
        .borrow()
        .spawner()
        .spawn_local(async move {
            flush.await;
            done.set(true);
        })
        .unwrap();
    rig.until("the flush ends", |_| flushed.get());
    assert_eq!(rig.gone_out(), 1, "the held message went before quitting");
    assert_eq!(rig.window.sent(), [Went::Now]);
    assert_eq!(rig.sending.holding(), 0);
    // The delay running out later finds nothing left to send.
    rig.clock.advance(Duration::from_secs(10));
    rig.idle();
    assert_eq!(rig.gone_out(), 1);
}

#[test]
fn quitting_sends_what_came_due_with_nothing_to_undo() {
    let rig = Rig::new(Duration::from_secs(5));
    // Its hour has passed, and no pass over the outbox has run since.
    rig.sending.send(
        rig.draft("Due already"),
        SendWhen::At(mailrs_sync::now_millis() - 1000),
        Signature::AsWritten,
    );
    rig.until("it is scheduled", |rig| !rig.outbox("Due already").is_empty());
    rig.idle();
    assert_eq!((rig.sending.holding(), rig.gone_out()), (0, 0));
    let flushed = rig.quit();
    rig.until("the flush ends", |_| flushed.get());
    assert_eq!(rig.gone_out(), 1, "it went before quitting");
}

impl Rig {
    /// Starts the quit's flush, and gives back whether it has ended.
    fn quit(&self) -> Rc<Cell<bool>> {
        let flushed = Rc::new(Cell::new(false));
        let (done, flush) = (Rc::clone(&flushed), self.sending.flush_for_quit());
        self.pool
            .borrow()
            .spawner()
            .spawn_local(async move {
                flush.await;
                done.set(true);
            })
            .unwrap();
        flushed
    }
}

#[test]
fn quitting_waits_a_while_for_a_message_handed_back_to_the_server() {
    let rig = Rig::new(Duration::from_secs(5));
    // No server holds this id, so the answer is that it stays here.
    rig.sending.hold_unchanged(i64::MAX);
    assert_eq!(rig.sending.posting.running.get(), 1);
    let flushed = rig.quit();
    rig.until("the flush ends", |_| flushed.get());
    let told = rig.window.told();
    assert!(matches!(told[..], [Told::Toast(_), Told::OutboxChanged]), "{told:?}");
    // One that hangs does not keep the app open.
    let _hanging = rig.sending.posting.begin();
    let flushed = rig.quit();
    rig.idle();
    assert!(!flushed.get());
    rig.clock.advance(super::QUIT_PATIENCE);
    rig.until("the quit stops waiting", |_| flushed.get());
}

#[test]
fn a_send_refused_while_quitting_waits_in_the_outbox_instead_of_a_composer() {
    let rig = Rig::new(Duration::from_secs(5));
    rig.sending
        .send(rig.draft("Refused"), SendWhen::Now, Signature::AsWritten);
    rig.until("Undo is offered", |rig| rig.window.offered().len() == 1);
    rig.gmail.fail_call(
        "users.messages.send",
        0,
        mailrs_gmail::GmailError::Http {
            status: 400,
            body: "no".into(),
        },
    );
    let flushed = rig.quit();
    rig.until("the flush ends", |_| flushed.get());
    assert!(
        !rig.window
            .told()
            .iter()
            .any(|told| matches!(told, Told::Reopened(..))),
        "no composer opens on an app that is closing: {:?}",
        rig.window.told()
    );
    let kept = rig.outbox("Refused");
    assert_eq!(kept.len(), 1, "the message waits in the outbox");
    assert!(kept[0].problem.is_some(), "saying why it did not go");
    assert_eq!(rig.gone_out(), 0);
}

#[test]
fn quitting_stops_waiting_on_a_send_that_hangs_and_keeps_the_message() {
    let rig = Rig::new(Duration::from_secs(5));
    rig.sending
        .send(rig.draft("Slow"), SendWhen::Now, Signature::AsWritten);
    rig.until("Undo is offered", |rig| rig.window.offered().len() == 1);
    let mut hanging = rig.gmail.hold("users.messages.send");
    let flushed = rig.quit();
    let mut reached = false;
    for _ in 0..1_000 {
        rig.pool.borrow_mut().run_until_stalled();
        if hanging.entered().now_or_never().is_some() {
            reached = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        reached,
        "the send never reached Gmail: {:?}",
        rig.window.told()
    );
    rig.idle();
    assert!(!flushed.get(), "the quit waits for the send a while");
    rig.clock.advance(super::QUIT_PATIENCE);
    rig.until("the quit stops waiting", |_| flushed.get());
    let kept = rig.outbox("Slow");
    assert_eq!(
        kept.len(),
        1,
        "the next run finds the message in the outbox"
    );
    assert_eq!(
        kept[0].attempts, 1,
        "the try counts, so the next run looks in Sent before sending it again"
    );
    hanging.release();
}

#[test]
fn a_message_that_cannot_be_built_while_quitting_is_kept_as_a_draft() {
    // No gpg, so signing fails the same way on every computer and nothing
    // runs the person's own keyring.
    crate::core::WITHOUT_ENGINES.set(true);
    let rig = Rig::new(Duration::from_secs(5));
    crate::core::WITHOUT_ENGINES.set(false);
    let mut draft = rig.draft("Unsigned");
    draft.sign = true;
    // The quit comes while the message is still being built.
    rig.sending.send(draft, SendWhen::Now, Signature::AsWritten);
    let flushed = rig.quit();
    rig.until("the flush ends", |_| flushed.get());
    assert!(
        !rig.window
            .told()
            .iter()
            .any(|told| matches!(told, Told::Reopened(..))),
        "no composer opens on an app that is closing: {:?}",
        rig.window.told()
    );
    assert_eq!(rig.gone_out(), 0);
    assert!(rig.outbox("Unsigned").is_empty());
    let saved = rig.gmail.with(|state| {
        state
            .drafts
            .values()
            .filter(|raw| String::from_utf8_lossy(raw).contains("Subject: Unsigned"))
            .count()
    });
    assert_eq!(saved, 1, "the message waits in Drafts");
}

#[test]
fn a_message_that_cannot_be_kept_while_quitting_is_handed_back() {
    // As above, but Drafts refuses it too: the words would be lost, so the
    // quit gets the message back for a window that stays open to show.
    crate::core::WITHOUT_ENGINES.set(true);
    let rig = Rig::new(Duration::from_secs(5));
    crate::core::WITHOUT_ENGINES.set(false);
    let mut draft = rig.draft("Lost");
    draft.sign = true;
    rig.sending.send(draft, SendWhen::Now, Signature::AsWritten);
    rig.gmail.fail_call(
        "users.drafts.create",
        0,
        mailrs_gmail::GmailError::Http {
            status: 500,
            body: "no".into(),
        },
    );
    let handed = Rc::new(RefCell::new(Vec::new()));
    let (flush, into) = (rig.sending.flush_for_quit(), Rc::clone(&handed));
    rig.pool
        .borrow()
        .spawner()
        .spawn_local(async move { *into.borrow_mut() = flush.await })
        .unwrap();
    rig.until("the flush ends", |_| !handed.borrow().is_empty());
    let handed = handed.borrow();
    let [lost] = &handed[..] else {
        panic!("one message handed back: {}", handed.len());
    };
    assert_eq!(lost.draft().subject, "Lost");
    assert!(!lost.problem().is_empty(), "saying why");
    assert!(rig.outbox("Lost").is_empty());
}

#[test]
fn a_reply_that_goes_out_ticks_the_task_that_waited_for_it() {
    let rig = Rig::new(Duration::ZERO);
    let account = rig.account;
    futures::executor::block_on(rig.core.write(move |c| {
        let list = mailrs_store::tasks::lists(c)?[0].id;
        let mut task = mailrs_store::tasks::Task::new(list, "Answer Ann", 0);
        task.done_on_reply = true;
        task.link = Some(mailrs_store::tasks::Link {
            account_id: Some(account),
            thread_id: "thread-of-ann".into(),
            message_id: "message-of-ann".into(),
            from: Address {
                name: None,
                email: "ann@example.com".into(),
            },
            subject: "Lunch".into(),
            snippet: String::new(),
            sent_at: None,
            outgoing: false,
        });
        mailrs_store::tasks::save(c, &task)
    }))
    .expect("the task is written");
    let mut reply = rig.draft("Re: Lunch");
    reply.thread_id = Some("thread-of-ann".into());
    rig.sending.send(reply, SendWhen::Now, Signature::AsWritten);
    rig.until("the window hears of the tick", |rig| {
        rig.window
            .told()
            .contains(&Told::Ticked(vec!["Answer Ann".into()]))
    });
}

#[test]
fn send_later_schedules_and_the_scheduler_sends_when_due() {
    let rig = Rig::new(Duration::from_secs(5));
    let at = now_millis() + 300;
    rig.sending.send(
        rig.draft("Tomorrow"),
        SendWhen::At(at),
        Signature::AsWritten,
    );
    rig.until("it is scheduled", |rig| rig.outbox("Tomorrow").len() == 1);
    rig.until("the window says when", |rig| {
        rig.window
            .told()
            .iter()
            .any(|told| matches!(told, Told::Toast(_)))
    });
    assert!(
        rig.window.offered().is_empty(),
        "Send Later has no Undo delay"
    );
    assert_eq!(rig.gone_out(), 0);
    rig.sending.start_scheduler();
    rig.idle();
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(rig.gone_out(), 0, "the scheduler waits for its turn");
    rig.clock.advance(super::SCHEDULER_INTERVAL);
    rig.until("the due message goes out", |rig| {
        rig.window.sent() == [Went::Later]
    });
    rig.until("the outbox empties", |rig| {
        rig.outbox("Tomorrow").is_empty()
    });
}

#[test]
fn a_zero_delay_sends_at_once() {
    let rig = Rig::new(Duration::ZERO);
    rig.sending
        .send(rig.draft("Right away"), SendWhen::Now, Signature::AsWritten);
    rig.until("the message goes out", |rig| rig.gone_out() == 1);
    rig.until("the window hears", |rig| rig.window.sent() == [Went::Now]);
    assert!(rig.window.offered().is_empty());
    assert_eq!(rig.sending.holding(), 0);
}

fn plain_draft() -> Draft {
    let mut draft = Draft::new(
        1,
        Address {
            name: None,
            email: "dana@example.com".into(),
        },
    );
    draft.to = vec![Address {
        name: None,
        email: "ann@example.com".into(),
    }];
    draft
}

#[test]
fn bytes_the_composer_built_go_out_as_they_are() {
    let handed = Built::Message(b"the composer's own bytes".to_vec());
    assert_eq!(
        prepared(&plain_draft(), Some(handed.clone()), 0, "id@example.com"),
        Ok(handed)
    );
}

#[test]
fn a_message_nobody_built_is_built_here() {
    let Ok(Built::Message(raw)) = prepared(&plain_draft(), None, 0, "id@example.com") else {
        panic!("a plain draft builds whole");
    };
    assert!(
        String::from_utf8(raw)
            .unwrap()
            .contains("To: <ann@example.com>")
    );
}

#[test]
fn an_encrypted_message_on_its_way_leaves_its_text_off_the_row() {
    let mut encrypted = plain_draft();
    encrypted.subject = "Secret".into();
    encrypted.encrypt = true;
    assert_eq!(
        queued_to_send(&encrypted, Vec::new(), 0).composer,
        ""
    );
    assert!(
        queued_to_send(&plain_draft(), Vec::new(), 0)
            .composer
            .contains("dana@example.com")
    );
}

#[test]
fn a_message_stored_after_the_quit_gave_up_goes_when_the_app_stays() {
    let rig = Rig::new(Duration::from_secs(5));
    // A restart is under way and its flush has already taken what was held.
    rig.sending.quitting.set(true);
    rig.sending
        .send(rig.draft("Late"), SendWhen::Now, Signature::AsWritten);
    // `holding` counts a message still being written too.
    rig.until("it is held", |rig| {
        rig.sending.holding() == 1 && !rig.sending.is_storing()
    });
    // The restart failed, so the app is here to stay.
    rig.sending.quitting.set(false);
    rig.idle();
    rig.clock.advance(super::QUIT_PATIENCE);
    rig.until("it goes", |rig| rig.gone_out() == 1);
    assert_eq!(rig.sending.holding(), 0);
}
