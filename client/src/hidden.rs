//! Hide My Email: the plus addresses kept in the settings file and the
//! masked addresses an account's server makes. `mailrs_sync`'s
//! `AccountSettings` makes the Gmail filters behind each plus address and
//! hands back the address to keep; this module finds the account an
//! address belongs to and keeps the list. The GTK dialog and the Mac
//! sheet both come here. An account whose server makes masked addresses,
//! as Fastmail does, keeps them on the server, so those calls go straight
//! to it.

use anyhow::{anyhow, bail};
use mailrs_domain::translate::{fill, gettext};
use mailrs_domain::{Account, AccountId};
use mailrs_sync::hidden::{self, HiddenAddress};
use mailrs_sync::masked::{MaskedAddress, MaskedState};
use mailrs_sync::{Offers, Permitted};

use crate::add_account::added::AccountSettings;
use crate::core::Core;
use crate::settings::Change;

/// What the list says a hidden address is for.
pub fn about() -> String {
    gettext(
        "Gmail delivers mail sent to these addresses to your inbox. Each one shows \
         which site shared your address, and you can turn one off when the spam \
         starts. Your real address is part of each one, so anyone who removes the tag \
         can still reach you, and your replies come from your main address.",
    )
}

/// What the list says when masked addresses sit beside plus addresses.
pub fn about_masked() -> String {
    gettext(
        "Addresses that hide your own. Each one shows which site you gave it to, \
         and you can turn one off when the spam starts.",
    )
}

/// The accounts that can take a hidden address: a server that makes
/// masked addresses, or rules on the server, one that labels a plus
/// address's mail and one that sends it to the Trash once it is turned
/// off ([`crate::offered::hides_addresses`]).
pub fn takes_addresses(
    accounts: Vec<Account>,
    offers: impl Fn(AccountId) -> Offers,
) -> Vec<Account> {
    accounts
        .into_iter()
        .filter(|a| crate::offered::hides_addresses(offers(a.id)))
        .collect()
}

/// A masked address's subtitle: the site, the note, the day it was made,
/// then what its state means.
pub fn masked_details(masked: &MaskedAddress) -> String {
    let mut details = vec![masked.site.clone()];
    if !masked.note.is_empty() {
        details.push(masked.note.clone());
    }
    details.extend(masked.created.map(created_on));
    match masked.state {
        MaskedState::Disabled => details.push(gettext("Off: mail to it is dropped")),
        MaskedState::Pending => details.push(gettext("Waiting for its first message")),
        MaskedState::Enabled | MaskedState::Deleted => {}
    }
    details.retain(|d| !d.is_empty());
    details.join(" · ")
}

/// "Created {date}", on one line, or nothing when the time is unknown.
pub fn created_on(ts: mailrs_domain::EpochMillis) -> String {
    crate::format::local(ts)
        .map(|when| {
            fill(
                &gettext("Created {date}"),
                &[(
                    "date",
                    &crate::format::day_month(when.date_naive(), chrono::Local::now().date_naive()),
                )],
            )
            // One line holds the whole date, however the subtitle wraps.
            .replace(' ', "\u{a0}")
        })
        .unwrap_or_default()
}

/// The plus addresses kept so far.
pub fn list(settings: &impl AccountSettings) -> Vec<HiddenAddress> {
    settings.settings().hidden_addresses
}

/// Makes a new alias of `account_id`, gives it its Gmail filters, and
/// saves it. `accounts` are the ones the app knows.
pub async fn create(
    core: &Core,
    settings: &impl AccountSettings,
    accounts: &[Account],
    account_id: AccountId,
    note: &str,
) -> anyhow::Result<Permitted<HiddenAddress>> {
    let account = accounts
        .iter()
        .find(|a| a.id == account_id)
        .cloned()
        .ok_or_else(|| anyhow!("that account is not connected"))?;
    if core.account(account_id).is_none() {
        bail!("{} is not syncing yet", account.email);
    }
    let (gmail, taken) = (core.gmail_settings(), list(settings));
    let note = note.to_string();
    let made = core
        .call(async move {
            gmail
                .create_hidden_address(account_id, &account.email, &note, &taken)
                .await
        })
        .await?;
    keep(settings, &made);
    Ok(made)
}

