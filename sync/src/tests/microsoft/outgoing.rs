use mailrs_domain::query::{Query, Term};

use super::outlook;
use crate::fake::FakeMail;
use crate::{AccountServices, AccountSync};
use crate::{MailBackend, SearchQuery, now_millis};

const RAW: &[u8] = b"From: me@outlook.com\r\nTo: ann@example.com\r\nSubject: Hi\r\nMessage-ID: <abc@outlook.example>\r\n\r\nHello\r\n";
const DATED: &[u8] = b"From: me@outlook.com\r\nTo: ann@example.com\r\nSubject: Hi\r\nDate: Mon, 21 Dec 2026 09:00:00 +0000\r\nMessage-ID: <dated@outlook.example>\r\n\r\nHello\r\n";

#[tokio::test]
async fn a_message_goes_out_as_written_and_graph_files_it() {
    let h = outlook().await;
    h.bootstrap_all().await;
    let mail = &h.sync.services().mail;
    let id = mail.send(RAW, None).await.unwrap();
    assert_eq!(id, "abc@outlook.example");
    assert_eq!(h.fake.with(|s| s.sent.clone()), [RAW.to_vec()]);
    assert!(
        mail.find_sent("abc@outlook.example")
            .await
            .unwrap()
            .is_some()
    );
}

#[tokio::test]
async fn saving_a_draft_twice_leaves_one() {
    let h = outlook().await;
    h.bootstrap_all().await;
    let mail = &h.sync.services().mail;
    let first = mail.save_draft(None, RAW, None).await.unwrap();
    let second = mail
        .save_draft(Some(&first.draft_id), RAW, None)
        .await
        .unwrap();
    assert_ne!(first.draft_id, second.draft_id);
    let drafts = mail.list_drafts().await.unwrap();
    assert_eq!(drafts.len(), 1);
    assert_eq!(drafts[0].draft_id, second.draft_id);
}

#[tokio::test]
async fn a_replaced_draft_leaves_the_store_with_the_save() {
    let h = outlook().await;
    h.bootstrap_all().await;
    let first = h.sync.save_draft(RAW.to_vec(), None, None).await.unwrap();
    // Put the first copy in the store, as a look at Drafts would.
    let mut copy = crate::fake::meta(&first.message_id, "t1", now_millis(), &[]);
    copy.account_id = h.account_id;
    let (account_id, upsert) = (
        h.account_id,
        mailrs_store::messages::Change::Upsert {
            meta: Box::new(copy),
            generation: 1,
        },
    );
    h.db.write(move |c| mailrs_store::messages::apply(c, account_id, &[upsert]).map(drop))
        .await
        .unwrap();
    assert!(h.stored(&first.draft_id).await);

    let second = h
        .sync
        .save_draft(RAW.to_vec(), None, Some(first.draft_id.clone()))
        .await
        .unwrap();

    assert_ne!(first.draft_id, second.draft_id);
    assert!(!h.stored(&first.draft_id).await);
}

#[tokio::test]
async fn sending_a_draft_moves_it_to_sent() {
    let h = outlook().await;
    h.bootstrap_all().await;
    let mail = &h.sync.services().mail;
    let saved = mail.save_draft(None, RAW, None).await.unwrap();
    let id = mail.send_draft(&saved.draft_id).await.unwrap();
    assert_eq!(id, "abc@outlook.example");
    assert!(mail.list_drafts().await.unwrap().is_empty());
    assert_eq!(h.fake.with(|s| s.sent.len()), 1);
}

/// Immutable ids keep the draft's id once Graph moves it to Sent Items,
/// so a retry after a lost answer finds the message itself, sent.
#[tokio::test]
async fn a_draft_whose_send_answer_was_lost_is_not_sent_again() {
    let h = outlook().await;
    h.bootstrap_all().await;
    let mail = &h.sync.services().mail;
    let saved = mail.save_draft(None, RAW, None).await.unwrap();
    mail.send_draft(&saved.draft_id).await.unwrap();

    let id = mail.send_draft(&saved.draft_id).await.unwrap();

    assert_eq!(id, "abc@outlook.example");
    assert_eq!(h.fake.with(|s| s.sent.len()), 1);
}

