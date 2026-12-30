//! Mail actions: the changes a person or the assistant makes to mail, such as
//! archiving, flagging in a colour, or setting a reminder. The window and the
//! assistant both call this module, so the two cannot drift apart. It keeps
//! the undo stack and reports what happened instead of showing anything.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use mailrs_domain::translate::{fill, gettext};
use mailrs_domain::{AccountId, Applied, EpochMillis, FlagColor, Folder, MailSet, Role, Target};
use mailrs_store::reminders::{self, Reminder};
use mailrs_store::{Db, flags, follow_ups, labels, messages, threads};

use crate::account::Snapshot;
use crate::account::carry::CopyOut;
use crate::mailbox::Mailbox;
use crate::ops::undo_ops;
use crate::{
    AccountServices, AccountSync, BackendError, MailBackend, MailOp, MovedFrom, OneClick,
    Permitted, SyncEngine, SyncError, TriageAction,
};

pub(crate) mod carry;
mod categorize;
mod labelling;
mod returning;
mod smart_trash;

pub use categorize::Categorized;
pub use labelling::NewLabels;
pub use returning::Returned;

/// The folders Undo places mail in, most specific first. Archive is left
/// out: All Mail holds archived mail too, and Undo only needs to know
/// whether mail went to the Junk or the Trash since.
const PLACES: [Folder; 3] = [Folder::Junk, Folder::Trash, Folder::AllMail];

/// Finds the sync handle of a connected account.
pub trait Accounts: Send + Sync + 'static {
    /// `None` when the account is not syncing.
    fn account(&self, account_id: AccountId) -> Option<Arc<AccountSync>>;

    /// The services the account is served by, `None` when it is not
    /// syncing. A module that needs a calendar, contacts or rules takes
    /// its own from here rather than asking `AccountSync`, which syncs mail.
    fn services(&self, account_id: AccountId) -> Option<AccountServices> {
        self.account(account_id).map(|sync| sync.services().clone())
    }
}

impl Accounts for SyncEngine {
    fn account(&self, account_id: AccountId) -> Option<Arc<AccountSync>> {
        SyncEngine::account(self, account_id).ok()
    }
}

/// The id of the label called `name` in `account_id`, ignoring case. With
/// `create`, makes the label when the account has none by that name.
pub(crate) async fn label_id<A: Accounts>(
    accounts: &A,
    db: &Db,
    account_id: AccountId,
    name: &str,
    create: bool,
) -> Result<String, SyncError> {
    let known = db.read(move |c| labels::list_labels(c, account_id)).await?;
    if let Some(label) = known.iter().find(|l| l.name.eq_ignore_ascii_case(name)) {
        return Ok(label.id.clone());
    }
    if !create {
        return Err(SyncError::NoLabel(name.to_string()));
    }
    let sync = accounts
        .account(account_id)
        .ok_or(SyncError::UnknownAccount(account_id))?;
    Ok(sync.create_label(name).await?.id)
}

/// A change to mail. Each one runs on every target on its own, so one
/// failure leaves the other targets changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MailAction {
    /// A label change: archive, trash, junk, read, a label by id, and so on.
    Triage(TriageAction),
    /// Stars the targets and colours the flag, or with `None` takes both off.
    Flag(Option<FlagColor>),
    /// Archives the targets and brings them back to the inbox at `at`.
    Remind { at: EpochMillis },
    /// Drops the targets' reminders and puts them back in the inbox now.
    CancelReminder,
    /// Mutes the targets, so the replies that follow go to the Archive
    /// (Gmail's filter or the engine files them), or with `false` unmutes
    /// them and puts them back in the inbox.
    Mute { muted: bool },
    /// Adds and removes labels by name. Adding a name the account lacks
    /// creates that label when `create` holds and skips the name when it
    /// does not; removing one it lacks fails. Ask with [`NewLabels`] before
    /// setting `create`, since a new label shows up in Gmail everywhere.
    Label {
        add: Vec<String>,
        remove: Vec<String>,
        create: bool,
    },
    /// Takes the targets out of Follow Up until the person writes in them
    /// again. Only this computer knows about Follow Up, so Gmail hears
    /// nothing of it.
    DismissFollowUp,
    /// Carries the targets to a mailbox of another account: each message
    /// lands there as a copy that keeps its marks and its arrival hour,
    /// and only once it is safe does the original leave. Targets of the
    /// destination account's own move the ordinary way. Only a label,
    /// folder or Inbox of one account can be `at`; the window asks for
    /// nothing else.
    MoveTo { at: Box<Mailbox> },
}

impl MailAction {
    /// The action in words, for a toast the person reads, with a mailbox
    /// shown by its server id.
    pub fn describe(&self) -> String {
        self.describe_named(|id| id.to_string())
    }

    /// The action in words, each server mailbox it names shown as `name`
    /// gives it.
    pub fn describe_named(&self, name: impl Fn(&str) -> String) -> String {
        match self {
            MailAction::Triage(triage) => triage.describe_named(name),
            MailAction::Flag(Some(_)) => gettext("Flag"),
            MailAction::Flag(None) => gettext("Unflag"),
            MailAction::Remind { .. } => gettext("Remind Me"),
            MailAction::CancelReminder => gettext("Cancel Reminder"),
            MailAction::Mute { muted: true } => TriageAction::Mute.describe(),
            MailAction::Mute { muted: false } => TriageAction::Unmute.describe(),
            MailAction::Label { .. } => gettext("Change labels"),
            MailAction::DismissFollowUp => gettext("Dismiss Follow-Up"),
            MailAction::MoveTo { at } => {
                fill(&gettext("Move to {mailbox}"), &[("mailbox", &at.title())])
            }
        }
    }
}

/// Whether Undo should reverse this action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum History {
    /// Puts the action on the undo stack, above the ones before it.
    Record,
    /// Leaves the stack as it was, so Undo still reverses the action
    /// before this one.
    Skip,
}

