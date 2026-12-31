//! What the store takes up on disk, and giving the free pages back.

use std::collections::HashMap;
use std::path::Path;

use mailrs_domain::AccountId;
use rusqlite::Connection;

use crate::Result;

/// Free pages have to hold more than this before [`give_back`] rewrites
/// the file.
const WORTH_REWRITING: i64 = 64 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AccountSpace {
    pub account_id: AccountId,
    /// Message text, and for a POP3 account or imported mail the messages
    /// themselves.
    pub bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Space {
    pub accounts: Vec<AccountSpace>,
    /// The database itself, less the free pages [`give_back`] keeps for new
    /// mail. The log and the safety copies beside it are files the
    /// connection cannot see.
    pub total: u64,
}

/// The bytes of stored message text by account. The index carries the
/// size, so this reads no body; a sum through the primary key reads them all.
const BODY_SIZES: &str =
    "SELECT account_id, SUM(size) FROM bodies INDEXED BY bodies_by_access GROUP BY account_id";

pub fn measure(conn: &Connection) -> Result<Space> {
    let bodies: HashMap<AccountId, i64> = conn
        .prepare(BODY_SIZES)?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    // `length` of a blob reads the record's header, not its pages.
    let mut stmt = conn.prepare(
        "SELECT a.id,
             COALESCE((SELECT SUM(length(raw)) FROM local_messages l WHERE l.account_id = a.id), 0)
         FROM accounts a ORDER BY a.id",
    )?;
    let accounts = stmt
        .query_map([], |row| {
            let account_id = row.get(0)?;
            let text = bodies.get(&account_id).copied().unwrap_or(0);
            Ok(AccountSpace {
                account_id,
                bytes: (text + row.get::<_, i64>(1)?).max(0) as u64,
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    let page = pragma(conn, "page_size")?;
    let kept_free = (pragma(conn, "freelist_count")? * page).min(WORTH_REWRITING);
    let total = pragma(conn, "page_count")? * page - kept_free;
    Ok(Space {
        accounts,
        total: total.max(0) as u64,
    })
}

fn pragma(conn: &Connection, name: &str) -> Result<i64> {
    Ok(conn.pragma_query_value(None, name, |row| row.get(0))?)
}

/// Whether a disk with `free` bytes left has room to rewrite `live` bytes.
fn room_to_rewrite(free: u64, live: u64) -> bool {
    free >= live.saturating_mul(2)
}

/// Rewrites the file when its free pages hold more than 64 MB, and answers
/// whether it did. `conn` must not be in a transaction.
pub fn give_back(conn: &Connection) -> Result<bool> {
    let (page, free) = (pragma(conn, "page_size")?, pragma(conn, "freelist_count")?);
    if free * page <= WORTH_REWRITING {
        return Ok(false);
    }
    // A VACUUM writes a copy and then a log of the live pages.
    let live = (pragma(conn, "page_count")? - free) * page;
    if let Some(folder) = conn.path().and_then(|path| Path::new(path).parent()) {
        let room = fs4::available_space(folder);
        if !matches!(room, Ok(room) if room_to_rewrite(room, live.max(0) as u64)) {
            tracing::warn!(?room, live, "not enough free disk to rewrite the store");
            return Ok(false);
        }
    }
    // A VACUUM may renumber the implicit rowids the correspondents tally
    // counts by. Marked before it, so a stop in between only costs a
    // recount.
    conn.execute("UPDATE contact_marks SET stale = 1, counted_row = 0", [])?;
    conn.execute_batch("VACUUM")?;
    // The new pages sit in the log until a checkpoint, and the file keeps
    // its old length until then. A reader that holds it up only delays it.
    conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()))?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use mailrs_domain::MessageBody;

    use super::*;
    use crate::{Db, accounts, bodies, local_messages};

    fn account(conn: &Connection, email: &str, provider: &str) -> AccountId {
        let id = accounts::insert_account(conn, email, 0).unwrap();
        conn.execute(
            "UPDATE accounts SET provider = ?2 WHERE id = ?1",
            rusqlite::params![id, provider],
        )
        .unwrap();
        id
    }

    fn body(text: &str) -> MessageBody {
        MessageBody {
            text: Some(text.into()),
            ..MessageBody::default()
        }
    }

    #[test]
    fn an_account_with_no_mail_takes_nothing() {
        let conn = crate::open_in_memory().unwrap();
        account(&conn, "me@example.com", "gmail");
        let space = measure(&conn).unwrap();
        assert_eq!(space.accounts[0].bytes, 0);
        assert!(space.total > 0);
    }

    #[test]
    fn pop3_and_imported_mail_count_their_raw_bytes() {
        let conn = crate::open_in_memory().unwrap();
        let pop3 = account(&conn, "old@example.com", "pop3");
        let place = accounts::insert_local_account(&conn, 0).unwrap();
        for id in [pop3, place] {
            local_messages::put(&conn, id, "m", &[b'x'; 300]).unwrap();
        }
        let space = measure(&conn).unwrap();
        assert_eq!(space.accounts.len(), 2);
        assert!(space.accounts.iter().all(|a| a.bytes == 300));
    }

    #[test]
    fn two_accounts_are_measured_apart() {
        let conn = crate::open_in_memory().unwrap();
        let first = account(&conn, "one@example.com", "gmail");
        let second = account(&conn, "two@example.com", "imap");
        for (account, id, text) in [(first, "a", "12345"), (second, "b", "12")] {
            conn.execute(
                "INSERT INTO messages (account_id, id, thread_id, from_addr, to_addrs, cc_addrs, \
                 subject, date, snippet, size, has_attachments, sync_gen) \
                 VALUES (?1, ?2, ?2, '', '[]', '[]', '', 0, '', 0, 0, 0)",
                rusqlite::params![account, id],
            )
            .unwrap();
            bodies::put_body(&conn, account, id, &body(text), 0).unwrap();
        }
        let space = measure(&conn).unwrap();
        let sizes: Vec<u64> = space.accounts.iter().map(|a| a.bytes).collect();
        assert_eq!(sizes, [5, 2]);
    }

    #[test]
    fn room_kept_for_new_mail_is_not_counted() {
        let conn = crate::open_in_memory().unwrap();
        let id = account(&conn, "old@example.com", "pop3");
        let before = measure(&conn).unwrap().total;
        local_messages::put(&conn, id, "gone", &vec![b'a'; 1024 * 1024]).unwrap();
        assert!(measure(&conn).unwrap().total >= before + 1024 * 1024);
        conn.execute("DELETE FROM local_messages", []).unwrap();
        assert!(measure(&conn).unwrap().total < before + 64 * 1024);
    }

    #[test]
    fn the_message_text_is_added_up_from_its_index_alone() {
        let conn = crate::open_in_memory().unwrap();
        let plan: Vec<String> = conn
            .prepare(&format!("EXPLAIN QUERY PLAN {BODY_SIZES}"))
            .unwrap()
            .query_map([], |row| row.get(3))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert!(
            plan.iter()
                .any(|step| step.contains("USING COVERING INDEX bodies_by_access")),
            "{plan:?}"
        );
    }

    #[test]
    fn a_rewrite_waits_for_twice_the_live_size_free() {
        assert!(room_to_rewrite(200, 100));
        assert!(!room_to_rewrite(199, 100));
        assert!(!room_to_rewrite(u64::MAX - 1, u64::MAX));
    }

    #[tokio::test]
    async fn the_file_shrinks_and_the_mail_left_in_it_stays_whole() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mail.db");
        let db = Db::open(&path).unwrap();
        db.write(|c| {
            let id = account(c, "old@example.com", "pop3");
            // Older mail that goes, then the message that has to survive.
            local_messages::put(c, id, "gone", &vec![b'a'; 70 * 1024 * 1024])?;
            local_messages::put(c, id, "kept", b"Subject: stays\r\n\r\nbody")?;
            c.execute("DELETE FROM local_messages WHERE message_id = 'gone'", [])?;
            c.execute("UPDATE contact_marks SET stale = 0, counted_row = 9", [])?;
            Ok(())
        })
        .await
        .unwrap();
        db.checkpoint().await.unwrap();
        let before = std::fs::metadata(&path).unwrap().len();

        assert!(db.give_back().await.unwrap());

        let after = std::fs::metadata(&path).unwrap().len();
        assert!(after + 60 * 1024 * 1024 < before, "{before} to {after}");
        let (raw, marks) = db
            .read(|c| {
                let id = accounts::list_accounts(c)?[0].id;
                let mut blob = local_messages::open(c, id, "kept")?.expect("kept");
                let mut raw = Vec::new();
                std::io::Read::read_to_end(&mut blob, &mut raw).expect("read");
                let marks: (bool, i64) =
                    c.query_row("SELECT stale, counted_row FROM contact_marks", [], |r| {
                        Ok((r.get(0)?, r.get(1)?))
                    })?;
                Ok((raw, marks))
            })
            .await
            .unwrap();
        assert_eq!(raw, b"Subject: stays\r\n\r\nbody");
        // The tally counts again, since the rows may have new numbers.
        assert_eq!(marks.1, 0);
        // Nothing to give back the second time.
        assert!(!db.give_back().await.unwrap());
    }
}
