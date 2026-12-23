//! The account settings of one account: the automatic reply, the filters
//! behind Rules and Block Sender, the labels, the Hide My Email
//! addresses, and the addresses it sends as. The dialogs and the assistant
//! both change settings through this module, so only it knows that
//! Gmail's automatic reply stops before the end it stores, which labels
//! and filters a hidden address needs, and what Gmail answers when the
//! account has not granted the settings permission.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use chrono::{Local, TimeZone};
use mailrs_domain::translate::gettext;
use mailrs_domain::{
    AccountId, EpochMillis, Filter, FilterAction, FilterCriteria, Label, MailSet, Role, Vacation,
};
use mailrs_gmail::LabelColor;
use mailrs_store::Db;
use mailrs_store::rule_changes::{self, RuleChange};

use crate::actions::label_id;
use crate::hidden::{self, HiddenAddress};
use crate::{
    AccountServices, AccountSync, Accounts, AnyAutoReply, AnyRules, AutoReplyService, BackendError,
    IdentityService, RulesPlace, RulesService, SendAsAddress, SyncError, now_millis,
};

/// The user label that mail to a hidden address gets.
pub const HIDE_MY_EMAIL_LABEL: &str = "Hide My Email";

const DAY: EpochMillis = 24 * 60 * 60 * 1000;

/// What a Gmail call that needs a permission of its own gave back: every
/// settings call, and erasing mail. Gmail refuses those until the account
/// grants the permission, and the caller then asks the user for it, so the
/// refusal is a value to match on rather than an error to take apart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Permitted<T> {
    Done(T),
    /// Gmail wants the permission before it answers.
    NeedsPermission,
}

impl<T> Permitted<T> {
    /// The value, or `None` when Gmail wants the permission first.
    pub fn done(self) -> Option<T> {
        match self {
            Permitted::Done(value) => Some(value),
            Permitted::NeedsPermission => None,
        }
    }
}

/// Gmail's automatic reply for one account, in whole days. Gmail stops
/// replying at a moment rather than at the end of a day, so this holds the
/// last day it answers on and the module does the conversion.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AutomaticReply {
    pub enabled: bool,
    pub subject: String,
    /// Plain text. Gmail gets an HTML copy with the same lines.
    pub body: String,
    /// Reply only to people in the account's contacts.
    pub contacts_only: bool,
    /// Reply only to people in the account's Workspace domain. The dialogs
    /// leave this as Gmail has it.
    pub domain_only: bool,
    /// Any time on the first day Gmail replies. Reading one back gives
    /// local midnight.
    pub first_day: Option<EpochMillis>,
    /// Any time on the last day Gmail replies, that day included.
    pub last_day: Option<EpochMillis>,
}

impl AutomaticReply {
    fn from_gmail(vacation: &Vacation) -> AutomaticReply {
        AutomaticReply {
            enabled: vacation.enabled,
            subject: vacation.subject.clone(),
            body: vacation.body.clone(),
            contacts_only: vacation.contacts_only,
            domain_only: vacation.domain_only,
            first_day: vacation.start.map(midnight),
            // Gmail stops at `end`; the last day it answers on is the one
            // that moment falls after.
            last_day: vacation.end.map(|end| midnight(end - 1)),
        }
    }

    fn to_gmail(&self) -> Vacation {
        Vacation {
            enabled: self.enabled,
            subject: self.subject.clone(),
            body: self.body.clone(),
            contacts_only: self.contacts_only,
            domain_only: self.domain_only,
            start: self.first_day.map(midnight),
            end: self.last_day.map(next_midnight),
        }
    }
}

/// What replacing a rule came to.
#[derive(Debug)]
pub enum Replaced {
    /// The new rule runs in place of the old one.
    Swapped(Filter),
    /// The server made the new rule but refused to delete the old one, so
    /// both run until someone deletes one.
    BothRun { new: Filter, error: SyncError },
}

/// An account's rules as the Rules dialog lists them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleList {
    pub rules: Vec<Filter>,
    /// Blocks the server holds that nobody here wrote, shown read-only.
    pub elsewhere: Vec<String>,
    pub place: RulesPlace,
    /// The rules are Gmail's own, which reads their words its own way.
    pub gmail: bool,
    /// The rules that run on this computer beside the server's, by id.
    pub here: Vec<String>,
    /// The server is not answering: the list is the last one read, with
    /// the changes waiting to go out applied.
    pub waiting: bool,
}

