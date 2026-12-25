//! Mail actions and their Undo, as Swift asks for them, under both
//! owners. What each says and whether it leaves the list come from the
//! press plan the GTK window reads for the same press, so the tests ask
//! that plan rather than spell the words out.

use std::rc::Rc;
use std::sync::Arc;

use crate::common::list::{Shown, key};
use crate::common::{BOTH, Running, change_settings, demo_lock};
use futures::future::LocalBoxFuture;
use mailrs_client::core::Core;
use mailrs_client::press::reach::Reach;
use mailrs_client::press::triage::Marks;
use mailrs_client::press::{self, Button, Press, Pressed, Scope, Step, words};
use mailrs_client::settings::Settings;
use mailrs_domain::mailbox::keyword;
use mailrs_domain::{FlagColor, Folder, Target};
use mailrs_ffi::{
    ActOutcome, ArticlePatch, AttachmentRow, EngineEvent, FfiError, FolderKind, ImageOffer,
    MailCommand, MailboxKey, StandardBox, ThemeKind, ThreadHandle, ThreadKey, ThreadRow,
    ThreadSink,
};
use mailrs_sync::mailbox::Standard;
use mailrs_sync::{History, MailAction, Mailbox, MovedFrom, Outcome, TriageAction, Undone};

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
    planned(running, button, rows, mailbox).0
}

/// [`expected`], with the action and targets the plan names.
fn planned(
    running: &mut Running,
    button: Button,
    rows: Vec<ThreadRow>,
    mailbox: Mailbox,
) -> (Expected, MailAction, Vec<Target>) {
    let mail = Arc::clone(&running.mail);
    running
        .wait(
            30,
            mail.on_owner(move |core: Rc<Core>| -> LocalBoxFuture<'static, (Expected, MailAction, Vec<Target>)> {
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
                    let targets = plan.targets.clone();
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
                    let want = Expected {
                        toast,
                        move_on,
                        undo: history == History::Record,
                    };
                    (want, action, targets)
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
        let (want, action, targets) = planned(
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
        // The engine words the action as it describes it to Undo.
        let undone = Undone {
            words: action.describe(),
            action,
            outcome: Outcome {
                done: targets,
                ..Outcome::default()
            },
        };
        assert_eq!(said, words::undone(Some(&undone)), "{mode:?}");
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

/// The first account's All Mail, which its server lists, so rows leave
/// and come back through the action's aftermath rather than the store's
/// change events.
fn all_mail() -> MailboxKey {
    MailboxKey::Folder {
        account: Some(1),
        folder: FolderKind::AllMail,
    }
}

#[test]
fn trash_from_a_server_folder_drops_the_row_and_undo_brings_it_back() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mut shown = opened(&mut running, all_mail());
        let row = shown.rows[0].clone();
        let trashed = key(&row);
        let want = expected(
            &mut running,
            Button::Trash,
            vec![row],
            Mailbox::Folder {
                account_id: Some(1),
                folder: Folder::AllMail,
            },
        );
        assert!(want.move_on && want.undo, "{mode:?}: {want:?}");
        let outcome = act(
            &mut running,
            MailCommand::Trash,
            vec![trashed.clone()],
            all_mail(),
        );
        assert_eq!(got(&outcome), want, "{mode:?}");
        shown.until(&mut running, "the trashed row to go", |s| {
            !s.rows.iter().any(|row| key(row) == trashed)
        });
        undo(&mut running, outcome.undo.unwrap()).expect("the trash is undone");
        shown.until(&mut running, "the row to come back", |s| {
            s.rows.iter().any(|row| key(row) == trashed)
        });
    }
}

/// A conversation sink that shows nothing; the tests read the thread
/// through the handle.
struct Unseen;

impl ThreadSink for Unseen {
    fn whole(&self, _html: String, _base_url: String, _images_allowed: bool) {}
    fn patch(&self, _articles: Vec<ArticlePatch>) {}
    fn attachments(&self, _items: Vec<AttachmentRow>) {}
    fn offer_images(&self, _offer: Option<ImageOffer>) {}
    fn toast(&self, _text: String) {}
    fn offer_remember(&self, _offer: Option<mailrs_ffi::RememberData>) {}
    fn translation(&self, _card: Option<mailrs_ffi::TranslationCardData>) {}
    fn seal(&self, _seal: Option<mailrs_ffi::SealData>) {}
    fn list_band(&self, _offered: bool) {}
    fn invitation(&self, _card: Option<mailrs_ffi::InvitationCardData>) {}
    fn cleared(&self) {}
}

/// Waits until the open conversation's flag colour is `want`.
fn flag_becomes(
    running: &mut Running,
    thread: &Arc<ThreadHandle>,
    want: Option<FlagColor>,
    what: &str,
) {
    let since = std::time::Instant::now();
    loop {
        let handle = Arc::clone(thread);
        let answer = running.call(async move { handle.shown_flag().await });
        let shown = running
            .wait(30, async move { answer.recv().await.unwrap() })
            .unwrap();
        if shown == Some(want) {
            return;
        }
        assert!(since.elapsed().as_secs() < 30, "{what}: {shown:?}");
    }
}

#[test]
fn the_open_conversation_shows_its_flag_after_a_flag_and_its_undo() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let shown = opened(&mut running, unified(StandardBox::Inbox));
        let row = shown
            .rows
            .iter()
            .find(|row| !row.flagged)
            .cloned()
            .expect("an unflagged row");
        let thread = Arc::clone(&running.mail).open_thread(Arc::new(Unseen), ThemeKind::Light);
        thread.set_viewed(true);
        thread.show(key(&row));
        flag_becomes(&mut running, &thread, None, "the thread opens");
        let mail = Arc::clone(&running.mail);
        let color = running
            .wait(
                30,
                mail.on_owner(|core: Rc<Core>| -> LocalBoxFuture<'static, FlagColor> {
                    let path = Settings::path_for(core.demo_folder());
                    Box::pin(async move { Settings::load(&path).flag_color })
                }),
            )
            .unwrap();
        let outcome = act(
            &mut running,
            MailCommand::ToggleFlag,
            vec![key(&row)],
            unified(StandardBox::Inbox),
        );
        flag_becomes(&mut running, &thread, Some(color), "the flag shows");
        undo(&mut running, outcome.undo.unwrap()).expect("the flag is undone");
        flag_becomes(&mut running, &thread, None, "the flag goes");
    }
}

