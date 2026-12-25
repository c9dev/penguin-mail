//! The thread list and the sidebar's accounts and mailboxes, as Swift
//! reads them, under both owners, through `common::list`'s recording
//! sink.

use std::rc::Rc;
use std::sync::{Arc, Mutex};

use crate::common::list::{Heard, Recorder, Shown, key};
use crate::common::{BOTH, Mode, Running, change_settings, demo_lock};
use futures::future::{BoxFuture, LocalBoxFuture};
use mailrs_client::core::Core;
use mailrs_domain::Target;
use mailrs_ffi::{EngineEvent, FolderKind, Hold, MailboxKey, PenguinMail, StandardBox, ThreadKey};
use mailrs_sync::mailbox::Standard;
use mailrs_sync::{History, Loaded, MailAction, Mailbox, MovedFrom, Scope, TriageAction, View};

fn unified(standard: StandardBox) -> MailboxKey {
    MailboxKey::Unified { standard }
}

/// The ids the store lists for All Inboxes, read past `ffi`.
fn stored_inbox(core: Rc<Core>) -> LocalBoxFuture<'static, Vec<(i64, String)>> {
    Box::pin(async move {
        let accounts = core
            .read(mailrs_store::accounts::list_accounts)
            .await
            .unwrap();
        let lists = core.lists();
        let listing = core
            .call(async move {
                lists
                    .list(
                        &Mailbox::Unified(Standard::Inbox),
                        &Scope::of_mail_accounts(&accounts),
                        &View::default(),
                        Loaded::nothing(),
                    )
                    .await
            })
            .await
            .unwrap();
        listing
            .rows
            .into_iter()
            .map(|row| (row.account_id, row.id))
            .collect()
    })
}

#[test]
fn the_unified_inbox_lists_the_demo_threads_newest_first() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mut shown = Shown::open(&running);
        shown.list.show(unified(StandardBox::Inbox));
        shown.until(&mut running, "the first page", |s| s.set_rows() > 0);
        let Some(Heard::SetRows { rows, title, .. }) = shown
            .log
            .iter()
            .find(|heard| matches!(heard, Heard::SetRows { .. }))
            .cloned()
        else {
            unreachable!()
        };
        assert_eq!(title, Mailbox::Unified(Standard::Inbox).title(), "{mode:?}");
        assert!(
            rows.windows(2).all(|pair| pair[0].date >= pair[1].date),
            "{mode:?}: newest first"
        );
        let mail = Arc::clone(&running.mail);
        let mut stored = running.wait(30, mail.on_owner(stored_inbox)).unwrap();
        let mut listed: Vec<(i64, String)> = rows
            .iter()
            .map(|row| (row.account, row.thread_id.clone()))
            .collect();
        stored.sort();
        listed.sort();
        assert_eq!(listed, stored, "{mode:?}");
        let accounts: std::collections::HashSet<i64> = rows.iter().map(|row| row.account).collect();
        assert!(accounts.len() > 1, "{mode:?}: every account's inbox");
    }
}

/// The first account's All Mail, which its server lists a page at a time
/// and which threads nothing across pages, so its next page comes as rows
/// to add.
fn paged() -> MailboxKey {
    MailboxKey::Folder {
        account: Some(1),
        folder: FolderKind::AllMail,
    }
}

#[test]
fn more_appends_the_next_page() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mut shown = Shown::open(&running);
        shown.list.show(paged());
        shown.until(&mut running, "a page with more after it", |s| {
            matches!(s.log.last(), Some(Heard::SetRows { more: true, .. }))
        });
        let first: Vec<ThreadKey> = shown.rows.iter().map(key).collect();
        // The demo's accounts start syncing as the list opens, and a
        // change they make lists the mailbox again; `more` waits for no
        // first page, so it is asked again after each.
        shown.list.more();
        let appended = loop {
            let next = shown.next(&mut running, "the next page");
            shown.take(next.clone());
            match next {
                Heard::Append { rows } => break rows,
                Heard::SetRows { more: true, .. } => shown.list.more(),
                _ => {}
            }
        };
        assert!(!appended.is_empty(), "{mode:?}");
        assert!(
            appended.iter().all(|row| !first.contains(&key(row))),
            "{mode:?}: the next page repeats none of the first"
        );
        assert_eq!(
            shown.rows.len(),
            first.len() + appended.len(),
            "{mode:?}: it follows the first page"
        );
    }
}

/// Archives the thread with `key` through the core, as any window would.
fn archive(key: ThreadKey) -> impl FnOnce(Rc<Core>) -> LocalBoxFuture<'static, ()> + Send {
    move |core| {
        Box::pin(async move {
            let outcome = core
                .act(
                    vec![Target::thread(key.account, key.thread_id)],
                    MailAction::Triage(TriageAction::Archive),
                    History::Record,
                    MovedFrom::nowhere(),
                )
                .await;
            assert!(outcome.failed.is_empty(), "{:?}", outcome.failed);
        })
    }
}

