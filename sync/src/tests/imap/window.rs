use super::{adapter, days_ago, fake_settings, fill, message, offering};
use crate::MailBackend;
use crate::fake::FakeImap;
use crate::tests::{imap_harness, imap_harness_on};

#[tokio::test]
async fn the_window_holds_the_inbox_and_recent_mail_under_the_locations_it_was_met_at() {
    let h = imap_harness().await;
    h.imap
        .deliver_flagged("INBOX", &message("a", "Kites", ""), &[], days_ago(400));
    h.imap
        .deliver_flagged("INBOX", &message("b", "Moss", ""), &["\\Seen"], days_ago(1));
    h.imap.deliver_flagged(
        "Archive",
        &message("c", "Old news", ""),
        &["\\Seen"],
        days_ago(400),
    );
    h.imap.deliver_flagged(
        "Archive",
        &message("d", "Fresh news", ""),
        &["\\Seen"],
        days_ago(2),
    );

    h.bootstrap().await;

    assert_eq!(
        h.ids().await,
        ["Archive/1006/2", "INBOX/1001/1", "INBOX/1001/2"]
    );
    assert_eq!(
        h.location("Archive/1006/2").await.as_deref(),
        Some("Archive/1006/2")
    );
}

#[tokio::test]
async fn a_long_inbox_loads_a_page_at_a_time_down_by_uid() {
    let h = imap_harness().await;
    for n in 0..150 {
        h.imap.deliver_flagged(
            "INBOX",
            &message(&format!("m{n}"), "Note", ""),
            &["\\Seen"],
            days_ago(1),
        );
    }
    h.imap.deliver_flagged(
        "Sent",
        &message("s", "Sent note", ""),
        &["\\Seen"],
        days_ago(1),
    );

    h.sync.bootstrap().await.unwrap();
    let first = h.ids().await;
    assert_eq!(first.len(), 100);
    assert!(
        first.contains(&"INBOX/1001/150".to_string()),
        "the newest come first"
    );
    while h.sync.backfill_step().await.unwrap() {}

    assert_eq!(h.ids().await.len(), 151);
    assert!(h.ids().await.contains(&"Sent/1002/1".to_string()));
}

#[tokio::test]
async fn a_reply_joins_the_thread_of_the_message_it_names() {
    let h = imap_harness().await;
    h.imap
        .deliver_flagged("INBOX", &message("a", "Kites", ""), &[], days_ago(3));
    h.imap.deliver_flagged(
        "INBOX",
        &message(
            "b",
            "Re: Kites",
            "In-Reply-To: <a@example.com>\r\nReferences: <a@example.com>\r\n",
        ),
        &[],
        days_ago(2),
    );
    h.imap.deliver_flagged(
        "Sent",
        &message(
            "c",
            "Re: Kites",
            "In-Reply-To: <b@example.com>\r\nReferences: <a@example.com> <b@example.com>\r\n",
        ),
        &["\\Seen"],
        days_ago(1),
    );
    h.imap
        .deliver_flagged("INBOX", &message("d", "Moss", ""), &[], days_ago(1));

    h.bootstrap().await;

    let thread = h.thread_of("INBOX/1001/1").await;
    assert!(thread.is_some());
    assert_eq!(h.thread_of("INBOX/1001/2").await, thread);
    assert_eq!(
        h.thread_of("Sent/1002/1").await,
        thread,
        "a reply filed in Sent joins too"
    );
    assert_ne!(h.thread_of("INBOX/1001/3").await, thread);
}

#[tokio::test]
async fn flags_arrive_as_keywords_and_the_size_as_the_server_counts_it() {
    let h = imap_harness().await;
    let raw = message("a", "Kites", "");
    h.imap.deliver_flagged(
        "INBOX",
        &raw,
        &["\\Seen", "\\Flagged", "$Forwarded", "\\Recent"],
        days_ago(1),
    );

    h.bootstrap().await;

    let stored = h.stored("INBOX/1001/1").await.expect("stored");
    let mut keywords = stored.held.keywords.clone();
    keywords.sort();
    assert_eq!(keywords, ["$flagged", "$forwarded", "$seen"]);
    assert!(!stored.is_unread() && stored.is_flagged());
    assert_eq!(stored.size, raw.len() as i64);
}

#[tokio::test]
async fn a_message_marked_deleted_is_not_in_the_window() {
    let h = imap_harness().await;
    h.imap.deliver_flagged(
        "INBOX",
        &message("a", "Kites", ""),
        &["\\Deleted"],
        days_ago(1),
    );
    h.bootstrap().await;
    assert!(h.ids().await.is_empty());
}

#[tokio::test]
async fn opening_a_thread_asks_the_server_for_each_of_its_messages_again() {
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
    h.imap.set_flags("INBOX", 2, &["\\Flagged"]);
    h.imap.remote_expunge("INBOX", 1);

    h.sync.ensure_thread(&thread).await.unwrap();

    assert_eq!(h.ids().await, ["INBOX/1001/2"]);
    assert!(h.stored("INBOX/1001/2").await.unwrap().is_flagged());
    assert_eq!(h.thread_of("INBOX/1001/2").await, Some(thread));
}

