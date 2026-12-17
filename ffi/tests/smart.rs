//! Smart Mailboxes and VIPs, as Swift asks for them, under both owners.

mod common;

use std::sync::Arc;

use common::{BOTH, Running, demo_lock};
use mailrs_ffi::{
    MailboxKey, SmartConditionData, SmartEditorData, SmartEditorHandle, SmartEditorHold, SmartSaved,
};

fn open(running: &mut Running, id: Option<String>) -> Option<Arc<SmartEditorHandle>> {
    let mail = Arc::clone(&running.mail);
    running.wait(30, mail.open_smart_editor(id)).unwrap()
}

fn load(running: &mut Running, editor: &Arc<SmartEditorHandle>) -> SmartEditorData {
    let editor = Arc::clone(editor);
    running
        .wait(30, async move { editor.load().await })
        .unwrap()
        .expect("the editor loads")
}

fn smart_row(running: &mut Running, title: &str) -> Option<MailboxKey> {
    let mail = Arc::clone(&running.mail);
    let side = running
        .wait(30, async move { mail.sidebar(None).await })
        .unwrap();
    side.sections
        .iter()
        .flat_map(|s| s.rows.iter())
        .find(|row| row.title == title && matches!(row.key, MailboxKey::Smart { .. }))
        .map(|row| row.key.clone())
}

fn until_row(running: &mut Running, title: &str) -> MailboxKey {
    let limit = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        if let Some(key) = smart_row(running, title) {
            return key;
        }
        assert!(std::time::Instant::now() < limit, "{title} never showed");
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

fn save(
    running: &mut Running,
    editor: &Arc<SmartEditorHandle>,
    form: mailrs_ffi::SmartFormData,
) -> SmartSaved {
    let editor = Arc::clone(editor);
    running
        .wait(30, async move { editor.save(form).await })
        .unwrap()
}

#[test]
fn a_smart_mailbox_needs_a_name_and_a_condition() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let editor = open(&mut running, None).expect("a new editor");
        let data = load(&mut running, &editor);
        assert_eq!(data.choices.heading, "New Smart Mailbox", "{mode:?}");
        assert_eq!(data.choices.verb, "Create");
        assert!(
            data.choices.fields.len() >= 10 && data.choices.picks.len() >= 7,
            "{mode:?}"
        );
        let mut form = data.form.clone();
        let SmartSaved::Problem { line } = save(&mut running, &editor, form.clone()) else {
            panic!("{mode:?}: no name is turned down");
        };
        assert_eq!(line, "Give the mailbox a name", "{mode:?}");
        form.name = "Bills".into();
        let SmartSaved::Problem { line } = save(&mut running, &editor, form) else {
            panic!("{mode:?}: no value is turned down");
        };
        assert_eq!(line, "Add a condition with a value", "{mode:?}");
    }
}

#[test]
fn a_saved_smart_mailbox_shows_and_lists() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let editor = open(&mut running, None).unwrap();
        let mut form = load(&mut running, &editor).form;
        form.name = "From Dana".into();
        form.conditions = vec![SmartConditionData {
            field: 0,
            text: "dana".into(),
            picked: vec![],
        }];
        let saved = save(&mut running, &editor, form);
        assert!(
            matches!(saved, SmartSaved::Saved { .. }),
            "{mode:?}: {saved:?}"
        );
        until_row(&mut running, "From Dana");
        // The editor opens on what was saved.
        let SmartSaved::Saved { id } = saved else {
            unreachable!()
        };
        let again = open(&mut running, Some(id)).expect("it opens again");
        let data = load(&mut running, &again);
        assert_eq!(data.form.name, "From Dana");
        assert_eq!(data.choices.heading, "Edit Smart Mailbox");
        assert_eq!(data.form.conditions[0].text, "dana");
    }
}

#[test]
fn deleting_a_smart_mailbox_asks_first_then_removes_it() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let editor = open(&mut running, None).unwrap();
        let mut form = load(&mut running, &editor).form;
        form.name = "Scratch".into();
        form.conditions = vec![SmartConditionData {
            field: 2,
            text: "x".into(),
            picked: vec![],
        }];
        let SmartSaved::Saved { id } = save(&mut running, &editor, form) else {
            panic!("{mode:?}: saved");
        };
        let key = until_row(&mut running, "Scratch");
        assert_eq!(key, MailboxKey::Smart { id: id.clone() });
        let (mail, ask) = (Arc::clone(&running.mail), id.clone());
        let question = running
            .wait(30, async move { mail.smart_delete_question(ask).await })
            .unwrap()
            .expect("a question");
        assert_eq!(question.heading, "Delete “Scratch”?", "{mode:?}");
        running.mail.delete_smart(id);
        let limit = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while smart_row(&mut running, "Scratch").is_some() {
            assert!(std::time::Instant::now() < limit, "{mode:?}: it never went");
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
}

#[test]
fn toggling_a_vip_adds_the_vip_row_and_says_so() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        let added = running
            .wait(30, async move {
                mail.toggle_vip("ann@example.org".into(), "Ann".into(), "Ann".into())
                    .await
            })
            .unwrap();
        assert_eq!(added, "Added Ann to VIPs", "{mode:?}");
        let mail = Arc::clone(&running.mail);
        let removed = running
            .wait(30, async move {
                mail.toggle_vip("ann@example.org".into(), "Ann".into(), "Ann".into())
                    .await
            })
            .unwrap();
        assert_eq!(removed, "Removed Ann from VIPs", "{mode:?}");
    }
}

struct Hold {
    reached: async_channel::Sender<()>,
    release: async_channel::Receiver<()>,
}

impl SmartEditorHold for Hold {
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
fn closing_the_editor_drops_its_answer_and_keeps_the_save() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let plain = open(&mut running, None).unwrap();
        let mut form = load(&mut running, &plain).form;
        form.name = "Kept".into();
        form.conditions = vec![SmartConditionData {
            field: 2,
            text: "x".into(),
            picked: vec![],
        }];
        let (reached, reaching) = async_channel::bounded(1);
        let (let_go, release) = async_channel::bounded(1);
        let mail = Arc::clone(&running.mail);
        let held = running
            .wait(
                30,
                mail.open_smart_editor_holding(None, Arc::new(Hold { reached, release })),
            )
            .unwrap()
            .unwrap();
        let late = running.call({
            let held = Arc::clone(&held);
            async move { held.save(form).await }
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
        assert_eq!(
            answer,
            SmartSaved::Nothing,
            "{mode:?}: the answer was dropped"
        );
        until_row(&mut running, "Kept");
        running.mail.close();
    }
}

#[test]
fn a_sender_card_follows_the_vip_list() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let ask = |running: &mut Running| {
            let mail = Arc::clone(&running.mail);
            running
                .wait(30, async move {
                    mail.sender_card("Dana@Example.org".into()).await
                })
                .unwrap()
        };
        let before = ask(&mut running);
        assert!(!before.is_vip, "{mode:?}");
        assert_eq!(before.vip_title, "Add to VIPs");
        assert_eq!(before.copy_title, "Copy Address");
        let mail = Arc::clone(&running.mail);
        running
            .wait(30, async move {
                mail.toggle_vip("dana@example.org".into(), "Dana".into(), "Dana".into())
                    .await
            })
            .unwrap();
        let after = ask(&mut running);
        assert!(after.is_vip && after.name == "Dana", "{mode:?}: {after:?}");
        assert_eq!(
            after.vip_title, "Remove from VIPs",
            "{mode:?}: the address matches in any case"
        );
    }
}
