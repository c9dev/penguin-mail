use std::collections::BTreeMap;

use super::*;
use crate::settings::Settings;

fn url_server(name: &str, enabled: bool) -> McpServer {
    McpServer {
        name: name.into(),
        enabled,
        transport: McpTransport::Http {
            url: "https://tools.example/mcp".into(),
        },
    }
}

fn command_server(name: &str) -> McpServer {
    McpServer {
        name: name.into(),
        enabled: true,
        transport: McpTransport::Stdio {
            command: "npx".into(),
            args: vec!["-y".into(), "server".into()],
            env: BTreeMap::new(),
        },
    }
}

fn input(name: &str, kind: Kind) -> Input {
    Input {
        name: name.into(),
        kind,
        command_line: "npx -y server".into(),
        url: "https://tools.example/mcp".into(),
        token: Token::Keep,
    }
}

fn settings_with(servers: Vec<McpServer>) -> Settings {
    Settings {
        mcp_servers: servers,
        ..Settings::default()
    }
}

#[test]
fn a_rename_moves_the_token_key() {
    let old = url_server("tools", true);
    let renamed = url_server("work-tools", true);
    let kept = plan_save(Some(&old), &renamed, &Token::Keep);
    assert_eq!(
        kept,
        vec![KeyOp::Move {
            from: "mcp:tools".into(),
            to: "mcp:work-tools".into()
        }]
    );
    let typed = plan_save(Some(&old), &renamed, &Token::Set(" new-token ".into()));
    assert_eq!(
        typed,
        vec![
            KeyOp::Save {
                key: "mcp:work-tools".into(),
                text: "new-token".into()
            },
            KeyOp::Remove {
                key: "mcp:tools".into()
            }
        ]
    );
    // A token stays behind when the new name is for another server.
    let mut elsewhere = renamed.clone();
    elsewhere.transport = McpTransport::Http {
        url: "https://other.example.net/mcp".into(),
    };
    assert!(plan_save(Some(&old), &elsewhere, &Token::Keep).is_empty());
    // The same name with the token left alone does nothing to the keyring.
    assert!(plan_save(Some(&old), &old, &Token::Keep).is_empty());
}

#[test]
fn applying_a_move_carries_the_token_and_forgets_the_old_key() {
    assistant::keep_keys_in_memory();
    assistant::save_key("mcp:moving-from", "the-token");
    apply_keys(&[KeyOp::Move {
        from: "mcp:moving-from".into(),
        to: "mcp:moving-to".into(),
    }]);
    assert_eq!(
        assistant::load_key("mcp:moving-to").as_deref(),
        Some("the-token")
    );
    assert_eq!(assistant::load_key("mcp:moving-from"), None);
    apply_keys(&[KeyOp::Remove {
        key: "mcp:moving-to".into(),
    }]);
    assert_eq!(assistant::load_key("mcp:moving-to"), None);
}

#[test]
fn a_url_server_keeps_its_token_in_the_keyring_not_the_settings() {
    let server = url_server("tools", true);
    let ops = plan_save(None, &server, &Token::Set("bearer-secret".into()));
    assert_eq!(
        ops,
        vec![KeyOp::Save {
            key: "mcp:tools".into(),
            text: "bearer-secret".into()
        }]
    );
    let settings = settings_with(vec![server.clone()]);
    let saved = serde_json::to_string(&settings.mcp_servers).unwrap();
    assert!(!saved.contains("bearer-secret"), "{saved}");
    // A command server has no token to keep: saving one clears any.
    let command = command_server("local");
    assert_eq!(
        plan_save(None, &command, &Token::Set("ignored".into())),
        vec![KeyOp::Remove {
            key: "mcp:local".into()
        }]
    );
    // An emptied field removes the token.
    assert_eq!(
        plan_save(Some(&server), &server, &Token::Set("  ".into())),
        vec![KeyOp::Remove {
            key: "mcp:tools".into()
        }]
    );
}

#[test]
fn a_bad_command_line_saves_nothing() {
    let settings = settings_with(Vec::new());
    let mut bad = input("local", Kind::Command);
    bad.command_line = "npx \"unclosed".into();
    let why = read(&settings, None, &bad).unwrap_err();
    assert!(why.starts_with("The command line does not read:"), "{why}");
    bad.command_line = "   ".into();
    assert!(read(&settings, None, &bad).is_err());
    let mut url = input("remote", Kind::Url);
    url.url = "ftp://example.org".into();
    assert_eq!(
        read(&settings, None, &url).unwrap_err(),
        "Enter a URL that starts with http:// or https://"
    );
}

#[test]
fn a_name_with_a_space_is_refused() {
    let settings = settings_with(vec![command_server("taken")]);
    for name in ["", "two words", "slash/name", &"x".repeat(33)] {
        let why = read(&settings, None, &input(name, Kind::Command)).unwrap_err();
        assert_eq!(
            why, "Give the server a short name of letters, digits, - and _",
            "{name:?}"
        );
    }
    assert_eq!(
        read(&settings, None, &input("taken", Kind::Command)).unwrap_err(),
        "Another server has that name"
    );
    // The server being edited may keep its own name.
    let was = command_server("taken");
    let server = read(&settings, Some(&was), &input("taken", Kind::Command)).unwrap();
    assert_eq!(server.name, "taken");
    assert!(server.enabled);
}

#[test]
fn reading_keeps_a_servers_switch_and_splits_the_command_line() {
    let off = McpServer {
        enabled: false,
        ..command_server("quiet")
    };
    let settings = settings_with(vec![off.clone()]);
    let mut changed = input("quiet", Kind::Command);
    changed.command_line = "TOKEN=1 npx -y \"my dir\"".into();
    let server = read(&settings, Some(&off), &changed).unwrap();
    assert!(!server.enabled);
    let McpTransport::Stdio { command, args, env } = server.transport else {
        panic!("a command");
    };
    assert_eq!(command, "npx");
    assert_eq!(args, vec!["-y".to_string(), "my dir".to_string()]);
    assert_eq!(env.get("TOKEN").map(String::as_str), Some("1"));
}

#[test]
fn removing_a_server_removes_its_token() {
    let server = url_server("tools", true);
    let (ops, change) = plan_remove(&server);
    assert_eq!(
        ops,
        vec![KeyOp::Remove {
            key: "mcp:tools".into()
        }]
    );
    let mut settings = settings_with(vec![server]);
    change.apply_to(&mut settings);
    assert!(settings.mcp_servers.is_empty());
}

#[test]
fn a_status_says_how_many_tools_or_what_went_wrong() {
    assert_eq!(
        status_text(&Status::Connected { tools: 1 }),
        "Connected, 1 tool"
    );
    assert_eq!(
        status_text(&Status::Connected { tools: 0 }),
        "Connected, 0 tools"
    );
    assert_eq!(
        status_text(&Status::Failed("no such command".into())),
        "Could not connect: no such command"
    );
    assert_eq!(
        status_text(&Status::Waiting),
        "Starts when the assistant needs it"
    );
    assert_eq!(status_text(&Status::Starting), "Starting…");
}
