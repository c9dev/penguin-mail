use std::collections::HashMap;
use std::sync::Arc;

use mailrs_domain::{Attachment, MailSet, Membership, MessageBody, Role, Target};
use mailrs_gmail::GmailError;
use mailrs_gmail::labels;
use mailrs_store::messages::Change;
use mailrs_store::outbox::{self, Queued};
use mailrs_store::{drafts, messages};

use super::{Connected, Harness, harness};
use crate::fake::{attachment_path, meta};
use crate::{
    AccountServices, AutoReplyService, BackendError, Cancelled, Outbox, Permitted, Posted,
    Reopened, now_millis, outbox_row,
};

/// Puts a draft's message in the store, as history replay does once the
/// draft reaches this computer.
async fn store_draft_message(h: &Harness, message_id: &str) {
    let message = meta(message_id, "t1", 1, &[labels::DRAFT]);
    let account_id = message.account_id;
    let upsert = Change::Upsert {
        meta: Box::new(message),
        generation: 1,
    };
    h.db.write(move |c| messages::apply(c, account_id, &[upsert]).map(drop))
        .await
        .unwrap();
}

/// What the store holds for `message_id`, whatever its labels say.
async fn stored_pair(h: &Harness, message_id: &str) -> Option<String> {
    let (account_id, message_id) = (h.account_id, message_id.to_string());
    h.db.read(move |c| drafts::draft_of(c, account_id, &message_id))
        .await
        .unwrap()
}

/// The demo's list shows a saved draft by its text, as Gmail's does,
/// rather than by a stand-in.
#[tokio::test]
async fn a_saved_draft_shows_its_own_words_in_the_fake() {
    let h = harness().await;
    h.fake.keep_sent_copies(h.account_id);
    let saved = h
        .sync
        .save_draft(
            b"Subject: Trail maps\r\nContent-Type: text/plain\r\n\r\nHere are the maps.".to_vec(),
            None,
            None,
        )
        .await
        .unwrap();
    let snippet = h
        .fake
        .with(|s| s.messages[&saved.message_id].snippet.clone());
    assert_eq!(snippet, "Here are the maps.");
}

/// Autosave gives a Gmail draft a new message each time. The old message
/// leaves the store with the save, not at the next history pass.
#[tokio::test]
async fn saving_a_gmail_draft_again_takes_its_old_message_out_of_the_store() {
    let h = harness().await;
    let first = h
        .sync
        .save_draft(b"draft one".to_vec(), None, None)
        .await
        .unwrap();
    store_draft_message(&h, &first.message_id).await;
    let second = h
        .sync
        .save_draft(b"draft two".to_vec(), None, Some(first.draft_id.clone()))
        .await
        .unwrap();
    assert_ne!(first.message_id, second.message_id);
    let (account_id, wanted) = (h.account_id, vec![first.message_id.clone()]);
    let left =
        h.db.read(move |c| messages::existing_ids(c, account_id, &wanted))
            .await
            .unwrap();
    assert!(left.is_empty(), "the replaced message stays: {left:?}");
}

#[tokio::test]
async fn sending_a_saved_draft_deletes_the_draft() {
    let h = harness().await;
    let draft = h
        .sync
        .save_draft(b"draft one".to_vec(), None, None)
        .await
        .unwrap()
        .draft_id;
    let same = h
        .sync
        .save_draft(b"draft two".to_vec(), None, Some(draft.clone()))
        .await
        .unwrap()
        .draft_id;
    assert_eq!(draft, same);
    assert_eq!(h.fake.with(|s| s.drafts[&draft].clone()), b"draft two");

    h.sync
        .send(b"final".to_vec(), Some("t1".into()), Some(draft.clone()))
        .await
        .unwrap();
    assert_eq!(
        h.fake.with(|s| s.sent.clone()),
        [(b"final".to_vec(), Some("t1".to_string()))]
    );
    assert!(h.fake.with(|s| s.drafts.is_empty()));
}

#[tokio::test]
async fn a_draft_already_gone_does_not_fail_the_send() {
    let h = harness().await;
    h.sync
        .send(b"final".to_vec(), None, Some("missing".into()))
        .await
        .unwrap();
    assert_eq!(h.fake.with(|s| s.sent.len()), 1);
}

#[tokio::test]
async fn saving_over_a_vanished_draft_creates_a_new_one() {
    let h = harness().await;
    let id = h
        .sync
        .save_draft(b"text".to_vec(), None, Some("gone".into()))
        .await
        .unwrap()
        .draft_id;
    assert_ne!(id, "gone");
    assert!(h.fake.with(|s| s.drafts.contains_key(&id)));
}

#[tokio::test]
async fn drafts_are_found_by_their_current_message() {
    let h = harness().await;
    let id = h
        .sync
        .save_draft(b"abc".to_vec(), None, None)
        .await
        .unwrap();
    let message = h.fake.with(|s| s.draft_messages[&id.draft_id].clone());
    assert_eq!(message, id.message_id);
    let id = id.draft_id;
    assert_eq!(h.sync.draft_id_for(&message).await.unwrap(), Some(id));
    assert_eq!(h.sync.draft_id_for("other").await.unwrap(), None);
}

/// Opening a draft used to page `drafts.list` over the whole account each
/// time, which an account with 200 drafts pays 2 calls and 10 units for.
/// Now the first open pays that and every later one pays nothing.
#[tokio::test]
async fn opening_a_draft_pages_gmail_once_for_the_whole_account() {
    let h = harness().await;
    // Gmail hands back 100 drafts a page.
    h.fake.with(|s| s.page_size = 100);
    for n in 0..200 {
        let (draft_id, message_id) = (format!("d{n}"), format!("m{n}"));
        h.fake.with(|s| {
            s.drafts.insert(draft_id.clone(), b"body".to_vec());
            s.draft_messages.insert(draft_id, message_id);
        });
        store_draft_message(&h, &format!("m{n}")).await;
    }
    h.fake.reset_usage();

    assert_eq!(
        h.sync.draft_id_for("m7").await.unwrap().as_deref(),
        Some("d7")
    );
    let paged = h.fake.usage();
    assert_eq!(paged.calls_to("users.drafts.list"), 2);
    assert_eq!(paged.units, 10);

    h.fake.reset_usage();
    for n in 0..200 {
        let found = h.sync.draft_id_for(&format!("m{n}")).await.unwrap();
        assert_eq!(found, Some(format!("d{n}")));
    }
    assert_eq!(h.fake.usage().calls, 0);
}

#[tokio::test]
async fn a_draft_this_app_saved_reopens_without_a_listing() {
    let h = harness().await;
    let saved = h
        .sync
        .save_draft(b"hello".to_vec(), None, None)
        .await
        .unwrap();
    store_draft_message(&h, &saved.message_id).await;
    h.fake.reset_usage();

    assert_eq!(
        h.sync.draft_id_for(&saved.message_id).await.unwrap(),
        Some(saved.draft_id)
    );
    assert_eq!(h.fake.usage().calls, 0);
}

#[tokio::test]
async fn a_draft_sent_elsewhere_stops_answering_for_its_message() {
    let h = harness().await;
    let saved = h
        .sync
        .save_draft(b"hello".to_vec(), None, None)
        .await
        .unwrap();
    store_draft_message(&h, &saved.message_id).await;
    // Gmail sent it from another client: the draft is gone and history
    // replay took the DRAFT label off the message it left behind.
    h.fake.with(|s| {
        s.drafts.remove(&saved.draft_id);
        s.draft_messages.remove(&saved.draft_id);
    });
    let (account_id, message_id) = (h.account_id, saved.message_id.clone());
    h.db.write(move |c| {
        let change = Change::of(
            &message_id,
            Membership::Mailbox(labels::DRAFT.into()),
            false,
        );
        messages::apply(c, account_id, &[change]).map(drop)
    })
    .await
    .unwrap();

    assert_eq!(h.sync.draft_id_for(&saved.message_id).await.unwrap(), None);
}

#[tokio::test]
async fn a_draft_edited_elsewhere_answers_for_its_new_message_alone() {
    let h = harness().await;
    let saved = h
        .sync
        .save_draft(b"first".to_vec(), None, None)
        .await
        .unwrap();
    store_draft_message(&h, &saved.message_id).await;
    // An edit in another client leaves the draft where it was and gives it
    // a new message; history replay drops the one it no longer holds.
    let moved = format!("{}-again", saved.message_id);
    h.fake.with(|s| {
        s.draft_messages
            .insert(saved.draft_id.clone(), moved.clone())
    });
    store_draft_message(&h, &moved).await;
    let (account_id, gone) = (h.account_id, saved.message_id.clone());
    h.db.write(move |c| {
        let delete = Change::Gone { message_id: gone };
        messages::apply(c, account_id, &[delete]).map(drop)
    })
    .await
    .unwrap();

    assert_eq!(h.sync.draft_id_for(&saved.message_id).await.unwrap(), None);
    h.fake.reset_usage();
    assert_eq!(
        h.sync.draft_id_for(&moved).await.unwrap(),
        Some(saved.draft_id)
    );
    assert_eq!(h.fake.usage().calls, 0);
}