#[test]
fn archiving_a_listed_thread_drops_its_row() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mut shown = Shown::open(&running);
        shown.list.show(unified(StandardBox::Inbox));
        shown.until(&mut running, "the first page", |s| s.set_rows() > 0);
        let archived = key(&shown.rows[0]);
        let mail = Arc::clone(&running.mail);
        running
            .wait(30, mail.on_owner(archive(archived.clone())))
            .unwrap();
        shown.until(&mut running, "the row to go", |s| {
            !s.rows.iter().any(|row| key(row) == archived)
        });
        assert!(!shown.rows.is_empty(), "{mode:?}: the other rows stay");
    }
}

/// Marks the thread with `key` read through the core, as a window does once
/// the reader has had it open for a while.
fn mark_read(key: ThreadKey) -> impl FnOnce(Rc<Core>) -> LocalBoxFuture<'static, ()> + Send {
    move |core| {
        Box::pin(async move {
            let outcome = core
                .act(
                    vec![Target::thread(key.account, key.thread_id)],
                    MailAction::Triage(TriageAction::MarkRead),
                    History::Record,
                    MovedFrom::nowhere(),
                )
                .await;
            assert!(outcome.failed.is_empty(), "{:?}", outcome.failed);
        })
    }
}

/// The number in a subtitle such as "22 unread".
fn unread_in(header: &mailrs_ffi::ListHeader) -> Option<u32> {
    header
        .subtitle
        .as_deref()?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

#[test]
fn reading_a_listed_thread_counts_down_the_unread_line() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mut shown = Shown::open(&running);
        shown.list.show(unified(StandardBox::Inbox));
        shown.until(&mut running, "the first page and its header", |s| {
            s.set_rows() > 0 && last_header(s).is_some()
        });
        let before = unread_in(&last_header(&shown).unwrap()).expect("an unread count");
        let unread = shown
            .rows
            .iter()
            .find(|row| row.unread)
            .map(key)
            .expect("an unread row");
        let mail = Arc::clone(&running.mail);
        running
            .wait(30, mail.on_owner(mark_read(unread.clone())))
            .unwrap();
        shown.until(&mut running, "the unread line to count down", |s| {
            last_header(s).and_then(|h| unread_in(&h)) == Some(before - 1)
        });
    }
}

/// Removes the account with `id` the way Preferences does, through the
/// core.
fn remove(id: i64) -> impl FnOnce(Rc<Core>) -> LocalBoxFuture<'static, ()> + Send {
    move |core| {
        Box::pin(async move {
            let account = core
                .read(move |c| mailrs_store::accounts::account(c, id))
                .await
                .unwrap()
                .expect("the account");
            core.remove_account(account).await.unwrap();
        })
    }
}

#[test]
fn removing_an_account_drops_its_rows_and_its_mailboxes() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mut shown = Shown::open(&running);
        shown.list.show(unified(StandardBox::Inbox));
        shown.until(&mut running, "the first page", |s| s.set_rows() > 0);
        // The second Gmail account: it signs nobody else in, so it can go.
        let gone = 2;
        assert!(shown.rows.iter().any(|row| row.account == gone));
        let mail = Arc::clone(&running.mail);
        let boxes = running.wait(30, mail.mailboxes()).unwrap();
        assert!(boxes.iter().any(|row| account_of(&row.key) == Some(gone)));
        running.wait(30, mail.on_owner(remove(gone))).unwrap();
        // GTK's Preferences reads the accounts again after removing one;
        // the host passes that on.
        mail.accounts_changed();
        shown.until(&mut running, "its rows to go", |s| {
            !s.rows.iter().any(|row| row.account == gone)
        });
        assert!(!shown.rows.is_empty(), "{mode:?}: the other accounts stay");
        let boxes = running.wait(30, mail.mailboxes()).unwrap();
        assert!(
            !boxes.iter().any(|row| account_of(&row.key) == Some(gone)),
            "{mode:?}"
        );
        let accounts = running.wait(30, mail.accounts()).unwrap();
        assert!(!accounts.iter().any(|a| a.id == gone), "{mode:?}");
    }
}

fn account_of(key: &MailboxKey) -> Option<i64> {
    match key {
        MailboxKey::Unified { .. }
        | MailboxKey::Vips
        | MailboxKey::Vip { .. }
        | MailboxKey::FlagColor { .. }
        | MailboxKey::Outbox
        | MailboxKey::Scheduled
        | MailboxKey::Reminders
        | MailboxKey::FollowUp
        | MailboxKey::Smart { .. } => None,
        MailboxKey::Standard { account, .. } | MailboxKey::Label { account, .. } => Some(*account),
        MailboxKey::Folder { account, .. } | MailboxKey::Search { account, .. } => *account,
    }
}

/// Holds back every answer for one mailbox until the test lets it go, and
/// says when it holds one.
struct HoldInbox {
    held: async_channel::Sender<()>,
    release: Mutex<Option<futures::channel::oneshot::Receiver<()>>>,
}

