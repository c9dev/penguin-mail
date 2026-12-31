use std::collections::HashMap;
use std::sync::Arc;

use mailrs_domain::{Account, AccountState, Attachment, Folder, MessageBody};
use mailrs_store::{bodies, messages};

use super::harness;
use crate::fake::meta;
use crate::mailbox::{Loaded, Mailbox, Mailboxes, Scope, View};
use crate::now_millis;

const DAY: i64 = 24 * 60 * 60 * 1000;

#[tokio::test]
async fn opening_a_thread_pulls_messages_outside_the_window() {
    let h = harness().await;
    let now = now_millis();
    h.fake.seed(meta("recent", "t1", now, &["INBOX"]));
    h.fake.seed(meta("older", "t1", now - 60 * DAY, &[]));
    h.bootstrap_all().await;
    assert_eq!(h.thread("t1").await.unwrap().message_count, 1);
    h.sync.ensure_thread("t1").await.unwrap();
    assert_eq!(h.thread("t1").await.unwrap().message_count, 2);
    let ids: Vec<String> =
        h.db.read(|c| messages::thread_messages(c, 1, "t1"))
            .await
            .unwrap()
            .into_iter()
            .map(|m| m.id)
            .collect();
    assert_eq!(ids, ["older", "recent"]);
}

#[tokio::test]
async fn opening_a_thread_gmail_no_longer_has_removes_it() {
    let h = harness().await;
    h.fake.seed(meta("recent", "t1", now_millis(), &["INBOX"]));
    h.bootstrap_all().await;
    h.fake.remote_delete_silently("recent");
    h.sync.ensure_thread("t1").await.unwrap();
    assert!(h.thread("t1").await.is_none());
}

#[tokio::test]
async fn bodies_are_fetched_once_then_served_from_the_cache() {
    let h = harness().await;
    h.fake.seed(meta("a", "t1", now_millis(), &["INBOX"]));
    h.bootstrap_all().await;
    let body = MessageBody {
        html: None,
        text: Some("hello".into()),
        provenance: mailrs_domain::Provenance {
            delivered_to: Some(vec![]),
            reply_to: Some(vec![]),
            // Read from the message, so a message with no such header says so.
            authentication: Some(Default::default()),
            list: Some(false),
            forwarded: Some(false),
            ..Default::default()
        },
        ..Default::default()
    };
    h.fake.with(|s| {
        s.bodies.insert("a".into(), body.clone());
    });
    assert_eq!(h.sync.body("a").await.unwrap(), body);
    assert_eq!(h.sync.body("a").await.unwrap(), body);
    assert_eq!(h.fake.with(|s| s.body_fetches), 1);
}

/// A thread with one message `a` whose body the server holds, ready for `body`.
async fn with_a_body(h: &super::Harness) {
    h.fake.seed(meta("a", "t1", now_millis(), &["INBOX"]));
    h.bootstrap_all().await;
    h.fake.with(|s| {
        s.bodies.insert(
            "a".into(),
            MessageBody {
                text: Some("hello".into()),
                ..Default::default()
            },
        );
    });
}

fn rate_limited(wait: Option<std::time::Duration>) -> mailrs_gmail::GmailError {
    mailrs_gmail::GmailError::RateLimited { retry_after: wait }
}

#[tokio::test(start_paused = true)]
async fn a_short_rate_limit_is_waited_out_when_a_body_is_opened() {
    let h = harness().await;
    with_a_body(&h).await;
    h.fake.fail_call(
        "users.messages.get",
        0,
        rate_limited(Some(std::time::Duration::from_secs(1))),
    );
    let body = h.sync.body("a").await.expect("the second ask is answered");
    assert_eq!(body.text.as_deref(), Some("hello"));
}

#[tokio::test(start_paused = true)]
async fn a_rate_limit_that_names_no_wait_is_waited_out_too() {
    let h = harness().await;
    with_a_body(&h).await;
    h.fake.fail_call("users.messages.get", 0, rate_limited(None));
    assert!(h.sync.body("a").await.is_ok());
}