/// How many actions the undo stack holds. One pass down a screenful of
/// the list is about this many, and an action further back has had long
/// enough for Gmail's own filters, another device, or the person
/// themselves to move the mail again. Recording past the depth drops the
/// oldest, so a long session cannot grow the stack.
pub(crate) const DEPTH: usize = 20;

/// How many messages of a staged change one undo call takes back.
const STAGED_BATCH: usize = 100;

/// What an action or an undo did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Outcome {
    /// Targets that changed, in the order given.
    pub done: Vec<Target>,
    pub failed: Vec<Failure>,
    /// The action's place on the undo stack, when it went there, for an
    /// Undo that names this action and no later one.
    pub recorded: Option<Recorded>,
}

/// One recorded action, for [`MailActions::undo_this`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Recorded(u64);

impl Recorded {
    /// A record no stack holds, for the app's own tests.
    #[doc(hidden)]
    pub fn for_tests(id: u64) -> Self {
        Recorded(id)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub target: Target,
    pub error: String,
}

impl Outcome {
    /// The first failure's error, for a one-line message.
    pub fn first_error(&self) -> Option<&str> {
        self.failed.first().map(|f| f.error.as_str())
    }
}

/// How to reverse one recorded action.
struct Undo {
    /// Which action this is, for an undo that names it.
    id: u64,
    /// What ran, so an undo can say what it took back.
    action: MailAction,
    /// Each changed target with the label change that reverses it.
    relabel: Vec<Reversal>,
    /// Flag colours per message before the action: account, message, colour.
    colors: Vec<(AccountId, String, Option<FlagColor>)>,
    /// Reminders per thread before the action.
    reminders: Vec<(Target, Option<Reminder>)>,
    /// Threads the action took out of Follow Up.
    follow_ups: Vec<Target>,
    /// Mail a whole-mailbox action changed, kept on disk rather than in
    /// `relabel`, so a mailbox of any size holds one batch in memory.
    staged: Vec<Staged>,
    /// Targets carried to another account, and the way back.
    cross: Vec<CrossReversal>,
}

/// One target carried to another account, and how to bring it back.
/// Undo reads each copy's bytes out of the account they arrived in and
/// files them again where they started, then takes the copies back.
struct CrossReversal {
    target: Target,
    /// The account the copies arrived in.
    arrived: AccountId,
    /// The mailbox they were moved to, for the words when one of them
    /// will not come back.
    at: Mailbox,
    /// That mailbox's own name in the account they arrived in, which
    /// takes a copy back only while it still sits there.
    place: String,
    /// Each carried message: the name its copy landed under over there,
    /// and the place it came from.
    carried: Vec<(String, CopyOut)>,
}

/// The mailboxes Empty can erase for good. Any other role, the Inbox
/// above all, has no way in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Emptiable {
    Trash,
    Junk,
}

impl Emptiable {
    fn role(self) -> Role {
        match self {
            Emptiable::Trash => Role::Trash,
            Emptiable::Junk => Role::Junk,
        }
    }
}

/// The messages of one account a whole-mailbox action changed, as the
/// checked rows of its snapshot, and the ops that take the change back.
pub(crate) struct Staged {
    pub(crate) account_id: AccountId,
    pub(crate) snapshot: Snapshot,
    pub(crate) undo: Vec<MailOp>,
    /// The folder the snapshot listed, where the action left all of it.
    pub(crate) place: MailSet,
}

/// One target the action changed, and how to take that change back.
struct Reversal {
    target: Target,
    /// What the action gained and lost on each of the target's messages.
    /// Undo puts back what went and takes off what came, message by
    /// message, so a message the action found already read or already
    /// archived is left as it was.
    changes: Vec<Applied>,
    /// The folder the action left the target in, which `record` reads
    /// once the action has run. A target somewhere else by the time Undo
    /// comes round is one the world moved under, and Undo leaves it
    /// where it is. `None` when the store held no message of it to place,
    /// and Undo then reverses it without checking.
    folder: Option<Folder>,
}

impl Undo {
    /// Drops whatever would reverse a change to `target`'s thread. Flag
    /// colours name a message without its thread, and restoring one on a
    /// message the store has dropped does nothing, so they stay.
    fn forget(&mut self, target: &Target) {
        self.relabel.retain(|r| !same_thread(&r.target, target));
        self.reminders.retain(|(t, _)| !same_thread(t, target));
        self.follow_ups.retain(|t| !same_thread(t, target));
        // A carry is matched by the thread it left. The thread its copy
        // arrived under belongs to the other account and stays unknown
        // to the reversal, so erasing that side leaves the entry; undo
        // will find the copy gone and say so instead of guessing.
        self.cross.retain(|c| !same_thread(&c.target, target));
    }

    /// Drops the staged rows of `erased`, and a staged change with nothing
    /// left to take back. One that cannot be read stays, and its Undo
    /// reports the error.
    fn forget_staged(&mut self, erased: &[Target]) {
        self.staged.retain(|staged| {
            let mine = erased.iter().filter(|t| t.account_id == staged.account_id);
            staged.snapshot.forget(mine).unwrap_or_else(|err| {
                tracing::warn!(error = %err, "could not drop erased mail from an undo");
                true
            })
        });
    }

    /// Drops whatever would reverse a change in `account_id`.
    fn forget_account(&mut self, account_id: AccountId) {
        self.relabel.retain(|r| r.target.account_id != account_id);
        self.reminders.retain(|(t, _)| t.account_id != account_id);
        self.colors.retain(|(id, _, _)| *id != account_id);
        self.follow_ups.retain(|t| t.account_id != account_id);
        self.staged.retain(|s| s.account_id != account_id);
        // A carry touches the account it left and the one it arrived at;
        // dropping either side would orphan the other.
        self.cross
            .retain(|c| c.target.account_id != account_id && c.arrived != account_id);
    }

    /// Whether anything is left to reverse.
    fn is_empty(&self) -> bool {
        self.relabel.is_empty()
            && self.reminders.is_empty()
            && self.colors.is_empty()
            && self.follow_ups.is_empty()
            && self.staged.is_empty()
            && self.cross.is_empty()
    }
}

