//! `PenguinMail` against the demo core, on its own thread. See `common`
//! for how the tests run it.

use std::rc::Rc;
use std::sync::Arc;

use crate::common::{BOTH, Listener, Mode, Running, demo_folders, demo_lock, within};
use futures::FutureExt;
use futures::future::LocalBoxFuture;
use mailrs_client::core::Core;
use mailrs_domain::{AccountId, MailSet, Role, Target};
use mailrs_ffi::{EngineEvent, FfiError, PenguinMail};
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
}

/// The owner's thread stops on a panic. Every call then ends rather than
/// leave Swift waiting on a window that shows nothing.
#[test]
fn every_call_ends_with_closed_once_the_owner_panics() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let in_flight = start_a_call_that_never_answers(&mut running);
        let (held, holding) = async_channel::bounded::<()>(1);
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let mail = Arc::clone(&running.mail);
        let panicking = running.call(async move {
            mail.on_owner(move |_core| -> LocalBoxFuture<'static, ()> {
                let _ = held.try_send(());
                let _ = wait.recv();
                panic!("a panic on the owner, on purpose");
            })
            .await
        });
        running.wait(30, holding.recv()).unwrap();
        // The job above holds the owner's thread, so this one stays in the
        // queue. The first poll is what sends it there.
        let mail = Arc::clone(&running.mail);
        let mut queued = Box::pin(async move { mail.accounts().await.map(|_| ()) });
        assert!(queued.as_mut().now_or_never().is_none(), "{mode:?}");
        go.send(()).unwrap();
        let mail = Arc::clone(&running.mail);
        let answers = running.wait(60, async move {
            let panicking = within(10, panicking.recv()).await;
            let in_flight = within(10, in_flight.recv()).await;
            let queued = within(10, queued).await;
            let after = within(10, mail.accounts()).await;
            [
                panicking.map(Result::unwrap),
                in_flight.map(Result::unwrap),
                queued,
                after.map(|answer| answer.map(|_| ())),
            ]
        });
        assert!(
            answers
                .iter()
                .all(|answer| matches!(answer, Some(Err(FfiError::Closed)))),
            "{mode:?}: the panicking call, one in flight, one queued and one after: {answers:?}"
        );
    }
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
