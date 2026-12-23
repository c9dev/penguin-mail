//! Message actions: the programs the person hands a message to, for Swift.
//! Their list and editor in Settings, a test from the editor, and a run
//! from a menu.
//!
//! What a program is given, how its reply is read and what the reply
//! asks for are `mailrs_client::message_actions`, as in the GTK app. A
//! run answers one message at a time through [`ActionRun::next`], with
//! the changes the reply asked for made already, and one Undo for all of
//! them.

use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::{Arc, Mutex, Weak};

use futures::future::LocalBoxFuture;
use mailrs_client::format::future_date;
use mailrs_client::message_actions::follow_up::{About, follow_up, target_of};
use mailrs_client::message_actions::hand::{Handing, hand_over};
use mailrs_client::message_actions::{self, Event, Leave, MessageAction, Outcome, Reply};
use mailrs_client::message_actions::{form, words};
use mailrs_client::packaging::BUILT_FOR;
use mailrs_client::settings::Change;
use mailrs_domain::translate::{gettext, with_reason};
use mailrs_domain::{MessageMeta, Role, Target};

use crate::accounts::{self, MailboxKey};
use crate::actions::{ActOutcome, Do, act_do};
use crate::compose::{DraftData, ReplyKindData, respond_with};
use crate::events::EngineListener;
use crate::listing::ThreadKey;
use crate::owner::{Owned, lock};
use crate::settings::SettingsHandle;
use crate::{FfiError, PenguinMail};

/// One action in the list in Settings.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MessageActionRow {
    pub name: String,
    /// The command line, as the person typed it.
    pub command: String,
    pub enabled: bool,
    /// The accessible names of its switch and its two buttons.
    pub switch_name: String,
    pub edit_name: String,
    pub remove_name: String,
}

/// The Message Actions group of Settings.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MessageActionsData {
    pub line: String,
    pub rows: Vec<MessageActionRow>,
    /// The editor's lines, over the command and over the test.
    pub about_command: String,
    pub about_test: String,
}

/// What the editor of an action holds. `was` is the name the action had,
/// or none for a new one.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MessageActionInput {
    pub was: Option<String>,
    pub name: String,
    pub command: String,
    /// The Message Menus switch.
    #[uniffi(default = true)]
    pub in_menus: bool,
    /// The New Mail switch.
    #[uniffi(default = false)]
    pub on_new_mail: bool,
    /// The addresses the chosen Accounts row stands for, none for every
    /// account.
    #[uniffi(default = [])]
    pub accounts: Vec<String>,
}

/// What pressing Send Test Message came to.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum ActionTest {
    /// The editor does not read as an action, for this reason.
    Problem { line: String },
    /// What the program answered, or why it did not.
    Said { line: String },
    /// The app stopped the program, as it does when the window closes.
    Stopped,
}

/// One message's answer in a run.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ActionAnswer {
    /// The conversation or message it was about.
    pub key: ThreadKey,
    /// What to tell the person, and the Undo for everything the run has
    /// changed so far.
    pub outcome: ActOutcome,
    /// A reply the program wrote, for the person to read and send.
    pub draft: Option<DraftData>,
}

impl From<MessageActionInput> for form::Typed {
    fn from(input: MessageActionInput) -> form::Typed {
        form::Typed {
            was: input.was,
            name: input.name,
            command: input.command,
            in_menus: input.in_menus,
            on_new_mail: input.on_new_mail,
            accounts: input.accounts,
        }
    }
}

fn actions_data(owned: &Owned) -> MessageActionsData {
    MessageActionsData {
        line: words::about(BUILT_FOR),
        rows: owned
            .settings
            .settings()
            .message_actions
            .iter()
            .map(|action| MessageActionRow {
                name: action.name.clone(),
                command: form::command_line(action),
                enabled: action.enabled,
                switch_name: words::switch_name(&action.name),
                edit_name: words::edit_name(&action.name),
                remove_name: words::remove_name(&action.name),
            })
            .collect(),
        about_command: words::about_command(),
        about_test: words::about_test(),
    }
}

