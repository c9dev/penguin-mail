//! Starting a message: which account it comes from, the addresses it may
//! go out as, the signature it carries, and the draft a reply or a
//! forward starts from. The GTK app and `ffi` both start messages through
//! here, each from what it keeps of the accounts, so the rules live in
//! one place.

use mailrs_domain::{Account, AccountId, Address, MessageMeta};

use super::{Draft, Identity, ReplyKind, expand_html_signature, expand_signature, respond};
use super::{reply_addresses, with_signature};
use crate::core::Core;
use crate::open_thread::Answering;
use crate::settings::{AccountUse, Settings};

/// What a new message reads to decide where it comes from.
pub struct Outgoing<'a> {
    pub core: &'a Core,
    pub settings: &'a Settings,
    /// Every account, a calendar account too, in the sidebar's order.
    pub accounts: &'a [Account],
    /// The name an account's own address goes out under, when one is
    /// known.
    pub names: &'a dyn Fn(AccountId) -> Option<String>,
}

impl Outgoing<'_> {
    /// The account's own address.
    pub fn account_email(&self, account_id: AccountId) -> String {
        self.accounts
            .iter()
            .find(|a| a.id == account_id)
            .map(|a| a.email.clone())
            .unwrap_or_default()
    }

    /// The account `task` comes from: the one set in Preferences, else
    /// `hint`, the account on screen, else the first with mail.
    pub fn account_for(&self, task: AccountUse, hint: Option<AccountId>) -> Option<AccountId> {
        let emails: Vec<_> = self
            .accounts
            .iter()
            .map(|account| account.email.as_str())
            .collect();
        let preferred = self.settings.preferred_live_account(task, &emails);
        choose_account(self.accounts, preferred, hint)
    }

    /// Every address every account may send from, accounts in sidebar
    /// order and each account's own address first.
    pub fn identities(&self) -> Vec<Identity> {
        // A calendar account and imported mail send nothing, so neither
        // has a place in From.
        let accounts = mailrs_domain::sending_accounts(self.accounts);
        let emails: Vec<&str> = accounts.iter().map(|a| a.email.as_str()).collect();
        let mut identities = Vec::new();
        for email in self.settings.ordered(&emails) {
            let Some(account) = accounts.iter().find(|a| a.email == email) else {
                continue;
            };
            for sender in self.settings.senders(email) {
                let name = sender.name.clone().or_else(|| {
                    // Gmail gives no name for an alias it has none for; the
                    // account's own name is the right stand-in.
                    sender
                        .email
                        .eq_ignore_ascii_case(email)
                        .then(|| (self.names)(account.id))
                        .flatten()
                });
                identities.push(Identity {
                    suffixes: sender.suffixes,
                    account_id: account.id,
                    account_email: email.to_string(),
                    signature: self
                        .settings
                        .signature_for(email, &sender.email)
                        .to_string(),
                    address: Address {
                        name,
                        email: sender.email.clone(),
                    },
                    default: sender.default,
                    masks: self
                        .core
                        .account(account.id)
                        .is_some_and(|sync| sync.services().offers().masked_email),
                });
            }
        }
        identities
    }

    /// The address and display name mail from this account is sent as.
    pub fn identity(&self, account_id: AccountId) -> Address {
        self.identities()
            .into_iter()
            .find(|identity| identity.account_id == account_id)
            .map(|identity| identity.address)
            .unwrap_or_else(|| Address {
                name: None,
                email: self.account_email(account_id),
            })
    }

    /// A blank message from the account. It starts from the address the
    /// account last sent from, while it is still one of its addresses,
    /// else from its default.
    pub fn blank(&self, account_id: AccountId) -> Draft {
        let last = self
            .settings
            .last_sender
            .get(&self.account_email(account_id).to_lowercase());
        let from = last.and_then(|email| {
            self.identities()
                .into_iter()
                .find(|i| i.account_id == account_id && i.address.email.eq_ignore_ascii_case(email))
                .map(|i| i.address)
        });
        Draft::new(
            account_id,
            from.unwrap_or_else(|| self.identity(account_id)),
        )
    }

    /// A blank draft for a request the person never wrote, from `from`
    /// when that is one of the account's own addresses. The list knows
    /// the person by the address it writes to, and a request from another
    /// of their addresses may not match anyone on it.
    pub fn request_draft(&self, account_id: AccountId, from: &str) -> Draft {
        let mut draft = self.blank(account_id);
        let alias = self.identities().into_iter().find(|identity| {
            identity.account_id == account_id && identity.address.email.eq_ignore_ascii_case(from)
        });
        if let Some(identity) = alias {
            draft.from = identity.address;
        }
        draft
    }

    /// `draft` with the signature of the address it comes from. Gmail keeps
    /// one per send-as address, so a reply from an alias is signed as that
    /// alias.
    pub fn signed(&self, mut draft: Draft) -> Draft {
        let account = self.account_email(draft.account_id);
        let template = self.settings.signature_for(&account, &draft.from.email);
        draft.signature_separator = self.settings.signature_separator;
        draft.markdown = with_signature(
            &draft.markdown,
            &expand_signature(template, &draft.from.email),
            draft.signature_separator,
        );
        draft.html_signature = expand_html_signature(template, &draft.from.email);
        draft
    }

    /// The plain signature mail from `email` of the account carries, as
    /// [`Outgoing::signed`] puts it in the body.
    pub fn signature(&self, account_id: AccountId, email: &str) -> String {
        let account = self.account_email(account_id);
        expand_signature(self.settings.signature_for(&account, email), email)
    }

    /// Every address the account sends as, so a reply to `original` comes
    /// from the one it was written to.
    pub fn my_addresses(
        &self,
        account_id: AccountId,
        original: &MessageMeta,
        delivered_to: &[String],
    ) -> Vec<Address> {
        let account = self.account_email(account_id);
        let mut senders = self.settings.senders(&account);
        for sender in &mut senders {
            if sender.name.is_none() && sender.email.eq_ignore_ascii_case(&account) {
                sender.name = (self.names)(account_id);
            }
        }
        let mail = self
            .core
            .account(account_id)
            .map(|sync| sync.services().mail.clone());
        let masked = |email: &str| {
            mail.as_ref()
                .is_some_and(|mail| mail.is_masked(email) == Some(true))
        };
        reply_addresses(&senders, original, delivered_to, masked)
    }

    /// The draft that replies to or forwards `answering`, unsigned and
    /// without the forwarded files, from the account Preferences sets for
    /// replies or forwards when that is another one.
    pub fn answer(&self, kind: ReplyKind, answering: &Answering) -> Draft {
        let Answering {
            account_id,
            target,
            delivered_to,
            reply_to,
            text,
            html,
            thread,
            secret,
            ..
        } = answering;
        let account_id = *account_id;
        // Imported mail has no address of its own, so every address the
        // person sends from counts as theirs.
        let sends = self
            .accounts
            .iter()
            .any(|a| a.id == account_id && a.sends_mail());
        let mine = match sends {
            true => self.my_addresses(account_id, target, delivered_to),
            false => self.identities().into_iter().map(|i| i.address).collect(),
        };
        let mut draft = respond(
            kind,
            account_id,
            &mine,
            target,
            text,
            html.as_deref(),
            thread,
            reply_to,
        );
        let task = match kind {
            ReplyKind::Forward => AccountUse::Forwards,
            _ => AccountUse::Replies,
        };
        if let Some(outgoing) = self.account_for(task, Some(account_id))
            && outgoing != account_id
        {
            draft.use_account(outgoing, self.blank(outgoing).from);
            if kind != ReplyKind::Forward {
                let mine = self.my_addresses(outgoing, target, delivered_to);
                let ours = |to: &Address| {
                    mine.iter()
                        .any(|own| own.email.eq_ignore_ascii_case(&to.email))
                };
                draft.to.retain(|to| !ours(to));
                draft.cc.retain(|cc| !ours(cc));
            }
        }
        // A message that arrived encrypted is answered encrypted.
        draft.encrypt |= *secret;
        draft
    }
}

