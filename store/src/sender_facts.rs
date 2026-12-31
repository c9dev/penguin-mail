//! What the store holds about the senders of one thread, for the sender
//! warnings. It reads the tables a count of the mail fills and pruning
//! leaves alone. Addresses, names and domains are looked up by index; the
//! address books are small and read whole where a name or a book's domain
//! is asked.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};

use mailrs_domain::alike::{Domain, ONE_EDIT_LENGTH, labels_alike, name_key};
use mailrs_domain::security::Security;
use mailrs_domain::{AccountId, EpochMillis};
use rusqlite::{Connection, OptionalExtension, params};

use crate::Result;

/// Namesakes read for one name. The first is shown; the rest only say
/// whether one of them shares the sender's domain.
const NAMESAKES: usize = 20;

/// One received message to ask about.
pub struct Asked<'a> {
    pub message_id: &'a str,
    /// In lower case.
    pub email: &'a str,
    pub name: Option<&'a str>,
    pub date: EpochMillis,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Facts {
    pub security: Option<Security>,
    /// An address written to, held in a contact list, or marked known.
    pub trusted: bool,
    /// The sender's domain is written to or in a contact list.
    pub domain_known: bool,
    pub domain_written: bool,
    /// Domains written to and heard from that the sender's may imitate.
    pub imitable: Vec<String>,
    /// Addresses of known people with the sender's name, the most recently
    /// seen first.
    pub namesakes: Vec<String>,
    /// When the address first wrote, if before this message, read only when
    /// there are namesakes.
    pub first_seen: Option<EpochMillis>,
    /// Whether the store can have seen all of the person's mail: every
    /// account with mail keeps all of it and has listed it once. Read only when there
    /// are namesakes.
    pub whole_history: bool,
}