#[tokio::test]
async fn a_draft_that_leaves_gmail_takes_its_pair_with_it() {
    let h = harness().await;
    for send in [true, false] {
        let saved = h
            .sync
            .save_draft(b"bye".to_vec(), None, None)
            .await
            .unwrap();
        store_draft_message(&h, &saved.message_id).await;
        assert_eq!(
            stored_pair(&h, &saved.message_id).await,
            Some(saved.draft_id.clone())
        );
        match send {
            true => {
                h.sync.send_draft(&saved.draft_id).await.unwrap();
            }
            false => h.sync.delete_draft(&saved.draft_id).await.unwrap(),
        }
        assert_eq!(stored_pair(&h, &saved.message_id).await, None);
    }
}

#[tokio::test]
async fn a_discarded_draft_leaves_gmail_and_the_store() {
    let h = harness().await;
    let saved = h
        .sync
        .save_draft(b"never mind".to_vec(), None, None)
        .await
        .unwrap();
    store_draft_message(&h, &saved.message_id).await;

    assert!(h.sync.discard_draft(&saved.message_id).await.unwrap());
    assert!(h.fake.with(|s| s.drafts.is_empty()), "Gmail holds no draft");
    let (account_id, id) = (h.account_id, saved.message_id.clone());
    let stored =
        h.db.read(move |c| messages::thread_id_of(c, account_id, &id))
            .await
            .unwrap();
    assert_eq!(stored, None, "the Drafts mailbox drops it at once");
    assert_eq!(stored_pair(&h, &saved.message_id).await, None);

    assert!(
        !h.sync.discard_draft(&saved.message_id).await.unwrap(),
        "a draft already gone is nothing to discard"
    );
}

#[tokio::test]
async fn sending_from_a_draft_takes_its_pair_with_it() {
    let h = harness().await;
    let saved = h
        .sync
        .save_draft(b"draft".to_vec(), None, None)
        .await
        .unwrap();
    store_draft_message(&h, &saved.message_id).await;
    h.sync
        .send(b"final".to_vec(), None, Some(saved.draft_id))
        .await
        .unwrap();
    assert_eq!(stored_pair(&h, &saved.message_id).await, None);
}

#[tokio::test]
async fn search_returns_newest_first_without_storing() {
    let h = harness().await;
    let now = now_millis();
    h.fake.seed(meta("old", "t1", now - 5000, &["INBOX"]));
    h.fake.seed(meta("new", "t2", now, &["INBOX"]));
    h.fake.seed(meta("mid", "t3", now - 1000, &[]));
    let ids = h
        .sync
        .search_ids(&crate::SearchQuery::Native("snippet".into()), 2)
        .await
        .unwrap();
    let found = h.sync.metadata_of(&ids).await.unwrap();
    let ids: Vec<&str> = found.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, ["new", "mid"]);
    assert!(h.threads(MailSet::Role(Role::Inbox)).await.is_empty());
}

#[tokio::test]
async fn attachments_and_identity_come_from_gmail() {
    let h = harness().await;
    h.fake.with(|s| {
        s.messages
            .insert("m1".into(), meta("m1", "t1", 1, &["INBOX"]));
        s.bodies.insert(
            "m1".into(),
            MessageBody {
                attachments: vec![Attachment {
                    part_id: "x".into(),
                    filename: "plan.pdf".into(),
                    mime_type: "application/pdf".into(),
                    size: 3,
                    attachment_id: Some("a1".into()),
                    content_id: None,
                }],
                ..MessageBody::default()
            },
        );
        s.attachments
            .insert(("m1".into(), "a1".into()), vec![1, 2, 3]);
    });
    assert_eq!(
        h.sync.attachment("m1", &attachment_path(0)).await.unwrap(),
        vec![1, 2, 3]
    );
    assert!(matches!(
        h.sync.attachment("m1", "9").await,
        Err(crate::SyncError::Backend(crate::BackendError::NotFound))
    ));
    assert_eq!(
        settings(&h)
            .display_name(h.account_id)
            .await
            .unwrap()
            .as_deref(),
        Some("Me")
    );
}

#[tokio::test]
async fn the_automatic_reply_and_signature_pass_through() {
    let h = harness().await;
    h.fake.with(|s| s.signature = Some("Me\nExample Co".into()));
    assert_eq!(
        settings(&h)
            .signature(h.account_id)
            .await
            .unwrap()
            .as_deref(),
        Some("Me\nExample Co")
    );
    let auto_reply = h
        .sync
        .services()
        .auto_reply
        .clone()
        .expect("Gmail has an automatic reply");
    assert!(!auto_reply.vacation().await.unwrap().enabled);
    let away = mailrs_domain::Vacation {
        enabled: true,
        subject: "Away".into(),
        body: "Back Monday".into(),
        start: Some(1_700_000_000_000),
        ..Default::default()
    };
    auto_reply.set_vacation(&away).await.unwrap();
    assert_eq!(auto_reply.vacation().await.unwrap(), away);
    h.fake
        .with(|s| s.failures.push_back(GmailError::MissingScope));
    assert!(matches!(
        auto_reply.vacation().await,
        Err(BackendError::NeedsPermission)
    ));
}

#[tokio::test]
async fn a_scheduled_draft_sends_once() {
    let h = harness().await;
    let saved = h
        .sync
        .save_draft(b"later".to_vec(), None, None)
        .await
        .unwrap();
    assert!(matches!(
        h.sync.send_draft(&saved.draft_id).await.unwrap(),
        crate::DraftSent::Sent(_)
    ));
    assert_eq!(h.fake.with(|s| s.sent.clone()), [(b"later".to_vec(), None)]);
    assert!(h.fake.with(|s| s.drafts.is_empty()));
    assert_eq!(
        h.sync.send_draft(&saved.draft_id).await.unwrap(),
        crate::DraftSent::Gone
    );
}

#[tokio::test]
async fn filters_pass_through_and_a_gone_filter_deletes_quietly() {
    let h = harness().await;
    let settings = settings(&h);
    let created = settings
        .add_rule(
            h.account_id,
            mailrs_domain::Filter::block("pest@example.com"),
        )
        .await
        .unwrap()
        .done()
        .expect("the fake grants every permission");
    assert_eq!(
        settings.rules(h.account_id).await.unwrap().done(),
        Some(vec![created.clone()])
    );
    let id = created.id.unwrap();
    assert_eq!(
        settings.delete_rule(h.account_id, &id).await.unwrap(),
        Permitted::Done(())
    );
    assert_eq!(
        settings.delete_rule(h.account_id, &id).await.unwrap(),
        Permitted::Done(())
    );
    assert_eq!(
        settings.rules(h.account_id).await.unwrap().done(),
        Some(vec![])
    );
}

// ---- The outbox: what waits here, and what goes to the person ------------

fn settings(h: &Harness) -> crate::AccountSettings<Connected> {
    let connected = HashMap::from([(h.account_id, Arc::clone(&h.sync))]);
    crate::AccountSettings::new(Arc::new(Connected(connected)), h.db.clone())
}

fn queue(h: &super::Harness) -> Outbox<Connected> {
    let connected = HashMap::from([(h.account_id, Arc::clone(&h.sync))]);
    Outbox::new(Arc::new(Connected(connected)), h.db.clone())
}

fn message(account_id: mailrs_domain::AccountId, subject: &str) -> Queued {
    Queued {
        account_id,
        subject: subject.into(),
        recipients: "ann@example.com".into(),
        send_at: now_millis(),
        raw: Some(format!("Subject: {subject}\r\n\r\nhello").into_bytes()),
        composer: "{}".into(),
        ..Queued::default()
    }
}

fn http(status: u16) -> GmailError {
    GmailError::Http {
        status,
        body: "no".into(),
    }
}

#[tokio::test]
async fn a_message_that_cannot_go_out_now_waits_with_its_bytes() {
    let h = harness().await;
    h.fake.fail_next(GmailError::Network("offline".into()));
    let posted = queue(&h)
        .post(message(h.account_id, "Report"))
        .await
        .unwrap();
    let Posted::Waiting(id) = posted else {
        panic!("expected it to wait, got {posted:?}");
    };

    let waiting =
        h.db.read(move |c| outbox::find(c, id))
            .await
            .unwrap()
            .unwrap();
    assert_eq!(waiting.attempts, 1);
    assert!(waiting.problem.is_some(), "the row says what went wrong");
    assert_eq!(
        waiting.raw.as_deref(),
        Some(&b"Subject: Report\r\n\r\nhello"[..]),
        "the bytes are here, not in Gmail"
    );
    assert!(
        waiting.send_at > now_millis(),
        "the next try is a wait away"
    );
    assert!(h.fake.with(|s| s.sent.is_empty()));
}

#[tokio::test]
async fn a_refused_message_goes_back_to_the_person_and_not_into_the_outbox() {
    let h = harness().await;
    h.fake.fail_next(http(400));
    let posted = queue(&h)
        .post(message(h.account_id, "Bad address"))
        .await
        .unwrap();
    assert!(
        matches!(posted, Posted::Refused(_)),
        "a refused recipient is the person's to fix, got {posted:?}"
    );
    assert!(h.db.read(outbox::list).await.unwrap().is_empty());
}