/// What sending the waiting rule changes came to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SentRules {
    pub sent: usize,
    /// The server's words for each waiting change it refused.
    pub refused: Vec<String>,
    /// The script of the person's own that the next waiting change would
    /// replace on a server that runs one script and cannot include it.
    /// The change stays waiting until the person says to replace it
    /// (`take_over_rules`).
    pub would_replace: Option<String>,
}

pub struct AccountSettings<A: Accounts> {
    accounts: Arc<A>,
    db: Db,
    /// The rules last read from each account's server, so the list can
    /// still show them while the server does not answer.
    last_rules: Mutex<HashMap<AccountId, RuleList>>,
}

/// The value, or an early return when Gmail wants the permission first.
macro_rules! done {
    ($call:expr) => {
        match permitted($call)? {
            Permitted::Done(value) => value,
            Permitted::NeedsPermission => return Ok(Permitted::NeedsPermission),
        }
    };
}

impl<A: Accounts> AccountSettings<A> {
    pub fn new(accounts: Arc<A>, db: Db) -> Self {
        AccountSettings {
            accounts,
            db,
            last_rules: Mutex::new(HashMap::new()),
        }
    }

    /// The automatic reply the server holds, in whole days.
    pub async fn automatic_reply(
        &self,
        account_id: AccountId,
    ) -> Result<Permitted<AutomaticReply>, SyncError> {
        let vacation = done!(self.auto_reply_service(account_id)?.vacation().await);
        Ok(Permitted::Done(AutomaticReply::from_gmail(&vacation)))
    }

    /// Stores the automatic reply. Gmail keeps answering until the midnight
    /// after `last_day`.
    pub async fn set_automatic_reply(
        &self,
        account_id: AccountId,
        reply: &AutomaticReply,
    ) -> Result<Permitted<()>, SyncError> {
        let service = self.auto_reply_service(account_id)?;
        permitted(service.set_vacation(&reply.to_gmail()).await)
    }

    /// The rules, where they run, and whether the server is answering.
    pub async fn rule_list(&self, account_id: AccountId) -> Result<Permitted<RuleList>, SyncError> {
        let rules = self.rules_service(account_id)?;
        let queued = self
            .db
            .read(move |c| rule_changes::queued(c, account_id))
            .await?;
        let mut list = match rules.listing().await {
            Ok((filters, elsewhere)) => {
                let here = rules.kept_here().await?;
                let list = RuleList {
                    rules: filters,
                    elsewhere,
                    place: rules.place(),
                    gmail: matches!(rules, AnyRules::Google(_)),
                    here,
                    waiting: false,
                };
                self.remember_rules(account_id, Some(list.clone()));
                list
            }
            Err(BackendError::NeedsPermission) => return Ok(Permitted::NeedsPermission),
            Err(err) if err.is_transient() && rules.queues_offline() => {
                let last = self.remember_rules(account_id, None);
                let mut list = last.unwrap_or(RuleList {
                    rules: Vec::new(),
                    elsewhere: Vec::new(),
                    place: rules.place(),
                    gmail: matches!(rules, AnyRules::Google(_)),
                    here: Vec::new(),
                    waiting: true,
                });
                list.waiting = true;
                list
            }
            Err(err) => return Err(err.into()),
        };
        for queued in queued {
            match queued.change {
                RuleChange::Create(filter) if !list.rules.iter().any(|r| r.id == filter.id) => {
                    list.rules.push(filter);
                }
                RuleChange::Create(_) => {}
                RuleChange::Delete(id) => {
                    list.rules.retain(|r| r.id.as_deref() != Some(id.as_str()))
                }
            }
        }
        Ok(Permitted::Done(list))
    }

    /// Stores `list` as the last one read, or reads it back when `list` is
    /// `None`. A poisoned lock still holds a usable map.
    fn remember_rules(&self, account_id: AccountId, list: Option<RuleList>) -> Option<RuleList> {
        let mut held = self
            .last_rules
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match list {
            Some(list) => held.insert(account_id, list),
            None => held.get(&account_id).cloned(),
        }
    }

