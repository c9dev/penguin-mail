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
use crate::calendar::{RESUME, SWITCHED_ON};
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

/// The subscriptions that copy a Google calendar an account shows itself,
/// each with how far back the account's own calendar goes.
#[derive(Default)]
pub(crate) struct Copies(HashMap<(AccountId, String), EpochMillis>);

impl Copies {
    /// Whether `calendar` is a copy whose event ending at `end` the
    /// account's own calendar holds too, so it would show twice.
    pub(crate) fn hold(&self, account_id: AccountId, calendar: &str, end: EpochMillis) -> bool {
        // Most people have no copies, and then no key is made.
        !self.0.is_empty()
            && self
                .0
                .get(&(account_id, calendar.to_string()))
                .is_some_and(|reach| end > *reach)
    }
}

/// How much older than the link's last read the account's may be. One
/// that stopped reading, as after its sign-in ran out, has no
/// new events, and the link has.
const STALE: EpochMillis = 24 * 60 * 60 * 1000;

/// Finds the [`Copies`] of what `accounts` show. The account's calendar
/// counts only once it was read whole, and never when it gives busy times
/// alone, so no event goes missing.
pub(crate) fn copies(conn: &Connection, accounts: &[AccountId]) -> Result<Copies> {
    let mut links = conn
        .prepare_cached("SELECT account_id, calendar, url, COALESCE(fetched_at, 0) FROM feeds")?;
    let links = links
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })?
        .collect::<rusqlite::Result<Vec<(AccountId, String, String, EpochMillis)>>>()?;
    let mut own = conn.prepare_cached(&format!(
        "SELECT c.account_id, c.reaches_back FROM calendars c \
         WHERE lower(c.id) = lower(?1) {SWITCHED_ON} AND c.shown = 1 AND c.access <> ?2 \
         AND c.sync_token IS NOT NULL AND substr(c.sync_token, 1, length(?3)) <> ?3 \
         AND c.synced_at >= ?4 AND c.reaches_back IS NOT NULL",
    ))?;
    let mut copies = Copies::default();
    for (holder, calendar, url, fetched) in links {
        let Some(id) = google_calendar(&url) else {
            continue;
        };
        let held = own
            .query_map(
                params![id, Access::FreeBusy.as_str(), RESUME, fetched - STALE],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )?
            .collect::<rusqlite::Result<Vec<(AccountId, EpochMillis)>>>()?;
        let reach = held
            .iter()
            .filter(|(account, _)| accounts.contains(account));
        if let Some(reach) = reach.map(|(_, reach)| *reach).min() {
            copies.0.insert((holder, calendar), reach);
        }
    }
    Ok(copies)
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
    use mailrs_domain::calendar::{Event, Guest};

    use super::*;
    use crate::calendar::{
        CalendarScope, occurrences, save_calendars, save_events, search, set_reach, set_shown,
        set_token, waiting, with_uid,
    };

    const LINK: &str =
        "https://calendar.google.com/calendar/ical/Ann%40example.com/private-0/basic.ics";
    const ANN: &str = "ann@example.com";
    const HOUR: i64 = 3_600_000;

    fn lunch(calendar: &str) -> Event {
        Event {
            calendar: calendar.into(),
            id: "lunch".into(),
            uid: "lunch".into(),
            title: "Lunch".into(),
            start: HOUR,
            end: 2 * HOUR,
            ..Event::default()
        }
    }

    /// Ann's account with her calendar read whole, and a link to the same
    /// calendar. Each holds the same lunch.
    fn both(access: Access) -> (Connection, AccountId, AccountId) {
        let conn = crate::open_in_memory().unwrap();
        let account = accounts::insert_account(&conn, ANN, 0).unwrap();
        let own = Calendar {
            id: ANN.into(),
            shown: true,
            access,
            ..Calendar::default()
        };
        save_calendars(&conn, account, &[own]).unwrap();
        save_events(&conn, account, &[lunch(ANN)], 0).unwrap();
        set_token(&conn, account, ANN, Some("t1"), 0).unwrap();
        set_reach(&conn, account, ANN, 0).unwrap();
        let links = holder(&conn, 0).unwrap().id;
        add(&conn, links, "ann", "Ann", false, LINK).unwrap();
        save_events(&conn, links, &[lunch("ann")], 0).unwrap();
        (conn, account, links)
    }

    /// Who the lunches on screen come from. Search must agree.
    fn lunches(conn: &Connection, accounts: &[AccountId]) -> Vec<AccountId> {
        let shown = CalendarScope::Shown;
        let holders = |found: Vec<mailrs_domain::calendar::Occurrence>| {
            let mut ids: Vec<_> = found.iter().map(|o| o.account_id).collect();
            ids.sort();
            ids
        };
        let drawn = holders(occurrences(conn, accounts, 0, 9 * HOUR, shown).unwrap());
        let found = holders(search(conn, accounts, "lunch", 0, shown, 9).unwrap());
        assert_eq!(drawn, found);
        drawn
    }

    #[test]
    fn a_link_to_a_calendar_the_account_shows_draws_nothing_twice() {
        let (conn, account, links) = both(Access::Owner);
        assert_eq!(lunches(&conn, &[account, links]), [account]);
        assert_eq!(
            lunches(&conn, &[links]),
            [links],
            "the account is not asked for"
        );
    }

    #[test]
    fn the_link_shows_whenever_the_accounts_calendar_does_not() {
        let (conn, account, links) = both(Access::Owner);
        let all = [account, links];
        set_shown(&conn, account, ANN, false).unwrap();
        assert_eq!(lunches(&conn, &all), [links], "unticked");
        set_shown(&conn, account, ANN, true).unwrap();
        for unread in [None, Some(format!("{RESUME}x"))] {
            set_token(&conn, account, ANN, unread.as_deref(), 0).unwrap();
            assert_eq!(lunches(&conn, &all), [account, links], "not read whole");
        }
        save_calendars(&conn, account, &[]).unwrap();
        assert_eq!(lunches(&conn, &all), [links], "gone");
    }

    #[test]
    fn a_calendar_the_account_stopped_reading_gives_way_to_the_link() {
        let (conn, account, links) = both(Access::Owner);
        let fetch = |at: EpochMillis| {
            conn.execute("UPDATE feeds SET fetched_at = ?1", params![at])
                .unwrap();
        };
        fetch(STALE);
        assert_eq!(lunches(&conn, &[account, links]), [account]);
        fetch(STALE + 1);
        assert_eq!(lunches(&conn, &[account, links]), [account, links]);
    }

    #[test]
    fn a_calendar_switched_off_shows_nothing_and_gives_way_to_the_link() {
        let (conn, account, links) = both(Access::Owner);
        let all = [account, links];
        let mut invitation = lunch(ANN);
        invitation.guests = vec![Guest {
            email: ANN.into(),
            me: true,
            ..Guest::default()
        }];
        save_events(&conn, account, &[invitation], 0).unwrap();
        let unanswered = || waiting(&conn, &all, 0, 9).unwrap().len();
        assert_eq!(unanswered(), 1);

        accounts::set_calendar_off(&conn, account, true).unwrap();
        assert_eq!(unanswered(), 0);
        assert_eq!(lunches(&conn, &all), [links]);
        for scope in [CalendarScope::All, CalendarScope::Owned] {
            let own = occurrences(&conn, &[account], 0, 9 * HOUR, scope).unwrap();
            assert!(own.is_empty(), "{scope:?}");
        }
        let named = with_uid(&conn, account, "lunch", 0, 9 * HOUR).unwrap();
        assert!(named.is_empty());

        accounts::set_calendar_off(&conn, account, false).unwrap();
        assert_eq!(lunches(&conn, &all), [account], "its events were kept");
    }

    #[test]
    fn the_link_keeps_what_is_older_than_the_accounts_calendar() {
        let (conn, account, links) = both(Access::Owner);
        set_reach(&conn, account, ANN, 2 * HOUR).unwrap();
        assert_eq!(lunches(&conn, &[account, links]), [account, links]);
        set_reach(&conn, account, ANN, 2 * HOUR - 1).unwrap();
        assert_eq!(lunches(&conn, &[account, links]), [account]);
    }

    #[test]
    fn a_read_of_every_calendar_keeps_the_link() {
        let (conn, account, links) = both(Access::Owner);
        let all = [account, links];
        let found = occurrences(&conn, &all, 0, 9 * HOUR, CalendarScope::All).unwrap();
        assert_eq!(found.len(), 2);
    }

    #[test]
    fn busy_times_alone_do_not_replace_a_link() {
        let (conn, account, links) = both(Access::FreeBusy);
        assert_eq!(lunches(&conn, &[account, links]), [account, links]);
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
