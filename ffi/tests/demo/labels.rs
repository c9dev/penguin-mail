//! The label and folder picker, as Swift asks for it, under both owners.

use std::sync::Arc;

use crate::common::list::{Shown, key};
use crate::common::{BOTH, Running, demo_lock};
use mailrs_ffi::{
    LabelPickerData, LabelPickerHandle, LabelPickerHold, MailboxKey, PickMarkKind, StandardBox,
    ThreadKey,
};

/// An account's Inbox, and the key of its first row.
fn first_row(running: &mut Running, account: i64) -> (MailboxKey, ThreadKey) {
    let inbox = MailboxKey::Standard {
        account,
        standard: StandardBox::Inbox,
    };
    let mut shown = Shown::open(running);
    shown.list.show(inbox.clone());
    shown.until(running, "the inbox", |s| {
        s.showing() == Some(&inbox) && s.set_rows() > 0
    });
    (inbox, key(&shown.rows[0]))
}

fn open(
    running: &mut Running,
    keys: Vec<ThreadKey>,
    from: MailboxKey,
) -> (Arc<LabelPickerHandle>, LabelPickerData) {
    let mail = Arc::clone(&running.mail);
    let handle = running
        .wait(30, mail.open_label_picker(keys, from))
        .expect("the picker opens");
    let h = Arc::clone(&handle);
    let data = running
        .wait(30, async move { h.rows().await })
        .unwrap()
        .expect("the rows arrive");
    (handle, data)
}

/// Opens the picker again until the row called `name` is marked `mark`:
/// an action answers once it has started, and the store changes after.
fn until_marked(
    running: &mut Running,
    row: &ThreadKey,
    from: &MailboxKey,
    name: &str,
    mark: PickMarkKind,
) -> LabelPickerData {
    let limit = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        let (picker, data) = open(running, vec![row.clone()], from.clone());
        picker.close();
        if data.rows.iter().any(|r| r.name == name && r.mark == mark) {
            return data;
        }
        assert!(
            std::time::Instant::now() < limit,
            "{name} never became {mark:?}: {data:?}"
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

fn accounts(running: &mut Running) -> Vec<(i64, String)> {
    let mail = Arc::clone(&running.mail);
    running
        .wait(30, mail.accounts())
        .unwrap()
        .into_iter()
        .map(|a| (a.id, a.email))
        .collect()
}

/// The first demo account whose picker files by label, or by folder.
fn account_filing(running: &mut Running, labels: bool) -> (i64, MailboxKey, ThreadKey) {
    for (id, _) in accounts(running) {
        let (inbox, row) = first_row(running, id);
        let (picker, data) = open(running, vec![row.clone()], inbox.clone());
        picker.close();
        if (data.title == "Labels") == labels && data.message.is_none()
            || data.new_item.is_some() && (data.title == "Labels") == labels
        {
            return (id, inbox, row);
        }
    }
    panic!(
        "no demo account files by {}",
        if labels { "label" } else { "folder" }
    );
}

#[test]
fn a_new_label_is_created_and_applied() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let (_, inbox, row) = account_filing(&mut running, true);
        let (picker, before) = open(&mut running, vec![row.clone()], inbox.clone());
        assert_eq!(before.title, "Labels", "{mode:?}");
        assert!(before.new_item.is_some(), "{mode:?}: a label can be made");
        let p = Arc::clone(&picker);
        let outcome = running
            .wait(
                60,
                async move { p.create_and_apply("Receipts".into()).await },
            )
            .unwrap();
        assert!(
            outcome.undo.is_some(),
            "{mode:?}: one Undo for the label: {outcome:?}"
        );
        let after = until_marked(&mut running, &row, &inbox, "Receipts", PickMarkKind::On);
        let made = after.rows.iter().find(|r| r.name == "Receipts").unwrap();
        assert!(made.spoken.contains("on this mail"), "{mode:?}");
    }
}

#[test]
fn labeling_a_demo_gmail_thread_adds_and_removes_the_label() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let (_, inbox, row) = account_filing(&mut running, true);
        let (picker, _) = open(&mut running, vec![row.clone()], inbox.clone());
        let p = Arc::clone(&picker);
        running
            .wait(60, async move { p.create_and_apply("Travel".into()).await })
            .unwrap();
        let data = until_marked(&mut running, &row, &inbox, "Travel", PickMarkKind::On);
        let (picker, _) = open(&mut running, vec![row.clone()], inbox.clone());
        let travel = data
            .rows
            .iter()
            .find(|r| r.name == "Travel")
            .expect("listed")
            .clone();
        let (id, p) = (travel.id.clone(), Arc::clone(&picker));
        let taken = running
            .wait(60, async move { p.pick(id, None).await })
            .unwrap();
        assert!(
            taken.ask.is_none() && taken.outcome.undo.is_some(),
            "{mode:?}: {taken:?}"
        );
        until_marked(&mut running, &row, &inbox, "Travel", PickMarkKind::Off);
    }
}

