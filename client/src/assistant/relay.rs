//! What outside AI apps and Claude Code reach the app through: the relay
//! the executable becomes when it is started with `--mcp` or
//! `--mcp-bridge`, the settings an outside app pastes to start it, and the
//! words of Settings > AI > Other AI Apps.
//!
//! The relay speaks MCP on its own input and output and passes each call
//! to the running app over a socket, so it needs no window and no toolkit.
//! The socket and the calls that come over it are the app's: see
//! [`super::external`].

use std::path::PathBuf;

use mailrs_domain::translate::gettext;

use crate::packaging::Packaging;
use crate::settings::Settings;

pub use mailrs_ai::bridge::Bridge;
/// What a tool call carries, for callers that do not depend on JSON.
pub use serde_json::Value as Input;

/// Where outside apps find the app: a socket in the user's own runtime
/// folder, or none where the system gives no such place.
pub fn standing_socket() -> Option<PathBuf> {
    mailrs_ai::bridge::mcp_socket()
}

/// Opens the standing socket and serves `host` on it until the returned
/// [`Bridge`] is dropped, which closes the socket and removes its file.
/// It listens through the runtime it is called on.
pub async fn serve(
    socket: &std::path::Path,
    host: std::sync::Arc<dyn mailrs_ai::ToolHost>,
) -> std::io::Result<Bridge> {
    mailrs_ai::bridge::serve_standing(socket, host).await
}

/// What an MCP client's configuration file holds to start this app, or
/// `None` when no command a client on the host could run is known.
pub fn client_settings() -> Option<String> {
    let (command, args) = client_command(
        crate::packaging::BUILT_FOR,
        std::env::var("FLATPAK_ID").ok().as_deref(),
        crate::exe::login().ok(),
    )?;
    settings_json(&command, &args)
}

fn settings_json(command: &str, args: &[String]) -> Option<String> {
    serde_json::to_string_pretty(&serde_json::json!({
        "mcpServers": {
            mailrs_ai::bridge::SERVER_NAME: {"command": command, "args": args}
        }
    }))
    .ok()
}

/// The command, with its arguments, that a client outside the app starts.
/// It must work from the host and outlive this process: the AppImage file,
/// never the folder it unpacks or mounts into `/tmp`; Flatpak's own
/// launcher; the snap's command, which keeps the snap's runtime folder.
pub fn client_command(
    packaging: Packaging,
    flatpak_id: Option<&str>,
    login: Option<(PathBuf, &'static [&'static str])>,
) -> Option<(String, Vec<String>)> {
    let mut args: Vec<String> = Vec::new();
    let command = match packaging {
        Packaging::Flatpak => {
            let id = flatpak_id.unwrap_or("io.github.c9dev.penguin-mail");
            args.extend(["run".into(), "--command=penguin-mail".into(), id.into()]);
            "flatpak".to_string()
        }
        Packaging::Snap => "/snap/bin/penguin-mail".to_string(),
        _ => {
            let (path, flags) = login?;
            args.extend(flags.iter().map(|f| f.to_string()));
            let path = path.to_str()?.to_string();
            if path.starts_with("/tmp/") {
                return None;
            }
            path
        }
    };
    args.push("--mcp".into());
    Some((command, args))
}

/// The group, as the page draws it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outside {
    pub title: String,
    pub description: String,
    pub switch_title: String,
    /// What the switch says under it: how the apps act, or why it is off.
    pub switch_line: String,
    /// Whether the switch can be turned on here: there is a place for the
    /// socket and a command a client can run.
    pub available: bool,
    pub on: bool,
    pub settings_title: String,
    /// What to paste into the other app's configuration. Empty when the
    /// switch is not available.
    pub settings_json: String,
    pub copy_label: String,
    pub copied_line: String,
}

/// The group for `settings`, with the socket and the client settings this
/// computer offers.
pub fn outside(
    settings: &Settings,
    socket: Option<PathBuf>,
    client_settings: Option<String>,
) -> Outside {
    // Without a place for the socket or a command a client can run, the
    // switch says so and stays off.
    let client_settings = client_settings.filter(|_| socket.is_some());
    let available = client_settings.is_some();
    Outside {
        title: gettext("Other AI Apps"),
        description: gettext(
            "Lets Claude Desktop, Claude Code and other MCP apps on this computer read, search, send, move and delete your mail, run your rules, and change your calendar events, contacts and tasks. Nothing asks first. Only programs you run can reach it, and only while Penguin Mail is open.",
        ),
        switch_title: gettext("Let Other AI Apps Use Penguin Mail"),
        switch_line: match available {
            true => gettext("They act as you, with no question asked first"),
            false => gettext("Not available on this computer"),
        },
        available,
        on: settings.mcp_server && available,
        settings_title: gettext("Settings for the App"),
        settings_json: client_settings.unwrap_or_default(),
        copy_label: gettext("Copy Settings"),
        copied_line: gettext("Settings copied"),
    }
}

/// [`outside`] for this computer.
pub fn outside_here(settings: &Settings) -> Outside {
    outside(settings, standing_socket(), client_settings())
}

/// The socket the relay connects to: the one named for `--mcp-bridge`, or
/// the standing one for `--mcp`. The error is for the person who typed the
/// command.
pub fn socket_for(
    flag: &str,
    argument: Option<&str>,
    standing: Option<PathBuf>,
) -> Result<PathBuf, String> {
    let socket = match (flag, argument) {
        ("--mcp", _) => standing,
        (_, Some(socket)) => Some(PathBuf::from(socket)),
        _ => None,
    };
    socket.ok_or_else(|| {
        "--mcp-bridge needs a socket path, and --mcp a runtime folder of your own".to_string()
    })
}

/// Whether `args` (the process's, program name first) ask for the relay.
pub fn is_relay(args: &[String]) -> bool {
    matches!(
        args.get(1).map(String::as_str),
        Some("--mcp-bridge" | "--mcp")
    )
}

/// Runs the relay for `args` until its input closes, and answers the
/// process's exit code: 0 for a clean end, 1 when there is no socket to
/// reach or the app does not answer on it.
pub fn run(args: &[String]) -> i32 {
    let flag = args.get(1).map(String::as_str).unwrap_or_default();
    let socket = match socket_for(flag, args.get(2).map(String::as_str), standing_socket()) {
        Ok(socket) => socket,
        Err(problem) => {
            eprintln!("{problem}");
            return 1;
        }
    };
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(err) => {
            eprintln!("mcp bridge: {err}");
            return 1;
        }
    };
    match runtime.block_on(mailrs_ai::bridge::run_mcp_stdio(&socket)) {
        Ok(()) => 0,
        Err(err) => {
            eprintln!("mcp bridge: {err}");
            1
        }
    }
}

#[cfg(test)]
mod tests;