#[tokio::test]
async fn the_outbox_sends_what_is_due_and_clears_the_draft_behind_it() {
    let h = harness().await;
    let draft = h
        .sync
        .save_draft(b"early".to_vec(), None, None)
        .await
        .unwrap()
        .draft_id;
    let mut waiting = message(h.account_id, "Report");
    waiting.draft_id = Some(draft);
    waiting.problem = Some("Network error".into());
    waiting.attempts = 1;
    h.db.write(move |c| outbox::put(c, &waiting).map(|_| ()))
        .await
        .unwrap();

    let drained = queue(&h).send_due(now_millis()).await.unwrap();
    assert_eq!(drained.sent.len(), 1);
    assert!(drained.stuck.is_empty());
    assert!(drained.changed);
    assert_eq!(h.fake.with(|s| s.sent.len()), 1, "it landed at Gmail");
    assert!(h.fake.with(|s| s.drafts.is_empty()), "the draft is gone");
    assert!(h.db.read(outbox::list).await.unwrap().is_empty());
}

#[tokio::test]
async fn every_failed_try_widens_the_wait_before_the_next_one() {
    let h = harness().await;
    h.fake.fail_next(GmailError::Network("offline".into()));
    let Posted::Waiting(id) = queue(&h)
        .post(message(h.account_id, "Report"))
        .await
        .unwrap()
    else {
        panic!("expected it to wait");
    };

    let mut waits = Vec::new();
    for _ in 0..3 {
        h.fake.fail_next(GmailError::Network("offline".into()));
        h.db.write(move |c| outbox::try_now(c, now_millis()))
            .await
            .unwrap();
        queue(&h).send_due(now_millis()).await.unwrap();
        let row =
            h.db.read(move |c| outbox::find(c, id))
                .await
                .unwrap()
                .unwrap();
        waits.push(row.send_at - now_millis());
    }
    assert!(
        waits.windows(2).all(|w| w[1] > w[0]),
        "each wait is longer than the last: {waits:?}"
    );
}

#[tokio::test]
async fn a_message_nothing_would_fix_stops_coming_round() {
    let h = harness().await;
    let mut waiting = message(h.account_id, "Too big");
    waiting.problem = Some("Network error".into());
    waiting.attempts = 1;
    h.db.write(move |c| outbox::put(c, &waiting).map(|_| ()))
        .await
        .unwrap();

    h.fake.fail_next(http(413));
    let drained = queue(&h).send_due(now_millis()).await.unwrap();
    assert_eq!(drained.stuck.len(), 1, "the person hears about it");
    let stuck = h.db.read(outbox::stuck).await.unwrap();
    assert_eq!(stuck.len(), 1);
    assert!(stuck[0].problem.as_deref().unwrap().contains("413"));

    let again = queue(&h).send_due(now_millis()).await.unwrap();
    assert!(!again.changed, "the outbox leaves it alone now");
    assert!(h.fake.with(|s| s.sent.is_empty()));
}

#[tokio::test]
async fn sending_a_stuck_message_by_hand_ignores_the_wait_it_was_serving() {
    let h = harness().await;
    let mut waiting = message(h.account_id, "Report");
    waiting.problem = Some("Network error".into());
    waiting.attempts = 4;
    waiting.send_at = now_millis() + 60 * 60 * 1000;
    let id = h.db.write(move |c| outbox::put(c, &waiting)).await.unwrap();

    let drained = queue(&h).send_due(now_millis()).await.unwrap();
    assert!(drained.sent.is_empty(), "its wait has not run out");
    let posted = queue(&h).send_one(id).await.unwrap();
    assert!(matches!(posted, Posted::Sent(_)), "got {posted:?}");
    assert!(h.db.read(outbox::list).await.unwrap().is_empty());
}

#[tokio::test]
async fn send_later_with_no_way_to_gmail_keeps_its_hour_and_its_bytes() {
    let h = harness().await;
    let at = now_millis() + 24 * 60 * 60 * 1000;
    let mut later = message(h.account_id, "Monday");
    later.send_at = at;
    h.fake.fail_next(GmailError::Network("offline".into()));

    let posted = queue(&h).schedule(later).await.unwrap();
    assert!(matches!(posted, Posted::Waiting(_)), "got {posted:?}");
    let scheduled = h.db.read(outbox::scheduled).await.unwrap();
    assert_eq!(
        scheduled.len(),
        1,
        "it is a Send Later message, not a stuck one"
    );
    assert_eq!(scheduled[0].send_at, at, "the hour the writer chose stands");
    assert!(
        scheduled[0].draft_id.is_none(),
        "Gmail holds no draft for it"
    );
    assert!(scheduled[0].raw.is_some(), "so the bytes stay here");
    assert!(h.db.read(outbox::stuck).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_scheduled_send_that_fails_moves_into_the_outbox() {
    let h = harness().await;
    let draft = h
        .sync
        .save_draft(b"monday".to_vec(), None, None)
        .await
        .unwrap()
        .draft_id;
    let account_id = h.account_id;
    h.db.write(move |c| {
        outbox::put(
            c,
            &Queued {
                account_id,
                draft_id: Some(draft),
                subject: "Monday".into(),
                recipients: "ann@example.com".into(),
                send_at: now_millis(),
                ..Queued::default()
            },
        )
        .map(|_| ())
    })
    .await
    .unwrap();
    assert_eq!(h.db.read(outbox::scheduled).await.unwrap().len(), 1);

    h.fake.fail_next(http(503));
    queue(&h).send_due(now_millis()).await.unwrap();
    assert!(h.db.read(outbox::scheduled).await.unwrap().is_empty());
    assert_eq!(h.db.read(outbox::stuck).await.unwrap().len(), 1);
}

#[tokio::test]
async fn an_account_that_is_not_connected_yet_costs_a_message_nothing() {
    let h = harness().await;
    let mut waiting = message(h.account_id, "Report");
    waiting.problem = Some("Network error".into());
    waiting.attempts = 3;
    let id = h.db.write(move |c| outbox::put(c, &waiting)).await.unwrap();
    let nobody = Outbox::new(Arc::new(Connected(HashMap::new())), h.db.clone());

    let drained = nobody.send_due(now_millis()).await.unwrap();
    assert!(!drained.changed, "nothing happened to it");
    let row =
        h.db.read(move |c| outbox::find(c, id))
            .await
            .unwrap()
            .unwrap();
    assert_eq!(row.attempts, 3, "the try was never made, so it is not one");
    assert_eq!(row.problem.as_deref(), Some("Network error"));
}

#[tokio::test]
async fn a_message_queued_before_a_restart_goes_out_after_one() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mail.db");
    let fake = Arc::new(crate::fake::FakeGmail::new());
    let (sender, _events) = async_channel::unbounded();
    let outbox_over = |db: &mailrs_store::Db| {
        let sync = Arc::new(crate::AccountSync::new(
            1,
            AccountServices::google(Arc::clone(&fake)),
            db.clone(),
            sender.clone(),
        ));
        Outbox::new(Arc::new(Connected(HashMap::from([(1, sync)]))), db.clone())
    };

    let db = mailrs_store::Db::open(&path).unwrap();
    db.write(|c| mailrs_store::accounts::insert_account(c, "me@example.com", 0))
        .await
        .unwrap();
    fake.fail_next(GmailError::Network("offline".into()));
    let posted = outbox_over(&db).post(message(1, "Report")).await.unwrap();
    assert!(matches!(posted, Posted::Waiting(_)), "got {posted:?}");
    drop(db);

    // A new run of the app, over the same file the last one left behind.
    let db = mailrs_store::Db::open(&path).unwrap();
    let later = now_millis() + 24 * 60 * 60 * 1000;
    let drained = outbox_over(&db).send_due(later).await.unwrap();
    assert_eq!(drained.sent.len(), 1, "the message was still here");
    assert_eq!(
        fake.with(|s| s.sent.clone()),
        [(b"Subject: Report\r\n\r\nhello".to_vec(), None)],
        "and went out byte for byte as it was written"
    );
    assert!(db.read(outbox::list).await.unwrap().is_empty());
}

#[tokio::test]
async fn the_network_coming_back_brings_every_stuck_message_forward() {
    let h = harness().await;
    let mut waiting = message(h.account_id, "Report");
    waiting.problem = Some("Network error".into());
    waiting.attempts = 6;
    waiting.send_at = now_millis() + 30 * 60 * 1000;
    h.db.write(move |c| outbox::put(c, &waiting).map(|_| ()))
        .await
        .unwrap();

    let outbox = queue(&h);
    assert!(outbox.send_due(now_millis()).await.unwrap().sent.is_empty());
    outbox.try_now().await.unwrap();
    assert_eq!(outbox.send_due(now_millis()).await.unwrap().sent.len(), 1);
}

#[tokio::test]
async fn cancelling_send_later_stops_the_named_messages_and_keeps_their_drafts() {
    let h = harness().await;
    let outbox = queue(&h);
    let at = now_millis() + 24 * 60 * 60 * 1000;
    let later = |subject: &str| {
        let mut later = message(h.account_id, subject);
        later.send_at = at;
        later
    };
    outbox.schedule(later("Monday")).await.unwrap();
    outbox.schedule(later("Tuesday")).await.unwrap();
    h.fake.fail_next(GmailError::Network("offline".into()));
    let Posted::Waiting(offline) = outbox.schedule(later("Wednesday")).await.unwrap() else {
        panic!("Send Later keeps a message it could not hand to Gmail");
    };
    let rows = h.db.read(outbox::scheduled).await.unwrap();
    let row = |subject: &str| rows.iter().find(|r| r.subject == subject).unwrap().clone();
    let (monday, tuesday) = (row("Monday"), row("Tuesday"));

    // The list names the first by its Gmail thread, and the one Gmail has
    // never seen by its place in the table.
    let targets = [
        Target::thread(h.account_id, monday.thread_id.clone().unwrap()),
        Target::thread(h.account_id, outbox_row(offline)),
    ];
    assert_eq!(
        outbox.cancel_scheduled(&targets).await.unwrap(),
        Cancelled {
            in_drafts: 2,
            unsaved: vec![],
            ..Cancelled::default()
        },
        "the one Gmail never saw goes to Drafts now that Gmail answers"
    );
    let left = h.db.read(outbox::scheduled).await.unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].subject, "Tuesday");
    assert_eq!(
        h.fake.with(|s| s.drafts.len()),
        3,
        "the Gmail drafts stay in Drafts, and Wednesday joins them"
    );

    // An open draft names its message rather than its thread.
    let by_message = Target {
        account_id: h.account_id,
        thread_id: "another thread".into(),
        message_id: tuesday.message_id.clone(),
    };
    assert_eq!(
        outbox.cancel_scheduled(&[by_message]).await.unwrap(),
        Cancelled {
            in_drafts: 1,
            unsaved: vec![],
            ..Cancelled::default()
        }
    );
    assert!(h.db.read(outbox::scheduled).await.unwrap().is_empty());
}

