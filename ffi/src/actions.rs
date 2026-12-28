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
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use futures::future::LocalBoxFuture;
use mailrs_client::core::Core;
use mailrs_client::press::aftermath::{Aftermath, Cause, leaves, some_stayed};
use mailrs_client::press::in_flight::{InFlight, Retitle, TOAST_SECONDS, press_undo};
use mailrs_client::press::reach::Reach;
use mailrs_client::press::row_buttons::{RowButton, offered};
use mailrs_client::press::smart_trash::{self, Sent};
use mailrs_client::press::triage::Cancel;
use mailrs_client::press::undo::Run;
use mailrs_client::press::{
    self, Button, Press, PressEffects, Pressed, Question, Scope, Step, words,
};
use mailrs_client::wanted::Answer;
use mailrs_domain::mailbox::keyword;
use mailrs_domain::{Target, ThreadSummary};
use mailrs_sync::mailbox::Standard;
use mailrs_sync::{History, MailAction, Mailbox, MovedFrom, Outcome, Permitted, TriageAction};

use crate::GrantData;
use crate::PenguinMail;
use crate::accounts::{self, MailboxKey};
use crate::error::FfiError;
use crate::events::{EngineEvent, EngineListener};
use crate::listing::{FlagColorKind, ThreadKey};
use crate::owner::Owned;

/// A mail button, as Swift presses it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum MailCommand {
    Archive,
    /// Delete, which moves mail to the Trash.
    Trash,
    /// Junk, or Not Junk in the Junk folder.
    Junk,
    /// Flag in the colour last chosen, or take the flag off when every
    /// thread carries one.
    ToggleFlag,
    /// Flag in `color`, which becomes the one the flag button uses next.
    FlagColor {
        color: FlagColorKind,
    },
    ClearFlag,
    MarkRead,
    MarkUnread,
    /// Mute, or unmute when every thread is muted already.
    Mute,
    /// Archive now and bring back at `at`, in milliseconds since the epoch.
    Remind {
        at: i64,
    },
    CancelReminder,
    DismissFollowUp,
    /// Move to a mailbox of the list in the sidebar, as a drop onto it does.
    MoveTo {
        to: MailboxKey,
    },
    /// Delete in the Trash. Asks first: the answer carries the question.
    DeleteForever,
}

impl MailCommand {
    /// The press the command stands for, in `mailbox`; None for one that
    /// does nothing there.
    fn press(
        &self,
        mailbox: &Mailbox,
        read: &accounts::Read,
        settings: &mailrs_client::settings::Settings,
    ) -> Option<Press> {
        let button = |button| Some(Press::Button(button));
        match self {
            MailCommand::Archive => button(Button::Archive),
            MailCommand::Trash => button(Button::Trash),
            MailCommand::Junk => button(Button::Junk),
            MailCommand::ToggleFlag => button(Button::ToggleStar),
            MailCommand::MarkRead => button(Button::MarkRead),
            MailCommand::MarkUnread => button(Button::MarkUnread),
            MailCommand::FlagColor { color } => Some(Press::Flag(Some((*color).into()))),
            MailCommand::ClearFlag => Some(Press::Flag(None)),
            MailCommand::Mute => Some(Press::Mute),
            MailCommand::Remind { at } => Some(Press::Remind {
                at: *at,
                when: mailrs_client::format::future_date(*at, chrono::Local::now()),
            }),
            MailCommand::DismissFollowUp => Some(Press::DismissFollowUp),
            MailCommand::MoveTo { to } => Some(Press::Drop(to.mailbox(&read.mail, settings))),
            // Delete Forever is Delete where the Trash erases, and does
            // nothing anywhere else.
            MailCommand::DeleteForever => (mailbox.folder() == Some(mailrs_domain::Folder::Trash))
                .then_some(Press::Button(Button::Trash)),
            // Built by hand, since Delete calls it off only in a Reminders list.
            MailCommand::CancelReminder => None,
        }
    }
}

