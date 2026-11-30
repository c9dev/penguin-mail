//! A conversation in a window of its own, opened by double-clicking a row,
//! and the message source viewer.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use adw::prelude::*;
use gtk::{gio, glib};
use mailrs_domain::{AccountId, ThreadSummary};
use mailrs_sync::{Mailbox, Offers};

use super::MainWindow;
use super::triage::deletes;
use crate::ui::conversation::ConversationView;
use mailrs_domain::translate::gettext;

/// A conversation in a window of its own, and what gating its actions
/// again needs: the mailbox it was opened from, its account, and the
/// action group its menus and keys use.
pub(super) struct Detached {
    pub view: Weak<ConversationView>,
    pub mailbox: Mailbox,
    pub account_id: AccountId,
    pub actions: gio::SimpleActionGroup,
    /// Where a toast raised from this window appears.
    pub toasts: adw::ToastOverlay,
}

impl MainWindow {
    /// Opens the conversation on screen in its own window.
    pub(super) fn open_current_in_window(self: &Rc<Self>) {
        let summary = self.conversation.read(|o| ThreadSummary {
            account_id: o.account_id,
            id: o.thread_id.clone(),
            message_id: o.only_message.clone(),
            subject: o.subject.clone(),
            ..ThreadSummary::default()
        });
        match summary {
            Some(summary) => self.open_in_window(summary),
            None => self.toast(&gettext("Open a conversation first")),
        }
    }

    pub(super) fn open_in_window(self: &Rc<Self>, summary: ThreadSummary) {
        let holder: Rc<RefCell<Weak<ConversationView>>> = Rc::new(RefCell::new(Weak::new()));
        let (win, slot) = (Rc::downgrade(self), Rc::clone(&holder));
        let view = ConversationView::new(move |action| {
            let (Some(win), Some(view)) = (win.upgrade(), slot.borrow().upgrade()) else {
                return;
            };
            win.act(&view, action);
        });
        *holder.borrow_mut() = Rc::downgrade(&view);
        view.set_detached();
        // The window keeps the mailbox it was opened from, so its buttons
        // and what they do stay put when the main window moves on.
        let mailbox = self.shown();
        self.word_buttons(&view, &mailbox, [summary.account_id]);
        self.word_filing(&view, [summary.account_id]);
        if let Some(filter) = self.app.upgrade().and_then(|app| app.filter()) {
            view.set_filter(filter);
        }
        view.set_zoom(self.settings_with(|s| s.text_size.zoom()));
        view.set_hidden_lists(self.settings_with(|s| s.hidden_list_notices.clone()));
        view.set_toolbar(self.settings_with(|s| s.toolbar.clone()).as_deref());
        let toasts = adw::ToastOverlay::new();
        toasts.set_child(Some(&view.page));
        let window = adw::Window::builder()
            .title(if summary.subject.is_empty() {
                gettext("Conversation")
            } else {
                summary.subject.clone()
            })
            .default_width(820)
            .default_height(760)
            .content(&toasts)
            .build();
        super::track_dark_class(&window);
        let actions = self.install_window_actions(&window, &view, &mailbox, summary.account_id);
        self.detached.borrow_mut().push(Detached {
            view: Rc::downgrade(&view),
            mailbox,
            account_id: summary.account_id,
            actions,
            toasts,
        });
        // Counted among the open windows, so the process stays in the
        // foreground for this one after the main window closes.
        if let Some(app) = self.app.upgrade() {
            app.window_opened();
        }
        // The view lives as long as its window.
        let (keep, app, host) = (Rc::clone(&view), self.app.clone(), Rc::downgrade(self));
        window.connect_destroy(move |_| {
            keep.stop_rendering();
            if let Some(app) = app.upgrade() {
                app.separate_window_closed(host.upgrade(), &keep);
            }
        });
        window.present();
        self.load_into(view, summary);
    }

    /// The overlay a toast goes on: the separate window the person is
    /// working in when one is active, otherwise the main window, and once
    /// the main window has closed, the first separate window still up.
    /// A toast raised from a separate window used to land on the main
    /// window, behind the one the person was looking at, and on nothing
    /// at all once the main window had closed and was parked. An answer
    /// that arrives after the person has moved to another window follows
    /// them there.
    pub(super) fn toast_overlay(&self) -> adw::ToastOverlay {
        let detached = self.detached.borrow();
        let up: Vec<_> = detached
            .iter()
            .filter_map(|held| Some((held.view.upgrade()?, &held.toasts)))
            .collect();
        let active = up
            .iter()
            .find(|(view, _)| view.window().is_some_and(|window| window.is_active()));
        match active {
            Some((_, toasts)) => (*toasts).clone(),
            None if self.window.is_visible() => self.toasts.clone(),
            None => up
                .first()
                .map_or_else(|| self.toasts.clone(), |(_, toasts)| (*toasts).clone()),
        }
    }

