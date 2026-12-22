#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
#[cfg(unix)]
use std::path::Path;
#[cfg(unix)]
use std::sync::Arc;

use serde_json::{Value, json};

#[cfg(unix)]
use super::{FakeHost, drain};
#[cfg(unix)]
use crate::providers::ClaudeCodeChat;
#[cfg(unix)]
use crate::{AgentEvent, AiError};

/// A stand-in `claude` that records its argv (NUL-separated), its thinking
/// variables and stdin for
/// run N, then prints the canned stream-json in `out-N`.
#[cfg(unix)]
const FAKE_CLAUDE: &str = r#"#!/bin/sh
dir="$(dirname "$0")"
n=$(ls "$dir" | grep -c '^argv-')
printf '%s\0' "$@" > "$dir/argv-$n"
printf '%s/%s' "${MAX_THINKING_TOKENS-unset}" "${CLAUDE_CODE_EFFORT_LEVEL-unset}" > "$dir/env-$n"
cat > "$dir/stdin-$n"
cat "$dir/out-$n"
"#;

#[cfg(unix)]
fn write_script(dir: &Path) -> std::path::PathBuf {
    let path = dir.join("claude");
    std::fs::write(&path, FAKE_CLAUDE).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path
}

#[cfg(unix)]
fn lines(messages: &[Value]) -> String {
    messages.iter().map(|m| format!("{m}\n")).collect()
}

#[cfg(unix)]
fn argv(dir: &Path, n: usize) -> Vec<String> {
    let raw = std::fs::read_to_string(dir.join(format!("argv-{n}"))).unwrap();
    raw.split('\0').map(str::to_string).collect::<Vec<_>>()[..raw.matches('\0').count()].to_vec()
}

/// The value after `flag`.
#[cfg(unix)]
fn flag<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    let at = args.iter().position(|a| a == flag)?;
    args.get(at + 1).map(String::as_str)
}

