//! The menu one message of an open conversation carries.
//!
//! A thread on screen is several messages, and a reader who wants only the
//! third one out of the inbox has no button for it: the header acts on the
//! whole conversation. A right click inside a message opens this menu, and
//! every item in it changes that message alone, the way a per-message label
//! change does in Gmail.
//!
//! [`groups`] decides which items a message gets, with no widget in sight:
//! the mailbox says whether Delete moves mail or erases it, and the
//! message's own marks word the read and flag items. What the items then
//! do is [`MESSAGE_ACTIONS`](super::shortcuts::MESSAGE_ACTIONS), each
//! carrying the message id as its target, so one archive goes on the undo
//! stack like any other.

use std::rc::Rc;

use adw::prelude::*;
use gtk::gio;
use mailrs_domain::translate::{fill, gettext};
use mailrs_domain::{FlagColor, Target};

use super::MainWindow;
use crate::ui::conversation::{Action, ConversationView};
pub(super) use mailrs_client::open_thread::menus::{
    Item, Message, groups, heading, message_of, runs_actions, target_of,
};
use mailrs_client::press::reach::Reach;
use mailrs_client::press::triage::Marks;
use mailrs_client::press::{Button, Press, Scope};

/// The `win.` action an item activates, which takes the message id as its
/// target so the item names the message it changes. `None` for Flag Color,
/// which opens a submenu whose own items each carry a colour beside that
/// id.
pub(super) fn action(item: Item) -> Option<&'static str> {
    Some(match item {
        Item::Reply => "win.message-reply",
        Item::ReplyAll => "win.message-reply-all",
        Item::Forward => "win.message-forward",
        Item::Archive => "win.message-archive",
        Item::Trash | Item::DeleteForever => "win.message-trash",
        Item::MarkRead | Item::MarkUnread => "win.message-toggle-read",
        Item::Flag | Item::Unflag => "win.message-flag",
        Item::FlagColor => return None,
        Item::Label | Item::MoveToFolder => "win.message-label",
        Item::Tags => "win.message-tag",
        Item::Export => "win.message-export",
        Item::CopyAddress => "win.message-copy-address",
        Item::CreateRule => "win.message-create-rule",
    })
}

/// The menu model for `message`, every item carrying its id.
fn menu_model(message: &Message, groups: &[Vec<Item>]) -> gio::Menu {
    let message_id = &message.id;
    let menu = gio::Menu::new();
    for (index, group) in groups.iter().enumerate() {
        let section = gio::Menu::new();
        for item in group {
            let Some(action) = action(*item) else {
                section.append_submenu(Some(&item.label()), &flag_colors(message_id));
                continue;
            };
            let entry = gio::MenuItem::new(Some(&item.label()), None);
            entry.set_action_and_target_value(Some(action), Some(&message_id.to_variant()));
            section.append_item(&entry);
        }
        menu.append_section((index == 0).then(|| heading(message)).as_deref(), &section);
    }
    menu
}

/// The colours the flag button offers, worded for one message.
fn flag_colors(message_id: &str) -> gio::Menu {
    let menu = gio::Menu::new();
    let colors = gio::Menu::new();
    for color in FlagColor::ALL {
        let entry = gio::MenuItem::new(Some(&color.name()), None);
        entry.set_action_and_target_value(
            Some("win.message-flag-color"),
            Some(&(color.as_str(), message_id).to_variant()),
        );
        colors.append_item(&entry);
    }
    menu.append_section(None, &colors);
    let clear = gio::Menu::new();
    let entry = gio::MenuItem::new(Some(&gettext("Clear Flag")), None);
    entry.set_action_and_target_value(
        Some("win.message-flag-color"),
        Some(&("none", message_id).to_variant()),
    );
    clear.append_item(&entry);
    menu.append_section(None, &clear);
    menu
}