    /// The rules alone, for the assistant.
    pub async fn rules(&self, account_id: AccountId) -> Result<Permitted<Vec<Filter>>, SyncError> {
        Ok(match self.rule_list(account_id).await? {
            Permitted::Done(list) => Permitted::Done(list.rules),
            Permitted::NeedsPermission => Permitted::NeedsPermission,
        })
    }

    /// Adds a filter. The server gives the stored one an id. On a
    /// ManageSieve server that is not answering, the rule waits in the
    /// store under the id it will keep.
    pub async fn add_rule(
        &self,
        account_id: AccountId,
        rule: Filter,
    ) -> Result<Permitted<Filter>, SyncError> {
        let service = self.rules_service(account_id)?;
        match service.create_filter(&rule).await {
            Err(err) if err.is_transient() && service.queues_offline() => {
                let waiting = Filter {
                    id: Some(format!("sieve-{:016x}", rand::random::<u64>())),
                    ..rule
                };
                let queued = RuleChange::Create(waiting.clone());
                self.db
                    .write(move |c| rule_changes::enqueue(c, account_id, &queued).map(drop))
                    .await?;
                Ok(Permitted::Done(waiting))
            }
            other => permitted(other),
        }
    }

    /// The person said yes to replacing the rules script they run on a
    /// server that cannot include it; the next rule write goes ahead.
    pub async fn take_over_rules(&self, account_id: AccountId) -> Result<(), SyncError> {
        self.rules_service(account_id)?.take_over().await;
        Ok(())
    }

    /// Deletes a filter. A filter the server no longer has counts as
    /// deleted. On a ManageSieve server that is not answering, the delete
    /// waits as an add does.
    pub async fn delete_rule(
        &self,
        account_id: AccountId,
        id: &str,
    ) -> Result<Permitted<()>, SyncError> {
        let service = self.rules_service(account_id)?;
        match delete_filter(&service, id).await {
            Err(err) if err.is_transient() && service.queues_offline() => {
                let queued = RuleChange::Delete(id.to_string());
                self.db
                    .write(move |c| rule_changes::enqueue(c, account_id, &queued).map(drop))
                    .await?;
                Ok(Permitted::Done(()))
            }
            other => permitted(other),
        }
    }

    /// Sends the changes that waited for the server, in order. It stops at
    /// a failure that may pass, and at a change that would replace the
    /// person's own script, which waits for them to say so. It drops a
    /// change the server refused, keeping its words for the caller to show.
    pub async fn send_rule_changes(&self, account_id: AccountId) -> Result<SentRules, SyncError> {
        let service = self.rules_service(account_id)?;
        let queued = self
            .db
            .read(move |c| rule_changes::queued(c, account_id))
            .await?;
        let mut sent = SentRules::default();
        for queued in queued {
            let answer = match &queued.change {
                RuleChange::Create(filter) => service.create_filter(filter).await.map(drop),
                RuleChange::Delete(id) => delete_filter(&service, id).await,
            };
            match answer {
                Ok(()) => sent.sent += 1,
                Err(err) if err.is_transient() => break,
                Err(BackendError::WouldReplace { script }) => {
                    sent.would_replace = Some(script);
                    break;
                }
                // The server's own words, without the English the error's
                // Display puts before them.
                Err(BackendError::Refused(words)) => sent.refused.push(words),
                Err(err) => sent.refused.push(err.to_string()),
            }
            let seq = queued.seq;
            self.db
                .write(move |c| rule_changes::dequeue(c, seq))
                .await?;
        }
        Ok(sent)
    }