#[tokio::test]
#[cfg(unix)]
async fn runs_claude_headless_and_maps_its_stream() {
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let script = write_script(&bin);
    std::fs::write(
        bin.join("out-0"),
        lines(&[
            json!({"type": "system", "subtype": "init", "session_id": "sess-1",
                "tools": ["mcp__penguin-mail__search_mail"], "mcp_servers": [{"name": "penguin-mail", "status": "connected"}]}),
            // Recorded from `claude -p --output-format stream-json`: a
            // thinking block comes whole, with its signature.
            json!({"type": "assistant", "session_id": "sess-1", "message": {"role": "assistant", "content": [
                {"type": "thinking", "thinking": "The user wants x.", "signature": "EqoBCkgIBxAB"},
            ]}}),
            json!({"type": "assistant", "session_id": "sess-1", "message": {"role": "assistant", "content": [
                {"type": "thinking", "thinking": "", "signature": "EqoBCkgIBxAC"},
                {"type": "text", "text": "Looking."},
                {"type": "tool_use", "id": "tu_1", "name": "mcp__penguin-mail__search_mail", "input": {"query": "x"}},
            ]}}),
            json!({"type": "user", "session_id": "sess-1", "message": {"role": "user", "content": [
                {"type": "tool_result", "tool_use_id": "tu_1", "content": [{"type": "text", "text": "{\"hits\":2}"}]},
            ]}}),
            json!({"type": "assistant", "session_id": "sess-1", "message": {"role": "assistant", "content": [
                {"type": "text", "text": "Two hits."},
            ]}}),
            json!({"type": "result", "subtype": "success", "is_error": false, "session_id": "sess-1",
                "result": "Two hits."}),
        ]),
    )
    .unwrap();
    std::fs::write(
        bin.join("out-1"),
        lines(&[
            json!({"type": "result", "subtype": "success", "is_error": true,
            "session_id": "sess-1", "result": "Usage limit reached"}),
        ]),
    )
    .unwrap();

    let work = dir.path().join("work");
    let bridge_command = dir.path().join("penguin-mail");
    let mut chat = ClaudeCodeChat::new(script, Some("sonnet".into()), "You sort mail.".into())
        .with_paths(work.clone(), bridge_command.clone());
    let (tx, rx) = async_channel::unbounded();
    let host = Arc::new(FakeHost::default());

    let reply = chat.send("-hello".into(), host.clone(), &tx).await.unwrap();
    assert_eq!(reply, "Two hits.");
    assert_eq!(
        drain(&rx),
        vec![
            AgentEvent::Thinking("The user wants x.".into()),
            AgentEvent::Text("Looking.".into()),
            AgentEvent::ToolStarted {
                id: "tu_1".into(),
                name: "search_mail".into(),
                input: json!({"query": "x"}),
            },
            AgentEvent::ToolFinished {
                id: "tu_1".into(),
                name: "search_mail".into(),
                ok: true,
                preview: "{\"hits\":2}".into(),
                output: "{\"hits\":2}".into(),
            },
            AgentEvent::Text("\n\nTwo hits.".into()),
        ]
    );

    let args = argv(&bin, 0);
    assert_eq!(args[0], "-p");
    assert_eq!(flag(&args, "--output-format"), Some("stream-json"));
    assert!(args.contains(&"--verbose".to_string()));
    assert!(args.contains(&"--strict-mcp-config".to_string()));
    assert_eq!(flag(&args, "--tools"), Some(""));
    assert_eq!(flag(&args, "--allowedTools"), Some("mcp__penguin-mail"));
    assert_eq!(flag(&args, "--permission-mode"), Some("dontAsk"));
    assert_eq!(flag(&args, "--system-prompt"), Some("You sort mail."));
    assert_eq!(flag(&args, "--model"), Some("sonnet"));
    assert_eq!(flag(&args, "--resume"), None);
    assert!(
        !args.contains(&"-hello".to_string()),
        "the prompt goes on stdin"
    );
    assert_eq!(
        std::fs::read_to_string(bin.join("stdin-0")).unwrap(),
        "-hello"
    );

    let config: Value = serde_json::from_str(flag(&args, "--mcp-config").unwrap()).unwrap();
    let server = &config["mcpServers"]["penguin-mail"];
    assert_eq!(server["type"], json!("stdio"));
    assert_eq!(server["command"], json!(bridge_command));
    assert_eq!(server["args"][0], json!("--mcp-bridge"));
    let socket = Path::new(server["args"][1].as_str().unwrap());
    assert!(socket.starts_with(&work));
    assert!(!socket.exists(), "the bridge closes when the turn ends");

    // The second turn resumes the session, and an error result fails the send.
    let err = chat.send("again".into(), host, &tx).await.unwrap_err();
    assert!(
        matches!(err, AiError::Api(ref m) if m == "Usage limit reached"),
        "{err}"
    );
    assert_eq!(flag(&argv(&bin, 1), "--resume"), Some("sess-1"));
}

#[tokio::test]
#[cfg(unix)]
async fn web_search_turns_on_claude_codes_own_search_and_never_its_fetch() {
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let script = write_script(&bin);
    let result = lines(&[json!({"type": "result", "subtype": "success",
        "is_error": false, "result": "Done.", "session_id": "sess-web"})]);
    std::fs::write(bin.join("out-0"), &result).unwrap();
    std::fs::write(bin.join("out-1"), &result).unwrap();
    let mut chat = ClaudeCodeChat::new(script, None, String::new())
        .with_paths(dir.path().join("work"), dir.path().join("bridge"));
    chat.web = true;
    let host = Arc::new(FakeHost::default());
    let (tx, _rx) = async_channel::unbounded();
    chat.send("news?".into(), host.clone(), &tx).await.unwrap();
    let args = argv(&bin, 0);
    assert_eq!(flag(&args, "--tools"), Some("WebSearch"));
    assert_eq!(
        flag(&args, "--allowedTools"),
        Some("mcp__penguin-mail,WebSearch")
    );
    // Turned off, the next run has no built-in tools again.
    chat.web = false;
    chat.send("again".into(), host, &tx).await.unwrap();
    let args = argv(&bin, 1);
    assert_eq!(flag(&args, "--tools"), Some(""));
    assert_eq!(flag(&args, "--allowedTools"), Some("mcp__penguin-mail"));
}

