//! Mail actions and their Undo, as Swift asks for them.
//!
//! A press goes through `client::press`, as one in the GTK window does:
//! [`press::plan`] decides what the command comes to in the mailbox it
//! was made in, the toast's words and whether the reader steps past the
//! mail, and [`press::carry_out`] runs it through [`Acting`], `ffi`'s
//! stand-in for the window. Swift shows what the answer says and chooses
//! none of it. The rows an action takes out of an open list leave through
//! the engine's own change events where the store lists the mailbox;
//! a mailbox the servers list, such as All Mail, follows the action's
//! [`Aftermath`] as the GTK window's list does.
//!
//! The answer comes before the server's, as the GTK window's toast does,
//! with a token for its Undo. Undo of an action still running waits for
//! it to end; [`Run`] keeps where each action stands.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use futures::future::LocalBoxFuture;
use mailrs_client::core::Core;
use mailrs_client::press::aftermath::{Aftermath, Cause, leaves, some_stayed};
use mailrs_client::press::reach::Reach;
use mailrs_client::press::triage::Cancel;
use mailrs_client::press::undo::{Run, Undo};
use mailrs_client::press::{
    self, Button, Press, PressEffects, Pressed, Question, Scope, Step, words,
};
use mailrs_client::wanted::Answer;
use mailrs_domain::mailbox::keyword;
use mailrs_domain::{Target, ThreadSummary};
use mailrs_sync::mailbox::Standard;
use mailrs_sync::{History, MailAction, Mailbox, MovedFrom, Outcome};

use crate::PenguinMail;
use crate::accounts::{self, MailboxKey};
use crate::error::FfiError;
use crate::events::{EngineEvent, EngineListener};
use crate::listing::ThreadKey;
use crate::owner::Owned;

/// A mail button, as Swift presses it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum MailCommand {
    Archive,
    /// Delete, which moves mail to the Trash.
    Trash,
    /// Flag in the colour last chosen, or take the flag off when every
    /// thread carries one.
    ToggleFlag,
    MarkRead,
    MarkUnread,
}

impl MailCommand {
    fn button(self) -> Button {
        match self {
            MailCommand::Archive => Button::Archive,
            MailCommand::Trash => Button::Trash,
            MailCommand::ToggleFlag => Button::ToggleStar,
            MailCommand::MarkRead => Button::MarkRead,
            MailCommand::MarkUnread => Button::MarkUnread,
        }
    }
}

/// What a command came to, as soon as it started.
#[derive(Debug, Clone, Default, PartialEq, Eq, uniffi::Record)]
pub struct ActOutcome {
    /// What to tell the person, if anything.
    pub toast: Option<String>,
    /// The token `undo` takes for this action. None for one that cannot be
    /// undone, or that changed nothing.
    pub undo: Option<u64>,
    /// The mail has left the mailbox it was picked from: step past the
    /// conversation shown, before its row leaves the list.
    pub move_on: bool,
    /// With `move_on`, the row to open in its place, which the list
    /// chooses as the GTK window's does from the reader's direction and
    /// the setting. None when no row is left.
    pub next: Option<ThreadKey>,
}

/// Every command the window's menus, toolbar and menu bar can name. Swift
/// asks `commands` for each one's words and whether it is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum CommandId {
    Archive,
    Trash,
    Junk,
    ToggleFlag,
    FlagColor,
    ClearFlag,
    ToggleRead,
    MarkRead,
    MarkUnread,
    Mute,
    Label,
    MoveTo,
    Tag,
    Remind,
    CancelReminder,
    DismissFollowUp,
    DeleteForever,
    CreateRule,
    Export,
    ViewSource,
    Print,
    Unsubscribe,
    BlockSender,
    AlwaysLoadImages,
    CategorizeSender,
    ToggleVip,
    OpenWindow,
    Reply,
    ReplyAll,
    Forward,
    OutboxSend,
    OutboxEdit,
    OutboxDelete,
}

/// One command: its words, and whether it is on for what is selected.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CommandState {
    pub id: CommandId,
    pub on: bool,
    pub title: String,
}