#[tokio::test]
async fn cancelling_a_message_gmail_never_had_while_gmail_is_away_keeps_it() {
    let h = harness().await;
    let outbox = queue(&h);
    let mut later = message(h.account_id, "Wednesday");
    later.send_at = now_millis() + 24 * 60 * 60 * 1000;
    h.fake.fail_next(GmailError::Network("offline".into()));
    let Posted::Waiting(offline) = outbox.schedule(later).await.unwrap() else {
        panic!("Send Later keeps a message it could not hand to Gmail");
    };

    h.fake.fail_next(GmailError::NeedsReauth);
    let cancelled = outbox
        .cancel_scheduled(&[Target::thread(h.account_id, outbox_row(offline))])
        .await
        .unwrap();
    assert_eq!(cancelled.in_drafts, 0);
    assert_eq!(
        cancelled.unsaved.len(),
        1,
        "the app reopens it for the writer"
    );
    assert_eq!(cancelled.unsaved[0].subject, "Wednesday");
    assert_eq!(
        h.db.read(outbox::scheduled).await.unwrap().len(),
        1,
        "nothing is lost until the writer has it open again"
    );
}

/// A Send Later message the server could not take keeps its final words
/// here beside the draft an earlier autosave made.
#[tokio::test]
async fn cancelling_send_later_saves_the_final_words_over_an_older_autosave() {
    let h = harness().await;
    let outbox = queue(&h);
    let old = h
        .sync
        .save_draft(b"Subject: Wednesday\r\n\r\nhel".to_vec(), None, None)
        .await
        .unwrap();
    let mut later = message(h.account_id, "Wednesday");
    later.send_at = now_millis() + 24 * 60 * 60 * 1000;
    later.draft_id = Some(old.draft_id.clone());
    let words = later.raw.clone().unwrap();
    h.fake.fail_next(GmailError::Network("offline".into()));
    let Posted::Waiting(id) = outbox.schedule(later).await.unwrap() else {
        panic!("Send Later keeps a message it could not hand to Gmail");
    };

    let cancelled = outbox
        .cancel_scheduled(&[Target::thread(h.account_id, outbox_row(id))])
        .await
        .unwrap();

    assert_eq!(cancelled.in_drafts, 1);
    assert_eq!(h.fake.with(|s| s.drafts[&old.draft_id].clone()), words);
    assert_eq!(h.fake.with(|s| s.drafts.len()), 1);
}

/// A pass sending the message at its hour has claimed it: the cancel
/// leaves it to that pass, rather than save a draft of mail that is going
/// out.
#[tokio::test]
async fn cancelling_a_message_another_caller_is_sending_leaves_it_be() {
    let h = harness().await;
    let outbox = queue(&h);
    let mut later = message(h.account_id, "Wednesday");
    later.send_at = now_millis() + 60_000;
    h.fake.fail_next(GmailError::Network("offline".into()));
    let Posted::Waiting(offline) = outbox.schedule(later).await.unwrap() else {
        panic!("Send Later keeps a message it could not hand to Gmail");
    };
    let now = now_millis();
    h.db.write(move |c| outbox::claim(c, offline, now, now - 1))
        .await
        .unwrap()
        .expect("the sender claims it");
    let drafts_before = h.fake.with(|s| s.drafts.len());
    let cancelled = outbox
        .cancel_scheduled(&[Target::thread(h.account_id, outbox_row(offline))])
        .await
        .unwrap();
    assert_eq!((cancelled.in_drafts, cancelled.already_sent), (0, 1));
    assert_eq!(
        h.fake.with(|s| s.drafts.len()),
        drafts_before,
        "no draft of mail on its way out"
    );
    assert!(
        h.db.read(move |c| outbox::find(c, offline))
            .await
            .unwrap()
            .is_some(),
        "the sender keeps its row"
    );
}

#[tokio::test]
async fn a_reopened_draft_finds_the_hour_send_later_gave_it() {
    let h = harness().await;
    let outbox = queue(&h);
    let mut later = message(h.account_id, "Monday");
    later.send_at = now_millis() + 60_000;
    let at = later.send_at;
    outbox.schedule(later).await.unwrap();
    let draft_id = h.fake.with(|s| s.drafts.keys().next().unwrap().clone());

    let found = outbox.find_draft(h.account_id, &draft_id).await.unwrap();
    assert_eq!(found.map(|q| q.send_at), Some(at));
    assert_eq!(outbox.find_draft(h.account_id, "nope").await.unwrap(), None);
}

#[tokio::test]
async fn a_scheduled_draft_saved_again_keeps_its_hour_under_its_new_message() {
    let h = harness().await;
    let outbox = queue(&h);
    let mut later = message(h.account_id, "Monday");
    later.send_at = now_millis() + 60_000;
    let at = later.send_at;
    outbox.schedule(later).await.unwrap();
    let before = h.db.read(outbox::scheduled).await.unwrap().remove(0);
    let draft_id = before.draft_id.clone().expect("Gmail holds its draft");

    let saved = h
        .sync
        .save_draft(
            b"Subject: Monday\r\n\r\nEdited".to_vec(),
            None,
            Some(draft_id.clone()),
        )
        .await
        .unwrap();
    assert_ne!(Some(&saved.message_id), before.message_id.as_ref());
    outbox
        .draft_saved(h.account_id, Some(draft_id), saved.clone(), false)
        .await
        .unwrap();

    let after = h.db.read(outbox::scheduled).await.unwrap();
    assert_eq!(after.len(), 1);
    assert_eq!(after[0].send_at, at, "the hour stands");
    assert_eq!(after[0].message_id, Some(saved.message_id));
    assert_eq!(after[0].thread_id, Some(saved.thread_id));

    // A draft nothing waits on leaves the table alone.
    let other = h
        .sync
        .save_draft(b"Subject: Other\r\n\r\nHi".to_vec(), None, None)
        .await
        .unwrap();
    outbox
        .draft_saved(h.account_id, None, other, false)
        .await
        .unwrap();
    assert_eq!(h.db.read(outbox::scheduled).await.unwrap(), after);
}

/// A list row finds its message in either mailbox: a Send Later row by its
/// Gmail thread, an Outbox row by its place in the table.
#[tokio::test]
async fn a_row_names_its_waiting_message_in_send_later_and_the_outbox() {
    let h = harness().await;
    let outbox = queue(&h);
    let mut later = message(h.account_id, "Monday");
    later.send_at = now_millis() + 24 * 60 * 60 * 1000;
    outbox.schedule(later).await.unwrap();
    let mut stuck = message(h.account_id, "Stuck");
    stuck.problem = Some("Gmail said no".into());
    let stuck = h.db.write(move |c| outbox::put(c, &stuck)).await.unwrap();
    let monday = h.db.read(outbox::scheduled).await.unwrap()[0].clone();

    let named = outbox
        .named(&[
            Target::thread(h.account_id, monday.thread_id.clone().unwrap()),
            Target::thread(h.account_id, outbox_row(stuck)),
            Target::thread(h.account_id, "someone else's thread"),
        ])
        .await
        .unwrap();
    let subjects: Vec<&str> = named.iter().map(|m| m.subject.as_str()).collect();
    assert_eq!(subjects.len(), 2);
    assert!(subjects.contains(&"Monday") && subjects.contains(&"Stuck"));
}