#[tokio::test]
#[cfg(unix)]
async fn passes_the_answer_schema_to_claude_code() {
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let script = write_script(&bin);
    let result = lines(&[json!({"type": "result", "subtype": "success",
        "is_error": false, "result": "{\"bookings\":[]}", "session_id": "sess-f"})]);
    std::fs::write(bin.join("out-0"), &result).unwrap();
    let mut chat = ClaudeCodeChat::new(script, None, String::new())
        .with_paths(dir.path().join("work"), dir.path().join("bridge"));
    let schema = json!({"type": "object", "required": ["bookings"]});
    chat.format = Some(schema.clone());
    let (tx, _rx) = async_channel::unbounded();
    let reply = chat
        .send("read".into(), Arc::new(FakeHost::default()), &tx)
        .await
        .unwrap();
    assert_eq!(reply, "{\"bookings\":[]}");
    let passed: Value =
        serde_json::from_str(flag(&argv(&bin, 0), "--json-schema").unwrap()).unwrap();
    assert_eq!(passed, schema);
}

#[tokio::test]
#[cfg(unix)]
async fn turns_thinking_off_unless_the_conversation_allows_it() {
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join("bin");
    std::fs::create_dir(&bin).unwrap();
    let script = write_script(&bin);
    let result = lines(&[json!({"type": "result", "subtype": "success",
        "is_error": false, "result": "ok", "session_id": "sess-t"})]);
    std::fs::write(bin.join("out-0"), &result).unwrap();
    std::fs::write(bin.join("out-1"), &result).unwrap();
    let mut chat = ClaudeCodeChat::new(script, None, String::new())
        .with_paths(dir.path().join("work"), dir.path().join("bridge"));
    let (tx, _rx) = async_channel::unbounded();
    chat.send("one".into(), Arc::new(FakeHost::default()), &tx)
        .await
        .unwrap();
    let env = |n| std::fs::read_to_string(bin.join(format!("env-{n}"))).unwrap();
    assert_eq!(env(0), "0/low");
    chat.think = true;
    chat.send("two".into(), Arc::new(FakeHost::default()), &tx)
        .await
        .unwrap();
    let inherited = |name| std::env::var(name).unwrap_or_else(|_| "unset".into());
    assert_eq!(
        env(1),
        format!(
            "{}/{}",
            inherited("MAX_THINKING_TOKENS"),
            inherited("CLAUDE_CODE_EFFORT_LEVEL")
        )
    );
}

#[tokio::test]
#[cfg(unix)]
async fn reports_a_crash_with_its_stderr() {
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("claude");
    std::fs::write(&script, "#!/bin/sh\necho 'not logged in' >&2\nexit 1\n").unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut chat = ClaudeCodeChat::new(script, None, String::new())
        .with_paths(dir.path().join("work"), dir.path().join("bridge"));
    let (tx, _rx) = async_channel::unbounded();
    let err = chat
        .send("hi".into(), Arc::new(FakeHost::default()), &tx)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("not logged in"), "{err}");
}

/// Trimmed from the catalog the installed CLI wrote to
/// `~/.claude/cache/model-catalog/…-cc.json`, keeping the fields the picker
/// reads.
fn recorded_catalog() -> Value {
    json!({
        "version": 2,
        "catalog": {
            "surface": "cc",
            "config": {
                "id": "cc",
                "models": [
                    {"id": "claude-opus-5", "name": "Opus 5", "short_name": "Opus",
                     "description": "For complex tasks", "section": "main"},
                    {"id": "claude-fable-5-1", "name": "Fable 5.1", "short_name": "Fable",
                     "description": "For your toughest challenges", "section": "main",
                     "min_claude_code_version": "2.1.251"},
                    {"id": "claude-sonnet-5", "name": "Sonnet 5", "short_name": "Sonnet",
                     "description": "Most efficient for everyday tasks", "section": "main"},
                    {"id": "claude-haiku-4-5-20251001", "name": "Haiku 4.5",
                     "short_name": "Haiku", "description": "Fastest for quick answers",
                     "section": "main"}
                ]
            }
        }
    })
}

