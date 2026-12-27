//! The label and folder picker for Swift: the rows for the mail a window
//! has selected, how each is marked, and what choosing one does. The rows
//! and their words are `mailrs_client::filing::picker`.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};

use futures::future::LocalBoxFuture;
use mailrs_client::filing::picker::{
    self, Choice, Input, Mark, Picker, filing_choice, move_choice, shown_name,
};
use mailrs_client::offered::{Filing, offers_for};
use mailrs_client::press::Press;
use mailrs_domain::translate::{gettext, with_reason};
use mailrs_domain::{AccountId, Label, LabelKind, Target};
use mailrs_sync::{MailAction, NewLabels};

use crate::accounts::MailboxKey;
use crate::actions::{ActOutcome, Do, act_do, acting, prepare};
use crate::listing::ThreadKey;
use crate::owner::Owned;
use crate::{FfiError, PenguinMail};

/// Lets this crate's tests hold the answer back until the picker closed.
#[cfg(feature = "fake")]
pub trait LabelPickerHold: Send + Sync {
    /// Awaited once the rows are worked out and before they are answered.
    fn answering(&self) -> Option<futures::future::BoxFuture<'static, ()>>;
}

#[cfg(feature = "fake")]
type Holding = Arc<dyn LabelPickerHold>;
#[cfg(not(feature = "fake"))]
type Holding = std::convert::Infallible;

static NEXT_PICKER: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, PartialEq, Eq)]
enum PickerKind {
    /// Labels or folders, whichever the account files by.
    File,
    /// The same rows, where a label also takes the mail out of the mailbox
    /// it is shown in.
    Move,
    /// An Outlook account's tags.
    Tags,
}

pub(crate) struct OpenPicker {
    keys: Vec<ThreadKey>,
    from: MailboxKey,
    kind: PickerKind,
    closed: Cell<bool>,
    /// The picker as `rows` last worked it out.
    picker: RefCell<Option<Picker>>,
    #[cfg(feature = "fake")]
    hold: Option<Holding>,
}

/// Whether the mail a row names carries its label.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum PickMarkKind {
    On,
    Off,
    Mixed,
}

impl From<Mark> for PickMarkKind {
    fn from(mark: Mark) -> Self {
        match mark {
            Mark::On => PickMarkKind::On,
            Mark::Off => PickMarkKind::Off,
            Mark::Mixed => PickMarkKind::Mixed,
        }
    }
}

/// One row of the picker.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct LabelPickRow {
    pub id: String,
    pub name: String,
    /// What a screen reader says for the row.
    pub spoken: String,
    pub mark: PickMarkKind,
    /// A row the mail already sits in cannot take it again.
    pub enabled: bool,
    /// A tag's color, "#rrggbb", for the dot beside its name.
    pub color: Option<String>,
}

impl From<picker::PickRow> for LabelPickRow {
    fn from(row: picker::PickRow) -> Self {
        LabelPickRow {
            id: row.id,
            name: row.name,
            spoken: row.spoken,
            mark: row.mark.into(),
            enabled: row.enabled,
            color: row.color,
        }
    }
}

/// What the picker shows.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct LabelPickerData {
    /// "Labels" or "Move to folder".
    pub title: String,
    pub placeholder: String,
    pub no_match: String,
    /// Why there is nothing to pick, when there is not.
    pub message: Option<String>,
    /// Whether Move to Inbox is offered, and whether it can be pressed.
    pub move_to_inbox: Option<bool>,
    /// The words of New Label or New Folder, when one is offered.
    pub new_item: Option<String>,
    pub rows: Vec<LabelPickRow>,
}

/// The question before a pick that makes labels some accounts lack.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CreateAsk {
    pub heading: String,
    pub body: String,
    pub create: String,
    /// Only where the label exists, when some accounts hold it.
    pub only_existing: Option<String>,
}

/// What a pick came to: the change, or a question first.
#[derive(Debug, Clone, Default, PartialEq, Eq, uniffi::Record)]
pub struct LabelPickOutcome {
    pub outcome: ActOutcome,
    pub ask: Option<CreateAsk>,
}

/// A picker Swift has open. Dropping it closes it.
#[derive(uniffi::Object)]
pub struct LabelPickerHandle {
    mail: Weak<PenguinMail>,
    key: u64,
}

