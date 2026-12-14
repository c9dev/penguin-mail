//! The thread list and the sidebar's accounts and mailboxes, as Swift
//! reads them, under both owners. A recording `ListSink` keeps the rows
//! the way a Swift list would: each call changes them as its name says.

mod common;

use std::rc::Rc;
use std::sync::{Arc, Mutex};

use common::{BOTH, Mode, Running, demo_lock};
use futures::future::{BoxFuture, LocalBoxFuture};
use mailrs_client::core::Core;
use mailrs_domain::Target;
use mailrs_ffi::{
    EngineEvent, Hold, ListHandle, ListSink, MailboxKey, PenguinMail, StandardBox, ThreadKey,
    ThreadRow,
};
use mailrs_sync::mailbox::Standard;
use mailrs_sync::{History, Loaded, MailAction, Mailbox, MovedFrom, Scope, TriageAction, View};

/// One call the sink heard.
#[derive(Debug, Clone)]
enum Heard {
    SetRows {
        rows: Vec<ThreadRow>,
        title: String,
        more: bool,
    },
    Append {
        rows: Vec<ThreadRow>,
    },
    Replace {
        rows: Vec<ThreadRow>,
    },
    DropRows {
        gone: Vec<ThreadKey>,
    },
    Loading,
    Failed {
        reason: String,
    },
}

struct Recorder(async_channel::Sender<Heard>);

impl ListSink for Recorder {
    fn set_rows(&self, rows: Vec<ThreadRow>, title: String, more: bool) {
        let _ = self.0.try_send(Heard::SetRows { rows, title, more });
    }
    fn append(&self, rows: Vec<ThreadRow>, _more: bool) {
        let _ = self.0.try_send(Heard::Append { rows });
    }
    fn replace(&self, rows: Vec<ThreadRow>) {
        let _ = self.0.try_send(Heard::Replace { rows });
    }
    fn drop_rows(&self, gone: Vec<ThreadKey>) {
        let _ = self.0.try_send(Heard::DropRows { gone });
    }
    fn loading(&self) {
        let _ = self.0.try_send(Heard::Loading);
    }
    fn failed(&self, reason: String) {
        let _ = self.0.try_send(Heard::Failed { reason });
    }
}

/// A list on screen: what the sink heard, in order, and the rows those
/// calls leave.
struct Shown {
    list: Arc<ListHandle>,
    heard: async_channel::Receiver<Heard>,
    log: Vec<Heard>,
    rows: Vec<ThreadRow>,
}

impl Shown {
    fn open(running: &Running) -> Shown {
        let (sink, heard) = async_channel::unbounded();
        let list = Arc::clone(&running.mail).open_list(Arc::new(Recorder(sink)));
        Shown::new(list, heard)
    }

    fn new(list: Arc<ListHandle>, heard: async_channel::Receiver<Heard>) -> Shown {
        Shown {
            list,
            heard,
            log: Vec::new(),
            rows: Vec::new(),
        }
    }

    /// Takes what the sink hears until `done` says the list is where the
    /// test wants it.
    fn until(&mut self, running: &mut Running, what: &str, done: impl Fn(&Shown) -> bool) {
        while !done(self) {
            let next = self.next(running, what);
            self.take(next);
        }
    }

    /// The next call the sink hears, waiting for `what`.
    fn next(&self, running: &mut Running, what: &str) -> Heard {
        let heard = self.heard.clone();
        running
            .wait_for(30, what, async move { heard.recv().await })
            .expect("the sink is open")
    }

    fn take(&mut self, heard: Heard) {
        match &heard {
            Heard::SetRows { rows, .. } | Heard::Replace { rows } => self.rows = rows.clone(),
            Heard::Append { rows } => self.rows.extend(rows.iter().cloned()),
            Heard::DropRows { gone } => self.rows.retain(|row| !gone.contains(&key(row))),
            Heard::Loading => self.rows.clear(),
            Heard::Failed { reason } => panic!("listing failed: {reason}"),
        }
        self.log.push(heard);
    }

    fn set_rows(&self) -> usize {
        self.log
            .iter()
            .filter(|heard| matches!(heard, Heard::SetRows { .. }))
            .count()
    }
}

fn key(row: &ThreadRow) -> ThreadKey {
    ThreadKey {
        account: row.account,
        thread_id: row.thread_id.clone(),
    }
}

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

/// The first account's Gmail inbox, which the demo pages through its
/// server: the one mailbox a `MailboxKey` names that holds more than a
/// page.
fn paged() -> MailboxKey {
    MailboxKey::Label {
        account: 1,
        id: "INBOX".into(),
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
        let grown = |s: &Shown| {
            let held: Vec<ThreadKey> = s.rows.iter().map(key).collect();
            held.len() > first.len() && first.iter().all(|row| held.contains(row))
        };
        // The demo's accounts start syncing as the list opens, and a
        // change they make lists the mailbox again; `more` waits for no
        // first page, so it is asked again after each.
        shown.list.more();
        while !grown(&shown) {
            let next = shown.next(&mut running, "the next page");
            let relisted = matches!(next, Heard::SetRows { more: true, .. });
            shown.take(next);
            if relisted && !grown(&shown) {
                shown.list.more();
            }
        }
        // A server page threads locally, so it may come as the whole list
        // so far rather than as rows to add; either way it follows the
        // first page and repeats none of it.
        let mut keys: Vec<ThreadKey> = shown.rows.iter().map(key).collect();
        let held = keys.len();
        keys.sort_by(|a, b| (a.account, &a.thread_id).cmp(&(b.account, &b.thread_id)));
        keys.dedup();
        assert_eq!(keys.len(), held, "{mode:?}: no row twice");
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
        mail.forward_accounts_changed();
        shown.until(&mut running, "its rows to go", |s| {
            !s.rows.iter().any(|row| row.account == gone)
        });
        assert!(!shown.rows.is_empty(), "{mode:?}: the other accounts stay");
        let events = running.events.clone();
        let heard = running.wait(30, async move {
            while let Ok(event) = events.recv().await {
                if event == EngineEvent::AccountsChanged {
                    return true;
                }
            }
            false
        });
        assert!(heard, "{mode:?}: Swift hears the accounts changed");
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
        MailboxKey::Unified { .. } => None,
        MailboxKey::Standard { account, .. } | MailboxKey::Label { account, .. } => Some(*account),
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
                .all(|row| matches!(row.key, MailboxKey::Unified { .. })),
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
    let mut running = Running::open_with(Mode::Hosted, Some(settings));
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