#[uniffi::export]
impl PenguinMail {
    /// What each command says and whether it is on, for `keys` selected in
    /// the mailbox `from`: the window's one table of gates, read as the GTK
    /// window reads it.
    pub async fn commands(
        &self,
        keys: Vec<ThreadKey>,
        from: MailboxKey,
    ) -> Result<Vec<CommandState>, FfiError> {
        self.run(
            move |owned| -> LocalBoxFuture<'static, Result<Vec<CommandState>, FfiError>> {
                Box::pin(commands(owned, keys, from))
            },
        )
        .await?
    }
}

async fn commands(
    owned: Rc<Owned>,
    keys: Vec<ThreadKey>,
    from: MailboxKey,
) -> Result<Vec<CommandState>, FfiError> {
    use mailrs_client::press::gates::{self, Marks, Scene};
    let settings = owned.settings.settings();
    let read = accounts::read(&owned.core, &settings)
        .await
        .map_err(FfiError::failed)?;
    let mailbox = from.mailbox(&read.mail);
    let rows = stored(&owned.core, keys).await?;
    let offers = |id| {
        let running = owned.core.account(id);
        mailrs_client::offered::offers_for(running.as_ref().map(|sync| sync.services()))
    };
    let reached: Vec<(i64, mailrs_sync::Offers)> = if rows.is_empty() {
        // With nothing selected, an action reaches the accounts of the mailbox.
        match mailbox.account() {
            Some(id) => vec![(id, offers(id))],
            None => read
                .mail
                .iter()
                .map(|(account, _)| (account.id, offers(account.id)))
                .collect(),
        }
    } else {
        rows.iter()
            .map(|row| (row.account_id, offers(row.account_id)))
            .collect()
    };
    let one = rows.len() == 1;
    let scene = Scene {
        space: mailrs_client::settings::Space::Mail,
        mailbox: mailbox.clone(),
        detached: false,
        open: one.then(|| reached[0].1),
        reached,
        all: read
            .mail
            .iter()
            .map(|(account, _)| offers(account.id))
            .collect(),
    };
    let table = gates::table(&scene);
    let marks = Marks {
        muted: !rows.is_empty() && rows.iter().all(|row| row.muted),
        flagged: !rows.is_empty() && rows.iter().all(|row| row.starred),
        unread: rows.iter().any(|row| row.unread),
    };
    let words = gates::words(Some(&mailbox), marks);
    let any = !rows.is_empty();
    let in_trash = mailbox.folder() == Some(mailrs_domain::Folder::Trash);
    let gate = |name: &str| gates::allows(&table, name);
    use CommandId::*;
    let state = |id: CommandId, on: bool, title: String| CommandState { id, on, title };
    let word = mailrs_domain::translate::gettext;
    Ok(vec![
        state(Archive, any, word("Archive")),
        state(
            Trash,
            any && gate("trash") && !in_trash,
            words.trash.clone(),
        ),
        state(Junk, any, words.junk),
        state(ToggleFlag, any, words.flag),
        state(FlagColor, any, word("Flag Color")),
        state(ClearFlag, any, word("Clear Flag")),
        state(ToggleRead, any, words.read),
        state(MarkRead, any, word("Mark as Read")),
        state(MarkUnread, any, word("Mark as Unread")),
        state(Mute, any, words.mute),
        state(Label, any, word("Labels")),
        state(MoveTo, any, word("Move to")),
        state(Tag, any && gate("tag"), word("Tags")),
        state(Remind, any, word("Remind Me")),
        state(CancelReminder, any, word("Cancel Reminder")),
        state(
            DismissFollowUp,
            any && gate("dismiss-follow-up"),
            word("Dismiss Follow-Up"),
        ),
        state(
            DeleteForever,
            any && in_trash && gate("trash"),
            word("Delete Forever"),
        ),
        state(
            CreateRule,
            any && gate("create-rule"),
            word("Create Rule from This Message…"),
        ),
        state(Export, any, word("Export…")),
        state(ViewSource, one, word("View Source")),
        state(Print, one, word("Print…")),
        state(Unsubscribe, one, word("Unsubscribe")),
        state(
            BlockSender,
            one && gate("block-sender"),
            word("Block Sender…"),
        ),
        state(AlwaysLoadImages, one, word("Always Load Images…")),
        state(
            CategorizeSender,
            one && gate("categorize-sender"),
            word("Categorize Sender"),
        ),
        state(ToggleVip, one, word("Add to VIPs")),
        state(OpenWindow, one, word("Open in New Window")),
        state(Reply, one, word("Reply")),
        state(ReplyAll, one, word("Reply All")),
        state(Forward, one, word("Forward")),
        state(OutboxSend, any && gate("outbox-send"), word("Send Now")),
        state(OutboxEdit, any && gate("outbox-edit"), word("Edit")),
        state(OutboxDelete, any && gate("outbox-delete"), word("Delete")),
    ])
}