fn data(picker: &Picker) -> LabelPickerData {
    LabelPickerData {
        title: picker.title.clone(),
        placeholder: picker.placeholder.clone(),
        no_match: picker.no_match.clone(),
        message: picker.message.clone(),
        move_to_inbox: picker.move_to_inbox,
        new_item: picker.new_item.clone(),
        rows: picker.find("").into_iter().map(Into::into).collect(),
    }
}

#[uniffi::export]
impl PenguinMail {
    /// Opens the picker for `keys`, picked from `from`.
    pub async fn open_label_picker(
        self: Arc<Self>,
        keys: Vec<ThreadKey>,
        from: MailboxKey,
    ) -> Result<Arc<LabelPickerHandle>, FfiError> {
        self.open_label_picker_with(keys, from, PickerKind::File, None)
            .await
    }

    /// Opens the picker as Move to, which on an account with labels also
    /// takes the mail out of `from`.
    pub async fn open_move_picker(
        self: Arc<Self>,
        keys: Vec<ThreadKey>,
        from: MailboxKey,
    ) -> Result<Arc<LabelPickerHandle>, FfiError> {
        self.open_label_picker_with(keys, from, PickerKind::Move, None)
            .await
    }

    /// Opens the Tags picker for `keys`, picked from `from`: the tags of
    /// their Outlook account, each put on or taken off by `pick`.
    pub async fn open_tag_picker(
        self: Arc<Self>,
        keys: Vec<ThreadKey>,
        from: MailboxKey,
    ) -> Result<Arc<LabelPickerHandle>, FfiError> {
        self.open_label_picker_with(keys, from, PickerKind::Tags, None)
            .await
    }
}

impl PenguinMail {
    /// [`PenguinMail::open_label_picker`], with `hold` deciding when the
    /// rows leave the owner, for this crate's tests.
    #[cfg(feature = "fake")]
    pub async fn open_label_picker_holding(
        self: Arc<Self>,
        keys: Vec<ThreadKey>,
        from: MailboxKey,
        hold: Arc<dyn LabelPickerHold>,
    ) -> Result<Arc<LabelPickerHandle>, FfiError> {
        self.open_label_picker_with(keys, from, PickerKind::File, Some(hold))
            .await
    }

    async fn open_label_picker_with(
        self: Arc<Self>,
        keys: Vec<ThreadKey>,
        from: MailboxKey,
        kind: PickerKind,
        hold: Option<Holding>,
    ) -> Result<Arc<LabelPickerHandle>, FfiError> {
        let key = NEXT_PICKER.fetch_add(1, Ordering::Relaxed);
        self.run(move |owned| -> LocalBoxFuture<'static, ()> {
            Box::pin(async move {
                #[cfg(not(feature = "fake"))]
                let _ = hold;
                owned.pickers.borrow_mut().insert(
                    key,
                    Rc::new(OpenPicker {
                        keys,
                        from,
                        kind,
                        closed: Cell::new(false),
                        picker: RefCell::default(),
                        #[cfg(feature = "fake")]
                        hold,
                    }),
                );
            })
        })
        .await?;
        Ok(Arc::new(LabelPickerHandle {
            mail: Arc::downgrade(&self),
            key,
        }))
    }
}

impl LabelPickerHandle {
    fn mail(&self) -> Result<Arc<PenguinMail>, FfiError> {
        self.mail.upgrade().ok_or(FfiError::Closed)
    }
}

