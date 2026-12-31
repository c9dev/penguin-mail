//! Migration 26 over a store at version 25 holding every kind of label the
//! Gmail mapping names, and the safety copy around every migration.

use std::collections::BTreeMap;
use std::time::{Duration, SystemTime};

use mailrs_domain::{MailRoute, Memberships};
use mailrs_gmail::labels as gmail;
use rusqlite::Connection;

use super::{
    MIGRATIONS, configure, forget_old_copies, from_newer, migrate, open_connection, open_with,
    restore, schema_version,
};
use crate::StoreError;

const TO_MAILBOXES: &str = include_str!("26-mailboxes.sql");

/// `put_body` writes the receipt columns migration 57 adds and columns later
/// migrations add, which a store held back to an older
/// version lacks. This gives it the columns for the write, then takes them
/// away so the migration finds the store as it was.
fn put_body_before_57(conn: &Connection, message_id: &str, body: &mailrs_domain::MessageBody) {
    conn.execute_batch("ALTER TABLE bodies ADD COLUMN receipt_to TEXT; ALTER TABLE bodies ADD COLUMN read_report TEXT; ALTER TABLE messages ADD COLUMN protection TEXT; ALTER TABLE attachments ADD COLUMN drawn INTEGER; ALTER TABLE attachments ADD COLUMN thumb BLOB; ALTER TABLE messages ADD COLUMN files_tries INTEGER;").unwrap();
    crate::bodies::put_body(conn, 1, message_id, body, 1).unwrap();
    conn.execute_batch(
        "ALTER TABLE bodies DROP COLUMN receipt_to; ALTER TABLE bodies DROP COLUMN read_report; ALTER TABLE messages DROP COLUMN protection; ALTER TABLE attachments DROP COLUMN drawn; ALTER TABLE attachments DROP COLUMN thumb; ALTER TABLE messages DROP COLUMN files_tries;",
    )
    .unwrap();
}

/// Two accounts. Messages carry each role label, both keyword labels,
/// UNREAD, two categories, a person's label that is listed, one that is
/// not, and CHAT, which Gmail puts on mail but never lists. `t3` starts
/// in the Trash with its reply in the inbox; `t5` is a draft in Spam.
const FIXTURE: &str = "
INSERT INTO accounts (id, email, history_id, added_at) VALUES
    (1, 'me@example.com', 77, 0), (2, 'you@example.com', NULL, 0);
INSERT INTO labels (account_id, id, name, kind, color) VALUES
    (1, 'INBOX', 'INBOX', 'system', NULL), (1, 'SENT', 'SENT', 'system', NULL),
    (1, 'DRAFT', 'DRAFT', 'system', NULL), (1, 'TRASH', 'TRASH', 'system', NULL),
    (1, 'SPAM', 'SPAM', 'system', NULL), (1, 'IMPORTANT', 'IMPORTANT', 'system', NULL),
    (1, 'STARRED', 'STARRED', 'system', NULL), (1, 'UNREAD', 'UNREAD', 'system', NULL),
    (1, 'CATEGORY_SOCIAL', 'CATEGORY_SOCIAL', 'system', NULL),
    (1, 'Label_1', 'Work', 'user', '#16a766'), (2, 'INBOX', 'INBOX', 'system', NULL);
INSERT INTO messages (account_id, id, thread_id, to_addrs, cc_addrs, subject, date, snippet, size, has_attachments, sync_gen) VALUES
    (1, 'm1', 't1', '[]', '[]', 'One', 100, '', 1, 0, 1),
    (1, 'm2', 't2', '[]', '[]', 'Two', 200, '', 1, 0, 1),
    (1, 'm3', 't3', '[]', '[]', 'Three', 300, '', 1, 0, 1),
    (1, 'm4', 't3', '[]', '[]', 'Re: Three', 310, '', 1, 0, 1),
    (1, 'm5', 't5', '[]', '[]', 'Five', 500, '', 1, 0, 1),
    (2, 'n1', 'u1', '[]', '[]', 'Other', 600, '', 1, 0, 1);
INSERT INTO message_labels (account_id, message_id, label_id) VALUES
    (1, 'm1', 'INBOX'), (1, 'm1', 'UNREAD'), (1, 'm1', 'IMPORTANT'), (1, 'm1', 'CATEGORY_SOCIAL'), (1, 'm1', 'Label_1'),
    (1, 'm2', 'SENT'), (1, 'm2', 'STARRED'), (1, 'm2', 'MUTE'), (1, 'm2', 'CHAT'), (1, 'm2', 'Label_9'),
    (1, 'm3', 'INBOX'), (1, 'm3', 'TRASH'), (1, 'm3', 'UNREAD'),
    (1, 'm4', 'INBOX'),
    (1, 'm5', 'SPAM'), (1, 'm5', 'DRAFT'), (1, 'm5', 'CATEGORY_UPDATES'),
    (2, 'n1', 'INBOX'), (2, 'n1', 'UNREAD');
INSERT INTO threads (account_id, id, last_message_at, subject, snippet, from_display, message_count, unread, starred, has_attachments) VALUES
    (1, 't1', 100, 'One', '', '', 1, 1, 0, 0), (1, 't2', 200, 'Two', '', '', 1, 0, 1, 0),
    (1, 't3', 310, 'Three', '', '', 2, 1, 0, 0), (1, 't5', 500, 'Five', '', '', 1, 0, 0, 0),
    (2, 'u1', 600, 'Other', '', '', 1, 1, 0, 0);
INSERT INTO thread_labels (account_id, thread_id, label_id)
    SELECT DISTINCT m.account_id, m.thread_id, l.label_id FROM messages m
    JOIN message_labels l ON l.account_id = m.account_id AND l.message_id = m.id;
";

fn at_version_25() -> Connection {
    let mut conn = Connection::open_in_memory().unwrap();
    configure(&conn).unwrap();
    migrate(&mut conn, &MIGRATIONS[..25]).unwrap();
    assert_eq!(schema_version(&conn).unwrap(), 25);
    conn.execute_batch(FIXTURE).unwrap();
    conn
}

fn to_26(conn: &mut Connection) {
    let tx = conn.transaction().unwrap();
    tx.execute_batch(TO_MAILBOXES).unwrap();
    tx.pragma_update(None, "user_version", 26).unwrap();
    tx.commit().unwrap();
}

fn strings(conn: &Connection, sql: &str, params: impl rusqlite::Params) -> Vec<String> {
    conn.prepare(sql)
        .unwrap()
        .query_map(params, |row| row.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

const MESSAGES: [(i64, &str); 6] = [
    (1, "m1"),
    (1, "m2"),
    (1, "m3"),
    (1, "m4"),
    (1, "m5"),
    (2, "n1"),
];

#[test]
fn every_label_lands_where_the_gmail_table_says() {
    let mut conn = at_version_25();
    let mut before: BTreeMap<(i64, &str), Vec<String>> = BTreeMap::new();
    for (account, id) in MESSAGES {
        before.insert(
            (account, id),
            strings(
                &conn,
                "SELECT label_id FROM message_labels WHERE account_id = ?1 AND message_id = ?2 ORDER BY label_id",
                (account, id),
            ),
        );
    }
    to_26(&mut conn);
    for (account, id) in MESSAGES {
        let held = Memberships {
            mailboxes: strings(
                &conn,
                "SELECT b.id FROM message_mailboxes l JOIN mailboxes b ON b.key = l.mailbox \
                 WHERE l.account_id = ?1 AND l.message_id = ?2",
                (account, id),
            ),
            keywords: strings(
                &conn,
                "SELECT keyword FROM message_keywords WHERE account_id = ?1 AND message_id = ?2",
                (account, id),
            ),
            categories: strings(
                &conn,
                "SELECT category FROM message_categories WHERE account_id = ?1 AND message_id = ?2",
                (account, id),
            ),
        };
        assert_eq!(gmail::labels(&held), before[&(account, id)], "{id}");
    }
}

#[test]
fn listed_labels_keep_their_kind_and_colour_and_carried_ones_become_unlisted_mailboxes() {
    let mut conn = at_version_25();
    to_26(&mut conn);
    let rows: Vec<String> = strings(
        &conn,
        "SELECT id || ' ' || COALESCE(role, '-') || ' ' || kind || ' ' || COALESCE(color, '-') || ' ' || named \
         FROM mailboxes WHERE account_id = ?1 ORDER BY id",
        [1],
    );
    assert_eq!(
        rows,
        [
            "CATEGORY_SOCIAL - system - 1",
            "CHAT - system - 0",
            "DRAFT drafts system - 1",
            "IMPORTANT important system - 1",
            "INBOX inbox system - 1",
            "Label_1 - label #16a766 1",
            "Label_9 - label - 0",
            "SENT sent system - 1",
            "SPAM junk system - 1",
            "STARRED - system - 1",
            "TRASH trash system - 1",
            "UNREAD - system - 1",
        ]
    );
}

#[test]
fn the_derived_rows_apply_the_trash_and_spam_rule() {
    let mut conn = at_version_25();
    to_26(&mut conn);
    let seen = strings(
        &conn,
        "SELECT id || ' ' || seen FROM messages ORDER BY account_id, id",
        [],
    );
    assert_eq!(seen, ["m1 0", "m2 1", "m3 0", "m4 1", "m5 1", "n1 0"]);
    let threads = strings(
        &conn,
        "SELECT id || ' muted ' || muted || ' listed ' || listed FROM threads ORDER BY account_id, id",
        [],
    );
    assert_eq!(
        threads,
        [
            "t1 muted 0 listed 1",
            "t2 muted 1 listed 1",
            "t3 muted 0 listed 1",
            "t5 muted 0 listed 0",
            "u1 muted 0 listed 1"
        ]
    );
    let by_mailbox = strings(
        &conn,
        "SELECT t.thread_id || ' ' || b.id || ' listed ' || t.listed || ' unread ' || t.unread \
         FROM thread_mailboxes t JOIN mailboxes b ON b.key = t.mailbox \
         WHERE t.account_id = 1 ORDER BY t.thread_id, b.id",
        [],
    );
    assert_eq!(
        by_mailbox,
        [
            "t1 IMPORTANT listed 1 unread 1",
            "t1 INBOX listed 1 unread 1",
            "t1 Label_1 listed 1 unread 1",
            "t2 CHAT listed 1 unread 0",
            "t2 Label_9 listed 1 unread 0",
            "t2 SENT listed 1 unread 0",
            "t3 INBOX listed 1 unread 1",
            "t3 TRASH listed 1 unread 1",
            "t5 DRAFT listed 0 unread 0",
            "t5 SPAM listed 1 unread 0",
        ]
    );
    let by_category = strings(
        &conn,
        "SELECT thread_id || ' ' || category || ' listed ' || listed FROM thread_categories ORDER BY thread_id",
        [],
    );
    assert_eq!(
        by_category,
        [
            "t1 CATEGORY_SOCIAL listed 1",
            "t5 CATEGORY_UPDATES listed 0"
        ]
    );
}

#[test]
fn the_history_id_becomes_sync_state_and_every_message_gets_its_remote_ref() {
    let mut conn = at_version_25();
    to_26(&mut conn);
    let accounts = strings(
        &conn,
        "SELECT id || ' ' || provider || ' ' || COALESCE(sync_state, '-') FROM accounts ORDER BY id",
        [],
    );
    assert_eq!(accounts, ["1 gmail {\"history_id\":77}", "2 gmail -"]);
    let columns = strings(&conn, "SELECT name FROM pragma_table_info('accounts')", []);
    assert!(!columns.contains(&"history_id".to_string()), "{columns:?}");
    let refs = strings(
        &conn,
        "SELECT message_id FROM remote_refs WHERE remote = message_id ORDER BY account_id, message_id",
        [],
    );
    assert_eq!(refs, ["m1", "m2", "m3", "m4", "m5", "n1"]);
}

#[test]
fn the_label_tables_go_and_every_key_holds() {
    let mut conn = at_version_25();
    to_26(&mut conn);
    let gone = strings(
        &conn,
        "SELECT name FROM sqlite_master WHERE name IN ('labels', 'message_labels', 'thread_labels')",
        [],
    );
    assert!(gone.is_empty(), "{gone:?}");
    let broken: i64 = conn
        .query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(broken, 0);
}

#[test]
fn a_migration_takes_a_copy_first_and_a_new_store_takes_none() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mailrs.db");
    drop(open_with(&path, &MIGRATIONS[..25]).unwrap());
    assert!(
        !dir.path().join("mailrs.db.before-25").exists(),
        "a new store has nothing to guard"
    );
    let mut next = MIGRATIONS[..25].to_vec();
    next.push("CREATE TABLE later (x INTEGER);");
    drop(open_with(&path, &next).unwrap());
    let copy = Connection::open(dir.path().join("mailrs.db.before-26")).unwrap();
    assert_eq!(schema_version(&copy).unwrap(), 25);
}

#[test]
fn a_failed_migration_puts_the_copy_back_and_says_where_it_is() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mailrs.db");
    let first = open_with(&path, &MIGRATIONS[..25]).unwrap();
    first
        .execute(
            "INSERT INTO accounts (email, added_at) VALUES ('me@example.com', 0)",
            [],
        )
        .unwrap();
    drop(first);
    let mut failing = MIGRATIONS[..25].to_vec();
    failing.push("CREATE TABLE halfway (x INTEGER); INSERT INTO nowhere VALUES (1);");

    let err = open_with(&path, &failing).unwrap_err();

    let StoreError::Migration { version, kept, .. } = err else {
        panic!("{err:?}");
    };
    assert_eq!(version, 26);
    assert_eq!(kept, dir.path().join("mailrs.db.before-26"));
    assert!(kept.exists());
    let back = open_with(&path, &MIGRATIONS[..25]).unwrap();
    assert_eq!(schema_version(&back).unwrap(), 25);
    let accounts: i64 = back
        .query_row("SELECT COUNT(*) FROM accounts", [], |r| r.get(0))
        .unwrap();
    assert_eq!(accounts, 1);
    let halfway: i64 = back
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE name = 'halfway'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(halfway, 0);
}

