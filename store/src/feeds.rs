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
use crate::calendar::set_shown;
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

/// Unticks each subscription that is a copy of Google's calendar `id`, for
/// when the account's own calendar arrives: both would show every event
/// twice. The person can tick it again.
pub(crate) fn hide_copies(conn: &Connection, id: &str) -> Result<()> {
    let mut stmt = conn.prepare("SELECT account_id, calendar, url FROM feeds")?;
    let feeds = stmt
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
        .collect::<rusqlite::Result<Vec<(AccountId, String, String)>>>()?;
    for (account_id, calendar, url) in feeds {
        if google_calendar(&url).is_some_and(|copied| copied.eq_ignore_ascii_case(id)) {
            set_shown(conn, account_id, &calendar, false)?;
        }
    }
    Ok(())
}

/// The id of the calendar a Google iCal link reads, as in
/// `https://calendar.google.com/calendar/ical/ann%40example.com/private-…/basic.ics`.
fn google_calendar(url: &str) -> Option<String> {
    let (_, rest) = url.split_once("://calendar.google.com/calendar/ical/")?;
    let (id, _) = rest.split_once('/')?;
    // An id is an address, or holds a `#` for a holiday calendar.
    Some(id.replace("%40", "@").replace("%23", "#"))
}

/// The colour a subscription shows in until the person picks one.
pub const COLOR: &str = "#9e69af";

const COLUMNS: &str = "calendar, url, named, etag, last_modified, fetched_at, interval_secs, error";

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
    let mut stmt = conn.prepare("SELECT id FROM events WHERE account_id = ?1 AND calendar = ?2")?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calendar::{calendars, save_calendars};

    const LINK: &str =
        "https://calendar.google.com/calendar/ical/Ann%40example.com/private-0/basic.ics";

    fn google(id: &str) -> Calendar {
        Calendar {
            id: id.into(),
            name: id.into(),
            shown: true,
            ..Calendar::default()
        }
    }

    /// An account beside links to Ann's calendar and to Ben's.
    fn linked() -> (Connection, AccountId, AccountId) {
        let conn = crate::open_in_memory().unwrap();
        let account = accounts::insert_account(&conn, "ann@example.com", 0).unwrap();
        let links = holder(&conn, 0).unwrap().id;
        add(&conn, links, "ann", "Ann", false, LINK).unwrap();
        let ben = LINK.replace("Ann", "ben");
        add(&conn, links, "ben", "Ben", false, &ben).unwrap();
        (conn, account, links)
    }

    fn ticked(conn: &Connection, account: AccountId) -> Vec<String> {
        let all = calendars(conn, account).unwrap();
        all.into_iter().filter(|c| c.shown).map(|c| c.id).collect()
    }

    #[test]
    fn the_accounts_own_calendar_unticks_its_link_once() {
        let (conn, account, links) = linked();
        let own = [google("ann@example.com")];
        save_calendars(&conn, account, &own).unwrap();
        assert_eq!(ticked(&conn, links), ["ben"]);
        assert_eq!(ticked(&conn, account), ["ann@example.com"]);

        set_shown(&conn, links, "ann", true).unwrap();
        save_calendars(&conn, account, &own).unwrap();
        assert_eq!(ticked(&conn, links), ["ann", "ben"], "ticked again by hand");
    }

    #[test]
    fn a_calendar_that_arrives_unticked_leaves_its_link_showing() {
        let (conn, account, links) = linked();
        let unticked = Calendar {
            shown: false,
            ..google("ann@example.com")
        };
        save_calendars(&conn, account, &[unticked]).unwrap();
        assert_eq!(ticked(&conn, links), ["ann", "ben"]);
    }

    #[test]
    fn only_a_google_ical_link_names_a_calendar() {
        let holidays = "webcal://calendar.google.com/calendar/ical/en.pt%23holiday%40group.v.calendar.google.com/public/basic.ics";
        assert_eq!(
            google_calendar(holidays).as_deref(),
            Some("en.pt#holiday@group.v.calendar.google.com")
        );
        assert_eq!(
            google_calendar("https://example.com/ann%40example.com/basic.ics"),
            None
        );
    }
}