impl MainWindow {
    /// Opens the menu for one message of `view`, at the point the reader
    /// asked from.
    pub(super) fn open_message_menu(
        self: &Rc<Self>,
        view: &Rc<ConversationView>,
        message_id: &str,
        x: f64,
        y: f64,
        inner_width: f64,
    ) {
        let Some(message) = view.find(|open| message_of(open, message_id)) else {
            return;
        };
        let Some(target) = self.message_target(view, message_id) else {
            return;
        };
        let offers = self.offers(target.account_id);
        let model = menu_model(&message, &groups(&message, &self.mailbox_of(view), offers));
        let actions = self.settings_with(|s| s.message_actions.clone());
        if runs_actions(&message) && !actions.is_empty() {
            model.append_section(
                None,
                &crate::ui::message_actions::for_message(&actions, &message.id),
            );
        }
        view.popup_message_menu(&model, x, y, inner_width);
    }

    /// Runs an archive, trash or mark on one message. It reads the same
    /// table the header buttons read, with that message's own marks in
    /// place of the conversation's.
    pub(super) fn organize_message(
        self: &Rc<Self>,
        view: &Rc<ConversationView>,
        action: &Action,
        message_id: &str,
    ) {
        if let Some(button) = Button::of(action) {
            self.press_message(view, message_id, Press::Button(button));
        }
    }

    /// Flags one message in `color`, or takes its flag off with `None`.
    pub(super) fn flag_message(
        self: &Rc<Self>,
        view: &Rc<ConversationView>,
        message_id: &str,
        color: Option<FlagColor>,
    ) {
        self.press_message(view, message_id, Press::Flag(color));
    }

    /// Carries out `press` on one message of `view`. A thread of one
    /// message leaves the mailbox with that message; a longer one stays,
    /// and so does the reader.
    fn press_message(self: &Rc<Self>, view: &Rc<ConversationView>, message_id: &str, press: Press) {
        let Some(message) = view.find(|open| message_of(open, message_id)) else {
            return;
        };
        let Some(target) = self.message_target(view, message_id) else {
            return;
        };
        let reach = Reach {
            targets: vec![target],
            marks: Marks {
                unread: message.unread,
                flagged: message.flagged,
            },
            muted: false,
            mailbox: self.mailbox_of(view),
        };
        let scope = Scope::Message {
            alone: message.alone,
        };
        self.press_on(view, reach, scope, press);
    }

    /// Opens the label list over one message, which adds and removes that
    /// message's labels rather than the conversation's.
    pub(super) fn label_message(self: &Rc<Self>, view: &Rc<ConversationView>, message_id: &str) {
        let Some(target) = self.message_target(view, message_id) else {
            return;
        };
        let applied = view
            .find(|open| {
                open.messages
                    .iter()
                    .find(|m| m.id == message_id)
                    .map(|m| m.held.mailboxes.iter().cloned().collect())
            })
            .unwrap_or_default();
        // No conversation to move on from: the thread keeps its other
        // messages, so the reader stays where they are.
        let popover = self.label_popover_for(vec![target], applied, None, self.mailbox_of(view));
        view.popup_where_menu_was(&popover);
    }

    /// Opens the tag list over one message, which adds and removes that
    /// message's tags rather than the conversation's.
    pub(super) fn tag_message(self: &Rc<Self>, view: &Rc<ConversationView>, message_id: &str) {
        let Some(target) = self.message_target(view, message_id) else {
            return;
        };
        let applied = view
            .find(|open| {
                open.messages
                    .iter()
                    .find(|m| m.id == message_id)
                    .map(|m| m.held.mailboxes.iter().cloned().collect())
            })
            .unwrap_or_default();
        let popover = self.tag_popover_for(vec![target], applied, None);
        view.popup_where_menu_was(&popover);
    }

    /// Puts one sender's address on the clipboard.
    pub(super) fn copy_sender_address(
        self: &Rc<Self>,
        view: &Rc<ConversationView>,
        message_id: &str,
    ) {
        let Some(address) = view.find(|open| message_of(open, message_id)?.sender) else {
            return;
        };
        view.page.clipboard().set_text(&address);
        self.toast(&fill(
            &gettext("Copied {address}"),
            &[("address", &address)],
        ));
    }

    /// What an action on one message of `view` applies to.
    pub(super) fn message_target(
        &self,
        view: &ConversationView,
        message_id: &str,
    ) -> Option<Target> {
        view.find(|open| target_of(open, message_id))
    }
}