#[uniffi::export]
impl PenguinMail {
    /// Runs `command` on `threads`, picked from the mailbox `from`. A key
    /// that names a message acts on that message alone, as a row of a
    /// list that does not group conversations does. The answer comes
    /// once the action has started; a failure the server answers later
    /// reaches the listener as `WriteFailed`.
    pub async fn act(
        &self,
        command: MailCommand,
        threads: Vec<ThreadKey>,
        from: MailboxKey,
    ) -> Result<ActOutcome, FfiError> {
        let listener = Arc::clone(&self.listener);
        self.run(
            move |owned| -> LocalBoxFuture<'static, Result<ActOutcome, FfiError>> {
                Box::pin(act(owned, listener, command, threads, from))
            },
        )
        .await?
    }

    /// Reverses the action `token` names, once it has ended, and answers
    /// what to tell the person: what it took back, or why it could not.
    /// Fails for a token that names no action, or one undone already. An
    /// action the engine no longer keeps for Undo answers words that say
    /// so.
    pub async fn undo(&self, token: u64) -> Result<String, FfiError> {
        let listener = Arc::clone(&self.listener);
        self.run(
            move |owned| -> LocalBoxFuture<'static, Result<String, FfiError>> {
                Box::pin(undo(owned, listener, token))
            },
        )
        .await?
    }
}

async fn act(
    owned: Rc<Owned>,
    listener: Arc<dyn EngineListener>,
    command: MailCommand,
    threads: Vec<ThreadKey>,
    from: MailboxKey,
) -> Result<ActOutcome, FfiError> {
    let settings = owned.settings.settings();
    let read = accounts::read(&owned.core, &settings)
        .await
        .map_err(FfiError::failed)?;
    let named = threads.clone();
    let rows = stored(&owned.core, threads).await?;
    let mailbox = from.mailbox(&read.mail);
    let reach = Reach::new(&rows, None, mailbox.clone());
    let reached = press::reached(
        &reach.targets,
        |id| {
            read.mail
                .iter()
                .find(|(account, _)| account.id == id)
                .map(|(account, _)| account.clone())
        },
        |id| {
            let running = owned.core.account(id);
            mailrs_client::offered::offers_for(running.as_ref().map(|sync| sync.services()))
        },
    );
    let plan = press::plan(Pressed {
        press: Press::Button(command.button()),
        reach,
        scope: Scope::Shown,
        flag_color: settings.flag_color,
        threaded: settings.threading,
        accounts: reached,
        lands: false,
    });
    // Delete in the Trash erases, which asks first, and Swift has no
    // question to ask with yet.
    if let Step::Erase(_) = plan.step {
        return Err(FfiError::Failed {
            reason: "deleting mail forever is not served yet".into(),
        });
    }
    let acting = Acting {
        owned,
        listener,
        mailbox,
        threads: named,
        threaded: settings.threading,
        outcome: RefCell::default(),
    };
    press::carry_out(plan, &acting).await;
    Ok(acting.outcome.into_inner())
}