#[test]
fn reads_the_aliases_and_versions_from_the_cached_catalog() {
    let models = crate::providers::catalog_models(&recorded_catalog(), Some("2.1.278"));
    let listed: Vec<(&str, &str, bool)> = models
        .iter()
        .map(|m| (m.id.as_str(), m.name.as_str(), m.alias))
        .collect();
    assert_eq!(
        listed,
        vec![
            ("opus", "Opus, newest version (now Opus 5)", true),
            ("fable", "Fable, newest version (now Fable 5.1)", true),
            ("sonnet", "Sonnet, newest version (now Sonnet 5)", true),
            ("haiku", "Haiku, newest version (now Haiku 4.5)", true),
            ("claude-opus-5", "Opus 5", false),
            ("claude-fable-5-1", "Fable 5.1", false),
            ("claude-sonnet-5", "Sonnet 5", false),
            ("claude-haiku-4-5-20251001", "Haiku 4.5", false),
        ]
    );
}

#[test]
fn leaves_out_a_model_the_installed_cli_is_too_old_for() {
    let models = crate::providers::catalog_models(&recorded_catalog(), Some("2.1.100"));
    assert!(!models.iter().any(|m| m.id.contains("fable")), "{models:?}");
    assert!(models.iter().any(|m| m.id == "claude-opus-5"), "{models:?}");
    // Without a version to compare against, every model stays.
    let all = crate::providers::catalog_models(&recorded_catalog(), None);
    assert_eq!(all.len(), 8);
}

#[test]
fn a_catalog_with_no_models_lists_nothing() {
    assert!(crate::providers::catalog_models(&json!({}), Some("2.1.278")).is_empty());
}

#[tokio::test]
#[cfg(unix)]
async fn changing_the_system_prompt_resumes_the_same_session() {
    let dir = tempfile::tempdir().unwrap();
    let script = write_script(dir.path());
    for n in 0..2 {
        std::fs::write(
            dir.path().join(format!("out-{n}")),
            lines(&[
                json!({"type": "result", "subtype": "success", "is_error": false,
                   "session_id": "same-chat", "result": "A summary."}),
            ]),
        )
        .unwrap();
    }
    let state = ClaudeCodeChat::new(script, None, "Answer in Russian.".into())
        .with_paths(dir.path().join("work"), dir.path().join("penguin-mail"));
    let mut chat = crate::Conversation {
        inner: crate::providers::State::ClaudeCode(state),
        thinking: false,
        format: None,
        web: false,
        rounds: crate::DEFAULT_ROUNDS,
    };
    let (events, _) = async_channel::unbounded();
    chat.send(
        "Summarize this conversation".into(),
        Arc::new(crate::NoTools),
        events.clone(),
    )
    .await
    .unwrap();
    chat.set_system_prompt("Answer in Czech.".into());
    chat.send("Make it shorter".into(), Arc::new(crate::NoTools), events)
        .await
        .unwrap();
    assert_eq!(
        flag(&argv(dir.path(), 0), "--system-prompt"),
        Some("Answer in Russian.")
    );
    assert_eq!(
        flag(&argv(dir.path(), 1), "--system-prompt"),
        Some("Answer in Czech.")
    );
    assert_eq!(flag(&argv(dir.path(), 1), "--resume"), Some("same-chat"));
}

