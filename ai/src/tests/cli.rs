//! The coding-agent CLIs, run as fake scripts that record their command
//! line, environment and working folder, then print a recorded stream. One
//! test per CLI pins the whole lockdown, so a change cannot quietly drop part
//! of it.

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;

use serde_json::{Value, json};

use super::{FakeHost, drain};
use crate::providers::{CliChat, Ctx, cli_plan, copilot_servers};
use crate::{AgentEvent, AiError, CliTool};

const FAKE_CLI: &str = r#"#!/bin/sh
dir="$(dirname "$0")"
n=$(ls "$dir" | grep -c '^argv-')
printf '%s\0' "$@" > "$dir/argv-$n"
env | grep -E '^(HOME|USERPROFILE|GROK_[A-Z_]*|XDG_CONFIG_HOME|OPENCODE_[A-Z_]*)=' | sort > "$dir/env-$n"
cat > "$dir/stdin-$n"
mkdir -p "$dir/cwd-$n"
find . -type f -exec cp --parents {} "$dir/cwd-$n" \;
cat "$dir/out-$n"
"#;

struct Fake {
    _dir: tempfile::TempDir,
    bin: std::path::PathBuf,
    script: std::path::PathBuf,
    work: std::path::PathBuf,
}

fn fake(outputs: &[&[Value]]) -> Fake {
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let script = bin.join("cli");
    std::fs::write(&script, FAKE_CLI).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    for (n, lines) in outputs.iter().enumerate() {
        let text: String = lines.iter().map(|m| format!("{m}\n")).collect();
        std::fs::write(bin.join(format!("out-{n}")), text).unwrap();
    }
    let work = dir.path().join("work");
    Fake {
        _dir: dir,
        bin,
        script,
        work,
    }
}

impl Fake {
    fn chat(&self, tool: CliTool, model: Option<&str>) -> CliChat {
        CliChat::new(
            tool,
            self.script.clone(),
            model.map(str::to_string),
            "You sort mail.".into(),
        )
        .with_paths(self.work.clone(), "/app/penguin-mail".into())
    }

    fn argv(&self, n: usize) -> Vec<String> {
        let raw = std::fs::read_to_string(self.bin.join(format!("argv-{n}"))).unwrap();
        raw.split_terminator('\0').map(str::to_string).collect()
    }

    fn env(&self, n: usize) -> String {
        std::fs::read_to_string(self.bin.join(format!("env-{n}"))).unwrap()
    }

    fn stdin(&self, n: usize) -> String {
        std::fs::read_to_string(self.bin.join(format!("stdin-{n}"))).unwrap()
    }

    fn file(&self, n: usize, name: &str) -> String {
        std::fs::read_to_string(self.bin.join(format!("cwd-{n}")).join(name)).unwrap()
    }
}

fn flag<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    let at = args.iter().position(|a| a == flag)?;
    args.get(at + 1).map(String::as_str)
}

/// Every value after each occurrence of `flag`.
fn flags<'a>(args: &'a [String], flag: &str) -> Vec<&'a str> {
    args.windows(2)
        .filter(|pair| pair[0] == flag)
        .map(|pair| pair[1].as_str())
        .collect()
}

async fn send(chat: &mut CliChat, text: &str) -> (Result<String, AiError>, Vec<AgentEvent>) {
    let (tx, rx) = async_channel::unbounded();
    let host = Arc::new(FakeHost::default());
    let result = chat.send(text.into(), host, &tx).await;
    (result, drain(&rx))
}

fn tool_events(id: &str, output: &str) -> [AgentEvent; 2] {
    [
        AgentEvent::ToolStarted {
            id: id.into(),
            name: "search_mail".into(),
            input: json!({"query": "x"}),
        },
        AgentEvent::ToolFinished {
            id: id.into(),
            name: "search_mail".into(),
            ok: true,
            preview: output.into(),
            output: output.into(),
        },
    ]
}

fn bridge_in(args: &str) {
    assert!(args.contains("penguin-mail"), "{args}");
    assert!(args.contains("--mcp-bridge"), "{args}");
}

