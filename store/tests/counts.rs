mod common;

use common::{meta, mixed_mail, store};
use mailrs_domain::{Category, FlagColor, MailSet, Role};
use mailrs_gmail::labels::set_of as set;
use mailrs_store::threads::{self, Count, ThreadFilter};
use mailrs_store::{flags, messages};

#[test]
fn mail_counts_match_the_query_per_mailbox() {
    let (conn, a, b) = mixed_mail();
    let counts = threads::mail_counts(&conn).unwrap();
    for account in [a, b] {
        for label in ["INBOX", "SENT", "UNREAD", "STARRED", "CATEGORY_UPDATES"] {
            let filter = ThreadFilter::account(account, set(label));
            assert_eq!(
                counts.account(account, &set(label)),
                Count {
                    threads: threads::count_threads(&conn, &filter).unwrap(),
                    unread: threads::unread_threads(&conn, &filter).unwrap(),
                },
                "{account} {label}"
            );
        }
    }
    for label in ["INBOX", "SENT", "CATEGORY_SOCIAL"] {
        let filter = ThreadFilter::unified(set(label));
        assert_eq!(
            counts.unified(&set(label)),
            Count {
                threads: threads::count_threads(&conn, &filter).unwrap(),
                unread: threads::unread_threads(&conn, &filter).unwrap(),
            },
            "{label}"
        );
    }
    // Seven inbox threads, less the trashed one and the one in Spam.
    assert_eq!(
        counts.unified(&set("INBOX")),
        Count {
            threads: 5,
            unread: 3
        }
    );
    assert_eq!(
        counts.account(a, &set("SENT")),
        Count {
            threads: 1,
            unread: 0
        }
    );
    assert_eq!(
        counts.account(a, &set("Label_nobody_has")),
        Count::default()
    );
}

/// A label keeps a thread while one of its messages carrying the label is
/// outside the Trash and Spam, whatever the rest of the thread carries.
#[test]
fn mail_counts_follow_the_messages_of_a_partly_trashed_thread() {
    let (conn, a, b) = mixed_mail();
    store(
        &conn,
        &[
            meta(a, "a6", "ta6", 610, &["INBOX", "UNREAD", "TRASH"]),
            meta(a, "a6r", "ta6", 620, &["INBOX", "UNREAD"]),
            meta(a, "a7", "ta7", 710, &["Label_x", "TRASH"]),
            meta(a, "a7r", "ta7", 720, &["TRASH", "UNREAD"]),
            meta(a, "a8", "ta8", 810, &["SENT", "TRASH"]),
            meta(a, "a8r", "ta8", 820, &["INBOX", "Label_x"]),
            meta(b, "b9", "tb9", 910, &["Label_y", "SPAM", "UNREAD"]),
            meta(b, "b9r", "tb9", 920, &["Label_y", "TRASH"]),
        ],
    );
    let counts = threads::mail_counts(&conn).unwrap();
    for account in [a, b] {
        for label in [
            "INBOX", "SENT", "UNREAD", "TRASH", "SPAM", "Label_x", "Label_y",
        ] {
            let filter = ThreadFilter::account(account, set(label));
            assert_eq!(
                counts.account(account, &set(label)),
                Count {
                    threads: threads::count_threads(&conn, &filter).unwrap(),
                    unread: threads::unread_threads(&conn, &filter).unwrap(),
                },
                "{account} {label}"
            );
        }
    }
    assert_eq!(
        counts.account(a, &set("INBOX")),
        Count {
            threads: 5,
            unread: 3
        }
    );
    assert_eq!(
        counts.account(a, &set("Label_x")),
        Count {
            threads: 1,
            unread: 0
        }
    );
    assert_eq!(
        counts.account(a, &set("SENT")),
        Count {
            threads: 1,
            unread: 0
        }
    );
    assert_eq!(counts.account(b, &set("Label_y")), Count::default());
    // Its reply in the Trash is not spam, so the thread shows there.
    assert_eq!(
        counts.account(b, &set("TRASH")),
        Count {
            threads: 1,
            unread: 1
        }
    );
}

