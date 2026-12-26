//! Hide My Email for Swift: the plus addresses kept in the settings, the
//! masked addresses an account's server makes, and the calls that make,
//! turn off and delete them. The work and the words are
//! `mailrs_client::hidden`.

use std::rc::Rc;

use futures::future::LocalBoxFuture;
use mailrs_client::add_account::post::Browser;
use mailrs_client::hidden;
use mailrs_client::permission::{Occasion, Permission};
use mailrs_domain::translate::{fill, gettext, with_reason};
use mailrs_domain::{Account, AccountId};
use mailrs_sync::Permitted;
use mailrs_sync::masked::MaskedState;

use crate::owner::{Owned, OwnerSettings};
use crate::setup::BrowserKind;
use crate::{FfiError, PenguinMail};

/// A plus address, as the list shows it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct HiddenRow {
    pub address: String,
    /// The note, the day it was made and whether it is off, on one line.
    pub details: String,
    /// The address of the account it belongs to.
    pub account: String,
    pub active: bool,
}

/// A masked address of an account whose server makes them.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MaskedRow {
    pub account: i64,
    pub id: String,
    pub address: String,
    /// The site, the note, the day it was made and what its state means.
    pub details: String,
    /// Mail to it arrives; false once it is turned off.
    pub active: bool,
}

/// An account whose server would not list its masked addresses.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct UnreadRow {
    pub account: i64,
    pub line: String,
}

/// An account that can take a new address.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AccountChoice {
    pub id: i64,
    pub email: String,
    /// Its server makes masked addresses, which want a website; a plus
    /// address takes only the note.
    pub masked: bool,
}

/// What the Hide My Email sheet lists.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct HideMyEmailList {
    /// What the list says an address is for.
    pub about: String,
    /// The plus addresses, newest first.
    pub rows: Vec<HiddenRow>,
    pub masked: Vec<MaskedRow>,
    pub unread: Vec<UnreadRow>,
    pub accounts: Vec<AccountChoice>,
}

/// How a call ended.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum HiddenOutcome {
    /// It went through. `line` says what it did, in the words a toast or
    /// the new address's page uses.
    Done {
        address: String,
        line: String,
    },
    /// Gmail wants the settings permission first. Grant Access signs in
    /// through `browser` again.
    NeedsPermission {
        account: i64,
        heading: String,
        body: String,
        browser: BrowserKind,
    },
    Failed {
        line: String,
    },
}

/// The state a masked address can be put in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum MaskedStateKind {
    Enabled,
    Disabled,
    Deleted,
}

impl From<MaskedStateKind> for MaskedState {
    fn from(kind: MaskedStateKind) -> MaskedState {
        match kind {
            MaskedStateKind::Enabled => MaskedState::Enabled,
            MaskedStateKind::Disabled => MaskedState::Disabled,
            MaskedStateKind::Deleted => MaskedState::Deleted,
        }
    }
}

fn offers(owned: &Owned, id: AccountId) -> mailrs_sync::Offers {
    let running = owned.core.account(id);
    mailrs_client::offered::offers_for(running.as_ref().map(|sync| sync.services()))
}

/// Whether Hide My Email works for the account, as the sidebar offers it.
pub(crate) fn hides_addresses(owned: &Owned, id: AccountId) -> bool {
    mailrs_client::offered::hides_addresses(offers(owned, id))
}

async fn mail_accounts(owned: &Rc<Owned>) -> Vec<Account> {
    let settings = owned.settings.settings();
    crate::accounts::read(&owned.core, &settings)
        .await
        .map(|read| read.mail.into_iter().map(|(account, _)| account).collect())
        .unwrap_or_default()
}

fn failed(said: &str, err: &anyhow::Error) -> HiddenOutcome {
    HiddenOutcome::Failed {
        line: with_reason(said, err, &[]),
    }
}

