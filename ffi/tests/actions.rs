//! Mail actions and their Undo, as Swift asks for them, under both
//! owners. What each says and whether it leaves the list come from the
//! press plan the GTK window reads for the same press, so the tests ask
//! that plan rather than spell the words out.

mod common;

use std::rc::Rc;
use std::sync::Arc;

use common::list::{Shown, key};
use common::{BOTH, Running, change_settings, demo_lock};
use futures::future::LocalBoxFuture;
use mailrs_client::core::Core;
use mailrs_client::press::reach::Reach;
use mailrs_client::press::triage::Marks;
use mailrs_client::press::{self, Button, Press, Pressed, Scope, Step, words};
use mailrs_client::settings::Settings;
use mailrs_domain::Target;
use mailrs_domain::mailbox::keyword;
use mailrs_ffi::{
    ActOutcome, FfiError, MailCommand, MailboxKey, StandardBox, ThreadKey, ThreadRow,
};
use mailrs_sync::mailbox::Standard;
use mailrs_sync::{History, MailAction, Mailbox, MovedFrom, TriageAction};

fn unified(standard: StandardBox) -> MailboxKey {
    MailboxKey::Unified { standard }
}

/// What the GTK window's toast and move on would be for `button` pressed
/// on `rows`, listed in `mailbox`: the press plan, read on the owner with
/// the settings and accounts the window would read.
#[derive(Debug, PartialEq, Eq)]
struct Expected {
    toast: Option<String>,
    move_on: bool,
    undo: bool,
}

fn expected(
    running: &mut Running,
    button: Button,
    rows: Vec<ThreadRow>,
    mailbox: Mailbox,
) -> Expected {
    let mail = Arc::clone(&running.mail);
    running
        .wait(
            30,
            mail.on_owner(move |core: Rc<Core>| -> LocalBoxFuture<'static, Expected> {
                Box::pin(async move {
                    let settings = Settings::load(&Settings::path_for(core.demo_folder()));
                    let accounts = core
                        .read(mailrs_store::accounts::list_accounts)
                        .await
                        .unwrap();
                    let targets: Vec<Target> = rows
                        .iter()
                        .map(|row| Target {
                            account_id: row.account,
                            thread_id: row.thread_id.clone(),
                            message_id: row.message_id.clone(),
                        })
                        .collect();
                    let reached = press::reached(
                        &targets,
                        |id| accounts.iter().find(|a| a.id == id).cloned(),
                        |id| {
                            mailrs_client::offered::offers_for(
                                core.account(id).as_ref().map(|sync| sync.services()),
                            )
                        },
                    );
                    let plan = press::plan(Pressed {
                        press: Press::Button(button),
                        reach: Reach {
                            targets,
                            marks: Marks {
                                unread: rows.iter().any(|row| row.unread),
                                flagged: rows.iter().all(|row| row.flagged),
                            },
                            muted: false,
                            mailbox,
                        },
                        scope: Scope::Shown,
                        flag_color: settings.flag_color,
                        threaded: settings.threading,
                        accounts: reached,
                        lands: false,
                    });
                    let count = plan.targets.len();
                    let Step::Act {
                        action,
                        history,
                        move_on,
                        words: own,
                        said,
                    } = plan.step
                    else {
                        panic!("the press acts: {:?}", plan.step);
                    };
                    let toast = match history {
                        History::Record => {
                            own.or_else(|| words::done(&action, count, settings.threading))
                        }
                        History::Skip => said,
                    };
                    Expected {
                        toast,
                        move_on,
                        undo: history == History::Record,
                    }
                })
            }),
        )
        .unwrap()
}

fn got(outcome: &ActOutcome) -> Expected {
    Expected {
        toast: outcome.toast.clone(),
        move_on: outcome.move_on,
        undo: outcome.undo.is_some(),
    }
}

fn act(
    running: &mut Running,
    command: MailCommand,
    threads: Vec<ThreadKey>,
    from: MailboxKey,
) -> ActOutcome {
    let mail = Arc::clone(&running.mail);
    let answer = running.call(async move { mail.act(command, threads, from).await });
    running
        .wait(30, async move { answer.recv().await.unwrap() })
        .expect("the action starts")
}

fn undo(running: &mut Running, token: u64) -> Result<String, FfiError> {
    let mail = Arc::clone(&running.mail);
    let answer = running.call(async move { mail.undo(token).await });
    running.wait(30, async move { answer.recv().await.unwrap() })
}

fn opened(running: &mut Running, mailbox: MailboxKey) -> Shown {
    let mut shown = Shown::open(running);
    shown.list.show(mailbox);
    shown.until(running, "the first page", |s| s.set_rows() > 0);
    shown
}

#[test]
fn archive_from_the_inbox_says_archived_and_undo_brings_it_back() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mut shown = opened(&mut running, unified(StandardBox::Inbox));
        let row = shown.rows[0].clone();
        let archived = key(&row);
        let want = expected(
            &mut running,
            Button::Archive,
            vec![row],
            Mailbox::Unified(Standard::Inbox),
        );
        assert!(want.toast.is_some() && want.move_on, "{mode:?}: {want:?}");
        let outcome = act(
            &mut running,
            MailCommand::Archive,
            vec![archived.clone()],
            unified(StandardBox::Inbox),
        );
        assert_eq!(got(&outcome), want, "{mode:?}");
        shown.until(&mut running, "the archived row to go", |s| {
            !s.rows.iter().any(|row| key(row) == archived)
        });
        let token = outcome.undo.unwrap();
        let said = undo(&mut running, token).expect("the archive is undone");
        assert!(!said.is_empty(), "{mode:?}");
        shown.until(&mut running, "the row to come back", |s| {
            s.rows.iter().any(|row| key(row) == archived)
        });
        assert!(
            matches!(undo(&mut running, token), Err(FfiError::Failed { .. })),
            "{mode:?}: an Undo is used once"
        );
    }
}

