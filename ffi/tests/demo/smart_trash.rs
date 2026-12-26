//! Trashing from a smart mailbox: the Sent messages that keep a
//! conversation in it go too, after a question with Don't Ask Again. The
//! demo's Fastmail account sent "Water butts" and has had no reply.

use std::sync::Arc;

use mailrs_client::settings::Settings;
use mailrs_domain::smart::{Condition, Field, SmartMailbox};
use mailrs_ffi::{ActOutcome, MailCommand, MailboxKey, ThreadKey};

use crate::common::list::{Shown, key};
use crate::common::{BOTH, Running, change_settings, demo_lock, settings_path};

fn act(running: &mut Running, threads: Vec<ThreadKey>, from: MailboxKey) -> ActOutcome {
    let mail = Arc::clone(&running.mail);
    let answer = running.call(async move { mail.act(MailCommand::Trash, threads, from).await });
    running
        .wait(30, async move { answer.recv().await.unwrap() })
        .expect("the action starts")
}

fn answer(running: &mut Running, token: u64, yes: bool, remember: bool) -> ActOutcome {
    let mail = Arc::clone(&running.mail);
    let answer = running.call(async move { mail.answer_remembering(token, yes, remember).await });
    running
        .wait(30, async move { answer.recv().await.unwrap() })
        .expect("the answer is taken")
}

fn allowed(running: &mut Running) -> bool {
    let path = settings_path(running);
    Settings::load(&path)
        .smart_mailboxes
        .iter()
        .any(|m| m.id == "butts" && m.trash_sent_without_asking)
}

#[test]
fn trashing_from_a_smart_mailbox_asks_about_its_sent_messages() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        change_settings(&mut running, |s| {
            s.smart_mailboxes.push(SmartMailbox {
                id: "butts".into(),
                name: "Butts".into(),
                account: None,
                match_all: true,
                conditions: vec![Condition {
                    field: Field::Subject,
                    value: "Water butts".into(),
                }],
                unread_count: Default::default(),
                trash_sent_without_asking: false,
            });
        });
        running.mail.accounts_changed();
        let smart = MailboxKey::Smart { id: "butts".into() };
        let mut shown = Shown::open(&running);
        shown.list.show(smart.clone());
        shown.until(&mut running, "the Water butts row", |s| {
            s.rows.iter().any(|row| row.subject == "Water butts")
        });
        let row = shown
            .rows
            .iter()
            .find(|row| row.subject == "Water butts")
            .cloned()
            .unwrap();
        let butts = key(&row);

        let asked = act(&mut running, vec![butts.clone()], smart.clone());
        let question = asked
            .question
            .clone()
            .expect("the Sent message is asked about");
        assert_eq!(
            question.heading, "Also Move Sent Messages to Trash?",
            "{mode:?}"
        );
        assert!(
            question.body.contains("“Butts”"),
            "{mode:?}: {}",
            question.body
        );
        assert_eq!(question.verb, "Move to Trash", "{mode:?}");
        assert_eq!(
            question.remember.as_deref(),
            Some("Don't Ask Again for This Smart Mailbox"),
            "{mode:?}"
        );
        assert!(
            asked.toast.is_none() && asked.undo.is_none(),
            "{mode:?}: nothing moved yet"
        );

        // Cancel trashes nothing.
        let no = answer(&mut running, question.token, false, false);
        assert!(no.undo.is_none() && no.toast.is_none(), "{mode:?}: {no:?}");
        assert!(!allowed(&mut running), "{mode:?}");

        // Yes, with the box ticked, trashes it and keeps the yes.
        let again = act(&mut running, vec![butts.clone()], smart.clone());
        let token = again.question.expect("asked again").token;
        let yes = answer(&mut running, token, true, true);
        assert!(
            yes.toast.is_some() && yes.undo.is_some(),
            "{mode:?}: {yes:?}"
        );
        shown.until(&mut running, "the row to leave", |s| {
            !s.rows.iter().any(|row| key(row) == butts)
        });
        assert!(allowed(&mut running), "{mode:?}: Don't Ask Again is kept");
        running.mail.close();
    }
}