#[test]
fn the_next_row_follows_the_readers_direction_when_the_setting_says_so() {
    let _demo = demo_lock();
    for mode in BOTH {
        for follow in [true, false] {
            let mut running = Running::open(mode);
            change_settings(&mut running, |s| s.follow_selection_direction = follow);
            running.mail.accounts_changed();
            let mut shown = opened(&mut running, unified(StandardBox::Inbox));
            assert!(shown.rows.len() > 4, "{mode:?}: the inbox has rows");
            let keys: Vec<ThreadKey> = shown.rows.iter().map(key).collect();
            // The reader went up from the fourth row to the third.
            shown.list.selected(Some(keys[3].clone()), true);
            shown.list.selected(Some(keys[2].clone()), true);
            let outcome = act(
                &mut running,
                MailCommand::Archive,
                vec![keys[2].clone()],
                unified(StandardBox::Inbox),
            );
            assert!(outcome.move_on, "{mode:?}");
            let want = if follow { &keys[1] } else { &keys[3] };
            assert_eq!(
                outcome.next.as_ref(),
                Some(want),
                "{mode:?} follow={follow}"
            );
            // The row must leave the list. An archive prunes it, which names
            // no next row, so the outcome is the answer to where the reader
            // goes; a drop the list did send must agree with it.
            let archived = keys[2].clone();
            shown.until(&mut running, "the archived row to go", |shown| {
                !shown.rows.iter().any(|row| key(row) == archived)
            });
            for heard in &shown.log {
                if let crate::common::list::Heard::DropRows { next, .. } = heard {
                    assert_eq!(next.as_ref(), Some(want), "{mode:?}: the list says so too");
                }
            }
        }
    }
}