/// A new hour for Send Later changes only the hour. A message in the
/// Outbox keeps the time of its next try.
#[tokio::test]
async fn reschedule_moves_a_send_later_message_and_leaves_the_outbox_alone() {
    let h = harness().await;
    let outbox = queue(&h);
    let day = 24 * 60 * 60 * 1000;
    let mut later = message(h.account_id, "Monday");
    later.send_at = now_millis() + day;
    let Posted::Waiting(id) = outbox.schedule(later).await.unwrap() else {
        panic!("Send Later keeps the message");
    };
    let at = now_millis() + 2 * day;
    let moved = outbox.reschedule(id, at).await.unwrap().expect("it moves");
    assert_eq!(moved.send_at, at);
    let stored =
        h.db.read(move |c| outbox::find(c, id))
            .await
            .unwrap()
            .unwrap();
    assert_eq!(stored, moved);

    let mut stuck = message(h.account_id, "Stuck");
    stuck.problem = Some("Gmail said no".into());
    let before = stuck.send_at;
    let stuck = h.db.write(move |c| outbox::put(c, &stuck)).await.unwrap();
    assert_eq!(outbox.reschedule(stuck, at).await.unwrap(), None);
    let kept =
        h.db.read(move |c| outbox::find(c, stuck))
            .await
            .unwrap()
            .unwrap();
    assert_eq!(kept.send_at, before);
    assert_eq!(outbox.reschedule(9999, at).await.unwrap(), None);
}

// ---- Sending once: two callers, and an answer lost on the way back -------

/// The Outbox window's Send Now and the minute pass can reach the same
/// message together. Only the first one to claim it sends it.
#[tokio::test]
async fn a_message_sent_by_hand_while_the_pass_sends_it_goes_out_once() {
    let h = harness().await;
    let mut waiting = message(h.account_id, "Report");
    waiting.problem = Some("Network error".into());
    waiting.attempts = 1;
    let id = h.db.write(move |c| outbox::put(c, &waiting)).await.unwrap();
    let outbox = queue(&h);
    let mut held = h.fake.hold("users.messages.send");

    let passing = outbox.send_due(now_millis());
    let by_hand = async {
        held.entered().await;
        let posted = outbox.send_one(id).await.unwrap();
        held.release();
        posted
    };
    let (drained, posted) = tokio::join!(passing, by_hand);

    assert_eq!(drained.unwrap().sent.len(), 1);
    assert_eq!(posted, Posted::Waiting(id), "the pass has it in hand");
    assert_eq!(h.fake.with(|s| s.sent.len()), 1, "Gmail got it once");
    assert!(h.db.read(outbox::list).await.unwrap().is_empty());
}

/// Delete, or Edit, pressed while a try runs. The try holds the claim, so
/// the delete is refused: a failed try used to write the row back after it.
#[tokio::test]
async fn deleting_a_message_while_a_try_runs_is_refused_and_the_row_stays_single() {
    let h = harness().await;
    let mut waiting = message(h.account_id, "Report");
    waiting.problem = Some("Network error".into());
    waiting.attempts = 1;
    let id = h.db.write(move |c| outbox::put(c, &waiting)).await.unwrap();
    let outbox = queue(&h);
    h.fake.fail_next(GmailError::Network("offline".into()));
    let mut held = h.fake.hold("users.messages.send");

    let trying = outbox.send_due(now_millis());
    let deleting = async {
        held.entered().await;
        let dropped = outbox.drop_one(id).await;
        held.release();
        dropped
    };
    let (drained, dropped) = tokio::join!(trying, deleting);

    drained.unwrap();
    let refused = dropped.expect_err("a message being sent cannot be deleted");
    assert_eq!(
        refused.to_string(),
        "It is being sent right now, so it could not be deleted."
    );
    let rows = h.db.read(outbox::list).await.unwrap();
    assert_eq!(rows.len(), 1, "one row, not two: {rows:?}");
    assert_eq!(rows[0].id, id);
}

/// Gmail deletes a draft it sends, so a draft missing on a later try is a
/// draft that went out. On the first try nothing went from here, and a
/// missing draft is one someone deleted.
#[tokio::test]
async fn a_missing_gmail_draft_is_sent_on_a_later_try_and_gone_on_the_first() {
    let h = harness().await;
    let outbox = queue(&h);
    let mut later = message(h.account_id, "Monday");
    later.send_at = now_millis() + 60_000;
    let at = later.send_at;
    outbox.schedule(later).await.unwrap();
    h.fake.with(|s| s.drafts.clear());

    let drained = outbox.send_due(at + 1).await.unwrap();
    assert!(drained.sent.is_empty(), "{drained:?}");
    let row = h.db.read(outbox::stuck).await.unwrap().remove(0);
    assert!(
        row.problem
            .as_deref()
            .is_some_and(|p| p.contains("no longer in Drafts"))
    );

    // The same row on a retry: the first try may have gone out.
    let id = row.id;
    h.db.write(move |c| {
        let mut row = outbox::find(c, id)?.unwrap();
        (row.problem, row.attempts, row.send_at) = (None, 1, at);
        outbox::update(c, &row).map(drop)
    })
    .await
    .unwrap();
    let drained = outbox.send_due(at + 1).await.unwrap();
    assert_eq!(drained.sent.len(), 1, "{drained:?}");
    assert!(h.db.read(outbox::list).await.unwrap().is_empty());
}

/// A message sent with no delay is on disk before it goes, so a crash or a
/// quit during the send leaves a row that looks in Sent and sends it.
#[tokio::test]
async fn a_message_has_its_row_while_the_network_call_runs() {
    let h = harness().await;
    let outbox = queue(&h);
    let mut held = h.fake.hold("users.messages.send");

    let posting = outbox.post(message(h.account_id, "Report"));
    let looking = async {
        held.entered().await;
        let rows = h.db.read(outbox::list).await.unwrap();
        held.release();
        rows
    };
    let (posted, rows) = tokio::join!(posting, looking);

    assert!(matches!(posted.unwrap(), Posted::Sent(_)));
    assert_eq!(rows.len(), 1, "the row is there while the send runs");
    assert_eq!(
        rows[0].attempts, 1,
        "the try is counted before it goes, so a restart looks in Sent first"
    );
    assert!(
        h.db.read(outbox::list).await.unwrap().is_empty(),
        "and gone once it went"
    );
}

/// Send was pressed and the app went away inside the Undo delay: the row
/// is there, shown nowhere, and the next start sends it once it is due.
#[tokio::test]
async fn a_message_waiting_out_its_undo_delay_survives_the_app_and_is_sent_after() {
    let h = harness().await;
    let mut kept = message(h.account_id, "Report");
    kept.send_at = now_millis() + 10_000;
    let due = kept.send_at;
    let id = queue(&h)
        .keep_for_undo(kept)
        .await
        .unwrap()
        .stored()
        .unwrap();

    assert!(h.db.read(outbox::scheduled).await.unwrap().is_empty());
    assert!(h.db.read(outbox::stuck).await.unwrap().is_empty());
    assert_eq!(h.db.read(outbox::counts).await.unwrap(), (0, 0));
    assert!(
        queue(&h)
            .send_due(now_millis())
            .await
            .unwrap()
            .sent
            .is_empty(),
        "not before the delay ends"
    );

    // The next start: a new outbox over the same store.
    let drained = queue(&h).send_due(due + 1).await.unwrap();

    assert_eq!(drained.sent.len(), 1);
    assert_eq!(drained.sent[0].id, id);
    assert_eq!(h.fake.with(|s| s.sent.len()), 1);
    assert!(h.db.read(outbox::list).await.unwrap().is_empty());
}

#[tokio::test]
async fn undo_takes_the_row_back_unless_a_try_has_it() {
    let h = harness().await;
    let outbox = queue(&h);
    let mut kept = message(h.account_id, "Report");
    kept.send_at = now_millis() + 10_000;
    let undone = outbox
        .keep_for_undo(kept.clone())
        .await
        .unwrap()
        .stored()
        .unwrap();
    assert!(outbox.undo(undone).await.unwrap());
    assert!(h.db.read(outbox::list).await.unwrap().is_empty());

    let late = outbox.keep_for_undo(kept).await.unwrap().stored().unwrap();
    let now = now_millis();
    h.db.write(move |c| outbox::claim(c, late, now, now - 1))
        .await
        .unwrap()
        .expect("a try takes it");
    assert!(!outbox.undo(late).await.unwrap(), "too late");
    assert_eq!(h.db.read(outbox::list).await.unwrap().len(), 1);
}