/// What an undo took back: the action it reversed, that action in words
/// with each mailbox named as the person named it, and what reversing it
/// did to each target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Undone {
    pub action: MailAction,
    pub words: String,
    pub outcome: Outcome,
}

pub struct MailActions<A: Accounts> {
    pub(crate) accounts: Arc<A>,
    pub(crate) db: Db,
    /// Where a one-click unsubscribe goes.
    pub(crate) one_click: OneClick,
    /// The recorded actions, oldest first. Undo takes from the end.
    stack: Mutex<VecDeque<Undo>>,
    /// The number the next recorded action gets.
    next: AtomicU64,
}

impl<A: Accounts> MailActions<A> {
    pub fn new(accounts: Arc<A>, db: Db, one_click: OneClick) -> Self {
        MailActions {
            accounts,
            db,
            one_click,
            stack: Mutex::new(VecDeque::new()),
            next: AtomicU64::new(1),
        }
    }

    /// Runs `action` on each target, carrying on past failures, as mail
    /// picked from no one place, such as a search. With `History::Record`
    /// and at least one change, it goes on top of the undo stack, and the
    /// next undo is the one that reverses it.
    pub async fn run(&self, targets: &[Target], action: MailAction, history: History) -> Outcome {
        self.run_from(targets, action, history, &MovedFrom::nowhere())
            .await
    }

    /// Runs `action` as [`Self::run`] does, on mail the person picked from
    /// `from`. On a folder account a whole conversation moved from there
    /// carries only its messages there.
    pub async fn run_from(
        &self,
        targets: &[Target],
        action: MailAction,
        history: History,
        from: &MovedFrom,
    ) -> Outcome {
        // Mail moved to a mailbox of another account: rows of that
        // account's own move the ordinary way, and the rest are carried.
        if let MailAction::MoveTo { at } = &action {
            return carry::run(self, targets, at, history, from).await;
        }
        let mut outcome = Outcome::default();
        let mut undo = Undo {
            id: self.next.fetch_add(1, Ordering::Relaxed),
            action: action.clone(),
            relabel: Vec::new(),
            colors: Vec::new(),
            reminders: Vec::new(),
            follow_ups: Vec::new(),
            staged: Vec::new(),
            cross: Vec::new(),
        };
        let resolved = self.resolve(targets, &action).await;
        // The label change goes first: it fetches threads the store lacks,
        // which gives a reminder its subject.
        // Remind Me and Mute moved the mail to the Archive, so calling a
        // reminder off or unmuting takes it back out of there, whatever
        // list shows it.
        let from = match action {
            MailAction::CancelReminder | MailAction::Mute { muted: false } => {
                MovedFrom::every(MailSet::Role(Role::Archive))
            }
            _ => from.clone(),
        };
        let triaged = self.triage_grouped(targets, &resolved, &from).await;

        let mut results: Vec<Result<(), String>> = Vec::with_capacity(targets.len());
        for (index, target) in targets.iter().enumerate() {
            let checked = resolved[index].clone().and_then(|triage| {
                let changes = triaged[index].clone()?;
                if triage.is_some() {
                    undo.relabel.push(Reversal {
                        target: target.clone(),
                        changes,
                        folder: None,
                    });
                }
                Ok(())
            });
            results.push(checked);
        }
        // What this computer keeps for the targets, such as a flag colour
        // or a reminder, goes in one write for the whole selection.
        let ready: Vec<Target> = targets
            .iter()
            .zip(&results)
            .filter(|(_, r)| r.is_ok())
            .map(|(t, _)| t.clone())
            .collect();
        if let Err(err) = self.keep_locally(ready, &action, &mut undo).await {
            let accounts: BTreeSet<AccountId> = targets.iter().map(|t| t.account_id).collect();
            let words = self.words_for(&action, accounts).await;
            let error = fill(
                &gettext("{action} failed: {reason}"),
                &[("action", &words), ("reason", &err.to_string())],
            );
            for result in results.iter_mut().filter(|r| r.is_ok()) {
                *result = Err(error.clone());
            }
        }
        for (target, result) in targets.iter().zip(results) {
            match result {
                Ok(()) => outcome.done.push(target.clone()),
                Err(error) => outcome.failed.push(Failure {
                    target: target.clone(),
                    error,
                }),
            }
        }
        if history == History::Record && !outcome.done.is_empty() {
            outcome.recorded = Some(self.record(undo).await);
        }
        outcome
    }

    /// Erases the targets from Gmail and from the store. Gmail cannot bring
    /// erased mail back, so no undo records this and the caller asks the
    /// user first. `Permitted::NeedsPermission` means the account has not
    /// granted the delete permission and nothing changed.
    pub async fn erase(&self, targets: &[Target]) -> Result<Permitted<Outcome>, SyncError> {
        let failed = |err: &SyncError| {
            fill(
                &gettext("Delete Forever failed: {reason}"),
                &[("reason", &err.to_string())],
            )
        };
        let mut results: Vec<Option<Result<(), String>>> = vec![None; targets.len()];
        let mut accounts: Vec<AccountId> = Vec::new();
        for target in targets {
            if !accounts.contains(&target.account_id) {
                accounts.push(target.account_id);
            }
        }
        // One call per account, so its messages share batches.
        for account_id in accounts {
            let members: Vec<usize> = (0..targets.len())
                .filter(|i| targets[*i].account_id == account_id)
                .collect();
            let batch: Vec<Target> = members.iter().map(|i| targets[*i].clone()).collect();
            let erased = match self.sync(account_id)?.erase_all(&batch).await {
                Ok(erased) => erased,
                Err(err) => {
                    let error = failed(&err);
                    for index in members {
                        results[index] = Some(Err(error.clone()));
                    }
                    continue;
                }
            };
            // Gmail refuses before it erases anything, so a refusal in the
            // first account to answer leaves every target as it was.
            let nothing_yet = results.iter().flatten().all(|r| r.is_err());
            let refused = erased
                .iter()
                .all(|r| matches!(r, Err(SyncError::Backend(BackendError::NeedsPermission))));
            if nothing_yet && refused {
                return Ok(Permitted::NeedsPermission);
            }
            for (index, result) in members.into_iter().zip(erased) {
                results[index] = Some(result.map_err(|err| failed(&err)));
            }
        }
        let mut outcome = Outcome::default();
        for (target, result) in targets.iter().zip(results) {
            match result {
                Some(Ok(())) => outcome.done.push(target.clone()),
                Some(Err(error)) => outcome.failed.push(Failure {
                    target: target.clone(),
                    error,
                }),
                None => {}
            }
        }
        self.forget_erased(&outcome);
        Ok(Permitted::Done(outcome))
    }

