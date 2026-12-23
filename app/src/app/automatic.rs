//! Message actions that new mail runs. Each new message still in an inbox
//! once the local rules had it goes to every action turned on for new
//! mail, and the engine carries out what a program answers, so this works
//! from the tray with no window open.
//!
//! Anyone can send the person mail, so the runs are held back: one at a
//! time, a limit on how many wait, and none for old mail. An account's
//! first listing brings no new-mail event, so adding one runs nothing.
//!
//! The changes skip the undo history: nobody pressed anything, and Undo in
//! the window takes back what the person did last, as for the rules.

use std::cell::{Cell, RefCell};
use std::collections::{HashSet, VecDeque};
use std::rc::Rc;

use gtk::glib;
use mailrs_client::message_actions::{self as runner, Event, Facts, Leave, MessageAction, Outcome};
use mailrs_client::offered::{Filing, offers_for};
use mailrs_client::packaging::BUILT_FOR;
use mailrs_domain::translate::{fill, gettext, with_reason};
use mailrs_domain::{AccountId, MessageMeta, Target};
use mailrs_sync::{History, MailAction};

use super::App;
use super::announce::announced;

/// The runs new mail started that wait their turn.
#[derive(Default)]
pub(super) struct Queue {
    waiting: RefCell<VecDeque<Waiting>>,
    /// Something is working through them.
    busy: Cell<bool>,
    /// What went wrong and was said since the queue was last empty.
    told: RefCell<HashSet<String>>,
}

/// One action to run on one new message. Both are looked up again when
/// their turn comes: by then the action may be off, or the message filed.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Waiting {
    action: String,
    account_id: AccountId,
    message_id: String,
}

impl Queue {
    /// Puts `runs` at the end, up to the limit, and says whether all of
    /// them fit.
    fn add(&self, runs: impl IntoIterator<Item = Waiting>) -> bool {
        let mut waiting = self.waiting.borrow_mut();
        for run in runs {
            if waiting.len() >= runner::MOST_WAITING {
                return false;
            }
            waiting.push_back(run);
        }
        true
    }

    /// Whether `words` are news. A broken program fails the same way on
    /// each message, and one toast says it for all that wait.
    fn first_told(&self, words: &str) -> bool {
        self.told.borrow_mut().insert(words.to_string())
    }
}

impl App {
    /// The actions new mail in `account_id` runs, and the account's
    /// address. None in a package that cannot start a program.
    fn actions_for_new_mail(&self, account_id: AccountId) -> (String, Vec<MessageAction>) {
        let account = self
            .account(account_id)
            .map(|account| account.email)
            .unwrap_or_default();
        let actions = match runner::runs_in(BUILT_FOR) {
            true => self.settings_with(|s| {
                s.message_actions
                    .iter()
                    .filter(|action| action.takes_new_mail(&account))
                    .cloned()
                    .collect()
            }),
            false => Vec::new(),
        };
        (account, actions)
    }

