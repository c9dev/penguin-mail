//! Opening a draft from Drafts, against the demo's sample draft.

use std::sync::Arc;

use crate::common::{BOTH, Running, demo_lock};
use crate::compose::{fernwood, on_owner};
use mailrs_domain::AccountId;
use mailrs_ffi::{DraftData, EditedDraft, FfiError, ThreadKey};

fn sample(account: AccountId) -> ThreadKey {
    ThreadKey {
        account,
        thread_id: "t-draft".into(),
        message_id: None,
    }
}

fn edit(running: &mut Running, key: ThreadKey) -> Result<DraftData, FfiError> {
    match pressed(running, key)? {
        EditedDraft::Opened { draft } => Ok(draft),
        other => panic!("no composer has the draft yet: {other:?}"),
    }
}

/// A press of Edit Draft.
fn pressed(running: &mut Running, key: ThreadKey) -> Result<EditedDraft, FfiError> {
    let mail = Arc::clone(&running.mail);
    running.wait(30, mail.edit_draft(key))
}

#[test]
fn editing_a_demo_draft_gives_its_draft_with_the_bcc() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let (account, _) = fernwood(&mut running);
        // Only the message as the server holds it carries the Bcc.
        let mail = Arc::clone(&running.mail);
        running
            .wait(
                30,
                mail.on_owner(
                    move |core| -> futures::future::LocalBoxFuture<'static, ()> {
                        Box::pin(async move {
                            core.demo_gmail(account).unwrap().with(|gmail| {
                                gmail.raws.insert(
                                    "draft-1".into(),
                                    b"From: Dana <dana@fernwood.example>\r\n\
                                  To: Priya Raman <priya@fernwood.example>\r\n\
                                  Bcc: Grace <grace@example.com>\r\n\
                                  Subject: Estimate check\r\n\
                                  MIME-Version: 1.0\r\n\
                                  Content-Type: text/plain; charset=utf-8\r\n\r\n\
                                  Priya,\r\n\r\nOctober holds if we move fast.\r\n"
                                        .to_vec(),
                                );
                            });
                        })
                    },
                ),
            )
            .unwrap();
        let got = edit(&mut running, sample(account)).expect("the draft opens");
        assert_eq!(got.subject, "Estimate check", "{mode:?}");
        assert!(
            got.to.iter().any(|a| a.contains("priya@fernwood.example")),
            "{mode:?}: {:?}",
            got.to
        );
        assert!(
            got.bcc.iter().any(|a| a.contains("grace@example.com")),
            "{mode:?}: {:?}",
            got.bcc
        );
        assert!(got.html.contains("October holds"), "{mode:?}: {}", got.html);
        assert!(got.locked.is_none(), "{mode:?}");
        // Saved again, it writes over the draft it opened.
        let mail = Arc::clone(&running.mail);
        let saved = running.wait(30, mail.save(got)).expect("it saves");
        assert_eq!(
            saved.draft_id, "demo-draft",
            "{mode:?}: over the draft it opened"
        );
    }
}

#[test]
fn a_conversation_with_no_draft_says_so() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let (account, _) = fernwood(&mut running);
        let err = edit(
            &mut running,
            ThreadKey {
                account,
                thread_id: "t-invoice".into(),
                message_id: None,
            },
        )
        .unwrap_err();
        assert!(err.to_string().contains("no draft"), "{mode:?}: {err}");
    }
}