    /// Erases every message in this account's Trash after the caller confirms.
    pub async fn empty_trash(
        &self,
        account_id: AccountId,
    ) -> Result<Permitted<crate::Emptied>, SyncError> {
        self.empty(account_id, Emptiable::Trash).await
    }

    /// Erases every message in this account's `which` mailbox after the
    /// caller confirms.
    pub async fn empty(
        &self,
        account_id: AccountId,
        which: Emptiable,
    ) -> Result<Permitted<crate::Emptied>, SyncError> {
        self.sync(account_id)?
            .empty_role(which.role(), |outcome| self.forget_erased(outcome))
            .await
    }

    /// Continues through every confirmed account, including after a permission refusal.
    pub async fn empty_all(
        &self,
        accounts: &[AccountId],
        which: Emptiable,
    ) -> Vec<Result<Permitted<crate::Emptied>, SyncError>> {
        let mut results = Vec::with_capacity(accounts.len());
        for account in accounts {
            results.push(self.empty(*account, which).await);
        }
        results
    }

    /// Whether the account has the mailbox `which` names. An IMAP server
    /// may have no Junk folder, and then there is nothing to empty.
    pub fn has_mailbox(&self, account_id: AccountId, which: Emptiable) -> bool {
        self.sync(account_id)
            .is_ok_and(|sync| sync.has_mailbox(which.role()))
    }

    fn forget_erased(&self, outcome: &Outcome) {
        let mut stack = self.lock();
        for undo in stack.iter_mut() {
            for target in &outcome.done {
                undo.forget(target);
            }
            undo.forget_staged(&outcome.done);
        }
        stack.retain(|undo| !undo.is_empty());
    }

    /// Applies each target's label change, one Gmail call per account
    /// rather than one per target, and gives back what changed on each
    /// target's messages in the order the targets came in. Targets an
    /// account refuses fail together; the other accounts still go through.
    async fn triage_grouped(
        &self,
        targets: &[Target],
        resolved: &[Result<Option<TriageAction>, String>],
        from: &MovedFrom,
    ) -> Vec<Result<Vec<Applied>, String>> {
        let mut results: Vec<Result<Vec<Applied>, String>> = vec![Ok(Vec::new()); targets.len()];
        for (triage, members) in group_by_account(targets, resolved) {
            let mut batch: Vec<Target> = members.iter().map(|i| targets[*i].clone()).collect();
            let account_id = batch[0].account_id;
            if triage == TriageAction::Trash {
                let approved: Vec<Target> = from
                    .sent
                    .iter()
                    .filter(|sent| {
                        sent.account_id == account_id
                            && batch
                                .iter()
                                .any(|t| t.message_id.is_none() && t.thread_id == sent.thread_id)
                    })
                    .cloned()
                    .collect();
                batch.extend(approved);
            }
            let done = match self.sync(account_id) {
                Ok(sync) => sync.triage_all(&batch, &triage, from.of(account_id)).await,
                Err(err) => Err(err),
            };
            match done {
                Ok(changes) => {
                    for index in members {
                        let target = &targets[index];
                        results[index] = Ok(changes
                            .iter()
                            .filter(|c| covers(target, c))
                            .cloned()
                            .collect());
                    }
                }
                Err(err) => {
                    let accounts = BTreeSet::from([batch[0].account_id]);
                    let words = self
                        .words_for(&MailAction::Triage(triage.clone()), accounts)
                        .await;
                    let message = fill(
                        &gettext("{action} failed: {reason}"),
                        &[("action", &words), ("reason", &err.to_string())],
                    );
                    for index in members {
                        results[index] = Err(message.clone());
                    }
                }
            }
        }
        results
    }

    /// The per-target work that follows the label change: the reminder or
    /// the flag colour, and the note Undo needs.
    /// The part of an action only this computer keeps, for every target
    /// the label change took: the reminder, the flag colour, or the Follow
    /// Up dismissal. One transaction covers the whole selection, and what
    /// it replaced goes into `undo`.
    async fn keep_locally(
        &self,
        targets: Vec<Target>,
        action: &MailAction,
        undo: &mut Undo,
    ) -> Result<(), SyncError> {
        if targets.is_empty() {
            return Ok(());
        }
        match action {
            MailAction::Remind { at } => {
                undo.reminders
                    .extend(self.set_reminders(targets, Some(*at)).await?);
            }
            MailAction::CancelReminder => {
                undo.reminders
                    .extend(self.set_reminders(targets, None).await?);
            }
            MailAction::Flag(color) => {
                undo.colors.extend(self.color(targets, *color).await?);
            }
            MailAction::DismissFollowUp => {
                let now = crate::now_millis();
                let dismissed = targets.clone();
                self.db
                    .write(move |c| {
                        for target in &dismissed {
                            follow_ups::dismiss(c, target.account_id, &target.thread_id, now)?;
                        }
                        Ok(())
                    })
                    .await?;
                undo.follow_ups.extend(targets);
            }
            MailAction::Triage(_)
            | MailAction::Label { .. }
            | MailAction::Mute { .. }
            // A carry to another account keeps nothing on this computer.
            | MailAction::MoveTo { .. } => {}
        }
        Ok(())
    }