/// Calling off a reminder: back in the Inbox, and no Undo.
fn cancel_reminder(reach: Reach) -> press::Plan {
    let action = MailAction::CancelReminder;
    let move_on = leaves(&action, &reach.mailbox);
    press::Plan {
        from: reach.mailbox.moved_from(),
        targets: reach.targets,
        step: Step::Act {
            action,
            history: History::Skip,
            move_on,
            words: None,
            said: Some(mailrs_domain::translate::gettext("Back in the Inbox")),
        },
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
    /// A question to put to the person before the command goes on, which
    /// `answer` takes.
    pub question: Option<QuestionData>,
    /// The account has not granted what the command needs: what Grant
    /// Access does for it.
    pub grant: Option<GrantData>,
    /// Delete was pressed where the list holds messages still to go out:
    /// nothing has happened yet, and Swift calls them off with
    /// `drop_queued` or `cancel_scheduled`, as the card's buttons do.
    pub call_off: Option<CallOffKind>,
}

/// What Delete calls off in a list of messages still to go out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum CallOffKind {
    /// A Send Later message, which goes back to Drafts.
    Scheduled,
    /// A message waiting in the Outbox, which is deleted.
    Queued,
}

/// A question before a step nothing brings back.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct QuestionData {
    pub heading: String,
    pub body: String,
    /// The button that says yes.
    pub verb: String,
    /// The yes erases mail for good, so the button warns.
    pub destructive: bool,
    /// The token `answer` takes.
    pub token: u64,
    /// A check box that keeps the yes from now on, such as Don't Ask Again
    /// for This Smart Mailbox; `answer_remembering` takes whether it was
    /// ticked. None for a question without one.
    pub remember: Option<String>,
}

/// One time Remind Me offers, in words, and its moment.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PresetData {
    pub title: String,
    /// Milliseconds since the epoch.
    pub at: i64,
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
    AddTask,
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
    let mailbox = from.mailbox(&read.mail, &settings);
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
        space: owned.space.get(),
        tasks_enabled: settings.tasks_enabled,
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
    // Every command here acts on a conversation, which the calendar and the
    // contacts hide, so they give way while either shows.
    let here = owned.space.get() == mailrs_client::settings::Space::Mail;
    let states = vec![
        state(Archive, any, word("Archive")),
        state(
            Trash,
            any && gate("trash") && !in_trash,
            press::trash_words(&mailbox).map_or(words.trash, |(word, _)| word),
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
        // A task keeps a link to one message, so a draft has nothing to link.
        state(
            AddTask,
            gate("add-task")
                && one
                && mailbox.standard() != Some(mailrs_sync::mailbox::Standard::Drafts),
            word("Add Task…"),
        ),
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
    ];
    Ok(states
        .into_iter()
        .map(|state| CommandState {
            on: state.on && here,
            ..state
        })
        .collect())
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

    /// Presses `button` on the row `key` of the mailbox `from`, as a click
    /// on the button the row shows under the pointer: it acts on that row
    /// alone, whatever is selected, and leaves the selection as it is.
    /// `open` says the row is the conversation on screen; only then does
    /// the outcome move the window on when the row leaves the list.
    pub async fn press_row(
        &self,
        key: ThreadKey,
        button: RowButtonKind,
        open: bool,
        from: MailboxKey,
    ) -> Result<ActOutcome, FfiError> {
        let listener = Arc::clone(&self.listener);
        let what = Do::Row {
            button: button.into(),
            open,
        };
        self.run(
            move |owned| -> LocalBoxFuture<'static, Result<ActOutcome, FfiError>> {
                Box::pin(act_do(owned, listener, what, vec![key], from))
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

    /// Takes back the newest change of mail, whoever made it: the last
    /// press, or what the assistant did after it, and with neither the top
    /// of the engine's undo stack. This is Edit > Undo, where
    /// [`PenguinMail::undo`] is a toast's button. Answers what to tell the
    /// person.
    pub async fn undo_newest(&self) -> Result<String, FfiError> {
        let listener = Arc::clone(&self.listener);
        self.run(
            move |owned| -> LocalBoxFuture<'static, Result<String, FfiError>> {
                Box::pin(async move {
                    if let Some(token) = owned.undos.newest.get()
                        && owned.undos.find(token).is_some()
                    {
                        return undo(owned, listener, token).await;
                    }
                    let undone = owned.core.undo().await;
                    if let Some(undone) = &undone {
                        after_mail(&owned, &listener, Cause::Undid, &undone.outcome);
                    }
                    Ok(words::undone(undone.as_ref()))
                })
            },
        )
        .await?
    }

    /// Answers the question `token` names. A yes goes on with the command,
    /// which is the answer's own outcome; a no drops it. Fails for a token
    /// that names no question, or one answered already.
    pub async fn answer(&self, token: u64, yes: bool) -> Result<ActOutcome, FfiError> {
        self.answer_remembering(token, yes, false).await
    }

    /// [`PenguinMail::answer`] for a question with a check box:
    /// `remember` says it was ticked, which keeps a yes from now on.
    pub async fn answer_remembering(
        &self,
        token: u64,
        yes: bool,
        remember: bool,
    ) -> Result<ActOutcome, FfiError> {
        let listener = Arc::clone(&self.listener);
        self.run(
            move |owned| -> LocalBoxFuture<'static, Result<ActOutcome, FfiError>> {
                Box::pin(answer(owned, listener, token, yes, remember))
            },
        )
        .await?
    }

    /// The times Remind Me offers from now, in the words the GTK window's
    /// menu uses.
    pub fn remind_presets(&self) -> Vec<PresetData> {
        mailrs_client::format::remind_presets(chrono::Local::now())
            .into_iter()
            .map(|(title, at)| PresetData { title, at })
            .collect()
    }
}