#[tokio::test]
#[cfg(unix)]
async fn changing_the_model_resumes_the_session_and_can_hand_it_to_another_provider() {
    let dir = tempfile::tempdir().unwrap();
    let script = write_script(dir.path());
    for n in 0..2 {
        std::fs::write(dir.path().join(format!("out-{n}")), lines(&[
            json!({"type":"result","is_error":false,"session_id":"kept-session","result":"Invoice 2291."}),
        ])).unwrap();
    }
    let state = ClaudeCodeChat::new(
        script.clone(),
        Some("sonnet".into()),
        "You sort mail.".into(),
    )
    .with_paths(dir.path().join("work"), dir.path().join("penguin-mail"));
    let mut chat = crate::Conversation {
        inner: crate::providers::State::ClaudeCode(state),
        thinking: false,
        format: None,
        web: false,
        rounds: crate::DEFAULT_ROUNDS,
    };
    let (events, _) = async_channel::unbounded();
    chat.send(
        "Find my invoice".into(),
        Arc::new(crate::NoTools),
        events.clone(),
    )
    .await
    .unwrap();
    chat.set_provider(crate::ProviderConfig::ClaudeCode {
        command: script,
        model: Some("haiku".into()),
    });
    chat.send("Make it shorter".into(), Arc::new(crate::NoTools), events)
        .await
        .unwrap();
    assert_eq!(flag(&argv(dir.path(), 1), "--model"), Some("haiku"));
    assert_eq!(flag(&argv(dir.path(), 1), "--resume"), Some("kept-session"));

    let server = wiremock::MockServer::start().await;
    wiremock::Mock::given(wiremock::matchers::method("POST"))
        .respond_with(wiremock::ResponseTemplate::new(200).set_body_string(
            "data: {\"choices\":[{\"delta\":{\"content\":\"Still 2291.\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n",
        ))
        .mount(&server)
        .await;
    chat.set_provider(crate::ProviderConfig::OpenAiCompatible {
        base_url: server.uri(),
        api_key: None,
        model: "local".into(),
    });
    let (events, _) = async_channel::unbounded();
    chat.send("Which invoice?".into(), Arc::new(crate::NoTools), events)
        .await
        .unwrap();
    let requests = server.received_requests().await.unwrap();
    let request: Value = requests[0].body_json().unwrap();
    assert_eq!(request["messages"][1]["content"], "Find my invoice");
    assert_eq!(request["messages"][2]["content"], "Invoice 2291.");
    assert_eq!(request["messages"][3]["content"], "Make it shorter");
    assert_eq!(request["messages"][5]["content"], "Which invoice?");
}

#[tokio::test]
#[cfg(unix)]
async fn moving_to_claude_code_passes_the_previous_conversation_once() {
    let server = wiremock::MockServer::start().await;
    wiremock::Mock::given(wiremock::matchers::method("POST"))
        .respond_with(wiremock::ResponseTemplate::new(200).set_body_string(
            "data: {\"choices\":[{\"delta\":{\"content\":\"Invoice 2291.\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n",
        ))
        .mount(&server)
        .await;
    let mut chat = crate::Conversation::new(
        crate::ProviderConfig::OpenAiCompatible {
            base_url: server.uri(),
            api_key: None,
            model: "local".into(),
        },
        "You sort mail.".into(),
    );
    let (events, _) = async_channel::unbounded();
    chat.send(
        "Find my invoice".into(),
        Arc::new(crate::NoTools),
        events.clone(),
    )
    .await
    .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let script = write_script(dir.path());
    for n in 0..2 {
        std::fs::write(dir.path().join(format!("out-{n}")), lines(&[
            json!({"type":"result","is_error":false,"session_id":"new-session","result":"Still 2291."}),
        ])).unwrap();
    }
    chat.set_provider(crate::ProviderConfig::ClaudeCode {
        command: script,
        model: Some("haiku".into()),
    });
    if let crate::providers::State::ClaudeCode(state) = &mut chat.inner {
        state.set_test_paths(dir.path().join("work"), dir.path().join("penguin-mail"));
    }
    chat.send(
        "Which invoice?".into(),
        Arc::new(crate::NoTools),
        events.clone(),
    )
    .await
    .unwrap();
    let input = std::fs::read_to_string(dir.path().join("stdin-0")).unwrap();
    assert!(input.contains("Find my invoice") && input.contains("Invoice 2291."));
    assert!(input.ends_with("Current question:\nWhich invoice?"));
    assert_eq!(flag(&argv(dir.path(), 0), "--resume"), None);
    chat.send("Thank you".into(), Arc::new(crate::NoTools), events)
        .await
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(dir.path().join("stdin-1")).unwrap(),
        "Thank you"
    );
    assert_eq!(flag(&argv(dir.path(), 1), "--resume"), Some("new-session"));
}