#[uniffi::export]
impl LabelPickerHandle {
    /// The picker for the mail it was opened on, or nothing once closed.
    pub async fn rows(&self) -> Result<Option<LabelPickerData>, FfiError> {
        let key = self.key;
        self.mail()?
            .run(
                move |owned| -> LocalBoxFuture<'static, Result<Option<LabelPickerData>, FfiError>> {
                    Box::pin(async move {
                        let Some(open) = owned.pickers.borrow().get(&key).cloned() else {
                            return Ok(None);
                        };
                        let worked = work_out(&owned, &open).await?;
                        held(&open).await;
                        if open.closed.get() {
                            return Ok(None);
                        }
                        let shown = data(&worked);
                        *open.picker.borrow_mut() = Some(worked);
                        Ok(Some(shown))
                    })
                },
            )
            .await?
    }

    /// The rows a typed `text` leaves.
    pub async fn find(&self, text: String) -> Result<Vec<LabelPickRow>, FfiError> {
        let key = self.key;
        self.mail()?
            .run(move |owned| -> LocalBoxFuture<'static, Vec<LabelPickRow>> {
                Box::pin(async move {
                    let Some(open) = owned.pickers.borrow().get(&key).cloned() else {
                        return Vec::new();
                    };
                    let rows = match open.picker.borrow().as_ref() {
                        Some(picker) => picker.find(&text),
                        None => Vec::new(),
                    };
                    rows.into_iter().map(Into::into).collect()
                })
            })
            .await
    }

    /// Does what choosing the row `row` means: moves the mail there, or
    /// puts the label on, or takes it off. `create` answers the question a
    /// first pick may come back with: true makes the label where it is
    /// missing, false files only the mail whose account has it.
    pub async fn pick(
        &self,
        row: String,
        create: Option<bool>,
    ) -> Result<LabelPickOutcome, FfiError> {
        let key = self.key;
        let mail = self.mail()?;
        let listener = Arc::clone(&mail.listener);
        mail.run(
            move |owned| -> LocalBoxFuture<'static, Result<LabelPickOutcome, FfiError>> {
                Box::pin(async move {
                    let Some(open) = owned.pickers.borrow().get(&key).cloned() else {
                        return Ok(LabelPickOutcome::default());
                    };
                    pick(&owned, listener, &open, row, create).await
                })
            },
        )
        .await?
    }

    /// Moves the mail to its account's Inbox.
    pub async fn move_to_inbox(&self) -> Result<ActOutcome, FfiError> {
        let key = self.key;
        let mail = self.mail()?;
        let listener = Arc::clone(&mail.listener);
        mail.run(
            move |owned| -> LocalBoxFuture<'static, Result<ActOutcome, FfiError>> {
                Box::pin(async move {
                    let Some(open) = owned.pickers.borrow().get(&key).cloned() else {
                        return Ok(ActOutcome::default());
                    };
                    let prepared = prepare(&owned, open.keys.clone(), &open.from).await?;
                    let Some(account) = prepared.reach.targets.first().map(|t| t.account_id) else {
                        return Ok(ActOutcome::default());
                    };
                    let inbox = mailrs_sync::Mailbox::Standard {
                        account_id: account,
                        which: mailrs_sync::mailbox::Standard::Inbox,
                    };
                    let Ok(triage) = mailrs_client::moving::move_action(&prepared.mailbox, &inbox)
                    else {
                        return Ok(ActOutcome::default());
                    };
                    if open.closed.get() {
                        return Ok(ActOutcome::default());
                    }
                    act_do(
                        owned,
                        listener,
                        Do::Press(Press::Label(triage)),
                        open.keys.clone(),
                        open.from.clone(),
                    )
                    .await
                })
            },
        )
        .await?
    }

    /// Makes a label or folder called `name` in the mail's account and
    /// files the mail under it.
    pub async fn create_and_apply(&self, name: String) -> Result<ActOutcome, FfiError> {
        let key = self.key;
        let mail = self.mail()?;
        let listener = Arc::clone(&mail.listener);
        mail.run(
            move |owned| -> LocalBoxFuture<'static, Result<ActOutcome, FfiError>> {
                Box::pin(async move {
                    let Some(open) = owned.pickers.borrow().get(&key).cloned() else {
                        return Ok(ActOutcome::default());
                    };
                    create_and_apply(&owned, listener, &open, name).await
                })
            },
        )
        .await?
    }

    /// Closes the picker: the rows still on their way are dropped.
    pub fn close(&self) {
        let Some(mail) = self.mail.upgrade() else {
            return;
        };
        let key = self.key;
        mail.post(move |owned| {
            if let Some(open) = owned.pickers.borrow_mut().remove(&key) {
                open.closed.set(true);
            }
        });
    }
}

impl Drop for LabelPickerHandle {
    fn drop(&mut self) {
        self.close();
    }
}

