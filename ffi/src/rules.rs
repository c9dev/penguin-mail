//! Rules for Swift: an account's rules in plain words, the form that adds
//! or edits one, and the saves. The work and the words are
//! `mailrs_client::rules::run`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};

use futures::future::LocalBoxFuture;
use mailrs_client::offered::Filing;
use mailrs_client::rules::run::{self, Loaded, Saved};
use mailrs_client::rules::{RuleForm, Unshown, from, now};
use mailrs_domain::{Account, Filter, Label, MailRoute, SenderDomain};
use mailrs_sync::rules::run_now::{Progress, RunPlan};

use crate::listing::ThreadKey;
use crate::owner::Owned;
use crate::{FfiError, PenguinMail};

/// Lets this crate's tests hold an answer back until the window closed.
#[cfg(feature = "fake")]
pub trait RulesHold: Send + Sync {
    /// Awaited once the work is done and before the answer is formed.
    fn answering(&self) -> Option<futures::future::BoxFuture<'static, ()>>;
}

#[cfg(feature = "fake")]
type Holding = Arc<dyn RulesHold>;
#[cfg(not(feature = "fake"))]
type Holding = std::convert::Infallible;

static NEXT_RULES: AtomicU64 = AtomicU64::new(0);

/// A write the person has been asked about, to repeat once they agree.
struct Pending {
    editing: Option<Filter>,
    filter: Filter,
}

pub(crate) struct OpenRules {
    account: i64,
    closed: Cell<bool>,
    /// The rule the form edits, and what its form cannot show.
    editing: RefCell<Option<(Filter, Unshown)>>,
    /// The latest form asked for: an answer for an earlier one is dropped.
    forms: Cell<u64>,
    pending: RefCell<Option<Pending>>,
    /// The rules the list last showed, in its order, and the account's
    /// labels then: what Run Rule Now and Run All Rules Now run.
    listed: RefCell<(Vec<Filter>, Vec<Label>)>,
    /// The run the person is setting up or watching.
    run: RefCell<Running>,
    #[cfg(feature = "fake")]
    hold: Option<Holding>,
}

/// One Run Rule Now or Run All Rules Now page.
#[derive(Default)]
struct Running {
    /// The check or the run now going, or the last one: a newer check
    /// cancels it.
    progress: Arc<Progress>,
    /// Counts the checks, so the answer of one the folder changed under is
    /// dropped.
    generation: u64,
    plan: Option<RunPlan>,
    /// What the last run did, for Undo.
    recorded: Vec<mailrs_sync::Recorded>,
}

impl Running {
    /// Stops the check or the run now going, and forgets what the check
    /// found.
    fn stop(&mut self) {
        self.progress.cancel.store(true, Ordering::Relaxed);
        self.generation += 1;
        self.plan = None;
    }
}

/// One rule that would change mail, as a check found it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RunRowData {
    pub criteria: String,
    pub action: String,
    /// "3 messages".
    pub count: String,
}

/// What a check of the mail in a folder came to.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum RunCheck {
    Plan {
        rows: Vec<RunRowData>,
        notes: Vec<String>,
        can_run: bool,
    },
    Failed {
        line: String,
    },
    /// A newer check, a cancel or the window closing came first.
    Nothing,
}

/// What a run came to.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum RunOutcome {
    /// `changed` offers Undo; `failed` says why part of it failed.
    Ran {
        changed: Option<String>,
        failed: Option<String>,
    },
    Failed {
        line: String,
    },
    Nothing,
}

/// A rule in the list.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RuleRowData {
    pub id: Option<String>,
    pub criteria: String,
    pub action: String,
    pub note: Option<String>,
    pub read_only: bool,
    pub off: bool,
    pub edit_name: String,
    pub delete_name: String,
    /// Why Run Rule Now cannot run it, or none when it can.
    pub run_blocked: Option<String>,
    /// What a screen reader calls the rule's menu.
    pub options_name: String,
}

/// A line with a link to read more.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct BannerData {
    pub line: String,
    pub url: String,
    pub label: String,
}

