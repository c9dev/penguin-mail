//! `PenguinMail` against the demo core, under each of its two owners: the
//! GTK app's main thread (here the test thread, running a `LocalPool` the
//! way GLib's main loop runs the app's futures) and a thread of its own.
//!
//! Every demo core sweeps the temporary folder for demo folders whose
//! process is gone, and on macOS, which has no `/proc`, it takes every
//! folder for gone, its neighbours' included. So the tests here hold
//! `DEMO` for as long as a core lives, as `client`'s own tests do.

use std::future::Future;
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use futures::executor::LocalPool;
use futures::future::{Either, LocalBoxFuture, select};
use futures::task::LocalSpawnExt;
use mailrs_client::core::Core;
use mailrs_domain::{AccountId, MailSet, Role, Target};
use mailrs_ffi::{EngineEvent, EngineListener, FfiError, PenguinMail, Spawner};
use mailrs_store::threads::{ThreadFilter, list_threads};
use mailrs_sync::{History, MailAction, MovedFrom, TriageAction};

static DEMO: Mutex<()> = Mutex::new(());

fn demo_lock() -> MutexGuard<'static, ()> {
    DEMO.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Clone, Copy, Debug)]
enum Mode {
    Hosted,
    Thread,
}

const BOTH: [Mode; 2] = [Mode::Hosted, Mode::Thread];

/// Hands each event to the test.
struct Listener(async_channel::Sender<EngineEvent>);

impl EngineListener for Listener {
    fn changed(&self, event: EngineEvent) {
        let _ = self.0.try_send(event);
    }
}

type Work = Box<dyn FnOnce() -> LocalBoxFuture<'static, ()> + Send>;

/// The app's spawner as GLib gives it: work handed over from any thread
/// runs as a local future on the main loop, here the test's `LocalPool`.
struct PoolSpawner(async_channel::Sender<Work>);

impl Spawner for PoolSpawner {
    fn spawn(&self, work: Work) {
        let _ = self.0.try_send(work);
    }
}

/// One owner of the demo core, with the events its listener heard.
struct Running {
    mail: Arc<PenguinMail>,
    /// The hosted owner's main loop. None on the own-thread owner.
    pool: Option<LocalPool>,
    events: async_channel::Receiver<EngineEvent>,
}

impl Running {
    fn open(mode: Mode) -> Running {
        let (heard, events) = async_channel::unbounded();
        let listener = Arc::new(Listener(heard));
        match mode {
            Mode::Thread => Running {
                mail: PenguinMail::open_on_own_thread(true, listener).expect("own thread opens"),
                pool: None,
                events,
            },
            Mode::Hosted => {
                let core = Core::open(true).expect("the demo opens");
                let pool = LocalPool::new();
                let spawner = pool.spawner();
                let (handed, work) = async_channel::unbounded::<Work>();
                let local = spawner.clone();
                spawner
                    .spawn_local(async move {
                        while let Ok(work) = work.recv().await {
                            let _ = local.spawn_local(work());
                        }
                    })
                    .unwrap();
                let mail =
                    PenguinMail::hosted(Rc::clone(&core), Arc::new(PoolSpawner(handed)), listener);
                forward_like_the_app(&spawner, &core, &mail);
                Running {
                    mail,
                    pool: Some(pool),
                    events,
                }
            }
        }
    }

    /// Waits for `future`, running the main loop meanwhile when there is
    /// one. Fails the test after `secs` rather than hang it.
    fn wait<F: Future>(&mut self, secs: u64, future: F) -> F::Output {
        let bounded = within(secs, future);
        let answer = match &mut self.pool {
            Some(pool) => pool.run_until(bounded),
            None => futures::executor::block_on(bounded),
        };
        answer.unwrap_or_else(|| panic!("nothing answered within {secs} s"))
    }

    /// Starts `call` on a thread of its own, as Swift's executor would
    /// run it, and gives back where its answer arrives.
    fn call<T, F>(&self, call: F) -> async_channel::Receiver<T>
    where
        T: Send + 'static,
        F: Future<Output = T> + Send + 'static,
    {
        let (answer, answered) = async_channel::bounded(1);
        std::thread::spawn(move || {
            let _ = answer.send_blocking(futures::executor::block_on(call));
        });
        answered
    }
}

