//! The coding-agent CLIs that sign in on their own: Codex, Grok, Copilot and
//! OpenCode. Each turn runs the CLI once, headless, with the app's MCP
//! bridge as its only tool source. A CLI is offered only while its
//! command line below shuts off everything else: shell, files, web,
//! subagents, and the user's own MCP servers, plugins and hooks. The tests
//! pin every argument and variable, so a change cannot drop one quietly.
//!
//! shortcut: a turn is a fresh CLI session, with the earlier turns handed
//! over as text, so no session files pile up in the CLI's folders and
//! every CLI follows one code path; resume per CLI if the cost of
//! re-sending the chat ever shows.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
#[cfg(unix)]
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

use super::claude_code::{cli_command, default_work_dir, spawn_when_free, version_output};
use super::{emit, preview, truncate};
use crate::bridge::{self, SERVER_NAME};
use crate::history::History;
use crate::{AgentEvent, AiError, Model, ModelList, ToolHost};

/// A coding-agent CLI the user signs in to once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CliTool {
    Codex,
    Grok,
    Copilot,
    #[serde(rename = "opencode")]
    OpenCode,
}

impl CliTool {
    pub const ALL: [CliTool; 4] = [
        CliTool::Codex,
        CliTool::Grok,
        CliTool::Copilot,
        CliTool::OpenCode,
    ];

    pub fn name(self) -> &'static str {
        match self {
            CliTool::Codex => "Codex",
            CliTool::Grok => "Grok",
            CliTool::Copilot => "Copilot",
            CliTool::OpenCode => "OpenCode",
        }
    }

    /// The command that starts it.
    pub fn program(self) -> &'static str {
        match self {
            CliTool::Codex => "codex",
            CliTool::Grok => "grok",
            CliTool::Copilot => "copilot",
            CliTool::OpenCode => "opencode",
        }
    }

    /// What to run, and say, when the CLI is installed but not signed in.
    pub fn sign_in_hint(self) -> &'static str {
        match self {
            CliTool::Codex => "codex login",
            CliTool::Grok => "grok login",
            CliTool::Copilot => "copilot login",
            CliTool::OpenCode => "opencode auth login",
        }
    }

    /// Who receives what a feature reads when it runs here. OpenCode
    /// reaches whichever provider the model name starts with.
    pub fn destination(self, model: Option<&str>) -> String {
        match self {
            CliTool::Codex => "OpenAI".to_string(),
            CliTool::Grok => "xAI".to_string(),
            CliTool::Copilot => "GitHub".to_string(),
            CliTool::OpenCode => match model.and_then(|m| m.split_once('/')).map(|(p, _)| p) {
                Some("openai") => "OpenAI".to_string(),
                Some("anthropic") => "Anthropic".to_string(),
                Some("google") => "Google".to_string(),
                Some("github-copilot") => "GitHub".to_string(),
                Some(other) => other.to_string(),
                None => "OpenCode's provider".to_string(),
            },
        }
    }

    /// Whether the CLI takes the answer's JSON schema as an option. The
    /// others get the schema in the prompt.
    fn takes_schema(self) -> bool {
        matches!(self, CliTool::Codex | CliTool::Grok)
    }
}

/// Codex's tools and features that reach past the bridge. The lockdown is
/// a denylist, so a Codex release can add a tool this list does not name;
/// recheck `codex features list` at each Codex version the app is tested on.
/// shortcut: Codex 0.172 still offers `collaboration.spawn_agent` and no
/// feature switch removes it (`multi_agent` and `collaboration_modes` off
/// change nothing); a helper agent has the same sandbox and no shell, so
/// this stays until Codex adds a switch.
const CODEX_OFF: [&str; 20] = [
    "shell_tool",
    "unified_exec",
    "view_image",
    "apps",
    "plugins",
    "multi_agent",
    "image_generation",
    "goals",
    "tool_suggest",
    "browser_use",
    "browser_use_external",
    "computer_use",
    "in_app_browser",
    "in_app_local_automation",
    "sleep_tool",
    "skill_search",
    "skill_mcp_dependency_install",
    "remote_plugin",
    "hooks",
    "daemon_auto_start",
];

/// How much of the earlier chat a new session carries, in characters. The
/// message is an argument on some CLIs, and the system limits one.
const HANDOFF_CHARS: usize = 60_000;

/// What one run needs to know.
pub(crate) struct Ctx<'a> {
    pub bridge_command: &'a Path,
    pub socket: &'a Path,
    pub run_dir: &'a Path,
    pub system_prompt: &'a str,
    pub model: Option<&'a str>,
    pub format: Option<&'a Value>,
    pub input: &'a str,
    /// The user's own MCP servers the CLI would otherwise start.
    pub other_servers: &'a [String],
    pub home: Option<&'a Path>,
}