/// The rules list.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RulesPageData {
    pub title: String,
    pub banner: Option<BannerData>,
    pub description: Option<String>,
    pub waiting: Option<String>,
    pub rows: Vec<RuleRowData>,
    pub elsewhere_title: String,
    pub elsewhere_help: String,
    pub elsewhere: Vec<String>,
    pub empty: Option<String>,
    pub new_rule: String,
    /// "Run All Rules Now", while there are rules to run.
    pub run_all: Option<String>,
    /// The folders a run can look in, by name; `plan_run` takes the index.
    pub places: Vec<String>,
    /// "Run Rule Now".
    pub run_one: String,
    /// "What Would Change".
    pub plan_title: String,
}

/// What asking for the list came to. UniFFI cannot box a variant's
/// record, and one answer is made per open of the window.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
#[allow(clippy::large_enum_variant)]
pub enum RulesLoad {
    List {
        page: RulesPageData,
    },
    NeedsPermission {
        heading: String,
        body: String,
    },
    Problem {
        heading: String,
        line: String,
    },
    /// The window is gone.
    Nothing,
}

/// A label or folder a rule can apply.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RuleLabelData {
    pub id: String,
    pub name: String,
}

/// The form's fields as they open. The sender is one of three modes: 0 any,
/// 1 contains `from`, 2 the domain in `from`.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RuleFormInput {
    pub sender_mode: u32,
    pub from: String,
    pub include_subdomains: bool,
    pub to: String,
    pub subject: String,
    pub has_words: String,
    pub not_words: String,
    pub has_attachment: bool,
    pub skip_inbox: bool,
    pub mark_read: bool,
    pub star: bool,
    /// The id of the label or folder, or none.
    pub label: Option<String>,
    pub never_spam: bool,
    pub trash: bool,
}

/// What the form shows about the message it starts from.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RuleSourceData {
    pub heading: String,
    pub detail: String,
    /// What "Sender Contains" starts with, and "Sender Domain".
    pub sender: String,
    pub domain: String,
    pub recipient_title: String,
    pub any_recipient: String,
    pub recipients: Vec<String>,
    pub use_subject_title: String,
    pub subject: String,
    pub subject_usable: bool,
    pub attachment_usable: bool,
}

/// Where creating a rule from a selection stands.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum RuleFromData {
    /// Open Rules on `account` and ask its form for a rule based on `message`.
    Open { account: i64, message: ThreadKey },
    /// Say why not.
    Refused { line: String },
}

/// The form and what it offers.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RuleFormData {
    pub title: String,
    pub verb: String,
    pub sender_modes: Vec<String>,
    pub label_title: String,
    pub no_label: String,
    pub labels: Vec<RuleLabelData>,
    pub never_spam_offered: bool,
    pub unshown_note: Option<String>,
    /// The message a new rule starts from, when it does.
    pub source: Option<RuleSourceData>,
    pub fields: RuleFormInput,
}

/// How a save or a delete ended.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum RuleSaved {
    Added {
        line: String,
    },
    Saved {
        line: String,
    },
    BothRun {
        line: String,
    },
    NeedsPermission {
        heading: String,
        body: String,
    },
    /// Ask first: Penguin Mail's rules would take a script's place.
    WouldReplace {
        heading: String,
        body: String,
    },
    /// The form is missing something, in words.
    Refused {
        line: String,
    },
    Failed {
        line: String,
    },
    /// The window is gone, or the form has nothing to save.
    Nothing,
}

/// A Rules window Swift has open. Dropping it closes the window.
#[derive(uniffi::Object)]
pub struct RulesHandle {
    mail: Weak<PenguinMail>,
    key: u64,
}

fn input_of(form: &RuleForm) -> RuleFormInput {
    let (mode, from, subdomains) = match &form.sender_domain {
        Some(d) => (2, d.domain.clone(), d.include_subdomains),
        None if form.from.is_empty() => (0, String::new(), false),
        None => (1, form.from.clone(), false),
    };
    RuleFormInput {
        sender_mode: mode,
        from,
        include_subdomains: subdomains,
        to: form.to.clone(),
        subject: form.subject.clone(),
        has_words: form.has_words.clone(),
        not_words: form.not_words.clone(),
        has_attachment: form.has_attachment,
        skip_inbox: form.skip_inbox,
        mark_read: form.mark_read,
        star: form.star,
        label: form.label.clone(),
        never_spam: form.never_spam,
        trash: form.trash,
    }
}