/// The GTK app's own `core.events` and `core.started` readers, which hand
/// each event on to `ffi` too, so the two never share a receiver.
fn forward_like_the_app(
    spawner: &futures::executor::LocalSpawner,
    core: &Rc<Core>,
    mail: &Arc<PenguinMail>,
) {
    let (events, forward) = (core.events.clone(), Arc::clone(mail));
    spawner
        .spawn_local(async move {
            while let Ok(event) = events.recv().await {
                forward.forward(&event);
            }
        })
        .unwrap();
    let (started, forward) = (core.started.clone(), Arc::clone(mail));
    spawner
        .spawn_local(async move {
            while let Ok(account) = started.recv().await {
                forward.forward_started(account);
            }
        })
        .unwrap();
}

/// `future`'s answer, or None when `secs` pass first.
async fn within<F: Future>(secs: u64, future: F) -> Option<F::Output> {
    let (ring, rung) = async_channel::bounded::<()>(1);
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(secs));
        let _ = ring.send_blocking(());
    });
    let late = std::pin::pin!(rung.recv());
    match select(std::pin::pin!(future), late).await {
        Either::Left((answer, _)) => Some(answer),
        Either::Right(_) => None,
    }
}

/// The demo folders this process holds in the temporary folder.
fn demo_folders() -> Vec<std::path::PathBuf> {
    let mine = format!("penguin-mail-demo-{}-", std::process::id());
    std::fs::read_dir(std::env::temp_dir())
        .unwrap()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with(&mine))
        .map(|entry| entry.path())
        .collect()
}

#[test]
fn the_demo_opens_and_names_its_six_accounts() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        let accounts = running.wait(30, mail.accounts()).expect("the accounts");
        // Three sample Gmail accounts, then Fastmail, Outlook and a mail
        // server of the person's own.
        let named: Vec<(&str, &str)> = accounts
            .iter()
            .map(|account| (account.address.as_str(), account.provider.as_str()))
            .collect();
        assert_eq!(
            named,
            [
                ("dana.reyes@example.com", "Gmail"),
                ("dana@fernwood.example", "Gmail"),
                ("d.reyes@uni.example", "Gmail"),
                ("dana@fastmail.example", "Fastmail"),
                ("dana.reyes@outlook.com", "Outlook"),
                ("dana@reyes-home.example", "reyes-home.example"),
            ],
            "{mode:?}"
        );
    }
}

#[test]
fn an_event_reaches_the_listener() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        let archived = running.wait(30, mail.on_owner(archive_one)).unwrap();
        let (account, thread) = archived.expect("an inbox thread to archive");
        let (events, wanted) = (running.events.clone(), thread.clone());
        let heard = running.wait(30, async move {
            while let Ok(event) = events.recv().await {
                if let EngineEvent::ThreadsChanged {
                    account: changed,
                    thread_ids,
                } = &event
                    && *changed == account
                    && thread_ids.contains(&wanted)
                {
                    return Some(event);
                }
            }
            None
        });
        assert!(heard.is_some(), "{mode:?}: no ThreadsChanged for {thread}");
    }
}

/// Archives the first inbox thread of the first account, and names it.
fn archive_one(core: Rc<Core>) -> LocalBoxFuture<'static, Option<(AccountId, String)>> {
    Box::pin(async move {
        let rows = core
            .read(|c| {
                let first = mailrs_store::accounts::list_accounts(c)?[0].id;
                let inbox = ThreadFilter::account(first, MailSet::Role(Role::Inbox));
                list_threads(c, &inbox, 0, 1)
            })
            .await
            .ok()?;
        let row = rows.into_iter().next()?;
        let outcome = core
            .act(
                vec![Target::thread(row.account_id, row.id.clone())],
                MailAction::Triage(TriageAction::Archive),
                History::Record,
                MovedFrom::nowhere(),
            )
            .await;
        assert!(outcome.failed.is_empty(), "{:?}", outcome.failed);
        Some((row.account_id, row.id))
    })
}

