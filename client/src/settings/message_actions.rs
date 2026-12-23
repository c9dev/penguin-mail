//! The message actions the person adds in Preferences, as the settings
//! file keeps them. `crate::message_actions` runs them; this is only what
//! is saved.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// A program of the person's own choosing that a message is handed to,
/// the way a web service hands an event to a webhook. Only Preferences
/// adds one: nothing in a message, and nothing the assistant says, can
/// name a program to run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageAction {
    /// What the menu shows. Unique among the actions, since the menu item
    /// names the action it runs by it.
    pub name: String,
    /// The program, found on `PATH` when it has no slash in it.
    pub command: String,
    /// Each word handed to the program as it is, with no shell in between.
    /// The command line was split into them once, when it was saved. `%f`
    /// in a word stands for the message's file.
    #[serde(default)]
    pub args: Vec<String>,
    /// Variables added to the app's own environment.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// Whether the action takes messages at all. Off keeps it saved for
    /// later, out of the menus and away from new mail.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub enabled: bool,
    /// Whether the menus list it.
    #[serde(default = "on", skip_serializing_if = "is_on")]
    pub in_menus: bool,
    /// Whether each new message in an inbox is handed to it. Off unless
    /// the person turns it on, since anyone can send them mail.
    #[serde(default, skip_serializing_if = "is_off")]
    pub on_new_mail: bool,
    /// The addresses of the accounts whose new mail it gets, or every
    /// account when empty. In a menu the action runs on whatever the
    /// person picked, so only new mail reads this.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub accounts: Vec<String>,
}

impl MessageAction {
    /// Whether the menus list it now.
    pub fn listed(&self) -> bool {
        self.enabled && self.in_menus
    }

    /// Whether new mail in the account at `account`, an address, runs it.
    pub fn takes_new_mail(&self, account: &str) -> bool {
        self.enabled
            && self.on_new_mail
            && (self.accounts.is_empty()
                || self
                    .accounts
                    .iter()
                    .any(|named| named.eq_ignore_ascii_case(account)))
    }
}

impl Default for MessageAction {
    fn default() -> Self {
        MessageAction {
            name: String::new(),
            command: String::new(),
            args: Vec::new(),
            env: BTreeMap::new(),
            enabled: true,
            in_menus: true,
            on_new_mail: false,
            accounts: Vec::new(),
        }
    }
}

fn on() -> bool {
    true
}

fn is_on(enabled: &bool) -> bool {
    *enabled
}

fn is_off(enabled: &bool) -> bool {
    !*enabled
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_action_saved_before_new_mail_existed_stays_in_the_menus_alone() {
        let saved: MessageAction = toml::from_str("name = \"File\"\ncommand = \"file\"").unwrap();
        assert!(saved.listed());
        assert!(!saved.takes_new_mail("me@example.com"));
        assert!(!toml::to_string(&saved).unwrap().contains("on_new_mail"));
    }

    #[test]
    fn new_mail_reaches_only_an_action_that_is_on_for_that_account() {
        let mut action = MessageAction {
            on_new_mail: true,
            ..Default::default()
        };
        assert!(action.takes_new_mail("me@example.com"), "every account");
        action.accounts = vec!["Work@example.com".to_string()];
        assert!(action.takes_new_mail("work@example.com"));
        assert!(!action.takes_new_mail("me@example.com"));
        action.enabled = false;
        assert!(!action.takes_new_mail("work@example.com"));
        assert!(!action.listed());
    }
}
