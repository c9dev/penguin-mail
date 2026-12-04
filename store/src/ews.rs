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

#[cfg(test)]
mod tests {
    use mailrs_domain::Provider;

    use super::*;
    use crate::{accounts, open_in_memory};

    #[test]
    fn an_exchange_account_keeps_its_address_and_user_name() {
        let conn = open_in_memory().unwrap();
        let id = accounts::insert_ews_account(&conn, "me@corp.example", 0)
            .unwrap()
            .unwrap();
        assert_eq!(load(&conn, id).unwrap(), None);
        let saved = EwsSaved {
            url: "https://mail.corp.example/EWS/Exchange.asmx".into(),
            user_name: "CORP\\me".into(),
        };
        save(&conn, id, &saved).unwrap();
        assert_eq!(load(&conn, id).unwrap(), Some(saved));
        let again = EwsSaved {
            url: "https://mail2.corp.example/EWS/Exchange.asmx".into(),
            user_name: "me@corp.example".into(),
        };
        save(&conn, id, &again).unwrap();
        assert_eq!(load(&conn, id).unwrap(), Some(again));
        let account = accounts::account_by_email(&conn, "me@corp.example")
            .unwrap()
            .unwrap();
        assert_eq!(account.provider, Provider::Ews);
        assert_eq!(account.provider_name(), "Exchange");
    }

    #[test]
    fn adding_the_same_address_finds_the_account_and_another_provider_keeps_it() {
        let conn = open_in_memory().unwrap();
        let id = accounts::insert_ews_account(&conn, "me@corp.example", 0)
            .unwrap()
            .unwrap();
        assert_eq!(
            accounts::insert_ews_account(&conn, "me@corp.example", 1).unwrap(),
            Some(id)
        );
        accounts::insert_jmap_account(&conn, "me@fastmail.com", "Fastmail", 0).unwrap();
        assert_eq!(
            accounts::insert_ews_account(&conn, "me@fastmail.com", 0).unwrap(),
            None
        );
    }

    #[test]
    fn removing_the_account_removes_its_row() {
        let conn = open_in_memory().unwrap();
        let id = accounts::insert_ews_account(&conn, "me@corp.example", 0)
            .unwrap()
            .unwrap();
        save(
            &conn,
            id,
            &EwsSaved {
                url: "https://mail.corp.example/EWS/Exchange.asmx".into(),
                user_name: String::new(),
            },
        )
        .unwrap();
        accounts::delete_account(&conn, id).unwrap();
        assert_eq!(load(&conn, id).unwrap(), None);
    }

    #[test]
    fn the_debug_form_leaves_the_user_name_out() {
        let shown = format!(
            "{:?}",
            EwsSaved {
                url: "https://h/EWS/Exchange.asmx".into(),
                user_name: "CORP\\me".into(),
            }
        );
        assert!(!shown.contains("CORP"));
    }
}
