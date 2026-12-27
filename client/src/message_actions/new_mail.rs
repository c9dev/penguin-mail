//! Message actions that new mail runs. Each new message still in an inbox
//! once the local rules had it goes to every action turned on for new
//! mail, and the engine carries out what a program answers, so this works
//! with no window open: from the GTK app's tray, or the Mac app's menu bar.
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

use futures::future::LocalBoxFuture;
use mailrs_domain::translate::gettext;
use mailrs_domain::{AccountId, MessageMeta, Target};
use mailrs_sync::{History, MailAction};

use super::{
    Event, Facts, Leave, MOST_WAITING, MessageAction, Outcome, TIMEOUT, changes, folder, fresh,
    runs_in, words,
};
use crate::core::Core;
use crate::notify::run::announced;
use crate::offered::{Filing, offers_for};
use crate::packaging::BUILT_FOR;

/// What the runs ask of the app they run in.
pub trait Host: 'static {
    /// The message actions saved now.
    fn actions(&self) -> Vec<MessageAction>;
    /// Shows `words` to the person, in the main window while there is
    /// one. Nothing else is said, and the log leaves the words out, since
    /// a program's words may quote the message.
    fn say(&self, words: &str);
    /// Runs `work` on this thread, with nobody waiting for it.
    fn spawn(&self, work: LocalBoxFuture<'static, ()>);
}

/// One action to run on one new message. Both are looked up again when
/// their turn comes: by then the action may be off, or the message filed.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Waiting {
    action: String,
    account_id: AccountId,
    message_id: String,
}

/// The runs new mail started that wait their turn.
#[derive(Default)]
struct Queue {
    waiting: RefCell<VecDeque<Waiting>>,
    /// Something is working through them.
    busy: Cell<bool>,
    /// What went wrong and was said since the queue was last empty.
    told: RefCell<HashSet<String>>,
}

impl Queue {
    /// Puts `runs` at the end, up to the limit, and says whether all of
    /// them fit.
    fn add(&self, runs: impl IntoIterator<Item = Waiting>) -> bool {
        let mut waiting = self.waiting.borrow_mut();
        for run in runs {
            if waiting.len() >= MOST_WAITING {
                return false;
            }
            waiting.push_back(run);
        }
        true
    }

    /// Whether `words` are news. A broken program fails the same way on
    /// each message, and one line says it for all that wait.
    fn first_told(&self, words: &str) -> bool {
        self.told.borrow_mut().insert(words.to_string())
    }
}

/// The actions of `actions` that new mail in the account at `address`
/// runs. None in a package that cannot start a program.
pub fn for_new_mail(actions: &[MessageAction], address: &str) -> Vec<MessageAction> {
    if !runs_in(BUILT_FOR) {
        return Vec::new();
    }
    actions
        .iter()
        .filter(|action| action.takes_new_mail(address))
        .cloned()
        .collect()
}

/// The message actions new mail runs, and the queue of those waiting.
pub struct NewMail<H> {
    core: Rc<Core>,
    host: H,
    queue: Queue,
}

impl<H: Host> NewMail<H> {
    pub fn new(core: Rc<Core>, host: H) -> Rc<Self> {
        Rc::new(NewMail {
            core,
            host,
            queue: Queue::default(),
        })
    }

    pub fn host(&self) -> &H {
        &self.host
    }

    /// Whether any action takes new mail at all, before the store is
    /// read for one.
    fn any_wanted(&self) -> bool {
        runs_in(BUILT_FOR)
            && self
                .host
                .actions()
                .iter()
                .any(|action| action.enabled && action.on_new_mail)
    }

    /// The account's address and the actions its new mail runs.
    async fn actions_for(&self, account_id: AccountId) -> (String, Vec<MessageAction>) {
        let address = self
            .core
            .read(move |c| mailrs_store::accounts::account(c, account_id))
            .await
            .ok()
            .flatten()
            .map(|account| account.email)
            .unwrap_or_default();
        let actions = for_new_mail(&self.host.actions(), &address);
        (address, actions)
    }

    /// Reads the new messages `message_ids` names and hands them on, for
    /// an account whose rules run on the server. The store is only read
    /// when an action wants the mail.
    pub fn arrived(self: &Rc<Self>, account_id: AccountId, message_ids: Vec<String>) {
        if !self.any_wanted() {
            return;
        }
        let this = Rc::clone(self);
        self.host.spawn(Box::pin(async move {
            match this
                .core
                .read(move |c| announced(c, account_id, &message_ids))
                .await
            {
                Ok(found) => this.hand(account_id, found).await,
                Err(err) => {
                    tracing::warn!(account = account_id, %err, "could not read new mail for the message actions")
                }
            }
        }));
    }

    /// Hands on `found`, new mail the local rules had already.
    pub fn found(self: &Rc<Self>, account_id: AccountId, found: &[MessageMeta]) {
        if !self.any_wanted() || found.is_empty() {
            return;
        }
        let (this, found) = (Rc::clone(self), found.to_vec());
        self.host
            .spawn(Box::pin(async move { this.hand(account_id, found).await }));
    }