    /// How many conversation windows of this main window are up.
    pub(crate) fn separate_windows(&self) -> usize {
        self.detached
            .borrow()
            .iter()
            .filter(|held| held.view.upgrade().is_some())
            .count()
    }

    /// Forgets the separate window `closing` is in, and says how many are
    /// still up. Its view can outlive the window, held by a dialog or a
    /// run still finishing, so the entry goes by hand rather than when
    /// the view does: a count that waited for the view would keep the
    /// main window parked for a window that is gone.
    pub(crate) fn forget_separate(&self, closing: &ConversationView) -> usize {
        self.detached.borrow_mut().retain(|held| {
            held.view
                .upgrade()
                .is_some_and(|view| !std::ptr::eq(&*view, closing))
        });
        self.detached.borrow().len()
    }

    /// Every conversation on screen: the main window's, and one for each
    /// window of its own. Windows that have closed drop out here.
    pub(super) fn views(&self) -> Vec<Rc<ConversationView>> {
        let mut views = vec![Rc::clone(&self.conversation)];
        self.detached
            .borrow_mut()
            .retain(|held| match held.view.upgrade() {
                Some(view) => {
                    views.push(view);
                    true
                }
                None => false,
            });
        views
    }

    /// The mailbox `view`'s conversation was opened from: the main
    /// window's for its own view, and the one each separate window was
    /// opened from for the rest.
    pub(super) fn mailbox_of(&self, view: &ConversationView) -> Mailbox {
        self.detached
            .borrow()
            .iter()
            .find(|held| {
                held.view
                    .upgrade()
                    .is_some_and(|held| std::ptr::eq(&*held, view))
            })
            .map_or_else(|| self.shown(), |held| held.mailbox.clone())
    }

    /// The `win.*` actions a separate window's menus and keys use, and
    /// its keys. The window shows one conversation from `account_id`, so
    /// what that account lacks is turned off here, and again by
    /// `follow_gates` once the account has started.
    fn install_window_actions(
        self: &Rc<Self>,
        window: &adw::Window,
        view: &Rc<ConversationView>,
        mailbox: &Mailbox,
        account_id: AccountId,
    ) -> gio::SimpleActionGroup {
        let group = gio::SimpleActionGroup::new();
        self.install_view_actions(&group, view);
        self.install_outbox_actions(&group, view);
        self.gate_window(&group, view, mailbox, account_id);
        window.insert_action_group("win", Some(&group));
        window.add_controller(super::shortcuts::conversation_chords());
        group
    }

    /// Turns a separate window's actions on or off by what `account_id`
    /// offers now.
    pub(super) fn gate_window(
        &self,
        group: &gio::SimpleActionGroup,
        view: &ConversationView,
        mailbox: &Mailbox,
        account_id: AccountId,
    ) {
        for (name, enabled) in gates(mailbox, self.offers(account_id)) {
            if let Some(action) = group
                .lookup_action(name)
                .and_downcast::<gio::SimpleAction>()
            {
                action.set_enabled(enabled);
            }
            if name == "categorize-sender" {
                view.offer_categorize_sender(enabled);
            }
        }
    }

    /// Shows the newest message in `view` as it arrived, headers and all.
    pub(super) fn view_source(self: &Rc<Self>, view: &ConversationView) {
        self.view_source_of(view, None);
    }

    /// Shows `message_id` in `view` as it arrived, or the newest message
    /// when it is `None`.
    pub(super) fn view_source_of(
        self: &Rc<Self>,
        view: &ConversationView,
        message_id: Option<String>,
    ) {
        let found = view.find(|o| {
            let message = match message_id.as_ref().or(o.only_message.as_ref()) {
                Some(id) => o.messages.iter().find(|m| &m.id == id),
                None => o.messages.last(),
            }?;
            Some((o.account_id, message.id.clone(), message.subject.clone()))
        });
        let Some((account_id, message_id, subject)) = found else {
            return;
        };
        // A loose message's bytes are here already, and the window they
        // are in is the one the source belongs over.
        if let Some(raw) = view.find(|open| open.raw_of(&message_id)) {
            let parent = view
                .window()
                .and_downcast::<adw::Window>()
                .unwrap_or_else(|| self.window.clone());
            return show_source(&parent, &subject, raw);
        }
        let Some(sync) = self.core.account(account_id) else {
            return self.toast(&gettext("That account is not connected"));
        };
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            match this
                .core
                .call_for(
                    account_id,
                    async move { sync.raw_message(&message_id).await },
                )
                .await
            {
                Ok(raw) => show_source(&this.window, &subject, raw),
                Err(err) => this.failed(&gettext("Could not load the source: {reason}"), &err),
            }
        });
    }
}

