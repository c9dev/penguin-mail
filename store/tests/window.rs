mod common;

use common::{db, meta, store};
use mailrs_domain::MessageMeta;
use mailrs_store::messages::Change;
use mailrs_store::{messages, threads, window};

fn upsert(meta: MessageMeta, generation: i64) -> Change {
    Change::Upsert {
        meta: Box::new(meta),
        generation,
    }
}

#[test]
fn pruning_drops_old_threads_outside_the_inbox() {
    let (conn, id) = db();
    store(
        &conn,
        &[
            meta(id, "old", "told", 100, &[]),
            meta(id, "oldinbox", "toldinbox", 100, &["INBOX"]),
            meta(id, "new", "tnew", 5_000, &[]),
        ],
    );
    assert_eq!(
        window::prune_window(&conn, id, 1_000, "", 100).unwrap(),
        ["told"]
    );
    assert!(threads::get_thread(&conn, id, "told").unwrap().is_none());
    assert!(
        messages::thread_messages(&conn, id, "told")
            .unwrap()
            .is_empty()
    );
    assert!(
        threads::get_thread(&conn, id, "toldinbox")
            .unwrap()
            .is_some()
    );
    assert!(threads::get_thread(&conn, id, "tnew").unwrap().is_some());
}

#[test]
fn pruning_goes_on_from_the_last_thread_it_dropped() {
    let (conn, id) = db();
    store(
        &conn,
        &[
            meta(id, "a", "t1", 100, &[]),
            meta(id, "b", "t2", 100, &[]),
            meta(id, "c", "t3", 100, &[]),
        ],
    );
    let prune = |after: &str| window::prune_window(&conn, id, 1_000, after, 2).unwrap();
    assert_eq!(prune(""), ["t1", "t2"]);
    assert_eq!(prune("t2"), ["t3"]);
    assert!(prune("t3").is_empty());
}

#[test]
fn only_the_first_batch_of_a_pruning_counts_the_senders() {
    let (conn, id) = db();
    store(&conn, &[meta(id, "a", "t1", 100, &[])]);
    let stale = || -> bool {
        conn.query_row("SELECT stale FROM contact_marks", [], |row| row.get(0))
            .unwrap()
    };
    conn.execute("UPDATE contact_marks SET stale = 1, counted_row = 0", [])
        .unwrap();
    window::prune_window(&conn, id, 1_000, "t1", 2).unwrap();
    assert!(stale());
    window::prune_window(&conn, id, 1_000, "", 2).unwrap();
    assert!(!stale());
}

#[test]
fn a_thread_with_a_recent_message_survives_pruning() {
    let (conn, id) = db();
    store(
        &conn,
        &[
            meta(id, "a", "t1", 100, &[]),
            meta(id, "b", "t1", 5_000, &[]),
        ],
    );
    assert!(
        window::prune_window(&conn, id, 1_000, "", 100)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        threads::get_thread(&conn, id, "t1")
            .unwrap()
            .unwrap()
            .message_count,
        2
    );
}

#[test]
fn sweeping_removes_messages_from_older_generations() {
    let (conn, id) = db();
    messages::apply(
        &conn,
        id,
        &[
            upsert(meta(id, "stale", "t1", 100, &["INBOX"]), 1),
            upsert(meta(id, "fresh", "t1", 200, &["INBOX"]), 2),
            upsert(meta(id, "gone", "t2", 300, &["INBOX"]), 1),
        ],
    )
    .unwrap();
    assert_eq!(window::sweep_stale(&conn, id, 2).unwrap(), ["t1", "t2"]);
    assert_eq!(
        threads::get_thread(&conn, id, "t1")
            .unwrap()
            .unwrap()
            .message_count,
        1
    );
    assert!(threads::get_thread(&conn, id, "t2").unwrap().is_none());
}

#[test]
fn a_thread_the_sweep_trimmed_is_no_longer_whole() {
    let (conn, id) = db();
    messages::apply(
        &conn,
        id,
        &[
            upsert(meta(id, "old", "t1", 100, &[]), 1),
            upsert(meta(id, "new", "t1", 200, &["INBOX"]), 2),
            Change::MarkWhole {
                thread_id: "t1".into(),
            },
        ],
    )
    .unwrap();
    assert!(messages::is_whole(&conn, id, "t1").unwrap());
    // Writing the thread again refreshes its row and keeps the mark.
    messages::apply(
        &conn,
        id,
        &[upsert(meta(id, "new", "t1", 200, &["INBOX"]), 2)],
    )
    .unwrap();
    assert!(messages::is_whole(&conn, id, "t1").unwrap());

    window::sweep_stale(&conn, id, 2).unwrap();
    assert!(!messages::is_whole(&conn, id, "t1").unwrap());
    assert!(!messages::is_whole(&conn, id, "unknown").unwrap());
}

/// The draft counts for nothing in the list order, but a reply being
/// written to an old conversation must not leave with it.
#[test]
fn a_recent_draft_keeps_its_old_thread_from_pruning() {
    let (conn, id) = db();
    store(
        &conn,
        &[
            meta(id, "a", "t1", 100, &[]),
            meta(id, "draft", "t1", 5_000, &["DRAFT"]),
        ],
    );
    assert!(
        window::prune_window(&conn, id, 1_000, "", 100)
            .unwrap()
            .is_empty()
    );
}