/// Keeps `made`, an alias or the new state of one, in the settings.
pub fn keep(settings: &impl AccountSettings, made: &Permitted<HiddenAddress>) {
    if let Permitted::Done(hidden) = made {
        settings.change(Change::SaveHiddenAddress(hidden.clone()));
    }
}

/// Turns an alias on or off. Off sends its mail to the Trash.
pub async fn set_active(
    core: &Core,
    settings: &impl AccountSettings,
    accounts: &[Account],
    address: &str,
    active: bool,
) -> anyhow::Result<Permitted<()>> {
    let (hidden, account_id) = kept(core, settings, accounts, address)?;
    let gmail = core.gmail_settings();
    let changed = core
        .call(async move {
            gmail
                .set_hidden_address_active(account_id, &hidden, active)
                .await
        })
        .await?;
    keep(settings, &changed);
    Ok(match changed {
        Permitted::Done(_) => Permitted::Done(()),
        Permitted::NeedsPermission => Permitted::NeedsPermission,
    })
}

/// Removes an alias and its Gmail filters. Mail to it then arrives like
/// any other mail.
pub async fn delete(
    core: &Core,
    settings: &impl AccountSettings,
    accounts: &[Account],
    address: &str,
) -> anyhow::Result<Permitted<()>> {
    let (hidden, account_id) = kept(core, settings, accounts, address)?;
    let gmail = core.gmail_settings();
    let gone = hidden.address.clone();
    let dropped = core
        .call(async move { gmail.delete_hidden_address(account_id, &hidden).await })
        .await?;
    if dropped == Permitted::Done(()) {
        settings.change(Change::ForgetHiddenAddress(gone));
    }
    Ok(dropped)
}

/// Every masked address of `account_id`, from its server.
pub async fn masked(core: &Core, account_id: AccountId) -> anyhow::Result<Vec<MaskedAddress>> {
    let gmail = core.gmail_settings();
    core.call(async move { gmail.masked_addresses(account_id).await })
        .await
}

/// A new masked address of `account_id` for `site`, with `note` saying
/// where it was given out.
pub async fn create_masked(
    core: &Core,
    account_id: AccountId,
    site: &str,
    note: &str,
) -> anyhow::Result<MaskedAddress> {
    let (gmail, site, note) = (core.gmail_settings(), site.to_string(), note.to_string());
    core.call(async move { gmail.create_masked_address(account_id, &site, &note).await })
        .await
}

/// Turns a masked address on or off, or deletes it.
pub async fn set_masked_state(
    core: &Core,
    account_id: AccountId,
    id: &str,
    state: MaskedState,
) -> anyhow::Result<()> {
    let (gmail, id) = (core.gmail_settings(), id.to_string());
    core.call(async move { gmail.set_masked_state(account_id, &id, state).await })
        .await
}