/// The facts for each of `asked`, in order. While the correspondents are
/// being counted nobody can say who is known, so every sender reads as
/// trusted and only what the message's own headers say is left.
pub fn of_thread(
    conn: &Connection,
    account_id: AccountId,
    asked: &[Asked<'_>],
) -> Result<Vec<Facts>> {
    let counting = crate::contacts::counting(conn)?;
    let mut book = None;
    // A long thread repeats its senders.
    let mut read: HashMap<(&str, Option<&str>), Read> = HashMap::new();
    let mut security =
        conn.prepare_cached("SELECT security FROM messages WHERE account_id = ?1 AND id = ?2")?;
    asked
        .iter()
        .map(|one| {
            let security = security
                .query_row(params![account_id, one.message_id], |row| {
                    row.get::<_, Option<u8>>(0)
                })
                .optional()?
                .flatten()
                .map(Security::from_bits);
            if counting {
                return Ok(Facts {
                    security,
                    trusted: true,
                    ..Facts::default()
                });
            }
            let (facts, earliest) = match read.entry((one.email, one.name)) {
                Entry::Occupied(kept) => kept.into_mut(),
                Entry::Vacant(unread) => {
                    unread.insert(facts(conn, one.email, one.name, &mut book)?)
                }
            };
            Ok(Facts {
                security,
                first_seen: earliest.filter(|earliest| *earliest < one.date),
                ..facts.clone()
            })
        })
        .collect()
}

/// What holds of one sender whatever the message, and the date of the
/// earliest stored message from the address.
type Read = (Facts, Option<EpochMillis>);

fn facts(
    conn: &Connection,
    email: &str,
    name: Option<&str>,
    book: &mut Option<Vec<(String, String)>>,
) -> Result<Read> {
    // A domain is read as written, capitals and all; the tables are asked in
    // lower case.
    let shown = email;
    let email = &shown.to_lowercase();
    let trusted = exists(
        conn,
        "SELECT 1 FROM sender_history WHERE address = ?1 AND written \
         UNION ALL SELECT 1 FROM contact_addresses WHERE email = ?1 \
         UNION ALL SELECT 1 FROM known_senders WHERE address = ?1",
        email,
    )?;
    let mut facts = Facts {
        trusted,
        ..Facts::default()
    };
    if let Some(from) = Domain::of(shown) {
        facts.domain_written = exists(
            conn,
            "SELECT 1 FROM sender_domains WHERE domain = ?1 AND written",
            from.name(),
        )?;
        facts.domain_known = facts.domain_written
            || exists(
                conn,
                "SELECT 1 FROM contact_addresses \
                 WHERE lower(substr(email, -length(?1) - 1)) IN ('@' || ?1, '.' || ?1)",
                from.name(),
            )?;
        if !trusted && !facts.domain_known {
            facts.imitable = imitable(conn, &from)?;
        }
    }
    if trusted {
        return Ok((facts, None));
    }
    if let Some(key) = name.and_then(name_key) {
        facts.namesakes = namesakes(conn, &key, email, book)?;
    }
    let mut earliest = None;
    if !facts.namesakes.is_empty() {
        // The count may be a few messages behind, so the mail is asked too.
        earliest = conn
            .prepare_cached(
                "SELECT min(date) FROM (\
                 SELECT min(first_received) AS date FROM sender_history WHERE address = ?1 \
                 UNION ALL SELECT min(date) FROM messages INDEXED BY messages_by_sender \
                 WHERE lower(from_addr) = ?1)",
            )?
            .query_row([email], |row| row.get(0))?;
        facts.whole_history = conn
            .prepare_cached(
                "SELECT NOT EXISTS (SELECT 1 FROM accounts \
                 WHERE provider NOT IN ('caldav', 'feeds', 'local') AND (window_days IS NULL \
                 OR window_days > 0 OR NOT backfill_done OR sync_state IS NULL))",
            )?
            .query_row([], |row| row.get(0))?;
    }
    Ok((facts, earliest))
}

fn exists(conn: &Connection, sql: &str, value: &str) -> Result<bool> {
    Ok(conn.prepare_cached(sql)?.exists([value])?)
}

/// The domains written to and heard from whose labels pass for `from`'s.
fn imitable(conn: &Connection, from: &Domain) -> Result<Vec<String>> {
    let skeleton = from.skeleton_label();
    let length = skeleton.chars().count() as i64;
    // The same skeleton, then those one slip away.
    let mut same = conn.prepare_cached(
        "SELECT domain, skeleton, length FROM sender_domains \
         WHERE suffix = ?1 AND skeleton = ?2",
    )?;
    let mut near = conn.prepare_cached(
        "SELECT domain, skeleton, length FROM sender_domains \
         WHERE suffix = ?1 AND skeleton_length BETWEEN ?2 AND ?3 AND length >= ?4",
    )?;
    let mut both = conn.prepare_cached(
        "SELECT max(written) AND max(received) FROM sender_domains WHERE domain = ?1",
    )?;
    let mut found: Vec<String> = Vec::new();
    let suffix = from.skeleton_suffix();
    for mut rows in [
        same.query(params![suffix, skeleton])?,
        near.query(params![
            suffix,
            length - 1,
            length + 1,
            ONE_EDIT_LENGTH as i64
        ])?,
    ] {
        while let Some(row) = rows.next()? {
            let theirs = row.get_ref(1)?.as_str().unwrap_or_default();
            if !labels_alike(skeleton, theirs, row.get::<_, i64>(2)? as usize) {
                continue;
            }
            let domain: String = row.get(0)?;
            if !found.contains(&domain) && both.query_row([&domain], |row| row.get(0))? {
                found.push(domain);
            }
        }
    }
    Ok(found)
}

fn namesakes(
    conn: &Connection,
    key: &str,
    sender: &str,
    book: &mut Option<Vec<(String, String)>>,
) -> Result<Vec<String>> {
    let mut found: Vec<String> = conn
        .prepare_cached(
            "SELECT email FROM sender_history WHERE name_key = ?1 AND written \
             AND address <> ?2 ORDER BY last_seen DESC LIMIT ?3",
        )?
        .query_map(params![key, sender, NAMESAKES as i64], |row| row.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    if book.is_none() {
        let mut read = conn.prepare_cached(
            "SELECT c.name, a.email FROM contacts c JOIN contact_addresses a \
             ON a.account_id = c.account_id AND a.resource = c.resource \
             WHERE c.name IS NOT NULL ORDER BY a.rank, a.email",
        )?;
        let rows = read
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        *book = Some(
            rows.into_iter()
                .filter_map(|(name, email)| Some((name_key(&name)?, email)))
                .collect(),
        );
    }
    // One address can be written from two accounts.
    let mut seen: HashSet<String> = HashSet::new();
    found.retain(|email| seen.insert(email.to_lowercase()));
    for (_, email) in book.iter().flatten().filter(|(k, _)| k == key) {
        if found.len() < NAMESAKES && email != sender && seen.insert(email.to_lowercase()) {
            found.push(email.clone());
        }
    }
    Ok(found)
}

/// The most recently seen address written to at `domain`, to show as the
/// one an imitation passes for.
pub fn recent_address(conn: &Connection, domain: &str) -> Result<Option<String>> {
    Ok(conn
        .prepare_cached(
            "SELECT email FROM sender_history WHERE domain = ?1 AND written \
             ORDER BY last_seen DESC LIMIT 1",
        )?
        .query_row([domain], |row| row.get(0))
        .optional()?)
}

#[cfg(test)]
mod tests;
