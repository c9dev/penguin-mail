//! What the app kept from senders, as three counts and the day they start.
//! Nothing here records who wrote, a subject or a link: a held picture or a
//! receipt is remembered by its message's id, so that it counts once.

use mailrs_domain::{AccountId, EpochMillis};
use rusqlite::{Connection, OptionalExtension, params};

use crate::Result;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Counts {
    pub since: EpochMillis,
    /// Messages whose web pictures were held back.
    pub pictures: u64,
    /// Links opened or copied without their tracking codes.
    pub links: u64,
    /// Read receipts that did not go.
    pub receipts: u64,
}

/// The counts, starting the clock at `now` if nothing has started it.
pub fn counts(conn: &Connection, now: EpochMillis) -> Result<Counts> {
    begin(conn, now)?;
    let since = conn.query_row("SELECT at FROM privacy_since WHERE id = 1", [], |row| {
        row.get(0)
    })?;
    Ok(Counts {
        since,
        pictures: count(conn, "pictures")?,
        links: count(conn, "links")?,
        receipts: count(conn, "receipts")?,
    })
}

fn count(conn: &Connection, kind: &str) -> Result<u64> {
    let count: Option<i64> = conn
        .query_row(
            "SELECT count FROM privacy_counts WHERE kind = ?1",
            [kind],
            |row| row.get(0),
        )
        .optional()?;
    Ok(count.unwrap_or(0).max(0) as u64)
}

fn begin(conn: &Connection, now: EpochMillis) -> Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO privacy_since (id, at) VALUES (1, ?1)",
        [now],
    )?;
    Ok(())
}

fn add(conn: &Connection, kind: &str, by: i64) -> Result<()> {
    begin(conn, chrono::Utc::now().timestamp_millis())?;
    conn.execute(
        "INSERT INTO privacy_counts (kind, count) VALUES (?1, MAX(?2, 0))
         ON CONFLICT (kind) DO UPDATE SET count = MAX(count + ?2, 0)",
        params![kind, by],
    )?;
    Ok(())
}

/// A message opened with its web pictures held back. Counts the first time
/// only.
pub fn pictures_held(conn: &Connection, account_id: AccountId, message_id: &str) -> Result<()> {
    let new = conn.execute(
        "INSERT OR IGNORE INTO pictures_held (account_id, message_id) VALUES (?1, ?2)",
        params![account_id, message_id],
    )?;
    if new == 1 {
        add(conn, "pictures", 1)?;
    }
    Ok(())
}

/// The message's pictures may load, so its sender could know. It leaves the
/// count, and never counts again.
pub fn pictures_loaded(conn: &Connection, account_id: AccountId, message_id: &str) -> Result<()> {
    let held = conn.execute(
        "UPDATE pictures_held SET loaded = 1 WHERE account_id = ?1 AND message_id = ?2 AND loaded = 0",
        params![account_id, message_id],
    )?;
    if held == 1 {
        return add(conn, "pictures", -1);
    }
    conn.execute(
        "INSERT OR IGNORE INTO pictures_held (account_id, message_id, loaded) VALUES (?1, ?2, 1)",
        params![account_id, message_id],
    )?;
    Ok(())
}

pub fn link_cleaned(conn: &Connection) -> Result<()> {
    add(conn, "links", 1)
}

/// A read receipt the message asked for stayed here, declined by the person
/// or by the setting. Counts once a message.
pub fn receipt_declined(conn: &Connection, account_id: AccountId, message_id: &str) -> Result<()> {
    let new = conn.execute(
        "INSERT OR IGNORE INTO receipts_held (account_id, message_id) VALUES (?1, ?2)",
        params![account_id, message_id],
    )?;
    if new == 1 {
        add(conn, "receipts", 1)?;
    }
    Ok(())
}

/// A receipt the person had kept back was sent after all.
pub fn receipt_sent(conn: &Connection, account_id: AccountId, message_id: &str) -> Result<()> {
    let gone = conn.execute(
        "DELETE FROM receipts_held WHERE account_id = ?1 AND message_id = ?2",
        params![account_id, message_id],
    )?;
    if gone == 1 {
        add(conn, "receipts", -1)?;
    }
    Ok(())
}