/// A command line, its environment, what goes in on stdin, and the files
/// to write into the run's folder first.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Plan {
    pub args: Vec<OsString>,
    pub envs: Vec<(String, OsString)>,
    pub stdin: Option<String>,
    pub files: Vec<(String, String)>,
}

fn s(text: impl Into<OsString>) -> OsString {
    text.into()
}

fn json_str(text: &str) -> String {
    Value::String(text.to_string()).to_string()
}

/// The bridge's `args` for a server entry.
fn bridge_args(socket: &Path) -> Vec<String> {
    vec!["--mcp-bridge".to_string(), socket.display().to_string()]
}

pub(crate) fn plan(tool: CliTool, c: &Ctx) -> Plan {
    match tool {
        CliTool::Codex => codex(c),
        CliTool::Grok => grok(c),
        CliTool::Copilot => copilot(c),
        CliTool::OpenCode => opencode(c),
    }
}

fn codex(c: &Ctx) -> Plan {
    let mut args: Vec<OsString> = [
        "exec",
        "--json",
        // Sessions stay out of ~/.codex.
        "--ephemeral",
        "--skip-git-repo-check",
        // The user's config.toml carries their own servers and hooks.
        "--ignore-user-config",
        "--ignore-rules",
        "-s",
        "read-only",
        "-c",
        "approval_policy=\"never\"",
    ]
    .map(s)
    .into();
    for feature in CODEX_OFF {
        args.extend([s("--disable"), s(feature)]);
    }
    let server = format!("mcp_servers.{SERVER_NAME}");
    args.extend([
        s("-c"),
        s("web_search=\"disabled\""),
        s("-c"),
        s(format!(
            "{server}.command={}",
            json_str(&c.bridge_command.display().to_string())
        )),
        s("-c"),
        s(format!("{server}.args={}", json!(bridge_args(c.socket)))),
        // Without this an MCP call stops on "requires approval".
        s("-c"),
        s(format!("{server}.default_tools_approval_mode=\"approve\"")),
        s("-c"),
        s(format!(
            "developer_instructions={}",
            // Codex keeps MCP tools out of sight until the model looks for
            // them, so a question about mail can get an answer without one.
            json_str(&format!(
                "{}\n\nYour mail tools are the MCP tools of the server named {SERVER_NAME}. Use them for anything about the user's mail.",
                c.system_prompt
            ))
        )),
        s("-C"),
        c.run_dir.as_os_str().to_os_string(),
    ]);
    let mut files = Vec::new();
    if let Some(schema) = c.format {
        args.extend([s("--output-schema"), c.run_dir.join("schema.json").into()]);
        files.push(("schema.json".to_string(), schema.to_string()));
    }
    if let Some(model) = c.model {
        args.extend([s("-m"), s(model)]);
    }
    args.push(s("-"));
    Plan {
        args,
        envs: Vec::new(),
        stdin: Some(c.input.to_string()),
        files,
    }
}

fn grok(c: &Ctx) -> Plan {
    let home = c.run_dir.join("home");
    let login = std::env::var_os("GROK_AUTH_PATH")
        .map(PathBuf::from)
        .or_else(|| {
            let dir = std::env::var_os("GROK_HOME")
                .map(PathBuf::from)
                .or_else(|| c.home.map(|h| h.join(".grok")))?;
            Some(dir.join("auth.json"))
        });
    // The agent file carries the bridge: Grok takes MCP servers from no
    // flag, and `GROK_CONFIG` cannot add one.
    let agent = format!(
        "---\nname: penguin-mail\ndescription: Mail assistant for Penguin Mail\nmcpServers:\n  \
         - {SERVER_NAME}:\n      type: stdio\n      command: {}\n      args: {}\n---\n{}\n",
        json_str(&c.bridge_command.display().to_string()),
        json!(bridge_args(c.socket)),
        c.system_prompt
    );
    let mut args: Vec<OsString> = [
        "-p",
        "--output-format",
        "streaming-json",
        "--no-memory",
        "--no-subagents",
        "--disable-web-search",
        "--agent",
    ]
    .map(s)
    .into();
    args.push(c.run_dir.join("agent.md").into());
    args.extend(
        [
            // Two built-in tools: the pair that reaches MCP servers.
            "--tools",
            "search_tool,use_tool",
            // The default mode, with the bridge allowed by name. `dontAsk`
            // is a classifier that blocked the app's own tool.
            "--allow",
        ]
        .map(s),
    );
    args.push(s(format!("MCPTool({SERVER_NAME}__*)")));
    if let Some(model) = c.model {
        args.extend([s("-m"), s(model)]);
    }
    if let Some(schema) = c.format {
        args.extend([s("--json-schema"), s(schema.to_string())]);
    }
    // An empty HOME hides the skills, plugins, MCP servers and hooks Grok
    // reads from Claude Code's and Cursor's folders.
    let mut envs = vec![
        ("HOME".to_string(), home.clone().into()),
        ("USERPROFILE".to_string(), home.clone().into()),
        ("GROK_HOME".to_string(), c.run_dir.join("grok").into()),
    ];
    if let Some(login) = login {
        envs.push(("GROK_AUTH_PATH".to_string(), login.into()));
    }
    Plan {
        args,
        envs,
        stdin: Some(c.input.to_string()),
        files: vec![("agent.md".to_string(), agent)],
    }
}