#[tokio::test]
async fn codex_runs_read_only_with_every_other_tool_off() {
    let call = json!({"id": "i2", "type": "mcp_tool_call", "server": "penguin-mail",
        "tool": "search_mail", "arguments": {"query": "x"}, "result": null, "error": null,
        "status": "in_progress"});
    let done = json!({"id": "i2", "type": "mcp_tool_call", "server": "penguin-mail",
        "tool": "search_mail", "arguments": {"query": "x"}, "error": null, "status": "completed",
        "result": {"content": [{"type": "text", "text": "{\"hits\":2}"}]}});
    let first = [
        json!({"type": "thread.started", "thread_id": "t1"}),
        json!({"type": "item.completed", "item": {"id": "i1", "type": "agent_message", "text": "Looking."}}),
        json!({"type": "item.started", "item": call}),
        json!({"type": "item.completed", "item": done}),
        json!({"type": "item.completed", "item": {"id": "i3", "type": "agent_message", "text": "Two hits."}}),
        json!({"type": "turn.completed", "usage": {}}),
    ];
    let second = [json!({"type": "turn.failed", "error": {"message": "Usage limit reached"}})];
    let cli = fake(&[&first, &second]);
    let mut chat = cli.chat(CliTool::Codex, Some("gpt-6.2-sol"));
    let (result, events) = send(&mut chat, "-hello").await;
    assert_eq!(result.unwrap(), "Two hits.");
    let [started, finished] = tool_events("i2", "{\"hits\":2}");
    assert_eq!(
        events,
        vec![
            AgentEvent::Text("Looking.".into()),
            started,
            finished,
            AgentEvent::Text("\n\nTwo hits.".into()),
        ]
    );

    let args = cli.argv(0);
    assert_eq!(args[0], "exec");
    for plain in [
        "--json",
        "--ephemeral",
        "--skip-git-repo-check",
        "--ignore-user-config",
        "--ignore-rules",
    ] {
        assert!(args.contains(&plain.to_string()), "{plain} in {args:?}");
    }
    assert_eq!(flag(&args, "-s"), Some("read-only"));
    let settings = flags(&args, "-c");
    assert!(settings.contains(&"approval_policy=\"never\""));
    assert!(settings.contains(&"web_search=\"disabled\""));
    assert!(settings.contains(&"mcp_servers.penguin-mail.command=\"/app/penguin-mail\""));
    assert!(settings.contains(&"mcp_servers.penguin-mail.default_tools_approval_mode=\"approve\""));
    assert!(
        settings
            .iter()
            .any(|s| s.starts_with("mcp_servers.penguin-mail.args=[\"--mcp-bridge\","))
    );
    assert!(settings.iter().any(
        |s| s.starts_with("developer_instructions=\"You sort mail.\\n\\n")
            && s.contains("MCP tools of the server named penguin-mail")
    ));
    // The tools and features that reach past the bridge.
    let off = flags(&args, "--disable");
    for feature in [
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
    ] {
        assert!(off.contains(&feature), "{feature} stays on");
    }
    assert!(
        !off.contains(&"code_mode_host"),
        "every tool call needs the code-mode host"
    );
    for bad in [
        "--full-auto",
        "--yolo",
        "--dangerously-bypass-approvals-and-sandbox",
    ] {
        assert!(!args.contains(&bad.to_string()), "{bad}");
    }
    assert_eq!(flag(&args, "-m"), Some("gpt-6.2-sol"));
    assert_eq!(args.last().map(String::as_str), Some("-"));
    assert_eq!(cli.stdin(0), "-hello");

    // The next turn starts a new session and carries the chat as text.
    let (result, _) = send(&mut chat, "again").await;
    assert!(matches!(result, Err(AiError::Api(ref m)) if m == "Usage limit reached"));
    assert!(cli.stdin(1).contains("Previous conversation as JSON"));
    assert!(cli.stdin(1).contains("Two hits."));
    // What the tool returned goes along, so a follow-up can point at it.
    assert!(cli.stdin(1).contains("search_mail"));
    assert!(cli.stdin(1).contains("hits"));
}

