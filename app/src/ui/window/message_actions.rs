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
use mailrs_client::compose::ReplyKind;
use mailrs_client::format::future_date;
use mailrs_client::message_actions::{self, Destination, Event, Facts, Leave, Outcome, Reply};
use mailrs_client::offered::Filing;
use mailrs_client::open_thread::{Answering, BodyState};
use mailrs_client::press::reach::Reach;
use mailrs_domain::translate::{fill, gettext, with_reason};
use mailrs_domain::{AccountId, Label, LabelKind, MessageMeta, Role, Target};
use mailrs_sync::TriageAction;

use super::MainWindow;
use super::message_menu::message_of;
use super::press::{Button, Press, Scope};
use super::{move_choice, shown_name};
use crate::ui::Mailbox;
use crate::ui::conversation::ConversationView;

/// The message a program was handed, and where it was picked from.
struct Handed {
    /// What the person picked: a conversation, or from a message's own
    /// menu one message. The follow-ups change this, as a button would.
    target: Target,
    /// The mailbox the list showed, which a move takes the message out of.
    from: Mailbox,
    /// The message as it was when the program got it.
    meta: MessageMeta,
    /// No other message was handed over with it.
    alone: bool,
}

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
                .find(|action| action.name == name && action.enabled)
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
        let from = self.mailbox_of(view);
        let mailbox = from.title();
        let alone = targets.len() == 1;
        let accounts = self.mail_accounts();
        let folder = message_actions::folder();
        // Closing the window stops the program and the rest of the targets.
        let leave = Leave::now();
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
                            leave,
                        )
                        .await;
                        Ok::<_, anyhow::Error>((meta, outcome))
                    })
                    .await;
                running_toast.dismiss();
                match ran {
                    Ok((_, Outcome::Stopped)) => return,
                    Ok((meta, outcome)) => {
                        let handed = Handed {
                            target,
                            meta,
                            from: from.clone(),
                            alone,
                        };
                        this.answered(&view, &action.name, handed, outcome);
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
        handed: Handed,
        outcome: Outcome,
    ) {
        match outcome {
            Outcome::Done(reply) => {
                if let Some(words) = &reply.toast {
                    self.toast(words);
                }
                let said = reply.toast.is_some();
                // A change says so in its own toast, with Undo. Only a run
                // that changed nothing and said nothing needs these words.
                if !self.follow_up(view, name, handed, reply) && !said {
                    self.toast(&fill(&gettext("{action} is done"), &[("action", name)]));
                }
            }
            outcome => {
                if let Some(words) = crate::ui::message_actions::trouble(name, &outcome) {
                    self.toast(&words);
                }
            }
        }
    }

    /// Carries out what a reply asks for on the message it answered, each
    /// as the press the matching button makes, and says whether any of
    /// them changed something. A label or folder the account does not have
    /// is left out, and a toast names it.
    fn follow_up(
        self: &Rc<Self>,
        view: &Rc<ConversationView>,
        action: &str,
        handed: Handed,
        reply: Reply,
    ) -> bool {
        let Handed {
            target,
            from,
            meta,
            alone,
        } = handed;
        let in_junk = meta.in_role(Role::Junk);
        // First, while the message is still where the reader left it.
        let drafted = reply.draft_reply.is_some() && alone;
        if let Some(words) = &reply.draft_reply {
            match alone {
                true => self.draft_reply(view, &meta, words.clone()),
                // A selection would open a composer for each of its rows.
                false => tracing::warn!("a message action drafts a reply to one message at a time"),
            }
        }
        let mut presses = Vec::new();
        // The names the account has no label or folder for.
        let mut missing = Vec::new();
        let label_of = |name: &str| {
            self.label_named(target.account_id, name)
                .filter(|_| self.offers(target.account_id).labels)
        };
        if let Some(name) = &reply.label {
            match label_of(name) {
                Some(label) => presses.push(Press::Label(TriageAction::AddLabel(label.id))),
                None => missing.push(name.as_str()),
            }
        }
        if let Some(name) = &reply.remove_label {
            match label_of(name) {
                Some(label) => presses.push(Press::Label(TriageAction::RemoveLabel(label.id))),
                None => missing.push(name.as_str()),
            }
        }
        if let Some(color) = reply.flag {
            presses.push(Press::Flag(color));
        }
        match reply.mark_read {
            Some(true) => presses.push(Press::Button(Button::MarkRead)),
            Some(false) => presses.push(Press::Button(Button::MarkUnread)),
            None => {}
        }
        // Last, since a message that leaves the list can move the reader on.
        match reply.destination() {
            // The Junk button switches between the two, so what the
            // message is now decides whether there is anything to do. Not
            // junk would bring archived mail back to the inbox.
            Some(Destination::Junk) if !in_junk => {
                presses.push(Press::Label(TriageAction::Junk));
            }
            Some(Destination::NotJunk) if in_junk => {
                presses.push(Press::Label(TriageAction::NotJunk));
            }
            Some(Destination::Junk | Destination::NotJunk) | None => {}
            Some(Destination::Named(name)) => match self.label_named(target.account_id, name) {
                Some(label) => presses.push(move_choice(
                    Filing::of([self.offers(target.account_id)]),
                    target.account_id,
                    &label.id,
                    &shown_name(&label.name),
                    false,
                )),
                None => missing.push(name),
            },
            Some(Destination::Later(at)) => presses.push(Press::Remind {
                at,
                when: future_date(at, chrono::Local::now()),
            }),
            Some(Destination::Archive) => presses.push(Press::Button(Button::Archive)),
        }
        for name in missing {
            tracing::warn!(%name, "a message action asked for a label or folder the account has not got");
            self.toast(&fill(
                &gettext("{action} found no label or folder named “{name}”"),
                &[("action", action), ("name", name)],
            ));
        }
        let mut changed = drafted;
        for press in presses {
            // Read again for each press: the one before may have moved the
            // reader to another conversation.
            let open = view
                .read(|open| {
                    open.account_id == target.account_id && open.thread_id == target.thread_id
                })
                .unwrap_or(false);
            // A reminder is kept for the conversation, so all of it goes.
            let whole = matches!(press, Press::Remind { .. });
            let picked = target.message_id.as_deref().filter(|_| !whole);
            let scope = match picked.and_then(|id| view.find(|open| message_of(open, id))) {
                Some(message) => Scope::Message {
                    alone: message.alone,
                },
                None => Scope::Carried { open },
            };
            let reach = Reach {
                targets: vec![Target {
                    message_id: picked.map(str::to_string),
                    ..target.clone()
                }],
                marks: Default::default(),
                muted: false,
                mailbox: from.clone(),
            };
            // A press can be refused, such as a move the account cannot
            // make, and then it changed nothing.
            changed |= self.press_on(view, reach, scope, press);
        }
        changed
    }

    /// Opens a reply to `target` with `words` in it, for the person to
    /// read, change and send.
    fn draft_reply(
        self: &Rc<Self>,
        view: &Rc<ConversationView>,
        meta: &MessageMeta,
        words: String,
    ) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let message_id = meta.id.clone();
        // The open conversation has the message decrypted, so its words
        // can be quoted.
        let shown = view.find(|open| {
            message_of(open, &message_id)?;
            (open.body_state(Some(&message_id)) == Some(BodyState::Loaded))
                .then(|| open.answering(Some(&message_id), false))
                .flatten()
        });
        if let Some(answering) = shown {
            return self.answer(&app, view, ReplyKind::Reply, answering, Some(&words));
        }
        let Some(sync) = self.core.account(meta.account_id) else {
            return;
        };
        let (db, account_id, thread_id) = (
            self.core.db.clone(),
            meta.account_id,
            meta.thread_id.clone(),
        );
        let (this, view) = (Rc::clone(self), Rc::clone(view));
        glib::spawn_future_local(async move {
            let found = this
                .core
                .call(async move {
                    let thread = db
                        .read(move |c| {
                            mailrs_store::messages::thread_messages(c, account_id, &thread_id)
                        })
                        .await?;
                    let meta = thread
                        .iter()
                        .find(|meta| meta.id == message_id)
                        .cloned()
                        .ok_or_else(|| anyhow::anyhow!(gettext("the message is gone")))?;
                    let body = sync.body_with_delivery(&meta.id).await?;
                    Ok::<_, anyhow::Error>(Answering::off_screen(meta, thread, &body))
                })
                .await;
            match found {
                Ok(answering) => {
                    this.answer(&app, &view, ReplyKind::Reply, answering, Some(&words));
                }
                Err(err) => this.toast(&with_reason(
                    &gettext("Could not open the reply: {reason}"),
                    &err,
                    &[],
                )),
            }
        });
    }

    /// The label or folder of the person's own that `name` names.
    fn label_named(&self, account_id: AccountId, name: &str) -> Option<Label> {
        self.labels_of(account_id)
            .into_iter()
            .find(|label| label.kind == LabelKind::User && label.name.eq_ignore_ascii_case(name))
    }
}
