//! What an account says about itself beside its name, and the banners
//! over the mail list that ask the person to fix it. Both windows draw
//! these words; neither decides them.

use std::collections::{HashMap, HashSet};

use mailrs_domain::translate::{fill, gettext};
use mailrs_domain::{Account, AccountId, AccountState, GmailSignIn, Provider};
use rusqlite::Connection;

/// What kind of symbol suits an account's line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusKind {
    Warning,
    Offline,
    Keyring,
    Downloading,
}

/// The words beside an account's name, and the kind of symbol before
/// them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub kind: StatusKind,
    pub line: String,
}

/// The line for an account's state, or nothing while it syncs as it
/// should.
pub fn status(account: &Account) -> Option<Status> {
    let (kind, line) = match account.state {
        AccountState::NeedsReauth => (
            StatusKind::Warning,
            gettext("Sign in again to keep syncing"),
        ),
        AccountState::NeedsCertificate => (StatusKind::Warning, crate::certificate::waiting_line()),
        AccountState::Offline => (StatusKind::Offline, gettext("Offline")),
        AccountState::BackingOff => (
            StatusKind::Offline,
            fill(
                &gettext("{provider} is not responding; retrying"),
                &[(
                    "provider",
                    &mailrs_discover::resolved_provider_name(account.provider_name()),
                )],
            ),
        ),
        // A keyring read that never answers, often an unlock prompt
        // nobody can see, is no fault of the provider's.
        AccountState::WaitingForKeyring => (
            StatusKind::Keyring,
            gettext("The keyring is not responding; retrying"),
        ),
        AccountState::Bootstrapping => (StatusKind::Downloading, gettext("Downloading mail")),
        AccountState::Stopped => (
            StatusKind::Warning,
            gettext("Syncing stopped after an error; restart Penguin Mail to try again"),
        ),
        AccountState::DownloadLimit => (
            StatusKind::Offline,
            // Translators: the line beside a Gmail account when Gmail
            // stopped handing out mail for the day.
            gettext(
                "Gmail limits how much mail an app can download each day. Penguin Mail tries again later.",
            ),
        ),
        AccountState::Ok => return None,
    };
    Some(Status { kind, line })
}

/// What the store knows of how each account signs in, which the sign-in
/// banner needs.
#[derive(Debug, Clone, Default)]
pub struct SignInFacts {
    pub google: HashMap<AccountId, GmailSignIn>,
    /// The JMAP accounts that signed in through the server's browser page.
    pub through_browser: HashSet<AccountId>,
}

/// Reads `SignInFacts` for every account.
pub fn read_facts(conn: &Connection) -> mailrs_store::Result<SignInFacts> {
    let mut through_browser = HashSet::new();
    for account in mailrs_store::accounts::list_accounts(conn)? {
        if account.provider == Provider::Jmap
            && mailrs_store::jmap::load(conn, account.id)?
                .is_some_and(|saved| saved.auth == mailrs_store::jmap::JmapAuth::OAuth)
        {
            through_browser.insert(account.id);
        }
    }
    Ok(SignInFacts {
        google: mailrs_store::accounts::google_sign_ins(conn)?,
        through_browser,
    })
}

#[cfg(test)]
mod tests {

    use mailrs_domain::{Account, AccountState, Provider};

    use super::*;

    fn account(id: i64, email: &str, state: AccountState) -> Account {
        Account {
            mail_off: false,
            id,
            email: email.into(),
            state,
            provider: Provider::Imap,
            provider_name: None,
        }
    }

    fn said(account: &Account) -> Option<String> {
        status(account).map(|status| status.line)
    }

    #[test]
    fn an_account_that_backs_off_names_who_is_not_answering() {
        let gmail = Account {
            provider: Provider::Gmail,
            ..account(1, "me@gmail.com", AccountState::BackingOff)
        };
        let fastmail = Account {
            provider_name: Some("Fastmail".into()),
            ..gmail.clone()
        };
        let by_domain = Account {
            provider_name: Some("fastmail.com".into()),
            ..fastmail.clone()
        };
        assert_eq!(
            said(&gmail).as_deref(),
            Some("Gmail is not responding; retrying")
        );
        assert_eq!(
            said(&fastmail).as_deref(),
            Some("Fastmail is not responding; retrying")
        );
        assert_eq!(
            said(&by_domain).as_deref(),
            Some("Fastmail is not responding; retrying"),
            "an account saved under its domain still shows its real provider"
        );
    }

    #[test]
    fn an_account_waiting_for_the_keyring_names_the_keyring() {
        let waiting = account(
            1,
            "dana@reyes-home.example",
            AccountState::WaitingForKeyring,
        );
        assert_eq!(
            status(&waiting),
            Some(Status {
                kind: StatusKind::Keyring,
                line: "The keyring is not responding; retrying".into(),
            })
        );
    }

    #[test]
    fn an_account_that_syncs_shows_no_state() {
        assert_eq!(status(&account(1, "me@gmail.com", AccountState::Ok)), None);
    }

    #[test]
    fn each_state_has_the_kind_its_icon_needs() {
        let kind = |state| status(&account(1, "a@b.example", state)).map(|s| s.kind);
        assert_eq!(kind(AccountState::NeedsReauth), Some(StatusKind::Warning));
        assert_eq!(
            kind(AccountState::NeedsCertificate),
            Some(StatusKind::Warning)
        );
        assert_eq!(kind(AccountState::Stopped), Some(StatusKind::Warning));
        assert_eq!(kind(AccountState::Offline), Some(StatusKind::Offline));
        assert_eq!(kind(AccountState::BackingOff), Some(StatusKind::Offline));
        assert_eq!(kind(AccountState::DownloadLimit), Some(StatusKind::Offline));
        assert_eq!(
            kind(AccountState::Bootstrapping),
            Some(StatusKind::Downloading)
        );
    }
}