/// The delay ends while the account is not connected. The person is told the
/// message waits in the Outbox, so the Outbox has to show it.
#[tokio::test]
async fn a_message_whose_account_is_away_when_its_delay_ends_shows_in_the_outbox() {
    let h = harness().await;
    let away = Outbox::new(Arc::new(Connected(HashMap::new())), h.db.clone());
    let kept = message(h.account_id, "Report");
    let id = away.keep_for_undo(kept).await.unwrap().stored().unwrap();

    let posted = away.send_one(id).await.unwrap();

    assert_eq!(posted, Posted::Waiting(id));
    let shown = h.db.read(outbox::stuck).await.unwrap();
    assert_eq!(shown.iter().map(|m| m.id).collect::<Vec<_>>(), [id]);
}

/// Quit sends what waits out its delay without waiting for it.
#[tokio::test]
async fn quitting_sends_what_waits_out_its_undo_delay() {
    let h = harness().await;
    let mut kept = message(h.account_id, "Report");
    kept.send_at = now_millis() + 600_000;
    queue(&h)
        .keep_for_undo(kept)
        .await
        .unwrap()
        .stored()
        .unwrap();

    let drained = queue(&h).send_all_now(now_millis()).await.unwrap();

    assert_eq!(drained.sent.len(), 1);
    assert_eq!(h.fake.with(|s| s.sent.len()), 1);
}

/// Send Later with a large file: the hour comes while the draft uploads. The
/// row is claimed while it is handed over, so the pass leaves it alone and
/// the message goes out once, from its draft, after the upload.
#[tokio::test]
async fn a_message_whose_hour_comes_during_its_upload_goes_out_once() {
    let h = harness().await;
    let outbox = queue(&h);
    let mut later = message(h.account_id, "Report");
    later.raw = Some(b"Message-ID: <up1@example.com>\r\nSubject: Report\r\n\r\nhello".to_vec());
    later.send_at = now_millis() + 60_000;
    let hour = later.send_at;
    let mut held = h.fake.hold("users.drafts.create");

    let scheduling = outbox.schedule(later);
    let passing = async {
        held.entered().await;
        // Past the hour, and past the minute a lost hold waits to be found.
        let early = outbox.send_due(hour + 120_000).await.unwrap();
        held.release();
        early
    };
    let (scheduled, early) = tokio::join!(scheduling, passing);

    assert!(matches!(scheduled.unwrap(), Posted::Waiting(_)));
    assert!(early.sent.is_empty(), "the upload still runs: {early:?}");
    assert_eq!(h.fake.with(|s| s.sent.len()), 0);
    let later = outbox.send_due(hour + 120_000).await.unwrap();
    assert_eq!(later.sent.len(), 1);
    assert_eq!(h.fake.with(|s| s.sent.len()), 1, "Gmail got it once");
    assert!(h.db.read(outbox::list).await.unwrap().is_empty());
}

/// A new hour picked while the message goes out is refused, rather than
/// written over the row the sender holds.
#[tokio::test]
async fn a_new_hour_for_a_message_being_sent_is_refused() {
    let h = harness().await;
    let outbox = queue(&h);
    let mut later = message(h.account_id, "Report");
    later.send_at = now_millis() + 60_000;
    let hour = later.send_at;
    let Posted::Waiting(id) = outbox.schedule(later).await.unwrap() else {
        panic!("Send Later keeps the message");
    };
    let mut held = h.fake.hold("users.drafts.send");

    let sending = outbox.send_due(hour + 1);
    let moving = async {
        held.entered().await;
        let moved = outbox.reschedule(id, hour + 86_400_000).await;
        held.release();
        moved
    };
    let (drained, moved) = tokio::join!(sending, moving);

    assert_eq!(drained.unwrap().sent.len(), 1);
    assert!(moved.is_err(), "{moved:?}");
    assert!(h.db.read(outbox::list).await.unwrap().is_empty());
}

/// `synchronous = NORMAL` leaves a commit in the log, which a power cut can
/// lose. The row and the try it counts are in the database file itself
/// before the message goes, so a restart after a power cut looks in Sent.
#[tokio::test]
async fn the_row_and_its_counted_try_are_in_the_database_file_before_the_send() {
    let h = harness().await;
    let outbox = queue(&h);
    let mut held = h.fake.hold("users.messages.send");

    let posting = outbox.post(message(h.account_id, "Report"));
    let copying = async {
        held.entered().await;
        // The file alone, as a power cut leaves it: no log beside it.
        let copy = h._dir.path().join("cut.db");
        std::fs::copy(h._dir.path().join("mail.db"), &copy).unwrap();
        held.release();
        let conn = mailrs_store::open_connection(&copy).unwrap();
        outbox::list(&conn).unwrap()
    };
    let (posted, rows) = tokio::join!(posting, copying);

    assert!(matches!(posted.unwrap(), Posted::Sent(_)));
    assert_eq!(rows.len(), 1, "the row is in the file: {rows:?}");
    assert_eq!(rows[0].attempts, 1, "and so is the try");
}

/// A Send Later message open in a composer is not the pass's to send: the
/// hour passes, nothing goes, and closing the window releases it.
#[tokio::test]
async fn a_message_open_in_a_composer_is_left_alone_at_its_hour() {
    let h = harness().await;
    let outbox = queue(&h);
    let mut later = message(h.account_id, "Monday");
    later.send_at = now_millis() + 60_000;
    let hour = later.send_at;
    let Posted::Waiting(id) = outbox.schedule(later).await.unwrap() else {
        panic!("Send Later keeps the message");
    };
    assert_eq!(outbox.reopen_held(id).await.unwrap(), Reopened::Free);

    let drained = outbox.send_due(hour + 1).await.unwrap();
    assert!(drained.sent.is_empty(), "{drained:?}");
    assert_eq!(h.fake.with(|s| s.sent.len()), 0);

    outbox.close_composer(id);
    let drained = outbox.send_due(hour + 1).await.unwrap();
    assert_eq!(
        drained.sent.len(),
        1,
        "closed unchanged, it goes as it stood"
    );
}

/// Send from the composer that holds the row: the message goes once, from
/// the new words, and the row goes with it.
#[tokio::test]
async fn sending_from_a_composer_that_holds_the_row_sends_once() {
    let h = harness().await;
    let outbox = queue(&h);
    let mut later = message(h.account_id, "Monday");
    later.send_at = now_millis() + 60_000;
    let hour = later.send_at;
    let Posted::Waiting(id) = outbox.schedule(later).await.unwrap() else {
        panic!("Send Later keeps the message");
    };
    outbox.reopen_held(id).await.unwrap();
    let draft_id = outbox.find(id).await.unwrap().unwrap().draft_id;
    let mut finished = message(h.account_id, "Monday");
    finished.raw = Some(b"Subject: Monday\r\n\r\nthe finished words".to_vec());
    finished.draft_id = draft_id;

    let posted = outbox.post(finished).await.unwrap();

    assert!(matches!(posted, Posted::Sent(_)), "{posted:?}");
    let drained = outbox.send_due(hour + 1).await.unwrap();
    assert!(drained.sent.is_empty(), "{drained:?}");
    let sent = h.fake.with(|s| s.sent.clone());
    assert_eq!(sent.len(), 1, "once");
    assert!(String::from_utf8_lossy(&sent[0].0).contains("finished words"));
    assert!(h.db.read(outbox::list).await.unwrap().is_empty());
}

/// A draft saved signed or encrypted is not the message to send at the hour.
#[tokio::test]
async fn saving_a_protected_draft_takes_its_message_out_of_send_later() {
    let h = harness().await;
    let outbox = queue(&h);
    let mut later = message(h.account_id, "Monday");
    later.send_at = now_millis() + 60_000;
    let hour = later.send_at;
    outbox.schedule(later).await.unwrap();
    let draft_id = h.db.read(outbox::scheduled).await.unwrap()[0]
        .draft_id
        .clone()
        .unwrap();
    let saved = h
        .sync
        .save_draft(
            b"Subject: Monday\r\n\r\nsealed".to_vec(),
            None,
            Some(draft_id.clone()),
        )
        .await
        .unwrap();

    let unscheduled = outbox
        .draft_saved(h.account_id, Some(draft_id), saved, true)
        .await
        .unwrap();

    assert!(unscheduled);
    assert!(h.db.read(outbox::list).await.unwrap().is_empty());
    let drained = outbox.send_due(hour + 1).await.unwrap();
    assert!(drained.sent.is_empty());
    assert_eq!(h.fake.with(|s| s.drafts.len()), 1, "the draft stays");
}

/// Removing an account deletes its rows, so each is saved to Drafts first,
/// and the ones that cannot be are named.
#[tokio::test]
async fn removing_an_account_saves_its_unsent_messages_and_names_the_rest() {
    let h = harness().await;
    let outbox = queue(&h);
    let mut stuck = message(h.account_id, "Stuck");
    stuck.problem = Some("Network error".into());
    h.db.write(move |c| outbox::put(c, &stuck)).await.unwrap();
    assert_eq!(outbox.unsent_count(h.account_id).await.unwrap(), 1);

    let left = outbox.call_back_account(h.account_id).await.unwrap();

    assert_eq!(left, crate::Left::default());
    assert_eq!(h.fake.with(|s| s.drafts.len()), 1, "saved to Drafts");

    let mut later = message(h.account_id, "Later");
    later.problem = Some("Network error".into());
    h.db.write(move |c| outbox::put(c, &later)).await.unwrap();
    h.fake.fail_next(GmailError::Network("offline".into()));
    let left = outbox.call_back_account(h.account_id).await.unwrap();
    assert_eq!(left.unsaved, ["Later"], "named when it could not be saved");
}

