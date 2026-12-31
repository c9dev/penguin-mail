use mailrs_domain::mailbox::keyword;
use mailrs_domain::{Address, Attachment, MessageMeta, Protection};
use mailrs_gmail::labels::set_label_ids;

use super::*;
use crate::testing::list_gmail_roles;
use crate::{accounts, bodies, messages, open_in_memory};

fn message(account_id: AccountId, id: &str, date: i64, labels: &[&str]) -> MessageMeta {
    let mut meta = MessageMeta {
        account_id,
        id: id.into(),
        thread_id: format!("t{id}"),
        rfc822_msgid: None,
        from: Some(Address {
            name: Some("Élia Duarte".into()),
            email: "elia@example.com".into(),
        }),
        to: vec![],
        cc: vec![],
        subject: id.into(),
        date,
        snippet: String::new(),
        size: 100,
        has_attachments: true,
        held: Default::default(),
        roles: vec![],
        list_unsubscribe: None,
        one_click: false,
    };
    let labels: Vec<String> = labels.iter().map(ToString::to_string).collect();
    set_label_ids(&mut meta, &labels);
    meta
}

fn file(part: &str, name: &str, mime: &str) -> Attachment {
    Attachment {
        part_id: part.into(),
        filename: name.into(),
        mime_type: mime.into(),
        size: 10,
        attachment_id: Some(part.into()),
        content_id: None,
    }
}

fn body(attachments: Vec<Attachment>) -> MessageBody {
    MessageBody {
        text: Some("see the files".into()),
        attachments,
        ..Default::default()
    }
}

fn store(dated: &[(&str, i64, &[&str])]) -> (Connection, AccountId) {
    let conn = open_in_memory().unwrap();
    let account = accounts::insert_account(&conn, "me@example.com", 0).unwrap();
    list_gmail_roles(&conn, account);
    let changes: Vec<_> = dated
        .iter()
        .map(|(id, date, labels)| messages::Change::Upsert {
            meta: Box::new(message(account, id, *date, labels)),
            generation: 1,
        })
        .collect();
    messages::apply(&conn, account, &changes).unwrap();
    (conn, account)
}

fn names(conn: &Connection, filter: &Filter) -> Vec<String> {
    list(conn, filter, None, 100)
        .unwrap()
        .into_iter()
        .map(|f| f.filename)
        .collect()
}

#[test]
fn a_file_outlives_its_body_and_goes_with_its_message() {
    let (conn, account) = store(&[("m", 1, &["INBOX"])]);
    let files = body(vec![file("2", "a.pdf", "application/pdf")]);
    bodies::put_body(&conn, account, "m", &files, 1).unwrap();
    assert_eq!(bodies::evict_bodies(&conn, 0).unwrap(), 1);
    assert_eq!(names(&conn, &Filter::default()), ["a.pdf"]);
    messages::apply(
        &conn,
        account,
        &[messages::Change::Erase {
            message_id: "m".into(),
        }],
    )
    .unwrap();
    assert!(names(&conn, &Filter::default()).is_empty());
}

/// Outlook sends a draft under the id it had, and what was stored for the
/// draft goes. The page finds the files again.
#[test]
fn a_draft_that_went_out_has_its_files_looked_for_again() {
    let (conn, account) = store(&[]);
    let mut draft = message(account, "m", 1, &[]);
    draft.held.keywords.push(keyword::DRAFT.into());
    let draft = messages::Change::Upsert {
        meta: Box::new(draft),
        generation: 1,
    };
    messages::apply(&conn, account, &[draft]).unwrap();
    let files = body(vec![file("2", "a.pdf", "application/pdf")]);
    bodies::put_body(&conn, account, "m", &files, 1).unwrap();
    assert!(to_look_at(&conn, account, 10).unwrap().is_empty());
    let sent = messages::Change::Upsert {
        meta: Box::new(message(account, "m", 1, &["SENT"])),
        generation: 1,
    };
    messages::apply(&conn, account, &[sent]).unwrap();
    assert_eq!(
        to_look_at(&conn, account, 10).unwrap(),
        [("m".to_string(), 0)]
    );
}

#[test]
fn a_body_read_again_keeps_the_thumbnail_of_an_unchanged_part() {
    let (conn, account) = store(&[("m", 1, &["INBOX"])]);
    let mut files = body(vec![
        file("2", "a.jpg", "image/jpeg"),
        file("3", "b.jpg", "image/jpeg"),
    ]);
    bodies::put_body(&conn, account, "m", &files, 1).unwrap();
    set_thumb(&conn, account, "m", "2", b"small a").unwrap();
    set_thumb(&conn, account, "m", "3", b"small b").unwrap();
    files.attachments[1].size = 99;
    bodies::put_body(&conn, account, "m", &files, 2).unwrap();
    assert_eq!(
        thumb(&conn, account, "m", "2").unwrap().as_deref(),
        Some(&b"small a"[..])
    );
    assert_eq!(thumb(&conn, account, "m", "3").unwrap(), None);
}