/// Each backfill page searches down from the UID the last page reached,
/// in a range near the page's size, so loading a long Inbox costs about
/// what listing it once does, not a whole-Inbox search per page.
#[tokio::test]
async fn a_backfill_page_searches_only_below_where_the_last_one_stopped() {
    let imap = FakeImap::new();
    fill(&imap, "INBOX", 3_000);
    let (imap, adapter) = adapter(imap);

    let mut listed = Vec::new();
    let mut cursor = None;
    loop {
        let page = adapter.backfill(30, cursor.as_deref()).await.unwrap();
        listed.extend(page.refs.into_iter().map(|r| r.id));
        match page.next {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }

    let answered = imap.with(|s| s.answered);
    eprintln!("a backfill of 3,000 messages answered {answered} UIDs");
    assert_eq!(listed.len(), 3_000);
    assert_eq!(listed.first().map(String::as_str), Some("INBOX/1001/3000"));
    assert_eq!(listed.last().map(String::as_str), Some("INBOX/1001/1"));
    assert!(
        answered <= 5 * 3_000,
        "the searches answered {answered} UIDs"
    );
}

/// What one poll and one backfill page hold on the test thread, for an
/// Inbox of 120,000 messages from yesterday that changed nothing, under
/// each kind of server. Run in release:
/// `cargo test -p mailrs-sync --release --lib -- --ignored --nocapture measure`
#[tokio::test]
#[ignore = "a measurement, run by hand in release"]
async fn measure_a_poll_and_a_backfill_page_of_a_large_inbox() {
    use crate::tests::heap::HeapMark;

    type Change = fn(&mut mailrs_imap::Capabilities);
    let kinds: [(&str, Change); 3] = [
        ("QRESYNC", |_| {}),
        ("CONDSTORE", |c| c.qresync = false),
        ("neither", |c| {
            c.qresync = false;
            c.condstore = false;
        }),
    ];
    for (kind, change) in kinds {
        let imap = super::offering(change);
        fill(&imap, "INBOX", 120_000);
        let (_imap, adapter) = adapter(imap);
        let start = adapter.changes(None).await.unwrap().state;

        let (mark, started) = (HeapMark::start(), std::time::Instant::now());
        let look = adapter.changes(Some(&start)).await.unwrap();
        let (peak, took) = (mark.peak(), started.elapsed());
        eprintln!(
            "{kind}: a poll held {peak} bytes at its peak, took {took:?}, and handed over {} changes",
            look.changes.len()
        );
        drop(look);

        let (mark, started) = (HeapMark::start(), std::time::Instant::now());
        let first = adapter.backfill(30, None).await.unwrap();
        let (peak, took) = (mark.peak(), started.elapsed());
        eprintln!("{kind}: the first backfill page held {peak} bytes and took {took:?}");
        let (mark, started) = (HeapMark::start(), std::time::Instant::now());
        adapter.backfill(30, first.next.as_deref()).await.unwrap();
        let (peak, took) = (mark.peak(), started.elapsed());
        eprintln!("{kind}: the next backfill page held {peak} bytes and took {took:?}");
    }
}

/// A server with timestamp-like UIDs (NetEase's UIDNEXT is near 1.7
/// billion) and few messages: listing the mailbox in 50,000-UID windows
/// cost about 34,000 searches, so one search over the span must do.
#[tokio::test]
async fn a_sparse_uid_mailbox_costs_one_search_not_one_per_window() {
    let h = imap_harness().await;
    h.imap
        .with(|s| s.mailbox_mut("INBOX").uidnext = 1_698_649_700);
    for n in 0..3 {
        h.imap.deliver_flagged(
            "INBOX",
            &message(&format!("s{n}"), "Sparse", ""),
            &["\\Seen"],
            days_ago(1),
        );
    }

    h.bootstrap().await;

    assert_eq!(
        h.ids().await,
        [
            "INBOX/1001/1698649700",
            "INBOX/1001/1698649701",
            "INBOX/1001/1698649702"
        ]
    );
    let searches = h.imap.calls_to("search");
    assert!(searches <= 10, "{searches} searches for 3 messages");
}

/// The looks after the first sync ask no more of such a mailbox, whether the
/// server names what changed or leaves the flags to be compared.
#[tokio::test]
async fn a_look_at_a_sparse_uid_mailbox_costs_a_few_commands() {
    for condstore in [true, false] {
        let imap = offering(|c| {
            c.qresync = false;
            c.condstore = condstore;
        });
        // Years of mail lie between the first UID and the last.
        for (n, uid) in [1_520_000_000, 1_600_000_000, 1_657_256_601]
            .into_iter()
            .enumerate()
        {
            imap.with(|s| s.mailbox_mut("INBOX").uidnext = uid);
            imap.deliver_flagged(
                "INBOX",
                &message(&format!("s{n}"), "Sparse", ""),
                &["\\Seen"],
                days_ago(1),
            );
        }
        let h = imap_harness_on(imap, fake_settings()).await;
        h.bootstrap().await;
        h.sync.incremental().await.unwrap();
        h.imap
            .set_flags("INBOX", 1_657_256_601, &["\\Seen", "\\Flagged"]);

        h.sync.incremental().await.unwrap();

        // The fake keeps the last thousand, which the windows filled.
        let calls = h.imap.calls().len();
        assert!(calls < 200, "{calls} commands, condstore {condstore}");
        let kept = h.stored("INBOX/1001/1657256601").await.unwrap();
        assert!(kept.is_flagged(), "condstore {condstore}");
    }
}
