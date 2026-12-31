//! The look through older mail for the All Attachments page, against the
//! fake Gmail, IMAP and Graph and a real store.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use mailrs_domain::{Attachment, ChangeEvent, MessageBody};
use mailrs_gmail::GmailError;
use mailrs_store::{Db, bodies, files};

use super::{Harness, harness, imap_harness};
use crate::fake::meta;
use crate::{AccountSync, set_looking};

/// The switch is one for the whole process, so these tests take turns.
static TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn looking(on: bool) -> tokio::sync::MutexGuard<'static, ()> {
    let turn = TURN.lock().await;
    set_looking(on);
    turn
}

fn pdf(part: &str, name: &str) -> Attachment {
    Attachment {
        part_id: part.into(),
        filename: name.into(),
        mime_type: "application/pdf".into(),
        size: 3,
        attachment_id: Some(format!("h{part}")),
        content_id: None,
    }
}

/// An inbox message in the fake Gmail, flagged as having files, holding
/// `attachments`.
fn mail(h: &Harness, id: &str, date: i64, attachments: Vec<Attachment>) {
    let mut m = meta(id, &format!("t-{id}"), date, &["INBOX"]);
    m.has_attachments = true;
    h.fake.seed(m);
    let body = MessageBody {
        text: Some("See the files".into()),
        attachments,
        ..Default::default()
    };
    h.fake.with(|s| {
        for a in &body.attachments {
            let key = (id.to_string(), a.attachment_id.clone().unwrap());
            s.attachments.insert(key, vec![1, 2, 3]);
        }
        s.bodies.insert(id.into(), body);
    });
}

async fn names(db: &Db) -> Vec<String> {
    db.read(|c| files::list(c, &files::Filter::default(), None, 100))
        .await
        .unwrap()
        .into_iter()
        .map(|f| f.filename)
        .collect()
}

async fn stored_body(db: &Db, id: &str) -> bool {
    let id = id.to_string();
    db.read(move |c| bodies::peek_body(c, 1, &id))
        .await
        .unwrap()
        .is_some()
}

async fn progress(db: &Db) -> (i64, i64) {
    db.read(files::progress).await.unwrap()
}

#[tokio::test]
async fn a_step_writes_names_and_no_body_newest_first() {
    let _turn = looking(true).await;
    let h = harness().await;
    for n in 0..12 {
        mail(&h, &format!("m{n:02}"), 1_000 + n, vec![pdf("2", &format!("{n:02}.pdf"))]);
    }
    h.bootstrap_all().await;
    h.drain();
    assert!(h.sync.files_step().await.unwrap(), "two still wait");
    assert_eq!(names(&h.db).await.first().map(String::as_str), Some("11.pdf"));
    assert_eq!(names(&h.db).await.len(), 10);
    assert!(!stored_body(&h.db, "m11").await);
    assert!(
        h.drain()
            .iter()
            .any(|e| matches!(e, ChangeEvent::FilesChanged { .. }))
    );
    assert!(!h.sync.files_step().await.unwrap());
    assert_eq!(names(&h.db).await.len(), 12);
    assert_eq!(progress(&h.db).await, (12, 12));
}

#[tokio::test]
async fn a_message_with_no_files_is_not_asked_again() {
    let _turn = looking(true).await;
    let h = harness().await;
    mail(&h, "bare", 1, vec![]);
    h.bootstrap_all().await;
    h.sync.files_step().await.unwrap();
    let asked = h.fake.with(|s| s.structure_fetches);
    assert_eq!(asked, 1);
    h.sync.files_step().await.unwrap();
    assert_eq!(h.fake.with(|s| s.structure_fetches), asked);
}

#[tokio::test]
async fn offline_asks_nothing_and_counts_nothing() {
    let _turn = looking(true).await;
    let mut h = harness().await;
    mail(&h, "m", 1, vec![pdf("2", "a.pdf")]);
    h.bootstrap_all().await;
    let Ok(sync) = Arc::try_unwrap(h.sync) else {
        panic!("the harness holds the only account");
    };
    h.sync = Arc::new(sync.with_network(Arc::new(AtomicBool::new(false))));
    assert!(!h.sync.files_step().await.unwrap());
    assert_eq!(h.fake.with(|s| s.structure_fetches), 0);
    assert_eq!(progress(&h.db).await, (0, 1));
}

#[tokio::test]
async fn switched_off_it_asks_for_nothing() {
    let _turn = looking(false).await;
    let h = harness().await;
    mail(&h, "m", 1, vec![pdf("2", "a.pdf")]);
    h.bootstrap_all().await;
    assert!(!h.sync.files_step().await.unwrap());
    assert_eq!(h.fake.with(|s| s.structure_fetches), 0);
}

#[tokio::test]
async fn three_failures_give_a_message_up() {
    let _turn = looking(true).await;
    let h = harness().await;
    mail(&h, "m", 1, vec![pdf("2", "a.pdf")]);
    h.bootstrap_all().await;
    for _ in 0..3 {
        h.fake.fail_next(GmailError::NotFound);
        h.sync.files_step().await.unwrap();
    }
    assert_eq!(progress(&h.db).await, (1, 1));
    h.sync.files_step().await.unwrap();
    assert!(names(&h.db).await.is_empty(), "not asked a fourth time");
}