/// Sets every count to zero and starts again at `now`.
pub fn start_again(conn: &Connection, now: EpochMillis) -> Result<()> {
    for table in [
        "privacy_counts",
        "privacy_since",
        "pictures_held",
        "receipts_held",
    ] {
        conn.execute(&format!("DELETE FROM {table}"), [])?;
    }
    begin(conn, now)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> (Connection, AccountId) {
        let conn = crate::open_in_memory().unwrap();
        let id = crate::accounts::insert_account(&conn, "me@example.com", 0).unwrap();
        (conn, id)
    }

    fn pictures(conn: &Connection) -> u64 {
        counts(conn, 0).unwrap().pictures
    }

    #[test]
    fn a_message_opened_twice_counts_once() {
        let (conn, id) = store();
        pictures_held(&conn, id, "m").unwrap();
        pictures_held(&conn, id, "m").unwrap();
        assert_eq!(pictures(&conn), 1);
    }

    #[test]
    fn loading_the_pictures_takes_the_count_back() {
        let (conn, id) = store();
        pictures_held(&conn, id, "m").unwrap();
        pictures_loaded(&conn, id, "m").unwrap();
        pictures_loaded(&conn, id, "m").unwrap();
        assert_eq!(pictures(&conn), 0);
    }

    #[test]
    fn a_loaded_message_never_counts_again() {
        let (conn, id) = store();
        pictures_loaded(&conn, id, "m").unwrap();
        pictures_held(&conn, id, "m").unwrap();
        assert_eq!(pictures(&conn), 0);
    }

    #[test]
    fn a_receipt_counts_once_a_message() {
        let (conn, id) = store();
        receipt_declined(&conn, id, "m").unwrap();
        receipt_declined(&conn, id, "m").unwrap();
        link_cleaned(&conn).unwrap();
        let counted = counts(&conn, 0).unwrap();
        assert_eq!((counted.receipts, counted.links), (1, 1));
    }

    #[test]
    fn a_receipt_sent_after_all_comes_off_the_count() {
        let (conn, id) = store();
        receipt_declined(&conn, id, "m").unwrap();
        receipt_sent(&conn, id, "m").unwrap();
        receipt_sent(&conn, id, "m").unwrap();
        receipt_sent(&conn, id, "never counted").unwrap();
        assert_eq!(counts(&conn, 0).unwrap().receipts, 0);
    }

    #[test]
    fn rows_go_with_their_message_and_the_totals_stay() {
        let (conn, id) = store();
        conn.execute(
            "INSERT INTO messages (account_id, id, thread_id, from_addr, to_addrs, cc_addrs, \
             subject, date, snippet, size, has_attachments, sync_gen) \
             VALUES (?1, 'm', 'm', '', '[]', '[]', '', 0, '', 0, 0, 0)",
            [id],
        )
        .unwrap();
        // A file opened from disk has no message row and still counts.
        pictures_held(&conn, id, "loose-1").unwrap();
        pictures_held(&conn, id, "m").unwrap();
        receipt_declined(&conn, id, "m").unwrap();

        conn.execute("DELETE FROM messages WHERE id = 'm'", [])
            .unwrap();

        let rows: (i64, i64) = conn
            .query_row(
                "SELECT (SELECT COUNT(*) FROM pictures_held), (SELECT COUNT(*) FROM receipts_held)",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(rows, (1, 0));
        let counted = counts(&conn, 0).unwrap();
        assert_eq!((counted.pictures, counted.receipts), (2, 1));
    }

    #[test]
    fn start_again_sets_zero_and_a_new_date() {
        let (conn, id) = store();
        assert_eq!(counts(&conn, 100).unwrap().since, 100);
        pictures_held(&conn, id, "m").unwrap();
        link_cleaned(&conn).unwrap();
        start_again(&conn, 200).unwrap();
        let fresh = counts(&conn, 300).unwrap();
        assert_eq!(
            (fresh.since, fresh.pictures, fresh.links, fresh.receipts),
            (200, 0, 0, 0)
        );
    }
}