    /// Reads the new messages `message_ids` names and hands them on, for
    /// an account whose rules run on the server.
    pub(super) fn read_for_actions(
        self: &Rc<Self>,
        account_id: AccountId,
        message_ids: Vec<String>,
    ) {
        // The store is only read for an action that wants the mail.
        if self.actions_for_new_mail(account_id).1.is_empty() {
            return;
        }
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            match this
                .core
                .read(move |c| announced(c, account_id, &message_ids))
                .await
            {
                Ok(found) => this.hand_to_actions(account_id, &found),
                Err(err) => {
                    tracing::warn!(account = account_id, %err, "could not read new mail for the message actions")
                }
            }
        });
    }

    /// Queues a run of each action that new mail in `account_id` starts,
    /// for each of `found`, and works through the queue.
    pub(super) fn hand_to_actions(self: &Rc<Self>, account_id: AccountId, found: &[MessageMeta]) {
        let (_, actions) = self.actions_for_new_mail(account_id);
        if actions.is_empty() {
            return;
        }
        let now = mailrs_sync::now_millis();
        let runs = found
            .iter()
            .filter(|message| runner::fresh(message, now))
            .flat_map(|message| {
                actions.iter().map(|action| Waiting {
                    action: action.name.clone(),
                    account_id,
                    message_id: message.id.clone(),
                })
            });
        if !self.automatic.add(runs) {
            tracing::warn!(
                account = account_id,
                "too much new mail at once for the message actions"
            );
            self.say(&gettext(
                "A lot of new mail came at once, so message actions left some of it out",
            ));
        }
        self.work_through();
    }

    /// Runs what waits, one after another, unless that is going on.
    fn work_through(self: &Rc<Self>) {
        if self.automatic.busy.replace(true) {
            return;
        }
        let this = Rc::clone(self);
        let leave = Leave::until_quit();
        glib::spawn_future_local(async move {
            loop {
                let next = this.automatic.waiting.borrow_mut().pop_front();
                let Some(next) = next else { break };
                this.run_on_new_mail(next, leave).await;
            }
            this.automatic.told.borrow_mut().clear();
            this.automatic.busy.set(false);
        });
    }

    /// Hands one new message to one action and carries out its reply.
    /// Only a failure and the program's own words are said: a toast for
    /// each quiet success would bury the ones that matter.
    async fn run_on_new_mail(self: &Rc<Self>, next: Waiting, leave: Leave) {
        let Waiting {
            action: name,
            account_id,
            message_id,
        } = next;
        let (account, actions) = self.actions_for_new_mail(account_id);
        let Some(action) = actions.into_iter().find(|action| action.name == name) else {
            return;
        };
        let ids = vec![message_id];
        let message = match self
            .core
            .read(move |c| announced(c, account_id, &ids))
            .await
        {
            Ok(found) => found.into_iter().next(),
            Err(err) => {
                tracing::warn!(account = account_id, %err, "could not read new mail for a message action");
                return;
            }
        };
        let Some(message) = message.filter(|m| runner::fresh(m, mailrs_sync::now_millis())) else {
            return;
        };
        let mail = self.core.actions();
        let target = Target {
            account_id,
            thread_id: message.thread_id.clone(),
            message_id: Some(message.id.clone()),
        };
        let mailbox = gettext("Inbox");
        let ran = self
            .core
            .call(async move {
                let raw = mail.export_message(account_id, &message.id).await?;
                let facts = Facts::of(Event::NewMail, &message, &account, &mailbox);
                Ok::<_, anyhow::Error>(
                    runner::run(
                        &action,
                        &raw,
                        &facts,
                        &runner::folder(),
                        runner::TIMEOUT,
                        leave,
                    )
                    .await,
                )
            })
            .await;
        match ran {
            Ok(Outcome::Done(reply)) => {
                // Not logged: the program may quote the message.
                if let (Some(said), Some(window)) = (&reply.toast, self.window()) {
                    window.toast(&fill(
                        &gettext("{action}: {said}"),
                        &[("action", &name), ("said", said)],
                    ));
                }
                let running = self.core.account(account_id);
                let offers = offers_for(running.as_ref().map(|sync| sync.services()));
                let changes =
                    runner::changes(&reply, &self.labels_of(account_id), Filing::of([offers]));
                for missing in &changes.missing {
                    self.say(&fill(
                        &gettext("{action} found no label or folder named “{name}”"),
                        &[("action", &name), ("name", missing)],
                    ));
                }
                self.change_new_mail(&name, target, changes.actions).await;
            }
            Ok(outcome) => {
                if outcome != Outcome::Stopped {
                    tracing::warn!(account = account_id, "a message action failed on new mail");
                }
                if let Some(words) = crate::ui::message_actions::trouble(&name, &outcome) {
                    self.say(&words);
                }
            }
            Err(err) => self.say(&with_reason(
                &gettext("Could not run {action}: {reason}"),
                &err,
                &[("action", &name)],
            )),
        }
    }

    async fn change_new_mail(&self, name: &str, target: Target, changes: Vec<MailAction>) {
        let mail = self.core.actions();
        let done = self
            .core
            .call(async move {
                let mut errors = Vec::new();
                for change in changes {
                    // A reminder is kept for the conversation.
                    let whole = matches!(change, MailAction::Remind { .. });
                    let target = Target {
                        message_id: target.message_id.clone().filter(|_| !whole),
                        ..target.clone()
                    };
                    let done = mail.run(&[target], change, History::Skip).await;
                    errors.extend(done.first_error().map(str::to_string));
                }
                Ok::<_, anyhow::Error>(errors)
            })
            .await;
        let error = match done {
            Ok(errors) => errors.into_iter().next(),
            Err(err) => Some(err.to_string()),
        };
        if let Some(error) = error {
            self.say(&with_reason(
                &gettext("{action} could not change the message: {reason}"),
                &error,
                &[("action", name)],
            ));
        }
    }

    /// Says once what went wrong, in the window when there is one. The log
    /// leaves the words out, since a program's errors may quote the message.
    fn say(&self, words: &str) {
        if !self.automatic.first_told(words) {
            return;
        }
        if let Some(window) = self.window() {
            window.toast(words);
        }
    }

    /// For the demo, which gets no new mail: treats the messages
    /// `message_ids` names as just arrived, as a new-mail event does.
    pub(crate) fn demo_new_mail(self: &Rc<Self>, message_ids: &[String]) {
        if !self.core.demo {
            return;
        }
        for account in self.mail_accounts() {
            self.after_rules(account.id, message_ids.to_vec());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flood_of_new_mail_fills_the_queue_and_no_more() {
        let queue = Queue::default();
        let run = |n: usize| Waiting {
            action: "Sort".to_string(),
            account_id: 1,
            message_id: format!("m{n}"),
        };
        assert!(queue.add((0..runner::MOST_WAITING).map(run)));
        assert!(!queue.add((0..5).map(run)));
        assert_eq!(queue.waiting.borrow().len(), runner::MOST_WAITING);
        assert_eq!(queue.waiting.borrow_mut().pop_front(), Some(run(0)));
        assert!(queue.add([run(7)]), "a run that ended leaves room");
    }

    #[test]
    fn the_same_failure_is_told_once() {
        let queue = Queue::default();
        assert!(queue.first_told("Sort failed with status 1"));
        assert!(!queue.first_told("Sort failed with status 1"));
        assert!(queue.first_told("Sort failed with status 2"));
    }
}