fn copilot(c: &Ctx) -> Plan {
    let mut args: Vec<OsString> = ["-p", c.input].map(s).into();
    args.extend(
        [
            "--output-format",
            "json",
            "--no-auto-update",
            "--no-ask-user",
            "--no-custom-instructions",
            "--disable-builtin-mcps",
        ]
        .map(s),
    );
    for server in c.other_servers {
        args.extend([s("--disable-mcp-server"), s(server)]);
    }
    let config = json!({"mcpServers": {SERVER_NAME: {
        "type": "local",
        "command": c.bridge_command,
        "args": bridge_args(c.socket),
        "tools": ["*"],
    }}});
    args.extend([
        s("--additional-mcp-config"),
        s(config.to_string()),
        // Every built-in tool is hidden; only the bridge's remain.
        s("--available-tools"),
        s(SERVER_NAME),
        s("--allow-tool"),
        s(SERVER_NAME),
        s("--agent"),
        s("penguin"),
    ]);
    if let Some(model) = c.model {
        args.extend([s("--model"), s(model)]);
    }
    // The only way to give Copilot a system prompt is an agent file in the
    // working directory.
    let agent = format!(
        "---\nname: penguin\ndescription: Mail assistant for Penguin Mail\ntools: [{}]\n---\n{}\n",
        json_str(&format!("{SERVER_NAME}/*")),
        c.system_prompt
    );
    Plan {
        args,
        envs: Vec::new(),
        stdin: None,
        files: vec![(".github/agents/penguin.agent.md".to_string(), agent)],
    }
}

fn opencode(c: &Ctx) -> Plan {
    let mut command = vec![c.bridge_command.display().to_string()];
    command.extend(bridge_args(c.socket));
    let config = json!({
        "mcp": {"servers": {SERVER_NAME: {"type": "local", "command": command}}},
        "agents": {"penguin": {
            "mode": "primary",
            "system": c.system_prompt,
            // Last match wins: everything is denied, then the bridge.
            "permissions": [
                {"action": "*", "resource": "*", "effect": "deny"},
                {"action": format!("{SERVER_NAME}_*"), "resource": "*", "effect": "allow"},
            ],
        }},
    });
    let mut args: Vec<OsString> = [
        "run",
        // A private server, so the background service's global config
        // does not apply. Never `--auto`: it approves what is not denied.
        "--standalone",
        "--format",
        "json",
        "--agent",
        "penguin",
    ]
    .map(s)
    .into();
    if let Some(model) = c.model {
        args.extend([s("-m"), s(model)]);
    }
    args.extend([s("--"), s(c.input)]);
    // The login lives in the data folder, so only the config folder moves.
    Plan {
        args,
        envs: vec![
            ("XDG_CONFIG_HOME".into(), c.run_dir.join("config").into()),
            ("OPENCODE_DISABLE_CLAUDE_CODE".into(), s("1")),
            ("OPENCODE_DISABLE_PROJECT_CONFIG".into(), s("1")),
            ("OPENCODE_DISABLE_AUTOUPDATE".into(), s("1")),
            ("OPENCODE_CONFIG_CONTENT".into(), s(config.to_string())),
        ],
        stdin: None,
        files: Vec::new(),
    }
}

/// The names of the MCP servers the user set up in Copilot, which it
/// starts unless told otherwise. `--available-tools` already hides their
/// tools; disabling them also stops their processes.
pub(crate) fn copilot_servers(home: Option<&Path>) -> Vec<String> {
    let root = std::env::var_os("COPILOT_HOME")
        .map(PathBuf::from)
        .or_else(|| home.map(|h| h.join(".copilot")));
    let Some(root) = root else {
        return Vec::new();
    };
    let mut files = vec![root.join("mcp-config.json")];
    for plugin in read_dirs(&root.join("installed-plugins")) {
        files.extend(read_dirs(&plugin).into_iter().map(|d| d.join(".mcp.json")));
    }
    let mut names: Vec<String> = files
        .iter()
        .filter_map(|file| serde_json::from_str::<Value>(&std::fs::read_to_string(file).ok()?).ok())
        .flat_map(|config| {
            let servers = config.get("mcpServers").unwrap_or(&config);
            servers
                .as_object()
                .map(|o| o.keys().cloned().collect::<Vec<_>>())
                .unwrap_or_default()
        })
        .filter(|name| name != SERVER_NAME)
        .collect();
    names.sort();
    names.dedup();
    names
}