pub(crate) async fn act(
    owned: Rc<Owned>,
    listener: Arc<dyn EngineListener>,
    command: MailCommand,
    threads: Vec<ThreadKey>,
    from: MailboxKey,
) -> Result<ActOutcome, FfiError> {
    act_do(owned, listener, Do::Command(command), threads, from).await
}

/// What a press comes from: a command Swift named, a press another part
/// of the owner built, such as a pick in the label picker, or a click on
/// a row's own button.
pub(crate) enum Do {
    Command(MailCommand),
    Press(Press),
    /// The button on a row, which acts on that row alone. `open` says the
    /// row is the conversation on screen, which alone moves the window on
    /// when it leaves the list.
    Row { button: RowButton, open: bool },
}

/// One of the buttons a row shows under the pointer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum RowButtonKind {
    Trash,
    /// Flags the row, or takes its flag off.
    Flag,
}

impl From<RowButtonKind> for RowButton {
    fn from(kind: RowButtonKind) -> RowButton {
        match kind {
            RowButtonKind::Trash => RowButton::Trash,
            RowButtonKind::Flag => RowButton::Flag,
        }
    }
}

/// What `act` needs to know about the threads it acts on.
pub(crate) struct Prepared {
    pub(crate) settings: mailrs_client::settings::Settings,
    pub(crate) read: accounts::Read,
    pub(crate) mailbox: Mailbox,
    pub(crate) reach: Reach,
}

/// Reads the threads `threads` stand for, picked from `from`.
pub(crate) async fn prepare(
    owned: &Rc<Owned>,
    threads: Vec<ThreadKey>,
    from: &MailboxKey,
) -> Result<Prepared, FfiError> {
    let settings = owned.settings.settings();
    let read = accounts::read(&owned.core, &settings)
        .await
        .map_err(FfiError::failed)?;
    let rows = stored(&owned.core, threads).await?;
    let mailbox = from.mailbox(&read.mail, &settings);
    let reach = Reach::new(&rows, None, None, mailbox.clone());
    Ok(Prepared {
        settings,
        read,
        mailbox,
        reach,
    })
}

/// A change that adds the label named `name` to the mail, which the Rust
/// side words and Undoes as it does any other.
pub(crate) fn acting(
    owned: &Rc<Owned>,
    listener: Arc<dyn EngineListener>,
    prepared: &Prepared,
    threads: Vec<ThreadKey>,
) -> ActingHandle {
    ActingHandle(Acting {
        owned: Rc::clone(owned),
        listener,
        mailbox: prepared.mailbox.clone(),
        threads,
        threaded: prepared.settings.threading,
        outcome: RefCell::default(),
        sent: RefCell::default(),
    })
}