#[tokio::test]
async fn codex_takes_the_answer_schema_as_a_file() {
    let out = [
        json!({"type": "item.completed", "item": {"id": "i1", "type": "agent_message", "text": "{\"a\":1}"}}),
        json!({"type": "turn.completed", "usage": {}}),
    ];
    let cli = fake(&[&out]);
    let mut chat = cli.chat(CliTool::Codex, None);
    chat.format = Some(json!({"type": "object"}));
    let (result, _) = send(&mut chat, "read").await;
    assert_eq!(result.unwrap(), "{\"a\":1}");
    let args = cli.argv(0);
    assert!(
        flag(&args, "--output-schema")
            .unwrap()
            .ends_with("schema.json")
    );
    assert_eq!(cli.file(0, "schema.json"), "{\"type\":\"object\"}");
    assert!(!cli.stdin(0).contains("JSON schema of the answer"));
    assert!(!args.contains(&"-m".to_string()));
}

#[tokio::test]
async fn grok_runs_in_an_empty_home_with_only_the_bridge_tools() {
    let out = [
        json!({"type": "text", "data": "Checking."}),
        json!({"type": "tool_call", "toolCallId": "c0", "toolName": "search_tool",
            "rawInput": {"query": "mail"}}),
        json!({"type": "tool_call_update", "toolCallId": "c0", "status": "completed"}),
        json!({"type": "tool_call", "toolCallId": "c1", "toolName": "use_tool",
            "rawInput": {"tool_name": "penguin-mail__search_mail", "tool_input": {"query": "x"}}}),
        json!({"type": "tool_call_update", "toolCallId": "c1", "status": "completed",
            "rawOutput": {"type": "MCP", "tool_name": "search_mail", "server_name": "penguin-mail",
                "output": {"OkayOutput": "{\"hits\":2}"}}}),
        json!({"type": "text", "data": "Two "}),
        json!({"type": "text", "data": "hits."}),
        json!({"type": "end", "stopReason": "end_turn", "sessionId": "s1"}),
    ];
    let denied = [json!({"type": "end", "stopReason": "cancelled", "sessionId": "s2"})];
    let cli = fake(&[&out, &denied]);
    let mut chat = cli.chat(CliTool::Grok, Some("grok-4.7"));
    let (result, events) = send(&mut chat, "hi").await;
    assert_eq!(result.unwrap(), "Two hits.");
    let [started, finished] = tool_events("c1", "{\"hits\":2}");
    assert_eq!(
        events,
        vec![
            AgentEvent::Text("Checking.".into()),
            started,
            finished,
            AgentEvent::Text("\n\nTwo ".into()),
            AgentEvent::Text("hits.".into()),
        ]
    );

    let args = cli.argv(0);
    assert_eq!(args[0], "-p");
    assert_eq!(flag(&args, "--output-format"), Some("streaming-json"));
    for plain in ["--no-memory", "--no-subagents", "--disable-web-search"] {
        assert!(args.contains(&plain.to_string()), "{plain}");
    }
    assert_eq!(flag(&args, "--tools"), Some("search_tool,use_tool"));
    assert_eq!(flag(&args, "--allow"), Some("MCPTool(penguin-mail__*)"));
    assert_eq!(flag(&args, "-m"), Some("grok-4.7"));
    assert!(
        !args
            .iter()
            .any(|a| a.contains("dontAsk") || a.contains("permission")),
        "the default permission mode, with an explicit allow"
    );
    // A home with nothing in it hides Claude Code's and Cursor's setup.
    let env = cli.env(0);
    let home = env.lines().find_map(|l| l.strip_prefix("HOME=")).unwrap();
    assert!(home.ends_with("/home"), "{env}");
    assert!(env.contains("USERPROFILE="), "{env}");
    assert!(env.contains("GROK_HOME="), "{env}");
    assert!(env.contains("GROK_AUTH_PATH="), "{env}");
    assert!(!env.contains("GROK_AUTH_PATH=\n"));
    let agent = cli.file(0, "agent.md");
    assert!(agent.contains("mcpServers:\n  - penguin-mail:"), "{agent}");
    assert!(agent.contains("command: \"/app/penguin-mail\""), "{agent}");
    assert!(agent.contains("\"--mcp-bridge\""), "{agent}");
    assert!(agent.ends_with("You sort mail.\n"), "{agent}");
    assert!(flag(&args, "--agent").unwrap().ends_with("agent.md"));
    assert_eq!(cli.stdin(0), "hi");

    // A run the permission rules cancelled is an error, not an answer.
    let (result, _) = send(&mut chat, "again").await;
    assert!(
        matches!(result, Err(AiError::Api(ref m)) if m.contains("cancelled")),
        "{result:?}"
    );
}