    /// Puts `rule` in the place of `old`. Gmail cannot change a filter, so
    /// this creates the new one first and deletes the old one after it:
    /// a failed create leaves the old rule running and answers the error,
    /// and a failed delete answers `Replaced::BothRun`. A rule that
    /// matches and does what `old` does stays as it is, since Gmail
    /// refuses a filter identical to one it has. A read-only rule is
    /// refused.
    pub async fn replace_rule(
        &self,
        account_id: AccountId,
        old: &Filter,
        rule: Filter,
    ) -> Result<Permitted<Replaced>, SyncError> {
        if rule.criteria == old.criteria && rule.action == old.action {
            return Ok(Permitted::Done(Replaced::Swapped(old.clone())));
        }
        if old.read_only {
            return Err(SyncError::Backend(BackendError::Refused(gettext(
                "Made elsewhere. Change it where you made it.",
            ))));
        }
        let old_id = old
            .id
            .as_deref()
            .ok_or(SyncError::Backend(BackendError::NotFound))?;
        let rules = self.rules_service(account_id)?;
        permitted(replace_via(&rules, &self.db, account_id, old_id, rule).await)
    }

    /// Sends mail from `email` straight to the Trash from now on.
    pub async fn block_sender(
        &self,
        account_id: AccountId,
        email: &str,
    ) -> Result<Permitted<Filter>, SyncError> {
        self.add_rule(account_id, Filter::block(email)).await
    }

    /// Creates a user label. Slashes nest it, as in Gmail: "Work/Clients".
    pub async fn create_label(
        &self,
        account_id: AccountId,
        name: &str,
    ) -> Result<Permitted<Label>, SyncError> {
        permitted(self.sync(account_id)?.create_label(name).await)
    }

    /// Renames a label, and the labels nested under it along with it.
    pub async fn rename_label(
        &self,
        account_id: AccountId,
        id: &str,
        name: &str,
    ) -> Result<Permitted<()>, SyncError> {
        permitted(self.sync(account_id)?.rename_label(id, name).await)
    }

    /// Gives a label one of Gmail's colours.
    pub async fn recolor_label(
        &self,
        account_id: AccountId,
        id: &str,
        color: LabelColor,
    ) -> Result<Permitted<()>, SyncError> {
        permitted(self.sync(account_id)?.set_label_color(id, color).await)
    }

    /// How many conversations in the whole mailbox carry the label, for
    /// the question before deleting it.
    pub async fn label_threads(
        &self,
        account_id: AccountId,
        id: &str,
    ) -> Result<Permitted<u64>, SyncError> {
        permitted(self.sync(account_id)?.label_threads(id).await)
    }

    /// Deletes a label. Its mail stays, without the label.
    pub async fn delete_label(
        &self,
        account_id: AccountId,
        id: &str,
    ) -> Result<Permitted<()>, SyncError> {
        permitted(self.sync(account_id)?.delete_label(id).await)
    }

    /// Makes a new hidden address of `account_email`, the address of
    /// `account_id`, that none of `taken` uses. Mail to it gets the Hide
    /// My Email label, which this creates when the account lacks it. The
    /// caller keeps what comes back.
    pub async fn create_hidden_address(
        &self,
        account_id: AccountId,
        account_email: &str,
        note: &str,
        taken: &[HiddenAddress],
    ) -> Result<Permitted<HiddenAddress>, SyncError> {
        let address = hidden::fresh(account_email, taken)
            .map_err(|_| SyncError::NotAnAddress(account_email.to_string()))?;
        let rules = self.rules_service(account_id)?;
        let label = done!(
            label_id(
                self.accounts.as_ref(),
                &self.db,
                account_id,
                HIDE_MY_EMAIL_LABEL,
                true,
            )
            .await
        );
        let created = done!(rules.create_filter(&labels(&address, &label)).await);
        Ok(Permitted::Done(HiddenAddress {
            account: account_email.to_string(),
            address,
            note: note.trim().to_string(),
            created: now_millis(),
            active: true,
            label_filter: created.id,
            trash_filter: None,
        }))
    }

    /// Turns a hidden address on or off. Off adds the filter that trashes
    /// its mail; on drops that filter again. The caller keeps the address
    /// that comes back in place of `hidden`.
    pub async fn set_hidden_address_active(
        &self,
        account_id: AccountId,
        hidden: &HiddenAddress,
        active: bool,
    ) -> Result<Permitted<HiddenAddress>, SyncError> {
        let rules = self.rules_service(account_id)?;
        let trash_filter = match (active, hidden.trash_filter.clone()) {
            (true, Some(id)) => {
                done!(delete_filter(&rules, &id).await);
                None
            }
            (false, None) => done!(rules.create_filter(&trashes(&hidden.address)).await).id,
            (_, current) => current,
        };
        Ok(Permitted::Done(HiddenAddress {
            active,
            trash_filter,
            ..hidden.clone()
        }))
    }

