//! Typing the CalDAV and CardDAV addresses of an account whose servers
//! discovery did not find, each with a user name and password of its own
//! when the server wants them. The sheet's words and which groups it holds
//! come from here; the toolkit draws it and sends back what was typed.

use mailrs_domain::translate::{fill, gettext, with_reason};
use mailrs_domain::{Account, Provider};
use mailrs_store::services::{FoundService, ServiceKind};
use mailrs_sync::{BackendError, SyncError};

use crate::core::Core;

use super::account::{TypedServer, typed_changes, typed_server};

/// One server's three fields: the words over them and what they hold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub url_title: String,
    pub user_title: String,
    pub password_title: String,
    pub url: String,
    /// The user name the person typed before, empty for the account's own.
    pub user: String,
}

/// The sheet: what it says and the servers it holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sheet {
    pub title: String,
    pub description: String,
    /// None for a calendar account, whose own server is its sign-in.
    pub calendar: Option<Group>,
    pub contacts: Group,
}

/// What the person typed in one group.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Typed {
    pub url: String,
    pub user: String,
    pub password: String,
}

/// The sheet for `account`, from what was found for it. A calendar
/// account's own server is its sign-in, so only the address book beside it
/// is typed here.
pub fn sheet(account: &Account, found: &[FoundService]) -> Sheet {
    let (calendar, contacts) = (
        typed_server(found, ServiceKind::CalDav),
        typed_server(found, ServiceKind::CardDav),
    );
    Sheet {
        title: gettext("Calendar and Contacts Servers"),
        description: fill(
            &gettext("Leave a user name and password empty to sign in with {account}'s login."),
            &[("account", &account.email)],
        ),
        calendar: (account.provider != Provider::CalDav).then(|| Group {
            url_title: gettext("Calendar (CalDAV) URL"),
            user_title: gettext("Calendar User Name"),
            password_title: gettext("Calendar Password"),
            url: calendar.0,
            user: calendar.1,
        }),
        contacts: Group {
            url_title: gettext("Contacts (CardDAV) URL"),
            user_title: gettext("Contacts User Name"),
            password_title: gettext("Contacts Password"),
            url: contacts.0,
            user: contacts.1,
        },
    }
}

/// The servers to check and keep, calendar first. A change to the user
/// name or a password typed again counts as much as a new address: the
/// server is checked with it. An address left as it was, with no password
/// typed, is left alone, and so is a calendar account's own server. An
/// address the person emptied comes back empty, for [`keep`] to drop.
pub fn wanted(
    account: &Account,
    found: &[FoundService],
    calendar: Typed,
    contacts: Typed,
) -> Vec<TypedServer> {
    let was = |kind| typed_server(found, kind);
    let calendar = match account.provider {
        // Its rows are not on the sheet, so nothing typed there counts.
        Provider::CalDav => Typed {
            url: was(ServiceKind::CalDav).0,
            user: was(ServiceKind::CalDav).1,
            password: String::new(),
        },
        _ => calendar,
    };
    let server = |kind, typed: Typed| TypedServer {
        kind,
        url: typed.url,
        user: typed.user,
        password: typed.password,
    };
    typed_changes(
        &[
            (ServiceKind::CalDav, was(ServiceKind::CalDav)),
            (ServiceKind::CardDav, was(ServiceKind::CardDav)),
        ],
        vec![
            server(ServiceKind::CalDav, calendar),
            server(ServiceKind::CardDav, contacts),
        ],
    )
}

/// Checks `server` with its login and keeps it when it answers, or stops
/// using the one the account had when its address was emptied.
pub async fn keep(core: &Core, account: &Account, server: TypedServer) -> anyhow::Result<()> {
    if server.url.is_empty() {
        return core.drop_server(account.clone(), server.kind).await;
    }
    core.use_typed_server(
        account.clone(),
        server.kind,
        server.url,
        (server.user, server.password),
    )
    .await
}

/// What the sheet and Use It say when a server was not taken.
pub fn problem(err: &anyhow::Error) -> String {
    match err.downcast_ref::<SyncError>() {
        // Its own words say to add the account again, and here only the
        // login for this server is wrong.
        Some(SyncError::Backend(BackendError::NeedsReauth)) => {
            gettext("The server refused the user name or password.")
        }
        Some(SyncError::Backend(BackendError::Offline(_))) => gettext(
            "The server did not answer at that address. Check the address and your connection.",
        ),
        _ => with_reason(&gettext("Could not use that server: {reason}"), err, &[]),
    }
}

#[cfg(test)]
mod tests {
    use mailrs_domain::AccountState;

    use super::*;