#[tokio::test]
async fn a_search_goes_to_graph_as_kql() {
    let h = outlook().await;
    let inbox = h.fake.folder_id("inbox");
    let lunch = h.fake.deliver(
        &inbox,
        FakeMail {
            subject: "Lunch on Friday",
            at: now_millis(),
            ..FakeMail::default()
        },
    );
    h.fake.deliver(
        &inbox,
        FakeMail {
            subject: "Invoice",
            at: now_millis(),
            ..FakeMail::default()
        },
    );
    h.bootstrap_all().await;
    let found = h
        .sync
        .services()
        .mail
        .search(
            &SearchQuery::Tree(Query::term(Term::Subject("lunch".into()))),
            10,
        )
        .await
        .unwrap();
    assert_eq!(
        found.iter().map(|r| r.id.clone()).collect::<Vec<_>>(),
        [lunch]
    );
}

fn large(protected: bool) -> Vec<u8> {
    let file = vec![b'x'; 3_500_000];
    let builder = mail_builder::MessageBuilder::new()
        .from("me@outlook.com")
        .to("ann@example.com")
        .subject("Photos")
        .message_id("big@outlook.example")
        .text_body("Here they are.")
        .attachment("image/jpeg", "beach.jpg", file);
    let raw = builder.write_to_vec().unwrap();
    match protected {
        false => raw,
        // A signed message: only its top-level type matters here.
        true => String::from_utf8_lossy(&raw)
            .replacen(
                "Content-Type: multipart/mixed",
                "Content-Type: multipart/signed; protocol=\"application/pgp-signature\"",
                1,
            )
            .into_bytes(),
    }
}

#[tokio::test]
async fn shared_mail_refuses_large_messages_before_creating_a_remote_draft() {
    let fake = std::sync::Arc::new(crate::fake::FakeGraph::new());
    let mail = crate::services::Microsoft::new(
        fake.clone(),
        crate::MicrosoftSettings {
            shared: true,
            address: "shared@example.com".into(),
            provider_name: "Microsoft 365".into(),
            window_days: 30,
        },
    );
    let saved = mail.save_draft(None, RAW, None).await.unwrap();
    let raw = large(false);
    for result in [
        mail.send(&raw, None).await.map(|_| ()),
        mail.save_draft(Some(&saved.draft_id), &raw, None)
            .await
            .map(|_| ()),
    ] {
        assert!(
            matches!(result, Err(crate::BackendError::Refused(reason)) if reason.contains("3 MB")),
            "shared mail must explain its size limit before a remote write"
        );
    }
    fake.with(|state| {
        assert!(state.sent.is_empty());
        assert_eq!(state.messages.len(), 1);
        assert!(state.messages.contains_key(&saved.draft_id));
    });
    mail.send(RAW, None).await.unwrap();
    assert_eq!(fake.with(|state| state.sent.len()), 1);
}

#[tokio::test]
async fn a_large_message_goes_as_a_draft_with_its_file_uploaded() {
    let h = outlook().await;
    h.bootstrap_all().await;
    let raw = large(false);
    let id = h.sync.services().mail.send(&raw, None).await.unwrap();
    assert_eq!(id, "big@outlook.example");
    let sent = h
        .fake
        .with(|s| {
            s.messages
                .values()
                .find(|m| m.folder == s.well_known["sentitems"])
                .cloned()
        })
        .unwrap();
    assert_eq!(
        sent.message.internet_message_id.as_deref(),
        Some("<big@outlook.example>")
    );
    assert_eq!(sent.files.len(), 1);
    assert_eq!(sent.files[0].1.len(), 3_500_000);
    assert!(
        sent.raw.len() < 100_000,
        "the file went up as an upload, not inside the message"
    );
    assert!(
        h.sync
            .services()
            .mail
            .find_sent("big@outlook.example")
            .await
            .unwrap()
            .is_some()
    );
}

#[tokio::test]
async fn a_large_message_keeps_its_inline_picture_inline() {
    let h = outlook().await;
    h.bootstrap_all().await;
    let raw = mail_builder::MessageBuilder::new()
        .from("me@outlook.com")
        .to("ann@example.com")
        .subject("Photo")
        .message_id("pic@outlook.example")
        .html_body("<p>Look <img src=\"cid:pic\"></p>")
        .inline("image/jpeg", "pic", vec![b'x'; 3_500_000])
        .write_to_vec()
        .unwrap();
    h.sync.services().mail.send(&raw, None).await.unwrap();
    let sent = h
        .fake
        .with(|s| {
            s.messages
                .values()
                .find(|m| m.folder == s.well_known["sentitems"])
                .cloned()
        })
        .unwrap();
    assert_eq!(sent.files.len(), 1);
    assert!(sent.files[0].0.is_inline);
    assert_eq!(sent.files[0].0.content_id.as_deref(), Some("pic"));
}