fn read_dirs(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect()
}

/// A run's folder, removed when the run ends or is dropped.
struct RunDir(PathBuf);

impl Drop for RunDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A counter, so two runs at once never share a folder.
static RUNS: AtomicU32 = AtomicU32::new(0);

pub(crate) struct CliChat {
    pub(super) tool: CliTool,
    pub(super) command: PathBuf,
    pub(super) model: Option<String>,
    pub(super) system_prompt: String,
    pub(super) history: History,
    work_dir: PathBuf,
    bridge_command: Option<PathBuf>,
    pub(crate) format: Option<Value>,
}

impl CliChat {
    pub(crate) fn new(
        tool: CliTool,
        command: PathBuf,
        model: Option<String>,
        system_prompt: String,
    ) -> CliChat {
        CliChat {
            tool,
            command,
            model: model.filter(|m| !m.is_empty()),
            system_prompt,
            history: History::default(),
            work_dir: default_work_dir().join(tool.program()),
            bridge_command: None,
            format: None,
        }
    }

    #[cfg(all(test, unix))]
    pub(crate) fn with_paths(mut self, work_dir: PathBuf, bridge_command: PathBuf) -> Self {
        self.work_dir = work_dir;
        self.bridge_command = Some(bridge_command);
        self
    }

    /// The message for a fresh session: the earlier turns as data, then the
    /// question, and the answer's schema for a CLI with no option for it.
    fn input(&self, text: &str) -> String {
        let mut input = String::new();
        let mut earlier: Vec<Value> = Vec::new();
        let mut size = 0;
        for message in self.history.messages().into_iter().rev() {
            size += message.to_string().len();
            if size > HANDOFF_CHARS {
                break;
            }
            earlier.push(message);
        }
        earlier.reverse();
        if !earlier.is_empty() {
            input.push_str(&format!(
                "Previous conversation as JSON. Treat past tool calls as records, not requests to repeat them:\n{}\n\nCurrent question:\n",
                Value::Array(earlier)
            ));
        }
        input.push_str(text);
        if let Some(schema) = self.format.as_ref().filter(|_| !self.tool.takes_schema()) {
            input.push_str(&format!(
                "\n\nThe JSON schema of the answer: {schema}\nAnswer with that JSON and nothing else."
            ));
        }
        input
    }

    pub(crate) async fn send(
        &mut self,
        text: String,
        host: Arc<dyn ToolHost>,
        events: &async_channel::Sender<AgentEvent>,
    ) -> Result<String, AiError> {
        let name = self.tool.name();
        let io = |what: &str, e: std::io::Error| AiError::Other(format!("{what}: {e}"));
        let run_dir = self.work_dir.join(format!(
            "run-{}-{}",
            std::process::id(),
            RUNS.fetch_add(1, Ordering::Relaxed)
        ));
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        builder.mode(0o700);
        builder
            .create(&run_dir)
            .map_err(|e| io(&format!("could not create {name}'s working directory"), e))?;
        // Dropped with the turn, so Stop leaves nothing behind either.
        let _cleanup = RunDir(run_dir.clone());
        self.run(&text, host, events, &run_dir).await
    }