/// A role mailbox is Gmail's own id today and will be a server's own
/// inbox path once other tasks stop naming mail by Gmail label, so a
/// caller that asks by role and one that still asks by id must agree
/// for as long as both spellings are in use.
#[test]
fn a_role_mailbox_counts_and_holds_the_same_under_its_id_and_its_role() {
    let (conn, a, _) = mixed_mail();
    let by_id = MailSet::Mailbox("INBOX".into());
    let by_role = MailSet::Role(Role::Inbox);
    let counts = threads::mail_counts(&conn).unwrap();
    assert_eq!(counts.account(a, &by_id), counts.account(a, &by_role));
    assert_ne!(counts.account(a, &by_id), Count::default());
    assert_eq!(
        messages::held_by(&conn, a, &by_id).unwrap(),
        messages::held_by(&conn, a, &by_role).unwrap()
    );
}

#[test]
fn flag_mailbox_counts_match_the_query_per_colour() {
    let (conn, _, b) = mixed_mail();
    flags::set_color(&conn, b, "tb2", None, Some(FlagColor::Blue)).unwrap();
    let counts = flags::mailbox_counts(&conn).unwrap();
    for color in FlagColor::ALL {
        let filter = ThreadFilter::everything().with_flag(color);
        assert_eq!(
            counts.get(&color).copied().unwrap_or(0),
            threads::count_threads(&conn, &filter).unwrap(),
            "{color:?}"
        );
    }
    // tb3 is in Spam, so only tb2 counts, and it is blue now.
    assert_eq!(counts.get(&FlagColor::Blue), Some(&1));
    assert_eq!(counts.get(&FlagColor::Red), None);
}

/// Trashing one message of a starred thread leaves the thread in the Flag
/// mailbox while a message outside the Trash remains, and its count agrees.
#[test]
fn a_flag_count_keeps_a_thread_whose_other_message_is_trashed() {
    let (conn, a, _) = mixed_mail();
    store(
        &conn,
        &[
            meta(a, "s1", "ts", 910, &["INBOX", "STARRED"]),
            meta(a, "s2", "ts", 920, &["INBOX", "TRASH"]),
            meta(a, "g1", "tg", 930, &["STARRED", "TRASH"]),
        ],
    );
    let counts = flags::mailbox_counts(&conn).unwrap();
    let filter = ThreadFilter::everything().with_flag(FlagColor::Red);
    assert_eq!(threads::count_threads(&conn, &filter).unwrap(), 2);
    assert_eq!(counts.get(&FlagColor::Red), Some(&2));
}

#[test]
fn category_counts_match_the_query_per_category() {
    let (conn, a, _) = mixed_mail();
    for filter in [
        ThreadFilter::unified(set("INBOX")),
        ThreadFilter::account(a, set("INBOX")),
    ] {
        let threaded = threads::category_unread_threads(&conn, &filter).unwrap();
        let single = threads::category_unread_messages(&conn, &filter).unwrap();
        for category in Category::COUNTED {
            let (any, none) = category.categories();
            let narrowed = filter.clone().with_categories(any, none);
            assert_eq!(
                threaded[&category],
                threads::unread_threads(&conn, &narrowed).unwrap(),
                "{category:?}"
            );
            assert_eq!(
                single[&category],
                threads::unread_messages(&conn, &narrowed).unwrap(),
                "{category:?}"
            );
        }
    }
    let unified =
        threads::category_unread_threads(&conn, &ThreadFilter::unified(set("INBOX"))).unwrap();
    assert_eq!(unified[&Category::All], 3);
    assert_eq!(unified[&Category::Updates], 1);
    assert_eq!(unified[&Category::Social], 2);
    // The one unread thread without a category label is in the Trash.
    assert_eq!(unified[&Category::Primary], 0);
    assert_eq!(
        unified[&Category::Focused],
        3,
        "no mail here carries FOCUS_OTHER"
    );
    assert_eq!(unified[&Category::Other], 0);
}

