use std::sync::Arc;

use mailrs_imap::{ImapError, UidSet};

use super::{days_ago, message};
use crate::ImapSettings;
use crate::fake::FakeImap;
use crate::services::ImapApi;
use crate::tests::{ImapHarness, fake_settings, imap_harness, imap_harness_on};

/// A message from one of the account's aliases, with a copy and a blind
/// copy.
fn outgoing() -> Vec<u8> {
    b"From: Me <alias@example.com>\r\nTo: Ann <ann@example.com>\r\nCc: bo@example.com\r\n\
      Bcc: cy@example.com\r\nSubject: Kites\r\nMessage-ID: <out@example.com>\r\n\r\nSunday?\r\n"
        .to_vec()
}

/// A draft to Ann that says `text`.
fn draft(text: &str) -> Vec<u8> {
    format!(
        "From: me@example.com\r\nTo: ann@example.com\r\nSubject: Plans\r\n\
         Message-ID: <draft-{text}@example.com>\r\n\r\n{text}\r\n"
    )
    .into_bytes()
}

/// The UIDs in `mailbox` on the server that are not marked deleted.
async fn undeleted(h: &ImapHarness, mailbox: &str) -> Vec<u32> {
    let mut uids = h.imap.search(mailbox, "UNDELETED").await.unwrap();
    uids.sort_unstable();
    uids
}

#[tokio::test]
async fn a_send_goes_from_the_chosen_identity_and_a_copy_is_filed_in_sent() {
    let h = imap_harness().await;
    h.bootstrap().await;

    let id = h.sync.send(outgoing(), None, None).await.unwrap();

    let submitted = h.smtp.sent();
    assert_eq!(submitted.len(), 1);
    assert_eq!(submitted[0].from, "alias@example.com");
    assert_eq!(
        submitted[0].to,
        ["ann@example.com", "bo@example.com", "cy@example.com"]
    );
    assert!(
        !String::from_utf8_lossy(&submitted[0].raw).contains("cy@example.com"),
        "no recipient sees the blind copy"
    );
    assert_eq!(id, "Sent/1002/1");
    let copy = h.imap.body("Sent", 1, "").await.unwrap().unwrap();
    assert!(String::from_utf8_lossy(&copy).contains("Bcc: cy@example.com"));
    let flags = h
        .imap
        .flags("Sent", &UidSet::from_uids([1]), None)
        .await
        .unwrap();
    assert!(flags[0].flags.iter().any(|f| f == "\\Seen"));
}

/// The message went, and one failed append to Sent gets a second try.
#[tokio::test]
async fn a_copy_sent_mail_could_not_take_at_first_is_filed_on_a_second_try() {
    let h = imap_harness().await;
    h.bootstrap().await;
    h.imap
        .fail_on("append Sent", ImapError::Protocol("NO try again".into()));
    h.sync.send(outgoing(), None, None).await.unwrap();
    assert_eq!(h.smtp.sent().len(), 1);
    assert_eq!(undeleted(&h, "Sent").await.len(), 1, "the copy is in Sent");
    assert!(
        !h.drain()
            .iter()
            .any(|e| matches!(e, mailrs_domain::ChangeEvent::WriteFailed { .. }))
    );
}

/// When Sent will not take a copy at all, the person hears so once.
#[tokio::test]
async fn a_copy_sent_mail_will_not_take_is_told_once() {
    let h = imap_harness().await;
    h.bootstrap().await;
    h.imap
        .fail_on("append Sent", ImapError::Protocol("NO full".into()));
    h.imap
        .fail_on("append Sent", ImapError::Protocol("NO full".into()));
    h.sync.send(outgoing(), None, None).await.unwrap();
    assert_eq!(h.smtp.sent().len(), 1, "sent once all the same");
    let told = h
        .drain()
        .into_iter()
        .filter(|e| matches!(e, mailrs_domain::ChangeEvent::WriteFailed { .. }))
        .count();
    assert_eq!(told, 1);
}