#[test]
fn a_locked_draft_cannot_be_saved_or_sent() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let (account, _) = fernwood(&mut running);
        let got = edit(&mut running, sample(account)).expect("the draft opens");
        let mail = Arc::clone(&running.mail);
        let notice = "The server still holds this message.".to_string();
        running
            .wait(
                30,
                mail.pretend_reopened(got.clone(), Some(notice.clone()), None),
            )
            .unwrap();
        let mail = Arc::clone(&running.mail);
        let saved = running.wait(30, mail.save(got.clone()));
        assert!(
            matches!(&saved, Err(FfiError::Failed { reason }) if *reason == notice),
            "{mode:?}: {saved:?}"
        );
        let mail = Arc::clone(&running.mail);
        let sent = running.wait(
            30,
            mail.send(got.clone(), mailrs_ffi::SendWhenData::Now, None),
        );
        assert!(
            matches!(&sent, Err(FfiError::Failed { reason }) if *reason == notice),
            "{mode:?}: {sent:?}"
        );
        let mail = Arc::clone(&running.mail);
        let checked = running.wait(30, mail.check(got));
        assert!(checked.is_err(), "{mode:?}");
    }
}

#[test]
fn closing_a_reopened_draft_untouched_holds_it_again() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let (account, _) = fernwood(&mut running);
        let got = edit(&mut running, sample(account)).expect("the draft opens");
        // A draft nothing was called back for has nothing to hold.
        let mail = Arc::clone(&running.mail);
        assert_eq!(
            running.wait(30, mail.hold_unchanged(got.clone())).unwrap(),
            None,
            "{mode:?}"
        );
        // A Send Later row the demo's Gmail cannot hold: the words say it
        // goes from this computer.
        let mail = Arc::clone(&running.mail);
        let row = running
            .wait(
                30,
                mail.on_owner(
                    move |core| -> futures::future::LocalBoxFuture<'static, i64> {
                        Box::pin(async move {
                            let queued = mailrs_store::outbox::Queued {
                                account_id: account,
                                subject: "Estimate check".into(),
                                send_at: i64::MAX / 2,
                                raw: Some(b"To: a@example.com\r\n\r\nhi".to_vec()),
                                ..Default::default()
                            };
                            core.write(move |c| mailrs_store::outbox::put(c, &queued))
                                .await
                                .unwrap()
                        })
                    },
                ),
            )
            .unwrap();
        let mail = Arc::clone(&running.mail);
        running
            .wait(30, mail.pretend_reopened(got.clone(), None, Some(row)))
            .unwrap();
        let mail = Arc::clone(&running.mail);
        let words = running.wait(30, mail.hold_unchanged(got.clone())).unwrap();
        assert!(
            words
                .as_deref()
                .is_some_and(|w| w.contains("sends it at its hour")),
            "{mode:?}: {words:?}"
        );
        // Once only.
        let mail = Arc::clone(&running.mail);
        assert_eq!(
            running.wait(30, mail.hold_unchanged(got)).unwrap(),
            None,
            "{mode:?}"
        );
    }
}

/// The conversation the demo's draft is in once the store heard of the
/// message its last save made.
fn the_draft_now(running: &mut Running, account: AccountId) -> ThreadKey {
    let thread = on_owner(running, move |core| {
        Box::pin(async move {
            let message = core
                .demo_gmail(account)
                .unwrap()
                .with(|gmail| gmail.draft_messages["demo-draft"].clone());
            for _ in 0..200 {
                let id = message.clone();
                let found = core
                    .read(move |c| mailrs_store::messages::thread_id_of(c, account, &id))
                    .await
                    .unwrap();
                if let Some(thread) = found {
                    return thread;
                }
                core.poke(account);
                core.call(async {
                    tokio::time::sleep(std::time::Duration::from_millis(25)).await;
                    Ok::<_, anyhow::Error>(())
                })
                .await
                .unwrap();
            }
            panic!("the store never heard of {message}");
        })
    });
    ThreadKey {
        account,
        thread_id: thread,
        message_id: None,
    }
}