impl Hold for HoldInbox {
    fn listed(&self, mailbox: &Mailbox) -> Option<BoxFuture<'static, ()>> {
        if *mailbox != Mailbox::Unified(Standard::Inbox) {
            return None;
        }
        let release = self.release.lock().unwrap().take()?;
        let _ = self.held.try_send(());
        Some(Box::pin(async move {
            let _ = release.await;
        }))
    }
}

#[test]
fn a_page_for_a_mailbox_left_behind_is_never_shown() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let (held, holding) = async_channel::unbounded();
        let (release, released) = futures::channel::oneshot::channel();
        let hold = Arc::new(HoldInbox {
            held,
            release: Mutex::new(Some(released)),
        });
        let (sink, heard) = async_channel::unbounded();
        let list = PenguinMail::open_list_holding(
            &Arc::clone(&running.mail),
            Arc::new(Recorder(sink)),
            hold,
        );
        let mut shown = Shown::new(list, heard);
        shown.list.show(unified(StandardBox::Inbox));
        // The inbox's rows are read and wait to be handed over.
        running.wait(30, holding.recv()).unwrap();
        shown.list.show(unified(StandardBox::Sent));
        let sent = Mailbox::Unified(Standard::Sent).title();
        shown.until(&mut running, "the Sent page", |s| {
            s.log
                .iter()
                .any(|heard| matches!(heard, Heard::SetRows { title, .. } if *title == sent))
        });
        // Now the inbox's answer arrives, late.
        release.send(()).unwrap();
        let before = shown.set_rows();
        shown.list.reload();
        shown.until(&mut running, "Sent listed again", |s| s.set_rows() > before);
        let inbox = Mailbox::Unified(Standard::Inbox).title();
        let since_sent = shown
            .log
            .iter()
            .rposition(|heard| matches!(heard, Heard::Loading))
            .expect("Sent put the spinner up");
        for heard in &shown.log[since_sent..] {
            if let Heard::SetRows { title, .. } = heard {
                assert_ne!(title, &inbox, "{mode:?}: {:?}", shown.log);
            }
            assert!(
                !matches!(heard, Heard::Append { .. } | Heard::Replace { .. }),
                "{mode:?}: {heard:?}"
            );
        }
    }
}

#[test]
fn every_mailbox_asked_for_is_taken_up_before_its_rows() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mut shown = Shown::open(&running);
        // The first two wait for the accounts, and the third comes once
        // the first has its rows.
        shown.list.show(unified(StandardBox::Inbox));
        shown.list.show(unified(StandardBox::Inbox));
        shown.until(&mut running, "the inbox", |s| s.set_rows() > 0);
        shown.list.show(unified(StandardBox::Sent));
        let sent = Mailbox::Unified(Standard::Sent).title();
        shown.until(
            &mut running,
            "Sent",
            |s| matches!(s.log.last(), Some(Heard::SetRows { title, .. }) if *title == sent),
        );
        let opened = |heard: &Heard| matches!(heard, Heard::Opening);
        assert!(opened(&shown.log[0]), "{mode:?}: nothing comes before it");
        let count = shown.log.iter().filter(|heard| opened(heard)).count();
        assert_eq!(count, 3, "{mode:?}: one for each show");
        let last = shown.log.iter().rposition(opened).unwrap();
        for heard in &shown.log[last..] {
            if let Heard::SetRows { title, .. } = heard {
                assert_eq!(*title, sent, "{mode:?}: only Sent's rows follow");
            }
        }
    }
}

#[test]
fn the_sidebar_lists_unified_mailboxes_then_each_account_in_order() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        let boxes = running.wait(30, mail.mailboxes()).unwrap();
        let first_account = boxes
            .iter()
            .position(|row| account_of(&row.key).is_some())
            .expect("account mailboxes");
        assert!(
            boxes[..first_account]
                .iter()
                .all(|row| account_of(&row.key).is_none()),
            "{mode:?}"
        );
        assert_eq!(
            boxes[0].title,
            Mailbox::Unified(Standard::Inbox).title(),
            "{mode:?}"
        );
        let mut order: Vec<i64> = boxes
            .iter()
            .filter_map(|row| account_of(&row.key))
            .collect();
        order.dedup();
        let accounts: Vec<i64> = running
            .wait(30, mail.accounts())
            .unwrap()
            .iter()
            .map(|a| a.id)
            .collect();
        assert_eq!(order, accounts, "{mode:?}: one block per account, in order");
    }
}

