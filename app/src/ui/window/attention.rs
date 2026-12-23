//! Draws the window's notices (`ui::notices`) and runs what their buttons
//! ask for.

use std::rc::Rc;

use adw::prelude::*;
use mailrs_client::settings::Change;
use mailrs_domain::translate::gettext;

use super::MainWindow;
use crate::ui::notices::{Act, Event};

impl MainWindow {
    /// Draws the bell, its popover and the urgent cards from the notices,
    /// unless they are what was drawn last.
    pub(super) fn redraw_notices(self: &Rc<Self>) {
        self.show_keyring_banner();
        // The borrow ends before any widget is touched.
        let drawn = self.notices.borrow_mut().changed();
        let Some(items) = drawn else { return };
        let weak = Rc::downgrade(self);
        let on: Rc<dyn Fn(Event)> = Rc::new(move |event| {
            if let Some(win) = weak.upgrade() {
                win.notice_event(event);
            }
        });
        self.list.bell.show(&items, &on);
    }

    /// Shows the keyring notice across the window while no account is there.
    pub(super) fn show_keyring_banner(&self) {
        let wanted = self
            .notices
            .borrow()
            .holds(crate::ui::notices::Kind::Keyring);
        let first = self.stack.visible_child_name().as_deref() == Some("first-account");
        self.keyring_banner.set_revealed(wanted && first);
    }

    fn notice_event(self: &Rc<Self>, event: Event) {
        match event {
            Event::Press(act) => {
                self.list.bell.popdown();
                self.press_notice(act);
            }
            Event::Hide(kind) => {
                self.notices.borrow_mut().hide(kind);
                self.redraw_notices();
            }
            Event::CloseCard(kind) => {
                self.notices.borrow_mut().close_card(kind);
                self.redraw_notices();
            }
        }
    }

    pub(super) fn press_notice(self: &Rc<Self>, act: Act) {
        match act {
            Act::Action(name) => {
                if let Err(err) = self.window.activate_action(name, None) {
                    tracing::warn!(action = name, error = %err, "a notice's action did not run");
                }
            }
            Act::CopyCommand => {
                self.window
                    .clipboard()
                    .set_text(mailrs_client::keyring_plug::COMMAND);
                self.toast(&gettext("Command copied"));
            }
            Act::SignIn(id) => match self.accounts().into_iter().find(|a| a.id == id) {
                Some(account) => self.sign_in_again(account),
                None => self.authorize(None),
            },
            Act::Certificate(id) => self.review_certificate(id),
            Act::Grant(id) => self.grant_access(id),
            Act::ReviewStorage { email, full } => {
                if let Some(app) = self.app.upgrade() {
                    app.change_settings(Change::StorageDismissed {
                        account: email.clone(),
                        full: Some(full),
                    });
                }
                self.rebuild_storage_banners();
                self.show_preferences_focus(Some(crate::ui::preferences::Focus::Storage(&email)));
            }
            Act::Goa(action) => self.press_goa_banner(action),
        }
    }
}
