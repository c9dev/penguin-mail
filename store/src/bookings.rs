//! Bookings read from mail: one row per booking, the messages each came
//! from, and which messages have been read for bookings at all.
//!
//! The body is the booking as JSON and nothing queries inside it. The
//! columns beside it are the ones a query filters or sorts on, and `brief`
//! is the 256 bytes a list row parses.

use mailrs_domain::booking::status::LegStatus;
use mailrs_domain::booking::{Booking, Brief, Key, Tag};
use mailrs_domain::{AccountId, EpochMillis};
use rusqlite::{Connection, OptionalExtension, params};

use crate::Result;

/// How long a booking stays after its end, or after its last mail when it
/// has no end.
const KEEP_FOR: i64 = 90 * 24 * 60 * 60 * 1000;

/// How long a record of a read stays: as long as the arrival scan can
/// reach the message.
const READ_KEPT: i64 = 60 * 24 * 60 * 60 * 1000;

/// A stored booking and its row id.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub id: i64,
    pub booking: Booking,
    pub hidden: bool,
    /// The booking's `version_at` its calendar events were filed from, or
    /// `None` while it has none. Only [`with_synced`] fills it.
    pub synced: Option<i64>,
    /// What later mails said of each leg, by leg key. Only
    /// [`with_status`] fills it.
    pub status: Vec<(String, LegStatus)>,
}

fn parse(id: i64, body: &str, hidden: bool) -> Option<Row> {
    // A body this build cannot read, from a newer or older one, is skipped.
    Some(Row {
        id,
        booking: serde_json::from_str(body).ok()?,
        hidden,
        synced: None,
        status: Vec::new(),
    })
}

/// The booking with this key.
pub fn find(conn: &Connection, account_id: AccountId, key: &Key) -> Result<Option<Row>> {
    let found: Option<(i64, String, bool)> = conn
        .query_row(
            "SELECT id, body, hidden FROM bookings \
             WHERE account_id = ?1 AND kind = ?2 AND sender = ?3 AND reference = ?4",
            params![account_id, key.tag.as_str(), key.sender, key.reference],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    Ok(found.and_then(|(id, body, hidden)| parse(id, &body, hidden)))
}

/// A verified flight with this booking code from any sender that has a leg
/// whose key is among `legs`: the airline writing about a trip a booking
/// site sold.
pub fn find_trip(
    conn: &Connection,
    account_id: AccountId,
    reference: &str,
    legs: &[String],
) -> Result<Option<Row>> {
    let mut stmt = conn.prepare_cached(
        "SELECT id, body, hidden FROM bookings \
         WHERE account_id = ?1 AND kind = 'flight' AND reference = ?2 AND verified = 1",
    )?;
    let rows = stmt.query_map(params![account_id, reference], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, bool>(2)?,
        ))
    })?;
    for row in rows {
        let (id, body, hidden) = row?;
        let Some(found) = parse(id, &body, hidden) else {
            continue;
        };
        if let mailrs_domain::booking::Kind::Flight(trip) = &found.booking.kind
            && trip.legs.iter().any(|leg| legs.contains(&leg.key()))
        {
            return Ok(Some(found));
        }
    }
    Ok(None)
}

/// Writes `booking`: a new row, or the row `id` when it already exists.
/// `None` when the booking is over the size a row may take.
pub fn save(
    conn: &Connection,
    account_id: AccountId,
    id: Option<i64>,
    booking: &Booking,
) -> Result<Option<i64>> {
    let Some(body) = booking.to_json() else {
        return Ok(None);
    };
    let (starts, ends) = booking.kind.span();
    let before = (!booking.before.is_empty())
        .then(|| serde_json::to_string(&booking.before).ok())
        .flatten();
    let cancelled = match booking.state {
        mailrs_domain::booking::State::Cancelled { on } => Some(on),
        _ => None,
    };
    let values = params![
        booking.state.as_str(),
        booking.source.as_str(),
        booking.verified,
        body,
        before,
        booking.brief().to_json(),
        starts,
        ends,
        booking.version_at,
        cancelled,
    ];
    match id {
        Some(id) => {
            conn.execute(
                "UPDATE bookings SET state = ?1, source = ?2, verified = ?3, body = ?4, before = ?5, \
                 brief = ?6, starts_at = ?7, ends_at = ?8, version_at = ?9, cancelled_at = ?10 \
                 WHERE id = ?11",
                rusqlite::params_from_iter(values.iter().copied().chain([&id as &dyn rusqlite::ToSql])),
            )?;
            Ok(Some(id))
        }
        None => {
            conn.execute(
                "INSERT INTO bookings (state, source, verified, body, before, brief, starts_at, ends_at, \
                 version_at, cancelled_at, account_id, kind, sender, reference) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
                rusqlite::params_from_iter(values.iter().copied().chain([
                    &account_id as &dyn rusqlite::ToSql,
                    &booking.key.tag.as_str(),
                    &booking.key.sender,
                    &booking.key.reference,
                ])),
            )?;
            Ok(Some(conn.last_insert_rowid()))
        }
    }
}

