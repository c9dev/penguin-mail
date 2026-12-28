mod common;

use common::{LabelChange, list_gmail_roles, meta, mixed_mail, store};
use mailrs_domain::{AccountId, ListSort, SortBy, ThreadSummary};
use mailrs_gmail::labels::set_of as set;
use mailrs_store::messages::Change;
use mailrs_store::threads::{self, ThreadFilter};
use mailrs_store::{accounts, invitations, messages, open_in_memory};
use rusqlite::Connection;

fn two_accounts() -> (Connection, AccountId, AccountId) {
    let conn = open_in_memory().unwrap();
    let a = accounts::insert_account(&conn, "a@example.com", 0).unwrap();
    let b = accounts::insert_account(&conn, "b@example.com", 0).unwrap();
    list_gmail_roles(&conn, a);
    list_gmail_roles(&conn, b);
    store(
        &conn,
        &[
            meta(a, "a1", "ta1", 100, &["INBOX"]),
            meta(b, "b1", "tb1", 300, &["INBOX", "UNREAD"]),
            meta(a, "a2", "ta2", 200, &["INBOX", "UNREAD"]),
            meta(b, "b2", "tb2", 400, &["SENT"]),
        ],
    );
    (conn, a, b)
}

const OTHERS: [&str; 4] = [
    "CATEGORY_SOCIAL",
    "CATEGORY_UPDATES",
    "CATEGORY_PROMOTIONS",
    "CATEGORY_FORUMS",
];

fn ids(rows: Vec<ThreadSummary>) -> Vec<String> {
    rows.into_iter().map(|t| t.id).collect()
}

#[test]
fn the_unified_inbox_merges_accounts_newest_first() {
    let (conn, _, _) = two_accounts();
    let inbox = ThreadFilter::unified(set("INBOX"));
    assert_eq!(
        ids(threads::list_threads(&conn, &inbox, 0, 10).unwrap()),
        ["tb1", "ta2", "ta1"]
    );
    assert_eq!(threads::count_threads(&conn, &inbox).unwrap(), 3);
    assert_eq!(threads::unread_threads(&conn, &inbox).unwrap(), 2);
}

#[test]
fn account_views_only_show_their_account() {
    let (conn, a, b) = two_accounts();
    assert_eq!(
        ids(threads::list_threads(&conn, &ThreadFilter::account(a, set("INBOX")), 0, 10).unwrap()),
        ["ta2", "ta1"]
    );
    assert_eq!(
        ids(threads::list_threads(&conn, &ThreadFilter::account(b, set("SENT")), 0, 10).unwrap()),
        ["tb2"]
    );
    assert_eq!(
        threads::unread_threads(&conn, &ThreadFilter::account(a, set("INBOX"))).unwrap(),
        1
    );
}

#[test]
fn a_unified_filter_narrows_to_one_account() {
    let (conn, a, _) = two_accounts();
    let narrowed = ThreadFilter::unified(set("INBOX")).in_account(a);
    assert_eq!(narrowed, ThreadFilter::account(a, set("INBOX")));
    assert_eq!(
        ids(threads::list_threads(&conn, &narrowed, 0, 10).unwrap()),
        ["ta2", "ta1"]
    );
}