/// On a full disk the copy cannot be written. The log can hold the only
/// copy of the last commits, so it has to stay.
#[test]
fn a_copy_that_cannot_be_put_back_leaves_the_log_alone() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mailrs.db");
    let log = dir.path().join("mailrs.db-wal");
    std::fs::write(&path, "store").unwrap();
    std::fs::write(&log, "log").unwrap();

    restore(&path, &dir.path().join("missing")).unwrap_err();

    assert_eq!(std::fs::read_to_string(&log).unwrap(), "log");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "store");
}

/// The app stopped after the log went and before the copy took the store's
/// place. The next start puts the copy back before it takes a new one.
#[test]
fn a_copy_cut_off_while_going_back_goes_back_at_the_next_start() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mailrs.db");
    drop(open_with(&path, &MIGRATIONS[..25]).unwrap());
    let whole = open_with(&dir.path().join("mailrs.db.restored"), &MIGRATIONS[..25]).unwrap();
    whole
        .execute(
            "INSERT INTO accounts (email, added_at) VALUES ('me@example.com', 0)",
            [],
        )
        .unwrap();
    drop(whole);

    let back = open_with(&path, &MIGRATIONS[..25]).unwrap();

    assert_eq!(
        strings(&back, "SELECT email FROM accounts", []),
        ["me@example.com"]
    );
    assert!(!dir.path().join("mailrs.db.restored").exists());
}

#[test]
fn an_empty_store_beside_a_copy_is_not_taken_for_a_new_one() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mailrs.db");
    drop(open_with(&path, &MIGRATIONS[..25]).unwrap());
    let mut next = MIGRATIONS[..25].to_vec();
    next.push("CREATE TABLE later (x INTEGER);");
    drop(open_with(&path, &next).unwrap());
    // A power cut left the store file empty.
    std::fs::write(&path, "").unwrap();

    let err = open_with(&path, &next).unwrap_err();

    assert!(err.to_string().contains("mailrs.db.before-26"), "{err}");
    assert!(dir.path().join("mailrs.db.before-26").exists());
}

#[test]
fn copies_go_once_they_are_a_week_old() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mailrs.db");
    let old = dir.path().join("mailrs.db.before-20");
    let new = dir.path().join("mailrs.db.before-26");
    let other = dir.path().join("notes.before-20");
    for file in [&old, &new, &other] {
        std::fs::write(file, "copy").unwrap();
    }
    let eight_days_ago = SystemTime::now() - Duration::from_secs(8 * 24 * 60 * 60);
    for file in [&old, &other] {
        std::fs::File::options()
            .write(true)
            .open(file)
            .unwrap()
            .set_modified(eight_days_ago)
            .unwrap();
    }

    forget_old_copies(&path, SystemTime::now());

    assert!(!old.exists());
    assert!(new.exists(), "a copy younger than a week stays");
    assert!(other.exists(), "only the store's own copies go");
}

#[test]
fn migration_26_is_the_one_these_tests_run() {
    assert_eq!(MIGRATIONS[25], TO_MAILBOXES);
}

/// Migration 25 gave every account a sign-in client, and an account that
/// was already there came through the setup page with a client of its own.
#[test]
fn an_account_from_before_the_migration_keeps_its_own_client() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mail.db");
    let conn = open_with(&path, &MIGRATIONS[..24]).unwrap();
    // By hand: `insert_account` reads a column a store this old lacks.
    conn.execute(
        "INSERT INTO accounts (email, added_at) VALUES ('me@example.com', 0)",
        [],
    )
    .unwrap();
    let id = conn.last_insert_rowid();
    drop(conn);

    let conn = open_with(&path, MIGRATIONS).unwrap();
    assert_eq!(
        crate::accounts::gmail_sign_in(&conn, id).unwrap(),
        mailrs_domain::GmailSignIn::OwnProject
    );
}