#[test]
fn accounts_follow_the_order_chosen_in_settings() {
    let _demo = demo_lock();
    let settings = mailrs_client::settings::Settings {
        account_order: vec![
            "dana@reyes-home.example".into(),
            "D.Reyes@uni.example".into(),
        ],
        ..Default::default()
    };
    let mut running = Running::open(Mode::Thread);
    change_settings(&mut running, |changed| {
        changed.account_order = settings.account_order.clone();
    });
    running.mail.accounts_changed();
    let mail = Arc::clone(&running.mail);
    let accounts: Vec<String> = running
        .wait(30, mail.accounts())
        .unwrap()
        .into_iter()
        .map(|a| a.email)
        .collect();
    // The two the person placed come first, the rest keep the store's
    // order after them, as in the GTK sidebar.
    assert_eq!(
        accounts,
        [
            "dana@reyes-home.example",
            "d.reyes@uni.example",
            "dana.reyes@example.com",
            "dana@fernwood.example",
            "dana@fastmail.example",
            "dana.reyes@outlook.com",
        ]
    );
    let boxes = running.wait(30, mail.mailboxes()).unwrap();
    let mut order: Vec<i64> = boxes
        .iter()
        .filter_map(|row| account_of(&row.key))
        .collect();
    order.dedup();
    assert_eq!(order, [6, 3, 1, 2, 4, 5]);
}

/// Renames the account with `email` as Preferences does: in the settings
/// the app hands the hosted owner, or in the file the own thread reads.
fn rename(running: &mut Running, email: &str, name: &str) {
    crate::common::change_settings(running, |settings| {
        settings.account_names.insert(email.into(), name.into());
    });
}

#[test]
fn a_renamed_account_reaches_the_sidebar_and_the_open_list() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mut shown = Shown::open(&running);
        shown.list.show(unified(StandardBox::Inbox));
        shown.until(&mut running, "the first page", |s| s.set_rows() > 0);
        let before = shown.set_rows();
        rename(&mut running, "dana@fernwood.example", "Fernwood");
        let mail = Arc::clone(&running.mail);
        mail.accounts_changed();
        // Swift reads the accounts once it hears they changed, and reads
        // the new name then.
        let events = running.events.clone();
        running.wait_for(30, "AccountsChanged", async move {
            while let Ok(event) = events.recv().await {
                if event == EngineEvent::AccountsChanged {
                    return;
                }
            }
        });
        let accounts = running.wait(30, mail.accounts()).unwrap();
        let fernwood = accounts
            .iter()
            .find(|a| a.email == "dana@fernwood.example")
            .unwrap();
        assert_eq!(fernwood.name, "Fernwood", "{mode:?}");
        assert!(
            !running.wait(30, mail.mailboxes()).unwrap().is_empty(),
            "{mode:?}"
        );
        // The open list lists again, with what the settings say now.
        shown.until(&mut running, "the list again", |s| s.set_rows() > before);
    }
}

#[test]
fn the_native_sidebar_lists_folders_and_leaves_muted_out() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        let boxes = running.wait(30, mail.mailboxes()).unwrap();
        let unified: Vec<String> = boxes
            .iter()
            .filter(|row| account_of(&row.key).is_none())
            .map(|row| row.title.clone())
            .collect();
        let expected: Vec<String> = [
            Mailbox::Unified(Standard::Inbox),
            Mailbox::Unified(Standard::Flagged),
            Mailbox::Unified(Standard::Sent),
            Mailbox::Unified(Standard::Drafts),
        ]
        .into_iter()
        .chain(
            mailrs_domain::Folder::ALL
                .into_iter()
                .map(|folder| Mailbox::Folder {
                    account_id: None,
                    folder,
                }),
        )
        .map(|mailbox| mailbox.title())
        .collect();
        assert_eq!(unified, expected, "{mode:?}");
        assert!(
            boxes.iter().any(|row| row.key
                == MailboxKey::Folder {
                    account: Some(1),
                    folder: FolderKind::Trash
                }),
            "{mode:?}"
        );
    }
}

fn search(query: &str, account: Option<i64>) -> MailboxKey {
    MailboxKey::Search {
        query: query.into(),
        account,
    }
}

fn subjects(shown: &Shown) -> Vec<String> {
    shown.rows.iter().map(|row| row.subject.clone()).collect()
}

#[test]
fn a_search_lists_what_it_finds_and_ending_it_goes_back_to_the_mailbox() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mut shown = Shown::open(&running);
        shown.list.show(unified(StandardBox::Inbox));
        shown.until(&mut running, "the inbox", |s| s.set_rows() > 0);
        let inbox = subjects(&shown);
        shown.list.search("hike".into());
        // A search of every account, since the mailbox spans them.
        shown.until(&mut running, "the search to show", |s| {
            s.showing() == Some(&search("hike", None))
        });
        shown.until(&mut running, "what the search found", |s| {
            subjects(s) != inbox && subjects(s).iter().any(|subject| subject.contains("hike"))
        });
        assert!(
            subjects(&shown)
                .iter()
                .all(|subject| !subject.contains("statement")),
            "{mode:?}: {:?}",
            subjects(&shown)
        );
        shown.list.end_search();
        shown.until(&mut running, "the inbox to come back", |s| {
            s.showing() == Some(&unified(StandardBox::Inbox)) && subjects(s) == inbox
        });
    }
}

