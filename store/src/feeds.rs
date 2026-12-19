//! Calendars subscribed to by link. A subscription is a calendar on the
//! holder account ([`Provider::Feeds`]) with a row here that keeps its
//! link and what the last fetch left: the validators the next one sends,
//! when it ran, and why it failed. The events are stored as any
//! calendar's are.

use std::collections::HashMap;

use mailrs_domain::calendar::{Access, Calendar};
use mailrs_domain::{Account, AccountId, EpochMillis, Provider};
use rusqlite::{Connection, OptionalExtension, params};

use crate::Result;
use crate::accounts;
use crate::calendar_list::add_calendar;

/// The holder's name in the column accounts keep an address in. Nothing
/// reads it as an address or shows it.
const HOLDER: &str = "penguin-mail:calendar-links";

/// What the store keeps of one subscription.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Feed {
    pub calendar: String,
    /// The link as the person typed it.
    pub url: String,
    /// The person chose the calendar's name, so the feed's own never
    /// replaces it.
    pub named: bool,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub fetched_at: Option<EpochMillis>,
    /// How often the feed asks to be read, in seconds. Unset until a fetch
    /// reads it.
    pub interval: Option<i64>,
    /// Why the last fetch failed; `None` after one that worked.
    pub error: Option<String>,
}

/// The holder of subscriptions: found, or added when there is none.
pub fn holder(conn: &Connection, now: EpochMillis) -> Result<Account> {
    if let Some(found) = accounts::account_by_email(conn, HOLDER)? {
        return Ok(found);
    }
    conn.execute(
        "INSERT INTO accounts (email, added_at, provider) VALUES (?1, ?2, ?3)",
        params![HOLDER, now, Provider::Feeds.as_str()],
    )?;
    let id = conn.last_insert_rowid();
    Ok(accounts::account(conn, id)?.expect("the holder was just added"))
}

/// Subscribes the holder to `url` as calendar `id` named `name`. A link
/// the holder already has keeps its row, and its calendar's id is the
/// answer.
pub fn add(
    conn: &Connection,
    account_id: AccountId,
    id: &str,
    name: &str,
    named: bool,
    url: &str,
) -> Result<String> {
    if let Some(held) = conn
        .query_row(
            "SELECT calendar FROM feeds WHERE account_id = ?1 AND url = ?2",
            params![account_id, url],
            |row| row.get(0),
        )
        .optional()?
    {
        return Ok(held);
    }
    let calendar = Calendar {
        id: id.to_string(),
        name: name.to_string(),
        color: COLOR.into(),
        access: Access::Feed,
        shown: true,
        ..Calendar::default()
    };
    add_calendar(conn, account_id, &calendar)?;
    conn.execute(
        "INSERT INTO feeds (account_id, calendar, url, named) VALUES (?1, ?2, ?3, ?4)",
        params![account_id, id, url, named],
    )?;
    Ok(id.to_string())
}

/// The colour a subscription shows in until the person picks one.
pub const COLOR: &str = "#9e69af";

const COLUMNS: &str =
    "calendar, url, named, etag, last_modified, fetched_at, interval_secs, error";

fn read(row: &rusqlite::Row<'_>) -> rusqlite::Result<Feed> {
    Ok(Feed {
        calendar: row.get(0)?,
        url: row.get(1)?,
        named: row.get(2)?,
        etag: row.get(3)?,
        last_modified: row.get(4)?,
        fetched_at: row.get(5)?,
        interval: row.get(6)?,
        error: row.get(7)?,
    })
}

pub fn get(conn: &Connection, account_id: AccountId, calendar: &str) -> Result<Option<Feed>> {
    Ok(conn
        .query_row(
            &format!("SELECT {COLUMNS} FROM feeds WHERE account_id = ?1 AND calendar = ?2"),
            params![account_id, calendar],
            read,
        )
        .optional()?)
}

pub fn list(conn: &Connection, account_id: AccountId) -> Result<Vec<Feed>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {COLUMNS} FROM feeds WHERE account_id = ?1 ORDER BY calendar"
    ))?;
    let rows = stmt.query_map(params![account_id], read)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// What a fetch left.
pub struct Fetched<'a> {
    pub etag: Option<&'a str>,
    pub last_modified: Option<&'a str>,
    pub interval: i64,
    /// The feed's own name for its calendar and its zone, when the fetch
    /// read a body.
    pub name: Option<&'a str>,
    pub zone: Option<&'a str>,
}

/// Records a fetch that worked, at `now`. The feed's name replaces the
/// calendar's unless the person named it.
pub fn fetched(
    conn: &Connection,
    account_id: AccountId,
    calendar: &str,
    now: EpochMillis,
    got: &Fetched<'_>,
) -> Result<()> {
    conn.execute(
        "UPDATE feeds SET etag = ?3, last_modified = ?4, fetched_at = ?5, interval_secs = ?6, error = NULL \
         WHERE account_id = ?1 AND calendar = ?2",
        params![account_id, calendar, got.etag, got.last_modified, now, got.interval],
    )?;
    if let Some(name) = got.name.filter(|n| !n.trim().is_empty()) {
        conn.execute(
            "UPDATE calendars SET name = ?3 WHERE account_id = ?1 AND id = ?2 \
             AND EXISTS (SELECT 1 FROM feeds WHERE account_id = ?1 AND calendar = ?2 AND named = 0)",
            params![account_id, calendar, name.trim()],
        )?;
    }
    if let Some(zone) = got.zone {
        conn.execute(
            "UPDATE calendars SET zone = ?3 WHERE account_id = ?1 AND id = ?2",
            params![account_id, calendar, zone],
        )?;
    }
    Ok(())
}

/// Records a fetch that failed, keeping the events the copy holds. The
/// time moves, so the next try waits its turn like a read that worked.
pub fn failed(
    conn: &Connection,
    account_id: AccountId,
    calendar: &str,
    now: EpochMillis,
    why: &str,
) -> Result<()> {
    conn.execute(
        "UPDATE feeds SET fetched_at = ?3, error = ?4 WHERE account_id = ?1 AND calendar = ?2",
        params![account_id, calendar, now, why],
    )?;
    Ok(())
}

/// Makes the next read fetch `calendar` whatever its interval says, and
/// whatever it validated before.
pub fn forget(conn: &Connection, account_id: AccountId, calendar: &str) -> Result<()> {
    conn.execute(
        "UPDATE feeds SET fetched_at = NULL, etag = NULL, last_modified = NULL \
         WHERE account_id = ?1 AND calendar = ?2",
        params![account_id, calendar],
    )?;
    Ok(())
}

/// Why each subscription's last fetch failed, by calendar.
pub fn errors(conn: &Connection, account_id: AccountId) -> Result<HashMap<String, String>> {
    Ok(list(conn, account_id)?
        .into_iter()
        .filter_map(|feed| Some((feed.calendar, feed.error?)))
        .collect())
}

/// The ids of every event the copy holds on `calendar`, changed
/// occurrences too.
pub fn event_ids(conn: &Connection, account_id: AccountId, calendar: &str) -> Result<Vec<String>> {
    let mut stmt =
        conn.prepare("SELECT id FROM events WHERE account_id = ?1 AND calendar = ?2")?;
    let rows = stmt.query_map(params![account_id, calendar], |row| row.get(0))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Keeps the calendar's name against the feed's own.
pub fn keep_name(conn: &Connection, account_id: AccountId, calendar: &str) -> Result<()> {
    conn.execute(
        "UPDATE feeds SET named = 1 WHERE account_id = ?1 AND calendar = ?2",
        params![account_id, calendar],
    )?;
    Ok(())
}
