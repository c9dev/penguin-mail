//! Settings > AI > MCP Servers: the servers whose tools the assistant may
//! use, each with how it connects, how it stands, and a switch, and the
//! editor that adds or changes one.
//!
//! [`plan_save`] and [`plan_remove`] say what a save or a removal does to
//! the keyring and to the settings; the caller carries the plan out with
//! [`apply_keys`], makes the changes, then reconciles the registry, as the
//! GTK page's `change` does. A bearer token is write-only: a record says
//! whether one is saved and never holds it.

use mailrs_domain::translate::{fill, fill_plural, gettext};

use crate::assistant;
use crate::assistant::sources::mcp::{
    self, McpServer, McpTransport, Status, split_command_line,
};
use crate::settings::{Change, Settings};

/// What a row says about a running, failed or waiting server.
pub fn status_text(status: &Status) -> String {
    match status {
        Status::Waiting => gettext("Starts when the assistant needs it"),
        Status::Starting => gettext("Starting…"),
        Status::Connected { tools } => fill_plural(
            "Connected, {count} tool",
            "Connected, {count} tools",
            *tools,
            &[("count", &tools.to_string())],
        ),
        Status::Failed(reason) => fill(
            &gettext("Could not connect: {reason}"),
            &[("reason", reason)],
        ),
    }
}

/// How a server connects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Command,
    Url,
}

/// What the token field says when the dialog is saved or tested.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Token {
    /// Left alone: the saved token stays, and a rename carries it along.
    Keep,
    /// Typed. Empty removes the saved token.
    Set(String),
}

/// What the fields hold when the person saves or tests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Input {
    pub name: String,
    pub kind: Kind,
    pub command_line: String,
    pub url: String,
    pub token: Token,
}

/// Reads the dialog into a server, or says what is missing. `was` is the
/// server being edited, which may keep its own name.
pub fn read(
    settings: &Settings,
    was: Option<&McpServer>,
    input: &Input,
) -> Result<McpServer, String> {
    let typed = input.name.trim().to_string();
    if !mcp::valid_name(&typed) {
        return Err(gettext(
            "Give the server a short name of letters, digits, - and _",
        ));
    }
    let taken = settings
        .mcp_servers
        .iter()
        .any(|s| s.name == typed && was.is_none_or(|was| was.name != typed));
    if taken {
        return Err(gettext("Another server has that name"));
    }
    let transport = match input.kind {
        Kind::Url => {
            let url = input.url.trim().to_string();
            if !(url.starts_with("http://") || url.starts_with("https://")) {
                return Err(gettext("Enter a URL that starts with http:// or https://"));
            }
            McpTransport::Http { url }
        }
        Kind::Command => {
            let line = split_command_line(&input.command_line).map_err(|problem| {
                fill(
                    &gettext("The command line does not read: {problem}"),
                    &[("problem", &problem)],
                )
            })?;
            McpTransport::Stdio {
                command: line.command,
                args: line.args,
                env: line.env,
            }
        }
    };
    Ok(McpServer {
        name: typed,
        enabled: was.is_none_or(|s| s.enabled),
        transport,
    })
}

/// One thing to do to the keyring.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyOp {
    Save {
        key: String,
        text: String,
    },
    Remove {
        key: String,
    },
    /// Carries a saved token to a new name.
    Move {
        from: String,
        to: String,
    },
}

/// What saving `server` over `was` does to the keyring. A URL server keeps
/// its token in the keyring and never in the settings; a command server has
/// none.
pub fn plan_save(was: Option<&McpServer>, server: &McpServer, token: &Token) -> Vec<KeyOp> {
    let key = server.token_key();
    let renamed = was.filter(|old| old.name != server.name);
    let mut ops = Vec::new();
    match (&server.transport, token) {
        (McpTransport::Http { .. }, Token::Set(text)) if !text.trim().is_empty() => {
            ops.push(KeyOp::Save {
                key,
                text: text.trim().to_string(),
            });
            if let Some(old) = renamed {
                ops.push(KeyOp::Remove {
                    key: old.token_key(),
                });
            }
        }
        (McpTransport::Http { .. }, Token::Keep) => {
            // A token belongs to the server it was given for, so it does not
            // follow the name to another address. It stays under the old one.
            if let Some(old) = renamed.filter(|old| same_origin(old, server)) {
                ops.push(KeyOp::Move {
                    from: old.token_key(),
                    to: key,
                });
            }
        }
        _ => {
            // No token wanted: a command server has none, and an emptied
            // field removes it.
            ops.push(KeyOp::Remove { key });
            if let Some(old) = renamed {
                ops.push(KeyOp::Remove {
                    key: old.token_key(),
                });
            }
        }
    }
    ops
}

/// Whether both are URL servers at the same scheme, host and port.
fn same_origin(one: &McpServer, other: &McpServer) -> bool {
    let origin = |server: &McpServer| match &server.transport {
        McpTransport::Http { url, .. } => {
            reqwest::Url::parse(url).ok().map(|url| url.origin())
        }
        _ => None,
    };
    matches!((origin(one), origin(other)), (Some(a), Some(b)) if a == b)
}

/// What removing `server` does to the keyring and to the settings.
pub fn plan_remove(server: &McpServer) -> (Vec<KeyOp>, Change) {
    (
        vec![KeyOp::Remove {
            key: server.token_key(),
        }],
        Change::RemoveMcpServer(server.name.clone()),
    )
}

/// The change that saves `server` over `was`.
pub fn save_change(was: Option<&McpServer>, server: McpServer) -> Change {
    Change::SaveMcpServer {
        was: was.map(|old| old.name.clone()),
        server,
    }
}

/// Carries out a keyring plan. The keyring is asked in the background.
pub fn apply_keys(ops: &[KeyOp]) {
    for op in ops {
        match op {
            KeyOp::Save { key, text } => assistant::save_key(key, text),
            KeyOp::Remove { key } => assistant::save_key(key, ""),
            KeyOp::Move { from, to } => {
                assistant::move_key(from, to);
            }
        }
    }
}

#[cfg(test)]
mod tests;