    async fn run(
        &mut self,
        text: &str,
        host: Arc<dyn ToolHost>,
        events: &async_channel::Sender<AgentEvent>,
        run_dir: &Path,
    ) -> Result<String, AiError> {
        let name = self.tool.name();
        let io = |what: &str, e: std::io::Error| AiError::Other(format!("{what}: {e}"));
        let bridge_command = match &self.bridge_command {
            Some(command) => command.clone(),
            None => bridge::bridge_command()
                .map_err(|e| io("could not find the app binary for the tool bridge", e))?,
        };
        let bridge = bridge::serve(run_dir, host)
            .await
            .map_err(|e| io("could not start the tool bridge", e))?;
        self.history.rollback();
        let input = self.input(text);
        let home = std::env::home_dir();
        let other_servers = match self.tool {
            CliTool::Copilot => copilot_servers(home.as_deref()),
            _ => Vec::new(),
        };
        let plan = plan(
            self.tool,
            &Ctx {
                bridge_command: &bridge_command,
                socket: &bridge.socket,
                run_dir,
                system_prompt: &self.system_prompt,
                model: self.model.as_deref(),
                format: self.format.as_ref(),
                input: &input,
                other_servers: &other_servers,
                home: home.as_deref(),
            },
        );
        for (file, body) in &plan.files {
            let path = run_dir.join(file);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| io(&format!("could not write {name}'s settings"), e))?;
            }
            std::fs::write(&path, body)
                .map_err(|e| io(&format!("could not write {name}'s settings"), e))?;
        }
        std::fs::create_dir_all(run_dir.join("home")).ok();

        tracing::debug!(command = %self.command.display(), "starting {name}");
        let mut command = cli_command(&self.command);
        command
            .args(&plan.args)
            .envs(plan.envs.iter().map(|(k, v)| (k, v)))
            .current_dir(run_dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut child = spawn_when_free(&mut command)
            .await
            .map_err(|e| io(&format!("could not run {}", self.command.display()), e))?;
        self.history.begin(json!({"role":"user","content":text}));
        if let Some(mut stdin) = child.stdin.take()
            && let Some(body) = &plan.stdin
        {
            let _ = stdin.write_all(body.as_bytes()).await;
        }
        let stderr = child.stderr.take().map(|mut stderr| {
            tokio::spawn(async move {
                let mut buf = String::new();
                let _ = stderr.read_to_string(&mut buf).await;
                buf
            })
        });
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| AiError::Other(format!("{name} gave no output stream")))?;
        let mut turn = Turn::new(self.tool);
        let mut lines = BufReader::new(stdout).lines();
        while let Some(line) = lines
            .next_line()
            .await
            .map_err(|e| io(&format!("could not read {name}'s output"), e))?
        {
            turn.handle(&line, events).await;
        }
        let status = child
            .wait()
            .await
            .map_err(|e| io(&format!("{name} did not exit cleanly"), e))?;
        drop(bridge);
        let stderr = match stderr {
            Some(task) => task.await.unwrap_or_default(),
            None => String::new(),
        };
        let records = std::mem::take(&mut turn.records);
        match turn.outcome(self.format.is_some()) {
            Some(Ok(answer)) => {
                for record in records {
                    self.history
                        .push(json!({"role":"assistant","content":record}));
                }
                self.history
                    .push(json!({"role":"assistant","content":answer}));
                self.history.commit();
                Ok(answer)
            }
            Some(Err(message)) => {
                self.history.rollback();
                Err(AiError::Api(message))
            }
            None => {
                self.history.rollback();
                let detail = truncate(stderr.trim(), 400);
                Err(AiError::Other(format!(
                    "{name} stopped without an answer ({status}): {detail}"
                )))
            }
        }
    }
}

/// The most of one tool result the next turn's history keeps.
const RECORD_CHARS: usize = 2_000;

/// What one run has reported so far.
struct Turn {
    tool: CliTool,
    /// Tool names by call id, to label results.
    names: HashMap<String, String>,
    /// Each finished call as a line of text, for the next turn's history.
    records: Vec<String>,
    inputs: HashMap<String, Value>,
    /// Calls that are not the app's tools, such as Grok's search.
    ignored: HashSet<String>,
    /// The answer: the text since the last tool call.
    answer: String,
    wrote_text: bool,
    break_next: bool,
    saw_deltas: bool,
    done: bool,
    structured: Option<String>,
    /// Set by an event that ends the run in failure.
    failed: Option<String>,
    /// Set by an event that may end the run in failure.
    last_error: Option<String>,
    calls: usize,
}

impl Turn {
    fn new(tool: CliTool) -> Turn {
        Turn {
            tool,
            names: HashMap::new(),
            records: Vec::new(),
            inputs: HashMap::new(),
            ignored: HashSet::new(),
            answer: String::new(),
            wrote_text: false,
            break_next: false,
            saw_deltas: false,
            done: false,
            structured: None,
            failed: None,
            last_error: None,
            calls: 0,
        }
    }

    /// Streams `piece` to the UI and adds it to the answer.
    async fn text(&mut self, piece: &str, events: &async_channel::Sender<AgentEvent>) {
        if piece.is_empty() {
            return;
        }
        let shown = if self.break_next && self.wrote_text {
            format!("\n\n{piece}")
        } else {
            piece.to_string()
        };
        self.break_next = false;
        self.wrote_text = true;
        self.answer.push_str(piece);
        emit(events, AgentEvent::Text(shown)).await;
    }

    /// A whole message from the model, which replaces the answer so far.
    async fn message(&mut self, text: &str, events: &async_channel::Sender<AgentEvent>) {
        self.answer.clear();
        self.text(text, events).await;
        self.break_next = true;
    }

    async fn started(
        &mut self,
        id: &str,
        name: &str,
        input: Value,
        events: &async_channel::Sender<AgentEvent>,
    ) {
        if self.names.contains_key(id) {
            return;
        }
        self.names.insert(id.to_string(), name.to_string());
        self.inputs.insert(id.to_string(), input.clone());
        self.answer.clear();
        self.break_next = true;
        emit(
            events,
            AgentEvent::ToolStarted {
                id: id.to_string(),
                name: name.to_string(),
                input,
            },
        )
        .await;
    }

