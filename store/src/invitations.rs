//! What the app remembers about one event between openings: which version
//! of it arrived last, what that version changed, and the answer the user
//! gave it.
//!
//! An organizer sends every change to an event under the same UID with a
//! higher sequence, so one row per UID is enough. A change to one date of a
//! series is a row of its own, whose key the caller makes from the UID and
//! the date: the series' sequence, answer and news say nothing about it. The row keeps what the
//! version it holds changed about the one before, so reopening the message
//! says the same thing the first opening did rather than falling silent
//! once the store has caught up. A new version clears the answer, because
//! the organizer is asking about a different meeting.

use mailrs_domain::invitation::Answer;
use mailrs_domain::{AccountId, EpochMillis};
use rusqlite::{Connection, OptionalExtension, params};

use crate::Result;

/// The row for one event, as the store holds it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Saved {
    /// The row's key: the event's UID, or for one date of a series the UID
    /// and the date.
    pub uid: String,
    /// The address of the event's organizer, in lower case, or none. A
    /// version from another organizer is ignored.
    pub organizer: String,
    pub sequence: i64,
    /// When the event started in the version that arrived last.
    pub starts_at: Option<EpochMillis>,
    pub all_day: bool,
    pub summary: String,
    pub cancelled: bool,
    /// The answer the user sent, if they have answered this version.
    pub answer: Option<Answer>,
    /// The message this version arrived in.
    pub message_id: String,
    /// What this version did to the one before it: `moved`, `updated` or
    /// `cancelled`. `None` when nothing came before it. The caller decides
    /// what counts; the store keeps the word.
    pub news: Option<String>,
    /// The start the version before this one had, when the event moved.
    pub moved_from: Option<EpochMillis>,
}

/// What the store holds for `uid`, if anything.
pub fn saved(conn: &Connection, account_id: AccountId, uid: &str) -> Result<Option<Saved>> {
    let row = conn
        .query_row(
            "SELECT uid, sequence, starts_at, all_day, summary, cancelled, answer, message_id, \
             news, moved_from, organizer FROM invitations WHERE account_id = ?1 AND uid = ?2",
            params![account_id, uid],
            |row| {
                Ok(Saved {
                    uid: row.get(0)?,
                    sequence: row.get(1)?,
                    starts_at: row.get(2)?,
                    all_day: row.get(3)?,
                    summary: row.get(4)?,
                    cancelled: row.get(5)?,
                    answer: row
                        .get::<_, Option<String>>(6)?
                        .and_then(|a| a.parse().ok()),
                    message_id: row.get(7)?,
                    news: row.get(8)?,
                    moved_from: row.get(9)?,
                    organizer: row.get(10)?,
                })
            },
        )
        .optional()?;
    Ok(row)
}

/// The threads of the stored messages whose calendar part invites to one
/// of `uids` (compared in lower case), for invitations no card has opened
/// yet, so no row names their message. One read of the calendar parts
/// serves them all; the newest message wins.
pub fn threads_carrying(
    conn: &Connection,
    account_id: AccountId,
    uids: &[String],
) -> Result<std::collections::HashMap<String, String>> {
    let mut found = std::collections::HashMap::new();
    if uids.is_empty() {
        return Ok(found);
    }
    let mut stmt = conn.prepare_cached(
        "SELECT m.thread_id, b.calendar FROM bodies b \
         JOIN messages m ON m.account_id = b.account_id AND m.id = b.message_id \
         WHERE b.account_id = ?1 AND b.calendar LIKE '%METHOD:REQUEST%' \
         ORDER BY m.rowid DESC",
    )?;
    let rows = stmt.query_map(params![account_id], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
    })?;
    for row in rows {
        let (thread, ics) = row?;
        // A line over 75 octets is folded: the next one starts with a space.
        let ics = ics.replace("\r\n ", "").replace("\n ", "");
        for line in ics.lines() {
            let Some(rest) = line.strip_prefix("UID") else {
                continue;
            };
            let value = match rest.chars().next() {
                Some(':') => &rest[1..],
                Some(';') => rest.split_once(':').map_or("", |(_, value)| value),
                _ => continue,
            };
            let uid = value.trim().to_lowercase();
            if uids.iter().any(|wanted| wanted.to_lowercase() == uid) {
                found.entry(uid).or_insert_with(|| thread.clone());
            }
        }
    }
    Ok(found)
}

/// Records the version of an event that just arrived. A version at least as
/// new as the stored one replaces it; an older one changes nothing, which
/// is what happens when the user opens the first invitation again after an
/// update arrived. Reopening the same version keeps what the store already
/// says that version changed, so a second reading does not erase it.
pub fn remember(
    conn: &Connection,
    account_id: AccountId,
    seen: &Saved,
    now: EpochMillis,
) -> Result<()> {
    conn.execute(
        "INSERT INTO invitations \
         (account_id, uid, sequence, starts_at, all_day, summary, cancelled, answer, message_id, \
          seen_at, news, moved_from, organizer) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL, ?8, ?9, ?10, ?11, ?12) \
         ON CONFLICT (account_id, uid) DO UPDATE SET \
             sequence = excluded.sequence, \
             starts_at = excluded.starts_at, \
             all_day = excluded.all_day, \
             summary = excluded.summary, \
             cancelled = excluded.cancelled, \
             answer = CASE WHEN excluded.sequence > invitations.sequence \
                      THEN NULL ELSE invitations.answer END, \
             message_id = excluded.message_id, \
             seen_at = excluded.seen_at, \
             news = CASE WHEN excluded.sequence > invitations.sequence \
                    OR (excluded.cancelled = 1 AND invitations.cancelled = 0) \
                    THEN excluded.news ELSE invitations.news END, \
             moved_from = CASE WHEN excluded.sequence > invitations.sequence \
                          OR (excluded.cancelled = 1 AND invitations.cancelled = 0) \
                          THEN excluded.moved_from ELSE invitations.moved_from END, \
             organizer = CASE WHEN excluded.organizer = '' THEN invitations.organizer \
                         ELSE excluded.organizer END \
         WHERE excluded.sequence >= invitations.sequence \
           AND (invitations.organizer = '' OR excluded.organizer = '' \
                OR excluded.organizer = invitations.organizer)",
        params![
            account_id,
            seen.uid,
            seen.sequence,
            seen.starts_at,
            seen.all_day,
            seen.summary,
            seen.cancelled,
            seen.message_id,
            now,
            seen.news,
            seen.moved_from,
            seen.organizer
        ],
    )?;
    Ok(())
}

/// Records the answer the user sent for `uid`. The row must be there
/// already, which [`remember`] sees to when the message opens.
pub fn answer(conn: &Connection, account_id: AccountId, uid: &str, answer: Answer) -> Result<()> {
    conn.execute(
        "UPDATE invitations SET answer = ?3 WHERE account_id = ?1 AND uid = ?2",
        params![account_id, uid, answer.as_str()],
    )?;
    Ok(())
}