#[tokio::test(start_paused = true)]
async fn a_long_rate_limit_is_not_waited_out_on_the_reader() {
    let h = harness().await;
    with_a_body(&h).await;
    h.fake.fail_call(
        "users.messages.get",
        0,
        rate_limited(Some(std::time::Duration::from_secs(60))),
    );
    let started = tokio::time::Instant::now();
    assert!(h.sync.body("a").await.is_err());
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
}

#[tokio::test(start_paused = true)]
async fn a_server_that_keeps_refusing_is_given_up_on() {
    let h = harness().await;
    with_a_body(&h).await;
    for _ in 0..4 {
        h.fake.fail_call(
            "users.messages.get",
            0,
            rate_limited(Some(std::time::Duration::from_secs(1))),
        );
    }
    assert!(h.sync.body("a").await.is_err());
}

#[tokio::test]
async fn prefetch_caches_only_the_requested_newest_inbox_bodies() {
    let h = harness().await;
    let now = now_millis();
    for (id, date, labels) in [
        ("old", now - 30, vec!["INBOX"]),
        ("middle", now - 20, vec!["INBOX", "UNREAD"]),
        ("new", now - 10, vec!["INBOX", "UNREAD"]),
        ("archived", now, vec![]),
    ] {
        h.fake.seed(meta(id, &format!("t{id}"), date, &labels));
        h.fake.with(|s| {
            s.bodies.insert(
                id.into(),
                MessageBody {
                    text: Some(id.into()),
                    ..Default::default()
                },
            );
        });
    }
    h.bootstrap_all().await;

    assert!(h.sync.prefetch_bodies_step(2).await.unwrap());
    assert!(!h.sync.prefetch_bodies_step(2).await.unwrap());
    assert!(!h.sync.prefetch_bodies_step(2).await.unwrap());
    assert_eq!(h.fake.with(|s| s.body_fetches), 2);
    assert_eq!(
        h.fake.with(|s| (s.raw_fetches, s.structure_fetches)),
        (0, 2),
        "prefetch reads text parts, not whole messages"
    );

    let account_id = h.account_id;
    for (id, cached) in [
        ("old", false),
        ("middle", true),
        ("new", true),
        ("archived", false),
    ] {
        let message_id = id.to_string();
        let body =
            h.db.read(move |c| bodies::peek_body(c, account_id, &message_id))
                .await
                .unwrap();
        assert_eq!(body.is_some(), cached, "cache state for {id}");
    }
    assert_eq!(h.accessed_at("middle").await, 0);
    assert_eq!(h.accessed_at("new").await, 0);
    assert_eq!(h.labels_of("new").await, ["INBOX", "UNREAD"]);
}

#[tokio::test]
async fn prefetch_does_not_loop_when_the_cache_cannot_hold_a_body() {
    let h = harness().await;
    h.fake.seed(meta("a", "t1", now_millis(), &["INBOX"]));
    h.fake.with(|s| {
        s.bodies.insert(
            "a".into(),
            MessageBody {
                text: Some("larger than the cache".into()),
                ..Default::default()
            },
        );
    });
    h.bootstrap_all().await;
    let sync = h
        .sync_with(std::time::Duration::from_secs(1))
        .with_limits(30, 1);

    assert!(!sync.prefetch_bodies_step(1).await.unwrap());
    assert!(!sync.prefetch_bodies_step(1).await.unwrap());
    assert_eq!(h.fake.with(|s| s.body_fetches), 1);
}

#[tokio::test]
async fn bodies_of_unstored_messages_are_not_cached() {
    let h = harness().await;
    h.fake.with(|s| {
        s.messages
            .insert("x".into(), meta("x", "t1", 1, &["INBOX"]));
        s.bodies.insert("x".into(), MessageBody::default());
    });
    h.sync.body("x").await.unwrap();
    h.sync.body("x").await.unwrap();
    assert_eq!(h.fake.with(|s| s.body_fetches), 2);
}

