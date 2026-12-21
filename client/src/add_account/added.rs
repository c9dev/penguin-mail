//! What follows a sign-in, with no window in it: the name kept as the
//! send-as name, the send-as addresses read at once after signing in
//! again, the search for calendar and contacts servers, and how far the
//! first download has got. Both windows call these.

use mailrs_domain::translate::pgettext;
use mailrs_domain::{Account, AccountId, MailSet, Provider, RemoveSetting, Role};

use super::{added_page, folder_line, shows_folder};
use crate::compose::SendAsAddress;
use crate::core::Core;
use crate::settings::{Change, Settings};

/// Where the settings live. The GTK app's `App` is one adapter, the ffi
/// owner another, and the tests' memory a third.
pub trait AccountSettings {
    fn settings(&self) -> Settings;
    fn change(&self, change: Change);
}

/// Keeps `name`, the one the person typed, on the account's own send-as
/// address, for a provider that does not tell the client what its person
/// sends as. Microsoft gives a name at sign-in, and `offered::reads_send_as`
/// asks only Gmail.
pub fn keep_name(settings: &impl AccountSettings, account: &Account, name: Option<String>) {
    let Some(name) = name else {
        return;
    };
    let mut addresses = settings.settings().senders(&account.email);
    if let Some(own) = addresses
        .iter_mut()
        .find(|a| a.email.eq_ignore_ascii_case(&account.email))
    {
        own.name = Some(name);
    }
    settings.change(Change::SendAsAddresses {
        account: account.email.clone(),
        addresses,
        at: mailrs_sync::now_millis(),
    });
}

/// Records that `account` signed in again.
pub fn signed_in(settings: &impl AccountSettings, account: &Account) {
    settings.change(Change::SignedInAgain {
        account: account.email.clone(),
    });
}

/// Asks Gmail for the send-as addresses of `account`, when they are due
/// and the account runs, and keeps them. True when they changed, so the
/// caller can read the display name again.
pub async fn refresh_send_as(
    core: &Core,
    settings: &impl AccountSettings,
    account: &Account,
) -> bool {
    if !crate::offered::reads_send_as(account)
        || !settings
            .settings()
            .send_as_due(&account.email, mailrs_sync::now_millis())
        || core.account(account.id).is_none()
    {
        return false;
    }
    let gmail = core.gmail_settings();
    let id = account.id;
    let Ok(addresses) = core.call(async move { gmail.send_as(id).await }).await else {
        return false;
    };
    let addresses: Vec<SendAsAddress> = addresses
        .into_iter()
        .map(|a| SendAsAddress {
            email: a.email,
            name: a.name,
            signature: a.signature,
            default: a.default,
            ..Default::default()
        })
        .collect();
    if addresses.is_empty() {
        return false;
    }
    settings.change(Change::SendAsAddresses {
        account: account.email.clone(),
        addresses,
        at: mailrs_sync::now_millis(),
    });
    true
}

/// Searches for the new account's calendar, contacts and rules servers
/// once it is running, so adding it waits on no DNS. Contacts switch on
/// when a CardDAV server is found. True when the accounts should be read
/// again.
pub async fn look_for_servers(
    core: &Core,
    settings: &impl AccountSettings,
    account: &Account,
) -> bool {
    match core.find_services(account.clone()).await {
        Ok(found) if found.contacts => {
            settings.change(Change::AccountContacts {
                email: account.email.clone(),
                on: true,
            });
            true
        }
        Ok(found) => found.calendar,
        Err(err) => {
            tracing::info!(account = account.id, %err, "found no calendar or contacts server");
            false
        }
    }
}

/// One folder of the page that follows the first download.
#[derive(Debug, Clone, PartialEq)]
pub struct FolderProgress {
    pub role: Role,
    pub title: String,
    pub line: String,
    /// The conversations in it so far.
    pub count: usize,
    /// How full the bar is, once the download ended; `None` while it runs.
    pub fraction: Option<f32>,
}

/// How far the first download has got.
#[derive(Debug, Clone, PartialEq)]
pub struct Progress {
    pub folders: Vec<FolderProgress>,
    pub lede: String,
    pub note: String,
    pub done: bool,
}