/// The account a new message comes from: the one set in Preferences,
/// else `hint`, the account on screen, else the first. Only an account
/// that sends counts, so a calendar account or imported mail never writes.
fn choose_account(
    accounts: &[Account],
    preferred: Option<&str>,
    hint: Option<AccountId>,
) -> Option<AccountId> {
    let writers = mailrs_domain::sending_accounts(accounts);
    preferred
        .and_then(|email| writers.iter().find(|a| a.email.eq_ignore_ascii_case(email)))
        .or_else(|| hint.and_then(|id| writers.iter().find(|a| a.id == id)))
        .or(writers.first())
        .map(|a| a.id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mailrs_domain::AccountState;

    fn accounts() -> Vec<Account> {
        ["ana@example.com", "rui@example.com"]
            .iter()
            .zip(1..)
            .map(|(email, id)| Account {
                mail_off: false,
                id,
                email: email.to_string(),
                state: AccountState::Ok,
                provider: mailrs_domain::Provider::Gmail,
                provider_name: None,
            })
            .collect()
    }

    #[test]
    fn the_preferred_account_wins_over_the_one_on_screen() {
        assert_eq!(
            choose_account(&accounts(), Some("RUI@example.com"), Some(1)),
            Some(2)
        );
    }

    #[test]
    fn with_no_preference_the_account_on_screen_writes() {
        assert_eq!(choose_account(&accounts(), None, Some(2)), Some(2));
    }

    #[test]
    fn a_preference_for_a_removed_account_falls_back_to_the_hint_then_the_first() {
        let gone = Some("old@example.com");
        assert_eq!(choose_account(&accounts(), gone, Some(2)), Some(2));
        assert_eq!(choose_account(&accounts(), gone, None), Some(1));
    }

    #[test]
    fn imported_mail_never_writes() {
        let mut all = accounts();
        all[0].provider = mailrs_domain::Provider::Local;
        assert_eq!(choose_account(&all, None, Some(1)), Some(2));
        assert_eq!(choose_account(&all[..1], None, Some(1)), None);
    }

    #[test]
    fn a_calendar_account_never_writes() {
        let mut all = accounts();
        all.insert(
            0,
            Account {
                mail_off: false,
                id: 9,
                email: "robin@cloud.example.org".into(),
                state: AccountState::Ok,
                provider: mailrs_domain::Provider::CalDav,
                provider_name: None,
            },
        );
        assert_eq!(
            choose_account(&all, None, None),
            Some(1),
            "the first account with mail"
        );
        assert_eq!(
            choose_account(&all, Some("robin@cloud.example.org"), None),
            Some(1)
        );
        assert_eq!(
            choose_account(&all, None, Some(9)),
            Some(1),
            "nor as the account on screen"
        );
        assert_eq!(
            choose_account(&all[..1], None, None),
            None,
            "alone, it leaves nobody to write"
        );
    }

    #[test]
    fn no_account_writes_nothing() {
        assert_eq!(choose_account(&[], None, None), None);
    }
}