fn until_gone(running: &mut Running, row: &ThreadKey, from: &MailboxKey) {
    let mut shown = Shown::open(running);
    shown.list.show(from.clone());
    shown.until(running, "the mail to leave", |s| {
        s.showing() == Some(from) && s.set_rows() > 0 && s.rows.iter().all(|r| key(r) != *row)
    });
}

/// Gmail's V, for a label made in the picker and for one picked: the label
/// goes on and the mail leaves the Inbox. Labels alone leaves it there.
#[test]
fn move_to_on_a_label_account_takes_the_mail_out_of_the_inbox() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        let (account, inbox, row) = account_filing(&mut running, true);
        let (labels, _) = open(&mut running, vec![row.clone()], inbox.clone());
        let stayed = running
            .wait(
                60,
                async move { labels.create_and_apply("Travel".into()).await },
            )
            .unwrap();
        assert!(!stayed.move_on, "{mode:?}: {stayed:?}");
        let data = until_marked(&mut running, &row, &inbox, "Travel", PickMarkKind::On);
        let travel = data.rows.iter().find(|r| r.name == "Travel").unwrap();

        let picker = running
            .wait(
                30,
                Arc::clone(&mail).open_move_picker(vec![row.clone()], inbox.clone()),
            )
            .unwrap();
        let moved = running
            .wait(60, async move {
                picker.create_and_apply("Receipts".into()).await
            })
            .unwrap();
        assert!(moved.move_on && moved.undo.is_some(), "{mode:?}: {moved:?}");
        until_gone(&mut running, &row, &inbox);

        let (_, next) = first_row(&mut running, account);
        assert_ne!(next, row, "{mode:?}");
        let picker = running
            .wait(
                30,
                Arc::clone(&mail).open_move_picker(vec![next.clone()], inbox.clone()),
            )
            .unwrap();
        let id = travel.id.clone();
        let moved = running
            .wait(60, async move { picker.pick(id, None).await })
            .unwrap();
        assert!(
            moved.outcome.move_on && moved.outcome.undo.is_some(),
            "{mode:?}: {moved:?}"
        );
        until_gone(&mut running, &next, &inbox);
    }
}

#[test]
fn moving_a_demo_imap_message_moves_it() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let (_, inbox, row) = account_filing(&mut running, false);
        let (picker, data) = open(&mut running, vec![row], inbox);
        assert_eq!(data.title, "Move to folder", "{mode:?}");
        assert_eq!(
            data.move_to_inbox,
            Some(false),
            "{mode:?}: it is in the Inbox already"
        );
        let target = data
            .rows
            .iter()
            .find(|r| r.enabled && r.mark == PickMarkKind::Off)
            .unwrap_or_else(|| panic!("{mode:?}: a folder to move to: {data:?}"))
            .clone();
        let p = Arc::clone(&picker);
        let moved = running
            .wait(60, async move { p.pick(target.id, None).await })
            .unwrap();
        assert!(
            moved
                .outcome
                .toast
                .as_deref()
                .is_some_and(|t| t.starts_with("Moved")),
            "{mode:?}: {moved:?}"
        );
        assert!(
            moved.outcome.move_on && moved.outcome.undo.is_some(),
            "{mode:?}"
        );
    }
}

#[test]
fn nothing_selected_says_to_select_mail() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let inbox = MailboxKey::Unified {
            standard: StandardBox::Inbox,
        };
        let (_p, data) = open(&mut running, vec![], inbox);
        assert!(
            data.message.is_some() && data.rows.is_empty(),
            "{mode:?}: {data:?}"
        );
    }
}

#[test]
fn a_label_one_account_lacks_asks_before_it_is_made() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mut rows = Vec::new();
        for (id, _) in accounts(&mut running) {
            let (inbox, row) = first_row(&mut running, id);
            let (picker, data) = open(&mut running, vec![row.clone()], inbox.clone());
            picker.close();
            if data.title == "Labels" && data.new_item.is_some() {
                rows.push((inbox, row));
            }
        }
        assert!(
            rows.len() >= 2,
            "{mode:?}: the demo has two accounts that label"
        );
        let (first_inbox, first) = rows[0].clone();
        let (picker, _) = open(&mut running, vec![first.clone()], first_inbox.clone());
        running
            .wait(60, async move {
                picker.create_and_apply("Only Here".into()).await
            })
            .unwrap();
        until_marked(
            &mut running,
            &first,
            &first_inbox,
            "Only Here",
            PickMarkKind::On,
        );
        let both = vec![first.clone(), rows[1].1.clone()];
        let unified = MailboxKey::Unified {
            standard: StandardBox::Inbox,
        };
        let (picker, data) = open(&mut running, both, unified);
        assert!(
            data.rows.iter().any(|r| r.name == "Only Here"),
            "{mode:?}: by name: {data:?}"
        );
        assert!(
            data.new_item.is_none(),
            "{mode:?}: no New Label across accounts"
        );
        let (p, id) = (Arc::clone(&picker), "Only Here".to_string());
        let asked = running
            .wait(30, async move { p.pick(id, None).await })
            .unwrap();
        let ask = asked.ask.expect("the second account lacks the label");
        assert_eq!(ask.create, "Create", "{mode:?}");
        assert_eq!(
            ask.only_existing.as_deref(),
            Some("Only Where It Exists"),
            "{mode:?}"
        );
        assert!(
            asked.outcome.undo.is_none(),
            "{mode:?}: nothing ran before the answer"
        );
        let (p, id) = (Arc::clone(&picker), "Only Here".to_string());
        let kept = running
            .wait(30, async move { p.pick(id, Some(false)).await })
            .unwrap();
        assert!(
            kept.ask.is_none() && kept.outcome.undo.is_some(),
            "{mode:?}: {kept:?}"
        );
    }
}