/// The unified Inbox's unread count, as the sidebar reads it.
fn inbox_unread(running: &mut Running) -> u32 {
    let mail = Arc::clone(&running.mail);
    let answer = running.call(async move { mail.mailboxes().await });
    let boxes = running
        .wait(30, async move { answer.recv().await.unwrap() })
        .unwrap();
    boxes
        .into_iter()
        .find(|row| row.key == unified(StandardBox::Inbox))
        .expect("the unified Inbox")
        .unread
}

/// Opens the first unread row of `mailbox` as Swift does, with the
/// settings marking it read when opened, and answers the list, the row
/// and the conversation, which stays open while the test holds it.
fn open_unread(
    running: &mut Running,
    mailbox: MailboxKey,
) -> (Shown, ThreadKey, Arc<ThreadHandle>) {
    change_settings(running, |s| {
        s.mark_read = mailrs_client::settings::MarkRead::Immediately;
    });
    running.mail.accounts_changed();
    let shown = opened(running, mailbox);
    let row = shown
        .rows
        .iter()
        .find(|row| row.unread)
        .map(key)
        .expect("an unread row");
    let thread = Arc::clone(&running.mail).open_thread(Arc::new(Unseen), ThemeKind::Light);
    thread.set_viewed(true);
    // Swift tells the list which row the reader chose as it opens it.
    shown.list.selected(Some(row.clone()), true);
    thread.show(row.clone());
    (shown, row, thread)
}

#[test]
fn a_conversation_opened_from_a_server_folder_reads_its_row() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let (mut shown, row, _thread) = open_unread(&mut running, all_mail());
        shown.until(&mut running, "the row to turn read", |s| {
            s.rows
                .iter()
                .any(|shown| key(shown) == row && !shown.unread)
        });
    }
}

#[test]
fn opening_an_unread_conversation_tells_the_sidebar_its_counts_changed() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let before = inbox_unread(&mut running);
        while running.events.try_recv().is_ok() {}
        let (mut shown, row, _thread) = open_unread(&mut running, unified(StandardBox::Inbox));
        shown.until(&mut running, "the row to turn read", |s| {
            s.rows
                .iter()
                .any(|shown| key(shown) == row && !shown.unread)
        });
        // The sidebar reads its counts again when the listener says they
        // are stale, as the GTK window reads its own after the list does.
        let events = running.events.clone();
        running.wait_for(30, "the counts to go stale", async move {
            while let Ok(event) = events.recv().await {
                if event == EngineEvent::CountsStale {
                    return;
                }
            }
        });
        assert!(inbox_unread(&mut running) < before, "{mode:?}");
    }
}

#[test]
fn archive_from_a_search_acts_as_the_gtk_window_does_from_one() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mut shown = opened(&mut running, unified(StandardBox::Inbox));
        shown.list.search("hike".into());
        let searched = MailboxKey::Search {
            query: "hike".into(),
            account: None,
        };
        shown.until(&mut running, "the search's rows", |s| {
            s.showing() == Some(&searched) && s.rows.iter().any(|row| row.subject.contains("hike"))
        });
        let row = shown
            .rows
            .iter()
            .find(|row| row.subject.contains("hike"))
            .cloned()
            .unwrap();
        let want = expected(
            &mut running,
            Button::Archive,
            vec![row.clone()],
            Mailbox::Search {
                query: "hike".into(),
                account_id: None,
            },
        );
        let outcome = act(
            &mut running,
            MailCommand::Archive,
            vec![key(&row)],
            searched,
        );
        assert_eq!(got(&outcome), want, "{mode:?}");
    }
}

fn command(
    states: &[mailrs_ffi::CommandState],
    id: mailrs_ffi::CommandId,
) -> &mailrs_ffi::CommandState {
    states
        .iter()
        .find(|state| state.id == id)
        .unwrap_or_else(|| panic!("no state for {id:?}"))
}

