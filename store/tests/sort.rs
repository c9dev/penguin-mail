mod common;

use common::{list_gmail_roles, meta, store};
use mailrs_domain::{ListSort, MailSet, Role, SortBy, ThreadSummary};
use mailrs_store::threads::{self, ThreadFilter};
use mailrs_store::{accounts, open_in_memory};

/// Thirteen inbox threads in two accounts, with senders and subjects that
/// differ only by case, repeat across accounts and carry accents, and
/// dates that tie.
fn mail() -> rusqlite::Connection {
    let conn = open_in_memory().unwrap();
    let a = accounts::insert_account(&conn, "a@example.com", 0).unwrap();
    let b = accounts::insert_account(&conn, "b@example.com", 0).unwrap();
    list_gmail_roles(&conn, a);
    list_gmail_roles(&conn, b);
    let people = ["ana", "Bruno", "ANA", "Élia", "carla", "Bruno", "zoe"];
    let subjects = [
        "Hello", "hello", "Zebra", "apple", "Apple", "Éclair", "banana",
    ];
    let mut metas = Vec::new();
    for i in 0..13 {
        let account = if i % 3 == 0 { b } else { a };
        let mut m = meta(
            account,
            &format!("m{i}"),
            &format!("t{i}"),
            100 + (i % 4),
            &["INBOX"],
        );
        m.from.as_mut().unwrap().name = Some(people[i as usize % people.len()].to_string());
        m.subject = subjects[(i as usize * 3) % subjects.len()].to_string();
        metas.push(m);
    }
    store(&conn, &metas);
    conn
}

fn orders() -> Vec<ListSort> {
    [
        SortBy::Date,
        SortBy::Received,
        SortBy::From,
        SortBy::Subject,
    ]
    .into_iter()
    .flat_map(|by| [false, true].map(|reversed| ListSort { by, reversed }))
    .collect()
}

fn key(row: &ThreadSummary) -> (i64, String) {
    (
        row.account_id,
        row.message_id.clone().unwrap_or_else(|| row.id.clone()),
    )
}

/// Pages of four after the previous page's last row, until one comes
/// back short.
fn by_keyset(list: impl Fn(Option<&ThreadSummary>) -> Vec<ThreadSummary>) -> Vec<ThreadSummary> {
    let mut all: Vec<ThreadSummary> = Vec::new();
    loop {
        let page = list(all.last());
        let done = page.len() < 4;
        all.extend(page);
        if done {
            return all;
        }
    }
}

#[test]
fn every_order_pages_across_page_boundaries_without_losing_or_repeating_a_row() {
    let conn = mail();
    for sort in orders() {
        let filter = ThreadFilter::unified(MailSet::Role(Role::Inbox)).with_sort(sort);
        for threads in [true, false] {
            let (whole, paged, offsets) = if threads {
                (
                    threads::list_threads(&conn, &filter, 0, 100).unwrap(),
                    by_keyset(|last| threads::list_threads_after(&conn, &filter, last, 4).unwrap()),
                    (0..4)
                        .flat_map(|p| threads::list_threads(&conn, &filter, p * 4, 4).unwrap())
                        .collect::<Vec<_>>(),
                )
            } else {
                (
                    threads::list_messages(&conn, &filter, 0, 100).unwrap(),
                    by_keyset(|last| {
                        threads::list_messages_after(&conn, &filter, last, 4).unwrap()
                    }),
                    (0..4)
                        .flat_map(|p| threads::list_messages(&conn, &filter, p * 4, 4).unwrap())
                        .collect::<Vec<_>>(),
                )
            };
            let keys = |rows: &[ThreadSummary]| rows.iter().map(key).collect::<Vec<_>>();
            assert_eq!(whole.len(), 13, "{sort:?} threads={threads}");
            assert_eq!(keys(&paged), keys(&whole), "{sort:?} threads={threads}");
            assert_eq!(keys(&offsets), keys(&whole), "{sort:?} threads={threads}");
            // The app places a changed row with the same comparator.
            let mut expected = whole.clone();
            expected.sort_by(|a, b| sort.cmp(a, b));
            assert_eq!(keys(&expected), keys(&whole), "{sort:?} threads={threads}");
        }
    }
}

#[test]
fn the_text_orders_ignore_case() {
    let conn = mail();
    let from = ThreadFilter::unified(MailSet::Role(Role::Inbox)).with_sort(ListSort {
        by: SortBy::From,
        reversed: false,
    });
    let names: Vec<String> = threads::list_threads(&conn, &from, 0, 100)
        .unwrap()
        .into_iter()
        .map(|r| r.from.to_lowercase())
        .collect();
    assert!(names.is_sorted(), "{names:?}");
    // "ana" and "ANA" sit together, ahead of "bruno".
    assert_eq!(&names[..2], ["ana", "ana"].map(String::from));
}

#[test]
fn the_default_order_is_still_newest_first() {
    let conn = mail();
    let rows = threads::list_threads(
        &conn,
        &ThreadFilter::unified(MailSet::Role(Role::Inbox)),
        0,
        100,
    )
    .unwrap();
    assert!(
        rows.windows(2)
            .all(|w| w[0].last_message_at >= w[1].last_message_at)
    );
}