    /// The action the next undo reverses, left on the stack. `None` when
    /// the stack is empty.
    pub fn newest(&self) -> Option<MailAction> {
        self.lock().back().map(|undo| undo.action.clone())
    }

    /// The action the next undo reverses, in words, with each mailbox it
    /// names given by its name. `None` when the stack is empty.
    pub async fn newest_words(&self) -> Option<String> {
        self.newest_recorded().await.map(|(_, words)| words)
    }

    /// As [`Self::newest_words`], with the record to pass to
    /// [`Self::undo_this`], so an undo that waited for an answer reverses
    /// the action the question named and not whatever is newest by then.
    pub async fn newest_recorded(&self) -> Option<(Recorded, String)> {
        let (recorded, action, accounts) = {
            let stack = self.lock();
            let undo = stack.back()?;
            (
                Recorded(undo.id),
                undo.action.clone(),
                accounts_in(&undo.relabel),
            )
        };
        Some((recorded, self.words_for(&action, accounts).await))
    }

    /// `action` in words, each server mailbox it names given by the name
    /// the store holds for it in `accounts`, or by its id where the store
    /// holds none. Only an action that names a mailbox reads the store.
    async fn words_for(&self, action: &MailAction, accounts: BTreeSet<AccountId>) -> String {
        let names_one = matches!(
            action,
            MailAction::Triage(
                TriageAction::AddLabel(_) | TriageAction::RemoveLabel(_) | TriageAction::MoveTo(_)
            )
        );
        if !names_one {
            return action.describe();
        }
        let read = self
            .db
            .read(move |c| {
                let mut names: BTreeMap<String, String> = BTreeMap::new();
                for account_id in accounts {
                    for label in labels::list_labels(c, account_id)? {
                        names.entry(label.id).or_insert(label.name);
                    }
                }
                Ok(names)
            })
            .await;
        match read {
            Ok(names) => {
                action.describe_named(|id| names.get(id).cloned().unwrap_or_else(|| id.to_string()))
            }
            Err(err) => {
                tracing::warn!(error = %err, "could not read mailbox names for Undo");
                action.describe()
            }
        }
    }

    /// Reverses the action on top of the stack and takes it off, leaving
    /// the one before it for the next undo. `None` when the stack is
    /// empty. A target that has left the folder the action put it in is
    /// left there, with a word about it among the failures, so undoing an
    /// archive cannot pull a conversation back out of the trash.
    pub async fn undo(&self) -> Option<Undone> {
        let undo = self.lock().pop_back()?;
        Some(self.reverse_recorded(undo).await)
    }

    /// Reverses the one action `recorded` names and takes it off, wherever
    /// it sits on the stack, leaving the actions after it for their own
    /// undo. `None` when it is no longer there: undone already, or pushed
    /// off the bottom.
    pub async fn undo_this(&self, recorded: Recorded) -> Option<Undone> {
        let undo = {
            let mut stack = self.lock();
            let at = stack.iter().position(|undo| undo.id == recorded.0)?;
            stack.remove(at)?
        };
        Some(self.reverse_recorded(undo).await)
    }

    /// What `undo` and `undo_this` share once the entry is off the stack.
    async fn reverse_recorded(&self, undo: Undo) -> Undone {
        let mut accounts = accounts_in(&undo.relabel);
        accounts.extend(undo.staged.iter().map(|s| s.account_id));
        let words = self.words_for(&undo.action, accounts).await;
        let mut outcome = Outcome::default();
        let mut reversing = Vec::new();
        let mut left_alone = Vec::new();
        for (reversal, moved) in undo.relabel.iter().zip(self.moved(&undo.relabel).await) {
            if moved {
                outcome.failed.push(Failure {
                    target: reversal.target.clone(),
                    error: gettext("This mail has moved since, so Undo left it where it is."),
                });
                left_alone.push(reversal.target.clone());
                continue;
            }
            reversing.push(reversal);
        }
        for (reversal, done) in reversing.iter().zip(self.reverse(&reversing).await) {
            match done {
                Ok(()) => outcome.done.push(reversal.target.clone()),
                Err(error) => outcome.failed.push(Failure {
                    target: reversal.target.clone(),
                    error,
                }),
            }
        }
        for staged in &undo.staged {
            self.reverse_staged(staged, &mut outcome).await;
        }
        // Carried mail goes back the way it came: read out of the
        // account it arrived in, filed where it started, and taken back
        // once it is home.
        for reversal in &undo.cross {
            self.reverse_carried(reversal, &mut outcome).await;
        }
        // A flag colour is a mark on this computer rather than a place, so
        // it goes back even on mail that moved. A reminder would put the
        // thread back in the inbox, so it follows the label change.
        let colors = undo.colors;
        let earlier: Vec<(Target, Option<Reminder>)> = undo
            .reminders
            .into_iter()
            .filter(|(target, _)| !left_alone.contains(target))
            .collect();
        let restored = self
            .db
            .write(move |c| {
                for (account_id, message_id, color) in &colors {
                    let thread = messages::thread_id_of(c, *account_id, message_id)?;
                    if let Some(thread) = thread {
                        flags::set_color(c, *account_id, &thread, Some(message_id), *color)?;
                    }
                }
                for (target, reminder) in &earlier {
                    reminders::restore(c, target.account_id, &target.thread_id, reminder.as_ref())?;
                }
                Ok(())
            })
            .await;
        if let Err(err) = restored {
            tracing::warn!(error = %err, "could not restore flag colours or reminders");
        }
        // Follow Up lives on this computer alone, so taking a dismissal
        // back is the whole undo for these targets, and the person hears
        // whether it worked.
        if !undo.follow_ups.is_empty() {
            let back = undo.follow_ups.clone();
            let restored = self
                .db
                .write(move |c| {
                    for target in &back {
                        follow_ups::restore(c, target.account_id, &target.thread_id)?;
                    }
                    Ok(())
                })
                .await;
            match restored {
                Ok(()) => outcome.done.extend(undo.follow_ups),
                Err(err) => {
                    let error = fill(
                        &gettext("Could not undo: {reason}"),
                        &[("reason", &err.to_string())],
                    );
                    outcome
                        .failed
                        .extend(undo.follow_ups.into_iter().map(|target| Failure {
                            target,
                            error: error.clone(),
                        }));
                }
            }
        }
        Undone {
            action: undo.action,
            words,
            outcome,
        }
    }