/// The row holds the final words and names an older autosave. The words go
/// over that autosave, and a removal called off and tried again, or a send
/// after it, uses the same draft.
#[tokio::test]
async fn removing_an_account_saves_the_final_words_once_and_a_later_send_uses_them() {
    let h = harness().await;
    let outbox = queue(&h);
    let old = h
        .sync
        .save_draft(b"Subject: Stuck\r\n\r\nhel".to_vec(), None, None)
        .await
        .unwrap();
    let mut typed_on = message(h.account_id, "Stuck");
    let words = typed_on.raw.clone().unwrap();
    typed_on.problem = Some("Network error".into());
    typed_on.attempts = 1;
    typed_on.draft_id = Some(old.draft_id);
    let mut new = message(h.account_id, "New");
    new.problem = Some("Network error".into());
    h.db.write(move |c| {
        outbox::put(c, &typed_on)?;
        outbox::put(c, &new)
    })
    .await
    .unwrap();

    for _ in 0..2 {
        let left = outbox.call_back_account(h.account_id).await.unwrap();
        assert_eq!(left, crate::Left::default());
        let drafts: Vec<Vec<u8>> = h.fake.with(|s| s.drafts.values().cloned().collect());
        assert_eq!(drafts.len(), 2, "one draft a message");
        assert!(drafts.contains(&words), "with the last words typed");
    }

    let sent = outbox.send_due(now_millis()).await.unwrap().sent;
    assert_eq!(sent.len(), 2);
    assert!(h.fake.with(|s| s.drafts.is_empty()), "no draft stays");
}

/// A slow upload outlasts the claim, and the pass that sends what is due
/// comes round meanwhile.
#[tokio::test]
async fn a_message_being_saved_for_a_removal_is_not_sent_by_the_pass() {
    let h = harness().await;
    let outbox = queue(&h);
    let mut stuck = message(h.account_id, "Stuck");
    stuck.problem = Some("Network error".into());
    let id = h.db.write(move |c| outbox::put(c, &stuck)).await.unwrap();
    let mut held = h.fake.hold("users.drafts.create");

    let saving = outbox.call_back_account(h.account_id);
    let passing = async {
        held.entered().await;
        h.db.write(move |c| {
            c.execute(
                "UPDATE outbox_claims SET claimed_at = 1 WHERE id = ?1",
                [id],
            )?;
            Ok(())
        })
        .await
        .unwrap();
        let pass = outbox.send_due(now_millis()).await.unwrap();
        held.release();
        pass
    };
    let (left, pass) = tokio::join!(saving, passing);

    assert_eq!(left.unwrap(), crate::Left::default());
    assert!(pass.sent.is_empty(), "{pass:?}");
    assert_eq!(h.fake.with(|s| s.sent.len()), 0);
}

/// The answer to an earlier try was lost and the message is in Sent. A
/// draft of it would go out a second time if the account stays.
#[tokio::test]
async fn removing_an_account_makes_no_draft_of_a_message_already_in_sent() {
    let h = harness().await;
    keep_sent_copies(&h);
    let outbox = queue(&h);
    let raw = b"Message-ID: <went@example.com>\r\nSubject: Went\r\n\r\nhello".to_vec();
    h.sync.send(raw.clone(), None, None).await.unwrap();
    let mut went = message(h.account_id, "Went");
    went.raw = Some(raw);
    went.problem = Some("Network error".into());
    went.attempts = 1;
    h.db.write(move |c| outbox::put(c, &went)).await.unwrap();

    let left = outbox.call_back_account(h.account_id).await.unwrap();
    assert_eq!(left, crate::Left::default());
    assert!(h.fake.with(|s| s.drafts.is_empty()));
    outbox.send_due(now_millis()).await.unwrap();
    assert_eq!(h.fake.with(|s| s.sent.len()), 1, "sent once");
    assert!(h.db.read(outbox::list).await.unwrap().is_empty());
}

// ---- Review of the Undo delay ---------------------------------------------

/// The timer sends a message the person has back in the composer when it is
/// refused, so the row must not also wait in the Outbox.
#[tokio::test]
async fn a_message_refused_after_its_undo_delay_leaves_no_row_behind() {
    let h = harness().await;
    let outbox = queue(&h);
    let mut kept = message(h.account_id, "Report");
    kept.send_at = now_millis() + 10_000;
    let id = outbox.keep_for_undo(kept).await.unwrap().stored().unwrap();
    h.fake.fail_next(http(400));

    let posted = outbox.send_one(id).await.unwrap();

    assert!(matches!(posted, Posted::Refused(_)), "{posted:?}");
    assert!(
        h.db.read(outbox::list).await.unwrap().is_empty(),
        "the composer has it, so the Outbox does not"
    );
}

/// The edit of a message that waits on its draft is written over the row
/// before anything can end the call, so a send that cannot start leaves the
/// edited words in the row.
#[tokio::test]
async fn an_edit_sent_while_the_account_is_away_replaces_the_row_it_found() {
    let h = harness().await;
    let mut later = message(h.account_id, "Monday");
    later.send_at = now_millis() + 60_000;
    queue(&h).schedule(later).await.unwrap();
    let draft_id = h.db.read(outbox::scheduled).await.unwrap()[0]
        .draft_id
        .clone();
    let away = Outbox::new(Arc::new(Connected(HashMap::new())), h.db.clone());
    let mut edited = message(h.account_id, "Monday");
    edited.raw = Some(b"Subject: Monday\r\n\r\nthe edit".to_vec());
    edited.draft_id = draft_id;

    let posted = away.post(edited).await.unwrap();

    assert!(matches!(posted, Posted::Waiting(_)), "{posted:?}");
    let rows = h.db.read(outbox::list).await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(
        rows[0].raw.as_deref(),
        Some(&b"Subject: Monday\r\n\r\nthe edit"[..])
    );
}

/// The pass that runs every half minute and the timer of the Undo delay meet
/// at the moment the row falls due: this run is timing the row, so the pass
/// leaves it to the timer.
#[tokio::test]
async fn the_pass_leaves_a_row_this_run_is_timing_to_its_timer() {
    let h = harness().await;
    let outbox = queue(&h);
    let mut kept = message(h.account_id, "Report");
    kept.send_at = now_millis() + 1_000;
    let due = kept.send_at;
    let id = outbox.keep_for_undo(kept).await.unwrap().stored().unwrap();

    let drained = outbox.send_due(due + 1).await.unwrap();
    assert!(drained.sent.is_empty(), "{drained:?}");

    let posted = outbox.send_one(id).await.unwrap();
    assert!(matches!(posted, Posted::Sent(_)), "{posted:?}");
    assert_eq!(h.fake.with(|s| s.sent.len()), 1);
}

/// A try holds the row, and a second message that names the same draft must
/// not write over it.
#[tokio::test]
async fn a_message_cannot_take_the_row_a_try_is_sending() {
    let h = harness().await;
    let outbox = queue(&h);
    let mut later = message(h.account_id, "Monday");
    later.send_at = now_millis() + 60_000;
    let Posted::Waiting(id) = outbox.schedule(later).await.unwrap() else {
        panic!("Send Later keeps the message");
    };
    let draft_id = outbox.find(id).await.unwrap().unwrap().draft_id;
    let now = now_millis();
    h.db.write(move |c| outbox::claim(c, id, now, now - 1))
        .await
        .unwrap()
        .expect("a try takes it");
    let mut again = message(h.account_id, "Monday");
    again.draft_id = draft_id;
    again.send_at = now_millis() + 10_000;

    let kept = outbox.keep_for_undo(again).await;

    assert!(kept.is_err(), "{kept:?}");
    let row = outbox.find(id).await.unwrap().unwrap();
    assert!(!row.undoing, "the sender's row is as it was");
    let now = now_millis();
    assert!(
        h.db.write(move |c| outbox::claim(c, id, now, now - CLAIM))
            .await
            .unwrap()
            .is_none(),
        "and still claimed"
    );
}

const CLAIM: i64 = 120_000;