/// The effect port a direct change runs through.
pub(crate) struct ActingHandle(Acting);

impl ActingHandle {
    /// Runs `action` on `targets` with an Undo, and answers its outcome.
    pub(crate) fn run(
        self,
        targets: Vec<Target>,
        action: MailAction,
        from: MovedFrom,
    ) -> ActOutcome {
        self.run_saying(targets, action, from, None)
    }

    /// As [`ActingHandle::run`], with `words` in place of the action's own.
    pub(crate) fn run_saying(
        self,
        targets: Vec<Target>,
        action: MailAction,
        from: MovedFrom,
        words: Option<String>,
    ) -> ActOutcome {
        self.0.act(targets, action, History::Record, words, from);
        self.0.outcome.into_inner()
    }
}

pub(crate) async fn act_do(
    owned: Rc<Owned>,
    listener: Arc<dyn EngineListener>,
    what: Do,
    threads: Vec<ThreadKey>,
    from: MailboxKey,
) -> Result<ActOutcome, FfiError> {
    let (command, what_press, row) = match what {
        Do::Command(command) => (Some(command), None, None),
        Do::Press(press) => (None, Some(press), None),
        Do::Row { button, open } => (None, None, Some((button, open))),
    };
    let settings = owned.settings.settings();
    let read = accounts::read(&owned.core, &settings)
        .await
        .map_err(FfiError::failed)?;
    let named = threads.clone();
    let rows = stored(&owned.core, threads).await?;
    let mailbox = from.mailbox(&read.mail, &settings);
    let reach = Reach::new(&rows, None, None, mailbox.clone());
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
    let threaded = settings.threading;
    let pressed = match (&command, &what_press, row) {
        (Some(command), ..) => command.press(&mailbox, &read, &settings),
        // A button the row does not offer here presses nothing.
        (None, _, Some((button, _))) => rows
            .first()
            .filter(|_| rows.len() == 1)
            .and_then(|row| offered(&mailbox, row).press(button))
            .map(Press::Button),
        (None, press, None) => press.clone(),
    };
    let scope = match row {
        Some((_, open)) => Scope::Carried { open },
        None => Scope::Shown,
    };
    let plan = match pressed {
        Some(press) => {
            let lands = match &press {
                Press::Drop(to) => to.account().is_some_and(|id| {
                    mailrs_client::offered::offers_for(
                        owned.core.account(id).as_ref().map(|sync| sync.services()),
                    )
                    .lands_mail
                }),
                _ => false,
            };
            press::plan(Pressed {
                press,
                reach,
                scope,
                flag_color: settings.flag_color,
                threaded,
                accounts: reached,
                lands,
            })
        }
        None if command == Some(MailCommand::CancelReminder) => cancel_reminder(reach),
        None => return Ok(ActOutcome::default()),
    };
    // Delete Forever asks first, and Swift answers with `answer`.
    if let Step::Erase(question) = plan.step {
        let token = owned.asked.keep(Held::Erase(plan.targets));
        return Ok(ActOutcome {
            question: Some(QuestionData {
                heading: question.heading,
                body: question.body,
                verb: question.verb,
                destructive: true,
                token,
                remember: None,
            }),
            ..ActOutcome::default()
        });
    }
    // Trash in a smart mailbox may take Sent messages too, and may ask
    // first; Swift answers with `answer_remembering`.
    let mut sent = None;
    if trashes(&plan.step) {
        match smart_trash::check(&owned.core, &mailbox, &plan.targets, &settings).await {
            Sent::Plain => {}
            Sent::Include(found) => sent = Some(found),
            Sent::Failed(line) => {
                return Ok(ActOutcome {
                    toast: Some(line),
                    ..ActOutcome::default()
                });
            }
            Sent::Ask {
                sent,
                question,
                smart,
            } => {
                let token = owned.asked.keep(Held::SmartTrash(Box::new(Waiting {
                    plan,
                    mailbox,
                    threads: named,
                    threaded,
                    sent,
                    smart,
                })));
                return Ok(ActOutcome {
                    question: Some(QuestionData {
                        heading: question.heading,
                        body: question.body,
                        verb: question.verb,
                        destructive: true,
                        token,
                        remember: Some(question.remember),
                    }),
                    ..ActOutcome::default()
                });
            }
        }
    }
    let acting = Acting {
        owned,
        listener,
        mailbox,
        threads: named,
        threaded,
        outcome: RefCell::default(),
        sent: RefCell::new(sent),
    };
    press::carry_out(plan, &acting).await;
    Ok(acting.outcome.into_inner())
}