/// Bodies read before LinkedIn's text parts counted as the body are empty,
/// with the two halves filed as attachments. Migration 20 drops them so
/// the next open fetches them again; any other body stays.
#[test]
fn a_body_read_as_two_text_attachments_is_fetched_again() {
    use mailrs_domain::{Attachment, MessageBody};

    use crate::bodies;

    let part = |id: &str, mime: &str, content_id: &str| Attachment {
        part_id: id.into(),
        filename: format!("text-{content_id}.txt"),
        mime_type: mime.into(),
        size: 10,
        attachment_id: None,
        content_id: Some(content_id.into()),
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mail.db");
    let conn = open_with(&path, &MIGRATIONS[..19]).unwrap();
    conn.execute_batch(
        "INSERT INTO accounts (id, email, added_at) VALUES (1, 'me@example.com', 0);
         INSERT INTO messages (account_id, id, thread_id, to_addrs, cc_addrs, subject, date, snippet, size, has_attachments, sync_gen) VALUES
             (1, 'li', 't1', '[]', '[]', 'LinkedIn', 1, '', 1, 0, 1),
             (1, 'ok', 't2', '[]', '[]', 'Fine', 2, '', 1, 0, 1);",
    )
    .unwrap();
    let empty = MessageBody {
        attachments: vec![
            part("0", "text/plain", "text-body"),
            part("1", "text/html", "html-body"),
        ],
        ..MessageBody::default()
    };
    let fine = MessageBody {
        text: Some("fine".into()),
        ..MessageBody::default()
    };
    put_body_before_57(&conn, "li", &empty);
    put_body_before_57(&conn, "ok", &fine);
    drop(conn);

    let conn = open_with(&path, MIGRATIONS).unwrap();
    assert!(bodies::get_body(&conn, 1, "li", 2).unwrap().is_none());
    assert!(bodies::get_body(&conn, 1, "ok", 2).unwrap().is_some());
}

/// Bodies decoded under the charset they claimed rather than the one their
/// bytes showed hold "Ã§" where the sender wrote "ç". Migration 27 drops
/// them so the next open decodes them again; a body with its accents
/// intact stays.
#[test]
fn a_body_decoded_in_the_wrong_charset_is_fetched_again() {
    use mailrs_domain::MessageBody;

    use crate::bodies;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mail.db");
    let conn = open_with(&path, &MIGRATIONS[..26]).unwrap();
    conn.execute_batch(
        "INSERT INTO accounts (id, email, added_at) VALUES (1, 'me@example.com', 0);
         INSERT INTO messages (account_id, id, thread_id, to_addrs, cc_addrs, subject, date, snippet, size, has_attachments, sync_gen) VALUES
             (1, 'html', 't1', '[]', '[]', 'Pedido', 1, '', 1, 0, 1),
             (1, 'text', 't2', '[]', '[]', 'Aviso', 2, '', 1, 0, 1),
             (1, 'ok', 't3', '[]', '[]', 'Direção', 3, '', 1, 0, 1);",
    )
    .unwrap();
    let garbled_html = MessageBody {
        html: Some("<p>agradecemos devoluÃ§Ã£o e aviso</p>".into()),
        ..MessageBody::default()
    };
    let garbled_text = MessageBody {
        text: Some("agradecemos o seu contacto â€“ Tel.".into()),
        ..MessageBody::default()
    };
    let fine = MessageBody {
        text: Some("Direção de Recuperação de Crédito, «café» às três".into()),
        ..MessageBody::default()
    };
    put_body_before_57(&conn, "html", &garbled_html);
    put_body_before_57(&conn, "text", &garbled_text);
    put_body_before_57(&conn, "ok", &fine);
    drop(conn);

    let conn = open_with(&path, MIGRATIONS).unwrap();
    assert!(bodies::get_body(&conn, 1, "html", 2).unwrap().is_none());
    assert!(bodies::get_body(&conn, 1, "text", 2).unwrap().is_none());
    assert!(bodies::get_body(&conn, 1, "ok", 2).unwrap().is_some());
}

/// Google Calendar's invitation part came by attachment id, so bodies read
/// before the sync layer fetched it hold no calendar and the card never
/// showed. Migration 28 drops them so the next open fetches the part; a
/// body whose invitation was read, and one with no calendar file, stay.
#[test]
fn an_invitation_read_without_its_calendar_is_fetched_again() {
    use mailrs_domain::{Attachment, MessageBody};

    let ics = |mime: &str| Attachment {
        part_id: "1".into(),
        filename: "invite.ics".into(),
        mime_type: mime.into(),
        size: 1962,
        attachment_id: Some("att".into()),
        content_id: None,
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mail.db");
    let conn = open_with(&path, &MIGRATIONS[..27]).unwrap();
    conn.execute_batch(
        "INSERT INTO accounts (id, email, added_at) VALUES (1, 'me@example.com', 0);
         INSERT INTO messages (account_id, id, thread_id, to_addrs, cc_addrs, subject, date, snippet, size, has_attachments, sync_gen) VALUES
             (1, 'missed', 't1', '[]', '[]', 'Invitation', 1, '', 1, 1, 1),
             (1, 'read', 't2', '[]', '[]', 'Invitation', 2, '', 1, 1, 1),
             (1, 'plain', 't3', '[]', '[]', 'Hello', 3, '', 1, 0, 1);",
    )
    .unwrap();
    let missed = MessageBody {
        html: Some("<p>Invitation</p>".into()),
        attachments: vec![ics("application/ics")],
        ..MessageBody::default()
    };
    let read = MessageBody {
        calendar: Some("BEGIN:VCALENDAR".into()),
        ..missed.clone()
    };
    let plain = MessageBody {
        text: Some("hello".into()),
        ..MessageBody::default()
    };
    put_body_before_57(&conn, "missed", &missed);
    put_body_before_57(&conn, "read", &read);
    put_body_before_57(&conn, "plain", &plain);
    drop(conn);

    // Up to migration 28 alone: a later one drops every body with a file,
    // the invitation that was read among them.
    let conn = open_with(&path, &MIGRATIONS[..28]).unwrap();
    // Read with plain SQL: `get_body` selects columns migration 57 adds.
    let kept = |id: &str| -> bool {
        conn.query_row(
            "SELECT COUNT(*) FROM bodies WHERE message_id = ?1",
            [id],
            |r| r.get::<_, i64>(0),
        )
        .unwrap()
            > 0
    };
    assert!(!kept("missed"));
    assert!(kept("read"));
    assert!(kept("plain"));
}

/// Migration 30 adds local threading's table and column without touching a
/// message stored before it: nothing threaded that message locally, so it
/// stays untouched rather than joining a thread on the migration's say-so.
#[test]
fn a_message_from_before_local_threading_stays_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mail.db");
    let conn = open_with(&path, &MIGRATIONS[..29]).unwrap();
    conn.execute_batch(
        "INSERT INTO accounts (id, email, added_at) VALUES (1, 'me@example.com', 0);
         INSERT INTO messages (account_id, id, thread_id, to_addrs, cc_addrs, subject, date, snippet, size, has_attachments, sync_gen) \
         VALUES (1, 'a', 't1', '[]', '[]', 'Lunch', 1, '', 1, 0, 1);",
    )
    .unwrap();
    drop(conn);

    let conn = open_with(&path, &MIGRATIONS[..30]).unwrap();
    assert_eq!(schema_version(&conn).unwrap(), 30);
    let base_subject: Option<String> = conn
        .query_row(
            "SELECT base_subject FROM messages WHERE account_id = 1 AND id = 'a'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(base_subject, None);
    let links: i64 = conn
        .query_row("SELECT COUNT(*) FROM message_links", [], |row| row.get(0))
        .unwrap();
    assert_eq!(links, 0);
}

/// Files read before are named by Gmail attachment handles, which
/// neither path answers, so their bodies go and come back named by part
/// path. A body without files stays.
#[test]
fn bodies_with_files_named_by_gmail_handles_are_fetched_again() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mail.db");
    let conn = open_with(&path, &MIGRATIONS[..30]).unwrap();
    conn.execute_batch(
        "INSERT INTO accounts (id, email, added_at) VALUES (1, 'me@example.com', 0);
         INSERT INTO messages (account_id, id, thread_id, to_addrs, cc_addrs, subject, date,
             snippet, size, has_attachments, sync_gen)
             VALUES (1, 'a', 't', '[]', '[]', '', 0, '', 0, 1, 1),
                    (1, 'b', 't', '[]', '[]', '', 0, '', 0, 0, 1);
         INSERT INTO bodies (account_id, message_id, text, size, fetched_at, accessed_at)
             VALUES (1, 'a', 'with a file', 11, 0, 0), (1, 'b', 'plain', 5, 0, 0);
         INSERT INTO attachments (account_id, message_id, part_id, filename, mime_type, size,
             attachment_id) VALUES (1, 'a', '1', 'plan.pdf', 'application/pdf', 3, 'ANGjdJ8');",
    )
    .unwrap();
    drop(conn);
    let conn = open_with(&path, MIGRATIONS).unwrap();
    let bodies: Vec<String> = conn
        .prepare("SELECT message_id FROM bodies ORDER BY message_id")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(bodies, ["b"]);
    let files: i64 = conn
        .query_row("SELECT COUNT(*) FROM attachments", [], |row| row.get(0))
        .unwrap();
    assert_eq!(files, 0);
}

/// A 0.3.0 store is at version 31. Every later migration alters accounts,
/// indexes remote_refs, adds a trigger on messages or rebuilds a table,
/// so a store holding mail must come through all of them with its rows.
/// The calendar tables arrive at version 33 and are empty after the climb.
#[test]
fn a_0_3_0_store_with_mail_keeps_every_row_through_every_migration() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mail.db");
    let conn = open_with(&path, &MIGRATIONS[..31]).unwrap();
    assert_eq!(schema_version(&conn).unwrap(), 31);
    conn.execute_batch(
        "INSERT INTO accounts (id, email, added_at) VALUES (1, 'me@gmail.com', 0), (2, 'you@gmail.com', 0);
         INSERT INTO messages (account_id, id, thread_id, to_addrs, cc_addrs, subject, date,
             snippet, size, has_attachments, sync_gen)
             VALUES (1, 'a', 't1', '[]', '[]', 'One', 100, '', 1, 0, 1),
                    (1, 'b', 't1', '[]', '[]', 'Two', 200, '', 1, 1, 1),
                    (2, 'c', 't2', '[]', '[]', 'Three', 300, '', 1, 0, 1);
         INSERT INTO bodies (account_id, message_id, text, size, fetched_at, accessed_at)
             VALUES (1, 'a', 'first', 5, 0, 0), (2, 'c', 'third', 5, 0, 0);
         INSERT INTO remote_refs (account_id, message_id, remote) VALUES
             (1, 'a', 'a'), (1, 'b', 'b'), (2, 'c', 'c');
         INSERT INTO invitations (account_id, uid, sequence, summary, message_id, seen_at)
             VALUES (1, 'uid-1@example.com', 0, 'Lunch', 'a', 0);",
    )
    .unwrap();
    drop(conn);

    let conn = open_with(&path, MIGRATIONS).unwrap();
    assert_eq!(schema_version(&conn).unwrap(), MIGRATIONS.len() as i64);
    assert_eq!(
        strings(&conn, "SELECT email FROM accounts ORDER BY id", []),
        ["me@gmail.com", "you@gmail.com"]
    );
    assert_eq!(
        strings(&conn, "SELECT id FROM messages ORDER BY id", []),
        ["a", "b", "c"]
    );
    assert_eq!(
        strings(&conn, "SELECT subject FROM messages ORDER BY id", []),
        ["One", "Two", "Three"]
    );
    assert_eq!(
        strings(&conn, "SELECT text FROM bodies ORDER BY message_id", []),
        ["first", "third"]
    );
    assert_eq!(
        strings(
            &conn,
            "SELECT message_id FROM remote_refs ORDER BY message_id",
            []
        ),
        ["a", "b", "c"]
    );
    assert_eq!(
        strings(&conn, "SELECT summary FROM invitations", []),
        ["Lunch"]
    );
    assert_eq!(
        strings(&conn, "SELECT provider FROM accounts ORDER BY id", []),
        ["gmail", "gmail"]
    );
    // One copy is taken before the climb, named for the version it ends
    // on, and it still holds the 0.3.0 mail.
    let copy = Connection::open(
        dir.path()
            .join(format!("mail.db.before-{}", MIGRATIONS.len())),
    )
    .unwrap();
    assert_eq!(schema_version(&copy).unwrap(), 31);
    assert_eq!(
        strings(&copy, "SELECT id FROM messages ORDER BY id", []),
        ["a", "b", "c"]
    );
}

/// Migration 32 adds IMAP's columns and table. A Gmail account from
/// before it stays a Gmail account with no provider name, and the store
/// is copied first, as before every migration of a store with mail.
#[test]
fn a_gmail_account_from_before_imap_stays_as_it_was() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mail.db");
    let conn = open_with(&path, &MIGRATIONS[..31]).unwrap();
    conn.execute_batch("INSERT INTO accounts (id, email, added_at) VALUES (1, 'me@gmail.com', 0);")
        .unwrap();
    drop(conn);

    let conn = open_with(&path, &MIGRATIONS[..32]).unwrap();
    assert_eq!(schema_version(&conn).unwrap(), 32);
    let (provider, name): (String, Option<String>) = conn
        .query_row(
            "SELECT provider, provider_name FROM accounts WHERE id = 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!((provider.as_str(), name), ("gmail", None));
    assert!(dir.path().join("mail.db.before-32").exists());
}

/// A message's location is `remote_refs(account_id, mailbox, uidvalidity,
/// uid)`: an IMAP account looks up a mailbox's stored messages by that
/// tuple on every listing, so it needs an index rather than a table scan.
#[test]
fn migration_32_indexes_remote_refs_by_location() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mail.db");
    let conn = open_with(&path, &MIGRATIONS[..32]).unwrap();
    let indexed_columns = |index: &str| -> Vec<String> {
        conn.prepare(&format!("PRAGMA index_info({index})"))
            .unwrap()
            .query_map([], |row| row.get::<_, String>(2))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    };
    let indexes: Vec<String> = conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'index' AND tbl_name = 'remote_refs'")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert!(
        indexes
            .iter()
            .any(|index| indexed_columns(index) == ["account_id", "mailbox", "uidvalidity", "uid"]),
        "remote_refs has no index on (account_id, mailbox, uidvalidity, uid): {indexes:?}"
    );
}