    /// Queues a run of each action that new mail in `account_id` starts,
    /// for each of `found`, and works through the queue.
    async fn hand(self: &Rc<Self>, account_id: AccountId, found: Vec<MessageMeta>) {
        let (_, actions) = self.actions_for(account_id).await;
        if actions.is_empty() {
            return;
        }
        let now = mailrs_sync::now_millis();
        let runs = found
            .iter()
            .filter(|message| fresh(message, now))
            .flat_map(|message| {
                actions.iter().map(|action| Waiting {
                    action: action.name.clone(),
                    account_id,
                    message_id: message.id.clone(),
                })
            });
        if !self.queue.add(runs) {
            tracing::warn!(
                account = account_id,
                "too much new mail at once for the message actions"
            );
            self.say_once(&words::flood());
        }
        self.work_through().await;
    }

    /// Runs what waits, one after another, unless that is going on.
    async fn work_through(self: &Rc<Self>) {
        if self.queue.busy.replace(true) {
            return;
        }
        let leave = Leave::until_quit();
        loop {
            let next = self.queue.waiting.borrow_mut().pop_front();
            let Some(next) = next else { break };
            self.run_on_new_mail(next, leave).await;
        }
        self.queue.told.borrow_mut().clear();
        self.queue.busy.set(false);
    }

    /// Hands one new message to one action and carries out its reply.
    /// Only a failure and the program's own words are said: a line for
    /// each quiet success would bury the ones that matter.
    async fn run_on_new_mail(&self, next: Waiting, leave: Leave) {
        let Waiting {
            action: name,
            account_id,
            message_id,
        } = next;
        let (account, actions) = self.actions_for(account_id).await;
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
        let Some(message) = message.filter(|m| fresh(m, mailrs_sync::now_millis())) else {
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
                // Nobody is waiting on it, so what a person asked for goes first.
                let raw =
                    mailrs_sync::background(mail.export_message(account_id, &message.id)).await?;
                let facts = Facts::of(Event::NewMail, &message, &account, &mailbox);
                Ok::<_, anyhow::Error>(
                    super::run(&action, &raw, &facts, &folder(), TIMEOUT, leave).await,
                )
            })
            .await;
        match ran {
            Ok(Outcome::Done(reply)) => {
                // Not logged: the program may quote the message.
                if let Some(said) = &reply.toast {
                    self.host.say(&words::said(&name, said));
                }
                let running = self.core.account(account_id);
                let offers = offers_for(running.as_ref().map(|sync| sync.services()));
                let labels = self
                    .core
                    .read(move |c| mailrs_store::labels::list_labels(c, account_id))
                    .await
                    .unwrap_or_default();
                let changes = changes(&reply, &labels, Filing::of([offers]));
                for missing in &changes.missing {
                    self.say_once(&words::missing(&name, missing));
                }
                self.change_new_mail(&name, target, changes.actions).await;
            }
            Ok(outcome) => {
                if outcome != Outcome::Stopped {
                    tracing::warn!(account = account_id, "a message action failed on new mail");
                }
                if let Some(words) = words::trouble(&name, &outcome) {
                    self.say_once(&words);
                }
            }
            Err(err) => self.say_once(&words::could_not_run(&name, &err)),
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
            self.say_once(&words::could_not_change(name, &error));
        }
    }

    /// Says `words` once until the queue is next empty.
    fn say_once(&self, words: &str) {
        if self.queue.first_told(words) {
            self.host.say(words);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(n: usize) -> Waiting {
        Waiting {
            action: "Sort".to_string(),
            account_id: 1,
            message_id: format!("m{n}"),
        }
    }

    #[test]
    fn a_flood_of_new_mail_fills_the_queue_and_no_more() {
        let queue = Queue::default();
        assert!(queue.add((0..MOST_WAITING).map(run)));
        assert!(!queue.add((0..5).map(run)));
        assert_eq!(queue.waiting.borrow().len(), MOST_WAITING);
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

    #[test]
    fn only_actions_on_for_new_mail_in_that_account_take_it() {
        let action = |name: &str, on: bool, accounts: &[&str]| MessageAction {
            name: name.into(),
            command: "true".into(),
            on_new_mail: on,
            accounts: accounts.iter().map(|a| a.to_string()).collect(),
            ..MessageAction::default()
        };
        let actions = [
            action("Menus only", false, &[]),
            action("Every account", true, &[]),
            action("Work", true, &["work@example.com"]),
        ];
        let names = |address: &str| -> Vec<String> {
            for_new_mail(&actions, address)
                .into_iter()
                .map(|a| a.name)
                .collect()
        };
        if !runs_in(BUILT_FOR) {
            assert!(names("work@example.com").is_empty());
            return;
        }
        assert_eq!(names("work@example.com"), ["Every account", "Work"]);
        assert_eq!(names("me@example.com"), ["Every account"]);
    }
}
