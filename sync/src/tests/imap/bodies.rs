use base64::Engine;
use mailrs_imap::ImapError;
use mailrs_store::bodies;

use super::{days_ago, message};
use crate::RAW_LIMIT;
use crate::tests::imap_harness;

/// A message with a line of text and a file of `size` bytes, the file in
/// base64 wrapped at 76 characters.
fn with_file(size: usize) -> Vec<u8> {
    let encoded = base64::engine::general_purpose::STANDARD.encode(vec![b'k'; size]);
    let wrapped: Vec<&str> = encoded
        .as_bytes()
        .chunks(76)
        .map(|line| std::str::from_utf8(line).unwrap())
        .collect();
    format!(
        "From: Ann <ann@example.com>\r\nTo: me@example.com\r\nSubject: Plans\r\n\
         Reply-To: Help Desk <help@example.org>\r\n\
         Message-ID: <plans@example.com>\r\nMIME-Version: 1.0\r\n\
         Content-Type: multipart/mixed; boundary=\"b\"\r\n\r\n\
         --b\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nThe plans are attached.\r\n\
         --b\r\nContent-Type: application/octet-stream; name=\"plans.bin\"\r\n\
         Content-Disposition: attachment; filename=\"plans.bin\"\r\n\
         Content-Transfer-Encoding: base64\r\n\r\n{}\r\n--b--\r\n",
        wrapped.join("\r\n")
    )
    .into_bytes()
}

#[tokio::test]
async fn a_small_message_is_read_whole_and_kept_for_its_files() {
    let h = imap_harness().await;
    h.imap
        .deliver_flagged("INBOX", &message("a", "Kites", ""), &[], days_ago(1));
    h.bootstrap().await;

    let body = h.sync.body("INBOX/1001/1").await.unwrap();

    assert_eq!(body.text.as_deref().map(str::trim), Some("Hi."));
    assert!(h.sync.cached_raw("INBOX/1001/1").is_some());
}

/// Three small messages in the inbox, synced, and the ids asked for in an
/// order of their own.
async fn three_in_the_inbox() -> (crate::tests::ImapHarness, Vec<String>, usize) {
    let h = imap_harness().await;
    for (tag, subject) in [("a", "One"), ("b", "Two"), ("c", "Three")] {
        h.imap
            .deliver_flagged("INBOX", &message(tag, subject, ""), &[], days_ago(1));
    }
    h.bootstrap().await;
    let ids = ["INBOX/1001/3", "INBOX/1001/1", "INBOX/1001/2"].map(String::from);
    let before = h.imap.calls().len();
    (h, ids.to_vec(), before)
}

#[tokio::test]
async fn a_threads_small_bodies_come_in_one_fetch_in_the_order_asked() {
    let (h, ids, before) = three_in_the_inbox().await;

    let bodies = h.sync.bodies_with_delivery(&ids, 4).await;

    let order: Vec<&str> = bodies.iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(order, ["INBOX/1001/3", "INBOX/1001/1", "INBOX/1001/2"]);
    for (id, body) in &bodies {
        let body = body.as_ref().unwrap();
        assert_eq!(body.text.as_deref().map(str::trim), Some("Hi."), "{id}");
        assert!(body.provenance.delivered_to.is_some(), "{id}");
    }
    let calls = h.imap.calls()[before..].to_vec();
    assert_eq!(
        calls.iter().filter(|c| c.starts_with("bodies ")).count(),
        1,
        "{calls:?}"
    );
    assert!(!calls.iter().any(|c| c.starts_with("body ")), "{calls:?}");
    let account_id = h.account_id;
    for id in ids {
        let kept =
            h.db.read(move |c| bodies::peek_body(c, account_id, &id))
                .await
                .unwrap();
        assert!(kept.is_some());
    }
}

#[tokio::test]
async fn a_message_gone_from_the_server_does_not_hold_back_the_others() {
    let (h, ids, before) = three_in_the_inbox().await;
    h.imap.remote_expunge("INBOX", 1);

    let bodies = h.sync.bodies_with_delivery(&ids, 4).await;

    let failed: Vec<&str> = bodies
        .iter()
        .filter(|(_, body)| body.is_err())
        .map(|(id, _)| id.as_str())
        .collect();
    assert_eq!(failed, ["INBOX/1001/1"]);
    assert_eq!(bodies.len(), 3);
    // The batch came back short, so each message was asked for alone.
    let calls = h.imap.calls()[before..].to_vec();
    assert!(calls.iter().any(|c| c.starts_with("bodies ")), "{calls:?}");
    assert!(calls.iter().any(|c| c == "body INBOX 3 "), "{calls:?}");
}

