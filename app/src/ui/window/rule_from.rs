//! Start a rule with one stored message, without fetching its body.

use super::MainWindow;
use crate::ui::conversation::ConversationView;
use adw::prelude::*;
use gtk::glib;
use mailrs_domain::translate::gettext;
use mailrs_domain::{MessageMeta, Role, Target};
use std::rc::Rc;

impl MainWindow {
    pub(super) fn rule_from_message(self: &Rc<Self>, view: &ConversationView, id: &str) {
        let message = view.find(|open| {
            if open.is_loose() || open.queued.is_some() {
                return None;
            }
            open.messages.iter().find(|m| m.id == id).cloned()
        });
        if let Some(message) = message {
            let parent = view
                .window()
                .unwrap_or_else(|| self.window.clone().upcast());
            self.open_rule_from(message, &parent);
        }
    }

    pub(super) fn rule_from_selection(self: &Rc<Self>, view: &ConversationView) {
        let rows = if view.detached() {
            Vec::new()
        } else {
            self.list.selected_rows()
        };
        if rows.len() > 1 {
            return self.toast(&gettext("Select one message to create a rule"));
        }
        let Some(row) = rows.first() else {
            if let Some(id) = view.find(|open| {
                let mine = self.own_addresses(open.messages.first()?.account_id);
                mailrs_client::rules::source_message(&open.messages, None, &mine)
                    .map(|m| m.id.clone())
            }) {
                self.rule_from_message(view, &id);
            }
            return;
        };
        let target = Target {
            account_id: row.account_id,
            thread_id: row.id.clone(),
            message_id: row.message_id.clone(),
        };
        let wanted = target.clone();
        let mine = self.own_addresses(target.account_id);
        let db = self.core.db.clone();
        let weak = Rc::downgrade(self);
        let core = Rc::clone(&self.core);
        glib::spawn_future_local(async move {
            let loaded = core
                .call(async move {
                    db.read(move |c| {
                        let messages = mailrs_store::messages::thread_messages(
                            c,
                            target.account_id,
                            &target.thread_id,
                        )?;
                        Ok(mailrs_client::rules::source_message(
                            &messages,
                            target.message_id.as_deref(),
                            &mine,
                        )
                        .cloned())
                    })
                    .await
                })
                .await;
            let Some(win) = weak.upgrade().filter(|w| w.window.is_visible()) else {
                return;
            };
            let selected = win.list.selected_rows();
            if selected.len() != 1
                || selected[0].account_id != wanted.account_id
                || selected[0].id != wanted.thread_id
                || selected[0].message_id != wanted.message_id
            {
                return;
            }
            match loaded {
                Ok(Some(message)) => win.open_rule_from(message, &win.window.clone().upcast()),
                Ok(None) => win.toast(&gettext("This message is no longer available")),
                Err(err) => win.failed(&gettext("Could not load the message: {reason}"), &err),
            }
        });
    }

    fn own_addresses(&self, account_id: mailrs_domain::AccountId) -> Vec<String> {
        self.app
            .upgrade()
            .map(|app| app.own_addresses(account_id))
            .unwrap_or_default()
    }

    fn open_rule_from(self: &Rc<Self>, message: MessageMeta, parent: &gtk::Window) {
        if message.in_role(Role::Drafts) {
            return self.toast(&gettext(
                "Choose a received or sent message to create a rule",
            ));
        }
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let Some(account) = app
            .accounts()
            .into_iter()
            .find(|a| a.id == message.account_id)
        else {
            return;
        };
        let labels = self.labels_of(account.id);
        let filing = mailrs_client::offered::Filing::of([self.offers(account.id)]);
        let (weak, email) = (Rc::downgrade(self), account.email.clone());
        let rules = crate::ui::rules::present(
            &self.core,
            &account,
            self.route_of(account.id),
            labels,
            filing,
            parent,
            move || {
                if let Some(win) = weak.upgrade() {
                    win.grant(email.clone());
                }
            },
        );
        rules.create_from(message);
    }
}