#[test]
fn a_search_from_one_account_searches_that_account() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mut shown = Shown::open(&running);
        let mine = MailboxKey::Standard {
            account: 1,
            standard: StandardBox::Inbox,
        };
        shown.list.show(mine.clone());
        shown.until(&mut running, "the account's inbox", |s| s.set_rows() > 0);
        shown.list.search("hike".into());
        shown.until(&mut running, "the search to show", |s| {
            s.showing() == Some(&search("hike", Some(1)))
        });
        shown.list.typed(String::new());
        shown.until(&mut running, "the account's inbox again", |s| {
            s.showing() == Some(&mine)
        });
    }
}

#[test]
fn typing_a_demo_name_suggests_from_them() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let shown = Shown::open(&running);
        let list = Arc::clone(&shown.list);
        let found = running
            .wait(
                30,
                async move { list.suggestions("invoice mara".into()).await },
            )
            .unwrap();
        assert_eq!(
            found[0].label, "Subject contains “mara”",
            "{mode:?}: {found:?}"
        );
        assert_eq!(found[0].query, "invoice subject:mara", "{mode:?}");
        let from: Vec<_> = found
            .iter()
            .filter(|s| s.label.starts_with("From "))
            .collect();
        assert!(
            !from.is_empty(),
            "{mode:?}: nobody was suggested: {found:?}"
        );
        assert!(
            from.iter().all(|s| s.query.starts_with("invoice from:")),
            "{mode:?}"
        );
        // A finished word is a question the person has not asked yet.
        let list = Arc::clone(&shown.list);
        let none = running
            .wait(30, async move { list.suggestions("invoice ".into()).await })
            .unwrap();
        assert!(none.is_empty(), "{mode:?}: {none:?}");
    }
}

#[test]
fn picking_a_mailbox_while_searching_shows_that_mailbox() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mut shown = Shown::open(&running);
        shown.list.show(unified(StandardBox::Inbox));
        shown.until(&mut running, "the inbox", |s| s.set_rows() > 0);
        shown.list.search("hike".into());
        shown.until(&mut running, "the search to show", |s| {
            s.showing() == Some(&search("hike", None))
        });
        // The pick ends the search through Rust, then shows its mailbox.
        shown.list.end_search();
        shown.list.show(unified(StandardBox::Sent));
        shown.until(&mut running, "the Sent mailbox", |s| {
            s.showing() == Some(&unified(StandardBox::Sent))
        });
        // Whatever else the search had in flight lands, and is taken in.
        std::thread::sleep(std::time::Duration::from_secs(1));
        while let Ok(heard) = shown.heard.try_recv() {
            shown.take(heard);
        }
        assert_eq!(
            shown.showing(),
            Some(&unified(StandardBox::Sent)),
            "{mode:?}: the search put the inbox back over the pick"
        );
    }
}

/// Holds back the answers to one search until the test lets them go.
struct HoldSearch {
    query: &'static str,
    held: async_channel::Sender<()>,
    release: Mutex<Option<futures::channel::oneshot::Receiver<()>>>,
}

impl Hold for HoldSearch {
    fn listed(&self, mailbox: &Mailbox) -> Option<BoxFuture<'static, ()>> {
        if !matches!(mailbox, Mailbox::Search { query, .. } if query == self.query) {
            return None;
        }
        let release = self.release.lock().unwrap().take()?;
        let _ = self.held.try_send(());
        Some(Box::pin(async move {
            let _ = release.await;
        }))
    }
}

#[test]
fn an_answer_for_a_search_already_changed_is_never_shown() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let (held, holding) = async_channel::unbounded();
        let (release, released) = futures::channel::oneshot::channel();
        let hold = Arc::new(HoldSearch {
            query: "statement",
            held,
            release: Mutex::new(Some(released)),
        });
        let (sink, heard) = async_channel::unbounded();
        let list = PenguinMail::open_list_holding(
            &Arc::clone(&running.mail),
            Arc::new(Recorder(sink)),
            hold,
        );
        let mut shown = Shown::new(list, heard);
        shown.list.show(unified(StandardBox::Inbox));
        shown.until(&mut running, "the inbox", |s| s.set_rows() > 0);
        shown.list.search("statement".into());
        // The first search's rows are found and wait to be handed over.
        running.wait(30, holding.recv()).unwrap();
        shown.list.search("hike".into());
        shown.until(&mut running, "the second search's rows", |s| {
            s.showing() == Some(&search("hike", None))
                && subjects(s).iter().any(|subject| subject.contains("hike"))
        });
        let since = shown.log.len();
        // Now the first search's answer arrives, late.
        release.send(()).unwrap();
        shown.list.reload();
        let before = shown.set_rows();
        shown.until(&mut running, "the second search again", |s| {
            s.set_rows() > before
        });
        for heard in &shown.log[since..] {
            if let Heard::SetRows { rows, .. } | Heard::Append { rows } | Heard::Replace { rows } =
                heard
            {
                assert!(
                    rows.iter().all(|row| !row.subject.contains("statement")),
                    "{mode:?}: {heard:?}"
                );
            }
        }
    }
}