/// A Gmail message has no mailbox in `remote_refs`, so the location index
/// leaves its rows out: a Gmail account writes nothing to it. A lookup by
/// mailbox still finds the index, since `mailbox = ?` rules out NULL.
#[test]
fn the_location_index_leaves_gmail_rows_out_and_still_serves_a_listing() {
    let dir = tempfile::tempdir().unwrap();
    let conn = open_with(&dir.path().join("mail.db"), &MIGRATIONS[..32]).unwrap();
    let partial: bool = conn
        .query_row(
            "SELECT partial FROM pragma_index_list('remote_refs') \
             WHERE name = 'remote_refs_by_location'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(partial, "the location index covers Gmail rows too");
    let plan: Vec<String> = conn
        .prepare(
            "EXPLAIN QUERY PLAN SELECT message_id FROM remote_refs \
             WHERE account_id = ?1 AND mailbox = ?2 AND uidvalidity = ?3",
        )
        .unwrap()
        .query_map([1, 2, 3], |row| row.get(3))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert!(
        plan.iter()
            .any(|step| step.contains("remote_refs_by_location")),
        "{plan:?}"
    );
}

/// Migration 33 adds the calendar's tables. A store from before it, Gmail
/// account and IMAP account alike, opens with none of the three empty and
/// the IMAP account still deletes cleanly through its foreign keys.
#[test]
fn a_store_from_before_the_calendar_opens_with_no_calendars() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mail.db");
    let conn = open_with(&path, &MIGRATIONS[..32]).unwrap();
    conn.execute_batch(
        "INSERT INTO accounts (id, email, added_at) VALUES (1, 'me@gmail.com', 0);
         INSERT INTO accounts (id, email, added_at, provider_name) \
             VALUES (2, 'me@fastmail.com', 0, 'Fastmail');
         INSERT INTO account_servers (account_id, role, host, port, security, user_name) \
             VALUES (2, 'imap', 'imap.fastmail.com', 993, 'tls', 'me@fastmail.com');",
    )
    .unwrap();
    drop(conn);

    let conn = open_with(&path, MIGRATIONS).unwrap();
    assert_eq!(schema_version(&conn).unwrap(), MIGRATIONS.len() as i64);
    for table in ["calendars", "events", "calendar_changes"] {
        let count: i64 = conn
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(count, 0, "{table}");
    }
    conn.execute("DELETE FROM accounts WHERE id = 2", [])
        .unwrap();
    let servers: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM account_servers WHERE account_id = 2",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(servers, 0);
}

/// Migration 34 adds the two consent columns to every existing account,
/// with nothing known yet: `granted_scopes` waits for that account's next
/// token refresh, and `asked_scopes` for its next sign-in or Grant
/// Access, since only those ask Google for every scope in one visit.
#[test]
fn migration_34_leaves_every_account_s_scopes_unknown() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mail.db");
    let conn = open_with(&path, &MIGRATIONS[..33]).unwrap();
    conn.execute(
        "INSERT INTO accounts (id, email, added_at) VALUES (1, 'me@gmail.com', 0)",
        [],
    )
    .unwrap();
    drop(conn);

    let conn = open_with(&path, MIGRATIONS).unwrap();
    assert_eq!(schema_version(&conn).unwrap(), MIGRATIONS.len() as i64);
    let (granted, asked): (Option<String>, Option<String>) = conn
        .query_row(
            "SELECT granted_scopes, asked_scopes FROM accounts WHERE id = 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(granted, None);
    assert_eq!(asked, None);
}

/// Migration 39 forgets every calendar's sync token. Events Google sent
/// without a zone of their own were stored in UTC, and a change read
/// never brings an unchanged event back, so only a whole read files them
/// in their calendar's zone. The events stay until that read replaces
/// them.
#[test]
fn migration_39_reads_every_calendar_whole_again() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mail.db");
    let conn = open_with(&path, &MIGRATIONS[..38]).unwrap();
    conn.execute_batch(
        "INSERT INTO accounts (id, email, added_at) VALUES (1, 'me@gmail.com', 0);
         INSERT INTO calendars (account_id, id, name, color, access, zone, is_primary, sync_token, synced_at) \
             VALUES (1, 'primary', 'Me', '#fff', 'owner', 'Europe/Lisbon', 1, 't9', 5);
         INSERT INTO events (account_id, calendar, id, uid, etag, starts_at, ends_at, zone, all_day, \
             title, place, description, busy, status, private, rules, pending, seen_at) \
             VALUES (1, 'primary', 'a', 'a@google.com', '\"1\"', 0, 1, 'UTC', 0, 'Dentist', '', '', 1, \
             'confirmed', 0, '', 0, 5);",
    )
    .unwrap();
    drop(conn);

    let conn = open_with(&path, MIGRATIONS).unwrap();
    assert_eq!(schema_version(&conn).unwrap(), MIGRATIONS.len() as i64);
    let token: Option<String> = conn
        .query_row(
            "SELECT sync_token FROM calendars WHERE id = 'primary'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(token, None);
    let events: i64 = conn
        .query_row("SELECT COUNT(*) FROM events", [], |row| row.get(0))
        .unwrap();
    assert_eq!(events, 1);
}

/// Migration 46 gives events their attachments. A row stored before it
/// reads them as unknown, so a write of that row leaves Google's files
/// alone, and every calendar's token goes so the next read fills them in.
#[test]
fn migration_46_leaves_attachments_unknown_until_a_whole_read() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mail.db");
    let conn = open_with(&path, &MIGRATIONS[..45]).unwrap();
    conn.execute_batch(
        "INSERT INTO accounts (id, email, added_at) VALUES (1, 'me@gmail.com', 0);
         INSERT INTO calendars (account_id, id, name, color, access, zone, is_primary, sync_token, synced_at) \
             VALUES (1, 'primary', 'Me', '#fff', 'owner', 'Europe/Lisbon', 1, 't9', 5);
         INSERT INTO events (account_id, calendar, id, uid, etag, starts_at, ends_at, zone, all_day, \
             title, place, description, busy, status, private, rules, pending, seen_at) \
             VALUES (1, 'primary', 'a', 'a@google.com', '\"1\"', 0, 1, 'UTC', 0, 'Review', '', '', 1, \
             'confirmed', 0, '', 0, 5);",
    )
    .unwrap();
    drop(conn);

    let conn = open_with(&path, &MIGRATIONS[..46]).unwrap();
    assert_eq!(schema_version(&conn).unwrap(), 46);
    let token: Option<String> = conn
        .query_row(
            "SELECT sync_token FROM calendars WHERE id = 'primary'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(token, None);
    let event = crate::calendar::event(&conn, 1, "primary", "a")
        .unwrap()
        .unwrap();
    assert_eq!(event.attachments, None);
}

/// Migration 47 gives each server mailbox a place among its siblings in
/// the sidebar. A mailbox stored before it has none, so the sidebar lists
/// it by name as before.
#[test]
fn migration_47_leaves_every_mailbox_unplaced() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mail.db");
    let conn = open_with(&path, &MIGRATIONS[..46]).unwrap();
    conn.execute_batch(
        "INSERT INTO accounts (id, email, added_at) VALUES (1, 'me@gmail.com', 0);
         INSERT INTO mailboxes (account_id, id, name, kind) VALUES (1, 'Label_1', 'Work', 'label');",
    )
    .unwrap();
    drop(conn);

    let conn = open_with(&path, &MIGRATIONS[..47]).unwrap();
    assert_eq!(schema_version(&conn).unwrap(), 47);
    assert!(crate::labels::positions(&conn, 1).unwrap().is_empty());
}

/// Migration 48 adds the found servers, the local rules with their
/// watermark and ran-set, and the queue of rule changes. An IMAP account
/// from before it has none of them, and deleting the account takes every
/// row with it through the foreign keys.
#[test]
fn migration_48_adds_the_services_and_rules_tables() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mail.db");
    let conn = open_with(&path, &MIGRATIONS[..47]).unwrap();
    conn.execute(
        "INSERT INTO accounts (id, email, added_at, provider, provider_name) \
         VALUES (2, 'me@fastmail.com', 0, 'imap', 'Fastmail')",
        [],
    )
    .unwrap();
    drop(conn);

    let conn = open_with(&path, &MIGRATIONS[..48]).unwrap();
    assert_eq!(schema_version(&conn).unwrap(), 48);
    let ran: Option<i64> = conn
        .query_row(
            "SELECT rules_ran_until FROM accounts WHERE id = 2",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(ran, None, "an old account has run no local rules yet");
    conn.execute_batch(
        "INSERT INTO account_services (account_id, service, url) VALUES (2, 'caldav', 'https://caldav.fastmail.com/');
         INSERT INTO local_rules (account_id, id, position, filter) VALUES (2, 'local-1', 0, '{}');
         INSERT INTO local_rules_ran (account_id, message_id, date) VALUES (2, 'INBOX/1/1', 0);
         INSERT INTO rule_changes (account_id, kind, filter_id) VALUES (2, 'delete', 'r1');",
    )
    .unwrap();
    conn.execute("DELETE FROM accounts WHERE id = 2", [])
        .unwrap();
    for table in [
        "account_services",
        "local_rules",
        "local_rules_ran",
        "rule_changes",
    ] {
        let left: i64 = conn
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(left, 0, "{table}");
    }
}

/// Migration 49 adds what a POP3 account keeps: the UIDLs downloaded, the
/// ones that failed, the raw copies, the removal setting, and a 'pop3'
/// server row. An account from before it leaves mail on the server, and
/// its servers come through the rebuilt table unchanged.
#[test]
fn migration_49_adds_the_pop3_tables_and_columns() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mail.db");
    let conn = open_with(&path, &MIGRATIONS[..48]).unwrap();
    conn.execute_batch(
        "INSERT INTO accounts (id, email, added_at, provider, provider_name) VALUES (2, 'me@fastmail.com', 0, 'imap', 'Fastmail');
         INSERT INTO account_servers (account_id, role, host, port, security, user_name)
             VALUES (2, 'imap', 'imap.fastmail.com', 993, 'tls', 'me@fastmail.com');",
    )
    .unwrap();
    drop(conn);

    let conn = open_with(&path, &MIGRATIONS[..49]).unwrap();
    assert_eq!(schema_version(&conn).unwrap(), 49);
    let (mode, days): (String, Option<i64>) = conn
        .query_row(
            "SELECT pop3_remove, pop3_remove_days FROM accounts WHERE id = 2",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!((mode.as_str(), days), ("never", None));
    let kept: String = conn
        .query_row(
            "SELECT host FROM account_servers WHERE account_id = 2 AND role = 'imap'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(kept, "imap.fastmail.com");
    conn.execute_batch(
        "INSERT INTO account_servers (account_id, role, host, port, security, user_name)
             VALUES (2, 'pop3', 'pop.fastmail.com', 995, 'tls', 'me@fastmail.com');
         INSERT INTO pop3_seen (account_id, uidl, downloaded_at) VALUES (2, 'u1', 0);
         INSERT INTO pop3_failures (account_id, uidl, failures, last_error) VALUES (2, 'u2', 1, 'gone');
         INSERT INTO local_messages (account_id, message_id, raw) VALUES (2, 'pop3/u1', X'00');",
    )
    .unwrap();
    assert!(
        conn.execute(
            "UPDATE accounts SET pop3_remove = 'sometimes' WHERE id = 2",
            []
        )
        .is_err()
    );
    conn.execute("DELETE FROM accounts WHERE id = 2", [])
        .unwrap();
    for table in [
        "pop3_seen",
        "pop3_failures",
        "local_messages",
        "account_servers",
    ] {
        let left: i64 = conn
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(left, 0, "{table}");
    }
}

/// Migration 50 records whether a POP3 account's first check finished. An
/// account that already holds downloaded mail counts as finished, so it
/// does not start announcing the mail it already has; one with nothing
/// downloaded has not finished.
#[test]
fn migration_50_counts_an_account_with_downloaded_mail_as_finished() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mail.db");
    let conn = open_with(&path, &MIGRATIONS[..49]).unwrap();
    conn.execute_batch(
        "INSERT INTO accounts (id, email, added_at, provider, provider_name) VALUES
             (2, 'old@example.org', 0, 'imap', 'Example'),
             (3, 'new@example.org', 0, 'imap', 'Example');
         INSERT INTO pop3_seen (account_id, uidl, downloaded_at) VALUES (2, 'u1', 0);",
    )
    .unwrap();
    drop(conn);

    let conn = open_with(&path, &MIGRATIONS[..50]).unwrap();
    assert_eq!(schema_version(&conn).unwrap(), 50);
    let finished = |id: i64| -> i64 {
        conn.query_row(
            "SELECT pop3_first_check_done FROM accounts WHERE id = ?1",
            [id],
            |row| row.get(0),
        )
        .unwrap()
    };
    assert_eq!(finished(2), 1, "it has downloaded mail already");
    assert_eq!(finished(3), 0, "it has downloaded nothing");
}