    /// Takes back a staged change a batch at a time. The outcome keeps the
    /// first batch that went back and the first failure, enough for the
    /// window to refresh and the toast to say why, so it stays one batch
    /// in size however many messages went back.
    async fn reverse_staged(&self, staged: &Staged, outcome: &mut Outcome) {
        let account_id = staged.account_id;
        let failure = |target: Target, reason: String| Failure {
            target,
            error: fill(&gettext("Could not undo: {reason}"), &[("reason", &reason)]),
        };
        let mut after = 0;
        let mut failed = None;
        let mut moved = None;
        loop {
            let (last, refs) = match staged.snapshot.batch(after, STAGED_BATCH, true) {
                Ok(batch) => batch,
                Err(err) => {
                    let account = Target {
                        account_id,
                        thread_id: String::new(),
                        message_id: None,
                    };
                    failed.get_or_insert(failure(account, err.to_string()));
                    break;
                }
            };
            if refs.is_empty() {
                break;
            }
            let targets: Vec<Target> = refs
                .into_iter()
                .map(|r| Target {
                    account_id,
                    thread_id: r.thread_id,
                    message_id: Some(r.id),
                })
                .collect();
            let (targets, left) = self.split_left(targets, &staged.place).await;
            if let Some(target) = left.into_iter().next() {
                moved.get_or_insert(Failure {
                    target,
                    error: gettext("This mail has moved since, so Undo left it where it is."),
                });
            }
            if targets.is_empty() {
                after = last;
                continue;
            }
            let done = match self.sync(account_id) {
                Ok(sync) => sync
                    .change_all(&targets, &staged.undo, &gettext("Change labels"), None)
                    .await
                    .map(drop),
                Err(err) => Err(err),
            };
            match done {
                Ok(()) if outcome.done.is_empty() => outcome.done = targets,
                Ok(()) => {}
                Err(err) => {
                    let first = targets.into_iter().next().expect("a batch of one or more");
                    failed.get_or_insert(failure(first, err.to_string()));
                }
            }
            after = last;
        }
        outcome.failed.extend(moved);
        outcome.failed.extend(failed);
    }

    /// Splits staged targets into those still in `place` and those the
    /// store shows outside it. The snapshot listed mail of that folder, so
    /// it is where the action left all of it, and mail that went elsewhere
    /// since is left alone as `moved` leaves it. A message the store does
    /// not hold, or a store that cannot be read, counts as still there.
    async fn split_left(
        &self,
        targets: Vec<Target>,
        place: &MailSet,
    ) -> (Vec<Target>, Vec<Target>) {
        let checking = targets.clone();
        let place = place.clone();
        let split = self
            .db
            .read(move |c| {
                let mut kept = Vec::new();
                let mut left = Vec::new();
                for target in checking {
                    let id = target.message_id.as_deref().expect("message target");
                    let gone = messages::thread_messages(c, target.account_id, &target.thread_id)?
                        .iter()
                        .find(|m| m.id == id)
                        .is_some_and(|m| !m.in_set(&place));
                    if gone {
                        left.push(target);
                    } else {
                        kept.push(target);
                    }
                }
                Ok((kept, left))
            })
            .await;
        split.unwrap_or_else(|err| {
            tracing::warn!(error = %err, "could not check where the mail stands now");
            (targets, Vec::new())
        })
    }

    /// Puts a whole-mailbox action on the stack as one entry, its changed
    /// mail in `staged`. The oldest entry goes when the stack is full.
    pub(crate) fn record_staged(&self, action: MailAction, staged: Vec<Staged>) -> Recorded {
        let undo = Undo {
            id: self.next.fetch_add(1, Ordering::Relaxed),
            action,
            relabel: Vec::new(),
            colors: Vec::new(),
            reminders: Vec::new(),
            follow_ups: Vec::new(),
            staged,
            cross: Vec::new(),
        };
        let recorded = Recorded(undo.id);
        let mut stack = self.lock();
        while stack.len() >= DEPTH {
            stack.pop_front();
        }
        stack.push_back(undo);
        recorded
    }

    /// Takes back each message's own change in as few calls as the changes
    /// allow: the messages of one account whose change reverses the same
    /// way share one `change_all`, which the backend sends as one batch
    /// once there are enough of them. A target fails when a group holding
    /// one of its messages fails.
    async fn reverse(&self, reversals: &[&Reversal]) -> Vec<Result<(), String>> {
        type Key = (AccountId, Vec<MailOp>);
        let mut groups: BTreeMap<Key, (Vec<Target>, BTreeSet<usize>)> = BTreeMap::new();
        let mut seen: BTreeSet<(AccountId, &str)> = BTreeSet::new();
        for (index, reversal) in reversals.iter().enumerate() {
            let account_id = reversal.target.account_id;
            for change in reversal.changes.iter().filter(|c| !c.is_empty()) {
                if !seen.insert((account_id, change.message_id.as_str())) {
                    continue;
                }
                let (messages, owners) = groups.entry((account_id, undo_ops(change))).or_default();
                messages.push(Target {
                    account_id,
                    thread_id: change.thread_id.clone(),
                    message_id: Some(change.message_id.clone()),
                });
                owners.insert(index);
            }
        }
        let mut results: Vec<Result<(), String>> = vec![Ok(()); reversals.len()];
        for ((account_id, ops), (messages, owners)) in groups {
            let done = match self.sync(account_id) {
                Ok(sync) => sync
                    .change_all(&messages, &ops, &gettext("Change labels"), None)
                    .await
                    .map(drop),
                Err(err) => Err(err),
            };
            if let Err(err) = done {
                let error = fill(
                    &gettext("Could not undo: {reason}"),
                    &[("reason", &err.to_string())],
                );
                for index in owners {
                    results[index] = Err(error.clone());
                }
            }
        }
        results
    }