#[test]
fn a_thumbnail_too_large_or_of_an_encrypted_message_is_not_kept() {
    let (conn, account) = store(&[("m", 1, &["INBOX"]), ("e", 2, &["INBOX"])]);
    let files = body(vec![file("2", "a.jpg", "image/jpeg")]);
    bodies::put_body(&conn, account, "m", &files, 1).unwrap();
    let mut sealed = files.clone();
    sealed.protection = Some(Protection::Encrypted);
    bodies::put_body(&conn, account, "e", &sealed, 1).unwrap();
    set_thumb(&conn, account, "m", "2", &vec![0; THUMB_LIMIT + 1]).unwrap();
    set_thumb(&conn, account, "e", "2", b"secret").unwrap();
    assert_eq!(thumb(&conn, account, "m", "2").unwrap(), None);
    assert_eq!(thumb(&conn, account, "e", "2").unwrap(), None);
}

#[test]
fn what_the_page_leaves_out_stays_out() {
    let (conn, account) = store(&[
        ("plain", 5, &["INBOX"]),
        ("junk", 4, &["SPAM"]),
        ("trash", 3, &["TRASH"]),
        ("sealed", 2, &["INBOX"]),
    ]);
    let mut drawn = file("2", "logo.png", "image/png");
    drawn.content_id = Some("logo".into());
    let mut unfetchable = file("5", "nothing.bin", "application/octet-stream");
    unfetchable.attachment_id = None;
    let mut letter = body(vec![
        drawn,
        file("3", "kept.pdf", "application/pdf"),
        file("4", "signature.asc", "application/pgp-signature"),
        unfetchable,
    ]);
    letter.html = Some("<img src=\"cid:logo\">".into());
    bodies::put_body(&conn, account, "plain", &letter, 1).unwrap();
    for id in ["junk", "trash"] {
        let files = body(vec![file("2", "gone.pdf", "application/pdf")]);
        bodies::put_body(&conn, account, id, &files, 1).unwrap();
    }
    let mut sealed = body(vec![file("2", "encrypted.asc", "application/octet-stream")]);
    sealed.protection = Some(Protection::SmimeEnveloped);
    bodies::put_body(&conn, account, "sealed", &sealed, 1).unwrap();
    assert_eq!(names(&conn, &Filter::default()), ["kept.pdf"]);
    assert_eq!(count(&conn, &Filter::default()).unwrap(), 1);
}

#[test]
fn paging_neither_repeats_nor_drops_a_file_when_dates_are_shared() {
    let (conn, account) = store(&[("a", 7, &["INBOX"]), ("b", 7, &["INBOX"]), ("c", 1, &[])]);
    for id in ["a", "b", "c"] {
        let files = body(vec![
            file("2", &format!("{id}2.pdf"), "application/pdf"),
            file("3", &format!("{id}3.pdf"), "application/pdf"),
        ]);
        bodies::put_body(&conn, account, id, &files, 1).unwrap();
    }
    let mut seen = Vec::new();
    let mut before: Option<Cursor> = None;
    loop {
        let page = list(&conn, &Filter::default(), before.as_ref(), 3).unwrap();
        let Some(last) = page.last() else { break };
        before = Some(last.into());
        seen.extend(page.into_iter().map(|f| f.filename));
    }
    assert_eq!(
        seen,
        ["a2.pdf", "a3.pdf", "b2.pdf", "b3.pdf", "c2.pdf", "c3.pdf"]
    );
}

#[test]
fn a_search_ignores_case_in_accented_names_and_a_chip_takes_one_kind() {
    let (conn, account) = store(&[("m", 1, &["INBOX"])]);
    let files = body(vec![
        file("2", "Férias.JPG", "application/octet-stream"),
        file("3", "plan.docx", "application/octet-stream"),
    ]);
    bodies::put_body(&conn, account, "m", &files, 1).unwrap();
    let words = |words: &str| Filter {
        kind: None,
        words: words.into(),
    };
    assert_eq!(names(&conn, &words("FÉRIAS")), ["Férias.JPG"]);
    assert_eq!(names(&conn, &words("élia")).len(), 2, "the sender");
    assert!(names(&conn, &words("nobody")).is_empty());
    let kind = |kind| Filter {
        kind: Some(kind),
        words: String::new(),
    };
    assert_eq!(names(&conn, &kind(Kind::Pictures)), ["Férias.JPG"]);
    assert_eq!(names(&conn, &kind(Kind::Documents)), ["plan.docx"]);
}