/// Migration 51 gives each downloaded UIDL the store id of the message it
/// brought, so a removal asked for by message finds its row without
/// reading the UIDL out of the id. Rows from before held `pop3/<uidl>`.
#[test]
fn migration_51_names_the_message_each_downloaded_uidl_brought() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mail.db");
    let conn = open_with(&path, &MIGRATIONS[..50]).unwrap();
    conn.execute_batch(
        "INSERT INTO accounts (id, email, added_at, provider, provider_name) VALUES
             (2, 'me@example.org', 0, 'pop3', 'Example');
         INSERT INTO pop3_seen (account_id, uidl, downloaded_at) VALUES (2, 'u1', 0), (2, 'a/b', 0);",
    )
    .unwrap();
    drop(conn);

    let conn = open_with(&path, &MIGRATIONS[..51]).unwrap();
    assert_eq!(schema_version(&conn).unwrap(), 51);
    let named: Vec<(String, String)> = conn
        .prepare("SELECT uidl, message_id FROM pop3_seen ORDER BY uidl")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    assert_eq!(
        named,
        [
            ("a/b".to_string(), "pop3/a/b".to_string()),
            ("u1".to_string(), "pop3/u1".to_string())
        ]
    );
}

/// Migration 53 keeps why a calendar or contacts server was not found,
/// one row per account and service, gone with the account.
#[test]
fn migration_53_keeps_why_a_server_was_not_found() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mail.db");
    let conn = open_with(&path, &MIGRATIONS[..52]).unwrap();
    conn.execute_batch(
        "INSERT INTO accounts (id, email, added_at, provider, provider_name) VALUES
             (2, 'me@fastmail.com', 0, 'imap', 'Fastmail');",
    )
    .unwrap();
    drop(conn);

    let conn = open_with(&path, &MIGRATIONS[..53]).unwrap();
    assert_eq!(schema_version(&conn).unwrap(), 53);
    conn.execute(
        "INSERT INTO service_misses (account_id, service, reason) VALUES (2, 'caldav', 'refused')",
        [],
    )
    .unwrap();
    assert!(
        conn.execute("INSERT INTO service_misses (account_id, service, reason) VALUES (2, 'carddav', 'tired')", [])
            .is_err(),
        "a reason is one of the codes"
    );
    conn.execute("DELETE FROM accounts WHERE id = 2", [])
        .unwrap();
    let left: i64 = conn
        .query_row("SELECT count(*) FROM service_misses", [], |row| row.get(0))
        .unwrap();
    assert_eq!(left, 0, "the rows go with the account");
}

/// Migration 54 keeps what the person answered when offered to save a
/// sent message's new recipients, one row per account and address, gone
/// with the account.
#[test]
fn migration_54_keeps_the_answers_to_saving_new_recipients() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mail.db");
    let conn = open_with(&path, &MIGRATIONS[..53]).unwrap();
    conn.execute_batch(
        "INSERT INTO accounts (id, email, added_at) VALUES (2, 'me@example.org', 0);",
    )
    .unwrap();
    drop(conn);

    let conn = open_with(&path, &MIGRATIONS[..54]).unwrap();
    assert_eq!(schema_version(&conn).unwrap(), 54);
    let offer = |email: &str, answer: &str| {
        conn.execute(
            "INSERT INTO contact_offers (account_id, email, answer, answered_at) VALUES (2, ?1, ?2, 1)",
            [email, answer],
        )
    };
    offer("ana@example.pt", "declined").unwrap();
    offer("rui@example.pt", "saved").unwrap();
    assert!(
        offer("eva@example.pt", "maybe").is_err(),
        "an answer is one of the codes"
    );
    conn.execute("DELETE FROM accounts WHERE id = 2", [])
        .unwrap();
    let left: i64 = conn
        .query_row("SELECT count(*) FROM contact_offers", [], |row| row.get(0))
        .unwrap();
    assert_eq!(left, 0, "the rows go with the account");
}

/// Migration 52 keeps why each message failed as a code, translated when
/// shown. An over-size failure stored before it held the words in English
/// or European Portuguese, which become the code.
#[test]
fn migration_52_turns_stored_over_size_words_into_a_reason() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mail.db");
    let conn = open_with(&path, &MIGRATIONS[..51]).unwrap();
    conn.execute_batch(
        "INSERT INTO accounts (id, email, added_at, provider, provider_name) VALUES
             (2, 'me@example.org', 0, 'pop3', 'Example');
         INSERT INTO pop3_failures (account_id, uidl, failures, last_error) VALUES
             (2, 'big', 3, 'The message is larger than Penguin Mail downloads.'),
             (2, 'grande', 3, 'A mensagem é maior do que o Penguin Mail transfere.'),
             (2, 'locked', 3, 'mailbox locked');",
    )
    .unwrap();
    drop(conn);

    let conn = open_with(&path, &MIGRATIONS[..52]).unwrap();
    assert_eq!(schema_version(&conn).unwrap(), 52);
    let rows: Vec<(String, String, String)> = conn
        .prepare("SELECT uidl, reason, last_error FROM pop3_failures ORDER BY uidl")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap();
    let row = |uidl: &str, reason: &str, words: &str| {
        (uidl.to_string(), reason.to_string(), words.to_string())
    };
    assert_eq!(
        rows,
        [
            row("big", "too_large", ""),
            row("grande", "too_large", ""),
            row("locked", "refused", "mailbox locked")
        ]
    );
    assert!(
        conn.execute("UPDATE pop3_failures SET reason = 'tired'", [])
            .is_err(),
        "a reason is one of the codes"
    );
}

/// Migration 56 keeps a JMAP account's session URL, how it signs in, its
/// Basic user name, whether its mail takes labels and what its session
/// offered. The row goes with the account.
#[test]
fn migration_56_adds_jmap_accounts() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mail.db");
    let conn = open_with(&path, MIGRATIONS).unwrap();
    assert_eq!(schema_version(&conn).unwrap(), MIGRATIONS.len() as i64);
    conn.execute_batch(
        "INSERT INTO accounts (id, email, added_at, provider, provider_name) VALUES (3, 'me@fastmail.com', 0, 'jmap', 'Fastmail');
         INSERT INTO jmap_accounts (account_id, session_url, auth, user_name, labels, capabilities)
             VALUES (3, 'https://api.fastmail.com/jmap/session', 'bearer', NULL, 1, '[\"urn:ietf:params:jmap:mail\"]');",
    )
    .unwrap();
    assert!(
        conn.execute(
            "UPDATE jmap_accounts SET auth = 'digest' WHERE account_id = 3",
            []
        )
        .is_err()
    );
    conn.execute("DELETE FROM accounts WHERE id = 3", [])
        .unwrap();
    let left: i64 = conn
        .query_row("SELECT COUNT(*) FROM jmap_accounts", [], |r| r.get(0))
        .unwrap();
    assert_eq!(left, 0);
}

/// Migration 58 lets a JMAP account sign in with OAuth and keeps its
/// client id and token endpoint; rows from before keep what they held.
#[test]
fn migration_58_takes_oauth_jmap_accounts() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mail.db");
    let conn = open_with(&path, &MIGRATIONS[..57]).unwrap();
    conn.execute_batch(
        "INSERT INTO accounts (id, email, added_at, provider) VALUES (4, 'me@stalwart.test', 0, 'jmap');
         INSERT INTO jmap_accounts (account_id, session_url, auth, labels, capabilities) VALUES (4, 'https://s/jmap/session', 'basic', 1, '[]');",
    )
    .unwrap();
    drop(conn);
    let conn = open_with(&path, MIGRATIONS).unwrap();
    assert_eq!(schema_version(&conn).unwrap(), MIGRATIONS.len() as i64);
    let auth: String = conn
        .query_row(
            "SELECT auth FROM jmap_accounts WHERE account_id = 4",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(auth, "basic");
    conn.execute(
        "UPDATE jmap_accounts SET auth = 'oauth', oauth_client_id = 'c1', oauth_token_url = 'https://s/token' WHERE account_id = 4",
        [],
    )
    .unwrap();
}

/// Migration 59 indexes every message's Message-ID, so finding the Sent copy
/// a read receipt names no longer walks the whole Sent mailbox.
#[test]
fn migration_59_finds_a_message_by_its_message_id_through_an_index() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mail.db");
    let conn = open_with(&path, MIGRATIONS).unwrap();
    assert_eq!(schema_version(&conn).unwrap(), MIGRATIONS.len() as i64);
    let plan: Vec<String> = conn
        .prepare("EXPLAIN QUERY PLAN SELECT id FROM messages WHERE account_id = 1 AND rfc822_msgid IN ('a@x', '<a@x>')")
        .unwrap()
        .query_map([], |row| row.get::<_, String>(3))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert!(
        plan.iter().any(|step| step.contains("messages_by_msgid")),
        "{plan:?}"
    );
}

/// Migration 60 indexes events by account and lower-case UID, so an
/// invitation finds its event without walking the account's calendars.
#[test]
fn migration_60_finds_an_event_by_its_uid_through_an_index() {
    let dir = tempfile::tempdir().unwrap();
    let conn = open_with(&dir.path().join("mail.db"), MIGRATIONS).unwrap();
    for sql in [
        "SELECT id FROM events WHERE account_id = 1 AND lower(uid) = lower('A@x')",
        "SELECT e.id FROM events e JOIN calendars c ON c.account_id = e.account_id AND c.id = e.calendar \
         WHERE e.account_id = 1 AND c.shown = 1 AND lower(e.uid) = lower('A@x')",
    ] {
        let plan: Vec<String> = conn
            .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
            .unwrap()
            .query_map([], |row| row.get::<_, String>(3))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert!(
            plan.iter().any(|step| step.contains("events_by_uid")),
            "{plan:?}"
        );
    }
}