/// Reads how far `account`'s first download has got.
pub async fn progress(
    core: &Core,
    account: AccountId,
    provider: Provider,
) -> anyhow::Result<Progress> {
    let (counts, page) = core
        .read(move |c| {
            let counts = mailrs_store::threads::mail_counts(c)?;
            let backfill = mailrs_store::accounts::sync_cursor(c, account)?.backfill_done;
            let (remove, first_check) = if provider == Provider::Pop3 {
                (
                    mailrs_store::accounts::pop3_remove(c, account)?,
                    mailrs_store::pop3::first_check_finished(c, account)?,
                )
            } else {
                (RemoveSetting::Never, false)
            };
            Ok((counts, added_page(provider, remove, backfill, first_check)))
        })
        .await?;
    let folders = [
        // The sidebar's own names, so each folder reads as it does there.
        (Role::Inbox, mailrs_sync::mailbox::Standard::Inbox.name()),
        (Role::Sent, mailrs_sync::mailbox::Standard::Sent.name()),
        (Role::Archive, pgettext("mailbox", "Archive")),
    ]
    .into_iter()
    .filter(|(role, _)| shows_folder(provider, *role))
    .map(|(role, title)| {
        let count = counts.account(account, &MailSet::Role(role)).threads.max(0) as usize;
        FolderProgress {
            role,
            title,
            line: folder_line(count, page.done),
            count,
            fraction: page.done.then_some(1.0),
        }
    })
    .collect();
    Ok(Progress {
        folders,
        lede: page.lede,
        note: page.note,
        done: page.done,
    })
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use mailrs_domain::AccountState;

    use super::*;

    /// Settings in memory that apply each change as the app does.
    struct Memory(RefCell<Settings>);

    impl AccountSettings for Memory {
        fn settings(&self) -> Settings {
            self.0.borrow().clone()
        }
        fn change(&self, change: Change) {
            change.apply(&mut self.0.borrow_mut());
        }
    }

    fn memory() -> Memory {
        Memory(RefCell::new(Settings::default()))
    }

    fn account(provider: Provider) -> Account {
        Account {
            mail_off: false,
            id: 1,
            email: "dana@fastmail.com".into(),
            state: AccountState::Ok,
            provider,
            provider_name: None,
        }
    }

    #[test]
    fn a_name_typed_for_an_imap_account_becomes_its_send_as_name() {
        let settings = memory();
        let dana = account(Provider::Imap);
        keep_name(&settings, &dana, Some("Dana Reyes".into()));
        assert_eq!(
            settings
                .settings()
                .display_name("dana@fastmail.com")
                .as_deref(),
            Some("Dana Reyes")
        );
        keep_name(&settings, &dana, None);
        assert_eq!(
            settings
                .settings()
                .display_name("dana@fastmail.com")
                .as_deref(),
            Some("Dana Reyes"),
            "no name leaves the kept one alone"
        );
    }

    #[test]
    fn signing_in_again_asks_for_send_as_addresses_at_once() {
        let settings = memory();
        let dana = account(Provider::Gmail);
        // Due once, because nothing was ever read.
        let now = mailrs_sync::now_millis();
        settings.change(Change::SendAsAddresses {
            account: dana.email.clone(),
            addresses: vec![SendAsAddress {
                email: dana.email.clone(),
                ..Default::default()
            }],
            at: now,
        });
        assert!(
            !settings.settings().send_as_due(&dana.email, now),
            "just read"
        );
        signed_in(&settings, &dana);
        assert!(
            settings.settings().send_as_due(&dana.email, now),
            "signing in again makes them due"
        );
    }

    #[test]
    fn finding_a_contacts_server_turns_contacts_on() {
        let settings = memory();
        settings.change(Change::AccountContacts {
            email: "dana@fastmail.com".into(),
            on: true,
        });
        assert!(settings.settings().reads_contacts("dana@fastmail.com"));
    }

    #[test]
    fn a_demo_accounts_progress_counts_its_inbox_and_says_done() {
        let core = Core::open(true).expect("the demo opens");
        let id = futures::executor::block_on(core.read(|c| {
            Ok(mailrs_store::accounts::list_accounts(c)?
                .into_iter()
                .find(|a| a.provider == Provider::Imap)
                .map(|a| a.id))
        }))
        .unwrap()
        .expect("the demo has an IMAP account");
        let progress = futures::executor::block_on(progress(&core, id, Provider::Imap)).unwrap();
        let titles: Vec<&str> = progress.folders.iter().map(|f| f.title.as_str()).collect();
        assert_eq!(titles, ["Inbox", "Sent", "Archive"]);
        assert!(progress.folders[0].line.contains("conversation"));
    }

    #[test]
    fn a_pop3_account_lists_only_its_inbox() {
        let core = Core::open(true).expect("the demo opens");
        let id = futures::executor::block_on(core.read(|c| {
            Ok(mailrs_store::accounts::list_accounts(c)?
                .into_iter()
                .find(|a| a.provider == Provider::Pop3)
                .map(|a| a.id))
        }))
        .unwrap()
        .expect("the demo has a POP3 account");
        let progress = futures::executor::block_on(progress(&core, id, Provider::Pop3)).unwrap();
        assert_eq!(progress.folders.len(), 1);
        assert_eq!(progress.folders[0].role, Role::Inbox);
    }
}