/// The actions of a separate window that depend on what its account
/// `offers`, and whether each is on for a conversation opened from
/// `mailbox`.
fn gates(mailbox: &Mailbox, offers: Offers) -> [(&'static str, bool); 3] {
    let [block, categorize] = mailrs_client::offered::sender_actions(offers);
    [
        block,
        categorize,
        ("trash", deletes(mailbox, offers.delete_forever)),
    ]
}

fn show_source(parent: &adw::Window, subject: &str, raw: std::sync::Arc<Vec<u8>>) {
    let text = String::from_utf8_lossy(&raw).replace("\r\n", "\n");
    let view = gtk::TextView::builder()
        .editable(false)
        .monospace(true)
        .wrap_mode(gtk::WrapMode::Char)
        .top_margin(12)
        .bottom_margin(12)
        .left_margin(14)
        .right_margin(14)
        .build();
    view.buffer().set_text(&text);
    crate::ui::name(&view, &gettext("Message Source"));
    let save = gtk::Button::builder()
        .label(gettext("Save As…"))
        .tooltip_text(gettext("Save as an .eml file"))
        .build();
    let header = adw::HeaderBar::builder()
        .title_widget(&adw::WindowTitle::new(&gettext("Message Source"), subject))
        .build();
    header.pack_start(&save);
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    toolbar.set_content(Some(
        &gtk::ScrolledWindow::builder()
            .child(&view)
            .vexpand(true)
            .build(),
    ));
    let window = adw::Window::builder()
        .title(gettext("Message Source"))
        .default_width(760)
        .default_height(640)
        .transient_for(parent)
        .content(&toolbar)
        .build();
    super::track_dark_class(&window);
    let name: String = subject
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == ' ' {
                c
            } else {
                '_'
            }
        })
        .collect::<String>()
        .trim()
        .to_string();
    let file_name = format!("{}.eml", if name.is_empty() { "message" } else { &name });
    let owner = window.clone();
    save.connect_clicked(move |_| {
        let dialog = gtk::FileDialog::builder()
            .title(gettext("Save Message"))
            .initial_name(&file_name)
            .build();
        let (owner, raw) = (owner.clone(), raw.clone());
        glib::spawn_future_local(async move {
            if let Ok(file) = dialog.save_future(Some(&owner)).await
                && let Some(path) = file.path()
                && let Err(err) = std::fs::write(&path, raw.as_slice())
            {
                tracing::warn!(error = %err, "could not save the message source");
            }
        });
    });
    let keys = gtk::ShortcutController::new();
    keys.add_shortcut(gtk::Shortcut::new(
        gtk::ShortcutTrigger::parse_string("Escape"),
        Some(gtk::NamedAction::new("window.close")),
    ));
    window.add_controller(keys);
    window.present();
}

#[cfg(test)]
mod tests {
    use mailrs_domain::Folder;
    use mailrs_sync::Offers;
    use mailrs_sync::mailbox::Standard;

    use super::{Mailbox, gates};

    fn trash() -> Mailbox {
        Mailbox::Folder {
            account_id: Some(1),
            folder: Folder::Trash,
        }
    }

    #[test]
    fn a_gmail_conversation_window_keeps_every_action() {
        let inbox = Mailbox::Standard {
            account_id: 1,
            which: Standard::Inbox,
        };
        for mailbox in [inbox, trash()] {
            assert_eq!(
                gates(&mailbox, Offers::EVERYTHING),
                [
                    ("block-sender", true),
                    ("categorize-sender", true),
                    ("trash", true)
                ]
            );
        }
    }

    #[test]
    fn a_conversation_window_turns_off_what_its_account_lacks() {
        let bare = Offers {
            categories: false,
            delete_forever: false,
            rules: false,
            ..Offers::EVERYTHING
        };
        assert_eq!(
            gates(&trash(), bare),
            [
                ("block-sender", false),
                ("categorize-sender", false),
                ("trash", false)
            ]
        );
        let inbox = Mailbox::Unified(Standard::Inbox);
        assert_eq!(
            gates(&inbox, bare),
            [
                ("block-sender", false),
                ("categorize-sender", false),
                ("trash", true)
            ]
        );
    }
}