/// The kept alias `address`, and the connected account it belongs to.
fn kept(
    core: &Core,
    settings: &impl AccountSettings,
    accounts: &[Account],
    address: &str,
) -> anyhow::Result<(HiddenAddress, AccountId)> {
    let all = list(settings);
    let hidden = hidden::find(&all, address)
        .cloned()
        .ok_or_else(|| anyhow!("{address} is not a Hide My Email address"))?;
    let account_id = accounts
        .iter()
        .find(|a| a.email.eq_ignore_ascii_case(&hidden.account))
        .map(|a| a.id)
        .filter(|id| core.account(*id).is_some())
        .ok_or_else(|| anyhow!("{} is not connected", hidden.account))?;
    Ok((hidden, account_id))
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use mailrs_domain::{Account, AccountState, Provider};
    use mailrs_sync::Offers;
    use mailrs_sync::Permitted;
    use mailrs_sync::hidden::HiddenAddress;
    use mailrs_sync::masked::{MaskedAddress, MaskedState};

    use super::{keep, list, masked_details, takes_addresses};
    use crate::add_account::added::AccountSettings;
    use crate::settings::{Change, Settings};

    fn account(id: i64, email: &str) -> Account {
        Account {
            mail_off: false,
            id,
            email: email.into(),
            state: AccountState::Ok,
            provider: Provider::Gmail,
            provider_name: None,
        }
    }

    #[test]
    fn new_addresses_go_only_to_accounts_with_rules() {
        let offers = |id| match id {
            2 => Offers {
                rules: false,
                ..Offers::EVERYTHING
            },
            _ => Offers::EVERYTHING,
        };
        let accounts = vec![account(1, "a@gmail.com"), account(2, "b@example.com")];
        let kept: Vec<String> = takes_addresses(accounts, offers)
            .into_iter()
            .map(|a| a.email)
            .collect();
        assert_eq!(kept, ["a@gmail.com"]);
    }

    #[test]
    fn an_account_with_masked_email_alone_takes_new_addresses() {
        let offers = |id| match id {
            2 => Offers {
                rules: false,
                labels: false,
                masked_email: true,
                ..Offers::EVERYTHING
            },
            _ => Offers {
                rules: false,
                ..Offers::EVERYTHING
            },
        };
        let accounts = vec![
            account(1, "a@example.com"),
            account(2, "dana@fastmail.example"),
        ];
        let kept: Vec<String> = takes_addresses(accounts, offers)
            .into_iter()
            .map(|a| a.email)
            .collect();
        assert_eq!(kept, ["dana@fastmail.example"]);
    }

    fn masked(state: MaskedState, note: &str) -> MaskedAddress {
        MaskedAddress {
            id: "ME1".into(),
            email: "moss.heron@fastmail.example".into(),
            state,
            site: "railhop.example".into(),
            note: note.into(),
            created: None,
            last_mail: None,
        }
    }

    #[test]
    fn a_masked_row_names_the_site_then_the_note() {
        assert_eq!(
            masked_details(&masked(MaskedState::Enabled, "Rail pass")),
            "railhop.example · Rail pass"
        );
    }

    #[test]
    fn a_masked_row_skips_an_empty_note() {
        assert_eq!(
            masked_details(&masked(MaskedState::Enabled, "")),
            "railhop.example"
        );
    }

    #[test]
    fn a_disabled_masked_row_says_its_mail_is_dropped() {
        assert!(
            masked_details(&masked(MaskedState::Disabled, ""))
                .ends_with("Off: mail to it is dropped")
        );
    }

    #[test]
    fn a_pending_masked_row_says_it_waits_for_mail() {
        assert!(
            masked_details(&masked(MaskedState::Pending, ""))
                .ends_with("Waiting for its first message")
        );
    }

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

    fn alias(address: &str, active: bool) -> HiddenAddress {
        HiddenAddress {
            account: "dana@gmail.com".into(),
            address: address.into(),
            note: "Rail pass".into(),
            created: 1,
            active,
            label_filter: Some("f1".into()),
            trash_filter: None,
        }
    }

    #[test]
    fn creating_an_address_keeps_it_in_the_settings() {
        let settings = Memory(RefCell::new(Settings::default()));
        keep(
            &settings,
            &Permitted::Done(alias("dana+rail@gmail.com", true)),
        );
        assert_eq!(list(&settings), [alias("dana+rail@gmail.com", true)]);
        // The same alias turned off replaces the kept one.
        keep(
            &settings,
            &Permitted::Done(alias("dana+rail@gmail.com", false)),
        );
        assert_eq!(list(&settings), [alias("dana+rail@gmail.com", false)]);
    }

    #[test]
    fn an_address_gmail_wanted_permission_for_is_not_kept() {
        let settings = Memory(RefCell::new(Settings::default()));
        keep(&settings, &Permitted::NeedsPermission);
        assert!(list(&settings).is_empty());
    }
}