/// Whether `step` moves mail to the Trash.
fn trashes(step: &Step) -> bool {
    matches!(
        step,
        Step::Act {
            action: MailAction::Triage(TriageAction::Trash),
            ..
        }
    )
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
    /// The Sent messages a trash from a smart mailbox takes too, checked
    /// and agreed to before the plan runs.
    sent: RefCell<Option<Vec<Target>>>,
}

impl PressEffects for Acting {
    fn prepare_trash(
        &self,
        _targets: Vec<Target>,
        from: MovedFrom,
    ) -> Answer<'_, Option<MovedFrom>> {
        // `act_do` checked a smart mailbox's Sent messages, and asked,
        // before the plan ran.
        let from = match self.sent.take() {
            Some(sent) => from.including_sent(sent),
            None => from,
        };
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
        // A colour picked here becomes the one the flag button uses next.
        if let MailAction::Flag(Some(color)) = action {
            self.owned
                .change_settings(mailrs_client::settings::Change::FlagColor(color));
        }
        let kept = match history {
            History::Record => {
                let mut outcome = self.outcome.borrow_mut();
                let (run, token, ending, shared) =
                    self.owned
                        .undos
                        .announce(&self.owned.in_flight, &action, count, words.clone());
                // Joined actions share a toast that counts all of them.
                outcome.toast = words.or_else(|| words::done(&action, shared, self.threaded));
                outcome.undo = Some(token);
                Some((token, ending, run))
            }
            History::Skip => None,
        };
        let (owned, listener) = (Rc::clone(&self.owned), Arc::clone(&self.listener));
        let mailbox = self.mailbox.clone();
        let threaded = self.threaded;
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
            if let Some((token, ending, run)) = kept {
                let ran = owned.in_flight.ran(&run, &outcome);
                // Fewer rows changed than the toast counted, or none.
                match ran.retitle {
                    Retitle::Keep => {}
                    Retitle::Take => {
                        listener.changed(EngineEvent::ToastChanged { token, line: None })
                    }
                    Retitle::Count { action, count } => {
                        listener.changed(EngineEvent::ToastChanged {
                            token,
                            line: words::done(&action, count, threaded),
                        })
                    }
                }
                // Wakes an Undo waiting for the action to end.
                drop(ending);
                // Undo was pressed while this one ran and the toast's other
                // actions had not ended: it is reversed now, as the GTK
                // window does, or the toast would say undone over mail
                // that stays moved.
                if let Some(recorded) = ran.undo_now
                    && let Some(undone) = owned.core.undo_this(recorded).await
                {
                    after_mail(&owned, &listener, Cause::Undid, &undone.outcome);
                }
            }
            if let Some(error) = outcome.first_error() {
                listener.changed(EngineEvent::WriteFailed {
                    message: error.to_string(),
                });
            }
        }));
    }

    // Never runs for the commands Swift can give: `act` refuses Delete
    // Forever.
    fn erase(&self, _targets: Vec<Target>) {}

    fn cancel(&self, cancel: Cancel, _targets: Vec<Target>) {
        self.outcome.borrow_mut().call_off = match cancel {
            Cancel::Scheduled => Some(CallOffKind::Scheduled),
            Cancel::Queued => Some(CallOffKind::Queued),
            // The plan runs these two as mail actions.
            Cancel::Reminder | Cancel::FollowUp => None,
        };
    }

    fn toast(&self, text: String) {
        self.outcome.borrow_mut().toast = Some(text);
    }
}