#[test]
fn the_commands_of_a_demo_inbox_row_say_their_words() {
    use mailrs_ffi::CommandId::*;
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mut shown = Shown::open(&running);
        shown.list.show(unified(StandardBox::Inbox));
        shown.until(&mut running, "the first page", |s| s.set_rows() > 0);
        let row = shown
            .rows
            .iter()
            .find(|r| r.unread && !r.flagged)
            .expect("an unread row");
        let mail = Arc::clone(&running.mail);
        let (keys, from) = (vec![key(row)], unified(StandardBox::Inbox));
        let states = running
            .wait(30, async move { mail.commands(keys, from).await })
            .unwrap();
        assert!(command(&states, Archive).on, "{mode:?}");
        assert_eq!(command(&states, Trash).title, "Move to Trash", "{mode:?}");
        assert_eq!(command(&states, Junk).title, "Junk", "{mode:?}");
        assert_eq!(command(&states, Mute).title, "Mute", "{mode:?}");
        assert_eq!(command(&states, ToggleFlag).title, "Flag", "{mode:?}");
        assert_eq!(
            command(&states, ToggleRead).title,
            "Mark as Read",
            "{mode:?}"
        );
        assert!(
            command(&states, Reply).on,
            "{mode:?}: one row can be answered"
        );
        assert!(
            !command(&states, OutboxSend).on,
            "{mode:?}: the Outbox's own"
        );
        assert!(!command(&states, DismissFollowUp).on, "{mode:?}");
    }
}

#[test]
fn mail_commands_are_off_while_the_calendar_shows() {
    use mailrs_ffi::CommandId::*;
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mut shown = Shown::open(&running);
        shown.list.show(unified(StandardBox::Inbox));
        shown.until(&mut running, "the first page", |s| s.set_rows() > 0);
        let row = shown.rows.first().expect("a row");
        let ask = |running: &mut Running| {
            let mail = Arc::clone(&running.mail);
            let (keys, from) = (vec![key(row)], unified(StandardBox::Inbox));
            running
                .wait(30, async move { mail.commands(keys, from).await })
                .unwrap()
        };
        assert!(
            command(&ask(&mut running), Archive).on,
            "{mode:?}: mail shows"
        );
        for _ in 0..300 {
            let mail = Arc::clone(&running.mail);
            let now = running
                .wait(30, async move { mail.spaces().await })
                .unwrap();
            if now
                .toggles
                .iter()
                .any(|t| t.kind == mailrs_ffi::SpaceKind::Calendar)
            {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        let mail = Arc::clone(&running.mail);
        running
            .wait(30, async move {
                mail.show_space(mailrs_ffi::SpaceKind::Calendar).await
            })
            .unwrap();
        let states = ask(&mut running);
        assert!(
            !command(&states, Archive).on,
            "{mode:?}: the calendar hides the list"
        );
        assert!(!command(&states, Reply).on, "{mode:?}");
    }
}

#[test]
fn a_selection_across_two_accounts_offers_no_tags_and_no_reply() {
    use mailrs_ffi::CommandId::*;
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mut shown = Shown::open(&running);
        shown.list.show(unified(StandardBox::Inbox));
        shown.until(&mut running, "the first page", |s| s.set_rows() > 0);
        let first = shown.rows[0].account;
        let other = shown
            .rows
            .iter()
            .find(|r| r.account != first)
            .expect("a second account");
        let keys = vec![key(&shown.rows[0]), key(other)];
        let mail = Arc::clone(&running.mail);
        let from = unified(StandardBox::Inbox);
        let states = running
            .wait(30, async move { mail.commands(keys, from).await })
            .unwrap();
        assert!(!command(&states, Tag).on, "{mode:?}: tags need one account");
        assert!(
            !command(&states, Reply).on,
            "{mode:?}: reply needs one conversation"
        );
        assert!(
            command(&states, Archive).on,
            "{mode:?}: archive reaches both"
        );
    }
}

fn answer(running: &mut Running, token: u64, yes: bool) -> Result<ActOutcome, FfiError> {
    let mail = Arc::clone(&running.mail);
    let answered = running.call(async move { mail.answer(token, yes).await });
    running.wait(30, async move { answered.recv().await.unwrap() })
}

/// Whether the demo's list groups messages into conversations.
fn threading(running: &mut Running) -> bool {
    let mail = Arc::clone(&running.mail);
    running
        .wait(
            30,
            mail.on_owner(move |core: Rc<Core>| -> LocalBoxFuture<'static, bool> {
                Box::pin(async move {
                    Settings::load(&Settings::path_for(core.demo_folder())).threading
                })
            }),
        )
        .unwrap()
}