#[tokio::test]
async fn prefetch_keeps_an_inbox_message_unread_and_leaves_its_file_on_the_server() {
    let h = imap_harness().await;
    h.imap
        .deliver_flagged("INBOX", &with_file(100), &[], days_ago(1));
    h.bootstrap().await;

    assert!(!h.sync.prefetch_bodies_step(1).await.unwrap());

    let stored = h.imap.message("INBOX", 1).unwrap();
    assert!(
        !stored
            .flags
            .iter()
            .any(|flag| flag.eq_ignore_ascii_case("\\Seen"))
    );
    let account_id = h.account_id;
    let cached =
        h.db.read(move |c| bodies::peek_body(c, account_id, "INBOX/1001/1"))
            .await
            .unwrap();
    assert!(cached.is_some());
    let calls = h.imap.calls();
    assert!(
        !calls.iter().any(|call| call == "body INBOX 1 "),
        "{calls:?}"
    );
    assert!(
        !calls.iter().any(|call| call == "body INBOX 1 2"),
        "{calls:?}"
    );
}

#[tokio::test]
async fn a_large_message_is_read_by_its_structure_and_its_file_comes_alone() {
    let h = imap_harness().await;
    let size = RAW_LIMIT as usize;
    h.imap
        .deliver_flagged("INBOX", &with_file(size), &[], days_ago(1));
    h.bootstrap().await;

    let body = h.sync.body("INBOX/1001/1").await.unwrap();
    let file = h.sync.attachment("INBOX/1001/1", "2").await.unwrap();

    assert_eq!(
        body.text.as_deref().map(str::trim),
        Some("The plans are attached.")
    );
    assert_eq!(body.attachments[0].filename, "plans.bin");
    assert_eq!(file, vec![b'k'; size]);
    assert!(
        h.sync.cached_raw("INBOX/1001/1").is_none(),
        "the whole message never came down"
    );
}

/// A small message is read whole and a large one by its structure; both
/// keep the header that says where replies go.
#[tokio::test]
async fn both_ways_of_reading_a_body_keep_its_reply_to() {
    for size in [100, RAW_LIMIT as usize] {
        let h = imap_harness().await;
        h.imap
            .deliver_flagged("INBOX", &with_file(size), &[], days_ago(1));
        h.bootstrap().await;

        let body = h.sync.body("INBOX/1001/1").await.unwrap();

        let reply_to = body.provenance.reply_to.expect("read");
        assert_eq!(reply_to[0].email, "help@example.org", "{size}");
        assert_eq!(reply_to[0].name.as_deref(), Some("Help Desk"), "{size}");
    }
}

/// Local threading made the conversation, so the store says which
/// messages it holds; each comes from the server by where it sits now.
#[tokio::test]
async fn a_conversation_exports_every_message_it_holds() {
    let h = imap_harness().await;
    h.imap
        .deliver_flagged("INBOX", &message("a", "Kites", ""), &[], days_ago(2));
    h.imap.deliver_flagged(
        "INBOX",
        &message("b", "Re: Kites", "In-Reply-To: <a@example.com>\r\n"),
        &[],
        days_ago(1),
    );
    h.bootstrap().await;
    let thread = h.thread_of("INBOX/1001/1").await.expect("threaded");

    let mbox = String::from_utf8(h.sync.export_mbox(&thread, None).await.unwrap()).unwrap();

    assert!(mbox.contains("Subject: Kites\r\n"), "{mbox}");
    assert!(mbox.contains("Subject: Re: Kites\r\n"), "{mbox}");
}

/// A text part the client's guard refuses (too deep, too long) costs the
/// connection. The adapter remembers the message for the session, so
/// opening it again shows what arrived without asking for that part.
#[tokio::test]
async fn a_text_part_the_guard_refused_is_not_asked_for_again() {
    let h = imap_harness().await;
    h.imap
        .deliver_flagged("INBOX", &with_file(RAW_LIMIT as usize), &[], days_ago(1));
    h.bootstrap().await;
    h.imap.fail_on(
        "body INBOX 1 1",
        ImapError::Protocol("nested too deep".into()),
    );

    let first = h.sync.body("INBOX/1001/1").await.unwrap();
    let second = h.sync.body("INBOX/1001/1").await.unwrap();

    assert_eq!(first.text, None);
    assert_eq!(second.attachments[0].filename, "plans.bin");
    let asked = h
        .imap
        .calls()
        .iter()
        .filter(|c| *c == "body INBOX 1 1")
        .count();
    assert_eq!(asked, 1);
}