/// How many of the targets carry each label, by label id (by lower-cased
/// name when the mail spans accounts).
async fn carried(
    owned: &Owned,
    targets: &[Target],
    labels: &HashMap<AccountId, Vec<Label>>,
    by_name: bool,
) -> HashMap<String, usize> {
    let wanted = targets.to_vec();
    let found: Vec<(AccountId, Vec<String>)> = owned
        .core
        .read(move |c| {
            let mut out = Vec::new();
            for target in &wanted {
                let mut ids: BTreeSet<String> = BTreeSet::new();
                match &target.message_id {
                    Some(message) => {
                        let held = mailrs_store::messages::memberships_of(
                            c,
                            target.account_id,
                            std::slice::from_ref(message),
                        )?;
                        ids.extend(held.into_values().flat_map(|m| m.mailboxes));
                    }
                    None => {
                        for message in mailrs_store::messages::thread_messages(
                            c,
                            target.account_id,
                            &target.thread_id,
                        )? {
                            ids.extend(message.held.mailboxes);
                        }
                    }
                }
                out.push((target.account_id, ids.into_iter().collect()));
            }
            Ok(out)
        })
        .await
        .unwrap_or_default();
    let mut counts: HashMap<String, usize> = HashMap::new();
    for (account, ids) in found {
        for id in ids {
            let key = match by_name {
                true => labels
                    .get(&account)
                    .and_then(|all| all.iter().find(|l| l.id == id && l.kind == LabelKind::User))
                    .map(|l| l.name.to_lowercase()),
                false => Some(id),
            };
            if let Some(key) = key {
                *counts.entry(key).or_default() += 1;
            }
        }
    }
    counts
}

async fn work_out(owned: &Rc<Owned>, open: &OpenPicker) -> Result<Picker, FfiError> {
    let prepared = prepare(owned, open.keys.clone(), &open.from).await?;
    let targets = prepared.reach.targets.clone();
    let accounts: Vec<AccountId> = targets.iter().map(|t| t.account_id).collect();
    let labels: HashMap<AccountId, Vec<Label>> = prepared
        .read
        .mail
        .iter()
        .map(|(account, labels)| (account.id, labels.clone()))
        .collect();
    let shown: HashMap<AccountId, BTreeSet<String>> = prepared
        .read
        .visible
        .iter()
        .map(|(account, labels)| (account.id, labels.iter().map(|l| l.id.clone()).collect()))
        .collect();
    let across = {
        let mut unique = accounts.clone();
        unique.sort_unstable();
        unique.dedup();
        unique.len() > 1
    };
    let carried = carried(
        owned,
        &targets,
        &labels,
        across && open.kind != PickerKind::Tags,
    )
    .await;
    let offers =
        |id: AccountId| offers_for(owned.core.account(id).as_ref().map(|sync| sync.services()));
    let labels_of = |id: AccountId| labels.get(&id).cloned().unwrap_or_default();
    if open.kind == PickerKind::Tags {
        return Ok(picker::tags(&accounts, targets.len(), &labels_of, &carried));
    }
    let hidden_of = |id: AccountId| {
        let shown = shown.get(&id);
        labels_of(id)
            .into_iter()
            .map(|l| l.id)
            .filter(|label| shown.is_some_and(|shown| !shown.contains(label)))
            .collect()
    };
    Ok(picker::open(&Input {
        accounts: &accounts,
        targets: targets.len(),
        labels: &labels_of,
        hidden: &hidden_of,
        offers: &offers,
        from: &prepared.mailbox,
        carried: &carried,
    }))
}

/// What choosing the label or folder `id` does in this picker.
fn press_for(
    open: &OpenPicker,
    filing: Filing,
    account: AccountId,
    id: &str,
    name: &str,
    applied: bool,
) -> Press {
    match open.kind {
        PickerKind::Move => move_choice(filing, account, id, name, applied),
        PickerKind::File | PickerKind::Tags => filing_choice(filing, id, name, applied),
    }
}