/// The names the menus list, in the person's order.
pub(crate) fn listed(owned: &Owned) -> Vec<String> {
    owned
        .settings
        .settings()
        .message_actions
        .iter()
        .filter(|action| form::listed(action))
        .map(|action| action.name.clone())
        .collect()
}

#[uniffi::export]
impl SettingsHandle {
    /// The Message Actions group.
    pub async fn message_actions(&self) -> Result<MessageActionsData, FfiError> {
        self.ask(|owned, _| Box::pin(async move { actions_data(&owned) }))
            .await
    }

    /// Turns the action `name` on or off. Off keeps it for later and out of
    /// the menus.
    pub async fn set_message_action(&self, name: String, on: bool) -> Result<(), FfiError> {
        self.ask(move |owned, _| {
            Box::pin(async move {
                let saved = owned.settings.settings().message_actions;
                if let Some(mut action) = saved.into_iter().find(|action| action.name == name) {
                    action.enabled = on;
                    owned.change_settings(Change::SaveMessageAction {
                        was: Some(name),
                        action,
                    });
                }
            })
        })
        .await
    }

    pub async fn remove_message_action(&self, name: String) -> Result<(), FfiError> {
        self.ask(move |owned, _| {
            Box::pin(async move {
                owned.change_settings(Change::RemoveMessageAction(name));
            })
        })
        .await
    }

    /// Saves what the editor holds, or answers what it is missing.
    pub async fn save_message_action(
        &self,
        input: MessageActionInput,
    ) -> Result<Option<String>, FfiError> {
        self.ask(move |owned, _| {
            Box::pin(async move {
                let was = input.was.clone();
                let saved = owned.settings.settings().message_actions;
                match form::read(&input.into(), &saved) {
                    Ok(action) => {
                        owned.change_settings(Change::SaveMessageAction { was, action });
                        None
                    }
                    Err(problem) => Some(problem),
                }
            })
        })
        .await
    }

    /// Runs what the editor holds, saved or not, on the newest message of
    /// the conversation `on`, and says what came of it. Nothing the program
    /// asks for is done.
    pub async fn test_message_action(
        &self,
        input: MessageActionInput,
        on: Option<ThreadKey>,
    ) -> Result<ActionTest, FfiError> {
        // Taken here, so a window that closes before the owner gets to the
        // test starts no program.
        let leave = Leave::now();
        self.ask(move |owned, _| {
            Box::pin(async move {
                let saved = owned.settings.settings().message_actions;
                let action = match form::read(&input.into(), &saved) {
                    Ok(action) => action,
                    Err(line) => return ActionTest::Problem { line },
                };
                let Some(on) = on else {
                    return ActionTest::Said {
                        line: words::nothing_to_test(),
                    };
                };
                let handing = Handing {
                    event: Event::Test,
                    target: Target::thread(on.account, on.thread_id),
                    account: address_of(&owned, on.account).await,
                    mailbox: String::new(),
                    leave,
                };
                let name = action.name.clone();
                match hand_over(&owned.core, action, handing).await {
                    Ok((_, Outcome::Stopped)) => ActionTest::Stopped,
                    Ok((_, outcome)) => ActionTest::Said {
                        line: words::tested(&name, &outcome),
                    },
                    Err(err) => ActionTest::Said {
                        line: words::could_not_run(&name, &err),
                    },
                }
            })
        })
        .await
    }
}

async fn address_of(owned: &Owned, account: i64) -> String {
    crate::settings::account_of(owned, account)
        .await
        .map(|account| account.email)
        .unwrap_or_default()
}

