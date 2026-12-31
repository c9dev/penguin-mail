//! The menu a link inside a message body opens.
//!
//! A web link names its destination site, as the link preview does, and
//! offers to copy the address, plus a copy without tracking parameters when
//! it has any. A mail link offers to copy its address. [`entries`] decides
//! what the menu holds with no widget in sight; the actions are in
//! [`MESSAGE_ACTIONS`](super::shortcuts::MESSAGE_ACTIONS).

use std::rc::Rc;

use gtk::gio;
use gtk::prelude::*;
use mailrs_client::open_thread::links::{Kind, count_cleaned, entries, opened};

use super::MainWindow;
use crate::ui::conversation::ConversationView;

/// The `win.` action an item runs.
fn action(kind: Kind) -> &'static str {
    match kind {
        Kind::CopyLink => "win.link-copy",
        Kind::CopyLinkWithoutTrackers => "win.link-copy-clean",
        Kind::CopyAddress => "win.link-copy-address",
    }
}

impl MainWindow {
    /// Opens the menu for `href` at the point the reader asked from, falling
    /// back to the message menu when `href` is not a usable web or mail link.
    pub(super) fn open_link_menu(
        self: &Rc<Self>,
        view: &Rc<ConversationView>,
        message_id: &str,
        href: &str,
        x: f64,
        y: f64,
    ) {
        let Some((heading, items)) = entries(href) else {
            self.open_message_menu(view, message_id, x, y);
            return;
        };
        let section = gio::Menu::new();
        for item in items {
            let entry = gio::MenuItem::new(Some(&item.label), None);
            entry.set_action_and_target_value(
                Some(action(item.kind)),
                Some(&item.text.to_variant()),
            );
            section.append_item(&entry);
        }
        let menu = gio::Menu::new();
        menu.append_section(Some(&heading), &section);
        view.popup_message_menu(&menu, x, y);
    }

    pub(super) fn count_cleaned_link(self: &Rc<Self>) {
        count_cleaned(&self.core);
    }

    /// Copies `text` and says so.
    pub(super) fn copy_link_text(&self, view: &ConversationView, text: &str, said: &str) {
        view.page.clipboard().set_text(text);
        self.toast(said);
    }

    /// Opens a web link the reader clicked, without its tracking
    /// parameters when the preference asks for that.
    pub(super) fn open_link(self: &Rc<Self>, view: &ConversationView, href: &str) {
        let asked = href;
        let href = opened(href, self.settings_with(|s| s.remove_trackers));
        if href != asked {
            self.count_cleaned_link();
        }
        let window = view.page.root().and_downcast::<gtk::Window>();
        gtk::UriLauncher::new(&href).launch(window.as_ref(), gio::Cancellable::NONE, |_| {});
    }
}
