//! The files of every message the store knows, for the All Attachments
//! page, and the state of the look through older mail that finds their
//! names.
//!
//! A row of `attachments` outlives its message's cached body. It goes
//! with the message.

use mailrs_domain::files::Kind;
use mailrs_domain::{AccountId, EpochMillis, MessageBody};
use rusqlite::{Connection, ToSql, params};

use crate::Result;

/// The SQL function naming a file's [`Kind`] from its type and name.
pub(crate) const KIND: &str = "penguin_file_kind";

/// Failed looks before a message is given up on.
const TRIES: i64 = 3;

/// The longest thumbnail kept, in bytes.
pub const THUMB_LIMIT: usize = 96 * 1024;

/// The messages the page leaves out, whichever query asks: Junk and Trash.
const NOT_THROWN_AWAY: &str = "NOT EXISTS (SELECT 1 FROM message_mailboxes l \
     JOIN mailboxes b ON b.key = l.mailbox WHERE l.account_id = m.account_id \
     AND l.message_id = m.id AND b.role IN ('junk', 'trash'))";

/// What the page leaves out of a message's files: pictures its HTML draws
/// (`drawn` is unknown for a row stored before it was kept, so only a 0
/// counts), signature and encryption parts, everything in an encrypted
/// message, and files nothing can fetch.
const LISTED: &str = "a.drawn = 0 AND a.attachment_id IS NOT NULL \
     AND COALESCE(m.protection, '') NOT IN ('encrypted', 'smime-enveloped') \
     AND lower(a.mime_type) NOT IN ('application/pgp-signature', 'application/pgp-encrypted', \
         'application/pkcs7-signature', 'application/x-pkcs7-signature', \
         'application/pkcs7-mime', 'application/x-pkcs7-mime') \
     AND lower(a.filename) NOT IN ('smime.p7s', 'smime.p7m', 'signature.asc')";

/// What the page shows of them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Filter {
    pub kind: Option<Kind>,
    /// Part of a file's name or of its sender, in any case.
    pub words: String,
}

/// One file of one message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct File {
    pub account_id: AccountId,
    pub message_id: String,
    pub thread_id: String,
    pub part_id: String,
    pub filename: String,
    pub mime_type: String,
    pub size: i64,
    pub attachment_id: String,
    pub date: EpochMillis,
    pub from_name: Option<String>,
    pub from_addr: Option<String>,
    pub subject: String,
    /// Whether [`thumb`] has a picture of it.
    pub has_thumb: bool,
}

/// Where a page of [`list`] ended. The files run newest first, then by
/// account, message and part, so messages sharing a date keep one order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cursor {
    pub date: EpochMillis,
    pub account_id: AccountId,
    pub message_id: String,
    pub part_id: String,
}

impl From<&File> for Cursor {
    fn from(file: &File) -> Self {
        Cursor {
            date: file.date,
            account_id: file.account_id,
            message_id: file.message_id.clone(),
            part_id: file.part_id.clone(),
        }
    }
}

/// The rest of the `WHERE` for `filter`, and its values.
fn narrowed(filter: &Filter) -> (String, Vec<Box<dyn ToSql>>) {
    let mut sql = format!("{LISTED} AND {NOT_THROWN_AWAY}");
    let mut values: Vec<Box<dyn ToSql>> = Vec::new();
    if let Some(kind) = filter.kind {
        sql.push_str(&format!(" AND {KIND}(a.mime_type, a.filename) = ?"));
        values.push(Box::new(kind as i64));
    }
    let words = filter.words.trim().to_lowercase();
    if !words.is_empty() {
        let fold = crate::query::FOLD;
        sql.push_str(&format!(
            " AND instr({fold}(a.filename || char(10) || COALESCE(m.from_name, '') \
             || char(10) || COALESCE(m.from_addr, '')), ?) > 0"
        ));
        values.push(Box::new(words));
    }
    (sql, values)
}

fn list_sql(filter: &Filter, before: Option<&Cursor>, limit: usize) -> (String, Vec<Box<dyn ToSql>>) {
    // A search or a chip leaves a small part of the files, so reading them
    // first and sorting what is left beats walking every message.
    let files_first = filter.kind.is_some() || !filter.words.trim().is_empty();
    list_sql_from(files_first, filter, before, limit)
}

