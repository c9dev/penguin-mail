//! Message actions that new mail starts. Each new message that is still in
//! an inbox once the local rules had it goes to every action whose trigger
//! is new mail, one run after another, and the engine carries out what a
//! program answers with no window needed, so this works from the tray too.
//!
//! The changes skip the undo history: nobody pressed anything, and Undo in
//! the window takes back what the person did last, as for the rules.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

use gtk::glib;
use mailrs_client::message_actions::{self, Event, Facts, MessageAction, Outcome};
use mailrs_domain::translate::{fill, gettext};
use mailrs_domain::{AccountId, MessageMeta, Role, Target};
use mailrs_sync::History;

use super::App;
use super::announce::announced;

/// The runs new mail started that wait their turn. One program runs at a
/// time, so a morning's mail does not start dozens of them at once.
#[derive(Default)]
pub(super) struct Queue {
    waiting: RefCell<VecDeque<Run>>,
    busy: Cell<bool>,
}

/// One action to run on one new message.
struct Run {
    action: MessageAction,
    /// The address of the account the message is in.
    account: String,
    message: MessageMeta,
}

impl App {
    /// Whether any saved action runs on new mail, so the store is only
    /// read for one that does.
    fn runs_on_new_mail(&self) -> bool {
        self.settings_with(|s| {
            s.message_actions
                .iter()
                .any(|action| action.enabled && action.events.contains(&Event::NewMail))
        })
    }

    /// Reads the new messages `message_ids` names in `account_id` and
    /// hands them on, for an account whose rules ran on the server.
    pub(super) fn new_mail_for_actions(
        self: &Rc<Self>,
        account_id: AccountId,
        message_ids: &[String],
    ) {
        if !self.runs_on_new_mail() {
            return;
        }
        let (this, ids) = (Rc::clone(self), message_ids.to_vec());
        glib::spawn_future_local(async move {
            match this
                .core
                .read(move |c| announced(c, account_id, &ids))
                .await
            {
                Ok(found) => this.hand_new_mail(account_id, &found),
                Err(err) => {
                    tracing::warn!(account = account_id, %err, "could not read new mail for its actions")
                }
            }
        });
    }

    /// Queues a run of each action new mail in `account_id` starts, for
    /// each of `found` still in the inbox, and starts the queue.
    pub(super) fn hand_new_mail(self: &Rc<Self>, account_id: AccountId, found: &[MessageMeta]) {
        if !self.runs_on_new_mail() {
            return;
        }
        let Some(account) = self
            .mail_accounts()
            .into_iter()
            .find(|account| account.id == account_id)
            .map(|account| account.email)
        else {
            return;
        };
        let actions: Vec<MessageAction> = self.settings_with(|s| {
            s.message_actions
                .iter()
                .filter(|action| action.runs_on_new_mail(&account))
                .cloned()
                .collect()
        });
        {
            let mut waiting = self.automatic.waiting.borrow_mut();
            for message in found.iter().filter(|m| m.in_role(Role::Inbox)) {
                for action in &actions {
                    waiting.push_back(Run {
                        action: action.clone(),
                        account: account.clone(),
                        message: message.clone(),
                    });
                }
            }
        }
        self.run_waiting();
    }

    /// Works through the queue, unless a run of it is already doing so.
    fn run_waiting(self: &Rc<Self>) {
        if self.automatic.busy.replace(true) {
            return;
        }
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            loop {
                let next = this.automatic.waiting.borrow_mut().pop_front();
                let Some(run) = next else {
                    break;
                };
                this.run_on_new_mail(run).await;
            }
            this.automatic.busy.set(false);
        });
    }

    /// Hands one new message to one action and carries out its reply.
    /// Only the program's own words and a failure reach the window: a
    /// quiet success on every new message would bury the toasts that
    /// matter.
    async fn run_on_new_mail(self: &Rc<Self>, run: Run) {
        let Run {
            action,
            account,
            message,
        } = run;
        let account_id = message.account_id;
        let target = Target {
            account_id,
            thread_id: message.thread_id.clone(),
            message_id: Some(message.id.clone()),
        };
        let actions = self.core.actions();
        let folder = mailrs_client::folders::cache()
            .join(mailrs_sync::config::DIR_NAME)
            .join("message-actions");
        let mailbox = gettext("Inbox");
        let running = action.clone();
        let ran = self
            .core
            .call(async move {
                let raw = actions.export_message(account_id, &message.id).await?;
                let facts = Facts::of(Event::NewMail, &message, &account, &mailbox);
                let outcome =
                    message_actions::run(&running, &raw, &facts, &folder, message_actions::TIMEOUT)
                        .await;
                if let Outcome::Done(reply) = &outcome {
                    for change in message_actions::changes(reply) {
                        let done = actions
                            .run(std::slice::from_ref(&target), change, History::Skip)
                            .await;
                        if let Some(error) = done.first_error() {
                            tracing::warn!(
                                action = %running.name,
                                %error,
                                "a change a message action asked for did not go through"
                            );
                        }
                    }
                }
                Ok::<_, anyhow::Error>(outcome)
            })
            .await;
        let words = match ran {
            Ok(Outcome::Done(reply)) => reply.toast.map(|said| {
                fill(
                    &gettext("{action}: {said}"),
                    &[("action", &action.name), ("said", &said)],
                )
            }),
            Ok(outcome) => crate::ui::message_actions::trouble(&action.name, &outcome),
            Err(err) => Some(mailrs_domain::translate::with_reason(
                &gettext("Could not run {action}: {reason}"),
                &err,
                &[("action", &action.name)],
            )),
        };
        if let Some(words) = words {
            tracing::info!(action = %action.name, "{words}");
            if let Some(window) = self.window() {
                window.toast(&words);
            }
        }
    }

    /// For the demo, which gets no new mail: treats the messages
    /// `message_ids` names as if they had just arrived, through the same
    /// path a new-mail event takes.
    pub(crate) fn demo_new_mail(self: &Rc<Self>, message_ids: Vec<String>) {
        if !self.core.demo {
            return;
        }
        for account in self.mail_accounts() {
            self.after_rules(account.id, message_ids.clone());
        }
    }
}