/// The rows `threads` stand for, with the marks the store keeps for each,
/// as the GTK window reads them off its selected rows: a whole thread's
/// from its summary, one message's from its own keywords. A thread the
/// store lacks counts as read and unflagged.
async fn stored(core: &Core, threads: Vec<ThreadKey>) -> Result<Vec<ThreadSummary>, FfiError> {
    core.read(move |c| {
        let mut rows = Vec::with_capacity(threads.len());
        for key in threads {
            let mut row = ThreadSummary {
                account_id: key.account,
                id: key.thread_id,
                message_id: key.message_id,
                ..ThreadSummary::default()
            };
            match &row.message_id {
                Some(message_id) => {
                    let held = mailrs_store::messages::memberships_of(
                        c,
                        row.account_id,
                        std::slice::from_ref(message_id),
                    )?;
                    if let Some(held) = held.get(message_id) {
                        let has = |k: &str| held.keywords.iter().any(|kept| kept == k);
                        row.unread = !has(keyword::SEEN);
                        row.starred = has(keyword::FLAGGED);
                        row.muted = has(keyword::MUTED);
                    }
                }
                None => {
                    if let Some(summary) =
                        mailrs_store::threads::get_thread(c, row.account_id, &row.id)?
                    {
                        row.unread = summary.unread;
                        row.starred = summary.starred;
                        row.muted = summary.muted;
                    }
                }
            }
            rows.push(row);
        }
        Ok(rows)
    })
    .await
    .map_err(FfiError::failed)
}

/// The window a press changes, as Swift has it: what the plan says is
/// kept for the answer, and the action runs on the owner.
struct Acting {
    owned: Rc<Owned>,
    listener: Arc<dyn EngineListener>,
    /// The mailbox the mail was picked from.
    mailbox: Mailbox,
    /// The conversations the press acts on, as Swift named them.
    threads: Vec<ThreadKey>,
    threaded: bool,
    outcome: RefCell<ActOutcome>,
}

impl PressEffects for Acting {
    fn prepare_trash(
        &self,
        _targets: Vec<Target>,
        from: MovedFrom,
    ) -> Answer<'_, Option<MovedFrom>> {
        // Only a smart mailbox asks before trashing, and Swift cannot name
        // one yet.
        Box::pin(async move { Some(from) })
    }

    fn move_on(&self) {
        let next = self
            .owned
            .open_lists()
            .iter()
            .find_map(|list| list.next_after(&self.threads));
        let mut outcome = self.outcome.borrow_mut();
        outcome.move_on = true;
        outcome.next = next;
    }

    fn confirm(&self, _question: Question) -> Answer<'_, bool> {
        // `act` refuses the one plan that asks.
        Box::pin(async { false })
    }

    fn act(
        &self,
        targets: Vec<Target>,
        action: MailAction,
        history: History,
        words: Option<String>,
        from: MovedFrom,
    ) {
        if targets.is_empty() {
            return;
        }
        let count = targets.len();
        let kept = match history {
            History::Record => {
                let mut outcome = self.outcome.borrow_mut();
                outcome.toast = words.or_else(|| words::done(&action, count, self.threaded));
                let (token, ending) = self.owned.undos.keep(Rc::new(Run::new(count)));
                outcome.undo = Some(token);
                Some((token, ending))
            }
            History::Skip => None,
        };
        let (owned, listener) = (Rc::clone(&self.owned), Arc::clone(&self.listener));
        let mailbox = self.mailbox.clone();
        let left = leaves(&action, &mailbox);
        self.owned.tasks.spawner().spawn(Box::pin(async move {
            let outcome = owned.core.act(targets, action.clone(), history, from).await;
            after_mail(&owned, &listener, Cause::Did(&action, history), &outcome);
            // Swift may have stepped past rows the action did not change.
            if some_stayed(left, count, &outcome) {
                for list in owned.open_lists() {
                    if list.mailbox() == mailbox {
                        list.everything();
                    }
                }
            }
            if let Some((token, ending)) = kept {
                owned.undos.ended(token, &outcome);
                // Wakes an Undo waiting for the action to end.
                drop(ending);
            }
            if let Some(error) = outcome.first_error() {
                listener.changed(EngineEvent::WriteFailed {
                    message: error.to_string(),
                });
            }
        }));
    }

    // Neither runs for the commands Swift can give: `act` refuses Delete
    // Forever, and no mailbox Swift can name holds queued mail.
    fn erase(&self, _targets: Vec<Target>) {}

    fn cancel(&self, _cancel: Cancel, _targets: Vec<Target>) {}

    fn toast(&self, text: String) {
        self.outcome.borrow_mut().toast = Some(text);
    }
}