fn list_sql_from(
    files_first: bool,
    filter: &Filter,
    before: Option<&Cursor>,
    limit: usize,
) -> (String, Vec<Box<dyn ToSql>>) {
    let (mut narrow, mut values) = narrowed(filter);
    if let Some(before) = before {
        narrow.push_str(
            " AND m.date <= ? AND (m.date < ? OR (m.account_id, m.id, a.part_id) > (?, ?, ?))",
        );
        values.push(Box::new(before.date));
        values.push(Box::new(before.date));
        values.push(Box::new(before.account_id));
        values.push(Box::new(before.message_id.clone()));
        values.push(Box::new(before.part_id.clone()));
    }
    values.push(Box::new(i64::try_from(limit).unwrap_or(i64::MAX)));
    // CROSS JOIN keeps the left table outermost. With nothing narrowing
    // the list that is `messages`, so `messages_by_order` gives the order
    // and a page stops as soon as it is full.
    let tables = match files_first {
        true => "attachments a CROSS JOIN messages m",
        false => "messages m CROSS JOIN attachments a",
    };
    let sql = format!(
        "SELECT m.account_id, m.id, m.thread_id, a.part_id, a.filename, a.mime_type, a.size, \
         a.attachment_id, m.date, m.from_name, m.from_addr, m.subject, a.thumb IS NOT NULL \
         FROM {tables} \
         ON a.account_id = m.account_id AND a.message_id = m.id \
         WHERE {narrow} ORDER BY m.date DESC, m.account_id, m.id, a.part_id LIMIT ?"
    );
    (sql, values)
}

/// At most `limit` files of `filter`, newest first, after `before`.
pub fn list(
    conn: &Connection,
    filter: &Filter,
    before: Option<&Cursor>,
    limit: usize,
) -> Result<Vec<File>> {
    let (sql, values) = list_sql(filter, before, limit);
    read(conn, &sql, &values)
}

