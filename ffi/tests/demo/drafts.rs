//! Opening a draft from Drafts, against the demo's sample draft.

use std::sync::Arc;

use crate::common::{BOTH, Running, demo_lock};
use crate::compose::fernwood;
use mailrs_domain::AccountId;
use mailrs_ffi::{DraftData, FfiError, ThreadKey};

fn sample(account: AccountId) -> ThreadKey {
    ThreadKey {
        account,
        thread_id: "t-draft".into(),
        message_id: None,
    }
}

fn edit(running: &mut Running, key: ThreadKey) -> Result<DraftData, FfiError> {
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
        assert_eq!(saved, "demo-draft", "{mode:?}: over the draft it opened");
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