async fn undo(
    owned: Rc<Owned>,
    listener: Arc<dyn EngineListener>,
    token: u64,
) -> Result<String, FfiError> {
    let Some(Kept { run, ended }) = owned.undos.find(token) else {
        return Err(FfiError::Failed {
            reason: format!("no action to undo under token {token}"),
        });
    };
    // An Undo pressed while the action runs waits for it, as the GTK
    // window's does. The channel closes when the action ends.
    let _ = ended.recv().await;
    let recorded = match run.undo() {
        Undo::Now(recorded) => recorded,
        Undo::Later | Undo::Nothing => {
            owned.undos.forget(token);
            return Err(FfiError::Failed {
                reason: format!("the action under token {token} has nothing to undo"),
            });
        }
    };
    owned.undos.forget(token);
    // An action the engine's undo stack no longer holds says so in the
    // window's words.
    let undone = owned.core.undo_this(recorded).await;
    if let Some(undone) = &undone {
        after_mail(&owned, &listener, Cause::Undid, &undone.outcome);
    }
    Ok(words::undone(undone.as_ref()))
}

/// Brings every open list and conversation in line after `cause`, as the
/// GTK window's `after_mail` does: what the store's change events leave
/// stale, by [`Aftermath`].
pub(crate) fn after_mail(
    owned: &Owned,
    listener: &Arc<dyn EngineListener>,
    cause: Cause,
    outcome: &Outcome,
) {
    let mut counts = false;
    for list in owned.open_lists() {
        counts |= list
            .after_mail(cause, outcome)
            .is_some_and(|after| after.counts);
    }
    if counts {
        listener.changed(EngineEvent::CountsStale);
    }
    // The flag a conversation shows depends on the action, not on the
    // mailbox it was listed in.
    let flag = Aftermath::of(cause, &Mailbox::Unified(Standard::Inbox), outcome).flag;
    for thread in owned.open_threads() {
        thread.flag_after(flag, &outcome.done);
    }
}

/// The actions Swift may still undo, by token, oldest first.
#[derive(Default)]
pub(crate) struct Undos {
    next: Cell<u64>,
    runs: RefCell<BTreeMap<u64, Kept>>,
}

/// One action Swift may undo.
#[derive(Clone)]
struct Kept {
    run: Rc<Run>,
    /// Closes when the action ends.
    ended: async_channel::Receiver<()>,
}

/// How many actions Undo can reach. The engine's undo stack holds fewer,
/// so this only bounds what a long session keeps.
const KEPT: usize = 100;

impl Undos {
    /// Keeps `run` under a new token, with the sender that the action
    /// drops when it ends.
    fn keep(&self, run: Rc<Run>) -> (u64, async_channel::Sender<()>) {
        let token = self.next.get() + 1;
        self.next.set(token);
        let (ending, ended) = async_channel::bounded(1);
        let mut runs = self.runs.borrow_mut();
        runs.insert(token, Kept { run, ended });
        while runs.len() > KEPT {
            runs.pop_first();
        }
        (token, ending)
    }

    fn find(&self, token: u64) -> Option<Kept> {
        self.runs.borrow().get(&token).cloned()
    }

    /// The action under `token` ended with `outcome`. One that recorded
    /// nothing has nothing to undo, and goes.
    fn ended(&self, token: u64, outcome: &mailrs_sync::Outcome) {
        let Some(Kept { run, .. }) = self.find(token) else {
            return;
        };
        run.changed(outcome.done.len());
        // `ffi` never asks a running action for its Undo, so the run has
        // no record to hand back here.
        let _ = run.finish(outcome.recorded);
        if outcome.recorded.is_none() {
            self.forget(token);
        }
    }

    fn forget(&self, token: u64) {
        self.runs.borrow_mut().remove(&token);
    }
}