fn form_of(input: RuleFormInput) -> RuleForm {
    RuleForm {
        from: if input.sender_mode == 1 {
            input.from.clone()
        } else {
            String::new()
        },
        sender_domain: (input.sender_mode == 2).then(|| SenderDomain {
            domain: input.from.trim().to_ascii_lowercase(),
            include_subdomains: input.include_subdomains,
        }),
        to: input.to,
        subject: input.subject,
        has_words: input.has_words,
        not_words: input.not_words,
        has_attachment: input.has_attachment,
        skip_inbox: input.skip_inbox,
        mark_read: input.mark_read,
        star: input.star,
        label: input.label,
        never_spam: input.never_spam,
        trash: input.trash,
    }
}

/// What the account, its route, its labels and how it files say.
struct Facts {
    account: Account,
    route: Option<MailRoute>,
    labels: Vec<Label>,
    filing: Filing,
}

async fn facts(owned: &Owned, id: i64) -> Option<Facts> {
    let (account, labels, route) = owned
        .core
        .read(move |c| {
            let Some(account) = mailrs_store::accounts::account(c, id)? else {
                return Ok(None);
            };
            let labels = mailrs_store::labels::list_labels(c, id)?;
            let facts = mailrs_client::account_status::read_facts(c)?;
            Ok(Some((
                account,
                labels,
                facts.google.get(&id).map(|s| s.route()),
            )))
        })
        .await
        .ok()
        .flatten()?;
    let running = owned.core.account(id);
    let offers = mailrs_client::offered::offers_for(running.as_ref().map(|s| s.services()));
    Some(Facts {
        account,
        route,
        labels: run::user_labels(labels),
        filing: Filing::of([offers]),
    })
}

#[uniffi::export]
impl PenguinMail {
    /// Opens Rules for `account`, or nothing when it is gone or has no mail.
    pub async fn open_rules(
        self: Arc<Self>,
        account: i64,
    ) -> Result<Option<Arc<RulesHandle>>, FfiError> {
        self.open_rules_with(account, None).await
    }
}

#[uniffi::export]
impl PenguinMail {
    /// The person answered Replace to `RulesWouldReplace`: Penguin Mail's
    /// rules take the place of their script on `account`'s server, and the
    /// changes that waited go out now. Returns a line for each one the
    /// server refused, for the toast.
    pub async fn replace_waiting_rules(&self, account: i64) -> Result<Vec<String>, FfiError> {
        self.run(move |owned| -> LocalBoxFuture<'static, Vec<String>> {
            Box::pin(async move {
                mailrs_client::rules::tick::replace_and_send(&owned.core, account).await
            })
        })
        .await
    }

    /// Which message a rule would start from, for the rows selected or the
    /// conversation on screen: open Rules on its account and ask for its
    /// form, or say why there is none.
    pub async fn rule_from(&self, keys: Vec<ThreadKey>) -> Result<RuleFromData, FfiError> {
        self.run(move |owned| -> LocalBoxFuture<'static, RuleFromData> {
            Box::pin(async move {
                if let Err(line) = from::selection(keys.len()) {
                    return RuleFromData::Refused { line };
                }
                let Some(key) = keys.into_iter().next() else {
                    return RuleFromData::Refused {
                        line: from::gone_line(),
                    };
                };
                let settings = owned.settings.settings();
                let (account, thread, id) = (key.account, key.thread_id, key.message_id);
                let loaded = owned
                    .core
                    .read(move |c| {
                        let email = mailrs_store::accounts::account(c, account)?.map(|a| a.email);
                        let messages =
                            mailrs_store::messages::thread_messages(c, account, &thread)?;
                        Ok((email, messages))
                    })
                    .await;
                let Ok((email, messages)) = loaded else {
                    return RuleFromData::Refused {
                        line: from::gone_line(),
                    };
                };
                let mine: Vec<String> = email
                    .map(|email| {
                        settings
                            .senders(&email)
                            .into_iter()
                            .map(|a| a.email)
                            .collect()
                    })
                    .unwrap_or_default();
                match from::choose(&messages, id.as_deref(), &mine) {
                    Ok(message) => RuleFromData::Open {
                        account: message.account_id,
                        message: ThreadKey {
                            account: message.account_id,
                            thread_id: message.thread_id.clone(),
                            message_id: Some(message.id),
                        },
                    },
                    Err(line) => RuleFromData::Refused { line },
                }
            })
        })
        .await
    }
}