#[test]
fn the_look_goes_newest_first_and_stops_after_three_failures() {
    let (conn, account) = store(&[
        ("old", 1, &["INBOX"]),
        ("new", 2, &["INBOX"]),
        ("x", 3, &["TRASH"]),
    ]);
    let ids = |conn: &Connection| {
        to_look_at(conn, account, 10)
            .unwrap()
            .into_iter()
            .map(|(id, _)| id)
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(&conn), ["new", "old"]);
    assert_eq!(progress(&conn).unwrap(), (0, 2));
    put(&conn, account, "new", &body(vec![])).unwrap();
    for _ in 0..3 {
        assert_eq!(ids(&conn), ["old"]);
        tried(&conn, account, "old").unwrap();
    }
    assert!(ids(&conn).is_empty());
    assert_eq!(progress(&conn).unwrap(), (2, 2));
}

#[test]
fn a_page_of_files_needs_no_sort() {
    let (conn, _) = store(&[]);
    let (sql, values) = list_sql(&Filter::default(), None, 200);
    let plan: Vec<String> = conn
        .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
        .unwrap()
        .query_map(rusqlite::params_from_iter(values.iter()), |row| row.get(3))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    // The last term alone may sort, the parts of one message.
    assert!(
        !plan
            .iter()
            .any(|line| line == "USE TEMP B-TREE FOR ORDER BY"),
        "{plan:#?}"
    );
}

/// 10,000 files: the first page stays under 50 ms.
#[test]
fn the_first_page_of_ten_thousand_files_is_quick() {
    let ids: Vec<String> = (0..5_000).map(|i| format!("m{i:05}")).collect();
    let dated: Vec<(&str, i64, &[&str])> = ids
        .iter()
        .enumerate()
        .map(|(i, id)| (id.as_str(), i as i64, &["INBOX"][..]))
        .collect();
    let (conn, account) = store(&dated);
    conn.execute_batch("BEGIN").unwrap();
    for id in &ids {
        let files = body(vec![
            file("2", "a.pdf", "application/pdf"),
            file("3", "b.jpg", "image/jpeg"),
        ]);
        put(&conn, account, id, &files).unwrap();
    }
    conn.execute_batch("COMMIT").unwrap();
    let start = std::time::Instant::now();
    let page = list(&conn, &Filter::default(), None, 200).unwrap();
    let first = start.elapsed();
    let start = std::time::Instant::now();
    assert_eq!(count(&conn, &Filter::default()).unwrap(), 10_000);
    println!(
        "first page of 10,000: {first:?}; count: {:?}",
        start.elapsed()
    );
    assert_eq!(page.len(), 200);
    assert!(first.as_millis() < 50, "{first:?}");
}

fn plan(conn: &Connection, sql: &str, values: &[&dyn rusqlite::ToSql]) -> Vec<String> {
    conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
        .unwrap()
        .query_map(values, |row| row.get(3))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

#[test]
fn the_look_reads_from_its_own_index() {
    let (conn, account) = store(&[]);
    let plan = plan(&conn, &to_look_at_sql(), &[&account, &10]);
    assert!(
        plan.iter()
            .any(|line| line.contains("messages_to_look_through")),
        "{plan:#?}"
    );
}

/// A search or a chip reads the files first. The pages are the ones the
/// other join order gives.
#[test]
fn a_narrowed_page_is_the_same_in_either_join_order() {
    let ids: Vec<String> = (0..40).map(|i| format!("m{i:02}")).collect();
    let dated: Vec<(&str, i64, &[&str])> = ids
        .iter()
        .enumerate()
        // Dates shared by three messages at a time.
        .map(|(i, id)| (id.as_str(), (i / 3) as i64, &["INBOX"][..]))
        .collect();
    let (conn, account) = store(&dated);
    for id in &ids {
        let files = body(vec![
            file("2", "report.pdf", "application/pdf"),
            file("3", "photo.jpg", "image/jpeg"),
            file("4", "more report.pdf", "application/pdf"),
        ]);
        put(&conn, account, id, &files).unwrap();
    }
    let chip = Filter {
        kind: Some(Kind::Pdfs),
        ..Default::default()
    };
    let words = Filter {
        words: "report".into(),
        ..Default::default()
    };
    for filter in [chip, words] {
        let pages = |files_first: bool| {
            let mut before: Option<Cursor> = None;
            let mut pages = Vec::new();
            loop {
                let (sql, values) = list_sql_from(files_first, &filter, before.as_ref(), 7);
                let page = read(&conn, &sql, &values).unwrap();
                let Some(last) = page.last() else { break };
                before = Some(Cursor::from(last));
                pages.push(page);
            }
            pages
        };
        let outer = pages(true);
        assert_eq!(outer.iter().map(Vec::len).sum::<usize>(), 80);
        assert_eq!(outer, pages(false));
    }
    let (sql, values) = list_sql(&chip_of(Kind::Pdfs), None, 7);
    let values: Vec<&dyn rusqlite::ToSql> = values.iter().map(|v| v.as_ref()).collect();
    let plan = plan(&conn, &sql, &values);
    assert!(
        plan.first().is_some_and(|line| line.starts_with("SCAN a")),
        "{plan:#?}"
    );
}

fn chip_of(kind: Kind) -> Filter {
    Filter {
        kind: Some(kind),
        ..Default::default()
    }
}