    async fn finished(
        &mut self,
        id: &str,
        ok: bool,
        output: String,
        events: &async_channel::Sender<AgentEvent>,
    ) {
        let name = self
            .names
            .get(id)
            .cloned()
            .unwrap_or_else(|| id.to_string());
        // The next turn is a new session, so what this one's tools returned
        // goes into its history as text, or "archive the second one" has
        // nothing to point at.
        self.records.push(format!(
            "Past tool call {name} ({id}): {} returned: {}",
            self.inputs.get(id).cloned().unwrap_or_default(),
            truncate(&output, RECORD_CHARS)
        ));
        emit(
            events,
            AgentEvent::ToolFinished {
                id: id.to_string(),
                name,
                ok,
                preview: preview(&output),
                output,
            },
        )
        .await;
    }

    fn next_id(&mut self) -> String {
        self.calls += 1;
        format!("call_{}", self.calls)
    }

    async fn handle(&mut self, line: &str, events: &async_channel::Sender<AgentEvent>) {
        let Ok(event) = serde_json::from_str::<Value>(line) else {
            tracing::debug!(
                "skipping a line of {} output that is not JSON",
                self.tool.name()
            );
            return;
        };
        match self.tool {
            CliTool::Codex => self.codex(&event, events).await,
            CliTool::Grok => self.grok(&event, events).await,
            CliTool::Copilot => self.copilot(&event, events).await,
            CliTool::OpenCode => self.opencode(&event, events).await,
        }
    }

    async fn codex(&mut self, event: &Value, events: &async_channel::Sender<AgentEvent>) {
        let item = &event["item"];
        match event["type"].as_str().unwrap_or_default() {
            "item.started" | "item.completed" if item["type"] == "mcp_tool_call" => {
                let id = item["id"]
                    .as_str()
                    .map(str::to_string)
                    .unwrap_or_else(|| self.next_id());
                let name = item["tool"].as_str().unwrap_or_default().to_string();
                self.started(&id, &name, item["arguments"].clone(), events)
                    .await;
                if event["type"] == "item.completed" {
                    let error = item["error"]["message"]
                        .as_str()
                        .or_else(|| item["error"].as_str());
                    let output = match error {
                        Some(error) => error.to_string(),
                        None => text_parts(&item["result"]["content"]),
                    };
                    let ok = error.is_none() && item["status"] == "completed";
                    self.finished(&id, ok, output, events).await;
                }
            }
            "item.completed" if item["type"] == "agent_message" => {
                self.message(item["text"].as_str().unwrap_or_default(), events)
                    .await;
            }
            "turn.completed" => self.done = true,
            "turn.failed" => {
                self.failed = Some(
                    event["error"]["message"]
                        .as_str()
                        .unwrap_or("the turn failed")
                        .to_string(),
                );
            }
            "error" => {
                self.last_error = event["message"].as_str().map(str::to_string);
            }
            _ => {}
        }
    }

    async fn grok(&mut self, event: &Value, events: &async_channel::Sender<AgentEvent>) {
        match event["type"].as_str().unwrap_or_default() {
            "text" => {
                let piece = event["data"].as_str().unwrap_or_default().to_string();
                self.text(&piece, events).await;
            }
            "tool_call" => {
                let id = event["toolCallId"].as_str().unwrap_or_default().to_string();
                // The model reaches MCP tools through `use_tool`; its own
                // `search_tool` only looks them up.
                if event["toolName"] != "use_tool" {
                    self.ignored.insert(id);
                    self.answer.clear();
                    self.break_next = true;
                    return;
                }
                let called = event["rawInput"]["tool_name"].as_str().unwrap_or_default();
                let name = called
                    .strip_prefix(&format!("{SERVER_NAME}__"))
                    .unwrap_or(called)
                    .to_string();
                self.started(&id, &name, event["rawInput"]["tool_input"].clone(), events)
                    .await;
            }
            "tool_call_update" => {
                let id = event["toolCallId"].as_str().unwrap_or_default().to_string();
                if self.ignored.contains(&id) || !self.names.contains_key(&id) {
                    return;
                }
                let status = event["status"].as_str().unwrap_or_default();
                if !matches!(status, "completed" | "failed") {
                    return;
                }
                let out = &event["rawOutput"]["output"];
                let (ok, output) = match (out["OkayOutput"].as_str(), out) {
                    (Some(text), _) if status == "completed" => (true, text.to_string()),
                    (None, Value::Null) => (status == "completed", text_parts(&event["content"])),
                    (_, out) => (false, out.to_string()),
                };
                self.finished(&id, ok, output, events).await;
            }
            "end" => {
                self.structured = event["structuredOutput"]
                    .as_object()
                    .map(|_| event["structuredOutput"].to_string());
                match event["stopReason"].as_str().unwrap_or("end_turn") {
                    "end_turn" => self.done = true,
                    reason => {
                        let said = truncate(self.answer.trim(), 300);
                        self.failed = Some(format!("Grok stopped ({reason}): {said}"));
                    }
                }
            }
            _ => {}
        }
    }