    #[test]
    fn a_server_that_was_not_taken_says_why() {
        let said = |err: BackendError| problem(&SyncError::from(err).into());
        assert_eq!(
            said(BackendError::NeedsReauth),
            "The server refused the user name or password."
        );
        assert_eq!(
            said(BackendError::Offline("error sending request".into())),
            "The server did not answer at that address. Check the address and your connection."
        );
        assert_eq!(
            said(BackendError::Refused("no calendar there".into())),
            "Could not use that server: refused: no calendar there"
        );
        // The restart after a saved server found the account signed out.
        assert_eq!(
            problem(&BackendError::NeedsReauth.into()),
            "Could not use that server: authorization expired or was revoked; add the account again"
        );
    }

    fn account(provider: Provider, email: &str) -> Account {
        Account {
            mail_off: false,
            id: 4,
            email: email.into(),
            state: AccountState::Ok,
            provider,
            provider_name: None,
        }
    }

    fn found(kind: ServiceKind, url: &str, user: &str, source: &str) -> FoundService {
        FoundService {
            kind,
            url: url.into(),
            user_name: user.into(),
            confirmed: true,
            source: source.into(),
        }
    }

    fn typed(url: &str, user: &str, password: &str) -> Typed {
        Typed {
            url: url.into(),
            user: user.into(),
            password: password.into(),
        }
    }

    #[test]
    fn a_caldav_account_offers_the_contacts_group_alone() {
        let account = account(Provider::CalDav, "me@cloud.example");
        let sheet = sheet(
            &account,
            &[found(
                ServiceKind::CalDav,
                "https://c.example/",
                "me",
                "typed",
            )],
        );
        assert!(sheet.calendar.is_none());
        assert_eq!(sheet.contacts.url_title, "Contacts (CardDAV) URL");
        assert_eq!(sheet.contacts.url, "", "nothing found for contacts yet");
        // What the person typed in the calendar rows cannot reach the save.
        let changes = wanted(
            &account,
            &[found(
                ServiceKind::CalDav,
                "https://c.example/",
                "me",
                "typed",
            )],
            typed("https://elsewhere.example/", "x", "secret"),
            typed("https://book.example/", "", ""),
        );
        assert_eq!(
            changes
                .iter()
                .map(|c| (c.kind, c.url.as_str()))
                .collect::<Vec<_>>(),
            [(ServiceKind::CardDav, "https://book.example/")]
        );
    }

    #[test]
    fn a_google_account_offers_both_groups_with_the_description() {
        let account = account(Provider::Imap, "me@gmail.example");
        let sheet = sheet(&account, &[]);
        assert_eq!(sheet.title, "Calendar and Contacts Servers");
        assert_eq!(
            sheet.description,
            "Leave a user name and password empty to sign in with me@gmail.example's login."
        );
        let calendar = sheet.calendar.expect("the calendar group");
        assert_eq!(calendar.url_title, "Calendar (CalDAV) URL");
        assert_eq!(calendar.user_title, "Calendar User Name");
        assert_eq!(calendar.password_title, "Calendar Password");
        assert_eq!(sheet.contacts.password_title, "Contacts Password");
    }

    #[test]
    fn a_typed_user_name_shows_and_a_found_one_does_not() {
        let account = account(Provider::Imap, "me@example.com");
        let held = [
            found(
                ServiceKind::CalDav,
                "https://cal.example/",
                "calendar-user",
                "typed",
            ),
            found(
                ServiceKind::CardDav,
                "https://book.example/",
                "me@example.com",
                "table",
            ),
        ];
        let sheet = sheet(&account, &held);
        let calendar = sheet.calendar.unwrap();
        assert_eq!(
            (calendar.url.as_str(), calendar.user.as_str()),
            ("https://cal.example/", "calendar-user")
        );
        assert_eq!(
            (sheet.contacts.url.as_str(), sheet.contacts.user.as_str()),
            ("https://book.example/", ""),
            "a found server signs in as the account"
        );
    }

    #[test]
    fn an_unchanged_address_is_left_alone() {
        let account = account(Provider::Imap, "me@example.com");
        let held = [found(
            ServiceKind::CalDav,
            "https://cal.example/",
            "calendar-user",
            "typed",
        )];
        let same = wanted(
            &account,
            &held,
            typed("https://cal.example/", "calendar-user", ""),
            typed("", "", ""),
        );
        assert!(
            same.is_empty(),
            "nothing changed and an empty address is skipped"
        );
        // A password typed again counts, and the calendar goes first.
        let again = wanted(
            &account,
            &held,
            typed(" https://cal.example/ ", "calendar-user", "new"),
            typed("https://book.example/", "", ""),
        );
        assert_eq!(
            again.iter().map(|c| c.kind).collect::<Vec<_>>(),
            [ServiceKind::CalDav, ServiceKind::CardDav]
        );
        assert_eq!(again[0].url, "https://cal.example/", "trimmed");
    }
}