async fn undo(
    owned: Rc<Owned>,
    listener: Arc<dyn EngineListener>,
    token: u64,
) -> Result<String, FfiError> {
    let Some(kept) = owned.undos.find(token) else {
        return Err(FfiError::Failed {
            reason: format!("no action to undo under token {token}"),
        });
    };
    // An Undo pressed while an action runs waits for it, as the GTK
    // window's does. Each channel closes when its action ends.
    let ended: Vec<_> = kept.ended.borrow().clone();
    for ended in ended {
        let _ = ended.recv().await;
    }
    let runs = kept.runs.borrow().clone();
    let pressed = press_undo(&runs);
    owned.undos.forget(token);
    if owned.undos.is_shown(token) {
        owned.in_flight.take_down();
    }
    // Each action the toast speaks for, newest first: the first failure
    // says how it went, or else the last one's words. One the engine's
    // undo stack no longer holds says so in the window's words.
    let mut said: Option<mailrs_sync::Undone> = None;
    for recorded in pressed.now {
        let Some(undone) = owned.core.undo_this(recorded).await else {
            continue;
        };
        after_mail(&owned, &listener, Cause::Undid, &undone.outcome);
        let failed_before = said
            .as_ref()
            .is_some_and(|s| s.outcome.first_error().is_some());
        if !failed_before {
            said = Some(undone);
        }
    }
    Ok(words::undone(said.as_ref()))
}

/// Goes on with what the question `token` named, on a yes: the Delete
/// Forever, or the trash from a smart mailbox with its Sent messages.
async fn answer(
    owned: Rc<Owned>,
    listener: Arc<dyn EngineListener>,
    token: u64,
    yes: bool,
    remember: bool,
) -> Result<ActOutcome, FfiError> {
    let targets = match owned.asked.take(token) {
        Some(Held::Erase(targets)) => targets,
        Some(Held::SmartTrash(waiting)) => {
            return Ok(trash_with_sent(owned, listener, *waiting, yes, remember).await);
        }
        None => {
            return Err(FfiError::Failed {
                reason: format!("no question under token {token}"),
            });
        }
    };
    let Some(account_id) = targets.first().map(|target| target.account_id) else {
        return Ok(ActOutcome::default());
    };
    if !yes {
        return Ok(ActOutcome::default());
    }
    let actions = owned.core.actions();
    let erasing = targets.clone();
    let erased = owned
        .core
        .call(async move { actions.erase(&erasing).await })
        .await;
    match erased {
        Ok(Permitted::Done(outcome)) => {
            after_mail(&owned, &listener, Cause::Erased, &outcome);
            let threaded = owned.settings.settings().threading;
            let toast = match outcome.first_error() {
                Some(error) => error.to_string(),
                None => words::deleted_forever(outcome.done.len(), threaded),
            };
            Ok(ActOutcome {
                toast: Some(toast),
                ..ActOutcome::default()
            })
        }
        Ok(Permitted::NeedsPermission) => Ok(ActOutcome {
            grant: crate::settings::grant_for(&owned, account_id).await,
            ..ActOutcome::default()
        }),
        Err(err) => Err(FfiError::failed(err)),
    }
}