#[tokio::test]
async fn a_server_that_files_what_it_sends_gets_no_copy() {
    let settings = ImapSettings {
        files_sent_mail: true,
        ..fake_settings()
    };
    let h = imap_harness_on(FakeImap::new(), settings).await;
    h.bootstrap().await;

    h.sync.send(outgoing(), None, None).await.unwrap();

    assert_eq!(h.smtp.sent().len(), 1);
    assert!(h.imap.search("Sent", "ALL").await.unwrap().is_empty());
}

#[tokio::test]
async fn a_copy_that_fails_to_file_does_not_fail_the_send() {
    let h = imap_harness().await;
    h.bootstrap().await;
    h.imap.fail_on(
        "append Sent",
        ImapError::Network("the server went away".into()),
    );
    h.imap.fail_on(
        "append Sent",
        ImapError::Network("the server went away".into()),
    );

    let id = h.sync.send(outgoing(), None, None).await.unwrap();

    assert_eq!(id, "<out@example.com>");
    assert_eq!(
        h.smtp.sent().len(),
        1,
        "sent once, and the outbox will not send again"
    );
}

#[tokio::test]
async fn a_retry_finds_the_copy_already_in_sent() {
    let h = imap_harness().await;
    h.bootstrap().await;
    h.sync.send(outgoing(), None, None).await.unwrap();

    assert_eq!(
        h.sync.sent_copy(&outgoing()).await.unwrap().as_deref(),
        Some("Sent/1002/1")
    );
}

#[tokio::test]
async fn a_draft_is_saved_replaced_and_sent_from_the_drafts_mailbox() {
    let h = imap_harness().await;
    h.bootstrap().await;

    let first = h.sync.save_draft(draft("one"), None, None).await.unwrap();
    let second = h
        .sync
        .save_draft(draft("two"), None, Some(first.draft_id.clone()))
        .await
        .unwrap();

    assert_eq!(first.draft_id, "Drafts/1003/1");
    assert_eq!(
        (second.draft_id.as_str(), second.message_id.as_str()),
        ("Drafts/1003/2", "Drafts/1003/2")
    );
    assert_eq!(undeleted(&h, "Drafts").await, [2]);
    let flags = h
        .imap
        .flags("Drafts", &UidSet::from_uids([2]), None)
        .await
        .unwrap();
    assert!(flags[0].flags.iter().any(|f| f == "\\Draft"));

    h.sync.send_draft(&second.draft_id).await.unwrap();

    assert!(undeleted(&h, "Drafts").await.is_empty());
    let submitted = h.smtp.sent();
    assert!(String::from_utf8_lossy(&submitted[0].raw).contains("two"));
    assert_eq!(
        undeleted(&h, "Sent").await,
        [1],
        "the sent draft is filed in Sent"
    );
}

#[tokio::test]
async fn a_replaced_draft_leaves_the_store_with_the_save() {
    let h = imap_harness().await;
    h.bootstrap().await;
    let first = h.sync.save_draft(draft("one"), None, None).await.unwrap();
    h.sync.incremental().await.unwrap();
    assert!(
        h.ids().await.contains(&first.draft_id),
        "the look stores it"
    );

    h.sync
        .save_draft(draft("two"), None, Some(first.draft_id.clone()))
        .await
        .unwrap();

    assert!(!h.ids().await.contains(&first.draft_id));
}

