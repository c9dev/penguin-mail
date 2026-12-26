//! Message actions: the programs the person hands a message to, for Swift.
//! Their list and editor in Settings, a test from the editor, a run from a
//! menu, and the runs new mail starts.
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
use crate::events::{EngineEvent, EngineListener};
use crate::listing::ThreadKey;
use crate::owner::{Owned, TaskSpawner, lock};
use crate::settings::SettingsHandle;
use crate::{FfiError, PenguinMail};

/// One action in the list in Settings.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MessageActionRow {
    pub name: String,
    /// The command line, as the person typed it.
    pub command: String,
    pub enabled: bool,
    /// Which new mail runs it, for the line under the command, or none
    /// when no new mail does.
    pub new_mail_line: Option<String>,
    /// What its editor opens with.
    pub in_menus: bool,
    pub on_new_mail: bool,
    /// The choices of the editor's Accounts row, and the one it has.
    pub choices: Vec<AccountChoiceData>,
    pub chosen: u32,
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
    /// The words of the editor's Runs On group.
    pub runs_on: RunsOnData,
    /// The Accounts row of a new action, which has every account.
    pub new_choices: Vec<AccountChoiceData>,
}

/// One choice of the editor's Accounts row.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AccountChoiceData {
    pub label: String,
    /// The addresses it stands for, none for every account. They go back
    /// in `MessageActionInput.accounts`.
    pub accounts: Vec<String>,
}

/// What hands the program a message: the menus, and new mail, which is
/// off until the person turns it on.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RunsOnData {
    pub title: String,
    pub menus: String,
    pub menus_detail: String,
    pub new_mail: String,
    pub new_mail_detail: String,
    pub accounts: String,
    /// Under the group while New Mail is on.
    pub caution: String,
}

impl From<words::RunsOn> for RunsOnData {
    fn from(words: words::RunsOn) -> RunsOnData {
        RunsOnData {
            title: words.title,
            menus: words.menus,
            menus_detail: words.menus_detail,
            new_mail: words.new_mail,
            new_mail_detail: words.new_mail_detail,
            accounts: words.accounts,
            caution: words.caution,
        }
    }
}

fn choices_data(choices: Vec<form::AccountChoice>) -> Vec<AccountChoiceData> {
    choices
        .into_iter()
        .map(|choice| AccountChoiceData {
            label: choice.label,
            accounts: choice.accounts,
        })
        .collect()
}

/// The runs new mail starts, over the owner's core.
pub(crate) type NewMailRuns = Rc<mailrs_client::message_actions::new_mail::NewMail<OwnHost>>;

/// What the runs of new mail ask of the Mac app: the saved actions, the
/// main window's toast, and the owner's thread.
pub(crate) struct OwnHost {
    pub(crate) settings: Rc<dyn crate::owner::Preferences>,
    pub(crate) listener: Arc<dyn EngineListener>,
    pub(crate) tasks: TaskSpawner,
}

impl mailrs_client::message_actions::new_mail::Host for OwnHost {
    fn actions(&self) -> Vec<MessageAction> {
        self.settings.settings().message_actions
    }

    fn say(&self, words: &str) {
        self.listener.changed(EngineEvent::Notice {
            line: words.to_string(),
        });
    }

    fn spawn(&self, work: LocalBoxFuture<'static, ()>) {
        self.tasks.spawn(work);
    }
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

async fn actions_data(owned: &Owned) -> MessageActionsData {
    let addresses: Vec<String> = owned
        .core
        .read(mailrs_store::accounts::list_accounts)
        .await
        .map(|accounts| mailrs_domain::mail_accounts(&accounts))
        .unwrap_or_default()
        .into_iter()
        .map(|account| account.email)
        .collect();
    MessageActionsData {
        line: words::about(BUILT_FOR),
        rows: owned
            .settings
            .settings()
            .message_actions
            .iter()
            .map(|action| {
                let typed = form::Typed::of(Some(action));
                let (choices, chosen) = form::account_choices(&addresses, &typed.accounts);
                MessageActionRow {
                    name: action.name.clone(),
                    command: typed.command,
                    enabled: action.enabled,
                    new_mail_line: words::new_mail_in_words(action),
                    in_menus: typed.in_menus,
                    on_new_mail: typed.on_new_mail,
                    choices: choices_data(choices),
                    chosen: chosen as u32,
                    switch_name: words::switch_name(&action.name),
                    edit_name: words::edit_name(&action.name),
                    remove_name: words::remove_name(&action.name),
                }
            })
            .collect(),
        about_command: words::about_command(),
        about_test: words::about_test(),
        runs_on: words::runs_on().into(),
        new_choices: choices_data(form::account_choices(&addresses, &[]).0),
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
        self.ask(|owned, _| Box::pin(async move { actions_data(&owned).await }))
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

    /// Ends every program the person started from a message action, and
    /// the runs with messages still to hand over. The main window calls it
    /// as it closes, since nobody is left to read how they went. The ones
    /// new mail started go on until the app quits.
    pub fn stop_message_actions(&self) {
        message_actions::stop_picked();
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

#[cfg(feature = "fake")]
impl PenguinMail {
    /// For tests: treats the newest message of each of `keys` as mail that
    /// just arrived, as a new-mail event does, and the demo gets none. One
    /// event for each account, as the engine sends.
    pub async fn pretend_new_mail(&self, keys: Vec<ThreadKey>) -> Result<(), FfiError> {
        self.run(move |owned| -> LocalBoxFuture<'static, ()> {
            Box::pin(async move {
                let mut arrived: Vec<(i64, Vec<String>)> = Vec::new();
                for key in keys {
                    let (account, thread) = (key.account, key.thread_id);
                    let newest = owned
                        .core
                        .read(move |c| mailrs_store::messages::thread_messages(c, account, &thread))
                        .await
                        .ok()
                        .and_then(|messages| messages.last().map(|m| m.id.clone()));
                    let Some(id) = newest else { continue };
                    match arrived.iter_mut().find(|(a, _)| *a == account) {
                        Some((_, ids)) => ids.push(id),
                        None => arrived.push((account, vec![id])),
                    }
                }
                for (account, ids) in arrived {
                    owned.announce_after_rules(account, ids).await;
                }
            })
        })
        .await
    }
}