#[tokio::test]
async fn a_connection_lost_during_a_step_counts_no_try() {
    let _turn = looking(true).await;
    let h = harness().await;
    mail(&h, "m", 1, vec![pdf("2", "a.pdf")]);
    h.bootstrap_all().await;
    for _ in 0..3 {
        h.fake.fail_next(GmailError::Network("unreachable".into()));
        assert!(!h.sync.files_step().await.unwrap());
    }
    assert_eq!(progress(&h.db).await, (0, 1));
    h.sync.files_step().await.unwrap();
    assert_eq!(names(&h.db).await, ["a.pdf"]);
}

async fn look_until_done(sync: &AccountSync) {
    while sync.files_step().await.unwrap() {}
}

#[tokio::test]
async fn an_imap_account_gets_names_and_no_body() {
    let _turn = looking(true).await;
    let h = imap_harness().await;
    let raw = "From: Ann <ann@example.com>\r\nTo: me@example.com\r\nSubject: Plans\r\n\
        Message-ID: <plans@example.com>\r\nMIME-Version: 1.0\r\n\
        Content-Type: multipart/mixed; boundary=\"b\"\r\n\r\n\
        --b\r\nContent-Type: text/plain\r\n\r\nAttached.\r\n\
        --b\r\nContent-Type: application/pdf; name=\"plans.pdf\"\r\n\
        Content-Disposition: attachment; filename=\"plans.pdf\"\r\n\
        Content-Transfer-Encoding: base64\r\n\r\nYWJj\r\n--b--\r\n";
    h.imap
        .deliver_flagged("INBOX", raw.as_bytes(), &[], crate::now_millis() - 1_000);
    h.bootstrap().await;
    look_until_done(&h.sync).await;
    assert_eq!(names(&h.db).await, ["plans.pdf"]);
    assert!(!stored_body(&h.db, "INBOX/1001/1").await);
}

#[tokio::test]
async fn a_microsoft_account_gets_names_and_no_body() {
    let _turn = looking(true).await;
    let h = super::microsoft::outlook().await;
    let id = h.fake.deliver(
        &h.fake.folder_id("inbox"),
        crate::fake::FakeMail {
            at: crate::now_millis() - 1_000,
            files: vec![("quote.pdf", "application/pdf", b"abc".to_vec())],
            ..Default::default()
        },
    );
    h.bootstrap_all().await;
    look_until_done(&h.sync).await;
    assert_eq!(names(&h.db).await, ["quote.pdf"]);
    assert!(!stored_body(&h.db, &id).await);
}

/// Imported mail has no server, so its loop looks when it starts, when
/// poked and now and then.
#[tokio::test]
async fn imported_mail_gets_names_at_the_start_when_poked_and_later() {
    let _turn = looking(true).await;
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(&dir.path().join("mail.db")).unwrap();
    let place = crate::make_place(&db).await.unwrap();
    let config = crate::EngineConfig {
        backfill_pause: std::time::Duration::from_millis(1),
        poll_interval: std::time::Duration::from_millis(200),
        ..Default::default()
    };
    let (engine, _events) = crate::SyncEngine::new(db.clone(), config);
    let letter = |n: usize| crate::Imported {
        folder: vec!["Old".into()],
        raw: format!(
            "From: Ann <ann@example.com>\r\nSubject: {n}\r\nMessage-ID: <{n}@x>\r\n\
             MIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"b\"\r\n\r\n\
             --b\r\nContent-Type: text/plain\r\n\r\nAttached.\r\n\
             --b\r\nContent-Type: application/pdf; name=\"{n}.pdf\"\r\n\
             Content-Disposition: attachment; filename=\"{n}.pdf\"\r\n\r\nabc\r\n--b--\r\n"
        )
        .into_bytes(),
        ..Default::default()
    };
    let (sender, _held) = async_channel::unbounded();
    let services = crate::AccountServices::place(db.clone(), place);
    let sync = AccountSync::new(place, services, db.clone(), sender);
    let looked = async |total: i64| {
        let done = async {
            while progress(&db).await != (total, total) {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        };
        tokio::time::timeout(std::time::Duration::from_secs(20), done)
            .await
            .expect("the look through imported mail never ended");
    };
    // More than one step, so the loop has to go on by itself.
    sync.keep_imported((0..12).map(letter).collect()).await.unwrap();
    engine.start_account(place, crate::AccountServices::place(db.clone(), place));
    looked(12).await;
    sync.keep_imported(vec![letter(12)]).await.unwrap();
    engine.poke(place);
    looked(13).await;
    // Mail put back by Undo pokes nothing.
    sync.keep_imported(vec![letter(13)]).await.unwrap();
    looked(14).await;
    assert_eq!(names(&db).await.len(), 14);
    engine.stop_account(place);
}