    /// Drops everything the stack holds about `account_id`, and the
    /// entries left with nothing. An account that has gone has no sync
    /// handle to reverse anything through, and one signed in again comes
    /// back with whatever Gmail made of the mail meanwhile.
    pub fn forget_account(&self, account_id: AccountId) {
        let mut stack = self.lock();
        for undo in stack.iter_mut() {
            undo.forget_account(account_id);
        }
        stack.retain(|undo| !undo.is_empty());
    }

    /// Puts `undo` on the stack, noting where the action left each target
    /// so a later undo can tell whether the world moved under it. The
    /// oldest entry goes when the stack is full.
    async fn record(&self, mut undo: Undo) -> Recorded {
        let targets: Vec<Target> = undo.relabel.iter().map(|r| r.target.clone()).collect();
        let folders = self.folders_of(&targets).await.unwrap_or_else(|err| {
            tracing::warn!(error = %err, "could not read where the action left the mail");
            vec![None; targets.len()]
        });
        for (reversal, folder) in undo.relabel.iter_mut().zip(folders) {
            reversal.folder = folder;
        }
        let recorded = Recorded(undo.id);
        let mut stack = self.lock();
        while stack.len() >= DEPTH {
            stack.pop_front();
        }
        stack.push_back(undo);
        recorded
    }

    /// Whether each reversal's target has left the folder the action put
    /// it in, as the store sees it. A target the store could not place
    /// when it was recorded counts as still there.
    async fn moved(&self, relabel: &[Reversal]) -> Vec<bool> {
        let mut moved = vec![false; relabel.len()];
        for folder in PLACES {
            let members: Vec<usize> = relabel
                .iter()
                .enumerate()
                .filter(|(_, r)| r.folder == Some(folder))
                .map(|(index, _)| index)
                .collect();
            if members.is_empty() {
                continue;
            }
            let targets: Vec<Target> = members.iter().map(|i| relabel[*i].target.clone()).collect();
            match self.gone_from(folder, &targets).await {
                Ok(gone) => {
                    for (index, target) in members.iter().zip(&targets) {
                        moved[*index] = gone.contains(target);
                    }
                }
                Err(err) => {
                    tracing::warn!(error = %err, "could not check where the mail stands now");
                }
            }
        }
        moved
    }

    /// The folder each target stands in, as the store sees it. `None` for
    /// a target the store holds no message of.
    async fn folders_of(&self, targets: &[Target]) -> Result<Vec<Option<Folder>>, SyncError> {
        let targets = targets.to_vec();
        Ok(self
            .db
            .read(move |c| {
                let mut folders = Vec::with_capacity(targets.len());
                for target in &targets {
                    let held = messages::thread_messages(c, target.account_id, &target.thread_id)?;
                    let mine: Vec<_> = held
                        .iter()
                        .filter(|m| target.message_id.as_ref().is_none_or(|id| &m.id == id))
                        .collect();
                    folders.push(PLACES.into_iter().find(|f| mine.iter().any(|m| f.holds(m))));
                }
                Ok(folders)
            })
            .await?)
    }

    /// The id of the label called `name` in the account, ignoring case.
    /// With `create`, makes the label when the account has none by that name.
    pub async fn label_id(
        &self,
        account_id: AccountId,
        name: &str,
        create: bool,
    ) -> Result<String, SyncError> {
        label_id(self.accounts.as_ref(), &self.db, account_id, name, create).await
    }

    /// The targets that `folder` no longer holds, judged by the labels in
    /// the store. A list of a Gmail folder drops these rows.
    pub async fn gone_from(
        &self,
        folder: Folder,
        targets: &[Target],
    ) -> Result<Vec<Target>, SyncError> {
        let targets = targets.to_vec();
        let computed: std::collections::HashMap<AccountId, bool> = targets
            .iter()
            .map(|t| {
                let is = crate::mailbox::archive_is_computed(self.accounts.as_ref(), t.account_id);
                (t.account_id, is)
            })
            .collect();
        Ok(self
            .db
            .read(move |c| {
                let mut gone = Vec::new();
                for target in targets {
                    let computed = computed.get(&target.account_id).copied().unwrap_or(true);
                    let held = messages::thread_messages(c, target.account_id, &target.thread_id)?
                        .iter()
                        .filter(|m| target.message_id.as_ref().is_none_or(|id| &m.id == id))
                        .any(|m| folder.holds_on(m, computed));
                    if !held {
                        gone.push(target);
                    }
                }
                Ok(gone)
            })
            .await?)
    }

    /// The label change each target gets, or `None` for an action that
    /// changes nothing at Gmail. Only `Label` differs per target, since
    /// label ids differ per account.
    async fn resolve(
        &self,
        targets: &[Target],
        action: &MailAction,
    ) -> Vec<Result<Option<TriageAction>, String>> {
        let every = |triage: TriageAction| vec![Ok(Some(triage)); targets.len()];
        let (add, remove, create) = match action {
            MailAction::Triage(triage) => return every(triage.clone()),
            MailAction::Flag(Some(_)) => return every(TriageAction::Star),
            MailAction::Flag(None) => return every(TriageAction::Unstar),
            // Imported mail has no Inbox to come back to, so it waits where
            // it is.
            MailAction::Remind { .. } => {
                return targets
                    .iter()
                    .map(|t| {
                        let stays = self
                            .sync(t.account_id)
                            .is_ok_and(|sync| sync.services().is_place());
                        Ok((!stays).then_some(TriageAction::Archive))
                    })
                    .collect();
            }
            MailAction::Mute { muted: true } => return every(TriageAction::Mute),
            MailAction::Mute { muted: false } => return every(TriageAction::Unmute),
            MailAction::CancelReminder => {
                return every(TriageAction::Relabel {
                    add: vec![MailSet::Role(Role::Inbox)],
                    remove: vec![],
                });
            }
            // A carry to another account runs on its own path, which
            // works out each target's label change there and then.
            MailAction::MoveTo { .. } => return vec![Ok(None); targets.len()],
            MailAction::DismissFollowUp => return vec![Ok(None); targets.len()],
            MailAction::Label {
                add,
                remove,
                create,
            } => (add, remove, *create),
        };
        let mut per_account: BTreeMap<AccountId, Result<Option<TriageAction>, String>> =
            BTreeMap::new();
        for target in targets {
            if per_account.contains_key(&target.account_id) {
                continue;
            }
            let relabel = self.relabel(target.account_id, add, remove, create).await;
            per_account.insert(target.account_id, relabel.map(Some));
        }
        targets
            .iter()
            .map(|t| per_account[&t.account_id].clone())
            .collect()
    }