#[test]
fn a_second_press_of_edit_draft_finds_the_composer_that_has_it() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let (account, _) = fernwood(&mut running);
        let first = edit(&mut running, sample(account)).expect("the draft opens");
        let open = EditedDraft::Open {
            composer: first.composer,
        };
        assert_eq!(pressed(&mut running, sample(account)).unwrap(), open);
        // A save gives the draft a new message; the row then names that one.
        let mail = Arc::clone(&running.mail);
        running.wait(30, mail.save(first.clone())).expect("it saves");
        let row = the_draft_now(&mut running, account);
        assert_ne!(row, sample(account), "{mode:?}: the save moved the row");
        assert_eq!(
            pressed(&mut running, row.clone()).unwrap(),
            open,
            "{mode:?}: after a save"
        );
        let mail = Arc::clone(&running.mail);
        running.wait(30, mail.close_composer(first)).unwrap();
        edit(&mut running, row).expect("a closed composer frees its draft");
    }
}

#[test]
fn two_presses_at_once_open_one_composer() {
    let _demo = demo_lock();
    let mut running = Running::open(BOTH[0]);
    let (account, _) = fernwood(&mut running);
    let (one, two) = (Arc::clone(&running.mail), Arc::clone(&running.mail));
    let (first, second) = running.wait(30, async move {
        futures::join!(one.edit_draft(sample(account)), two.edit_draft(sample(account)))
    });
    // Each reads the store before it asks for the draft, so either may win.
    let opened = |got: &_| matches!(got, Ok(EditedDraft::Opened { .. }));
    let waits = |got: &_| matches!(got, Ok(EditedDraft::Loading | EditedDraft::Open { .. }));
    assert!(
        (opened(&first) && waits(&second)) || (waits(&first) && opened(&second)),
        "{first:?} {second:?}"
    );
}

/// Puts the demo's draft in Send Later, to go at `send_at`.
fn schedule(running: &mut Running, account: AccountId, send_at: i64) {
    on_owner(running, move |core| {
        Box::pin(async move {
            let queued = mailrs_store::outbox::Queued {
                account_id: account,
                draft_id: Some("demo-draft".into()),
                subject: "Estimate check".into(),
                send_at,
                ..Default::default()
            };
            core.write(move |c| mailrs_store::outbox::put(c, &queued))
                .await
                .unwrap();
        })
    });
}

#[test]
fn a_send_later_message_says_when_its_hour_passed_with_the_window_open() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let (account, _) = fernwood(&mut running);
        let soon = mailrs_sync::now_millis() + 1_500;
        schedule(&mut running, account, soon);
        let got = edit(&mut running, sample(account)).expect("the draft opens");
        assert_eq!(got.send_at, Some(soon), "{mode:?}");
        let mail = Arc::clone(&running.mail);
        let early = running.wait(30, mail.hour_passed(got.composer)).unwrap();
        assert_eq!(early, None, "{mode:?}: its hour is not here yet");
        std::thread::sleep(std::time::Duration::from_millis(1_600));
        let mail = Arc::clone(&running.mail);
        assert_eq!(
            running.wait(30, mail.hour_passed(got.composer)).unwrap().as_deref(),
            Some("Its time has passed. Send it now or pick a new time."),
            "{mode:?}"
        );
        let mail = Arc::clone(&running.mail);
        let again = running.wait(30, mail.hour_passed(got.composer)).unwrap();
        assert_eq!(again, None, "{mode:?}: said once");
    }
}

#[test]
fn a_signed_save_says_the_message_left_send_later() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let (account, _) = fernwood(&mut running);
        schedule(&mut running, account, i64::MAX / 2);
        let mut got = edit(&mut running, sample(account)).expect("the draft opens");
        let mail = Arc::clone(&running.mail);
        let saved = running.wait(30, mail.save(got.clone())).unwrap();
        assert_eq!(saved.unscheduled, None, "{mode:?}: it still goes at its hour");
        got.sign = true;
        let mail = Arc::clone(&running.mail);
        let saved = running.wait(30, mail.save(got)).unwrap();
        assert_eq!(
            saved.unscheduled.as_deref(),
            Some("Saved as a draft. Choose Send Later again to send it signed or encrypted."),
            "{mode:?}"
        );
    }
}
