//! Where an Exchange account's mail lives: its EWS address and the user name
//! the server took at the last sign-in. The password is in the keyring and
//! never here.

use mailrs_domain::AccountId;
use rusqlite::{Connection, OptionalExtension, params};

use crate::Result;

/// An Exchange account's row. Its `Debug` leaves the user name out, which is
/// often a domain account.
#[derive(Clone, PartialEq, Eq)]
pub struct EwsSaved {
    /// `https://mail.example.com/EWS/Exchange.asmx`.
    pub url: String,
    /// As it was sent: `DOMAIN\user`, `user@domain` or a bare name.
    pub user_name: String,
}

impl std::fmt::Debug for EwsSaved {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EwsSaved")
            .field("url", &self.url)
            .field("user_name", &"<hidden>")
            .finish()
    }
}

pub fn save(conn: &Connection, account_id: AccountId, saved: &EwsSaved) -> Result<()> {
    conn.execute(
        "INSERT INTO ews_accounts (account_id, url, user_name) VALUES (?1, ?2, ?3) \
         ON CONFLICT (account_id) DO UPDATE SET url = excluded.url, user_name = excluded.user_name",
        params![account_id, saved.url, saved.user_name],
    )?;
    Ok(())
}

pub fn load(conn: &Connection, account_id: AccountId) -> Result<Option<EwsSaved>> {
    Ok(conn
        .query_row(
            "SELECT url, user_name FROM ews_accounts WHERE account_id = ?1",
            params![account_id],
            |row| {
                Ok(EwsSaved {
                    url: row.get(0)?,
                    user_name: row.get(1)?,
                })
            },
        )
        .optional()?)
}
