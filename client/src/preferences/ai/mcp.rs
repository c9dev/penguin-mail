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
    self, McpServer, McpTransport, Status, join_command_line, split_command_line,
};
use crate::settings::{Change, Settings};

/// How often a page showing the rows reads each server's status again,
/// since a server starts in the background when a turn needs it.
pub const REFRESH_SECONDS: u64 = 2;

/// The group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mcp {
    pub title: String,
    pub count_line: String,
    pub about_title: String,
    pub about_line: String,
    pub add_label: String,
    pub rows: Vec<McpRow>,
}

/// One saved server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpRow {
    pub name: String,
    /// How the app reaches it: its command line or its URL.
    pub summary: String,
    /// Off, or how it stands.
    pub status: String,
    pub enabled: bool,
    pub use_name: String,
    pub edit_label: String,
    pub edit_name: String,
    pub remove_label: String,
    pub remove_name: String,
}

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

/// The group as the settings leave it. `status` reads how a server stands
/// from the registry, which a test replaces.
pub fn mcp(settings: &Settings, status: impl Fn(&str) -> Status) -> Mcp {
    let servers = &settings.mcp_servers;
    Mcp {
        title: gettext("MCP Servers"),
        count_line: fill_plural(
            "{count} server",
            "{count} servers",
            servers.len(),
            &[("count", &servers.len().to_string())],
        ),
        about_title: gettext("About MCP Servers"),
        about_line: gettext(
            "Tools from servers you add. The assistant asks before each call, unless \
             you choose Always Allow. A server gets what the assistant sends it.",
        ),
        add_label: gettext("Add Server"),
        rows: servers
            .iter()
            .map(|server| McpRow {
                name: server.name.clone(),
                summary: mcp::summary(server),
                status: match server.enabled {
                    true => status_text(&status(&server.name)),
                    false => gettext("Off"),
                },
                enabled: server.enabled,
                use_name: fill(&gettext("Use {server}"), &[("server", &server.name)]),
                edit_label: gettext("Edit"),
                edit_name: fill(&gettext("Edit {server}"), &[("server", &server.name)]),
                remove_label: gettext("Remove"),
                remove_name: fill(&gettext("Remove {server}"), &[("server", &server.name)]),
            })
            .collect(),
    }
}

/// How a server connects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Command,
    Url,
}

/// The Add Server and Edit dialog's words and what it holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Editor {
    pub title: String,
    pub save_label: String,
    pub cancel_label: String,
    pub description: String,
    pub name_title: String,
    pub kind_title: String,
    /// Command, then URL.
    pub kinds: Vec<String>,
    pub command_title: String,
    pub url_title: String,
    pub token_title: String,
    pub test_title: String,
    pub test_label: String,
    pub connecting: String,
    pub values: Values,
}

/// What the fields hold. The token is write-only: only whether one is
/// saved is said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Values {
    pub name: String,
    pub kind: Kind,
    pub command_line: String,
    pub url: String,
    pub token_saved: bool,
}

/// The dialog for a server not yet saved, or for `saved`. `token_saved`
/// says whether the keyring holds the saved server's token.
pub fn editor(saved: Option<&McpServer>, token_saved: bool) -> Editor {
    let editing = saved.is_some();
    let mut values = Values {
        name: String::new(),
        kind: Kind::Command,
        command_line: String::new(),
        url: String::new(),
        token_saved: false,
    };
    if let Some(server) = saved {
        values.name = server.name.clone();
        match &server.transport {
            McpTransport::Stdio { command, args, env } => {
                values.command_line = join_command_line(env, command, args);
            }
            McpTransport::Http { url } => {
                values.kind = Kind::Url;
                values.url = url.clone();
                values.token_saved = token_saved;
            }
        }
    }
    Editor {
        title: match editing {
            true => gettext("Edit Server"),
            false => gettext("Add Server"),
        },
        save_label: match editing {
            true => gettext("Save"),
            false => gettext("Add"),
        },
        cancel_label: gettext("Cancel"),
        description: gettext(
            "A command runs on this computer and talks over its input and output, as in \
             npx -y @modelcontextprotocol/server-filesystem ~/Documents. Put NAME=value \
             in front for the environment. A URL reaches a server over HTTP.",
        ),
        name_title: gettext("Name"),
        kind_title: gettext("Connect With"),
        kinds: vec![gettext("Command"), gettext("URL")],
        command_title: gettext("Command Line"),
        url_title: gettext("URL"),
        token_title: gettext("Bearer Token (Optional)"),
        test_title: gettext("Test the Server"),
        test_label: gettext("Test"),
        connecting: gettext("Connecting…"),
        values,
    }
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

/// The change that turns a server on or off.
pub fn enable_change(name: &str, on: bool) -> Change {
    Change::EnableMcpServer {
        name: name.into(),
        on,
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

/// Carries out a keyring plan as `apply_keys` does, but waits for the
/// keyring and stops at the first write it refuses, saying why. A move
/// deletes the old key only after the new one is kept.
pub fn apply_keys_checked(ops: &[KeyOp]) -> Result<(), String> {
    for op in ops {
        match op {
            KeyOp::Save { key, text } => assistant::store_key(key, text)?,
            KeyOp::Remove { key } => assistant::store_key(key, "")?,
            KeyOp::Move { from, to } => {
                if let Some(token) = assistant::read_key(from) {
                    assistant::store_key(to, &token)?;
                    assistant::store_key(from, "")?;
                }
            }
        }
    }
    Ok(())
}

/// The token a test connects with: the one typed, else the saved one of
/// the server being edited.
pub fn test_token(was: Option<&McpServer>, token: &Token) -> Option<String> {
    match token {
        Token::Set(text) => Some(text.trim().to_string()).filter(|t| !t.is_empty()),
        Token::Keep => was.and_then(|server| assistant::read_key(&server.token_key())),
    }
}

/// Connects to a server as the dialog describes it, lists its tools and
/// disconnects, and says how many or what went wrong.
pub async fn test_server(server: McpServer, token: Option<String>) -> String {
    status_text(&mcp::registry().test(server, token).await)
}

#[cfg(test)]
mod tests;