#[test]
fn a_call_after_close_fails_with_closed() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        mail.close();
        let answer = running.wait(30, mail.accounts());
        assert!(
            matches!(answer, Err(FfiError::Closed)),
            "{mode:?}: {answer:?}"
        );
    }
}

#[test]
fn a_call_in_flight_when_the_owner_goes_ends_with_closed() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let answered = start_a_call_that_never_answers(&mut running);
        running.mail.close();
        let answer = running.wait(30, answered.recv()).unwrap();
        assert!(
            matches!(answer, Err(FfiError::Closed)),
            "{mode:?}: {answer:?}"
        );
    }
    // The hosted owner's main loop can also end under a call, as when the
    // app quits.
    let mut running = Running::open(Mode::Hosted);
    let answered = start_a_call_that_never_answers(&mut running);
    drop(running.pool.take());
    let answer = running.wait(30, answered.recv()).unwrap();
    assert!(matches!(answer, Err(FfiError::Closed)), "{answer:?}");
}

/// Starts a call whose job never answers, and comes back once the job
/// runs on the owner.
fn start_a_call_that_never_answers(
    running: &mut Running,
) -> async_channel::Receiver<Result<(), FfiError>> {
    let (began, begun) = async_channel::bounded::<()>(1);
    let mail = Arc::clone(&running.mail);
    let answered = running.call(async move {
        mail.on_owner(move |_core| -> LocalBoxFuture<'static, ()> {
            Box::pin(async move {
                let _ = began.send(()).await;
                futures::future::pending::<()>().await;
            })
        })
        .await
    });
    running.wait(30, begun.recv()).unwrap();
    answered
}

/// Keeps every piece of work it gets and never runs it, as GLib keeps
/// what `invoke` queued after its main loop quit.
#[derive(Default)]
struct HoldingSpawner(Mutex<Vec<Work>>);

impl Spawner for HoldingSpawner {
    fn spawn(&self, work: Work) {
        self.0.lock().unwrap().push(work);
    }
}

#[test]
fn closing_ends_a_call_whose_work_the_main_loop_never_ran() {
    let _demo = demo_lock();
    let core = Core::open(true).expect("the demo opens");
    let spawner = Arc::new(HoldingSpawner::default());
    let (heard, _events) = async_channel::unbounded();
    let mail = PenguinMail::hosted(
        Rc::clone(&core),
        Arc::clone(&spawner) as Arc<dyn Spawner>,
        Arc::new(Listener(heard)),
    );
    let queued = || spawner.0.lock().unwrap().len();
    let before = queued();
    let (answer, answered) = async_channel::bounded(1);
    let caller = Arc::clone(&mail);
    std::thread::spawn(move || {
        let _ = answer.send_blocking(futures::executor::block_on(caller.accounts()));
    });
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    while queued() == before {
        assert!(
            std::time::Instant::now() < deadline,
            "the call never queued"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    mail.close();
    let answer = futures::executor::block_on(within(30, answered.recv()))
        .expect("the call ends after close")
        .unwrap();
    assert!(matches!(answer, Err(FfiError::Closed)), "{answer:?}");
}

/// The demo takes no sync lock, so this shows what the lock rides on:
/// the core, with its folder, is torn down before the drop returns, and
/// a new one opens after it.
#[test]
fn dropping_the_handle_tears_the_core_down_before_it_returns() {
    let _demo = demo_lock();
    let mut running = Running::open(Mode::Thread);
    let mail = Arc::clone(&running.mail);
    running.wait(30, mail.accounts()).unwrap();
    drop(mail);
    assert_eq!(demo_folders().len(), 1);
    drop(running);
    // The core, with its folder and, outside the demo, its sync lock, goes
    // with the owner before the drop returns.
    assert_eq!(demo_folders(), Vec::<std::path::PathBuf>::new());
    let mut again = Running::open(Mode::Thread);
    let mail = Arc::clone(&again.mail);
    assert_eq!(again.wait(30, mail.accounts()).unwrap().len(), 6);
}