/// Migration 61 keeps the correspondents tally in the store. It starts
/// empty and stale, so the first catch-up counts every message, and a
/// change to a row it counted makes it stale again.
#[test]
fn migration_61_keeps_the_correspondents_tally_in_the_store() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mail.db");
    let conn = open_with(&path, &MIGRATIONS[..60]).unwrap();
    conn.execute_batch(
        "INSERT INTO accounts (id, email, added_at, provider) VALUES (1, 'me@example.com', 0, 'gmail');
         INSERT INTO messages (account_id, id, thread_id, from_addr, to_addrs, cc_addrs, subject, date, snippet, size, has_attachments, sync_gen)
             VALUES (1, 'm1', 't1', 'theo@example.org', '[]', '[]', 'Hi', 1, '', 1, 0, 1);",
    )
    .unwrap();
    drop(conn);
    let conn = open_with(&path, MIGRATIONS).unwrap();
    let marks = |conn: &Connection| -> (bool, i64) {
        conn.query_row("SELECT stale, counted_row FROM contact_marks", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap()
    };
    assert_eq!(marks(&conn), (true, 0));
    crate::contacts::catch_up(&conn).unwrap();
    assert_eq!(marks(&conn), (false, 1));
    let kept: i64 = conn
        .query_row("SELECT COUNT(*) FROM correspondents", [], |r| r.get(0))
        .unwrap();
    assert_eq!(kept, 1);
    conn.execute(
        "UPDATE messages SET from_addr = 'bo@example.org' WHERE id = 'm1'",
        [],
    )
    .unwrap();
    assert_eq!(marks(&conn), (true, 0));
}

/// Migration 64 narrows the trigger on a filing that moves: only a move
/// into or out of a Sent folder changes what the tally counts.
#[test]
fn migration_64_marks_the_tally_stale_only_for_a_move_into_or_out_of_sent() {
    let dir = tempfile::tempdir().unwrap();
    let conn = open_with(&dir.path().join("mail.db"), MIGRATIONS).unwrap();
    conn.execute_batch(
        "INSERT INTO accounts (id, email, added_at, provider) VALUES (1, 'me@example.com', 0, 'gmail');
         INSERT INTO mailboxes (account_id, id, name, kind, role) VALUES
             (1, 'INBOX', 'Inbox', 'system', 'inbox'),
             (1, 'ARCHIVE', 'Archive', 'system', 'archive'),
             (1, 'SENT', 'Sent', 'system', 'sent');
         INSERT INTO messages (account_id, id, thread_id, from_addr, to_addrs, cc_addrs, subject, date, snippet, size, has_attachments, sync_gen)
             VALUES (1, 'm1', 't1', 'theo@example.org', '[]', '[]', 'Hi', 1, '', 1, 0, 1);
         INSERT INTO message_mailboxes (account_id, message_id, mailbox)
             SELECT 1, 'm1', key FROM mailboxes WHERE id = 'INBOX';",
    )
    .unwrap();
    let marks = |conn: &Connection| -> (bool, i64) {
        conn.query_row("SELECT stale, counted_row FROM contact_marks", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap()
    };
    let move_to = |id: &str| {
        conn.execute(
            "UPDATE message_mailboxes SET mailbox = (SELECT key FROM mailboxes WHERE id = ?1) WHERE message_id = 'm1'",
            [id],
        )
        .unwrap();
    };
    crate::contacts::catch_up(&conn).unwrap();
    assert_eq!(marks(&conn), (false, 1));
    move_to("ARCHIVE");
    assert_eq!(
        marks(&conn),
        (false, 1),
        "a move between two folders that are not Sent"
    );
    move_to("SENT");
    assert_eq!(marks(&conn), (true, 0), "a move into Sent");
}

/// The safety copy is a VACUUM, which may renumber the rowids the tally
/// counts by, so a store put back from it starts a recount.
#[test]
fn a_store_put_back_after_a_failed_migration_recounts_its_correspondents() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mailrs.db");
    let conn = open_with(&path, MIGRATIONS).unwrap();
    conn.execute_batch(
        "INSERT INTO accounts (id, email, added_at, provider) VALUES (1, 'me@example.com', 0, 'gmail');
         INSERT INTO messages (account_id, id, thread_id, from_addr, to_addrs, cc_addrs, subject, date, snippet, size, has_attachments, sync_gen)
             VALUES (1, 'm1', 't1', 'theo@example.org', '[]', '[]', 'Hi', 1, '', 1, 0, 1);",
    )
    .unwrap();
    crate::contacts::catch_up(&conn).unwrap();
    drop(conn);
    let mut failing = MIGRATIONS.to_vec();
    failing.push("CREATE TABLE halfway (x INTEGER); INSERT INTO nowhere VALUES (1);");

    open_with(&path, &failing).unwrap_err();

    let back = open_with(&path, MIGRATIONS).unwrap();
    let marks: (bool, i64) = back
        .query_row("SELECT stale, counted_row FROM contact_marks", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap();
    assert_eq!(marks, (true, 0));
}

#[test]
fn an_old_store_reads_every_gmail_account_as_on_the_api() {
    let mut conn = Connection::open_in_memory().unwrap();
    configure(&conn).unwrap();
    migrate(&mut conn, &MIGRATIONS[..64]).unwrap();
    conn.execute(
        "INSERT INTO accounts (email, added_at) VALUES ('dana@gmail.com', 1)",
        [],
    )
    .unwrap();
    migrate(&mut conn, MIGRATIONS).unwrap();
    let id: i64 = conn
        .query_row("SELECT id FROM accounts", [], |r| r.get(0))
        .unwrap();
    assert_eq!(
        crate::accounts::gmail_sign_in(&conn, id).unwrap().route(),
        MailRoute::GmailApi
    );
}

#[test]
fn an_old_store_reads_every_account_as_holding_no_online_accounts_id() {
    let mut conn = Connection::open_in_memory().unwrap();
    configure(&conn).unwrap();
    migrate(&mut conn, &MIGRATIONS[..65]).unwrap();
    conn.execute(
        "INSERT INTO accounts (email, added_at) VALUES ('dana@gmail.com', 1)",
        [],
    )
    .unwrap();
    migrate(&mut conn, MIGRATIONS).unwrap();
    let id: i64 = conn
        .query_row("SELECT id FROM accounts", [], |r| r.get(0))
        .unwrap();
    let sign_in = crate::accounts::gmail_sign_in(&conn, id).unwrap();
    assert_eq!(sign_in.goa_id(), None);
}

/// The eleventh to last migration copies the wrapper of each cached body onto
/// its message, so the list can mark mail whose body is no longer cached.
#[test]
fn the_wrapper_of_a_cached_body_moves_onto_its_message() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mail.db");
    let conn = open_with(&path, &MIGRATIONS[..MIGRATIONS.len() - 18]).unwrap();
    conn.execute_batch(
        "INSERT INTO accounts (id, email, added_at, provider) VALUES (1, 'me@example.com', 0, 'gmail');
         INSERT INTO messages (account_id, id, thread_id, from_addr, to_addrs, cc_addrs, subject, date, snippet, size, has_attachments, sync_gen)
             VALUES (1, 'm1', 't1', 'a@example.org', '[]', '[]', 'Hi', 1, '', 1, 0, 1),
                    (1, 'm2', 't2', 'a@example.org', '[]', '[]', 'Hi', 2, '', 1, 0, 1);
         INSERT INTO bodies (account_id, message_id, size, fetched_at, accessed_at, protection)
             VALUES (1, 'm1', 1, 1, 1, 'smime-signed'), (1, 'm2', 1, 1, 1, NULL);",
    )
    .unwrap();
    drop(conn);
    let conn = open_with(&path, MIGRATIONS).unwrap();
    let kept: Vec<Option<String>> = conn
        .prepare("SELECT protection FROM messages ORDER BY id")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(kept, [Some("smime-signed".to_string()), None]);
    // Only a body read judges the headers, against the account's server.
    let security: i64 = conn
        .query_row("SELECT COUNT(security) FROM messages", [], |r| r.get(0))
        .unwrap();
    assert_eq!(security, 0);
}

/// The ninth to last migration marks the events a booking already filed as filed
/// from no version, so a changed booking offers Update Calendar.
#[test]
fn events_filed_before_the_sync_mark_count_as_filed_from_version_zero() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mail.db");
    let conn = open_with(&path, &MIGRATIONS[..MIGRATIONS.len() - 16]).unwrap();
    conn.execute_batch(
        "INSERT INTO accounts (id, email, added_at, provider) VALUES (1, 'me@example.com', 0, 'gmail');
         INSERT INTO bookings (id, account_id, kind, sender, reference, state, source, verified, body, brief, version_at)
             VALUES (1, 1, 'stay', 'a.example', 'R', 'confirmed', 'markup', 1, '{}', '{}', 5);
         INSERT INTO booking_events (booking_id, part, account_id, calendar, uid)
             VALUES (1, '', 1, 'primary', 'booking-ab@penguin-mail');",
    )
    .unwrap();
    drop(conn);
    let conn = open_with(&path, MIGRATIONS).unwrap();
    let synced: i64 = conn
        .query_row("SELECT synced_at FROM booking_events", [], |r| r.get(0))
        .unwrap();
    assert_eq!(synced, 0);
}

/// A thread's `sent_at` starts as the date of its newest message in a Sent
/// mailbox, and 0 for a thread with none.
#[test]
fn threads_get_the_date_of_their_newest_sent_message() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mail.db");
    let conn = open_with(&path, &MIGRATIONS[..MIGRATIONS.len() - 12]).unwrap();
    conn.execute_batch(
        "INSERT INTO accounts (id, email, added_at, provider) VALUES (1, 'me@example.com', 0, 'gmail');
         INSERT INTO mailboxes (key, account_id, id, name, kind, role) VALUES
             (1, 1, 'SENT', 'Sent', 'folder', 'sent'), (2, 1, 'INBOX', 'Inbox', 'folder', 'inbox');
         INSERT INTO messages (account_id, id, thread_id, from_addr, to_addrs, cc_addrs, subject, date, snippet, size, has_attachments, sync_gen)
             VALUES (1, 'm1', 't1', 'a@example.org', '[]', '[]', 'Hi', 10, '', 1, 0, 1),
                    (1, 'm2', 't1', 'a@example.org', '[]', '[]', 'Hi', 90, '', 1, 0, 1),
                    (1, 'm3', 't2', 'a@example.org', '[]', '[]', 'Hi', 50, '', 1, 0, 1);
         INSERT INTO message_mailboxes (account_id, message_id, mailbox) VALUES
             (1, 'm1', 1), (1, 'm2', 2), (1, 'm3', 2);
         INSERT INTO threads (account_id, id, last_message_at, subject, snippet, from_display, message_count, unread, starred, has_attachments) VALUES
             (1, 't1', 90, 'Hi', '', '', 2, 0, 0, 0), (1, 't2', 50, 'Hi', '', '', 1, 0, 0, 0);",
    )
    .unwrap();
    drop(conn);
    let conn = open_with(&path, MIGRATIONS).unwrap();
    let sent: Vec<i64> = conn
        .prepare("SELECT sent_at FROM threads ORDER BY id")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(sent, [10, 0]);
}

