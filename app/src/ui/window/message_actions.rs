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
use mailrs_client::message_actions::follow_up::{About, follow_up, reach};
use mailrs_client::message_actions::hand::{Handing, hand_over};
use mailrs_client::message_actions::{Event, Leave, Outcome, Reply, form, words};
use mailrs_client::open_thread::{Answering, BodyState};
use mailrs_domain::translate::{gettext, with_reason};
use mailrs_domain::{MessageMeta, Role, Target};

use super::MainWindow;
use super::message_menu::message_of;
use super::press::Scope;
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
        let Some(action) = self.settings_with(|s| form::named(&s.message_actions, name)) else {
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
        // Closing the window stops the program and the rest of the targets.
        let leave = Leave::now();
        // The overlay shows one toast at a time, so this one stays only
        // until the first answer: left to time out, it would hold the
        // answer, and the Undo of what the reply asked for, back behind it.
        let running_toast = adw::Toast::builder()
            .title(super::toast_title(&words::running(&action.name)))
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
                let handing = Handing {
                    event: Event::Menu,
                    target: target.clone(),
                    account,
                    mailbox: mailbox.clone(),
                    leave,
                };
                let ran = hand_over(&this.core, action.clone(), handing).await;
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
                    Err(err) => this.toast(&words::could_not_run(&action.name, &err)),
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
                if !self.carry_out_reply(view, name, handed, reply) && !said {
                    self.toast(&words::done(name));
                }
            }
            outcome => {
                if let Some(words) = words::trouble(name, &outcome) {
                    self.toast(&words);
                }
            }
        }
    }

    /// Carries out what a reply asks for on the message it answered, each
    /// as the press the matching button makes, and says whether any of
    /// them changed something. A label or folder the account does not have
    /// is left out, and a toast names it.
    fn carry_out_reply(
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
        // First, while the message is still where the reader left it.
        let drafted = reply.draft_reply.is_some() && alone;
        if let Some(words) = &reply.draft_reply {
            match alone {
                true => self.draft_reply(view, &meta, words.clone()),
                // A selection would open a composer for each of its rows.
                false => tracing::warn!("a message action drafts a reply to one message at a time"),
            }
        }
        let labels = self.labels_of(target.account_id);
        let about = About {
            account_id: target.account_id,
            in_junk: meta.in_role(Role::Junk),
            labels: &labels,
            offers: self.offers(target.account_id),
        };
        let asked = follow_up(&reply, &about, |at| future_date(at, chrono::Local::now()));
        for name in asked.missing {
            tracing::warn!(%name, "a message action asked for a label or folder the account has not got");
            self.toast(&words::missing(action, &name));
        }
        let mut changed = drafted;
        for press in asked.presses {
            // Read again for each press: the one before may have moved the
            // reader to another conversation.
            let open = view
                .read(|open| {
                    open.account_id == target.account_id && open.thread_id == target.thread_id
                })
                .unwrap_or(false);
            let reach = reach(&press, &target, &from);
            let picked = reach.targets[0].message_id.as_deref();
            let scope = match picked.and_then(|id| view.find(|open| message_of(open, id))) {
                Some(message) => Scope::Message {
                    alone: message.alone,
                },
                None => Scope::Carried { open },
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
}