/// The question Gmail's refusal leads to, for the account named by
/// `address`'s own address.
fn needs_permission(account: &Account) -> HiddenOutcome {
    let wording = Permission::Settings.wording(Occasion::Needed, &account.email, account.provider);
    HiddenOutcome::NeedsPermission {
        account: account.id,
        heading: gettext("Allow Hide My Email"),
        body: wording.body,
        browser: Browser::of(account.provider)
            .map(|browser| match browser {
                Browser::Microsoft => BrowserKind::Microsoft,
                _ => BrowserKind::Google,
            })
            .unwrap_or(BrowserKind::Google),
    }
}

#[uniffi::export]
impl PenguinMail {
    /// The addresses made so far and the accounts that can make more.
    pub async fn hide_my_email(&self) -> Result<HideMyEmailList, FfiError> {
        self.run(|owned| -> LocalBoxFuture<'static, HideMyEmailList> {
            Box::pin(async move {
                let accounts =
                    hidden::takes_addresses(mail_accounts(&owned).await, |id| offers(&owned, id));
                let choices: Vec<AccountChoice> = accounts
                    .iter()
                    .map(|a| AccountChoice {
                        id: a.id,
                        email: a.email.clone(),
                        masked: offers(&owned, a.id).masked_email,
                    })
                    .collect();
                let masked_accounts: Vec<&Account> = accounts
                    .iter()
                    .filter(|a| offers(&owned, a.id).masked_email)
                    .collect();
                let rows = hidden::list(&OwnerSettings(Rc::clone(&owned)))
                    .into_iter()
                    .rev()
                    .map(|kept| {
                        let mut details = Vec::new();
                        if !kept.note.is_empty() {
                            details.push(kept.note.clone());
                        }
                        details.push(hidden::created_on(kept.created));
                        if !kept.active {
                            details.push(gettext("Off: mail goes to the Trash"));
                        }
                        HiddenRow {
                            address: kept.address,
                            details: details.join(" · "),
                            account: kept.account,
                            active: kept.active,
                        }
                    })
                    .collect();
                let (mut masked, mut unread) = (Vec::new(), Vec::new());
                for account in &masked_accounts {
                    match hidden::masked(&owned.core, account.id).await {
                        Ok(read) => masked.extend(read.iter().map(|m| MaskedRow {
                            account: account.id,
                            id: m.id.clone(),
                            address: m.email.clone(),
                            details: hidden::masked_details(m),
                            active: m.state != MaskedState::Disabled,
                        })),
                        Err(err) => unread.push(UnreadRow {
                            account: account.id,
                            line: with_reason(
                                &gettext("Could not read the masked addresses: {reason}"),
                                &err,
                                &[],
                            ),
                        }),
                    }
                }
                HideMyEmailList {
                    about: match masked_accounts.is_empty() {
                        true => hidden::about(),
                        false => hidden::about_masked(),
                    },
                    rows,
                    masked,
                    unread,
                    accounts: choices,
                }
            })
        })
        .await
    }

    /// Makes an address for `account`: a masked one for `site` when its
    /// server makes them, else a plus address with its Gmail filters.
    pub async fn create_hidden_address(
        &self,
        account: i64,
        note: String,
        site: String,
    ) -> Result<HiddenOutcome, FfiError> {
        self.run(move |owned| -> LocalBoxFuture<'static, HiddenOutcome> {
            Box::pin(async move {
                let said = gettext("Could not create the address: {reason}");
                if offers(&owned, account).masked_email {
                    return match hidden::create_masked(&owned.core, account, &site, &note).await {
                        Ok(made) => HiddenOutcome::Done {
                            address: made.email,
                            line: gettext(
                                "It is on your clipboard. Mail sent to it arrives in your inbox.",
                            ),
                        },
                        Err(err) => failed(&said, &err),
                    };
                }
                let accounts = mail_accounts(&owned).await;
                let made = hidden::create(
                    &owned.core,
                    &OwnerSettings(Rc::clone(&owned)),
                    &accounts,
                    account,
                    &note,
                )
                .await;
                match made {
                    Ok(Permitted::Done(kept)) => HiddenOutcome::Done {
                        address: kept.address,
                        line: gettext(
                            "It is on your clipboard. Mail sent to it gets the Hide My Email \
                             label in Gmail.",
                        ),
                    },
                    Ok(Permitted::NeedsPermission) => accounts
                        .iter()
                        .find(|a| a.id == account)
                        .map(needs_permission)
                        .unwrap_or_else(|| failed(&said, &anyhow::anyhow!("not connected"))),
                    Err(err) => failed(&said, &err),
                }
            })
        })
        .await
    }

    /// Turns a plus address on or off. Off sends its mail to the Trash.
    pub async fn set_hidden_active(
        &self,
        address: String,
        active: bool,
    ) -> Result<HiddenOutcome, FfiError> {
        self.run(move |owned| -> LocalBoxFuture<'static, HiddenOutcome> {
            Box::pin(async move {
                let accounts = mail_accounts(&owned).await;
                let ended = hidden::set_active(
                    &owned.core,
                    &OwnerSettings(Rc::clone(&owned)),
                    &accounts,
                    &address,
                    active,
                )
                .await;
                match ended {
                    Ok(Permitted::Done(())) => HiddenOutcome::Done {
                        line: match active {
                            true => gettext("Mail to this address reaches you again"),
                            false => gettext("Mail to this address now goes to the Trash"),
                        },
                        address,
                    },
                    Ok(Permitted::NeedsPermission) => {
                        permission_for(&owned, &accounts, &address).await
                    }
                    Err(err) => failed(&gettext("Could not change the address: {reason}"), &err),
                }
            })
        })
        .await
    }

    /// Deletes a plus address and its Gmail filters.
    pub async fn delete_hidden_address(&self, address: String) -> Result<HiddenOutcome, FfiError> {
        self.run(move |owned| -> LocalBoxFuture<'static, HiddenOutcome> {
            Box::pin(async move {
                let accounts = mail_accounts(&owned).await;
                let ended = hidden::delete(
                    &owned.core,
                    &OwnerSettings(Rc::clone(&owned)),
                    &accounts,
                    &address,
                )
                .await;
                match ended {
                    Ok(Permitted::Done(())) => HiddenOutcome::Done {
                        line: gettext("Address deleted"),
                        address,
                    },
                    Ok(Permitted::NeedsPermission) => {
                        permission_for(&owned, &accounts, &address).await
                    }
                    Err(err) => failed(&gettext("Could not delete the address: {reason}"), &err),
                }
            })
        })
        .await
    }

    /// Turns a masked address on or off, or deletes it, on its server.
    pub async fn set_masked_state(
        &self,
        account: i64,
        id: String,
        state: MaskedStateKind,
    ) -> Result<HiddenOutcome, FfiError> {
        self.run(move |owned| -> LocalBoxFuture<'static, HiddenOutcome> {
            Box::pin(async move {
                let ended = hidden::set_masked_state(&owned.core, account, &id, state.into()).await;
                match (ended, state) {
                    (Ok(()), MaskedStateKind::Enabled) => HiddenOutcome::Done {
                        address: id,
                        line: gettext("Mail to this address reaches you again"),
                    },
                    (Ok(()), MaskedStateKind::Disabled) => HiddenOutcome::Done {
                        address: id,
                        line: gettext("Mail to this address is now dropped"),
                    },
                    (Ok(()), MaskedStateKind::Deleted) => HiddenOutcome::Done {
                        address: id,
                        line: gettext("Address deleted"),
                    },
                    (Err(err), MaskedStateKind::Deleted) => {
                        failed(&gettext("Could not delete the address: {reason}"), &err)
                    }
                    (Err(err), _) => {
                        failed(&gettext("Could not change the address: {reason}"), &err)
                    }
                }
            })
        })
        .await
    }
}

/// The permission question for the account `address` belongs to.
async fn permission_for(owned: &Rc<Owned>, accounts: &[Account], address: &str) -> HiddenOutcome {
    let kept = hidden::list(&OwnerSettings(Rc::clone(owned)));
    let owner = mailrs_sync::hidden::find(&kept, address).and_then(|h| {
        accounts
            .iter()
            .find(|a| a.email.eq_ignore_ascii_case(&h.account))
    });
    match owner {
        Some(account) => needs_permission(account),
        None => HiddenOutcome::Failed {
            line: fill(
                &gettext("Could not change the address: {reason}"),
                &[("reason", "not connected")],
            ),
        },
    }
}