#[tokio::test]
async fn grok_answers_with_its_structured_output_not_the_placeholder_text() {
    let out = [
        json!({"type": "text", "data": "{\"a\":0}"}),
        json!({"type": "tool_call", "toolCallId": "c1", "toolName": "use_tool",
            "rawInput": {"tool_name": "penguin-mail__search_mail", "tool_input": {}}}),
        json!({"type": "end", "stopReason": "end_turn", "structuredOutput": {"a": 1}}),
    ];
    let cli = fake(&[&out]);
    let mut chat = cli.chat(CliTool::Grok, None);
    chat.format = Some(json!({"type": "object"}));
    let (result, _) = send(&mut chat, "read").await;
    assert_eq!(result.unwrap(), "{\"a\":1}");
    assert_eq!(
        flag(&cli.argv(0), "--json-schema"),
        Some("{\"type\":\"object\"}")
    );
}

#[tokio::test]
async fn copilot_sees_only_the_bridge_and_none_of_the_users_servers() {
    let out = [
        json!({"type": "assistant.message", "data": {"content": "", "toolRequests": [
            {"toolCallId": "t1", "name": "penguin-mail-search_mail", "arguments": {"query": "x"},
             "mcpServerName": "penguin-mail", "mcpToolName": "search_mail"}]}}),
        json!({"type": "tool.execution_start", "data": {"toolCallId": "t1"}}),
        json!({"type": "tool.execution_complete", "data": {"toolCallId": "t1", "success": true,
            "result": {"content": "{\"hits\":2}"}}}),
        json!({"type": "assistant.message_delta", "data": {"deltaContent": "Two "}}),
        json!({"type": "assistant.message_delta", "data": {"deltaContent": "hits."}}),
        json!({"type": "assistant.message", "data": {"content": "Two hits.", "toolRequests": []}}),
        json!({"type": "result", "sessionId": "s1", "exitCode": 0}),
    ];
    let cli = fake(&[&out]);
    let mut chat = cli.chat(CliTool::Copilot, None);
    let (result, events) = send(&mut chat, "-hi").await;
    assert_eq!(result.unwrap(), "Two hits.");
    let [started, finished] = tool_events("t1", "{\"hits\":2}");
    assert_eq!(
        events,
        vec![
            started,
            finished,
            AgentEvent::Text("Two ".into()),
            AgentEvent::Text("hits.".into()),
        ]
    );

    let args = cli.argv(0);
    assert_eq!(&args[..2], ["-p", "-hi"]);
    assert_eq!(flag(&args, "--output-format"), Some("json"));
    for plain in [
        "--no-auto-update",
        "--no-ask-user",
        "--no-custom-instructions",
        "--disable-builtin-mcps",
    ] {
        assert!(args.contains(&plain.to_string()), "{plain}");
    }
    assert_eq!(flag(&args, "--available-tools"), Some("penguin-mail"));
    assert_eq!(flag(&args, "--allow-tool"), Some("penguin-mail"));
    assert_eq!(flag(&args, "--agent"), Some("penguin"));
    assert!(!args.contains(&"--allow-all-tools".to_string()));
    assert!(!args.contains(&"--yolo".to_string()));
    let config: Value =
        serde_json::from_str(flag(&args, "--additional-mcp-config").unwrap()).unwrap();
    let server = &config["mcpServers"]["penguin-mail"];
    assert_eq!(server["command"], json!("/app/penguin-mail"));
    assert_eq!(server["args"][0], json!("--mcp-bridge"));
    let agent = cli.file(0, ".github/agents/penguin.agent.md");
    assert!(agent.contains("tools: [\"penguin-mail/*\"]"), "{agent}");
    assert!(agent.ends_with("You sort mail.\n"), "{agent}");
}