fn read(conn: &Connection, sql: &str, values: &[Box<dyn ToSql>]) -> Result<Vec<File>> {
    let mut stmt = conn.prepare_cached(sql)?;
    let rows = stmt.query_map(rusqlite::params_from_iter(values.iter()), |row| {
        Ok(File {
            account_id: row.get(0)?,
            message_id: row.get(1)?,
            thread_id: row.get(2)?,
            part_id: row.get(3)?,
            filename: row.get(4)?,
            mime_type: row.get(5)?,
            size: row.get(6)?,
            attachment_id: row.get(7)?,
            date: row.get(8)?,
            from_name: row.get(9)?,
            from_addr: row.get(10)?,
            subject: row.get(11)?,
            has_thumb: row.get(12)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// How many files `filter` shows.
pub fn count(conn: &Connection, filter: &Filter) -> Result<i64> {
    let (narrow, values) = narrowed(filter);
    let sql = format!(
        "SELECT COUNT(*) FROM messages m JOIN attachments a \
         ON a.account_id = m.account_id AND a.message_id = m.id WHERE {narrow}"
    );
    Ok(conn
        .prepare_cached(&sql)?
        .query_row(rusqlite::params_from_iter(values.iter()), |row| row.get(0))?)
}

fn to_look_at_sql() -> String {
    // SQLite uses `messages_to_look_through`, a partial index, only for a
    // query that repeats the index's terms.
    format!(
        "SELECT m.id, COALESCE(m.files_tries, 0) FROM messages m \
         WHERE m.account_id = ?1 AND m.has_attachments = 1 \
         AND (m.files_tries IS NULL OR m.files_tries > 0) \
         AND COALESCE(m.files_tries, 0) < {TRIES} \
         AND {NOT_THROWN_AWAY} ORDER BY m.date DESC, m.id DESC LIMIT ?2"
    )
}

/// The newest flagged messages of the account nobody has looked through,
/// each with the looks that have failed.
pub fn to_look_at(
    conn: &Connection,
    account_id: AccountId,
    limit: usize,
) -> Result<Vec<(String, i64)>> {
    let mut stmt = conn.prepare_cached(&to_look_at_sql())?;
    let limit = i64::try_from(limit).unwrap_or(i64::MAX);
    let rows = stmt.query_map(params![account_id, limit], |row| {
        Ok((row.get(0)?, row.get(1)?))
    })?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// `(done, total)`: of the flagged messages outside Junk and Trash, how
/// many the look through older mail is finished with.
pub fn progress(conn: &Connection) -> Result<(i64, i64)> {
    Ok(conn
        .prepare_cached(&format!(
            "SELECT COUNT(*) FILTER (WHERE m.files_tries = -1 OR m.files_tries >= {TRIES}), \
             COUNT(*) FROM messages m WHERE m.has_attachments = 1 AND {NOT_THROWN_AWAY}"
        ))?
        .query_row([], |row| Ok((row.get(0)?, row.get(1)?)))?)
}

/// Writes the files `body` names for a stored message and marks it looked
/// at. A part whose id, name and size are unchanged keeps its thumbnail.
pub fn put(
    conn: &Connection,
    account_id: AccountId,
    message_id: &str,
    body: &MessageBody,
) -> Result<()> {
    conn.execute(
        "UPDATE messages SET protection = ?3, files_tries = -1 \
         WHERE account_id = ?1 AND id = ?2",
        params![
            account_id,
            message_id,
            body.protection.map(mailrs_domain::Protection::as_str)
        ],
    )?;
    let parts: Vec<&str> = body.attachments.iter().map(|a| a.part_id.as_str()).collect();
    conn.execute(
        "DELETE FROM attachments WHERE account_id = ?1 AND message_id = ?2 \
         AND part_id NOT IN (SELECT value FROM json_each(?3))",
        params![account_id, message_id, serde_json::to_string(&parts).unwrap_or_default()],
    )?;
    let mut upsert = conn.prepare_cached(
        "INSERT INTO attachments (account_id, message_id, part_id, filename, mime_type, size, \
         attachment_id, content_id, drawn) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9) \
         ON CONFLICT (account_id, message_id, part_id) DO UPDATE SET \
         thumb = CASE WHEN attachments.attachment_id IS excluded.attachment_id \
             AND attachments.filename = excluded.filename AND attachments.size = excluded.size \
             THEN attachments.thumb END, \
         filename = excluded.filename, mime_type = excluded.mime_type, size = excluded.size, \
         attachment_id = excluded.attachment_id, content_id = excluded.content_id, \
         drawn = excluded.drawn",
    )?;
    for (a, drawn) in body.attachments.iter().zip(mailrs_mime::shown_images(body)) {
        upsert.execute(params![
            account_id,
            message_id,
            a.part_id,
            a.filename,
            a.mime_type,
            a.size,
            a.attachment_id,
            a.content_id,
            drawn
        ])?;
    }
    Ok(())
}

/// Counts one failed look. The third gives the message up.
pub fn tried(conn: &Connection, account_id: AccountId, message_id: &str) -> Result<()> {
    conn.execute(
        &format!(
            "UPDATE messages SET files_tries = MIN(COALESCE(files_tries, 0) + 1, {TRIES}) \
             WHERE account_id = ?1 AND id = ?2 AND files_tries IS NOT -1"
        ),
        params![account_id, message_id],
    )?;
    Ok(())
}

/// Keeps a small picture of a file. Nothing is kept for a file the page
/// does not list, so never one out of an encrypted message, or for a
/// picture over [`THUMB_LIMIT`].
pub fn set_thumb(
    conn: &Connection,
    account_id: AccountId,
    message_id: &str,
    attachment_id: &str,
    thumb: &[u8],
) -> Result<()> {
    if thumb.len() > THUMB_LIMIT {
        return Ok(());
    }
    conn.execute(
        "UPDATE attachments SET thumb = ?4 \
         WHERE account_id = ?1 AND message_id = ?2 AND attachment_id = ?3 AND EXISTS ( \
             SELECT 1 FROM messages m WHERE m.account_id = ?1 AND m.id = ?2 \
             AND COALESCE(m.protection, '') NOT IN ('encrypted', 'smime-enveloped'))",
        params![account_id, message_id, attachment_id, thumb],
    )?;
    Ok(())
}

/// The small picture of one file, when one was kept.
pub fn thumb(
    conn: &Connection,
    account_id: AccountId,
    message_id: &str,
    part_id: &str,
) -> Result<Option<Vec<u8>>> {
    use rusqlite::OptionalExtension;
    Ok(conn
        .prepare_cached(
            "SELECT thumb FROM attachments \
             WHERE account_id = ?1 AND message_id = ?2 AND part_id = ?3",
        )?
        .query_row(params![account_id, message_id, part_id], |row| row.get(0))
        .optional()?
        .flatten())
}

/// The bytes of every small picture kept.
pub fn thumbs_size(conn: &Connection) -> Result<u64> {
    let bytes: i64 = conn.query_row(
        "SELECT COALESCE(SUM(length(thumb)), 0) FROM attachments",
        [],
        |row| row.get(0),
    )?;
    Ok(bytes.max(0) as u64)
}

/// Forgets every small picture. Opening a file makes its picture again.
pub fn drop_thumbs(conn: &Connection) -> Result<()> {
    conn.execute(
        "UPDATE attachments SET thumb = NULL WHERE thumb IS NOT NULL",
        [],
    )?;
    Ok(())
}

#[cfg(test)]
#[path = "files_tests.rs"]
mod tests;