#[tokio::test]
async fn a_large_signed_message_is_refused_with_a_reason() {
    let h = outlook().await;
    h.bootstrap_all().await;
    let refused = h.sync.services().mail.send(&large(true), None).await;
    assert!(
        matches!(refused, Err(crate::BackendError::Refused(reason)) if reason.contains("3 MB"))
    );
    assert!(h.fake.with(|s| s.sent.is_empty()));
}

#[tokio::test]
async fn an_unsayable_search_is_left_to_the_store() {
    let h = outlook().await;
    h.bootstrap_all().await;
    let answer = h
        .sync
        .services()
        .mail
        .search(&SearchQuery::Tree(Query::term(Term::Unread)), 10)
        .await;
    assert!(matches!(answer, Err(crate::BackendError::Unsupported)));
}

/// Exchange Online keeps a deleted message in Recoverable Items, where a
/// read by id still finds it. The look that follows a save must not bring
/// the replaced draft back from there.
#[tokio::test]
async fn a_replaced_draft_stays_gone_when_exchange_keeps_it() {
    let h = outlook().await;
    h.fake.with(|s| s.soft_deletes = true);
    h.bootstrap_all().await;
    let first = h.sync.save_draft(DATED.to_vec(), None, None).await.unwrap();
    h.look().await;
    assert!(h.stored(&first.draft_id).await, "the look stores the draft");

    let second = h
        .sync
        .save_draft(DATED.to_vec(), None, Some(first.draft_id.clone()))
        .await
        .unwrap();
    h.look().await;

    assert!(h.stored(&second.draft_id).await);
    assert!(
        !h.stored(&first.draft_id).await,
        "the replaced draft came back from Recoverable Items"
    );
}

/// Graph takes the final send and the answer is lost. The message is in
/// Sent Items under the draft's id: it must not be deleted as an unsent
/// draft, and the retry must find it and send nothing.
#[tokio::test]
async fn a_large_message_whose_last_answer_is_lost_goes_out_once() {
    let h = outlook().await;
    h.bootstrap_all().await;
    let mail = &h.sync.services().mail;
    let raw = large(false);
    h.fake.with(|s| s.send_answer_lost = true);
    // Graph says the draft is no draft any more, so the send is known.
    assert_eq!(mail.send(&raw, None).await.unwrap(), "big@outlook.example");
    let found = mail.find_sent("big@outlook.example").await.unwrap();
    assert!(found.is_some(), "the sent copy stays in Sent Items");
    assert_eq!(h.fake.with(|s| s.sent.len()), 1);
}

/// The folders were never listed, so the Sent folder is unknown: a look for
/// a sent message must list them first instead of answering "not sent".
#[tokio::test]
async fn a_look_in_sent_before_the_folders_are_listed_still_finds_the_message() {
    let h = outlook().await;
    let mail = &h.sync.services().mail;
    mail.send(RAW, None).await.unwrap();
    let fresh = AccountSync::new(
        h.account_id,
        AccountServices::fake_microsoft(std::sync::Arc::clone(&h.fake)),
        h.db.clone(),
        async_channel::unbounded().0,
    );
    let found = fresh.services().mail.find_sent("abc@outlook.example").await;
    assert!(matches!(found, Ok(Some(_))), "{found:?}");
}

/// A draft with a 4 MB file cannot go in one request. It is saved as a JSON
/// draft with its file uploaded, and never sent.
#[tokio::test]
async fn a_draft_with_a_large_file_is_saved_with_the_file() {
    let h = outlook().await;
    h.bootstrap_all().await;
    let mail = &h.sync.services().mail;
    let saved = mail.save_draft(None, &large(false), None).await.unwrap();
    let held = h
        .fake
        .with(|s| s.messages.get(&saved.draft_id).cloned())
        .unwrap();
    assert_eq!(held.files.len(), 1);
    assert_eq!(held.files[0].1.len(), 3_500_000);
    assert!(h.fake.with(|s| s.sent.is_empty()), "saving sends nothing");
    assert_eq!(mail.list_drafts().await.unwrap().len(), 1);
}