/// The server took the draft but the answer never arrived, so the client
/// saw a failure. A server that files what it sends has a copy in Sent by
/// then, and the retry finds it there instead of sending again.
#[tokio::test]
async fn a_draft_whose_send_answer_was_lost_is_not_sent_again() {
    let settings = ImapSettings {
        files_sent_mail: true,
        ..fake_settings()
    };
    let h = imap_harness_on(FakeImap::new(), settings).await;
    h.bootstrap().await;
    let saved = h.sync.save_draft(draft("one"), None, None).await.unwrap();
    h.smtp
        .fail_next(ImapError::Network("the answer was lost".into()));
    h.sync.send_draft(&saved.draft_id).await.unwrap_err();
    h.imap
        .deliver_flagged("Sent", &draft("one"), &["\\Seen"], days_ago(0));

    let sent = h.sync.send_draft(&saved.draft_id).await.unwrap();

    assert_eq!(
        sent,
        crate::DraftSent::AlreadySent,
        "the caller reads the draft as sent"
    );
    assert!(h.smtp.sent().is_empty(), "the retry sent nothing");
    assert!(
        undeleted(&h, "Drafts").await.is_empty(),
        "the draft is gone"
    );
}

#[tokio::test]
async fn a_draft_with_no_message_id_still_goes_out() {
    let h = imap_harness().await;
    h.bootstrap().await;
    let raw =
        b"From: me@example.com\r\nTo: ann@example.com\r\nSubject: Plans\r\n\r\nno id\r\n".to_vec();
    let saved = h.sync.save_draft(raw, None, None).await.unwrap();

    h.sync.send_draft(&saved.draft_id).await.unwrap();

    assert_eq!(h.smtp.sent().len(), 1);
    assert!(undeleted(&h, "Drafts").await.is_empty());
}

#[tokio::test]
async fn a_draft_saved_elsewhere_is_found_by_its_id_and_deleted() {
    let h = imap_harness().await;
    h.imap.deliver_flagged(
        "Drafts",
        &message("d", "Plans", ""),
        &["\\Draft", "\\Seen"],
        days_ago(1),
    );
    h.bootstrap().await;

    let draft_id = h.sync.draft_id_for("Drafts/1003/1").await.unwrap();
    assert_eq!(draft_id.as_deref(), Some("Drafts/1003/1"));
    h.sync.delete_draft("Drafts/1003/1").await.unwrap();

    assert!(undeleted(&h, "Drafts").await.is_empty());
}

/// Dovecot's first APPEND into a listed but unmade mailbox answers an
/// APPENDUID one UIDVALIDITY ahead of what SELECT reports, so the id the
/// caller gets must come from re-checking with a SELECT, not from taking
/// APPENDUID's number as given.
#[tokio::test]
async fn a_draft_saved_into_an_unmade_mailbox_keeps_the_uidvalidity_select_reports() {
    let imap = FakeImap::new();
    imap.with(|s| s.mailbox_mut("Drafts").unmade = true);
    let h = imap_harness_on(imap, fake_settings()).await;
    h.bootstrap().await;

    let saved = h.sync.save_draft(draft("one"), None, None).await.unwrap();

    let selected = h.imap.select("Drafts", None).await.unwrap().uidvalidity;
    assert_eq!(saved.draft_id, format!("Drafts/{selected}/1"));
    assert_eq!(undeleted(&h, "Drafts").await, [1]);
}

#[tokio::test]
async fn a_message_with_a_non_ascii_address_is_refused_when_the_server_cannot_carry_it() {
    let h = imap_harness().await;
    h.bootstrap().await;
    h.smtp.with(|s| s.smtp_utf8 = false);

    let raw = b"From: Me <alias@example.com>\r\nTo: Jos\xc3\xa9 <jos\xc3\xa9@example.com>\r\n\
        Subject: Kites\r\nMessage-ID: <accent@example.com>\r\n\r\nSunday?\r\n"
        .to_vec();

    let err = h.sync.send(raw, None, None).await.unwrap_err();
    assert!(
        err.to_string().contains("cannot do that"),
        "the person sees a plain refusal, not the server's own words: {err}"
    );
    assert!(h.smtp.sent().is_empty(), "nothing went out");
}