/// Records that `message_id` carried booking `booking_id`, in place `position`.
pub fn link(
    conn: &Connection,
    account_id: AccountId,
    message_id: &str,
    booking_id: i64,
    position: usize,
) -> Result<()> {
    conn.execute(
        "INSERT INTO booking_messages (account_id, message_id, booking_id, position) \
         VALUES (?1, ?2, ?3, ?4) ON CONFLICT DO UPDATE SET position = excluded.position",
        params![account_id, message_id, booking_id, position as i64],
    )?;
    Ok(())
}

/// What the last read of this message found, and how many tries it took.
pub fn outcome(
    conn: &Connection,
    account_id: AccountId,
    message_id: &str,
) -> Result<Option<(String, i64)>> {
    Ok(conn
        .query_row(
            "SELECT outcome, tries FROM booking_reads WHERE account_id = ?1 AND message_id = ?2",
            params![account_id, message_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?)
}

/// Records what a read of this message came to. `skip` and `retry` say
/// nobody has read it yet, so they never replace an outcome that settled it.
pub fn record(
    conn: &Connection,
    account_id: AccountId,
    message_id: &str,
    outcome: &str,
    tries: i64,
    now: EpochMillis,
) -> Result<()> {
    conn.execute(
        "INSERT INTO booking_reads (account_id, message_id, outcome, tries, read_at) \
         VALUES (?1, ?2, ?3, ?4, ?5) ON CONFLICT DO UPDATE SET outcome = excluded.outcome, \
         tries = excluded.tries, read_at = excluded.read_at \
         WHERE excluded.outcome NOT IN ('skip', 'retry') OR outcome IN ('skip', 'retry')",
        params![account_id, message_id, outcome, tries, now],
    )?;
    Ok(())
}

/// Records one outcome for several messages in one go.
pub fn record_many(
    conn: &Connection,
    account_id: AccountId,
    message_ids: &[String],
    outcome: &str,
    now: EpochMillis,
) -> Result<()> {
    for id in message_ids {
        record(conn, account_id, id, outcome, 0, now)?;
    }
    Ok(())
}

/// The newest messages the arrival step marked `ask` that arrived since
/// `since`: mail the assistant may read in the background. Older mail
/// waits for its reader to open it.
pub fn asked(
    conn: &Connection,
    account_id: AccountId,
    since: EpochMillis,
    limit: usize,
) -> Result<Vec<String>> {
    let mut stmt = conn.prepare_cached(
        "SELECT r.message_id FROM booking_reads r \
         JOIN messages m ON m.account_id = r.account_id AND m.id = r.message_id \
         WHERE r.account_id = ?1 AND r.outcome = 'ask' AND m.date >= ?2 \
           AND NOT EXISTS (SELECT 1 FROM message_mailboxes l JOIN mailboxes b ON b.key = l.mailbox \
                           WHERE l.account_id = r.account_id AND l.message_id = r.message_id \
                             AND b.role IN ('junk', 'trash', 'sent', 'drafts')) \
         ORDER BY m.date DESC, m.id DESC LIMIT ?3",
    )?;
    let limit = i64::try_from(limit).unwrap_or(i64::MAX);
    let rows = stmt.query_map(params![account_id, since, limit], |row| row.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// How many messages the assistant has read since `since`, across every
/// account. A model that failed counts, since the question was asked; a
/// body that would not come (`failed` with tries) does not.
pub fn assistant_reads_since(conn: &Connection, since: EpochMillis) -> Result<i64> {
    Ok(conn.query_row(
        "SELECT COUNT(*) FROM booking_reads WHERE read_at >= ?1 \
         AND (outcome IN ('assistant', 'reported') OR (outcome = 'failed' AND tries = 0))",
        params![since],
        |row| row.get(0),
    )?)
}

/// What reporting a card did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reported {
    /// The threads whose rows and pages show the booking.
    pub threads: std::collections::BTreeSet<String>,
    /// No message carries the booking any more, so it is hidden.
    pub hid: bool,
}

/// The reader said the assistant got `booking_id` wrong in `message_id`:
/// the message no longer carries it, the assistant never reads the message
/// again, and the booking hides when no other message carries it.
pub fn report(
    conn: &Connection,
    account_id: AccountId,
    message_id: &str,
    booking_id: i64,
    now: EpochMillis,
) -> Result<Reported> {
    let threads = threads_of(conn, account_id, &[booking_id])?;
    conn.execute(
        "DELETE FROM booking_messages WHERE account_id = ?1 AND message_id = ?2 AND booking_id = ?3",
        params![account_id, message_id, booking_id],
    )?;
    let left: i64 = conn.query_row(
        "SELECT COUNT(*) FROM booking_messages WHERE booking_id = ?1",
        params![booking_id],
        |row| row.get(0),
    )?;
    if left == 0 {
        set_hidden(conn, booking_id, true)?;
    }
    record(conn, account_id, message_id, "reported", 0, now)?;
    Ok(Reported {
        threads,
        hid: left == 0,
    })
}

/// Takes back [`report`]: the message carries the booking again, shown if
/// the report hid it.
pub fn unreport(
    conn: &Connection,
    account_id: AccountId,
    message_id: &str,
    booking_id: i64,
    hid: bool,
    now: EpochMillis,
) -> Result<std::collections::BTreeSet<String>> {
    link(conn, account_id, message_id, booking_id, 0)?;
    if hid {
        set_hidden(conn, booking_id, false)?;
    }
    record(conn, account_id, message_id, "assistant", 0, now)?;
    threads_of(conn, account_id, &[booking_id])
}

/// The threads whose messages carry any of these bookings, which is whose
/// list rows a change to them touches.
pub fn threads_of(
    conn: &Connection,
    account_id: AccountId,
    booking_ids: &[i64],
) -> Result<std::collections::BTreeSet<String>> {
    let mut stmt = conn.prepare_cached(
        "SELECT m.thread_id FROM booking_messages x \
         JOIN messages m ON m.account_id = x.account_id AND m.id = x.message_id \
         WHERE x.account_id = ?1 AND x.booking_id = ?2",
    )?;
    let mut found = std::collections::BTreeSet::new();
    for id in booking_ids {
        for thread in stmt.query_map(params![account_id, id], |row| row.get::<_, String>(0))? {
            found.insert(thread?);
        }
    }
    Ok(found)
}

/// A message that has not been read for bookings yet, with what the store
/// knows of it without a body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub id: String,
    pub from: String,
    pub subject: String,
    pub date: EpochMillis,
    pub has_attachments: bool,
    /// Names of the files, known once the body has been stored.
    pub attachments: Vec<String>,
    pub tries: i64,
}

/// The newest `scan` messages since `since` that sit in no Junk, Trash,
/// Sent or Drafts mailbox and have no finished read.
pub fn candidates(
    conn: &Connection,
    account_id: AccountId,
    since: EpochMillis,
    scan: usize,
) -> Result<Vec<Candidate>> {
    // The scan limit counts messages still to read, so mail the scanner has
    // finished with never crowds out older mail it has not met.
    let mut stmt = conn.prepare_cached(
        "SELECT m.id, COALESCE(m.from_addr, ''), m.subject, m.date, m.has_attachments, \
                COALESCE(r.tries, 0) \
         FROM (SELECT * FROM messages z WHERE z.account_id = ?1 AND z.date >= ?2 \
                 AND NOT EXISTS (SELECT 1 FROM booking_reads f WHERE f.account_id = z.account_id \
                                 AND f.message_id = z.id AND f.outcome <> 'retry') \
                 AND NOT EXISTS (SELECT 1 FROM message_mailboxes l JOIN mailboxes b ON b.key = l.mailbox \
                                 WHERE l.account_id = z.account_id AND l.message_id = z.id \
                                   AND b.role IN ('junk', 'trash', 'sent', 'drafts')) \
               ORDER BY z.date DESC, z.id DESC LIMIT ?3) m \
         LEFT JOIN booking_reads r ON r.account_id = m.account_id AND r.message_id = m.id \
         ORDER BY m.date DESC, m.id DESC",
    )?;
    let scan = i64::try_from(scan).unwrap_or(i64::MAX);
    let rows = stmt.query_map(params![account_id, since, scan], |row| {
        Ok(Candidate {
            id: row.get(0)?,
            from: row.get(1)?,
            subject: row.get(2)?,
            date: row.get(3)?,
            has_attachments: row.get(4)?,
            attachments: vec![],
            tries: row.get(5)?,
        })
    })?;
    let mut found = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    let mut files = conn.prepare_cached(
        "SELECT filename FROM attachments WHERE account_id = ?1 AND message_id = ?2",
    )?;
    for candidate in found.iter_mut().filter(|c| c.has_attachments) {
        candidate.attachments = files
            .query_map(params![account_id, candidate.id], |row| row.get(0))?
            .collect::<rusqlite::Result<_>>()?;
    }
    Ok(found)
}

/// The bookings a message carried, in the order it carried them.
pub fn for_message(conn: &Connection, account_id: AccountId, message_id: &str) -> Result<Vec<Row>> {
    let mut stmt = conn.prepare_cached(
        "SELECT b.id, b.body, b.hidden FROM booking_messages x \
         JOIN bookings b ON b.id = x.booking_id \
         WHERE x.account_id = ?1 AND x.message_id = ?2 ORDER BY x.position",
    )?;
    let rows = stmt.query_map(params![account_id, message_id], |row| {
        Ok((row.get(0)?, row.get::<_, String>(1)?, row.get(2)?))
    })?;
    Ok(rows
        .collect::<rusqlite::Result<Vec<_>>>()?
        .into_iter()
        .filter_map(|(id, body, hidden)| parse(id, &body, hidden))
        .collect())
}

/// The newest message of the thread that carries a booking nobody hid, or
/// `None`: the one message whose booking cards the page shows.
pub fn carrier_in(
    conn: &Connection,
    account_id: AccountId,
    thread_id: &str,
) -> Result<Option<String>> {
    Ok(conn
        .query_row(
            "SELECT m.id FROM messages m \
             WHERE m.account_id = ?1 AND m.thread_id = ?2 AND EXISTS \
               (SELECT 1 FROM booking_messages x JOIN bookings b ON b.id = x.booking_id \
                WHERE x.account_id = m.account_id AND x.message_id = m.id AND b.hidden = 0) \
             ORDER BY m.date DESC, m.id DESC LIMIT 1",
            params![account_id, thread_id],
            |row| row.get(0),
        )
        .optional()?)
}

/// Hides or shows booking `id` everywhere: its cards and its list mark.
pub fn set_hidden(conn: &Connection, id: i64, hidden: bool) -> Result<()> {
    conn.execute(
        "UPDATE bookings SET hidden = ?2 WHERE id = ?1",
        params![id, hidden],
    )?;
    Ok(())
}

/// Fills `synced` of each row from its calendar link.
pub fn with_synced(conn: &Connection, rows: &mut [Row]) -> Result<()> {
    let mut ask =
        conn.prepare_cached("SELECT MAX(synced_at) FROM booking_events WHERE booking_id = ?1")?;
    for row in rows {
        row.synced = ask.query_row(params![row.id], |r| r.get(0))?;
    }
    Ok(())
}

/// What later mails said of each leg of booking `id`, by leg key.
pub fn statuses(conn: &Connection, id: i64) -> Result<Vec<(String, LegStatus)>> {
    let mut ask = conn.prepare_cached(
        "SELECT leg, status FROM leg_status WHERE booking_id = ?1 AND source = 'mail'",
    )?;
    let rows = ask.query_map(params![id], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (leg, json) = row?;
        // A status this build cannot read is skipped, as a body is.
        if let Ok(status) = serde_json::from_str(&json) {
            out.push((leg, status));
        }
    }
    Ok(out)
}

/// Fills `status` of each row.
pub fn with_status(conn: &Connection, rows: &mut [Row]) -> Result<()> {
    for row in rows {
        row.status = statuses(conn, row.id)?;
    }
    Ok(())
}

/// Records what a mail said of leg `leg` of booking `id`.
pub fn set_status(
    conn: &Connection,
    id: i64,
    leg: &str,
    status: &LegStatus,
    now: EpochMillis,
) -> Result<()> {
    let Ok(json) = serde_json::to_string(status) else {
        return Ok(());
    };
    conn.execute(
        "INSERT INTO leg_status (booking_id, leg, source, status, checked_at) \
         VALUES (?1, ?2, 'mail', ?3, ?4) \
         ON CONFLICT (booking_id, leg, source) DO UPDATE SET status = excluded.status, \
         checked_at = excluded.checked_at",
        params![id, leg, json, now],
    )?;
    Ok(())
}

/// One filed event of a booking: the calendar it went on and its UID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filed {
    pub part: String,
    pub calendar: String,
    pub uid: String,
    /// The event's id in the calendar's copy, and the start of its
    /// occurrence there.
    pub event_id: String,
    pub event_start: i64,
}

/// Replaces the calendar link of booking `id` with the events just filed
/// from its version `synced_at`.
pub fn link_events(
    conn: &Connection,
    account_id: AccountId,
    id: i64,
    synced_at: i64,
    filed: &[Filed],
) -> Result<()> {
    // The writer already holds a transaction, which rolls the delete back
    // with a failed insert, so none is started here.
    conn.execute(
        "DELETE FROM booking_events WHERE booking_id = ?1",
        params![id],
    )?;
    for f in filed {
        conn.execute(
            "INSERT INTO booking_events \
             (booking_id, part, account_id, calendar, uid, synced_at, event_id, event_start) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                id,
                f.part,
                account_id,
                f.calendar,
                f.uid,
                synced_at,
                f.event_id,
                f.event_start
            ],
        )?;
    }
    Ok(())
}