#[test]
fn other_and_focused_split_an_inbox_by_focus_other() {
    let (conn, a, _) = mixed_mail();
    let plain = meta(a, "f1", "tf1", 1010, &["INBOX", "UNREAD"]);
    let mut other = meta(a, "f2", "tf2", 1020, &["INBOX", "UNREAD"]);
    other
        .held
        .categories
        .push(mailrs_domain::category::OTHER.into());
    store(&conn, &[plain, other]);
    let filter = ThreadFilter::account(a, set("INBOX"));
    let counts = threads::category_unread_threads(&conn, &filter).unwrap();
    assert_eq!(counts[&Category::Other], 1);
    assert_eq!(counts[&Category::Focused], counts[&Category::All] - 1);
}

#[test]
fn sender_counts_match_the_query_per_vip_row() {
    let (conn, a, b) = mixed_mail();
    // b1@example.com also writes in ta3, so ta3 has mail from two senders,
    // and a2@example.com writes in the read thread tb2.
    store(
        &conn,
        &[
            meta(a, "b1", "ta3", 350, &["INBOX"]),
            meta(b, "a2", "tb2", 750, &["INBOX"]),
        ],
    );
    let everyone: Vec<String> = ["a2", "A3", "a5", "b1", "b2", "nobody"]
        .iter()
        .map(|id| format!("{id}@Example.com"))
        .collect();
    let counts = threads::sender_counts(&conn, &everyone).unwrap();
    let mut rows: Vec<Vec<String>> = everyone.iter().map(|e| vec![e.clone()]).collect();
    rows.push(everyone.clone());
    rows.push(vec![everyone[1].clone(), everyone[3].clone()]);
    for senders in rows {
        let filter = ThreadFilter::everything().from_senders(senders.clone());
        assert_eq!(
            counts.unread(&senders),
            threads::unread_threads(&conn, &filter).unwrap(),
            "{senders:?}"
        );
    }
    // ta2, ta3 and tb1 are unread; ta5 is in the Trash and tb2 is read.
    assert_eq!(counts.unread(&everyone), 3);
    // a3 and b1 share ta3, which counts once.
    assert_eq!(counts.unread(&everyone[1..4]), 2);
    assert_eq!(counts.unread(&everyone[5..]), 0);
    assert_eq!(
        threads::sender_counts(&conn, &[])
            .unwrap()
            .unread(&everyone),
        0
    );
}

#[test]
fn folder_badges_count_only_unread_mail_in_the_folder() {
    use mailrs_domain::Folder;
    let (conn, a, b) = mixed_mail();
    store(
        &conn,
        &[
            meta(a, "old1", "archived", 1, &["Label_x", "UNREAD"]),
            meta(a, "old2", "archived", 2, &["Label_x", "UNREAD"]),
            meta(a, "trash1", "trashed", 3, &["TRASH", "UNREAD"]),
            meta(b, "junk1", "junked", 4, &["SPAM", "UNREAD"]),
        ],
    );
    for folder in Folder::ALL {
        let counts = mailrs_store::query::folder_unread(&conn, folder).unwrap();
        for id in [a, b] {
            let query = mailrs_domain::query::Query::And(vec![
                folder.query(),
                mailrs_domain::query::Query::Term(mailrs_domain::query::Term::Unread),
            ]);
            let matched =
                mailrs_store::query::matching(&conn, id, &query, &chrono::Utc::now(), 1000)
                    .unwrap();
            let threads = matched
                .into_iter()
                .map(|m| m.thread_id)
                .collect::<std::collections::HashSet<_>>();
            assert_eq!(
                counts.get(&id).copied().unwrap_or(0),
                threads.len() as i64,
                "{folder:?} {id}"
            );
        }
    }
}

/// Unread inbox ids leave out read mail, other folders, Trash, Spam and
/// other accounts, and page by id.
#[test]
fn unread_ids_in_the_inbox_are_the_unread_inbox_mail_of_one_account() {
    let (conn, a, b) = mixed_mail();
    let ids = |account, after: &str, limit| {
        threads::unread_ids(&conn, account, &MailSet::Role(Role::Inbox), after, limit)
            .unwrap()
            .into_iter()
            .map(|(_, id)| id)
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(a, "", 10), ["a2", "a3"]);
    assert_eq!(ids(b, "", 10), ["b1"]);
    assert_eq!(ids(a, "", 1), ["a2"]);
    assert_eq!(ids(a, "a2", 10), ["a3"]);
}