/// Runs the trash a smart mailbox asked about, with its Sent messages, on a
/// yes; a ticked box keeps the yes for that smart mailbox.
async fn trash_with_sent(
    owned: Rc<Owned>,
    listener: Arc<dyn EngineListener>,
    waiting: Waiting,
    yes: bool,
    remember: bool,
) -> ActOutcome {
    if !yes {
        return ActOutcome::default();
    }
    if remember
        && let Some(change) = smart_trash::remembered(&owned.settings.settings(), &waiting.smart)
    {
        owned.change_settings(change);
    }
    let acting = Acting {
        owned,
        listener,
        mailbox: waiting.mailbox,
        threads: waiting.threads,
        threaded: waiting.threaded,
        outcome: RefCell::default(),
        sent: RefCell::new(Some(waiting.sent)),
    };
    press::carry_out(waiting.plan, &acting).await;
    acting.outcome.into_inner()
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

/// The next token, which no other action or question of this process
/// has, so a toast of a core that is gone cannot undo a newer core's
/// action.
fn next_token() -> u64 {
    static TOKENS: AtomicU64 = AtomicU64::new(0);
    TOKENS.fetch_add(1, Ordering::Relaxed) + 1
}

/// What a question holds until its answer.
enum Held {
    /// Delete Forever on these.
    Erase(Vec<Target>),
    /// A trash from a smart mailbox, waiting on whether its Sent messages
    /// go too.
    SmartTrash(Box<Waiting>),
}

/// A trash from a smart mailbox, as it was planned when the question went
/// up.
struct Waiting {
    plan: press::Plan,
    mailbox: Mailbox,
    threads: Vec<ThreadKey>,
    threaded: bool,
    sent: Vec<Target>,
    /// The smart mailbox's id.
    smart: String,
}

/// The questions Swift has asked and not heard an answer to.
#[derive(Default)]
pub(crate) struct Asked {
    questions: RefCell<BTreeMap<u64, Held>>,
}

impl Asked {
    /// Keeps what `held` names until the answer, under a new token.
    fn keep(&self, held: Held) -> u64 {
        let token = next_token();
        let mut questions = self.questions.borrow_mut();
        questions.insert(token, held);
        while questions.len() > KEPT {
            questions.pop_first();
        }
        token
    }

    fn take(&self, token: u64) -> Option<Held> {
        self.questions.borrow_mut().remove(&token)
    }
}

/// The actions Swift may still undo, by token, oldest first. One token
/// names a toast, which speaks for every action that joined it.
#[derive(Default)]
pub(crate) struct Undos {
    runs: RefCell<BTreeMap<u64, Rc<Kept>>>,
    /// The token of the toast on screen, and when it last counted an
    /// action.
    shown: Cell<Option<(u64, Instant)>>,
    /// The token of the newest change, which the keyboard's Undo takes
    /// back. None once it is undone, or something other than a press of the
    /// window's changed mail: the engine's own stack answers then.
    pub(crate) newest: Cell<Option<u64>>,
}

/// An Undo [`Undos::gather`] made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Gathered {
    pub(crate) token: u64,
    /// It speaks for several toasts, and so for none on screen.
    pub(crate) apart: bool,
}

/// The actions one toast speaks for.
struct Kept {
    runs: Rc<RefCell<Vec<Rc<Run>>>>,
    /// One channel per action, which closes when the action ends.
    ended: RefCell<Vec<async_channel::Receiver<()>>>,
}

/// How many actions Undo can reach. The engine's undo stack holds fewer,
/// so this only bounds what a long session keeps.
const KEPT: usize = 100;

impl Undos {
    /// Starts showing a recorded action for `count` rows, joining the toast
    /// on screen when it is the same action worded by count and the toast
    /// has not timed out. Answers the run, the toast's token, the sender
    /// the action drops when it ends and how many rows the toast counts.
    pub(crate) fn announce(
        &self,
        in_flight: &InFlight,
        action: &MailAction,
        count: usize,
        message: Option<String>,
    ) -> (Rc<Run>, u64, async_channel::Sender<()>, usize) {
        if self.expired(Instant::now()) {
            in_flight.take_down();
        }
        let (run, joined) = in_flight.announce(action, count, message);
        let (runs, shared) = in_flight
            .with_shown(|group| (Rc::clone(&group.runs), group.count()))
            .expect("announcing puts a toast up");
        let (ending, ended) = async_channel::bounded(1);
        let joined_token = joined
            .then(|| self.shown.get().map(|(token, _)| token))
            .flatten()
            .filter(|token| self.find(*token).is_some());
        let token = match joined_token {
            Some(token) => {
                if let Some(kept) = self.find(token) {
                    kept.ended.borrow_mut().push(ended);
                }
                token
            }
            None => {
                let token = next_token();
                let mut kept = self.runs.borrow_mut();
                kept.insert(
                    token,
                    Rc::new(Kept {
                        runs,
                        ended: RefCell::new(vec![ended]),
                    }),
                );
                while kept.len() > KEPT {
                    kept.pop_first();
                }
                token
            }
        };
        self.shown.set(Some((token, Instant::now())));
        self.newest.set(Some(token));
        (run, token, ending, shared)
    }

    /// Whether the toast on screen has run its time out, at `now`.
    fn expired(&self, now: Instant) -> bool {
        self.shown.get().is_some_and(|(_, at)| {
            now.saturating_duration_since(at) > Duration::from_secs(u64::from(TOAST_SECONDS))
        })
    }

