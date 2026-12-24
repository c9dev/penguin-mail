//! Add Shared Mailbox: a Microsoft 365 account's sign-in opens another
//! mailbox the administrator gave it Full Access to. The mailbox keeps no
//! token of its own, so the person signs in with Microsoft once more and
//! the owner's token checks the access. Both windows call this run.

use anyhow::bail;
use mailrs_domain::translate::{fill, gettext};
use mailrs_domain::{Account, Provider};
use mailrs_sync::sign_in::{Browser, Wanted};

use super::{Address, not_an_address};
use crate::core::Core;

/// Whether `account` can attach shared mailboxes: a Microsoft 365 sign-in.
/// Outlook.com has none.
pub fn takes_shared_mailboxes(account: &Account) -> bool {
    account.provider == Provider::Microsoft && account.provider_name() == "Microsoft 365"
}

/// What the sheet says before anything is typed.
pub fn description(owner: &str) -> String {
    fill(
        &gettext(
            "Enter the shared mailbox address. Sign in as {account} to allow access. Your administrator must have granted you Full Access to the mailbox.",
        ),
        &[("account", owner)],
    )
}

/// The line while the person signs in at Microsoft.
pub fn waiting_line() -> String {
    gettext("Finish signing in with Microsoft, then return here.")
}

/// The line while the access is checked.
pub fn checking_line() -> String {
    gettext("Checking…")
}

/// `typed` as a whole address, or the line that says it is not one. Asked
/// before the browser opens.
pub fn checked(typed: &str) -> Result<Address, String> {
    Address::parse(typed).ok_or_else(not_an_address)
}

/// Signs in with Microsoft for `owner`, then attaches the mailbox `typed`
/// names. `status` hears the line to show at each step, `urls` the page to
/// open, and the wait for the browser ends when `cancel` fires. `open` says
/// whether the person still wants the answer: a sheet closed in the
/// meantime attaches nothing.
pub async fn add(
    core: &Core,
    owner: &Account,
    typed: &str,
    urls: async_channel::Sender<String>,
    cancel: async_channel::Receiver<()>,
    status: impl Fn(String),
    open: impl Fn() -> bool,
) -> anyhow::Result<Account> {
    let address = checked(typed).map_err(|line| anyhow::anyhow!(line))?;
    status(waiting_line());
    let (signed, _) = core
        .sign_in_in_browser(
            Browser::Microsoft,
            urls,
            Wanted::SharedMail(owner.email.clone()),
            cancel,
            None,
        )
        .await?;
    if !open() {
        bail!(gettext("Canceled."));
    }
    status(checking_line());
    core.add_shared_mailbox(signed.id, address.full()).await
}

#[cfg(test)]
mod tests {
    use mailrs_domain::{Account, AccountState, Provider};

    use super::{checked, takes_shared_mailboxes};

    fn microsoft(name: &str) -> Account {
        Account {
            mail_off: false,
            id: 1,
            email: "dana@contoso.com".into(),
            state: AccountState::Ok,
            provider: Provider::Microsoft,
            provider_name: Some(name.into()),
        }
    }

    #[test]
    fn a_typed_address_that_is_not_one_is_refused_before_the_browser() {
        assert_eq!(
            checked("shared").unwrap_err(),
            "Type the whole address, such as dana@example.com."
        );
        assert_eq!(
            checked(" shared@contoso.com ").unwrap().full(),
            "shared@contoso.com"
        );
    }

    #[test]
    fn only_microsoft_365_takes_shared_mailboxes() {
        assert!(takes_shared_mailboxes(&microsoft("Microsoft 365")));
        assert!(!takes_shared_mailboxes(&microsoft("Outlook")));
    }
}
