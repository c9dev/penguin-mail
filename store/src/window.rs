//! Keeps the store to the sync window: recent mail plus everything in INBOX.

use mailrs_domain::{AccountId, EpochMillis};
use rusqlite::{Connection, params};

use crate::Result;
use crate::deletion::{self, Cause};
use crate::messages::refresh_thread;

/// Deletes threads whose newest message, a draft included, is older than
/// `cutoff` and that are not in INBOX: the first `limit` with an id past
/// `after`, so a caller can let other writes in between. Returns their ids,
/// sorted. A POP3 account keeps all its mail.
pub fn prune_window(
    conn: &Connection,
    account_id: AccountId,
    cutoff: EpochMillis,
    after: &str,
    limit: u32,
) -> Result<Vec<String>> {
    if !deletion::allowed(conn, account_id, Cause::Sync)? {
        return Ok(Vec::new());
    }
    // Whom these threads name is kept from a count of them, so count first.
    // Once per run: what a batch deletes can make the next count start over.
    if after.is_empty() {
        crate::contacts::catch_up(conn)?;
    }
    let ids: Vec<String> = {
        let mut stmt = conn.prepare(
            "SELECT t.id FROM threads t WHERE t.account_id = ?1 AND t.last_message_at < ?2 \
             AND t.draft_at < ?2 AND t.id > ?3 \
             AND NOT EXISTS (SELECT 1 FROM thread_mailboxes tl WHERE tl.account_id = t.account_id \
             AND tl.thread_id = t.id AND tl.mailbox IN (SELECT key FROM mailboxes \
             WHERE account_id = ?1 AND role = 'inbox')) \
             AND NOT EXISTS (SELECT 1 FROM reminders r WHERE r.account_id = t.account_id \
             AND r.thread_id = t.id) ORDER BY t.id LIMIT ?4",
        )?;
        stmt.query_map(params![account_id, cutoff, after, limit], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?
    };
    for id in &ids {
        deletion::delete_thread(conn, account_id, id, Cause::Sync)?;
    }
    Ok(ids)
}

/// Deletes messages last written in a generation before `generation`, then
/// refreshes their threads. Returns the touched thread ids, sorted. A POP3
/// account keeps all its mail.
pub fn sweep_stale(
    conn: &Connection,
    account_id: AccountId,
    generation: i64,
) -> Result<Vec<String>> {
    if !deletion::allowed(conn, account_id, Cause::Sync)? {
        return Ok(Vec::new());
    }
    crate::contacts::catch_up(conn)?;
    let threads: Vec<String> = {
        let mut stmt = conn.prepare(
            "SELECT DISTINCT thread_id FROM messages WHERE account_id = ?1 AND sync_gen < ?2 ORDER BY thread_id",
        )?;
        stmt.query_map(params![account_id, generation], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?
    };
    conn.execute(
        "DELETE FROM messages WHERE account_id = ?1 AND sync_gen < ?2",
        params![account_id, generation],
    )?;
    for thread in &threads {
        // The sweep drops messages a new bootstrap did not reach, which
        // Gmail may still have, so the thread is no longer known whole.
        conn.execute(
            "UPDATE threads SET whole = 0 WHERE account_id = ?1 AND id = ?2",
            params![account_id, thread],
        )?;
        refresh_thread(conn, account_id, thread)?;
    }
    Ok(threads)
}