/// A laptop that slept past the claim's two minutes renewed nothing, but the
/// try is still running in this process: no pass claims it again.
#[tokio::test]
async fn a_try_running_here_is_never_claimed_again_after_the_laptop_slept() {
    let h = harness().await;
    let mut waiting = message(h.account_id, "Report");
    waiting.problem = Some("Network error".into());
    waiting.attempts = 1;
    let id = h.db.write(move |c| outbox::put(c, &waiting)).await.unwrap();
    let outbox = queue(&h);
    let mut held = h.fake.hold("users.messages.send");

    let trying = outbox.send_due(now_millis());
    let waking = async {
        held.entered().await;
        // Two hours of sleep: the claim reads as lapsed.
        h.db.write(move |c| {
            c.execute(
                "UPDATE outbox_claims SET claimed_at = 1 WHERE id = ?1",
                [id],
            )?;
            Ok(())
        })
        .await
        .unwrap();
        let second = outbox.send_due(now_millis()).await.unwrap();
        held.release();
        second
    };
    let (first, second) = tokio::join!(trying, waking);

    assert_eq!(first.unwrap().sent.len(), 1);
    assert!(second.sent.is_empty(), "{second:?}");
    assert_eq!(h.fake.with(|s| s.sent.len()), 1, "once");
}

/// A row that is merely gone is no refusal: nothing reopens a composer for
/// a message that went out already.
#[tokio::test]
async fn the_timer_of_a_row_that_already_went_out_has_nothing_to_report() {
    let h = harness().await;
    let outbox = queue(&h);
    let mut kept = message(h.account_id, "Report");
    kept.send_at = now_millis() + 10_000;
    let id = outbox.keep_for_undo(kept).await.unwrap().stored().unwrap();
    outbox.send_all_now(now_millis()).await.unwrap();

    assert_eq!(outbox.send_one(id).await.unwrap(), Posted::Gone);
}

/// Edit, Delete and Undo each say what they could not do.
#[tokio::test]
async fn a_message_being_sent_gets_a_sentence_for_each_thing_asked_of_it() {
    let h = harness().await;
    let outbox = queue(&h);
    let mut waiting = message(h.account_id, "Report");
    waiting.problem = Some("Network error".into());
    let id = h.db.write(move |c| outbox::put(c, &waiting)).await.unwrap();
    let now = now_millis();
    h.db.write(move |c| outbox::claim(c, id, now, now - 1))
        .await
        .unwrap()
        .expect("a try takes it");

    let edit = outbox.take_for_edit(id).await.unwrap_err().to_string();
    let delete = outbox.drop_one(id).await.unwrap_err().to_string();

    assert_eq!(
        edit,
        "It is being sent right now, so it could not be opened for editing."
    );
    assert_eq!(
        delete,
        "It is being sent right now, so it could not be deleted."
    );
    assert!(!outbox.undo(id).await.unwrap(), "Undo has its own toast");
}

/// A message whose claim outlived a crash is not stuck for good: the
/// claim lapses and the next pass sends it.
#[tokio::test]
async fn a_claim_left_by_a_crash_lapses() {
    let h = harness().await;
    let mut waiting = message(h.account_id, "Report");
    waiting.problem = Some("Network error".into());
    waiting.attempts = 1;
    let id = h.db.write(move |c| outbox::put(c, &waiting)).await.unwrap();
    let long_ago = now_millis() - 60 * 60 * 1000;
    h.db.write(move |c| outbox::claim(c, id, long_ago, long_ago - 1).map(drop))
        .await
        .unwrap();

    let drained = queue(&h).send_due(now_millis()).await.unwrap();
    assert_eq!(drained.sent.len(), 1);
}

/// Files a sent message under Sent with the `Message-ID` its bytes carry,
/// as Gmail does.
fn keep_sent_copies(h: &Harness) {
    h.fake.with(|s| {
        s.sent_copy = Some(Box::new(|raw: &[u8]| {
            let text = String::from_utf8_lossy(raw);
            let msgid = text
                .lines()
                .find_map(|l| l.strip_prefix("Message-ID: "))
                .map(str::to_string);
            Some(crate::fake::SentCopy {
                meta: mailrs_domain::MessageMeta {
                    rfc822_msgid: msgid,
                    ..meta("copy", "copy", now_millis(), &[])
                },
                body: Default::default(),
                references: vec![],
                files: vec![],
            })
        }))
    });
}

/// Gmail took the message and the connection dropped before its answer
/// came back. The next try finds the message in Sent and does not send it
/// a second time.
#[tokio::test]
async fn a_send_whose_answer_was_lost_is_not_sent_again() {
    let h = harness().await;
    keep_sent_copies(&h);
    let mut report = message(h.account_id, "Report");
    report.raw = Some(b"Message-ID: <r1@example.com>\r\nSubject: Report\r\n\r\nhello".to_vec());
    h.fake
        .with(|s| s.lost.push_back(GmailError::Network("reset".into())));

    let posted = queue(&h).post(report).await.unwrap();
    assert!(matches!(posted, Posted::Waiting(_)), "got {posted:?}");
    assert_eq!(h.fake.with(|s| s.sent.len()), 1, "Gmail has it already");

    h.db.write(move |c| outbox::try_now(c, now_millis()))
        .await
        .unwrap();
    let drained = queue(&h).send_due(now_millis()).await.unwrap();
    assert_eq!(drained.sent.len(), 1, "the outbox counts it as sent");
    assert_eq!(
        h.fake.with(|s| s.sent.len()),
        1,
        "and did not send it again"
    );
    assert!(h.db.read(outbox::list).await.unwrap().is_empty());
}

/// A try that never reached Gmail leaves nothing in Sent, so the retry
/// sends the message.
#[tokio::test]
async fn a_send_that_never_arrived_goes_out_on_the_retry() {
    let h = harness().await;
    keep_sent_copies(&h);
    let mut report = message(h.account_id, "Report");
    report.raw = Some(b"Message-ID: <r2@example.com>\r\nSubject: Report\r\n\r\nhello".to_vec());
    h.fake.fail_next(GmailError::Network("offline".into()));

    queue(&h).post(report).await.unwrap();
    h.db.write(move |c| outbox::try_now(c, now_millis()))
        .await
        .unwrap();
    let drained = queue(&h).send_due(now_millis()).await.unwrap();

    assert_eq!(drained.sent.len(), 1);
    assert_eq!(h.fake.with(|s| s.sent.len()), 1);
}

/// Gmail records a draft in history like any message: saving one adds it,
/// saving it again replaces its message, and deleting it takes it away.
#[tokio::test]
async fn drafts_reach_the_store_through_history() {
    let h = harness().await;
    h.bootstrap_all().await;
    let stored = |id: String| {
        let (db, account_id) = (h.db.clone(), h.account_id);
        async move {
            db.read(move |c| super::labels_of(c, account_id, &id))
                .await
                .unwrap()
        }
    };

    let first = h
        .sync
        .save_draft(b"Subject: Plans\r\n\r\nfirst".to_vec(), None, None)
        .await
        .unwrap();
    h.sync.incremental().await.unwrap();
    assert_eq!(stored(first.message_id.clone()).await, ["DRAFT"]);

    let second = h
        .sync
        .save_draft(
            b"Subject: Plans\r\n\r\nsecond take".to_vec(),
            None,
            Some(first.draft_id.clone()),
        )
        .await
        .unwrap();
    h.sync.incremental().await.unwrap();
    assert!(
        stored(first.message_id.clone()).await.is_empty(),
        "replaced"
    );
    assert_eq!(stored(second.message_id.clone()).await, ["DRAFT"]);

    h.sync.delete_draft(&second.draft_id).await.unwrap();
    h.sync.incremental().await.unwrap();
    assert!(stored(second.message_id).await.is_empty(), "deleted");
}

#[tokio::test]
async fn a_message_that_falls_due_during_a_switch_waits_for_it() {
    let h = harness().await;
    let outbox = queue(&h);
    let waiting = message(h.account_id, "Report");
    let id = h.db.write(move |c| outbox::put(c, &waiting)).await.unwrap();
    let held = outbox.hold(h.account_id).await;

    let drained = outbox.send_due(now_millis()).await.unwrap();
    assert!(!drained.changed, "nothing happened to it");
    assert!(
        h.fake.with(|s| s.sent.is_empty()),
        "nothing went out while the switch ran"
    );
    let row =
        h.db.read(move |c| outbox::find(c, id))
            .await
            .unwrap()
            .unwrap();
    assert_eq!(
        (row.attempts, row.problem),
        (0, None),
        "no failed try is counted"
    );

    drop(held);
    let drained = outbox.send_due(now_millis()).await.unwrap();
    assert_eq!(drained.sent.len(), 1, "it goes once the switch is over");
}

#[tokio::test]
async fn a_message_sent_during_a_switch_waits_for_the_switch_to_end() {
    let h = harness().await;
    let outbox = std::sync::Arc::new(queue(&h));
    let held = outbox.hold(h.account_id).await;
    let posting = tokio::spawn({
        let (outbox, message) = (
            std::sync::Arc::clone(&outbox),
            message(h.account_id, "Report"),
        );
        async move { outbox.post(message).await }
    });
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert!(!posting.is_finished(), "Send Now waits for the switch");
    // A row written now would keep the ids the switch is replacing.
    assert!(h.db.read(outbox::list).await.unwrap().is_empty());

    drop(held);
    let posted = posting.await.unwrap().unwrap();
    assert!(matches!(posted, Posted::Sent(_)), "{posted:?}");
    assert_eq!(h.fake.with(|s| s.sent.len()), 1);
}