    /// One Undo for everything `tokens` take back, newest first. Tokens
    /// nothing is kept under any more are left out.
    pub(crate) fn gather(&self, tokens: &[u64]) -> Option<Gathered> {
        let mut all: Vec<(u64, Rc<Kept>)> = Vec::new();
        for token in tokens {
            if all.iter().all(|(seen, _)| seen != token)
                && let Some(kept) = self.find(*token)
            {
                all.push((*token, kept));
            }
        }
        if let [(token, _)] = all[..] {
            return Some(Gathered {
                token,
                apart: false,
            });
        }
        all.first()?;
        let kept = Kept {
            runs: Rc::new(RefCell::new(
                all.iter().flat_map(|(_, k)| k.runs.borrow().clone()).collect(),
            )),
            ended: RefCell::new(
                all.iter().flat_map(|(_, k)| k.ended.borrow().clone()).collect(),
            ),
        };
        let token = next_token();
        let mut runs = self.runs.borrow_mut();
        runs.insert(token, Rc::new(kept));
        while runs.len() > KEPT {
            runs.pop_first();
        }
        self.newest.set(Some(token));
        Some(Gathered { token, apart: true })
    }

    fn is_shown(&self, token: u64) -> bool {
        self.shown.get().is_some_and(|(shown, _)| shown == token)
    }

    fn find(&self, token: u64) -> Option<Rc<Kept>> {
        self.runs.borrow().get(&token).cloned()
    }

    /// The assistant or a notification's button changed mail, with
    /// `outcome`: what it recorded is on top of the engine's stack now.
    pub(crate) fn passed_by(&self, outcome: &Outcome) {
        if outcome.recorded.is_some() {
            self.newest.set(None);
        }
    }

    fn forget(&self, token: u64) {
        if self.newest.get() == Some(token) {
            self.newest.set(None);
        }
        self.runs.borrow_mut().remove(&token);
    }
}

#[cfg(test)]
mod tests {
    use mailrs_sync::TriageAction;

    use super::*;

    fn archive() -> MailAction {
        MailAction::Triage(TriageAction::Archive)
    }

    #[test]
    fn a_toast_that_timed_out_is_not_joined() {
        let (undos, flight) = (Undos::default(), InFlight::default());
        let (_, first, ..) = undos.announce(&flight, &archive(), 1, None);
        let (_, joined, ..) = undos.announce(&flight, &archive(), 1, None);
        assert_eq!(first, joined, "inside its time the toast is joined");
        let late = Instant::now() + Duration::from_secs(u64::from(TOAST_SECONDS) + 1);
        assert!(undos.expired(late));
        let aged = Instant::now()
            .checked_sub(Duration::from_secs(u64::from(TOAST_SECONDS) + 1))
            .expect("the clock has run for a few seconds");
        undos.shown.set(Some((joined, aged)));
        let (_, next, ..) = undos.announce(&flight, &archive(), 1, None);
        assert_ne!(next, joined, "a toast out of time starts a new one");
    }

    #[test]
    fn a_gathered_undo_reaches_every_action_once() {
        let (undos, flight) = (Undos::default(), InFlight::default());
        let (first, archived, ..) = undos.announce(&flight, &archive(), 1, None);
        let read = MailAction::Triage(TriageAction::MarkRead);
        let (second, marked, ..) = undos.announce(&flight, &read, 1, None);
        assert_ne!(archived, marked);
        let one = undos.gather(&[archived, archived]).unwrap();
        assert_eq!((one.token, one.apart), (archived, false));
        let all = undos.gather(&[archived, marked, archived]).unwrap();
        assert!(all.apart);
        let kept = undos.find(all.token).unwrap();
        let runs = kept.runs.borrow();
        assert_eq!(runs.len(), 2);
        assert!(Rc::ptr_eq(&runs[0], &first) && Rc::ptr_eq(&runs[1], &second));
        assert_eq!(undos.gather(&[]), None);
    }

    #[test]
    fn tokens_are_never_given_twice() {
        let seen: std::collections::HashSet<u64> = (0..50).map(|_| next_token()).collect();
        assert_eq!(seen.len(), 50);
    }
}