    async fn relabel(
        &self,
        account_id: AccountId,
        add: &[String],
        remove: &[String],
        create: bool,
    ) -> Result<TriageAction, String> {
        let mut ids = (Vec::new(), Vec::new());
        let mut skipped = None;
        for name in add {
            match self.label_id(account_id, name, create).await {
                Ok(id) => ids.0.push(id),
                Err(SyncError::NoLabel(_)) => skipped = Some(name),
                Err(e) => return Err(format!("Could not create the label {name}: {e}")),
            }
        }
        for name in remove {
            let id = self
                .label_id(account_id, name, false)
                .await
                .map_err(|e| e.to_string())?;
            ids.1.push(id);
        }
        // Without new labels, an account that holds none of the names has
        // nothing to change, and its mail did not get what was asked.
        if let (Some(name), true, true) = (skipped, ids.0.is_empty(), ids.1.is_empty()) {
            return Err(format!("This account has no label called {name}."));
        }
        // The account's mail service reads each id, since a server can keep
        // a flag or a category among its labels.
        let services = self.accounts.services(account_id);
        let set_of = |id: &String| match &services {
            Some(services) => services.mail.set_of(id),
            None => MailSet::Mailbox(id.clone()),
        };
        Ok(TriageAction::Relabel {
            add: ids.0.iter().map(set_of).collect(),
            remove: ids.1.iter().map(set_of).collect(),
        })
    }

    /// Sets each target's reminder to `at`, or removes it with `None`, and
    /// returns the reminder each had. The subject comes from the store.
    async fn set_reminders(
        &self,
        targets: Vec<Target>,
        at: Option<EpochMillis>,
    ) -> Result<Vec<(Target, Option<Reminder>)>, SyncError> {
        Ok(self
            .db
            .write(move |c| {
                let mut earlier = Vec::with_capacity(targets.len());
                for target in targets {
                    let (account_id, thread) = (target.account_id, &target.thread_id);
                    let before = reminders::get(c, account_id, thread)?;
                    match at {
                        Some(at) => {
                            let subject = threads::get_thread(c, account_id, thread)?
                                .map(|t| t.subject)
                                .unwrap_or_default();
                            reminders::set(
                                c,
                                &Reminder {
                                    account_id,
                                    thread_id: thread.clone(),
                                    subject,
                                    remind_at: at,
                                },
                            )?;
                        }
                        None => reminders::remove(c, account_id, thread)?,
                    }
                    earlier.push((target, before));
                }
                Ok(earlier)
            })
            .await?)
    }

    /// Colours each target's flag and returns every message's earlier
    /// colour: account, message, colour.
    async fn color(
        &self,
        targets: Vec<Target>,
        color: Option<FlagColor>,
    ) -> Result<Vec<(AccountId, String, Option<FlagColor>)>, SyncError> {
        Ok(self
            .db
            .write(move |c| {
                let mut before = Vec::new();
                for target in &targets {
                    let (account_id, thread) = (target.account_id, &target.thread_id);
                    let only = target.message_id.as_deref();
                    before.extend(
                        flags::colors(c, account_id, thread, only)?
                            .into_iter()
                            .map(|(id, colour)| (account_id, id, colour)),
                    );
                    flags::set_color(c, account_id, thread, only, color)?;
                }
                Ok(before)
            })
            .await?)
    }

    fn sync(&self, account_id: AccountId) -> Result<Arc<AccountSync>, SyncError> {
        self.accounts
            .account(account_id)
            .ok_or(SyncError::UnknownAccount(account_id))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, VecDeque<Undo>> {
        self.stack.lock().expect("undo lock poisoned")
    }
}

/// Whether `change` fell on a message `target` names.
fn covers(target: &Target, change: &Applied) -> bool {
    target.thread_id == change.thread_id
        && target
            .message_id
            .as_ref()
            .is_none_or(|id| *id == change.message_id)
}

/// Whether two targets name the same thread, whichever messages of it
/// they point at.
fn same_thread(one: &Target, other: &Target) -> bool {
    one.account_id == other.account_id && one.thread_id == other.thread_id
}

/// The accounts an entry on the undo stack changed mail in.
fn accounts_in(relabel: &[Reversal]) -> BTreeSet<AccountId> {
    relabel.iter().map(|r| r.target.account_id).collect()
}

/// The targets that want the same label change in the same account, as
/// indexes into `targets`. One Gmail call serves each group.
fn group_by_account(
    targets: &[Target],
    resolved: &[Result<Option<TriageAction>, String>],
) -> Vec<(TriageAction, Vec<usize>)> {
    let mut groups: BTreeMap<(AccountId, TriageAction), Vec<usize>> = BTreeMap::new();
    for (index, (target, step)) in targets.iter().zip(resolved).enumerate() {
        let Ok(Some(triage)) = step else { continue };
        groups
            .entry((target.account_id, triage.clone()))
            .or_default()
            .push(index);
    }
    groups
        .into_iter()
        .map(|((_, triage), members)| (triage, members))
        .collect()
}