#[test]
fn a_row_carries_its_date_words_and_avatar() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mut shown = Shown::open(&running);
        shown.list.show(unified(StandardBox::Inbox));
        shown.until(&mut running, "the first page", |s| s.set_rows() > 0);
        assert!(!shown.rows.is_empty());
        for row in &shown.rows {
            assert!(!row.date_words.is_empty(), "{mode:?}: {row:?}");
            assert!(!row.spoken.is_empty(), "{mode:?}");
            assert!(!row.person_email.is_empty(), "{mode:?}");
            let avatar = row.avatar.as_ref().expect("Show Avatars is on");
            assert!(!avatar.initials.is_empty(), "{mode:?}");
            assert!(
                (avatar.hue as usize) < mailrs_client::format::PALETTE.len(),
                "{mode:?}: a hue from the palette"
            );
        }
        // Several accounts' mail is in All Inboxes, so each row has its dot.
        assert!(
            shown.rows.iter().all(|row| row.account_dot.is_some()),
            "{mode:?}"
        );
    }
}

#[test]
fn a_flag_color_reaches_the_row() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mut shown = Shown::open(&running);
        shown.list.show(unified(StandardBox::Inbox));
        shown.until(&mut running, "the first page", |s| s.set_rows() > 0);
        for row in &shown.rows {
            assert_eq!(
                row.flagged,
                row.flag.is_some(),
                "{mode:?}: a flagged row has a color"
            );
        }
    }
}

#[test]
fn day_changed_rewords_the_dates() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mut shown = Shown::open(&running);
        shown.list.show(unified(StandardBox::Inbox));
        shown.until(&mut running, "the first page", |s| s.set_rows() > 0);
        let before: Vec<ThreadKey> = shown.rows.iter().map(key).collect();
        shown.list.day_changed();
        shown.until(&mut running, "the rows again", |s| {
            matches!(s.log.last(), Some(Heard::Replace { .. }))
        });
        let after: Vec<ThreadKey> = shown.rows.iter().map(key).collect();
        assert_eq!(before, after, "{mode:?}: the same rows, in the same order");
    }
}

#[test]
fn the_list_look_follows_the_settings() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        let look = running.wait(30, mail.list_look()).unwrap();
        assert_eq!(
            look.density,
            mailrs_ffi::DensityKind::Comfortable,
            "{mode:?}"
        );
        assert_eq!(look.preview_lines, 2, "{mode:?}");
        assert_eq!(
            look.palette.len(),
            mailrs_client::format::PALETTE.len(),
            "{mode:?}: the colors a hue or an account dot indexes"
        );
        assert!(
            look.palette.iter().all(|hex| hex.starts_with('#')),
            "{mode:?}"
        );
        assert!(
            look.show_avatars && look.bold_unread && !look.bold_senders,
            "{mode:?}"
        );
        change_settings(&mut running, |settings| {
            settings.list_density = mailrs_client::settings::ListDensity::Compact;
            settings.preview_lines = mailrs_client::settings::PreviewLines::One;
            settings.list_layout = mailrs_client::settings::ListLayout::FullWidth;
        });
        running.mail.accounts_changed();
        let mail = Arc::clone(&running.mail);
        let look = running.wait(30, mail.list_look()).unwrap();
        assert_eq!(look.density, mailrs_ffi::DensityKind::Compact, "{mode:?}");
        assert_eq!(look.preview_lines, 1, "{mode:?}");
        assert!(
            look.one_at_a_time,
            "{mode:?}: full width shows the list or the thread"
        );
    }
}

fn last_header(shown: &Shown) -> Option<mailrs_ffi::ListHeader> {
    shown.log.iter().rev().find_map(|heard| match heard {
        Heard::Header { header } => Some(header.clone()),
        _ => None,
    })
}

#[test]
fn unread_only_lists_only_unread_rows() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mut shown = Shown::open(&running);
        shown.list.show(unified(StandardBox::Inbox));
        shown.until(&mut running, "the first page", |s| s.set_rows() > 0);
        let all = shown.rows.len();
        assert!(
            shown.rows.iter().any(|row| !row.unread),
            "{mode:?}: the demo has read mail"
        );
        let before = shown.set_rows();
        shown.list.set_filter(mailrs_ffi::ListFilterData {
            unread: true,
            flagged: false,
            attachments: false,
        });
        shown.until(&mut running, "the filtered page", |s| s.set_rows() > before);
        assert!(!shown.rows.is_empty() && shown.rows.len() < all, "{mode:?}");
        assert!(shown.rows.iter().all(|row| row.unread), "{mode:?}");
    }
}