async fn pick(
    owned: &Rc<Owned>,
    listener: Arc<dyn crate::events::EngineListener>,
    open: &OpenPicker,
    row: String,
    create: Option<bool>,
) -> Result<LabelPickOutcome, FfiError> {
    let kept = open.picker.borrow().clone();
    let worked = match kept {
        Some(worked) => worked,
        None => work_out(owned, open).await?,
    };
    let Some(chosen) = worked.row(&row).cloned() else {
        return Ok(LabelPickOutcome::default());
    };
    if !chosen.enabled || open.closed.get() {
        return Ok(LabelPickOutcome::default());
    }
    if !worked.across {
        let applied = picker::choice(worked.filing, chosen.mark) == Choice::Remove;
        let Some(account) = open.keys.first().map(|key| key.account) else {
            return Ok(LabelPickOutcome::default());
        };
        let press = press_for(
            open,
            worked.filing,
            account,
            &chosen.id,
            &chosen.name,
            applied,
        );
        let outcome = act_do(
            Rc::clone(owned),
            listener,
            Do::Press(press),
            open.keys.clone(),
            open.from.clone(),
        )
        .await?;
        return Ok(LabelPickOutcome { outcome, ask: None });
    }
    // Mail from several accounts goes by name: an account without the label
    // gets one only if the person says so.
    let prepared = prepare(owned, open.keys.clone(), &open.from).await?;
    let targets = prepared.reach.targets.clone();
    let from = prepared.reach.mailbox.moved_from();
    let names_in = |id: AccountId| -> Vec<String> {
        prepared
            .read
            .mail
            .iter()
            .find(|(account, _)| account.id == id)
            .map(|(_, labels)| labels.iter().map(|l| l.name.clone()).collect())
            .unwrap_or_default()
    };
    let removing = picker::choice(worked.filing, chosen.mark) == Choice::Remove;
    let name = chosen.id.clone();
    let (add, remove) = match removing {
        true => (vec![], vec![name]),
        false => (vec![name], vec![]),
    };
    let plan = NewLabels::plan(&targets, &add, &remove, names_in);
    let mut targets = targets;
    let mut make = true;
    if !plan.is_empty() {
        let kept = plan.kept(&targets);
        match create {
            None => {
                let emails: HashMap<AccountId, String> = prepared
                    .read
                    .mail
                    .iter()
                    .map(|(account, _)| (account.id, account.email.clone()))
                    .collect();
                return Ok(LabelPickOutcome {
                    outcome: ActOutcome::default(),
                    ask: Some(CreateAsk {
                        heading: plan.heading(),
                        body: plan.who(|id| emails.get(&id).cloned().unwrap_or_default()),
                        create: gettext("Create"),
                        only_existing: (!kept.is_empty()).then(|| gettext("Only Where It Exists")),
                    }),
                });
            }
            Some(true) => {}
            Some(false) => {
                targets = kept;
                make = false;
            }
        }
    }
    if open.closed.get() {
        return Ok(LabelPickOutcome::default());
    }
    let action = MailAction::Label {
        add,
        remove,
        create: make,
    };
    let outcome = acting(owned, listener, &prepared, open.keys.clone()).run(targets, action, from);
    Ok(LabelPickOutcome { outcome, ask: None })
}

async fn create_and_apply(
    owned: &Rc<Owned>,
    listener: Arc<dyn crate::events::EngineListener>,
    open: &OpenPicker,
    name: String,
) -> Result<ActOutcome, FfiError> {
    let prepared = prepare(owned, open.keys.clone(), &open.from).await?;
    let mut accounts: Vec<AccountId> = prepared
        .reach
        .targets
        .iter()
        .map(|t| t.account_id)
        .collect();
    accounts.sort_unstable();
    accounts.dedup();
    let [account] = accounts.as_slice() else {
        return Ok(ActOutcome::default());
    };
    let account = *account;
    let filing = Filing::of([offers_for(
        owned
            .core
            .account(account)
            .as_ref()
            .map(|sync| sync.services()),
    )]);
    let Some(sync) = owned.core.account(account) else {
        return Ok(ActOutcome {
            toast: Some(gettext("That account is not connected")),
            ..ActOutcome::default()
        });
    };
    let wanted = name.trim().to_string();
    if wanted.is_empty() {
        return Ok(ActOutcome::default());
    }
    let made = owned
        .core
        .call_for(account, async move { sync.create_label(&wanted).await })
        .await;
    let label = match made {
        Ok(label) => label,
        Err(err) => {
            return Ok(ActOutcome {
                toast: Some(with_reason(&filing.create_failed(), &err, &[])),
                ..ActOutcome::default()
            });
        }
    };
    owned.accounts_changed();
    if open.closed.get() {
        return Ok(ActOutcome::default());
    }
    let press = press_for(
        open,
        filing,
        account,
        &label.id,
        &shown_name(&label.name),
        false,
    );
    act_do(
        Rc::clone(owned),
        listener,
        Do::Press(press),
        open.keys.clone(),
        open.from.clone(),
    )
    .await
}

#[cfg(feature = "fake")]
async fn held(open: &OpenPicker) {
    if let Some(hold) = &open.hold
        && let Some(wait) = hold.answering()
    {
        wait.await;
    }
}

#[cfg(not(feature = "fake"))]
async fn held(_open: &OpenPicker) {}