#[tokio::test]
async fn opening_an_unchanged_thread_announces_nothing() {
    let h = harness().await;
    h.fake.seed(meta("a", "t1", now_millis(), &["INBOX"]));
    h.bootstrap_all().await;
    h.sync.ensure_thread("t1").await.unwrap();
    h.drain();
    h.sync.ensure_thread("t1").await.unwrap();
    assert!(h.drain().is_empty());

    h.fake.seed(meta("b", "t1", now_millis(), &["INBOX"]));
    h.sync.ensure_thread("t1").await.unwrap();
    assert_eq!(h.drain().len(), 1);
    h.sync.ensure_thread("t1").await.unwrap();
    assert!(h.drain().is_empty());

    h.fake.remote_delete_silently("a");
    h.fake.remote_delete_silently("b");
    h.sync.ensure_thread("t1").await.unwrap();
    assert_eq!(h.drain().len(), 1);
    h.sync.ensure_thread("t1").await.unwrap();
    assert!(h.drain().is_empty());
}

#[tokio::test]
async fn opening_a_thread_announces_a_label_change_but_not_a_new_label_order() {
    let h = harness().await;
    h.fake
        .seed(meta("a", "t1", now_millis(), &["UNREAD", "INBOX"]));
    h.bootstrap_all().await;
    h.sync.ensure_thread("t1").await.unwrap();
    h.drain();

    // Gmail hands back the same memberships with the inbox named twice.
    // The fake keeps them as given, so the store's own normalizing decides:
    // it keeps each once, and nothing changed.
    h.fake.with(|s| {
        s.messages.get_mut("a").unwrap().held.mailboxes = vec!["INBOX".into(), "INBOX".into()];
    });
    h.sync.ensure_thread("t1").await.unwrap();
    assert!(h.drain().is_empty());

    h.fake.with(|s| {
        mailrs_gmail::labels::set_label_ids(s.messages.get_mut("a").unwrap(), &["INBOX".into()]);
    });
    h.sync.ensure_thread("t1").await.unwrap();
    assert_eq!(h.drain().len(), 1);
    assert_eq!(h.labels_of("a").await, ["INBOX"]);
}