/// Threads a 1.1.1 run synced into a store that has `sent_at` carry 0, and
/// opening the store gives the ones with Sent mail their date again.
#[test]
fn opening_repairs_the_sent_date_of_threads_a_downgrade_left_at_zero() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mail.db");
    let conn = open_connection(&path).unwrap();
    conn.execute_batch(
        "INSERT INTO accounts (id, email, added_at, provider) VALUES (1, 'me@example.com', 0, 'gmail');
         INSERT INTO mailboxes (key, account_id, id, name, kind, role) VALUES
             (1, 1, 'SENT', 'Sent', 'folder', 'sent'), (2, 1, 'INBOX', 'Inbox', 'folder', 'inbox');
         INSERT INTO messages (account_id, id, thread_id, from_addr, to_addrs, cc_addrs, subject, date, snippet, size, has_attachments, sync_gen)
             VALUES (1, 'm1', 't1', 'a@example.org', '[]', '[]', 'Hi', 10, '', 1, 0, 1),
                    (1, 'm2', 't1', 'a@example.org', '[]', '[]', 'Hi', 90, '', 1, 0, 1),
                    (1, 'm3', 't2', 'a@example.org', '[]', '[]', 'Hi', 50, '', 1, 0, 1);
         INSERT INTO message_mailboxes (account_id, message_id, mailbox) VALUES
             (1, 'm1', 1), (1, 'm2', 2), (1, 'm3', 2);
         INSERT INTO threads (account_id, id, last_message_at, subject, snippet, from_display, message_count, unread, starred, has_attachments, sent_at) VALUES
             (1, 't1', 90, 'Hi', '', '', 2, 0, 0, 0, 0), (1, 't2', 50, 'Hi', '', '', 1, 0, 0, 0, 0);",
    )
    .unwrap();
    drop(conn);
    let conn = open_connection(&path).unwrap();
    let sent: Vec<i64> = conn
        .prepare("SELECT sent_at FROM threads ORDER BY id")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(sent, [10, 0]);
}

/// The subscriptions migration touches nothing else: a store held back one
/// version keeps its account, calendar and events, and a subscription's
/// events go with it when it is removed.
#[test]
fn the_subscriptions_migration_keeps_existing_calendars_and_cascades_a_removal() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mail.db");
    let conn = open_with(&path, &MIGRATIONS[..MIGRATIONS.len() - 11]).unwrap();
    conn.execute_batch(
        "INSERT INTO accounts (id, email, added_at, provider) VALUES (1, 'me@example.com', 0, 'gmail');
         INSERT INTO calendars (account_id, id, name, color, access, zone, is_primary)
             VALUES (1, 'primary', 'Me', '#fff', 'owner', 'UTC', 1);",
    )
    .unwrap();
    drop(conn);
    let conn = open_with(&path, MIGRATIONS).unwrap();
    let kept: i64 = conn
        .query_row("SELECT COUNT(*) FROM calendars", [], |r| r.get(0))
        .unwrap();
    assert_eq!(kept, 1);
    let holder = crate::feeds::holder(&conn, 5).unwrap();
    assert_eq!(holder.provider, mailrs_domain::Provider::Feeds);
    assert_eq!(crate::feeds::holder(&conn, 9).unwrap().id, holder.id);
    crate::feeds::add(
        &conn,
        holder.id,
        "feed:a",
        "A",
        false,
        "https://x.test/a.ics",
    )
    .unwrap();
    conn.execute(
        "INSERT INTO events (account_id, calendar, id, uid, etag, starts_at, ends_at, zone, all_day, title, place, description, busy, status, private)
         VALUES (?1, 'feed:a', 'e', 'e', '', 0, 1, 'UTC', 1, 'T', '', '', 0, 'confirmed', 0)",
        [holder.id],
    )
    .unwrap();
    crate::calendar_list::remove_calendar(&conn, holder.id, "feed:a").unwrap();
    for table in ["events", "feeds"] {
        let left: i64 = conn
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
            .unwrap();
        assert_eq!(left, 0, "{table}");
    }
}

/// Every column of `accounts` as a person's store holds it at version 80,
/// set away from its default, plus a mail row each in two accounts, a
/// shared mailbox that points at its owner, and a message the first
/// account's cascade would take with it.
const BEFORE_MAIL_OFF: &str = "
INSERT INTO accounts (id, email, state, backfill_cursor, backfill_done, sync_gen, added_at,
    checked_at, oauth_client, provider, sync_state, provider_name, granted_scopes, asked_scopes,
    rules_ran_until, pop3_remove, pop3_remove_days, pop3_first_check_done, window_days,
    backfill_extends, mail_route, goa_id, microsoft_session, all_folders)
VALUES
    (1, 'me@example.com', 'ok', 'cur', 1, 7, 11, 12, 'own', 'gmail', 'st', NULL, 'g', 'a', 13,
     'never', NULL, 0, 30, 1, 'imap', 'account_1_0', NULL, 0),
    (2, 'pop@example.com', 'ok', NULL, 0, 2, 21, NULL, 'built_in', 'pop3', NULL, 'Posteo', NULL,
     NULL, NULL, 'days', 9, 1, NULL, 0, 'gmail_api', NULL, NULL, 1),
    (3, 'owner@corp.example', 'ok', NULL, 0, 1, 31, NULL, 'built_in', 'microsoft', NULL,
     'Microsoft 365', NULL, NULL, NULL, 'never', NULL, 0, NULL, 0, 'gmail_api', NULL, 'sess', 0),
    (4, 'shared@corp.example', 'ok', NULL, 0, 1, 41, NULL, 'built_in', 'microsoft', NULL,
     'Microsoft 365', NULL, NULL, NULL, 'never', NULL, 0, NULL, 0, 'gmail_api', NULL, NULL, 0);
INSERT INTO microsoft_shared (account_id, owner_id) VALUES (4, 3);
INSERT INTO messages (account_id, id, thread_id, to_addrs, cc_addrs, subject, date, snippet, size, has_attachments, sync_gen)
VALUES (1, 'm1', 't1', '[]', '[]', 'One', 100, '', 1, 0, 1),
       (2, 'p1', 'q1', '[]', '[]', 'Only copy', 200, '', 1, 0, 1);
";

fn accounts_dump(conn: &Connection) -> Vec<String> {
    let mut stmt = conn.prepare("SELECT * FROM accounts ORDER BY id").unwrap();
    let columns = stmt.column_count();
    stmt.query_map([], |row| {
        (0..columns)
            .map(|i| {
                row.get::<_, rusqlite::types::Value>(i)
                    .map(|v| format!("{v:?}"))
            })
            .collect::<Result<Vec<_>, _>>()
            .map(|cells| cells.join("|"))
    })
    .unwrap()
    .map(Result::unwrap)
    .collect()
}

fn rows(conn: &Connection, table: &str) -> i64 {
    conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}

#[test]
fn migration_83_lets_two_accounts_share_an_address_and_keeps_everything_else() {
    let mut conn = Connection::open_in_memory().unwrap();
    configure(&conn).unwrap();
    migrate(&mut conn, &MIGRATIONS[..MIGRATIONS.len() - 10]).unwrap();
    conn.execute_batch(BEFORE_MAIL_OFF).unwrap();
    let before = accounts_dump(&conn);
    let columns_before: Vec<String> = conn
        .prepare("SELECT name FROM pragma_table_info('accounts')")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();

    migrate(&mut conn, MIGRATIONS).unwrap();

    assert_eq!(schema_version(&conn).unwrap(), MIGRATIONS.len() as i64);
    // Foreign keys are back on, and nothing the rebuild touched was cascaded away.
    let on: i64 = conn
        .pragma_query_value(None, "foreign_keys", |r| r.get(0))
        .unwrap();
    assert_eq!(on, 1);
    assert_eq!(rows(&conn, "messages"), 2);
    assert_eq!(rows(&conn, "microsoft_shared"), 1);
    // Each old row reads the same, with the new columns at their defaults after it.
    let after = accounts_dump(&conn);
    assert_eq!(after.len(), before.len());
    for (old, new) in before.iter().zip(&after) {
        assert!(new.starts_with(old.as_str()), "{old} became {new}");
    }
    let columns_after: Vec<String> = conn
        .prepare("SELECT name FROM pragma_table_info('accounts')")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        &columns_after[..columns_before.len()],
        columns_before.as_slice()
    );
    let new_columns: Vec<_> = columns_after[columns_before.len()..].to_vec();
    assert_eq!(
        new_columns,
        [
            "mail_off",
            "invitation_calendar_account",
            "invitation_calendar",
            "contacts_account",
            "calendar_off"
        ]
    );
    // Children still follow their account: the cascade works on the new table.
    let check: Vec<String> = conn
        .prepare("PRAGMA foreign_key_check")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert!(check.is_empty(), "{check:?}");
    conn.execute("DELETE FROM accounts WHERE id = 2", [])
        .unwrap();
    assert_eq!(rows(&conn, "messages"), 1);
    // The owner of a shared mailbox still cannot go first.
    assert!(
        conn.execute("DELETE FROM accounts WHERE id = 3", [])
            .is_err()
    );
}

#[test]
fn an_address_may_repeat_only_while_one_of_its_accounts_has_no_mail() {
    let conn = crate::open_in_memory().unwrap();
    conn.execute(
        "INSERT INTO accounts (id, email, added_at, provider) VALUES (1, 'me@example.com', 0, 'imap')",
        [],
    )
    .unwrap();
    // A second account with mail on is refused by the index itself.
    assert!(
        conn.execute(
            "INSERT INTO accounts (id, email, added_at) VALUES (2, 'me@example.com', 0)",
            []
        )
        .is_err()
    );
    conn.execute(
        "INSERT INTO accounts (id, email, added_at, mail_off) VALUES (2, 'me@example.com', 0, 1)",
        [],
    )
    .unwrap();
    // Turning mail on for it would make two mail accounts of one address.
    assert!(
        conn.execute("UPDATE accounts SET mail_off = 0 WHERE id = 2", [])
            .is_err()
    );
}

#[test]
fn deleting_the_account_a_choice_names_clears_the_choice() {
    let conn = crate::open_in_memory().unwrap();
    conn.execute_batch(
        "INSERT INTO accounts (id, email, added_at) VALUES (1, 'a@example.com', 0), (2, 'b@example.com', 0);
         UPDATE accounts SET invitation_calendar_account = 2, invitation_calendar = 'work', contacts_account = 2 WHERE id = 1;
         DELETE FROM accounts WHERE id = 2;",
    )
    .unwrap();
    let (account, calendar, contacts): (Option<i64>, Option<String>, Option<i64>) = conn
        .query_row(
            "SELECT invitation_calendar_account, invitation_calendar, contacts_account FROM accounts WHERE id = 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        (account, calendar, contacts),
        (None, Some("work".into()), None)
    );
}