#[uniffi::export]
impl PenguinMail {
    /// The message actions the menus list, by name.
    pub async fn listed_message_actions(&self) -> Result<Vec<String>, FfiError> {
        self.run(|owned| -> LocalBoxFuture<'static, Vec<String>> {
            Box::pin(async move { listed(&owned) })
        })
        .await
    }

    /// Hands `keys`, picked from the mailbox `from`, to the action `name`,
    /// one after another as [`ActionRun::next`] is called. A key that names
    /// a message hands over that one, and a conversation its newest. None
    /// when no menu lists such an action any more.
    pub async fn run_message_action(
        self: Arc<Self>,
        name: String,
        keys: Vec<ThreadKey>,
        from: MailboxKey,
    ) -> Result<Option<Arc<ActionRun>>, FfiError> {
        let leave = Leave::now();
        let mail = Arc::downgrade(&self);
        self.run(
            move |owned| -> LocalBoxFuture<'static, Result<Option<Arc<ActionRun>>, FfiError>> {
                Box::pin(async move {
                    let saved = owned.settings.settings().message_actions;
                    let Some(action) = form::named(&saved, &name) else {
                        return Ok(None);
                    };
                    if keys.iter().any(|key| owned.core.account(key.account).is_none()) {
                        return Err(FfiError::Failed {
                            reason: gettext("That account is not connected"),
                        });
                    }
                    Ok(Some(Arc::new(ActionRun {
                        mail,
                        action,
                        from,
                        alone: keys.len() == 1,
                        leave,
                        waiting: Mutex::new(keys.into()),
                        undos: Mutex::default(),
                    })))
                })
            },
        )
        .await?
    }

    /// Ends every program a message action started, and the runs with
    /// messages still to hand over. The main window calls it as it closes,
    /// since nobody is left to read how they went.
    pub fn stop_message_actions(&self) {
        message_actions::stop_all();
    }
}

/// One press of a message action, over every message it was pressed on.
#[derive(uniffi::Object)]
pub struct ActionRun {
    mail: Weak<PenguinMail>,
    action: MessageAction,
    from: MailboxKey,
    /// No other message is handed over with it, so a reply may be drafted.
    alone: bool,
    leave: Leave,
    waiting: Mutex<VecDeque<ThreadKey>>,
    /// The Undo of each change made so far.
    undos: Mutex<Vec<u64>>,
}

#[uniffi::export]
impl ActionRun {
    /// What to say while the program runs.
    pub fn line(&self) -> String {
        words::running(&self.action.name)
    }

    /// Hands over the next message, waits for the program and does what it
    /// asks for. None once every message had its turn, or the runs were
    /// stopped.
    pub async fn next(self: Arc<Self>) -> Result<Option<ActionAnswer>, FfiError> {
        let Some(key) = lock(&self.waiting).pop_front() else {
            return Ok(None);
        };
        let mail = self.mail.upgrade().ok_or(FfiError::Closed)?;
        let listener = Arc::clone(&mail.listener);
        let run = Arc::clone(&self);
        mail.run(
            move |owned| -> LocalBoxFuture<'static, Result<Option<ActionAnswer>, FfiError>> {
                Box::pin(async move { run.hand(owned, listener, key).await })
            },
        )
        .await?
    }
}