impl PenguinMail {
    /// [`PenguinMail::open_rules`], with `hold` deciding when each answer
    /// leaves the owner, for this crate's tests.
    #[cfg(feature = "fake")]
    pub async fn open_rules_holding(
        self: Arc<Self>,
        account: i64,
        hold: Arc<dyn RulesHold>,
    ) -> Result<Option<Arc<RulesHandle>>, FfiError> {
        self.open_rules_with(account, Some(hold)).await
    }

    async fn open_rules_with(
        self: Arc<Self>,
        account: i64,
        hold: Option<Holding>,
    ) -> Result<Option<Arc<RulesHandle>>, FfiError> {
        let key = NEXT_RULES.fetch_add(1, Ordering::Relaxed);
        let opened = self
            .run(move |owned| -> LocalBoxFuture<'static, bool> {
                Box::pin(async move {
                    let found = owned
                        .core
                        .read(move |c| mailrs_store::accounts::account(c, account))
                        .await
                        .ok()
                        .flatten();
                    if !found.is_some_and(|a| a.provider.serves_mail()) {
                        return false;
                    }
                    #[cfg(not(feature = "fake"))]
                    let _ = hold;
                    owned.rules_open.borrow_mut().insert(
                        key,
                        Rc::new(OpenRules {
                            account,
                            closed: Cell::new(false),
                            listed: RefCell::default(),
                            run: RefCell::default(),
                            editing: RefCell::default(),
                            forms: Cell::new(0),
                            pending: RefCell::default(),
                            #[cfg(feature = "fake")]
                            hold,
                        }),
                    );
                    true
                })
            })
            .await?;
        Ok(opened.then(|| {
            Arc::new(RulesHandle {
                mail: Arc::downgrade(&self),
                key,
            })
        }))
    }
}

impl RulesHandle {
    async fn ask<T: Clone + Send + 'static>(
        &self,
        gone: T,
        job: impl FnOnce(Rc<Owned>, Rc<OpenRules>) -> LocalBoxFuture<'static, T> + Send + 'static,
    ) -> Result<T, FfiError> {
        let key = self.key;
        let mail = self.mail.upgrade().ok_or(FfiError::Closed)?;
        mail.run(move |owned| -> LocalBoxFuture<'static, T> {
            Box::pin(async move {
                let Some(open) = owned.rules_open.borrow().get(&key).cloned() else {
                    return gone.clone();
                };
                let answer = job(Rc::clone(&owned), Rc::clone(&open)).await;
                #[cfg(feature = "fake")]
                if let Some(hold) = &open.hold
                    && let Some(wait) = hold.answering()
                {
                    wait.await;
                }
                if open.closed.get() { gone } else { answer }
            })
        })
        .await
    }
}

fn saved(answer: Saved) -> RuleSaved {
    match answer {
        Saved::Added(line) => RuleSaved::Added { line },
        Saved::Saved(line) => RuleSaved::Saved { line },
        Saved::BothRun(line) => RuleSaved::BothRun { line },
        Saved::NeedsPermission { heading, body } => RuleSaved::NeedsPermission { heading, body },
        Saved::WouldReplace { heading, body, .. } => RuleSaved::WouldReplace { heading, body },
        Saved::Failed(line) => RuleSaved::Failed { line },
    }
}