struct Hold {
    reached: async_channel::Sender<()>,
    release: async_channel::Receiver<()>,
}

impl LabelPickerHold for Hold {
    fn answering(&self) -> Option<futures::future::BoxFuture<'static, ()>> {
        let reached = self.reached.clone();
        let release = self.release.clone();
        Some(Box::pin(async move {
            let _ = reached.send(()).await;
            let _ = release.recv().await;
        }))
    }
}

#[test]
fn closing_the_picker_drops_its_rows() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let (id, _) = accounts(&mut running).remove(0);
        let (inbox, row) = first_row(&mut running, id);
        let (reached, reaching) = async_channel::bounded(1);
        let (let_go, release) = async_channel::bounded(1);
        let mail = Arc::clone(&running.mail);
        let held = running
            .wait(
                30,
                mail.open_label_picker_holding(
                    vec![row],
                    inbox,
                    Arc::new(Hold { reached, release }),
                ),
            )
            .unwrap();
        let late = running.call({
            let held = Arc::clone(&held);
            async move { held.rows().await }
        });
        running.wait(30, async { reaching.recv().await }).unwrap();
        held.close();
        let mail = Arc::clone(&running.mail);
        assert!(
            !running.wait(30, mail.accounts()).unwrap().is_empty(),
            "the owner still answers"
        );
        let _ = let_go.try_send(());
        let answer = running
            .wait(30, async { late.recv().await })
            .unwrap()
            .unwrap();
        assert_eq!(answer, None, "{mode:?}: the rows were dropped");
        running.mail.close();
    }
}

fn open_tags(
    running: &mut Running,
    keys: Vec<ThreadKey>,
    from: MailboxKey,
) -> (Arc<LabelPickerHandle>, LabelPickerData) {
    let mail = Arc::clone(&running.mail);
    let handle = running
        .wait(30, mail.open_tag_picker(keys, from))
        .expect("the tags picker opens");
    let h = Arc::clone(&handle);
    let data = running
        .wait(30, async move { h.rows().await })
        .unwrap()
        .expect("the rows arrive");
    (handle, data)
}

/// Picks the tag `id` on `row`, then opens the Tags picker again until it
/// shows `then`: an action answers once it has started, and the store
/// changes after.
fn pick_tag(running: &mut Running, row: &ThreadKey, from: &MailboxKey, id: &str, then: PickMarkKind) {
    let (picker, _) = open_tags(running, vec![row.clone()], from.clone());
    let (p, id) = (Arc::clone(&picker), id.to_string());
    let picked = id.clone();
    running
        .wait(30, async move { p.pick(picked, None).await })
        .unwrap();
    picker.close();
    let limit = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        let (picker, data) = open_tags(running, vec![row.clone()], from.clone());
        picker.close();
        if data.rows.iter().any(|r| r.id == id && r.mark == then) {
            return;
        }
        assert!(std::time::Instant::now() < limit, "{id} never became {then:?}: {data:?}");
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

#[test]
fn the_tags_picker_puts_an_outlook_tag_on_and_takes_it_off() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let all = accounts(&mut running);
        let outlook = all
            .iter()
            .find(|(_, email)| email.ends_with("@outlook.com"))
            .expect("the demo's Outlook account")
            .0;
        let gmail = all.iter().find(|(id, _)| *id != outlook).unwrap().0;
        let (inbox, row) = first_row(&mut running, outlook);
        let (picker, data) = open_tags(&mut running, vec![row.clone()], inbox.clone());
        picker.close();
        assert_eq!(data.title, "Tags");
        assert_eq!(data.message, None, "{mode:?}");
        assert!(data.new_item.is_none(), "Outlook makes tags");
        let tag = data
            .rows
            .iter()
            .find(|r| r.mark == PickMarkKind::Off)
            .cloned()
            .expect("a tag not yet on the mail");
        assert!(tag.color.is_some(), "{mode:?}: {tag:?}");
        pick_tag(&mut running, &row, &inbox, &tag.id, PickMarkKind::On);
        pick_tag(&mut running, &row, &inbox, &tag.id, PickMarkKind::Off);

        let (_, other) = first_row(&mut running, gmail);
        let (picker, data) = open_tags(&mut running, vec![row, other], inbox);
        picker.close();
        assert_eq!(
            data.message.as_deref(),
            Some("Select mail from one account to tag it."),
            "{mode:?}"
        );
        running.mail.close();
    }
}