fn trash_folder(account: i64) -> MailboxKey {
    MailboxKey::Folder {
        account: Some(account),
        folder: FolderKind::Trash,
    }
}

#[test]
fn junk_in_the_demo_moves_to_junk_and_undoes() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mut shown = opened(&mut running, unified(StandardBox::Inbox));
        let row = shown.rows[0].clone();
        let junked = key(&row);
        let (want, ..) = planned(
            &mut running,
            Button::Junk,
            vec![row],
            Mailbox::Unified(Standard::Inbox),
        );
        let outcome = act(
            &mut running,
            MailCommand::Junk,
            vec![junked.clone()],
            unified(StandardBox::Inbox),
        );
        assert_eq!(got(&outcome), want, "{mode:?}");
        shown.until(&mut running, "the junked row to go", |s| {
            !s.rows.iter().any(|row| key(row) == junked)
        });
        undo(&mut running, outcome.undo.unwrap()).expect("the junk is undone");
        shown.until(&mut running, "the row to come back", |s| {
            s.rows.iter().any(|row| key(row) == junked)
        });
    }
}

#[test]
fn mute_takes_the_thread_out_of_the_inbox() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mut shown = opened(&mut running, unified(StandardBox::Inbox));
        let muted = key(&shown.rows[0]);
        let outcome = act(
            &mut running,
            MailCommand::Mute,
            vec![muted.clone()],
            unified(StandardBox::Inbox),
        );
        assert!(
            outcome.toast.is_some() && outcome.undo.is_some(),
            "{mode:?}"
        );
        shown.until(&mut running, "the muted row to go", |s| {
            !s.rows.iter().any(|row| key(row) == muted)
        });
        undo(&mut running, outcome.undo.unwrap()).expect("the mute is undone");
        shown.until(&mut running, "the row to come back", |s| {
            s.rows.iter().any(|row| key(row) == muted)
        });
    }
}

#[test]
fn a_flag_color_becomes_the_default() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mut shown = opened(&mut running, unified(StandardBox::Inbox));
        let first = key(&shown.rows[0]);
        let second = key(shown
            .rows
            .iter()
            .find(|row| !row.flagged && key(row) != first)
            .expect("a second, unflagged row"));
        act(
            &mut running,
            MailCommand::FlagColor {
                color: mailrs_ffi::FlagColorKind::Blue,
            },
            vec![first.clone()],
            unified(StandardBox::Inbox),
        );
        shown.until(&mut running, "the first row to carry blue", |s| {
            s.rows
                .iter()
                .any(|row| key(row) == first && row.flag == Some(mailrs_ffi::FlagColorKind::Blue))
        });
        act(
            &mut running,
            MailCommand::ToggleFlag,
            vec![second.clone()],
            unified(StandardBox::Inbox),
        );
        shown.until(&mut running, "the flag button to flag in blue", |s| {
            s.rows
                .iter()
                .any(|row| key(row) == second && row.flag == Some(mailrs_ffi::FlagColorKind::Blue))
        });
    }
}

#[test]
fn remind_me_sets_the_thread_aside_and_undo_brings_it_back() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        let presets = mail.remind_presets();
        // In an hour and tomorrow morning always; "Tonight" before 20:00 and
        // Monday on any day but Sunday (tomorrow, then) come on top.
        assert!(presets.len() >= 2, "{mode:?}: {presets:?}");
        let now = chrono::Local::now().timestamp_millis();
        assert!(
            presets
                .iter()
                .all(|preset| preset.at > now && !preset.title.is_empty()),
            "{mode:?}: every preset is a later time with its words"
        );
        let mut shown = opened(&mut running, unified(StandardBox::Inbox));
        let set_aside = key(&shown.rows[0]);
        let outcome = act(
            &mut running,
            MailCommand::Remind { at: presets[0].at },
            vec![set_aside.clone()],
            unified(StandardBox::Inbox),
        );
        assert!(
            outcome.toast.is_some() && outcome.undo.is_some(),
            "{mode:?}"
        );
        shown.until(&mut running, "the reminded row to go", |s| {
            !s.rows.iter().any(|row| key(row) == set_aside)
        });
        undo(&mut running, outcome.undo.unwrap()).expect("the reminder is undone");
        shown.until(&mut running, "the row to come back", |s| {
            s.rows.iter().any(|row| key(row) == set_aside)
        });
    }
}