#[uniffi::export]
impl RulesHandle {
    /// The rules, or why there are none to show.
    pub async fn load(&self) -> Result<RulesLoad, FfiError> {
        self.ask(RulesLoad::Nothing, |owned, open| {
            Box::pin(async move {
                let Some(f) = facts(&owned, open.account).await else {
                    return RulesLoad::Nothing;
                };
                let answer = match run::load(&owned.core, &f.account).await {
                    Loaded::List(list) => {
                        open.listed.replace((list.rules.clone(), f.labels.clone()));
                        let shown_here = owned.core.demo
                            && std::env::var("MAILRS_DEMO_SWITCH")
                                .is_ok_and(|stage| stage == "rules-here");
                        let page = run::page(&f.account, f.route, &list, &f.labels, shown_here);
                        RulesLoad::List {
                            page: RulesPageData {
                                title: page.title,
                                banner: page.banner.map(|b| BannerData {
                                    line: b.line,
                                    url: b.link.to_string(),
                                    label: b.label,
                                }),
                                description: page.description,
                                waiting: page.waiting,
                                rows: page
                                    .rows
                                    .into_iter()
                                    .map(|r| RuleRowData {
                                        id: r.id,
                                        criteria: r.criteria,
                                        action: r.action,
                                        note: r.note,
                                        read_only: r.read_only,
                                        off: r.off,
                                        edit_name: r.edit_name,
                                        delete_name: r.delete_name,
                                        run_blocked: r.run_blocked,
                                        options_name: r.options_name,
                                    })
                                    .collect(),
                                elsewhere_title: page.elsewhere_title,
                                elsewhere_help: page.elsewhere_help,
                                elsewhere: page.elsewhere,
                                empty: page.empty,
                                new_rule: mailrs_domain::translate::gettext("New Rule"),
                                run_all: page.run_all,
                                places: page.places,
                                run_one: now::run_title(false),
                                plan_title: now::plan_title(),
                            },
                        }
                    }
                    Loaded::NeedsPermission { heading, body } => {
                        RulesLoad::NeedsPermission { heading, body }
                    }
                    Loaded::Problem { heading, line } => RulesLoad::Problem { heading, line },
                    Loaded::NotSyncing(line) => RulesLoad::Problem {
                        heading: mailrs_domain::translate::gettext("Could Not Load the Rules"),
                        line,
                    },
                };
                if open.closed.get() {
                    RulesLoad::Nothing
                } else {
                    answer
                }
            })
        })
        .await
    }

    /// The form for a new rule, or for the rule `editing` names. `from`
    /// names the message a new rule starts from: its sender and the
    /// choices of its recipients and subject come with the form. Only the
    /// latest form asked for answers; an earlier one comes back as nothing.
    pub async fn form(
        &self,
        editing: Option<String>,
        from: Option<ThreadKey>,
    ) -> Result<Option<RuleFormData>, FfiError> {
        self.ask(None, move |owned, open| {
            Box::pin(async move {
                let ticket = open.forms.get() + 1;
                open.forms.set(ticket);
                let f = facts(&owned, open.account).await?;
                let rule = match &editing {
                    Some(id) => match run::load(&owned.core, &f.account).await {
                        Loaded::List(list) => {
                            Some(list.rules.into_iter().find(|r| r.id.as_ref() == Some(id))?)
                        }
                        _ => return None,
                    },
                    None => None,
                };
                let based = match (&from, &rule) {
                    (Some(key), None) => {
                        let (account, thread, id) =
                            (key.account, key.thread_id.clone(), key.message_id.clone());
                        let messages = owned
                            .core
                            .read(move |c| {
                                mailrs_store::messages::thread_messages(c, account, &thread)
                            })
                            .await
                            .ok()?;
                        let chosen = messages.iter().find(|m| Some(&m.id) == id.as_ref())?;
                        Some(from::source(chosen))
                    }
                    _ => None,
                };
                // A form asked for since is the one the person is waiting for.
                if open.forms.get() != ticket {
                    return None;
                }
                let (setup, mut form, unshown) =
                    run::form(&f.account, f.route, f.filing, &f.labels, rule.as_ref());
                if let Some(source) = &based {
                    form.from = source.sender.clone();
                    form.sender_domain = None;
                }
                let mut fields = input_of(&form);
                if let Some(source) = &based {
                    fields.sender_mode = u32::from(!source.sender.is_empty());
                    fields.include_subdomains = true;
                }
                // A new rule keeps nothing unshown.
                open.editing.replace(rule.map(|rule| (rule, unshown)));
                open.pending.replace(None);
                Some(RuleFormData {
                    title: setup.title,
                    verb: setup.verb,
                    sender_modes: setup.sender_modes,
                    label_title: setup.label_title,
                    no_label: setup.no_label,
                    labels: setup
                        .labels
                        .into_iter()
                        .map(|(id, name)| RuleLabelData { id, name })
                        .collect(),
                    never_spam_offered: setup.never_spam,
                    unshown_note: setup.unshown_note,
                    source: based.map(|s| RuleSourceData {
                        heading: s.heading,
                        detail: s.detail,
                        sender: s.sender,
                        domain: s.domain,
                        recipient_title: s.recipient_title,
                        any_recipient: s.any_recipient,
                        recipients: s.recipients,
                        use_subject_title: s.use_subject_title,
                        subject: s.subject,
                        subject_usable: s.subject_usable,
                        attachment_usable: s.attachment_usable,
                    }),
                    fields,
                })
            })
        })
        .await
    }