/// A Send Later draft that another program saved again is a new message
/// and the old one is gone. Nothing was sent from here, so the missing
/// draft must not read as sent.
#[tokio::test]
async fn a_scheduled_draft_edited_elsewhere_is_kept_in_the_outbox_not_called_sent() {
    use std::collections::HashMap;

    use mailrs_store::outbox::{self, Queued};

    use crate::tests::Connected;
    use crate::{Outbox, now_millis};

    let h = imap_harness().await;
    h.bootstrap().await;
    let outbox = Outbox::new(
        Arc::new(Connected(HashMap::from([(
            h.account_id,
            Arc::clone(&h.sync),
        )]))),
        h.db.clone(),
    );
    let at = now_millis() + 60_000;
    let later = Queued {
        account_id: h.account_id,
        subject: "Plans".into(),
        recipients: "ann@example.com".into(),
        send_at: at,
        raw: Some(draft("one")),
        composer: "{}".into(),
        ..Queued::default()
    };
    outbox.schedule(later).await.unwrap();
    let row = h.db.read(outbox::scheduled).await.unwrap().remove(0);
    let old = row.draft_id.expect("the draft holds the bytes");
    // A phone saves the edit as a new message and deletes the old one.
    h.imap.deliver_flagged(
        "Drafts",
        &draft("edited"),
        &["\\Draft", "\\Seen"],
        days_ago(0),
    );
    h.sync.delete_draft(&old).await.unwrap();

    let drained = outbox.send_due(at + 1).await.unwrap();

    assert!(drained.sent.is_empty(), "nothing went out: {drained:?}");
    assert!(h.smtp.sent().is_empty());
    let rows = h.db.read(outbox::stuck).await.unwrap();
    assert_eq!(rows.len(), 1, "the row waits in the Outbox");
    assert!(
        rows[0]
            .problem
            .as_deref()
            .is_some_and(|p| p.contains("no longer in Drafts")),
        "{:?}",
        rows[0].problem
    );
}

/// A first try that went out and removed the draft, and then died before the
/// row was removed, finds no draft on the next try. It may have been sent.
#[tokio::test]
async fn a_missing_draft_on_a_later_try_says_it_may_have_been_sent() {
    use std::collections::HashMap;

    use mailrs_store::outbox::{self, Queued};

    use crate::tests::Connected;
    use crate::{Outbox, now_millis};

    let h = imap_harness().await;
    h.bootstrap().await;
    let outbox = Outbox::new(
        Arc::new(Connected(HashMap::from([(
            h.account_id,
            Arc::clone(&h.sync),
        )]))),
        h.db.clone(),
    );
    let at = now_millis() + 60_000;
    let later = Queued {
        account_id: h.account_id,
        subject: "Plans".into(),
        recipients: "ann@example.com".into(),
        send_at: at,
        raw: Some(draft("one")),
        composer: "{}".into(),
        ..Queued::default()
    };
    outbox.schedule(later).await.unwrap();
    let row = h.db.read(outbox::scheduled).await.unwrap().remove(0);
    let (id, old) = (row.id, row.draft_id.unwrap());
    h.sync.delete_draft(&old).await.unwrap();
    h.db.write(move |c| {
        let mut row = outbox::find(c, id)?.unwrap();
        row.attempts = 1;
        outbox::update(c, &row).map(drop)
    })
    .await
    .unwrap();

    outbox.send_due(at + 1).await.unwrap();

    let rows = h.db.read(outbox::stuck).await.unwrap();
    assert!(
        rows[0]
            .problem
            .as_deref()
            .is_some_and(|p| p.contains("may have been sent")),
        "{:?}",
        rows[0].problem
    );
}

/// The connection drops after the server answered APPEND and before it
/// answers the SELECT that checks the copy. The draft is on the server,
/// so the save must say where, not fail and file it again.
#[tokio::test]
async fn a_draft_whose_check_failed_after_the_append_is_still_named() {
    let h = imap_harness().await;
    h.bootstrap().await;
    h.imap
        .fail_on("select Drafts", ImapError::Network("reset".into()));

    let saved = h.sync.save_draft(draft("one"), None, None).await;

    assert!(saved.is_ok(), "{saved:?}");
    assert_eq!(undeleted(&h, "Drafts").await.len(), 1);
}