/// Migration 85 adds the task tables to a store that already holds
/// accounts and mail, and leaves them alone.
#[test]
fn the_task_tables_arrive_beside_the_mail_already_stored() {
    let mut conn = Connection::open_in_memory().unwrap();
    configure(&conn).unwrap();
    migrate(&mut conn, &MIGRATIONS[..MIGRATIONS.len() - 8]).unwrap();
    conn.execute_batch(
        "INSERT INTO accounts (id, email, added_at, provider) VALUES (1, 'me@example.com', 0, 'gmail');",
    )
    .unwrap();
    migrate(&mut conn, MIGRATIONS).unwrap();
    assert_eq!(schema_version(&conn).unwrap(), MIGRATIONS.len() as i64);
    assert_eq!(rows(&conn, "accounts"), 1);
    for table in ["task_lists", "tasks", "task_steps"] {
        assert_eq!(rows(&conn, table), 0, "{table}");
    }
}

/// A reply still being written stops counting as its thread's newest
/// message, and every thread learns when mail last came in.
#[test]
fn threads_get_the_dates_of_their_newest_draft_and_received_message() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mail.db");
    let conn = open_with(&path, &MIGRATIONS[..86]).unwrap();
    conn.execute_batch(
        "INSERT INTO accounts (id, email, added_at, provider) VALUES (1, 'me@example.com', 0, 'gmail');
         INSERT INTO mailboxes (key, account_id, id, name, kind, role) VALUES
             (1, 1, 'SENT', 'Sent', 'folder', 'sent'), (2, 1, 'INBOX', 'Inbox', 'folder', 'inbox'),
             (3, 1, 'DRAFT', 'Drafts', 'folder', 'drafts');
         INSERT INTO messages (account_id, id, thread_id, from_addr, to_addrs, cc_addrs, subject, date, snippet, size, has_attachments, sync_gen)
             VALUES (1, 'in', 't1', 'ana@example.org', '[]', '[]', 'Hi', 10, 'from Ana', 1, 0, 1),
                    (1, 'out', 't1', 'me@example.com', '[]', '[]', 'Hi', 50, 'from me', 1, 0, 1),
                    (1, 'draft', 't1', 'me@example.com', '[]', '[]', 'Hi', 90, 'half a', 1, 0, 1),
                    (1, 'alone', 't2', 'me@example.com', '[]', '[]', 'Hi', 70, 'new', 1, 0, 1);
         INSERT INTO message_mailboxes (account_id, message_id, mailbox) VALUES
             (1, 'in', 2), (1, 'out', 1), (1, 'draft', 3), (1, 'alone', 3);
         INSERT INTO threads (account_id, id, last_message_at, subject, snippet, from_display, message_count, unread, starred, has_attachments) VALUES
             (1, 't1', 90, 'Hi', 'half a', 'me@example.com', 3, 0, 0, 0), (1, 't2', 70, 'Hi', 'new', 'me@example.com', 1, 0, 0, 0);",
    )
    .unwrap();
    drop(conn);
    let dates = |conn: &Connection| -> Vec<(i64, i64, i64, String)> {
        conn.prepare(
            "SELECT last_message_at, draft_at, received_at, snippet FROM threads ORDER BY id",
        )
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
    };
    let wanted = vec![(50, 90, 10, "from me".into()), (70, 70, 70, "new".into())];
    let conn = open_connection(&path).unwrap();
    assert_eq!(dates(&conn), wanted);
    // An older version leaves the columns it does not know at 0, and the
    // next opening fills them again as far as the thread row tells.
    conn.execute("UPDATE threads SET draft_at = 0, received_at = 0", [])
        .unwrap();
    drop(conn);
    let conn = open_connection(&path).unwrap();
    assert_eq!(
        dates(&conn),
        [(50, 90, 50, "from me".into()), (70, 70, 70, "new".into())]
    );
}

/// Sent Outlook mail stored as the draft it was, or healed by half, is read
/// again; mail that is right, and mail of other servers, stays.
#[test]
fn sent_outlook_mail_kept_as_a_draft_is_read_again() {
    let mut conn = Connection::open_in_memory().unwrap();
    configure(&conn).unwrap();
    migrate(&mut conn, &MIGRATIONS[..87]).unwrap();
    conn.execute_batch(
        "INSERT INTO accounts (id, email, added_at, provider) VALUES (1, 'me@outlook.com', 0, 'microsoft'), (2, 'me@example.com', 0, 'imap');
         INSERT INTO mailboxes (key, account_id, id, name, kind, role) VALUES
             (1, 1, 'S', 'Sent', 'folder', 'sent'), (2, 1, 'D', 'Drafts', 'folder', 'drafts'), (3, 2, 'S', 'Sent', 'folder', 'sent');
         INSERT INTO messages (account_id, id, thread_id, to_addrs, cc_addrs, subject, date, snippet, size, has_attachments, sync_gen) VALUES
             (1, 'stale', 't1', '[]', '[]', '', 1, '', 1, 0, 1), (1, 'half', 't2', '[]', '[]', '', 1, '', 1, 1, 1),
             (1, 'right', 't3', '[]', '[]', '', 1, '', 1, 1, 1), (1, 'plain', 't4', '[]', '[]', '', 1, '', 1, 0, 1),
             (1, 'draft', 't5', '[]', '[]', '', 1, '', 1, 0, 1), (1, 'unread', 't7', '[]', '[]', '', 1, '', 1, 1, 1), (2, 'stale', 't6', '[]', '[]', '', 1, '', 1, 0, 1);
         INSERT INTO message_mailboxes (account_id, message_id, mailbox) VALUES
             (1, 'stale', 1), (1, 'half', 1), (1, 'right', 1), (1, 'plain', 1), (1, 'unread', 1), (1, 'draft', 2), (2, 'stale', 3);
         INSERT INTO message_keywords (account_id, message_id, keyword) VALUES
             (1, 'stale', '$draft'), (1, 'draft', '$draft'), (2, 'stale', '$draft');
         INSERT INTO bodies (account_id, message_id, size, fetched_at, accessed_at) SELECT account_id, id, 1, 1, 1 FROM messages WHERE id != 'unread';
         INSERT INTO attachments (account_id, message_id, part_id, filename, mime_type, size) VALUES (1, 'right', '2', 'a.jpg', 'image/jpeg', 1), (1, 'stale', '2', 'old.txt', 'text/plain', 1);
         INSERT INTO threads (account_id, id, last_message_at, subject, snippet, from_display, message_count, unread, starred, has_attachments, whole)
             SELECT account_id, thread_id, 1, '', '', '', 1, 0, 0, 0, 1 FROM messages;",
    )
    .unwrap();
    migrate(&mut conn, MIGRATIONS).unwrap();
    let names = |sql: &str| -> Vec<String> {
        let mut found = conn.prepare(sql).unwrap();
        let rows = found.query_map([], |r| r.get(0)).unwrap();
        rows.collect::<Result<_, _>>().unwrap()
    };
    assert_eq!(
        names("SELECT account_id || message_id FROM bodies ORDER BY 1"),
        ["1draft", "1plain", "1right", "2stale"]
    );
    assert_eq!(
        names("SELECT id FROM threads WHERE NOT whole ORDER BY 1"),
        ["t1", "t2"]
    );
    assert_eq!(names("SELECT filename FROM attachments"), ["a.jpg"]);
    assert_eq!(
        names("SELECT account_id || message_id FROM message_keywords ORDER BY 1"),
        ["1draft", "2stale"]
    );
}

#[test]
fn the_privacy_tables_arrive_empty_and_go_with_their_account() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mail.db");
    let conn = open_with(&path, &MIGRATIONS[..87]).unwrap();
    conn.execute(
        "INSERT INTO accounts (id, email, added_at) VALUES (1, 'me@example.com', 0)",
        [],
    )
    .unwrap();
    drop(conn);
    let conn = open_connection(&path).unwrap();
    assert_eq!(schema_version(&conn).unwrap(), MIGRATIONS.len() as i64);
    crate::privacy::pictures_held(&conn, 1, "m").unwrap();
    crate::privacy::receipt_declined(&conn, 1, "m").unwrap();
    let counts = crate::privacy::counts(&conn, 5).unwrap();
    assert_eq!((counts.pictures, counts.receipts), (1, 1));
    crate::accounts::delete_account(&conn, 1).unwrap();
    for table in ["pictures_held", "receipts_held"] {
        let left: i64 = conn
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
            .unwrap();
        assert_eq!(left, 0, "{table}");
    }
}

#[test]
fn a_store_a_newer_version_changed_says_so() {
    let conn = super::open_in_memory().unwrap();
    assert!(!from_newer(&conn).unwrap());
    conn.pragma_update(None, "user_version", MIGRATIONS.len() as i64 + 1)
        .unwrap();
    assert!(from_newer(&conn).unwrap());
}

/// A store from before the All Attachments page holds rows whose pictures
/// nobody sorted into drawn and attached: none is listed until the look
/// through older mail has read its message again.
#[test]
fn an_old_store_gets_its_files_looked_at_again() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mailrs.db");
    let before = MIGRATIONS.len() - 3;
    let old = open_with(&path, &MIGRATIONS[..before]).unwrap();
    old.execute_batch(
        "INSERT INTO accounts (id, email, added_at) VALUES (1, 'me@example.com', 0);
         INSERT INTO messages (account_id, id, thread_id, to_addrs, cc_addrs, subject, date,
             snippet, size, has_attachments, sync_gen)
             VALUES (1, 'm', 't', '[]', '[]', 's', 1, '', 1, 1, 1);
         INSERT INTO attachments (account_id, message_id, part_id, filename, mime_type, size,
             attachment_id) VALUES (1, 'm', '2', 'a.pdf', 'application/pdf', 1, '2');",
    )
    .unwrap();
    drop(old);
    let conn = open_with(&path, MIGRATIONS).unwrap();
    let all = crate::files::Filter::default();
    assert_eq!(crate::files::count(&conn, &all).unwrap(), 0);
    assert_eq!(
        crate::files::to_look_at(&conn, 1, 10).unwrap(),
        [("m".to_string(), 0)]
    );
}

#[test]
fn a_counted_store_counts_again_for_the_sender_warnings() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("mail.db");
    let conn = open_with(&path, &MIGRATIONS[..MIGRATIONS.len() - 1]).unwrap();
    conn.execute_batch(
        "INSERT INTO accounts (id, email, added_at) VALUES (1, 'dana@own.example', 0);
         INSERT INTO messages (account_id, id, thread_id, from_name, from_addr, to_addrs, \
             cc_addrs, subject, date, snippet, size, has_attachments, sync_gen) \
             VALUES (1, 'a', 'a', 'Rita Alves', 'rita@old.example', '[]', '[]', 'Hi', 10, \
             '', 1, 0, 1);
         UPDATE contact_marks SET stale = 0, counted_row = (SELECT max(rowid) FROM messages);",
    )
    .unwrap();
    drop(conn);

    let conn = open_with(&path, MIGRATIONS).unwrap();
    crate::contacts::catch_up(&conn).unwrap();
    let first: Option<i64> = conn
        .query_row(
            "SELECT first_received FROM sender_history WHERE address = 'rita@old.example'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(first, Some(10));
}
