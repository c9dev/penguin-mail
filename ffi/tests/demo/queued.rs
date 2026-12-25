//! Messages waiting to go out: the card above one, and Send Now, Edit,
//! Delete and Cancel Send, under both owners.

use std::sync::Arc;

use crate::common::list::Shown;
use crate::common::{BOTH, Running, demo_lock};
use mailrs_ffi::{
    ArticlePatch, AttachmentRow, CallOffKind, CommandId, ImageOffer, MailCommand, MailboxKey,
    QueuedButtonKind, ThemeKind, ThreadHandle, ThreadKey, ThreadSink,
};

struct Quiet;

impl ThreadSink for Quiet {
    fn whole(&self, _: String, _: String, _: bool) {}
    fn patch(&self, _: Vec<ArticlePatch>) {}
    fn attachments(&self, _: Vec<AttachmentRow>) {}
    fn offer_images(&self, _: Option<ImageOffer>) {}
    fn toast(&self, _: String) {}
    fn offer_remember(&self, _offer: Option<mailrs_ffi::RememberData>) {}
    fn translation(&self, _card: Option<mailrs_ffi::TranslationCardData>) {}
    fn seal(&self, _seal: Option<mailrs_ffi::SealData>) {}
    fn list_band(&self, _offered: bool) {}
    fn invitation(&self, _card: Option<mailrs_ffi::InvitationCardData>) {}
    fn cleared(&self) {}
}

/// The rows the Outbox lists in `mailbox`.
fn rows(running: &mut Running, mailbox: MailboxKey) -> Vec<ThreadKey> {
    let mut shown = Shown::open(running);
    shown.list.show(mailbox.clone());
    shown.until(running, "the rows", |s| {
        s.set_rows() > 0 && s.showing() == Some(&mailbox)
    });
    shown.rows.iter().map(crate::common::list::key).collect()
}

fn card(running: &mut Running, thread: &Arc<ThreadHandle>) -> Option<mailrs_ffi::QueuedCardData> {
    let thread = Arc::clone(thread);
    running
        .wait(30, async move { thread.queued_card().await })
        .unwrap()
}

#[test]
fn a_stuck_message_offers_edit_send_now_and_delete() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let queued = rows(&mut running, MailboxKey::Outbox);
        assert!(!queued.is_empty(), "{mode:?}: the demo has a stuck message");
        let thread = Arc::clone(&running.mail).open_thread(Arc::new(Quiet), ThemeKind::Light);
        thread.show(queued[0].clone());
        let mut found = None;
        for _ in 0..200 {
            found = card(&mut running, &thread);
            if found.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let found = found.expect("the card");
        let kinds: Vec<QueuedButtonKind> = found.buttons.iter().map(|b| b.kind).collect();
        assert_eq!(
            kinds,
            [
                QueuedButtonKind::Edit,
                QueuedButtonKind::SendNow,
                QueuedButtonKind::Delete
            ],
            "{mode:?}"
        );
        assert_eq!(found.title, "This message has not been sent", "{mode:?}");
    }
}

#[test]
fn editing_a_queued_message_takes_it_out_and_gives_its_draft() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let queued = rows(&mut running, MailboxKey::Outbox);
        let key = queued[0].clone();
        let mail = Arc::clone(&running.mail);
        let draft = running
            .wait(30, async move { mail.edit_queued(key).await })
            .expect("the draft");
        assert!(
            !draft.subject.is_empty() && !draft.to.is_empty(),
            "{mode:?}: {draft:?}"
        );
        let now = rows_after(&mut running);
        assert_eq!(now, queued.len() - 1, "{mode:?}: it left the outbox");
    }
}

/// How many rows the Outbox lists now.
fn rows_after(running: &mut Running) -> usize {
    let mut shown = Shown::open(running);
    shown.list.show(MailboxKey::Outbox);
    shown.until(running, "the outbox", |s| {
        s.showing() == Some(&MailboxKey::Outbox)
    });
    std::thread::sleep(std::time::Duration::from_millis(500));
    shown.until(running, "its rows", |s| {
        s.showing() == Some(&MailboxKey::Outbox)
    });
    shown.rows.len()
}

#[test]
fn deleting_a_queued_message_says_it_will_not_be_sent() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let queued = rows(&mut running, MailboxKey::Outbox);
        let mail = Arc::clone(&running.mail);
        let keys = vec![queued[0].clone()];
        let line = running
            .wait(30, async move { mail.drop_queued(keys).await })
            .expect("a line");
        assert_eq!(line, "Deleted. It will not be sent.", "{mode:?}");
    }
}

/// Delete in these two lists takes nothing to the Trash. Rust names what it
/// calls off and leaves the message alone until Swift asks for it, since a
/// message the server cannot take back has to open in a composer.
#[test]
fn delete_in_the_outbox_and_send_later_calls_the_message_off() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        for (from, kind, title) in [
            (MailboxKey::Outbox, CallOffKind::Queued, "Delete from Outbox"),
            (MailboxKey::Scheduled, CallOffKind::Scheduled, "Cancel Send"),
        ] {
            let waiting = rows(&mut running, from.clone());
            let keys = vec![waiting[0].clone()];
            let (mail, picked, at) = (Arc::clone(&running.mail), keys.clone(), from.clone());
            let states = running
                .wait(30, async move { mail.commands(picked, at).await })
                .unwrap();
            let trash = states.iter().find(|s| s.id == CommandId::Trash).unwrap();
            assert!(trash.on, "{mode:?}: {from:?}");
            assert_eq!(trash.title, title, "{mode:?}");
            let (mail, at) = (Arc::clone(&running.mail), from.clone());
            let outcome = running
                .wait(30, async move { mail.act(MailCommand::Trash, keys, at).await })
                .unwrap();
            assert_eq!(outcome.call_off, Some(kind), "{mode:?}");
            assert_eq!(outcome.question, None, "{mode:?}: GTK asks nothing here");
            assert_eq!(rows(&mut running, from), waiting, "{mode:?}: still waiting");
        }
    }
}

#[test]
fn canceling_a_scheduled_message_says_where_it_went() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let later = rows(&mut running, MailboxKey::Scheduled);
        assert!(
            !later.is_empty(),
            "{mode:?}: the demo has a Send Later message"
        );
        let mail = Arc::clone(&running.mail);
        let cancelled = running
            .wait(30, async move { mail.cancel_scheduled(later).await })
            .expect("the lines");
        assert!(!cancelled.lines.is_empty(), "{mode:?}: {cancelled:?}");
    }
}