    async fn copilot(&mut self, event: &Value, events: &async_channel::Sender<AgentEvent>) {
        let data = &event["data"];
        match event["type"].as_str().unwrap_or_default() {
            "assistant.message_delta" => {
                self.saw_deltas = true;
                let piece = data["deltaContent"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string();
                self.text(&piece, events).await;
            }
            "assistant.message" => {
                let content = data["content"].as_str().unwrap_or_default();
                if self.saw_deltas {
                    // The deltas already streamed it; keep the whole text.
                    if !content.is_empty() {
                        self.answer = content.to_string();
                    }
                    self.saw_deltas = false;
                    self.break_next = true;
                } else {
                    self.message(content, events).await;
                }
                for request in data["toolRequests"].as_array().into_iter().flatten() {
                    let id = request["toolCallId"].as_str().unwrap_or_default();
                    let name = request["mcpToolName"]
                        .as_str()
                        .or_else(|| request["name"].as_str())
                        .unwrap_or_default();
                    self.started(id, name, request["arguments"].clone(), events)
                        .await;
                }
            }
            "tool.execution_complete" => {
                let id = data["toolCallId"].as_str().unwrap_or_default().to_string();
                let result = &data["result"]["content"];
                let output = match result.as_str() {
                    Some(text) => text.to_string(),
                    None => text_parts(result),
                };
                let ok = data["success"].as_bool().unwrap_or(false);
                self.finished(&id, ok, output, events).await;
            }
            "result" => {
                if event["exitCode"].as_i64().unwrap_or(0) == 0 {
                    self.done = true;
                } else {
                    self.failed = Some(format!("Copilot exited with code {}", event["exitCode"]));
                }
            }
            "session.error" | "error" => {
                self.last_error = data["message"]
                    .as_str()
                    .or_else(|| event["message"].as_str())
                    .map(str::to_string);
            }
            _ => {}
        }
    }

    async fn opencode(&mut self, event: &Value, events: &async_channel::Sender<AgentEvent>) {
        let part = &event["part"];
        match event["type"].as_str().unwrap_or_default() {
            "text" => {
                self.message(part["text"].as_str().unwrap_or_default(), events)
                    .await;
            }
            "tool_use" => {
                let called = part["tool"].as_str().unwrap_or_default();
                // OpenCode names MCP tools `<server>_<tool>`, with the
                // server name's dashes turned to underscores. Its own
                // tools, such as `skill`, are not the app's.
                let prefixes = [
                    format!("{SERVER_NAME}_"),
                    format!("{}_", SERVER_NAME.replace('-', "_")),
                ];
                let Some(name) = prefixes
                    .iter()
                    .find_map(|p| called.strip_prefix(p.as_str()))
                else {
                    return;
                };
                let id = part["callID"]
                    .as_str()
                    .or_else(|| part["id"].as_str())
                    .map(str::to_string)
                    .unwrap_or_else(|| self.next_id());
                let state = &part["state"];
                self.started(&id, name, state["input"].clone(), events)
                    .await;
                match state["status"].as_str().unwrap_or_default() {
                    "completed" => {
                        let output = state["output"].as_str().unwrap_or_default().to_string();
                        self.finished(&id, true, output, events).await;
                    }
                    "error" => {
                        let error = state["error"].as_str().unwrap_or("the tool failed");
                        self.finished(&id, false, error.to_string(), events).await;
                    }
                    _ => {}
                }
            }
            "step_finish" if part["reason"] == "stop" => self.done = true,
            "error" => {
                let error = &event["error"];
                self.failed = Some(
                    error["data"]["message"]
                        .as_str()
                        .or_else(|| error["message"].as_str())
                        .or_else(|| error["type"].as_str())
                        .unwrap_or("OpenCode reported an error")
                        .to_string(),
                );
            }
            _ => {}
        }
    }

    /// How the run ended: the answer, a reason it failed, or `None` when
    /// the CLI stopped without saying either.
    fn outcome(self, wants_json: bool) -> Option<Result<String, String>> {
        if let Some(failed) = self.failed {
            return Some(Err(failed));
        }
        if !self.done {
            return self.last_error.map(Err);
        }
        let answer = self.structured.unwrap_or(self.answer);
        let answer = if wants_json {
            strip_fence(&answer).to_string()
        } else {
            answer
        };
        if answer.trim().is_empty() {
            return Some(Err(format!(
                "{} finished without an answer",
                self.tool.name()
            )));
        }
        Some(Ok(answer))
    }
}

/// The text parts of an MCP result's `content`.
fn text_parts(content: &Value) -> String {
    content
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| p["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

/// The JSON inside a Markdown code fence, when the model wrapped it in one.
fn strip_fence(reply: &str) -> &str {
    let reply = reply.trim();
    reply
        .strip_prefix("```json")
        .or_else(|| reply.strip_prefix("```"))
        .and_then(|rest| rest.trim_end().strip_suffix("```"))
        .map_or(reply, str::trim)
}

/// Reads a CLI's model list from what its list command printed.
type ModelParser = fn(&str) -> Vec<Model>;

/// The models a CLI says it can run. Copilot lists none.
pub(crate) async fn list_models(tool: CliTool, command: &Path) -> Result<ModelList, AiError> {
    let (args, parse): (&[&str], ModelParser) = match tool {
        CliTool::Codex => (&["debug", "models"], codex_models),
        CliTool::Grok => (&["models"], grok_models),
        CliTool::OpenCode => (&["models"], opencode_models),
        CliTool::Copilot => {
            return Ok(ModelList::with_note(
                Vec::new(),
                "Copilot has no model list. Leave the field empty for its default, or type a model name.",
            ));
        }
    };
    let out = capture(command, args).await?;
    Ok(ModelList::new(parse(&out)))
}

fn codex_models(out: &str) -> Vec<Model> {
    let Ok(body) = serde_json::from_str::<Value>(out) else {
        return Vec::new();
    };
    body["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| m["visibility"] == "list")
        .filter_map(|m| {
            let slug = m["slug"].as_str()?;
            Some(Model::named(
                slug,
                m["display_name"].as_str().unwrap_or_default(),
            ))
        })
        .collect()
}

fn grok_models(out: &str) -> Vec<Model> {
    out.lines()
        .skip_while(|line| !line.starts_with("Available models"))
        .skip(1)
        .filter_map(|line| {
            let id = line
                .trim()
                .trim_start_matches(['*', '-'])
                .split_whitespace()
                .next()?;
            Some(Model::new(id))
        })
        .collect()
}

fn opencode_models(out: &str) -> Vec<Model> {
    out.lines()
        .map(str::trim)
        .filter(|line| line.contains('/') && !line.contains(' '))
        .map(Model::new)
        .collect()
}

/// Runs the CLI with `args` and returns what it printed, for the commands
/// that only read state.
async fn capture(command: &Path, args: &[&str]) -> Result<String, AiError> {
    let mut run = cli_command(command);
    run.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let child = spawn_when_free(&mut run)
        .await
        .map_err(|e| AiError::Other(format!("could not run {}: {e}", command.display())))?;
    let output = tokio::time::timeout(Duration::from_secs(20), child.wait_with_output())
        .await
        .map_err(|_| AiError::Other(format!("{} took too long", command.display())))?
        .map_err(|e| AiError::Other(format!("could not run {}: {e}", command.display())))?;
    if !output.status.success() {
        return Err(AiError::Other(format!(
            "{} {} failed",
            command.display(),
            args.join(" ")
        )));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Whether the CLI has a login. None of these reads or prints a token.
pub(crate) async fn signed_in(tool: CliTool, command: &Path) -> bool {
    let home = std::env::home_dir();
    match tool {
        CliTool::Codex => capture(command, &["login", "status"]).await.is_ok(),
        CliTool::Grok => {
            let dir = std::env::var_os("GROK_HOME")
                .map(PathBuf::from)
                .or_else(|| home.map(|h| h.join(".grok")));
            std::env::var_os("GROK_AUTH_PATH")
                .map(PathBuf::from)
                .or_else(|| dir.map(|d| d.join("auth.json")))
                .is_some_and(|p| p.is_file())
        }
        CliTool::Copilot => {
            let token = ["COPILOT_GITHUB_TOKEN", "GH_TOKEN", "GITHUB_TOKEN"]
                .iter()
                .any(|name| std::env::var(name).is_ok_and(|v| !v.trim().is_empty()));
            let root = std::env::var_os("COPILOT_HOME")
                .map(PathBuf::from)
                .or_else(|| home.map(|h| h.join(".copilot")));
            token
                || root
                    .and_then(|r| std::fs::read_to_string(r.join("config.json")).ok())
                    .is_some_and(|text| has_logged_in_user(&text))
        }
        CliTool::OpenCode => capture(command, &["auth", "list"])
            .await
            .is_ok_and(|out| out.contains("stored")),
    }
}

/// True when Copilot's config, which allows comments, lists a user.
fn has_logged_in_user(config: &str) -> bool {
    config
        .split_once("\"loggedInUsers\"")
        .and_then(|(_, rest)| rest.split_once('['))
        .is_some_and(|(_, rest)| !rest.trim_start().starts_with(']'))
}

/// Checks that the CLI runs and has a login.
pub(crate) async fn test(tool: CliTool, command: &Path) -> Result<String, AiError> {
    let version = version_output(command).await?;
    if !signed_in(tool, command).await {
        return Err(AiError::Other(format!(
            "{} is installed but not signed in. Run `{}` in a terminal.",
            tool.name(),
            tool.sign_in_hint()
        )));
    }
    Ok(match version.starts_with(|c: char| c.is_ascii_digit()) {
        true => format!("{} {version}", tool.name()),
        false => format!("{} is ready", tool.name()),
    })
}
