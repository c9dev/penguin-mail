//! Addresses the person pressed I Know This Address for. One address each,
//! never its domain. Like the image list, it belongs to the person rather
//! than to one account.

use mailrs_domain::EpochMillis;
use rusqlite::{Connection, params};

use crate::Result;

pub fn add(conn: &Connection, address: &str, now: EpochMillis) -> Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO known_senders (address, added_at) VALUES (?1, ?2)",
        params![address.trim().to_lowercase(), now],
    )?;
    Ok(())
}

pub fn forget(conn: &Connection, address: &str) -> Result<()> {
    conn.execute(
        "DELETE FROM known_senders WHERE address = ?1",
        params![address.trim().to_lowercase()],
    )?;
    Ok(())
}