#[test]
fn flag_does_not_leave_the_inbox() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mut shown = opened(&mut running, unified(StandardBox::Inbox));
        let row = shown
            .rows
            .iter()
            .find(|row| !row.flagged)
            .cloned()
            .expect("an unflagged row");
        let flagged = key(&row);
        let want = expected(
            &mut running,
            Button::ToggleStar,
            vec![row],
            Mailbox::Unified(Standard::Inbox),
        );
        assert!(!want.move_on && want.toast.is_some(), "{mode:?}: {want:?}");
        let outcome = act(
            &mut running,
            MailCommand::ToggleFlag,
            vec![flagged.clone()],
            unified(StandardBox::Inbox),
        );
        assert_eq!(got(&outcome), want, "{mode:?}");
        shown.until(&mut running, "the row to show its flag", |s| {
            s.rows.iter().any(|row| key(row) == flagged && row.flagged)
        });
    }
}

#[test]
fn trash_from_flagged_leaves_flagged() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mut shown = opened(&mut running, unified(StandardBox::Flagged));
        let row = shown.rows[0].clone();
        let trashed = key(&row);
        let want = expected(
            &mut running,
            Button::Trash,
            vec![row],
            Mailbox::Unified(Standard::Flagged),
        );
        assert!(want.move_on && want.undo, "{mode:?}: {want:?}");
        let outcome = act(
            &mut running,
            MailCommand::Trash,
            vec![trashed.clone()],
            unified(StandardBox::Flagged),
        );
        assert_eq!(got(&outcome), want, "{mode:?}");
        shown.until(&mut running, "the trashed row to go", |s| {
            !s.rows.iter().any(|row| key(row) == trashed)
        });
    }
}

#[test]
fn undo_of_a_token_never_given_fails() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        assert!(
            matches!(undo(&mut running, 4242), Err(FfiError::Failed { .. })),
            "{mode:?}"
        );
    }
}

/// A thread of the inbox with two messages or more, all read, and its
/// messages' ids, oldest first.
fn read_thread(core: Rc<Core>) -> LocalBoxFuture<'static, (Target, Vec<String>)> {
    Box::pin(async move {
        let accounts = core
            .read(mailrs_store::accounts::list_accounts)
            .await
            .unwrap();
        let mut found = None;
        for account in accounts {
            let id = account.id;
            let threads = core
                .read(move |c| {
                    let mut out = Vec::new();
                    let mut stmt = c.prepare(
                        "SELECT thread_id FROM messages WHERE account_id = ?1 \
                         GROUP BY thread_id HAVING COUNT(*) > 1",
                    )?;
                    for thread in stmt.query_map([id], |row| row.get::<_, String>(0))? {
                        let thread = thread?;
                        let messages = mailrs_store::messages::thread_messages(c, id, &thread)?;
                        out.push((thread, messages.into_iter().map(|m| m.id).collect()));
                    }
                    Ok::<_, mailrs_store::StoreError>(out)
                })
                .await
                .unwrap();
            if let Some((thread, messages)) = threads.into_iter().next() {
                found = Some((Target::thread(id, thread), messages));
                break;
            }
        }
        let (thread, messages) = found.expect("a thread of two messages");
        let outcome = core
            .act(
                vec![thread.clone()],
                MailAction::Triage(TriageAction::MarkRead),
                History::Skip,
                MovedFrom::nowhere(),
            )
            .await;
        assert!(outcome.failed.is_empty(), "{:?}", outcome.failed);
        (thread, messages)
    })
}

/// The ids of `thread`'s messages that are unread.
fn unread_of(
    thread: Target,
    messages: Vec<String>,
) -> impl FnOnce(Rc<Core>) -> LocalBoxFuture<'static, Vec<String>> + Send {
    move |core| {
        Box::pin(async move {
            let account = thread.account_id;
            let held = core
                .read(move |c| mailrs_store::messages::memberships_of(c, account, &messages))
                .await
                .unwrap();
            let mut unread: Vec<String> = held
                .into_iter()
                .filter(|(_, m)| !m.keywords.iter().any(|k| k == keyword::SEEN))
                .map(|(id, _)| id)
                .collect();
            unread.sort();
            unread
        })
    }
}

#[test]
fn a_key_naming_one_message_acts_on_that_message_alone() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        // An ungrouped list's rows name one message each.
        change_settings(&mut running, |s| s.threading = false);
        let mail = Arc::clone(&running.mail);
        let (thread, messages) = running.wait(30, mail.on_owner(read_thread)).unwrap();
        let one = messages[0].clone();
        let outcome = act(
            &mut running,
            MailCommand::MarkUnread,
            vec![ThreadKey {
                account: thread.account_id,
                thread_id: thread.thread_id.clone(),
                message_id: Some(one.clone()),
            }],
            unified(StandardBox::Inbox),
        );
        assert!(outcome.undo.is_some(), "{mode:?}");
        let since = std::time::Instant::now();
        let unread = loop {
            assert!(
                since.elapsed().as_secs() < 30,
                "{mode:?}: the message never turned unread"
            );
            let mail = Arc::clone(&running.mail);
            let unread = running
                .wait(
                    30,
                    mail.on_owner(unread_of(thread.clone(), messages.clone())),
                )
                .unwrap();
            if !unread.is_empty() {
                break unread;
            }
        };
        assert_eq!(
            unread,
            [one],
            "{mode:?}: the thread's other messages stay read"
        );
    }
}
