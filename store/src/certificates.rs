//! Server certificates the person accepted, per account. Each row is one
//! exact certificate for one host and port, as the SHA-256 of its DER in
//! 64 hex digits. A pin is not a secret, so it sits with the account and
//! goes with it when the account is deleted.

use mailrs_domain::AccountId;
use rusqlite::{Connection, params};

use crate::Result;

/// One accepted certificate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saved {
    pub host: String,
    pub port: u16,
    pub sha256: String,
}

/// Keeps `saved` for `account_id`. A new certificate for a host and port
/// replaces the one accepted before.
pub fn save(conn: &Connection, account_id: AccountId, saved: &Saved) -> Result<()> {
    conn.execute(
        "INSERT INTO account_certificates (account_id, host, port, sha256) \
         VALUES (?1, ?2, ?3, ?4) \
         ON CONFLICT (account_id, host, port) DO UPDATE SET sha256 = excluded.sha256",
        params![account_id, saved.host, saved.port, saved.sha256],
    )?;
    Ok(())
}

/// Every accepted certificate of every account, for the connections to
/// check against.
pub fn all(conn: &Connection) -> Result<Vec<(AccountId, Saved)>> {
    let mut stmt =
        conn.prepare("SELECT account_id, host, port, sha256 FROM account_certificates")?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get(0)?,
            Saved {
                host: row.get(1)?,
                port: row.get(2)?,
                sha256: row.get(3)?,
            },
        ))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}