impl ActionRun {
    async fn hand(
        &self,
        owned: Rc<Owned>,
        listener: Arc<dyn EngineListener>,
        key: ThreadKey,
    ) -> Result<Option<ActionAnswer>, FfiError> {
        let settings = owned.settings.settings();
        let read = accounts::read(&owned.core, &settings)
            .await
            .map_err(FfiError::failed)?;
        let target = Target {
            account_id: key.account,
            thread_id: key.thread_id.clone(),
            message_id: key.message_id.clone(),
        };
        let handing = Handing {
            event: Event::Menu,
            target: target.clone(),
            account: address_of(&owned, key.account).await,
            mailbox: self.from.mailbox(&read.mail, &settings).title(),
            leave: self.leave,
        };
        let name = &self.action.name;
        let mut answer = ActionAnswer {
            key,
            outcome: ActOutcome::default(),
            draft: None,
        };
        let mut lines = Vec::new();
        match hand_over(&owned.core, self.action.clone(), handing).await {
            Ok((_, Outcome::Stopped)) => {
                lock(&self.waiting).clear();
                return Ok(None);
            }
            Ok((meta, Outcome::Done(reply))) => {
                let labels = read
                    .mail
                    .into_iter()
                    .find(|(account, _)| account.id == target.account_id)
                    .map(|(_, labels)| labels)
                    .unwrap_or_default();
                self.carry_out(&owned, &listener, target, meta, reply, &labels, &mut answer, &mut lines)
                    .await;
                // Marking mail read says nothing of its own, and the Undo
                // needs a line to stand beside.
                if lines.is_empty() && answer.draft.is_none() {
                    lines.push(words::done(name));
                }
            }
            Ok((_, outcome)) => lines.extend(words::trouble(name, &outcome)),
            Err(err) => lines.push(words::could_not_run(name, &err)),
        }
        let gathered = owned.undos.gather(&lock(&self.undos));
        if gathered.is_some_and(|undo| undo.apart) {
            // The toast now speaks for all of it, so an action after this
            // one starts a toast of its own.
            owned.in_flight.take_down();
        }
        answer.outcome.undo = gathered.map(|undo| undo.token);
        answer.outcome.toast = (!lines.is_empty()).then(|| lines.join("\n"));
        Ok(Some(answer))
    }

    /// Does what `reply` asks for on the message it answered, each as the
    /// press the matching button makes. What each says goes to `lines`.
    #[allow(clippy::too_many_arguments)]
    async fn carry_out(
        &self,
        owned: &Rc<Owned>,
        listener: &Arc<dyn EngineListener>,
        target: Target,
        meta: MessageMeta,
        reply: Reply,
        labels: &[mailrs_domain::Label],
        answer: &mut ActionAnswer,
        lines: &mut Vec<String>,
    ) {
        lines.extend(reply.toast.clone());
        // First, while the message is still where the reader left it. A
        // selection would open a composer for each of its rows.
        if let Some(words) = &reply.draft_reply {
            if self.alone {
                let to = ThreadKey {
                    message_id: None,
                    ..answer.key.clone()
                };
                let id = Some(meta.id.clone());
                match respond_with(owned, ReplyKindData::Reply, to, id, Some(words)).await {
                    Ok(draft) => answer.draft = Some(draft),
                    Err(err) => lines.push(with_reason(
                        &gettext("Could not open the reply: {reason}"),
                        &err,
                        &[],
                    )),
                }
            } else {
                tracing::warn!("a message action drafts a reply to one message at a time");
            }
        }
        let running = owned.core.account(target.account_id);
        let about = About {
            account_id: target.account_id,
            in_junk: meta.in_role(Role::Junk),
            labels,
            offers: mailrs_client::offered::offers_for(running.as_ref().map(|s| s.services())),
        };
        let asked = follow_up(&reply, &about, |at| future_date(at, chrono::Local::now()));
        for name in asked.missing {
            tracing::warn!(%name, "a message action asked for a label or folder the account has not got");
            lines.push(words::missing(&self.action.name, &name));
        }
        for press in asked.presses {
            let target = target_of(&press, &target);
            let key = ThreadKey {
                account: target.account_id,
                thread_id: target.thread_id,
                message_id: target.message_id,
            };
            let (owned, listener) = (Rc::clone(owned), Arc::clone(listener));
            match act_do(owned, listener, Do::Press(press), vec![key], self.from.clone()).await {
                Ok(outcome) => {
                    lines.extend(outcome.toast);
                    lock(&self.undos).extend(outcome.undo);
                    if outcome.move_on {
                        answer.outcome.move_on = true;
                        answer.outcome.next = outcome.next;
                    }
                }
                Err(err) => lines.push(err.to_string()),
            }
        }
    }
}