    /// Drops a hidden address's filters. Mail to it then arrives like any
    /// other mail, and the caller forgets the address.
    pub async fn delete_hidden_address(
        &self,
        account_id: AccountId,
        hidden: &HiddenAddress,
    ) -> Result<Permitted<()>, SyncError> {
        let rules = self.rules_service(account_id)?;
        for id in [&hidden.label_filter, &hidden.trash_filter]
            .into_iter()
            .flatten()
        {
            done!(delete_filter(&rules, id).await);
        }
        Ok(Permitted::Done(()))
    }

    /// Every address the account may send mail from, its own included,
    /// with the display name and signature the server keeps for each.
    pub async fn send_as(&self, account_id: AccountId) -> Result<Vec<SendAsAddress>, SyncError> {
        Ok(self.services(account_id)?.identities.identities().await?)
    }

    /// The name the account's server puts on its outgoing mail, if one is
    /// set.
    pub async fn display_name(&self, account_id: AccountId) -> Result<Option<String>, SyncError> {
        let addresses = self.send_as(account_id).await?;
        Ok(addresses
            .into_iter()
            .find(|address| address.default)
            .and_then(|address| address.name))
    }

    /// The signature of the default address, as plain text.
    pub async fn signature(&self, account_id: AccountId) -> Result<Option<String>, SyncError> {
        let addresses = self.send_as(account_id).await?;
        Ok(addresses
            .into_iter()
            .find(|address| address.default)
            .map(|address| address.signature)
            .filter(|text| !text.is_empty()))
    }

    /// The account's masked addresses, newest first.
    pub async fn masked_addresses(
        &self,
        account_id: AccountId,
    ) -> Result<Vec<crate::masked::MaskedAddress>, SyncError> {
        Ok(self.jmap(account_id)?.masked_addresses().await?)
    }

    /// A new masked address of `account_id` for `site`, with `note` saying
    /// where it was given out.
    pub async fn create_masked_address(
        &self,
        account_id: AccountId,
        site: &str,
        note: &str,
    ) -> Result<crate::masked::MaskedAddress, SyncError> {
        Ok(self.jmap(account_id)?.make_masked(site, note).await?)
    }

    pub async fn set_masked_state(
        &self,
        account_id: AccountId,
        id: &str,
        state: crate::masked::MaskedState,
    ) -> Result<(), SyncError> {
        Ok(self.jmap(account_id)?.set_masked(id, state).await?)
    }

    /// The account's JMAP adapter, when its session makes masked addresses.
    fn jmap(&self, account_id: AccountId) -> Result<crate::Jmap<crate::AnyJmap>, SyncError> {
        match &self.services(account_id)?.mail {
            crate::AnyMail::Jmap(adapter) if adapter.masked_email() => Ok(adapter.clone()),
            _ => Err(BackendError::Unsupported.into()),
        }
    }

    fn sync(&self, account_id: AccountId) -> Result<Arc<AccountSync>, SyncError> {
        self.accounts
            .account(account_id)
            .ok_or(SyncError::UnknownAccount(account_id))
    }

    fn services(&self, account_id: AccountId) -> Result<AccountServices, SyncError> {
        self.accounts
            .services(account_id)
            .ok_or(SyncError::UnknownAccount(account_id))
    }

    fn rules_service(&self, account_id: AccountId) -> Result<AnyRules, SyncError> {
        self.services(account_id)?
            .rules
            .ok_or(SyncError::Backend(BackendError::Unsupported))
    }

    fn auto_reply_service(&self, account_id: AccountId) -> Result<AnyAutoReply, SyncError> {
        self.services(account_id)?
            .auto_reply
            .ok_or(SyncError::Backend(BackendError::Unsupported))
    }
}