#[test]
fn copilot_servers_of_the_user_are_disabled_by_name() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path().join(".copilot");
    std::fs::create_dir_all(root.join("installed-plugins/work/iq")).unwrap();
    std::fs::write(
        root.join("mcp-config.json"),
        r#"{"mcpServers":{"sonar":{"type":"http"},"penguin-mail":{}}}"#,
    )
    .unwrap();
    std::fs::write(
        root.join("installed-plugins/work/iq/.mcp.json"),
        r#"{"mcpServers":{"workiq":{}}}"#,
    )
    .unwrap();
    let found = copilot_servers(Some(home.path()));
    assert_eq!(found, ["sonar", "workiq"], "the app's own name is not one");
    let plan = cli_plan(
        CliTool::Copilot,
        &Ctx {
            bridge_command: Path::new("/app/penguin-mail"),
            socket: Path::new("/run/s"),
            run_dir: Path::new("/run"),
            system_prompt: "",
            model: None,
            format: None,
            input: "hi",
            other_servers: &found,
            home: Some(home.path()),
        },
    );
    let args: Vec<String> = plan
        .args
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    assert_eq!(flags(&args, "--disable-mcp-server"), ["sonar", "workiq"]);
}

#[tokio::test]
async fn opencode_denies_everything_but_the_bridge_in_a_private_config() {
    let out = [
        json!({"type": "step_start", "sessionID": "ses_1", "part": {"type": "step-start"}}),
        json!({"type": "tool_use", "part": {"type": "tool", "tool": "skill", "callID": "k0",
            "state": {"status": "error", "input": {}, "error": "Unable to load skill"}}}),
        json!({"type": "tool_use", "part": {"type": "tool", "tool": "penguin-mail_search_mail",
            "callID": "k1", "state": {"status": "completed", "input": {"query": "x"},
            "output": "{\"hits\":2}"}}}),
        json!({"type": "text", "part": {"type": "text", "text": "Two hits."}}),
        json!({"type": "step_finish", "part": {"type": "step-finish", "reason": "stop"}}),
    ];
    let cli = fake(&[&out]);
    let mut chat = cli.chat(CliTool::OpenCode, Some("openai/gpt-5.6-luna"));
    let (result, events) = send(&mut chat, "hi").await;
    assert_eq!(result.unwrap(), "Two hits.");
    let [started, finished] = tool_events("k1", "{\"hits\":2}");
    assert_eq!(
        events,
        vec![started, finished, AgentEvent::Text("Two hits.".into())]
    );

    let args = cli.argv(0);
    assert_eq!(args[0], "run");
    assert!(args.contains(&"--standalone".to_string()));
    assert!(
        !args.contains(&"--auto".to_string()),
        "--auto approves everything"
    );
    assert_eq!(flag(&args, "--format"), Some("json"));
    assert_eq!(flag(&args, "--agent"), Some("penguin"));
    assert_eq!(flag(&args, "-m"), Some("openai/gpt-5.6-luna"));
    assert_eq!(&args[args.len() - 2..], ["--", "hi"]);
    let env = cli.env(0);
    // The login lives in the data folder, so only the config folder moves.
    assert!(env.contains("XDG_CONFIG_HOME="), "{env}");
    assert!(!env.contains("XDG_DATA_HOME"), "{env}");
    for var in [
        "OPENCODE_DISABLE_CLAUDE_CODE=1",
        "OPENCODE_DISABLE_PROJECT_CONFIG=1",
        "OPENCODE_DISABLE_AUTOUPDATE=1",
    ] {
        assert!(env.contains(var), "{var} in {env}");
    }
    // `env | grep` in the fake skips the long variable, so read it from the plan.
    let plan = cli_plan(
        CliTool::OpenCode,
        &Ctx {
            bridge_command: Path::new("/app/penguin-mail"),
            socket: Path::new("/run/s"),
            run_dir: Path::new("/run"),
            system_prompt: "You sort mail.",
            model: None,
            format: None,
            input: "hi",
            other_servers: &[],
            home: None,
        },
    );
    let config = plan
        .envs
        .iter()
        .find(|(k, _)| k == "OPENCODE_CONFIG_CONTENT")
        .map(|(_, v)| v.to_string_lossy().into_owned())
        .unwrap();
    let config: Value = serde_json::from_str(&config).unwrap();
    let rules = &config["agents"]["penguin"]["permissions"];
    assert_eq!(
        rules[0],
        json!({"action": "*", "resource": "*", "effect": "deny"})
    );
    assert_eq!(
        rules[1],
        json!({"action": "penguin-mail_*", "resource": "*", "effect": "allow"})
    );
    assert_eq!(rules.as_array().unwrap().len(), 2);
    assert_eq!(
        config["agents"]["penguin"]["system"],
        json!("You sort mail.")
    );
    let server = &config["mcp"]["servers"]["penguin-mail"];
    assert_eq!(server["command"][0], json!("/app/penguin-mail"));
    assert_eq!(server["command"][1], json!("--mcp-bridge"));
    bridge_in(&config.to_string());
}