#[tokio::test]
async fn reading_a_cached_body_records_the_read() {
    let h = harness().await;
    h.fake.seed(meta("a", "t1", now_millis(), &["INBOX"]));
    h.bootstrap_all().await;
    h.fake.with(|s| {
        s.bodies.insert("a".into(), MessageBody::default());
    });
    h.sync.body("a").await.unwrap();
    let stored = h.accessed_at("a").await;
    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    h.sync.body("a").await.unwrap();
    let mut read_again = h.accessed_at("a").await;
    for _ in 0..100 {
        if read_again > stored {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        read_again = h.accessed_at("a").await;
    }
    assert!(read_again > stored, "{read_again} is not after {stored}");
}

#[tokio::test]
async fn opening_a_thread_fetched_whole_right_after_history_asks_gmail_nothing() {
    let h = harness().await;
    let now = now_millis();
    h.fake.seed(meta("recent", "t1", now, &["INBOX"]));
    h.bootstrap_all().await;
    h.sync.ensure_thread("t1").await.unwrap();
    // A history replay with nothing to report speaks for the whole mailbox.
    h.sync.incremental().await.unwrap();
    h.fake.reset_usage();
    h.sync.ensure_thread("t1").await.unwrap();
    assert_eq!(
        h.fake.usage().by_method.get("users.threads.get"),
        None,
        "the open should trust the store and fetch nothing"
    );
}

#[tokio::test]
async fn a_thread_the_window_holds_in_part_is_fetched_whole_on_opening() {
    let h = harness().await;
    let now = now_millis();
    h.fake.seed(meta("recent", "t1", now, &["INBOX"]));
    h.fake.seed(meta("older", "t1", now - 60 * DAY, &[]));
    h.bootstrap_all().await;
    h.sync.incremental().await.unwrap();
    // The window stored only the recent message. A fresh replay says the
    // stored messages are current, not that the thread is all there.
    h.sync.ensure_thread("t1").await.unwrap();
    assert_eq!(h.thread("t1").await.unwrap().message_count, 2);
}

#[tokio::test]
async fn opening_a_thread_keeps_a_change_history_brought_while_gmail_answered() {
    let h = harness().await;
    h.fake.seed(meta("a", "t1", now_millis(), &["INBOX"]));
    h.bootstrap_all().await;
    let mut held = h.fake.hold("users.threads.get");
    let opening = h.sync.ensure_thread("t1");
    // Gmail read the thread with the message still in the inbox, then the
    // message was archived. The replay that carries the archive waits for
    // the answer to be stored, so it lands on top of it.
    let meanwhile = async {
        held.entered().await;
        h.fake.remote_relabel("a", &[], &["INBOX"]);
        held.release();
    };
    let (opened, ()) = tokio::join!(opening, meanwhile);
    opened.unwrap();
    h.sync.incremental().await.unwrap();
    assert_eq!(h.labels_of("a").await, Vec::<String>::new());
}

/// Lists the Trash through `Mailboxes`, as the window does.
async fn list_trash(h: &super::Harness) -> Vec<String> {
    let connected = HashMap::from([(h.account_id, Arc::clone(&h.sync))]);
    let lists = Mailboxes::new(Arc::new(super::Connected(connected)), h.db.clone());
    let scope = Scope::of_mail_accounts(&[Account {
        mail_off: false,
        id: h.account_id,
        email: "me@example.com".into(),
        state: AccountState::Ok,
        provider: mailrs_domain::Provider::Gmail,
        provider_name: None,
    }]);
    let trash = Mailbox::Folder {
        account_id: None,
        folder: Folder::Trash,
    };
    lists
        .list(&trash, &scope, &View::default(), Loaded::nothing())
        .await
        .expect("the Trash lists")
        .rows
        .into_iter()
        .map(|r| r.id)
        .collect()
}

/// An old conversation outside the window: two trashed messages and a
/// third that the Trash does not list.
async fn trashed_thread() -> super::Harness {
    let h = harness().await;
    let now = now_millis();
    h.fake.seed(meta("recent", "t1", now, &["INBOX"]));
    h.fake.seed(meta("first", "t9", now - 90 * DAY, &[]));
    h.fake
        .seed(meta("second", "t9", now - 89 * DAY, &["TRASH"]));
    h.fake.seed(meta("third", "t9", now - 88 * DAY, &["TRASH"]));
    h.bootstrap_all().await;
    h.fake.with(|s| s.page_size = 1000);
    h
}

#[tokio::test]
async fn opening_a_thread_a_search_fetched_whole_asks_gmail_nothing() {
    let h = trashed_thread().await;
    h.sync.incremental().await.unwrap();
    h.fake.reset_usage();

    assert_eq!(list_trash(&h).await, ["t9"]);
    let listed = h.fake.usage();
    // Two hits in one thread cost one threads.get, no more than their two
    // messages.get calls would.
    assert_eq!(listed.calls_to("users.threads.get"), 1);
    assert_eq!(listed.calls_to("users.messages.get"), 0);
    assert!(h.thread("t9").await.is_none(), "listing stores nothing");
    h.fake.reset_usage();

    h.sync.open_thread("t9").await.unwrap();

    assert_eq!(h.fake.usage().calls_to("users.threads.get"), 0);
    assert_eq!(h.thread("t9").await.unwrap().message_count, 3);
}

#[tokio::test]
async fn a_search_copy_that_history_moved_past_is_fetched_again() {
    let h = trashed_thread().await;
    h.sync.incremental().await.unwrap();
    assert_eq!(list_trash(&h).await, ["t9"]);
    // The first message is starred in the browser. The store lacks t9, so
    // the replay moves the cursor past the change without storing it.
    h.fake.remote_relabel("first", &["STARRED"], &[]);
    h.sync.incremental().await.unwrap();
    h.fake.reset_usage();

    h.sync.open_thread("t9").await.unwrap();

    assert_eq!(h.fake.usage().calls_to("users.threads.get"), 1);
    assert_eq!(h.labels_of("first").await, ["STARRED"]);
}

/// The body cache keeps to its cap, though it no longer sums every stored
/// body each time one arrives.
#[tokio::test]
async fn the_body_cache_keeps_to_its_cap() {
    let h = harness().await;
    let now = now_millis();
    for id in ["a", "b", "c"] {
        h.fake.seed(meta(id, &format!("t{id}"), now, &["INBOX"]));
        h.fake.with(|s| {
            s.bodies.insert(
                id.into(),
                mailrs_domain::MessageBody {
                    text: Some("x".repeat(600)),
                    ..Default::default()
                },
            )
        });
    }
    h.bootstrap_all().await;
    let sync = h
        .sync_with(std::time::Duration::from_secs(1))
        .with_limits(30, 1000);

    for id in ["a", "b", "c"] {
        sync.body(id).await.unwrap();
    }

    let kept: i64 =
        h.db.read(|c| {
            Ok(c.query_row("SELECT TOTAL(size) FROM bodies", [], |r| r.get::<_, f64>(0))? as i64)
        })
        .await
        .unwrap();
    assert!(kept <= 1000, "{kept} bytes kept");
}

/// A file saved right after a small message opened, and the pictures
/// drawn for it, read the raw message the open fetched.
#[tokio::test]
async fn opening_a_body_then_its_file_asks_gmail_once() {
    let h = harness().await;
    h.fake.with(|s| {
        s.messages
            .insert("m1".into(), meta("m1", "t1", 1, &["INBOX"]));
        s.bodies.insert(
            "m1".into(),
            MessageBody {
                text: Some("See the plan".into()),
                attachments: vec![Attachment {
                    part_id: "x".into(),
                    filename: "plan.pdf".into(),
                    mime_type: "application/pdf".into(),
                    size: 3,
                    attachment_id: Some("h1".into()),
                    content_id: None,
                }],
                ..MessageBody::default()
            },
        );
        s.attachments
            .insert(("m1".into(), "h1".into()), vec![1, 2, 3]);
    });
    h.sync.ensure_thread("t1").await.unwrap();
    let body = h.sync.body("m1").await.unwrap();
    let path = body.attachments[0].attachment_id.clone().unwrap();
    assert_eq!(path, crate::fake::attachment_path(0));
    assert_eq!(h.sync.attachment("m1", &path).await.unwrap(), vec![1, 2, 3]);
    assert_eq!(
        h.fake.with(|s| (s.raw_fetches, s.structure_fetches)),
        (1, 0)
    );
}

#[tokio::test]
async fn prefetch_retries_a_temporary_failure() {
    let h = harness().await;
    h.fake.seed(meta("retry", "t1", now_millis(), &["INBOX"]));
    h.fake.with(|s| {
        s.bodies.insert(
            "retry".into(),
            MessageBody {
                text: Some("ready".into()),
                ..Default::default()
            },
        );
    });
    h.bootstrap_all().await;
    h.fake
        .fail_next(mailrs_gmail::GmailError::Network("offline".into()));
    assert!(
        h.sync.prefetch_bodies_step(1).await.is_err(),
        "the engine must back off before retrying"
    );
    h.sync.prefetch_bodies_step(1).await.unwrap();
    let account = h.account_id;
    assert!(
        h.db.read(move |c| bodies::peek_body(c, account, "retry"))
            .await
            .unwrap()
            .is_some()
    );
}