/// A refusal for a missing permission, as a value. Service calls answer a
/// `BackendError` and the label calls a `SyncError`; both come here.
fn permitted<T>(result: Result<T, impl Into<SyncError>>) -> Result<Permitted<T>, SyncError> {
    match result.map_err(Into::<SyncError>::into) {
        Ok(value) => Ok(Permitted::Done(value)),
        Err(SyncError::Backend(BackendError::NeedsPermission)) => Ok(Permitted::NeedsPermission),
        Err(err) => Err(err),
    }
}

/// Deletes filter `id`. A filter the server no longer has counts as
/// deleted, so a hidden address whose filter went elsewhere still turns
/// off and on.
async fn delete_filter(rules: &impl RulesService, id: &str) -> Result<(), BackendError> {
    match rules.delete_filter(id).await {
        Ok(()) | Err(BackendError::NotFound) => Ok(()),
        Err(err) => Err(err),
    }
}

/// Puts `rule` in the place of `old_id` through `rules`. An adapter that
/// replaces in place does it in one call. Gmail cannot, so the new rule
/// is created first and the old one deleted after it. A ManageSieve
/// server that does not answer queues the edit as a create and a delete,
/// which the minute timer sends once it does.
pub(crate) async fn replace_via(
    rules: &impl RulesService,
    db: &Db,
    account_id: AccountId,
    old_id: &str,
    rule: Filter,
) -> Result<Replaced, SyncError> {
    let rule = Filter { id: None, ..rule };
    match rules.replace_filter(old_id, &rule).await {
        Ok(new) => return Ok(Replaced::Swapped(new)),
        Err(BackendError::Unsupported) => {}
        Err(err) if err.is_transient() && rules.queues_offline() => {
            let new = Filter {
                id: Some(format!("sieve-{:016x}", rand::random::<u64>())),
                ..rule
            };
            let (create, delete) = (
                RuleChange::Create(new.clone()),
                RuleChange::Delete(old_id.to_string()),
            );
            db.write(move |c| {
                rule_changes::enqueue(c, account_id, &create)?;
                rule_changes::enqueue(c, account_id, &delete)
            })
            .await?;
            return Ok(Replaced::Swapped(new));
        }
        Err(err) => return Err(err.into()),
    }
    let new = rules.create_filter(&rule).await?;
    Ok(match delete_filter(rules, old_id).await {
        Ok(()) => Replaced::Swapped(new),
        Err(err) => Replaced::BothRun {
            new,
            error: err.into(),
        },
    })
}

/// The filter that files mail to `address` in the server mailbox `label_id`.
fn labels(address: &str, label_id: &str) -> Filter {
    Filter {
        id: None,
        criteria: to(address),
        action: FilterAction {
            add: vec![MailSet::Mailbox(label_id.to_string())],
            ..FilterAction::default()
        },
        ..Filter::default()
    }
}

/// The filter that sends mail to `address` to the Trash, skipping the Inbox.
fn trashes(address: &str) -> Filter {
    Filter {
        id: None,
        criteria: to(address),
        action: FilterAction {
            add: vec![MailSet::Role(Role::Trash)],
            remove: vec![MailSet::Role(Role::Inbox)],
            forward: None,
        },
        ..Filter::default()
    }
}

fn to(address: &str) -> FilterCriteria {
    FilterCriteria {
        to: Some(address.to_string()),
        ..FilterCriteria::default()
    }
}

/// Local midnight at the start of the day after the one `at` falls in.
/// A day the clocks change on is 23 or 25 hours long, so this counts in
/// days, not hours.
fn next_midnight(at: EpochMillis) -> EpochMillis {
    Local
        .timestamp_millis_opt(at)
        .single()
        .and_then(|when| when.date_naive().succ_opt())
        .and_then(|day| day.and_hms_opt(0, 0, 0))
        .and_then(|start| Local.from_local_datetime(&start).earliest())
        .map(|start| start.timestamp_millis())
        .unwrap_or(at + DAY)
}

/// Local midnight at the start of the day `at` falls in.
fn midnight(at: EpochMillis) -> EpochMillis {
    Local
        .timestamp_millis_opt(at)
        .single()
        .map(|when| when.date_naive())
        .and_then(|day| day.and_hms_opt(0, 0, 0))
        .and_then(|start| Local.from_local_datetime(&start).earliest())
        .map(|start| start.timestamp_millis())
        .unwrap_or(at)
}