    /// Checks the form and saves it: a new rule, or the one the form was
    /// opened on.
    pub async fn save(&self, form: RuleFormInput) -> Result<RuleSaved, FfiError> {
        self.ask(RuleSaved::Nothing, move |owned, open| {
            Box::pin(async move {
                let Some(f) = facts(&owned, open.account).await else {
                    return RuleSaved::Nothing;
                };
                let (editing, unshown) = match open.editing.borrow().clone() {
                    Some((rule, unshown)) => (Some(rule), unshown),
                    None => (None, Unshown::default()),
                };
                let filter = match run::check(&form_of(form), &unshown) {
                    Ok(filter) => filter,
                    Err(line) => return RuleSaved::Refused { line },
                };
                let answer =
                    run::save(&owned.core, &f.account, editing.clone(), filter.clone()).await;
                if matches!(answer, Saved::WouldReplace { .. }) {
                    open.pending.replace(Some(Pending { editing, filter }));
                }
                saved(answer)
            })
        })
        .await
    }

    /// Replaces the script the person runs with Penguin Mail's rules, then
    /// repeats the save that was refused.
    pub async fn replace_and_retry(&self) -> Result<RuleSaved, FfiError> {
        self.ask(RuleSaved::Nothing, |owned, open| {
            Box::pin(async move {
                let Some(pending) = open.pending.take() else {
                    return RuleSaved::Nothing;
                };
                let Some(f) = facts(&owned, open.account).await else {
                    return RuleSaved::Nothing;
                };
                if let Err(line) = run::take_over(&owned.core, &f.account).await {
                    return RuleSaved::Failed { line };
                }
                saved(run::save(&owned.core, &f.account, pending.editing, pending.filter).await)
            })
        })
        .await
    }

    /// Deletes the rule `id`.
    pub async fn delete(&self, id: String) -> Result<RuleSaved, FfiError> {
        self.ask(RuleSaved::Nothing, move |owned, open| {
            Box::pin(async move {
                let Some(f) = facts(&owned, open.account).await else {
                    return RuleSaved::Nothing;
                };
                saved(run::delete(&owned.core, &f.account, id).await)
            })
        })
        .await
    }

