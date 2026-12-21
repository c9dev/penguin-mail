//! Running a message action from the window: handing a message to the
//! program the person named in Preferences, saying how it went, and
//! carrying out what the program's reply asks for as presses of the
//! window's own, so Undo takes them back like any other.
//!
//! The program runs on the engine's runtime, so a slow one never holds up
//! the window. Its answer can come after the reader has moved on: a
//! follow-up then acts on the message it was asked about, as a carried
//! press, and leaves the conversation on screen alone.

use std::rc::Rc;

use gtk::glib;
use mailrs_client::message_actions::{self, Event, Facts, Outcome, Reply};
use mailrs_domain::translate::{fill, gettext, with_reason};
use mailrs_domain::{AccountId, LabelKind, Target};
use mailrs_sync::TriageAction;

use super::MainWindow;
use super::message_menu::message_of;
use super::press::{Button, Press, Scope};
use super::reach::Reach;
use crate::ui::conversation::ConversationView;

impl MainWindow {
    /// Runs the action named `name` on one message of `view`, from that
    /// message's menu.
    pub(super) fn run_message_action(
        self: &Rc<Self>,
        view: &Rc<ConversationView>,
        name: &str,
        message_id: &str,
    ) {
        if let Some(target) = self.message_target(view, message_id) {
            self.hand_over(view, name, vec![target]);
        }
    }

    /// Runs the action named `name` on what `view` reaches: each selected
    /// row, or the open conversation. A conversation hands over its newest
    /// message.
    pub(super) fn run_action_on_reach(self: &Rc<Self>, view: &Rc<ConversationView>, name: &str) {
        let targets = self.reach(view).targets;
        if targets.is_empty() {
            return self.toast(&gettext("Open a conversation first"));
        }
        self.hand_over(view, name, targets);
    }

    /// Hands each of `targets` to the action, one after another, so a
    /// large selection does not start a program per row at once.
    fn hand_over(self: &Rc<Self>, view: &Rc<ConversationView>, name: &str, targets: Vec<Target>) {
        let Some(action) = self.settings_with(|s| {
            s.message_actions
                .iter()
                .find(|action| action.name == name && action.in_menus())
                .cloned()
        }) else {
            return;
        };
        if targets
            .iter()
            .any(|target| self.core.account(target.account_id).is_none())
        {
            return self.toast(&gettext("That account is not connected"));
        }
        let mailbox = self.mailbox_of(view).title();
        let accounts = self.mail_accounts();
        let folder = mailrs_client::folders::cache()
            .join(mailrs_sync::config::DIR_NAME)
            .join("message-actions");
        // The overlay shows one toast at a time, so this one stays only
        // until the first answer: left to time out, it would hold the
        // answer, and the Undo of what the reply asked for, back behind it.
        let running_toast = adw::Toast::builder()
            .title(super::toast_title(&fill(
                &gettext("Running {action}…"),
                &[("action", &action.name)],
            )))
            .timeout(0)
            .build();
        self.toast_overlay().add_toast(running_toast.clone());
        let (this, view) = (Rc::clone(self), Rc::clone(view));
        glib::spawn_future_local(async move {
            for target in targets {
                let account = accounts
                    .iter()
                    .find(|account| account.id == target.account_id)
                    .map(|account| account.email.clone())
                    .unwrap_or_default();
                let (actions, db) = (this.core.actions(), this.core.db.clone());
                let (running, mailbox, folder) = (action.clone(), mailbox.clone(), folder.clone());
                let (account_id, thread_id, wanted) = (
                    target.account_id,
                    target.thread_id.clone(),
                    target.message_id.clone(),
                );
                let ran = this
                    .core
                    .call(async move {
                        let messages = db
                            .read(move |c| {
                                mailrs_store::messages::thread_messages(c, account_id, &thread_id)
                            })
                            .await?;
                        let meta = message_actions::pick(messages, wanted.as_deref())
                            .ok_or_else(|| anyhow::anyhow!(gettext("the message is gone")))?;
                        let raw = actions.export_message(account_id, &meta.id).await?;
                        let facts = Facts::of(Event::Menu, &meta, &account, &mailbox);
                        let outcome = message_actions::run(
                            &running,
                            &raw,
                            &facts,
                            &folder,
                            message_actions::TIMEOUT,
                        )
                        .await;
                        Ok::<_, anyhow::Error>((meta.id, outcome))
                    })
                    .await;
                running_toast.dismiss();
                match ran {
                    Ok((message_id, outcome)) => {
                        let target = Target {
                            message_id: Some(message_id),
                            ..target
                        };
                        this.answered(&view, &action.name, target, outcome);
                    }
                    Err(err) => this.toast(&with_reason(
                        &gettext("Could not run {action}: {reason}"),
                        &err,
                        &[("action", &action.name)],
                    )),
                }
            }
        });
    }

    /// Says how one run went, and on success carries out its reply.
    fn answered(
        self: &Rc<Self>,
        view: &Rc<ConversationView>,
        name: &str,
        target: Target,
        outcome: Outcome,
    ) {
        match outcome {
            Outcome::Done(reply) => {
                let words = reply
                    .toast
                    .clone()
                    .unwrap_or_else(|| fill(&gettext("{action} is done"), &[("action", name)]));
                self.toast(&words);
                self.follow_up(view, target, &reply);
            }
            outcome => {
                if let Some(words) = crate::ui::message_actions::trouble(name, &outcome) {
                    self.toast(&words);
                }
            }
        }
    }

    /// Carries out what a reply asks for on the message it answered, each
    /// as the press the matching button makes. A label the account does
    /// not have, or a label on an account that files in folders, is left
    /// out with a line in the log.
    fn follow_up(self: &Rc<Self>, view: &Rc<ConversationView>, target: Target, reply: &Reply) {
        if !reply.changes_mail() {
            return;
        }
        let mut presses = Vec::new();
        if let Some(name) = &reply.label {
            match self.label_named(target.account_id, name) {
                Some(id) => presses.push(Press::Label(TriageAction::AddLabel(id))),
                None => tracing::warn!(
                    label = %name,
                    "a message action asked for a label this account has not got"
                ),
            }
        }
        if let Some(color) = reply.flag {
            presses.push(Press::Flag(Some(color)));
        }
        match reply.mark_read {
            Some(true) => presses.push(Press::Button(Button::MarkRead)),
            Some(false) => presses.push(Press::Button(Button::MarkUnread)),
            None => {}
        }
        // Last, since archiving can move the reader on.
        if reply.archive {
            presses.push(Press::Button(Button::Archive));
        }
        let message_id = target.message_id.clone().unwrap_or_default();
        for press in presses {
            // Read again for each press: the one before may have moved the
            // reader to another conversation.
            let scope = match view.find(|open| message_of(open, &message_id)) {
                Some(message) => Scope::Message {
                    alone: message.alone,
                },
                None => Scope::Carried { open: false },
            };
            let reach = Reach {
                targets: vec![target.clone()],
                marks: Default::default(),
                muted: false,
                mailbox: self.mailbox_of(view),
            };
            self.press_on(view, reach, scope, press);
        }
    }

    /// The id of the label `name` names on an account that keeps labels.
    fn label_named(&self, account_id: AccountId, name: &str) -> Option<String> {
        if !self.offers(account_id).labels {
            return None;
        }
        self.labels_of(account_id)
            .into_iter()
            .find(|label| label.kind == LabelKind::User && label.name.eq_ignore_ascii_case(name))
            .map(|label| label.id)
    }
}