#[test]
fn a_sort_change_is_saved_and_relists() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mut shown = Shown::open(&running);
        shown.list.show(unified(StandardBox::Inbox));
        shown.until(&mut running, "the first page", |s| s.set_rows() > 0);
        let before = shown.set_rows();
        shown.list.set_sort(mailrs_ffi::SortData {
            by: mailrs_ffi::SortByKind::From,
            reversed: false,
        });
        shown.until(&mut running, "the sorted page", |s| s.set_rows() > before);
        let names: Vec<String> = shown
            .rows
            .iter()
            .map(|row| row.from.to_lowercase())
            .collect();
        let mut sorted = names.clone();
        sorted.sort();
        assert_eq!(names, sorted, "{mode:?}: A to Z by sender");
        let mail = Arc::clone(&running.mail);
        let look = running.wait(30, mail.list_look()).unwrap();
        assert_eq!(
            look.sort.by,
            mailrs_ffi::SortByKind::From,
            "{mode:?}: saved"
        );
    }
}

#[test]
fn the_header_says_what_the_list_is() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mut shown = Shown::open(&running);
        shown.list.show(unified(StandardBox::Inbox));
        shown.until(&mut running, "the first page and its header", |s| {
            s.set_rows() > 0 && last_header(s).is_some()
        });
        let header = last_header(&shown).unwrap();
        assert_eq!(
            header.title,
            Mailbox::Unified(Standard::Inbox).title(),
            "{mode:?}"
        );
        assert!(header.sorted, "{mode:?}: a stored list takes the sort");
    }
}

#[test]
fn an_empty_search_says_why() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mut shown = Shown::open(&running);
        shown.list.show(unified(StandardBox::Inbox));
        shown.until(&mut running, "the first page", |s| s.set_rows() > 0);
        shown.list.search("zzzzqqqqxxxx".into());
        shown.until(&mut running, "an empty page with its header", |s| {
            s.rows.is_empty()
                && last_header(s).is_some_and(|h| !h.empty.title.is_empty())
                && s.log
                    .iter()
                    .filter(|h| matches!(h, Heard::SetRows { .. }))
                    .count()
                    >= 2
        });
    }
}

#[test]
fn the_selection_page_follows_the_rows() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mut shown = Shown::open(&running);
        shown.list.show(unified(StandardBox::Inbox));
        shown.until(&mut running, "the first page", |s| s.set_rows() > 0);
        let keys: Vec<ThreadKey> = shown.rows.iter().take(3).map(key).collect();
        let list = Arc::clone(&shown.list);
        let selection = running
            .wait(30, async move { list.selection(keys).await })
            .unwrap();
        assert_eq!(selection.title, "3 Conversations Selected", "{mode:?}");
        assert_eq!(
            selection.any_unread,
            shown.rows.iter().take(3).any(|row| row.unread),
            "{mode:?}"
        );
    }
}

/// Holds back the first answer for the inbox until the test lets it go.
#[test]
fn closing_the_list_drops_a_filtered_answer() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let (held, holding) = async_channel::unbounded();
        let (release, released) = futures::channel::oneshot::channel();
        let hold = Arc::new(HoldInbox {
            held,
            release: Mutex::new(Some(released)),
        });
        let (sink, heard) = async_channel::unbounded();
        let list = PenguinMail::open_list_holding(
            &Arc::clone(&running.mail),
            Arc::new(Recorder(sink)),
            hold,
        );
        list.show(unified(StandardBox::Inbox));
        running.wait(30, holding.recv()).unwrap();
        list.set_filter(mailrs_ffi::ListFilterData {
            unread: true,
            flagged: false,
            attachments: false,
        });
        // What the list said before the reader left is not in question.
        std::thread::sleep(std::time::Duration::from_millis(300));
        while heard.try_recv().is_ok() {}
        // The reader leaves while the answer is still out.
        drop(list);
        release.send(()).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(600));
        assert!(
            heard.try_recv().is_err(),
            "{mode:?}: a closed list hears nothing"
        );
    }
}

fn bar_of(running: &mut Running, shown: &Shown) -> Option<mailrs_ffi::CategoryBarData> {
    let list = Arc::clone(&shown.list);
    running
        .wait(30, async move { list.category_bar().await })
        .unwrap()
}

#[test]
fn the_demo_gmail_inbox_has_its_categories() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mut shown = Shown::open(&running);
        shown.list.show(unified(StandardBox::Inbox));
        shown.until(&mut running, "the first page", |s| s.set_rows() > 0);
        let Some(bar) = bar_of(&mut running, &shown) else {
            panic!("{mode:?}: the inbox shows a bar");
        };
        let titles: Vec<&str> = bar.chips.iter().map(|c| c.title.as_str()).collect();
        assert_eq!(
            titles,
            ["All", "Primary", "Updates", "Promotions", "Social"],
            "{mode:?}"
        );
        // A mailbox that is not an inbox shows none.
        shown.list.show(unified(StandardBox::Sent));
        shown.until(&mut running, "sent", |s| s.set_rows() > 1);
        assert!(
            bar_of(&mut running, &shown).is_none(),
            "{mode:?}: Sent has no bar"
        );
    }
}