/// The events filed for booking `id`, in the order of their parts.
pub fn events_of(conn: &Connection, id: i64) -> Result<Vec<Filed>> {
    let mut ask = conn.prepare_cached(
        "SELECT part, calendar, uid, event_id, event_start FROM booking_events WHERE booking_id = ?1 ORDER BY rowid",
    )?;
    let found = ask
        .query_map(params![id], |r| {
            Ok(Filed {
                part: r.get(0)?,
                calendar: r.get(1)?,
                uid: r.get(2)?,
                event_id: r.get(3)?,
                event_start: r.get(4)?,
            })
        })?
        .collect::<std::result::Result<_, _>>()?;
    Ok(found)
}

/// Forgets the calendar link of booking `id`.
pub fn unlink_events(conn: &Connection, id: i64) -> Result<()> {
    conn.execute(
        "DELETE FROM booking_events WHERE booking_id = ?1",
        params![id],
    )?;
    Ok(())
}

/// One booking by its row id.
pub fn get(conn: &Connection, id: i64) -> Result<Option<Row>> {
    let found: Option<(String, bool)> = conn
        .query_row(
            "SELECT body, hidden FROM bookings WHERE id = ?1",
            params![id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    Ok(found.and_then(|(body, hidden)| parse(id, &body, hidden)))
}

/// The list's mark of a thread: the brief of its newest booking.
pub fn brief_of(json: &str) -> Option<Box<Brief>> {
    serde_json::from_str(json).ok().map(Box::new)
}

/// Drops bookings 90 days past their end, and the read records of
/// messages that are gone. A booking's message links go with it, and stay
/// until it goes, so a later mail can still find it.
pub fn prune(conn: &Connection, now: EpochMillis) -> Result<()> {
    conn.execute(
        "DELETE FROM bookings WHERE COALESCE(ends_at, version_at) < ?1",
        params![now - KEEP_FOR],
    )?;
    // A booking no message of the store carries any more has no row to
    // show it on, and its links go with it.
    conn.execute(
        "DELETE FROM bookings WHERE NOT EXISTS \
         (SELECT 1 FROM booking_messages x JOIN messages m \
            ON m.account_id = x.account_id AND m.id = x.message_id \
          WHERE x.booking_id = bookings.id)",
        [],
    )?;
    // A read is kept as long as the scan can reach the message, and while
    // its message is there.
    conn.execute(
        "DELETE FROM booking_reads WHERE read_at < ?1 OR NOT EXISTS \
         (SELECT 1 FROM messages m WHERE m.account_id = booking_reads.account_id \
          AND m.id = booking_reads.message_id)",
        params![now - READ_KEPT],
    )?;
    Ok(())
}

/// Every kind the store holds, for tests and counts.
pub fn count(conn: &Connection, account_id: AccountId, tag: Tag) -> Result<i64> {
    Ok(conn.query_row(
        "SELECT COUNT(*) FROM bookings WHERE account_id = ?1 AND kind = ?2",
        params![account_id, tag.as_str()],
        |row| row.get(0),
    )?)
}
