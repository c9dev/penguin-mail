//! `PenguinMail` against the demo core, under each of its two owners. See
//! `common` for how the tests run them.

mod common;

use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{BOTH, Listener, Mode, Running, Work, demo_folders, demo_lock, within};
use futures::future::LocalBoxFuture;
use mailrs_client::core::Core;
use mailrs_client::settings::Settings;
use mailrs_domain::{AccountId, MailSet, Role, Target};
use mailrs_ffi::{EngineEvent, FfiError, PenguinMail, Spawner};
use mailrs_store::threads::{ThreadFilter, list_threads};
use mailrs_sync::{History, MailAction, MovedFrom, TriageAction};

#[test]
fn the_demo_opens_and_names_its_six_accounts() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        let accounts = running.wait(30, mail.accounts()).expect("the accounts");
        // Three sample Gmail accounts, then Fastmail, Outlook and a mail
        // server of the person's own, in the order they were added, which
        // the demo's settings leave alone.
        let named: Vec<&str> = accounts
            .iter()
            .map(|account| account.email.as_str())
            .collect();
        assert_eq!(
            named,
            [
                "dana.reyes@example.com",
                "dana@fernwood.example",
                "d.reyes@uni.example",
                "dana@fastmail.example",
                "dana.reyes@outlook.com",
                "dana@reyes-home.example",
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
    let pool = futures::executor::LocalPool::new();
    let sending = common::app_sending(
        &core,
        &pool.spawner(),
        &Rc::new(std::cell::RefCell::new(Settings::default())),
        &Rc::new(common::AppWindow::default()),
    );
    let mail = PenguinMail::hosted(
        Rc::clone(&core),
        common::app_settings(&core),
        sending,
        Arc::clone(&spawner) as Arc<dyn Spawner>,
    );
    mail.register_listener(Arc::new(Listener(heard)));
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

#[test]
fn a_hosted_core_drops_events_until_a_listener_registers() {
    let _demo = demo_lock();
    let core = Core::open(true).expect("the demo opens");
    let spawner = Arc::new(HoldingSpawner::default());
    let pool = futures::executor::LocalPool::new();
    let sending = common::app_sending(
        &core,
        &pool.spawner(),
        &Rc::new(std::cell::RefCell::new(Settings::default())),
        &Rc::new(common::AppWindow::default()),
    );
    let mail = PenguinMail::hosted(
        Rc::clone(&core),
        common::app_settings(&core),
        sending,
        Arc::clone(&spawner) as Arc<dyn Spawner>,
    );
    let (heard, events) = async_channel::unbounded();
    mail.forward_started(1);
    assert!(events.try_recv().is_err(), "nobody was listening yet");
    mail.register_listener(Arc::new(Listener(heard)));
    mail.forward_started(2);
    assert_eq!(
        events.try_recv().expect("the registered listener hears it"),
        EngineEvent::AccountStarted { account: 2 }
    );
}

/// Points the app's data and config folders at a folder of this test's own
/// for as long as it lives. The demo lock must be held, since the
/// environment is the whole process's.
struct RealFolder {
    root: std::path::PathBuf,
}

impl RealFolder {
    fn new(name: &str) -> RealFolder {
        let root = std::env::temp_dir().join(format!("penguin-mail-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("data")).unwrap();
        std::fs::create_dir_all(root.join("config")).unwrap();
        // Safe: the demo lock keeps every other test that reads the
        // environment out while this one holds the folder.
        unsafe {
            std::env::set_var("MAILRS_DATA_DIR", root.join("data"));
            std::env::set_var("MAILRS_CONFIG", root.join("config/config.toml"));
        }
        RealFolder { root }
    }
}

impl Drop for RealFolder {
    fn drop(&mut self) {
        unsafe {
            std::env::remove_var("MAILRS_DATA_DIR");
            std::env::remove_var("MAILRS_CONFIG");
        }
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[test]
fn own_thread_refuses_a_second_copy_on_the_same_folder() {
    let _demo = demo_lock();
    let _folder = RealFolder::new("second-copy");
    let (heard, _events) = async_channel::unbounded();
    let first = PenguinMail::open_on_own_thread(false, Arc::new(Listener(heard.clone())))
        .expect("the first copy opens");
    let second = PenguinMail::open_on_own_thread(false, Arc::new(Listener(heard)));
    match second {
        Err(FfiError::Failed { reason }) => assert!(
            reason.contains("Another copy of Penguin Mail"),
            "the refusal says why: {reason}"
        ),
        Err(other) => panic!("expected a refusal, got {other}"),
        Ok(_) => panic!("a second copy opened on the same folder"),
    }
    first.close();
}