#[tokio::test]
async fn a_cli_that_has_no_schema_option_gets_the_schema_in_the_prompt_and_loses_the_fence() {
    let out = [
        json!({"type": "text", "part": {"type": "text", "text": "```json\n{\"a\":1}\n```"}}),
        json!({"type": "step_finish", "part": {"reason": "stop"}}),
    ];
    let cli = fake(&[&out]);
    let mut chat = cli.chat(CliTool::OpenCode, Some("openai/x"));
    chat.format = Some(json!({"type": "object"}));
    let (result, _) = send(&mut chat, "read").await;
    assert_eq!(result.unwrap(), "{\"a\":1}");
    let args = cli.argv(0);
    let message = args.last().unwrap();
    assert!(message.contains("The JSON schema of the answer: {\"type\":\"object\"}"));
}

#[tokio::test]
async fn a_cli_that_stops_without_saying_why_reports_what_it_printed_to_stderr() {
    let cli = fake(&[&[]]);
    let mut chat = cli.chat(CliTool::Copilot, None);
    let (result, _) = send(&mut chat, "hi").await;
    assert!(
        matches!(result, Err(AiError::Other(ref m)) if m.contains("Copilot stopped without an answer")),
        "{result:?}"
    );
}

#[tokio::test]
async fn the_chat_handed_to_a_new_session_stays_inside_the_argument_limit() {
    let reply = "word ".repeat(4_000);
    let out = [
        json!({"type": "item.completed", "item": {"id": "i", "type": "agent_message", "text": reply}}),
        json!({"type": "turn.completed"}),
    ];
    let cli = fake(&[&out, &out, &out, &out, &out, &out, &out, &out]);
    let mut chat = cli.chat(CliTool::Codex, None);
    for turn in 0..8 {
        let (result, _) = send(&mut chat, &format!("question {turn}")).await;
        result.unwrap();
    }
    let last = cli.stdin(7);
    assert!(last.len() < 70_000, "{}", last.len());
    assert!(last.contains("question 7"));
}

#[test]
fn each_cli_names_who_gets_the_mail() {
    assert_eq!(CliTool::Codex.destination(None), "OpenAI");
    assert_eq!(
        CliTool::OpenCode.destination(Some("openai/gpt-5.6-luna")),
        "OpenAI"
    );
    assert_eq!(
        CliTool::OpenCode.destination(Some("lmstudio/qwen")),
        "lmstudio"
    );
}