#[test]
fn paging_walks_the_list_without_gaps() {
    let (conn, _, _) = two_accounts();
    let inbox = ThreadFilter::unified(set("INBOX"));
    let mut seen = Vec::new();
    for offset in 0..3 {
        seen.extend(ids(threads::list_threads(&conn, &inbox, offset, 1).unwrap()));
    }
    assert_eq!(seen, ["tb1", "ta2", "ta1"]);
    assert!(
        threads::list_threads(&conn, &inbox, 3, 1)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn paging_past_the_last_row_walks_the_list_without_gaps() {
    let (conn, _, _) = two_accounts();
    let inbox = ThreadFilter::unified(set("INBOX"));
    let mut seen = Vec::new();
    let mut last = None;
    for _ in 0..3 {
        let page = threads::list_threads_after(&conn, &inbox, last.as_ref(), 1).unwrap();
        last = page.last().cloned();
        seen.extend(ids(page));
    }
    assert_eq!(seen, ["tb1", "ta2", "ta1"]);
    assert!(
        threads::list_threads_after(&conn, &inbox, last.as_ref(), 1)
            .unwrap()
            .is_empty()
    );
    let mut messages = Vec::new();
    let mut last = None;
    loop {
        let page = threads::list_messages_after(&conn, &inbox, last.as_ref(), 2).unwrap();
        last = page.last().cloned();
        let done = page.len() < 2;
        messages.extend(page.into_iter().map(|row| row.message_id.unwrap()));
        if done {
            break;
        }
    }
    let by_offset: Vec<String> = threads::list_messages(&conn, &inbox, 0, 100)
        .unwrap()
        .into_iter()
        .map(|row| row.message_id.unwrap())
        .collect();
    assert_eq!(messages, by_offset);
}

#[test]
fn a_thread_carries_every_label_of_its_messages() {
    let conn = open_in_memory().unwrap();
    let id = accounts::insert_account(&conn, "me@example.com", 0).unwrap();
    list_gmail_roles(&conn, id);
    store(
        &conn,
        &[
            meta(id, "a", "t1", 100, &["INBOX"]),
            meta(id, "b", "t1", 200, &["SENT"]),
        ],
    );
    assert_eq!(
        ids(threads::list_threads(&conn, &ThreadFilter::account(id, set("INBOX")), 0, 10).unwrap()),
        ["t1"]
    );
    assert_eq!(
        ids(threads::list_threads(&conn, &ThreadFilter::account(id, set("SENT")), 0, 10).unwrap()),
        ["t1"]
    );
}

#[test]
fn ungrouped_lists_show_each_message() {
    let (conn, a, _) = two_accounts();
    store(
        &conn,
        &[meta(a, "a3", "ta1", 250, &["INBOX", "UNREAD", "STARRED"])],
    );
    let inbox = ThreadFilter::account(a, set("INBOX"));
    let rows = threads::list_messages(&conn, &inbox, 0, 10).unwrap();
    let ids: Vec<(&str, Option<&str>)> = rows
        .iter()
        .map(|r| (r.id.as_str(), r.message_id.as_deref()))
        .collect();
    assert_eq!(
        ids,
        [
            ("ta1", Some("a3")),
            ("ta2", Some("a2")),
            ("ta1", Some("a1"))
        ]
    );
    assert!(rows[0].unread && rows[0].starred);
    assert_eq!(rows[0].message_count, 1);
    assert_eq!(threads::unread_messages(&conn, &inbox).unwrap(), 2);
    assert!(
        threads::list_threads(&conn, &inbox, 0, 10)
            .unwrap()
            .iter()
            .all(|t| t.message_id.is_none())
    );
}

#[test]
fn a_label_view_of_one_account_leaves_the_others_out() {
    let (conn, a, b) = mixed_mail();
    let ids = |filter: &ThreadFilter| -> Vec<String> {
        threads::list_threads(&conn, filter, 0, 10)
            .unwrap()
            .into_iter()
            .map(|t| t.id)
            .collect()
    };
    // tb3 is in Spam and ta5 is in the Trash, so a label view drops them.
    assert_eq!(ids(&ThreadFilter::account(b, set("INBOX"))), ["tb2", "tb1"]);
    assert_eq!(
        ids(&ThreadFilter::unified(set("INBOX"))),
        ["tb2", "tb1", "ta3", "ta2", "ta1"]
    );
    // Any mail leaves out Trash and Spam, in both account and unified views.
    assert_eq!(
        ids(&ThreadFilter::everything()),
        ["tb2", "tb1", "ta4", "ta3", "ta2", "ta1"]
    );
    assert_eq!(
        ids(&ThreadFilter::everything().in_account(a)),
        ["ta4", "ta3", "ta2", "ta1"]
    );
    // A category narrows a label view without losing the account.
    let social = ThreadFilter::account(b, set("INBOX")).with_categories(&["CATEGORY_FORUMS"], &[]);
    assert_eq!(ids(&social), ["tb1"]);
    let primary = ThreadFilter::unified(set("INBOX")).with_categories(&[], &OTHERS);
    assert_eq!(ids(&primary), ["tb2", "ta1"]);
}

#[test]
fn trashing_sent_mail_takes_it_out_of_the_sent_list_and_its_count() {
    let (conn, a) = common::db();
    store(
        &conn,
        &[
            meta(a, "s1", "ts1", 100, &["SENT"]),
            meta(a, "s2", "ts2", 200, &["SENT"]),
        ],
    );
    let sent = ThreadFilter::account(a, set("SENT"));
    assert_eq!(
        ids(threads::list_threads(&conn, &sent, 0, 10).unwrap()),
        ["ts2", "ts1"]
    );
    assert_eq!(threads::count_threads(&conn, &sent).unwrap(), 2);

    // The Delete key moves the newer one to the Trash, as Gmail does.
    messages::apply(&conn, a, &[Change::label("s2", "TRASH", true)]).unwrap();

    assert_eq!(
        ids(threads::list_threads(&conn, &sent, 0, 10).unwrap()),
        ["ts1"]
    );
    assert_eq!(threads::count_threads(&conn, &sent).unwrap(), 1);
    assert_eq!(
        threads::mail_counts(&conn)
            .unwrap()
            .account(a, &set("SENT"))
            .threads,
        1,
        "the sidebar count agrees with the list"
    );
    // The Trash list is a Gmail search, but the label itself still holds it.
    let trash = ThreadFilter::account(a, set("TRASH"));
    assert_eq!(
        ids(threads::list_threads(&conn, &trash, 0, 10).unwrap()),
        ["ts2"]
    );
    assert_eq!(
        threads::mail_counts(&conn)
            .unwrap()
            .account(a, &set("TRASH"))
            .threads,
        1
    );
}

#[test]
fn spam_leaves_a_label_list_and_a_flagged_list() {
    let (conn, a) = common::db();
    store(
        &conn,
        &[
            meta(a, "j1", "tj1", 100, &["Label_1", "STARRED", "UNREAD"]),
            meta(
                a,
                "j2",
                "tj2",
                200,
                &["Label_1", "STARRED", "UNREAD", "SPAM"],
            ),
        ],
    );
    for label in ["Label_1", "STARRED"] {
        let filter = ThreadFilter::account(a, set(label));
        assert_eq!(
            ids(threads::list_threads(&conn, &filter, 0, 10).unwrap()),
            ["tj1"],
            "{label}"
        );
        assert_eq!(
            threads::unread_threads(&conn, &filter).unwrap(),
            1,
            "{label}"
        );
        assert_eq!(
            threads::mail_counts(&conn).unwrap().account(a, &set(label)),
            threads::Count {
                threads: 1,
                unread: 1
            },
            "{label}"
        );
    }
    let spam = ThreadFilter::account(a, set("SPAM"));
    assert_eq!(
        ids(threads::list_threads(&conn, &spam, 0, 10).unwrap()),
        ["tj2"]
    );
}

/// Gmail keeps a conversation in the inbox while one of its messages
/// outside the Trash is there, so deleting the start of a thread does not
/// hide the reply that arrived after it.
#[test]
fn a_reply_in_the_inbox_shows_its_thread_when_earlier_messages_are_in_the_trash() {
    let (conn, a) = common::db();
    store(
        &conn,
        &[
            meta(a, "r1", "tr", 100, &["TRASH"]),
            meta(a, "r2", "tr", 200, &["TRASH"]),
            meta(a, "r3", "tr", 300, &["INBOX", "UNREAD"]),
            meta(a, "g1", "tg", 150, &["INBOX", "TRASH"]),
        ],
    );
    let inbox = ThreadFilter::account(a, set("INBOX"));
    assert_eq!(
        ids(threads::list_threads(&conn, &inbox, 0, 10).unwrap()),
        ["tr"],
        "a thread whose only inbox message is trashed stays out"
    );
    assert_eq!(threads::count_threads(&conn, &inbox).unwrap(), 1);
    assert_eq!(
        threads::mail_counts(&conn)
            .unwrap()
            .account(a, &set("INBOX"))
            .threads,
        1,
        "the sidebar count agrees with the list"
    );
    let any = ThreadFilter::everything().in_account(a);
    assert_eq!(
        ids(threads::list_threads(&conn, &any, 0, 10).unwrap()),
        ["tr"],
        "any mail shows a thread with one message outside the Trash"
    );
}

#[test]
fn a_muted_thread_says_so_in_its_row() {
    let (conn, a) = common::db();
    store(
        &conn,
        &[
            meta(a, "m1", "t1", 100, &["MUTE"]),
            meta(a, "m2", "t2", 200, &["INBOX"]),
        ],
    );
    let muted =
        |rows: Vec<ThreadSummary>| -> Vec<bool> { rows.into_iter().map(|t| t.muted).collect() };
    let all = ThreadFilter::everything();
    assert_eq!(
        muted(threads::list_threads(&conn, &all, 0, 10).unwrap()),
        [false, true]
    );
    assert_eq!(
        muted(threads::list_messages(&conn, &all, 0, 10).unwrap()),
        [false, true]
    );
    assert_eq!(
        ids(threads::list_threads(&conn, &ThreadFilter::unified(set("MUTE")), 0, 10).unwrap()),
        ["t1"]
    );
}

fn invitation_in(conn: &Connection, account: AccountId, message_id: &str, cancelled: bool) {
    invitations::remember(
        conn,
        account,
        &invitations::Saved {
            uid: format!("{message_id}@example.com"),
            summary: "Design review".into(),
            cancelled,
            message_id: message_id.into(),
            ..Default::default()
        },
        1_000,
    )
    .unwrap();
}

#[test]
fn a_thread_whose_message_carried_an_invitation_says_so() {
    let (conn, a, _) = two_accounts();
    invitation_in(&conn, a, "a2", false);
    let inbox = ThreadFilter::account(a, set("INBOX"));
    let marked: Vec<(String, bool)> = threads::list_threads(&conn, &inbox, 0, 10)
        .unwrap()
        .into_iter()
        .map(|t| (t.id, t.invitation))
        .collect();
    assert_eq!(
        marked,
        [("ta2".to_string(), true), ("ta1".to_string(), false)]
    );
    let messages = threads::list_messages(&conn, &inbox, 0, 10).unwrap();
    assert!(
        messages
            .iter()
            .any(|m| m.message_id.as_deref() == Some("a2") && m.invitation)
    );
    assert!(
        messages
            .iter()
            .any(|m| m.message_id.as_deref() == Some("a1") && !m.invitation)
    );
}

#[test]
fn a_cancelled_invitation_leaves_no_mark() {
    let (conn, a, _) = two_accounts();
    invitation_in(&conn, a, "a2", true);
    let inbox = ThreadFilter::account(a, set("INBOX"));
    assert!(
        threads::list_threads(&conn, &inbox, 0, 10)
            .unwrap()
            .iter()
            .all(|t| !t.invitation)
    );
}

#[test]
fn a_row_carries_the_wrapper_its_message_arrived_in_even_after_the_body_is_evicted() {
    use mailrs_domain::{MessageBody, Protection};
    use mailrs_store::bodies;
    let (conn, a, _) = two_accounts();
    let inbox = ThreadFilter::account(a, set("INBOX"));
    let marks = |conn: &Connection, filter: &ThreadFilter| -> Vec<(String, Option<Protection>)> {
        threads::list_threads(conn, filter, 0, 10)
            .unwrap()
            .into_iter()
            .map(|t| (t.id, t.protection))
            .collect()
    };
    assert_eq!(
        marks(&conn, &inbox),
        [("ta2".into(), None), ("ta1".into(), None)],
        "an unopened message has no wrapper yet"
    );
    let sealed = MessageBody {
        text: Some("hi".into()),
        protection: Some(Protection::SmimeEnveloped),
        ..Default::default()
    };
    bodies::put_body(&conn, a, "a2", &sealed, 1).unwrap();
    assert_eq!(
        marks(&conn, &inbox),
        [
            ("ta2".into(), Some(Protection::SmimeEnveloped)),
            ("ta1".into(), None)
        ]
    );
    bodies::evict_bodies(&conn, 0).unwrap();
    assert_eq!(bodies::get_body(&conn, a, "a2", 2).unwrap(), None);
    assert_eq!(marks(&conn, &inbox)[0].1, Some(Protection::SmimeEnveloped));
    let single = ThreadFilter::account(a, set("INBOX"));
    let rows = threads::list_messages(&conn, &single, 0, 10).unwrap();
    assert_eq!(
        rows.iter()
            .map(|r| (r.message_id.as_deref().unwrap(), r.protection))
            .collect::<Vec<_>>(),
        [("a2", Some(Protection::SmimeEnveloped)), ("a1", None)]
    );
}

#[test]
fn a_row_carries_the_checks_of_its_newest_message_after_the_body_is_evicted() {
    use mailrs_domain::MessageBody;
    use mailrs_domain::security::{Dkim, Security};
    use mailrs_store::bodies;
    let (conn, a, _) = two_accounts();
    let inbox = ThreadFilter::account(a, set("INBOX"));
    let checks = |conn: &Connection| -> Vec<(String, Option<Security>)> {
        threads::list_threads(conn, &inbox, 0, 10)
            .unwrap()
            .into_iter()
            .map(|t| (t.id, t.security))
            .collect()
    };
    assert_eq!(
        checks(&conn),
        [("ta2".into(), None), ("ta1".into(), None)],
        "an unread message has no answer yet"
    );
    bodies::put_body(
        &conn,
        a,
        "a2",
        &MessageBody {
            text: Some("hi".into()),
            ..Default::default()
        },
        1,
    )
    .unwrap();
    let read = Security {
        tls: Some(true),
        dkim: Some(Dkim::Aligned),
        spf: Some(true),
        dmarc: Some(true),
    };
    bodies::set_security(&conn, a, "a2", read).unwrap();
    assert_eq!(checks(&conn)[0].1, Some(read));
    let per_sender = bodies::thread_security(&conn, a, "ta2").unwrap();
    assert_eq!(
        per_sender.iter().map(|(_, s)| *s).collect::<Vec<_>>(),
        [Some(read)],
        "the thread's messages answer with their sender and checks"
    );
    bodies::evict_bodies(&conn, 0).unwrap();
    assert_eq!(bodies::get_body(&conn, a, "a2", 2).unwrap(), None);
    assert_eq!(checks(&conn)[0].1, Some(read), "eviction keeps the level");
    // A later reading from a cached body has no `Received` lines: it does
    // not take back what the first one learned.
    let again = Security {
        tls: None,
        spf: Some(false),
        ..read
    };
    bodies::set_security(&conn, a, "a2", again).unwrap();
    let kept = checks(&conn)[0].1.unwrap();
    assert_eq!((kept.tls, kept.spf), (Some(true), Some(false)));
    let rows = threads::list_messages(&conn, &inbox, 0, 10).unwrap();
    assert!(
        rows.iter()
            .any(|r| r.message_id.as_deref() == Some("a2") && r.security == Some(kept))
    );
}

#[test]
fn sent_sorts_and_dates_a_conversation_by_the_newest_message_sent() {
    let (conn, a) = common::db();
    store(
        &conn,
        &[
            meta(a, "mine1", "t1", 100, &["SENT"]),
            // Someone replied to t1 long after, and t2 holds only sent mail.
            meta(a, "reply1", "t1", 900, &["INBOX"]),
            meta(a, "mine2", "t2", 500, &["SENT"]),
            meta(a, "mine3", "t3", 300, &["SENT"]),
            meta(a, "reply3", "t3", 400, &["INBOX"]),
        ],
    );
    let sent = ThreadFilter::account(a, set("SENT"));
    let rows = threads::list_threads(&conn, &sent, 0, 10).unwrap();
    assert_eq!(
        rows.iter()
            .map(|r| (r.id.as_str(), r.last_message_at))
            .collect::<Vec<_>>(),
        [("t2", 500), ("t3", 300), ("t1", 100)]
    );
    // The row stands for the sent message, and paging by it keeps the order.
    assert_eq!(rows[2].preview_message_id.as_deref(), Some("mine1"));
    // The snippet and sender come from the sent message too, not the reply.
    assert_eq!(rows[2].snippet, "snippet mine1");
    assert_eq!(rows[2].from_email, "mine1@example.com");
    // A Sent folder opened by its mailbox id reads the same way.
    let by_id = ThreadFilter::account(a, mailrs_domain::MailSet::Mailbox("SENT".into()));
    let again = threads::list_threads(&conn, &by_id, 0, 10).unwrap();
    assert_eq!(ids(again.clone()), ["t2", "t3", "t1"]);
    assert_eq!(again[2].last_message_at, 100);
    let first = threads::list_threads_after(&conn, &sent, None, 2).unwrap();
    let next = threads::list_threads_after(&conn, &sent, first.last(), 2).unwrap();
    assert_eq!(ids(next), ["t1"]);
    // Other folders still go by the newest message overall.
    let inbox = ThreadFilter::account(a, set("INBOX"));
    let rows = threads::list_threads(&conn, &inbox, 0, 10).unwrap();
    assert_eq!(
        rows.iter()
            .map(|r| (r.id.as_str(), r.last_message_at))
            .collect::<Vec<_>>(),
        [("t1", 900), ("t3", 400)]
    );
}

#[test]
fn sent_date_follows_a_message_leaving_the_folder() {
    let (conn, a) = common::db();
    store(
        &conn,
        &[
            meta(a, "m1", "t1", 100, &["SENT"]),
            meta(a, "m2", "t1", 200, &["SENT"]),
            meta(a, "m3", "t2", 150, &["SENT"]),
        ],
    );
    let sent = ThreadFilter::account(a, set("SENT"));
    assert_eq!(
        ids(threads::list_threads(&conn, &sent, 0, 10).unwrap()),
        ["t1", "t2"]
    );
    messages::apply(&conn, a, &[Change::label("m2", "SENT", false)]).unwrap();
    let rows = threads::list_threads(&conn, &sent, 0, 10).unwrap();
    assert_eq!(
        rows.iter()
            .map(|r| (r.id.as_str(), r.last_message_at))
            .collect::<Vec<_>>(),
        [("t2", 150), ("t1", 100)]
    );
}

/// Saving a reply again and again while it is written leaves its
/// conversation where it was in the inbox, reading as it did.
#[test]
fn a_draft_does_not_move_its_conversation_or_take_over_its_row() {
    let (conn, a) = common::db();
    store(
        &conn,
        &[
            meta(a, "old", "t1", 100, &["INBOX"]),
            meta(a, "new", "t2", 500, &["INBOX"]),
        ],
    );
    let inbox = ThreadFilter::account(a, set("INBOX"));
    let before = threads::list_threads(&conn, &inbox, 0, 10).unwrap();
    assert_eq!(ids(before.clone()), ["t2", "t1"]);
    for date in [900, 950] {
        store(&conn, &[meta(a, "draft", "t1", date, &["DRAFT"])]);
        let rows = threads::list_threads(&conn, &inbox, 0, 10).unwrap();
        assert_eq!(ids(rows.clone()), ["t2", "t1"]);
        assert_eq!(rows[1].last_message_at, 100);
        assert_eq!(rows[1].snippet, before[1].snippet);
        assert_eq!(rows[1].from, before[1].from);
        assert_eq!(rows[1].preview_message_id.as_deref(), Some("old"));
    }
    // Drafts still goes by the draft, and shows it.
    store(&conn, &[meta(a, "alone", "t3", 700, &["DRAFT"])]);
    let drafts = ThreadFilter::account(a, set("DRAFT"));
    let rows = threads::list_threads(&conn, &drafts, 0, 10).unwrap();
    assert_eq!(
        rows.iter()
            .map(|r| (r.id.as_str(), r.last_message_at, r.snippet.as_str()))
            .collect::<Vec<_>>(),
        [("t1", 950, "snippet draft"), ("t3", 700, "snippet alone")]
    );
    // Sent, the reply is mail like any other and moves the conversation up.
    store(&conn, &[meta(a, "draft", "t1", 960, &["SENT"])]);
    assert_eq!(
        ids(threads::list_threads(&conn, &inbox, 0, 10).unwrap()),
        ["t1", "t2"]
    );
}

#[test]
fn last_received_leaves_a_conversation_where_it_was_when_you_reply() {
    let (conn, a) = common::db();
    let mut aside = meta(a, "aside", "t2", 800, &["Label_1"]);
    aside.from.as_mut().unwrap().email = "Me@example.com".into();
    store(
        &conn,
        &[
            meta(a, "in1", "t1", 100, &["INBOX"]),
            meta(a, "in2", "t2", 500, &["INBOX"]),
            meta(a, "in3", "t3", 300, &["INBOX"]),
            meta(a, "mine", "t1", 900, &["SENT"]),
            meta(a, "draft", "t3", 950, &["DRAFT"]),
            // A reply of one's own filed outside Sent.
            aside,
            // A note to oneself is in both places, and came in.
            meta(a, "note", "t4", 400, &["INBOX", "SENT"]),
        ],
    );
    let sorted = |label: &str, by: SortBy| {
        let filter = ThreadFilter::account(a, set(label)).with_sort(ListSort {
            by,
            reversed: false,
        });
        threads::list_threads(&conn, &filter, 0, 10).unwrap()
    };
    let rows = sorted("INBOX", SortBy::Received);
    assert_eq!(
        rows.iter()
            .map(|r| (r.id.as_str(), r.last_message_at, r.snippet.as_str()))
            .collect::<Vec<_>>(),
        [
            ("t2", 500, "snippet in2"),
            ("t4", 400, "snippet note"),
            ("t3", 300, "snippet in3"),
            ("t1", 100, "snippet in1"),
        ]
    );
    assert_eq!(ids(sorted("INBOX", SortBy::Date)), ["t1", "t2", "t4", "t3"]);
    // Sent and Drafts keep to their own messages in either order.
    assert_eq!(ids(sorted("SENT", SortBy::Received)), ["t1", "t4"]);
    assert_eq!(sorted("DRAFT", SortBy::Received)[0].last_message_at, 950);
}

/// The ids of a row's mailboxes, sorted, the empty one included.
fn filed(row: &ThreadSummary) -> Vec<String> {
    let mut ids = row.mailboxes.to_vec();
    ids.sort();
    ids
}

#[test]
fn a_row_carries_the_mailboxes_of_its_mail() {
    let conn = open_in_memory().unwrap();
    let a = accounts::insert_account(&conn, "a@example.com", 0).unwrap();
    list_gmail_roles(&conn, a);
    store(
        &conn,
        &[
            meta(a, "m1", "mixed", 100, &["INBOX", "Label_1"]),
            meta(a, "m2", "mixed", 200, &["SENT"]),
            meta(a, "m3", "archived", 300, &[]),
            meta(a, "m4", "binned", 400, &["TRASH", "Label_1"]),
        ],
    );
    let get = |id: &str| threads::get_thread(&conn, a, id).unwrap().unwrap();
    assert_eq!(filed(&get("mixed")), ["INBOX", "Label_1", "SENT"]);
    // Stored and in nothing: the Archive's mail, and not the same as unknown.
    assert_eq!(filed(&get("archived")), [""]);
    // The label's list leaves the trashed thread out, so its row says Trash.
    assert_eq!(filed(&get("binned")), ["TRASH"]);

    let every = ThreadFilter::everything().in_account(a);
    let messages = threads::list_messages(&conn, &every, 0, 10).unwrap();
    let message = |id: &str| {
        let row = messages
            .iter()
            .find(|r| r.message_id.as_deref() == Some(id));
        filed(row.expect("listed"))
    };
    assert_eq!(message("m1"), ["INBOX", "Label_1"]);
    assert_eq!(message("m3"), [""]);

    // Rows a server listed get the ids, and none where the store has no mail.
    let mut listed = vec![
        ThreadSummary {
            account_id: a,
            id: "mixed".into(),
            ..ThreadSummary::default()
        },
        ThreadSummary {
            account_id: a,
            id: "gone".into(),
            ..ThreadSummary::default()
        },
        ThreadSummary {
            account_id: a,
            id: "mixed".into(),
            message_id: Some("m2".into()),
            ..ThreadSummary::default()
        },
    ];
    threads::add_mailboxes(&conn, &mut listed).unwrap();
    assert_eq!(filed(&listed[0]), ["INBOX", "Label_1", "SENT"]);
    assert!(listed[1].mailboxes.is_empty());
    assert_eq!(filed(&listed[2]), ["SENT"]);
}
