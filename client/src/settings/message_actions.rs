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
    /// Whether the menus list it. Off keeps it saved for later.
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
            enabled: true,
        }
    }
}

fn on() -> bool {
    true
}

fn is_on(enabled: &bool) -> bool {
    *enabled
}