#[test]
fn choosing_promotions_lists_promotions() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mut shown = Shown::open(&running);
        shown.list.show(unified(StandardBox::Inbox));
        shown.until(&mut running, "the first page", |s| s.set_rows() > 0);
        let first = bar_of(&mut running, &shown).expect("a bar");
        let before = shown.set_rows();
        let other = if first.selected == mailrs_ffi::CategoryKind::Promotions {
            mailrs_ffi::CategoryKind::Social
        } else {
            mailrs_ffi::CategoryKind::Promotions
        };
        shown.list.show_category(other);
        shown.until(&mut running, "the list again", |s| s.set_rows() > before);
        let after = bar_of(&mut running, &shown).expect("a bar");
        assert_eq!(after.selected, other, "{mode:?}: Rust keeps the tab chosen");
    }
}

/// The dots of the rows an account owns in All Inboxes.
fn dots_of(shown: &Shown, account: i64) -> Vec<Option<u32>> {
    shown
        .rows
        .iter()
        .filter(|row| row.account == account)
        .map(|row| row.account_dot)
        .collect()
}

fn dana(running: &mut Running) -> i64 {
    let mail = Arc::clone(&running.mail);
    running
        .wait(30, mail.accounts())
        .unwrap()
        .iter()
        .find(|a| a.email == "dana@fernwood.example")
        .unwrap()
        .id
}

#[test]
fn a_chosen_account_color_is_on_the_rows_from_the_first_list() {
    let _demo = demo_lock();
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("settings.toml");
    std::fs::write(&file, "[account_colors]\n\"dana@fernwood.example\" = 7\n").unwrap();
    let _var = crate::common::DemoVar::set("MAILRS_SETTINGS", &file);
    let mut running = Running::open(Mode::Thread);
    let mut shown = Shown::open(&running);
    shown.list.show(unified(StandardBox::Inbox));
    shown.until(&mut running, "the first page", |s| s.set_rows() > 0);
    let id = dana(&mut running);
    let dots = dots_of(&shown, id);
    assert!(!dots.is_empty());
    assert!(
        dots.iter().all(|dot| *dot == Some(7)),
        "the dot ignored the color chosen before the start: {dots:?}"
    );
}

/// The first list and the owner's start each read the accounts, in no set
/// order, so a list that relied on the other read drew the default colors
/// when it came first.
#[test]
fn a_list_wears_the_account_colors_whoever_read_them_last() {
    let _demo = demo_lock();
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("settings.toml");
    std::fs::write(&file, "[account_colors]\n\"Dana@Fernwood.example\" = 7\n").unwrap();
    let _var = crate::common::DemoVar::set("MAILRS_SETTINGS", &file);
    let mut running = Running::open(Mode::Thread);
    let mut first = Shown::open(&running);
    first.list.show(unified(StandardBox::Inbox));
    first.until(&mut running, "the first page", |s| s.set_rows() > 0);
    let id = dana(&mut running);
    // The start's read as it is before it answers: nothing chosen yet.
    let mail = Arc::clone(&running.mail);
    running
        .wait(
            30,
            mail.on_owner(|_| -> LocalBoxFuture<'static, ()> {
                Box::pin(async {
                    mailrs_client::format::set_account_colors(Default::default());
                    mailrs_client::format::set_account_labels(Default::default());
                })
            }),
        )
        .unwrap();
    let mut shown = Shown::open(&running);
    shown.list.show(unified(StandardBox::Inbox));
    shown.until(&mut running, "the second list", |s| s.set_rows() > 0);
    let dots = dots_of(&shown, id);
    assert!(!dots.is_empty());
    assert!(
        dots.iter().all(|dot| *dot == Some(7)),
        "the list ignored the chosen color: {dots:?}"
    );
    assert!(
        shown.rows.iter().all(|row| row.account_name.is_some()),
        "a row does not say whose it is"
    );
}

#[test]
fn a_color_chosen_now_reaches_the_rows_of_the_open_list() {
    let _demo = demo_lock();
    let mut running = Running::open(Mode::Thread);
    let mut shown = Shown::open(&running);
    shown.list.show(unified(StandardBox::Inbox));
    shown.until(&mut running, "the first page", |s| s.set_rows() > 0);
    let before = shown.set_rows();
    let id = dana(&mut running);
    assert!(dots_of(&shown, id).iter().all(|dot| *dot != Some(7)));
    crate::common::change_settings(&mut running, |settings| {
        settings
            .account_colors
            .insert("dana@fernwood.example".into(), 7);
    });
    running.mail.accounts_changed();
    shown.until(&mut running, "the list again", |s| s.set_rows() > before);
    assert!(
        dots_of(&shown, id).iter().all(|dot| *dot == Some(7)),
        "the dot kept the old color"
    );
}