#[test]
fn two_archives_share_one_toast() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mut shown = opened(&mut running, unified(StandardBox::Inbox));
        let (first, second) = (key(&shown.rows[0]), key(&shown.rows[1]));
        let one = act(
            &mut running,
            MailCommand::Archive,
            vec![first.clone()],
            unified(StandardBox::Inbox),
        );
        let two = act(
            &mut running,
            MailCommand::Archive,
            vec![second.clone()],
            unified(StandardBox::Inbox),
        );
        assert_eq!(one.undo, two.undo, "{mode:?}: one toast, one Undo");
        let threaded = threading(&mut running);
        let action = MailAction::Triage(TriageAction::Archive);
        assert_eq!(
            two.toast,
            words::done(&action, 2, threaded),
            "{mode:?}: the toast counts both"
        );
        shown.until(&mut running, "both rows to go", |s| {
            !s.rows
                .iter()
                .any(|row| key(row) == first || key(row) == second)
        });
        undo(&mut running, two.undo.unwrap()).expect("both are undone");
        shown.until(&mut running, "both rows to come back", |s| {
            s.rows.iter().any(|row| key(row) == first)
                && s.rows.iter().any(|row| key(row) == second)
        });
    }
}

#[test]
fn delete_forever_asks_first() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mut inbox = opened(&mut running, unified(StandardBox::Inbox));
        let row = inbox.rows[0].clone();
        let (account, trashed) = (row.account, key(&row));
        act(
            &mut running,
            MailCommand::Trash,
            vec![trashed.clone()],
            unified(StandardBox::Inbox),
        );
        inbox.until(&mut running, "the trashed row to go", |s| {
            !s.rows.iter().any(|row| key(row) == trashed)
        });
        let mut bin = opened(&mut running, trash_folder(account));
        bin.until(&mut running, "the trashed row in the Trash", |s| {
            s.rows.iter().any(|row| key(row) == trashed)
        });
        let asked = act(
            &mut running,
            MailCommand::DeleteForever,
            vec![trashed.clone()],
            trash_folder(account),
        );
        let question = asked.question.expect("Delete Forever asks first");
        assert!(
            question.destructive && !question.heading.is_empty(),
            "{mode:?}"
        );
        assert!(
            asked.toast.is_none() && asked.undo.is_none(),
            "{mode:?}: nothing ran yet"
        );
        let no = answer(&mut running, question.token, false).expect("a no is taken");
        assert!(no.toast.is_none(), "{mode:?}: a no changes nothing");
        assert!(
            answer(&mut running, question.token, true).is_err(),
            "{mode:?}: a question is answered once"
        );
        let asked = act(
            &mut running,
            MailCommand::DeleteForever,
            vec![trashed.clone()],
            trash_folder(account),
        );
        let question = asked.question.expect("it asks again");
        let yes = answer(&mut running, question.token, true).expect("a yes erases");
        assert_eq!(yes.toast.as_deref(), Some("Deleted forever"), "{mode:?}");
        bin.until(&mut running, "the erased row to go", |s| {
            !s.rows.iter().any(|row| key(row) == trashed)
        });
    }
}

#[test]
fn an_answer_after_close_is_dropped_and_the_question_never_runs() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mut inbox = opened(&mut running, unified(StandardBox::Inbox));
        let row = inbox.rows[0].clone();
        let (account, trashed) = (row.account, key(&row));
        act(
            &mut running,
            MailCommand::Trash,
            vec![trashed.clone()],
            unified(StandardBox::Inbox),
        );
        inbox.until(&mut running, "the trashed row to go", |s| {
            !s.rows.iter().any(|row| key(row) == trashed)
        });
        let asked = act(
            &mut running,
            MailCommand::DeleteForever,
            vec![trashed],
            trash_folder(account),
        );
        let token = asked.question.expect("it asks").token;
        running.mail.close();
        assert!(
            answer(&mut running, token, true).is_err(),
            "{mode:?}: a closed core erases nothing"
        );
    }
}