    /// Checks what running the rule at `rule`, an index into the list, or
    /// every rule for none, would do to the mail stored in the folder at
    /// `place`, an index into the page's places. A newer check or a cancel
    /// makes this one answer nothing.
    pub async fn plan_run(&self, rule: Option<u32>, place: u32) -> Result<RunCheck, FfiError> {
        self.ask(RunCheck::Nothing, move |owned, open| {
            Box::pin(async move {
                let (rules, labels) = open.listed.borrow().clone();
                let rules = match rule {
                    Some(index) => match rules.get(index as usize) {
                        Some(one) => vec![one.clone()],
                        None => return RunCheck::Nothing,
                    },
                    None => rules,
                };
                let Some((_, place)) = now::places(&labels).into_iter().nth(place as usize) else {
                    return RunCheck::Nothing;
                };
                let progress: Arc<Progress> = Arc::default();
                let generation = {
                    let mut run = open.run.borrow_mut();
                    run.progress.cancel.store(true, Ordering::Relaxed);
                    run.progress = Arc::clone(&progress);
                    run.generation += 1;
                    run.plan = None;
                    run.generation
                };
                let planned = owned
                    .core
                    .plan_rules(open.account, rules, place, progress)
                    .await;
                let mut run = open.run.borrow_mut();
                if run.generation != generation || run.progress.cancelled() {
                    return RunCheck::Nothing;
                }
                match planned {
                    Ok(plan) => {
                        let view = now::plan_view(&plan, |id| {
                            labels
                                .iter()
                                .find(|l| l.id == id)
                                .map(|l| l.name.replace('/', " › "))
                        });
                        run.plan = Some(plan);
                        RunCheck::Plan {
                            rows: view
                                .rows
                                .into_iter()
                                .map(|row| RunRowData {
                                    criteria: row.criteria,
                                    action: row.action,
                                    count: row.count,
                                })
                                .collect(),
                            notes: view.notes,
                            can_run: view.can_run,
                        }
                    }
                    Err(err) => RunCheck::Failed {
                        line: now::check_failed(&err),
                    },
                }
            })
        })
        .await
    }

    /// Cancel: a check stops and answers nothing, and a run stops between
    /// batches, keeping what it did so far.
    pub async fn cancel_run(&self) -> Result<(), FfiError> {
        self.ask((), |_, open| {
            Box::pin(async move {
                open.run.borrow_mut().stop();
            })
        })
        .await
    }

    /// How far the run has come, from 0 to 1, for its progress bar.
    pub async fn run_progress(&self) -> Result<f64, FfiError> {
        self.ask(0.0, |_, open| {
            Box::pin(async move {
                let run = open.run.borrow();
                let total = run.progress.total.load(Ordering::Relaxed).max(1);
                run.progress.done.load(Ordering::Relaxed) as f64 / total as f64
            })
        })
        .await
    }

    /// Runs what the last check found. Its answer says how many messages
    /// changed, which `undo_run` takes back.
    pub async fn run_now(&self) -> Result<RunOutcome, FfiError> {
        self.ask(RunOutcome::Nothing, |owned, open| {
            Box::pin(async move {
                let progress: Arc<Progress> = Arc::default();
                let plan = {
                    let mut run = open.run.borrow_mut();
                    run.progress = Arc::clone(&progress);
                    run.plan.take()
                };
                let Some(plan) = plan else {
                    return RunOutcome::Nothing;
                };
                match owned.core.apply_rules(plan, progress).await {
                    Ok(done) => {
                        let said = now::ran(&done);
                        open.run.borrow_mut().recorded = done.recorded;
                        RunOutcome::Ran {
                            changed: said.changed,
                            failed: said.failed,
                        }
                    }
                    Err(err) => RunOutcome::Failed {
                        line: now::run_failed(&err),
                    },
                }
            })
        })
        .await
    }

    /// Takes the last run back. Answers what it says, or none when there
    /// is nothing to take back.
    pub async fn undo_run(&self) -> Result<Option<String>, FfiError> {
        self.ask(None, |owned, open| {
            Box::pin(async move {
                let recorded = std::mem::take(&mut open.run.borrow_mut().recorded);
                if recorded.is_empty() {
                    return None;
                }
                Some(match owned.core.undo_rules(recorded).await {
                    Ok(undone) => now::undone(&undone),
                    Err(err) => now::run_failed(&err),
                })
            })
        })
        .await
    }

    /// Closes the window: answers still on their way are dropped, a check
    /// stops, and a run stops between batches, keeping what it did so far.
    pub fn close(&self) {
        let Some(mail) = self.mail.upgrade() else {
            return;
        };
        let key = self.key;
        mail.post(move |owned| {
            if let Some(open) = owned.rules_open.borrow_mut().remove(&key) {
                open.closed.set(true);
                open.run.borrow_mut().stop();
            }
        });
    }
}

impl Drop for RulesHandle {
    fn drop(&mut self) {
        self.close();
    }
}
