//! The message actions the person adds in Preferences, as the settings
//! file keeps them. `crate::message_actions` runs them; this is only what
//! is saved.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// A program of the person's own choosing that a message is handed to,
/// the way a web service hands an event to a webhook: the action names
/// the events it wants, and each one delivers a message to the program.
/// Only Preferences adds one: nothing in a message, and nothing the
/// assistant says, can name a program to run or an event for it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageAction {
    /// What the menu shows. Unique among the actions, since the menu item
    /// names the action it runs by it.
    pub name: String,
    /// The program, found on `PATH` when it has no slash in it.
    pub command: String,
    /// Each word handed to the program as it is, with no shell in between.
    /// `%f` in a word stands for the message's file.
    #[serde(default)]
    pub args: Vec<String>,
    /// Variables added to the app's own environment.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// The events that hand the program a message. An entry saved before
    /// events existed has none written and reads as the menus alone.
    #[serde(default = "menus_only")]
    pub events: Vec<Event>,
    /// The addresses of the accounts whose new mail it gets, or every
    /// account when empty. Only [`Event::NewMail`] reads this: in a menu
    /// the action runs on whatever the person picked.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub accounts: Vec<String>,
    /// Whether the action takes events at all. Off keeps it saved, out of
    /// the menus, and away from new mail.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub enabled: bool,
}

impl Default for MessageAction {
    fn default() -> Self {
        MessageAction {
            name: String::new(),
            command: String::new(),
            args: Vec::new(),
            env: BTreeMap::new(),
            events: menus_only(),
            accounts: Vec::new(),
            enabled: true,
        }
    }
}

fn menus_only() -> Vec<Event> {
    vec![Event::Menu]
}

fn on() -> bool {
    true
}

fn is_on(enabled: &bool) -> bool {
    *enabled
}

/// What hands a message to an action. The program learns which one as
/// `event` in the payload on its standard input and as
/// `PENGUIN_MAIL_EVENT`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Event {
    /// The person picks the action from a message's menu, the More menu or
    /// a list row's menu.
    Menu,
    /// A new message lands in the inbox of an account the action names,
    /// once the rules that run here have had it, and only while the app
    /// runs. Mail that came while it was closed counts when the account
    /// catches up.
    NewMail,
    /// The person presses Send Test Message in the action's dialog. No
    /// action subscribes to it, and its reply changes nothing.
    Test,
}

impl Event {
    /// The name the payload and `PENGUIN_MAIL_EVENT` give it.
    pub fn name(self) -> &'static str {
        match self {
            Event::Menu => "menu",
            Event::NewMail => "new_mail",
            Event::Test => "test",
        }
    }
}

impl MessageAction {
    /// Whether the menus list it.
    pub fn in_menus(&self) -> bool {
        self.enabled && self.events.contains(&Event::Menu)
    }

    /// Whether new mail in the account at `account`, an address, runs it.
    pub fn runs_on_new_mail(&self, account: &str) -> bool {
        self.enabled
            && self.events.contains(&Event::NewMail)
            && (self.accounts.is_empty()
                || self
                    .accounts
                    .iter()
                    .any(|named| named.eq_ignore_ascii_case(account)))
    }
}
