//! The AI page's groups through `SettingsHandle`, against the demo core.

use std::sync::Arc;

use mailrs_ffi::{AiPageData, AiValue, EnteredData, FfiError, PaneRow, SettingsHandle};

use crate::assistant::Model;

use crate::common::{BOTH, Running, change_settings, demo_lock};

fn open(running: &mut Running) -> Arc<SettingsHandle> {
    let mail = Arc::clone(&running.mail);
    running.wait(30, mail.open_settings()).unwrap()
}

fn page(running: &mut Running, settings: &Arc<SettingsHandle>) -> AiPageData {
    let settings = Arc::clone(settings);
    running
        .wait(30, async move { settings.ai_page().await })
        .unwrap()
}

fn change(
    running: &mut Running,
    settings: &Arc<SettingsHandle>,
    key: &str,
    value: AiValue,
) -> Result<AiPageData, mailrs_ffi::FfiError> {
    let (settings, key) = (Arc::clone(settings), key.to_string());
    running.wait(30, async move { settings.ai_change(key, value).await })
}

fn on(group: &mailrs_ffi::PaneGroup, key: &str) -> bool {
    group
        .rows
        .iter()
        .find_map(|row| match row {
            PaneRow::Switch { key: k, on, .. } if k == key => Some(*on),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no switch {key}"))
}

#[test]
fn a_switch_changes_what_the_page_reads_back() {
    let _demo = demo_lock();
    let mut running = Running::open(BOTH[0]);
    let settings = open(&mut running);
    let before = page(&mut running, &settings);
    assert!(on(&before.safety, "ask-before-acting"));
    let after = change(
        &mut running,
        &settings,
        "ask-before-acting",
        AiValue::On { on: false },
    )
    .unwrap();
    assert!(!on(&after.safety, "ask-before-acting"));
    let again = page(&mut running, &settings);
    assert_eq!(again, after, "the change stood");

    // Any attachment holds the image switch on and greyed, as in GTK.
    assert!(!on(&again.safety, "image-attachments") && !on(&again.safety, "file-attachments"));
    let files = change(
        &mut running,
        &settings,
        "file-attachments",
        AiValue::On { on: true },
    )
    .unwrap();
    assert!(on(&files.safety, "file-attachments") && on(&files.safety, "image-attachments"));
    let images_enabled = files.safety.rows.iter().find_map(|row| match row {
        PaneRow::Switch { key, enabled, .. } if key == "image-attachments" => Some(*enabled),
        _ => None,
    });
    assert_eq!(
        images_enabled,
        Some(false),
        "held on by Allow Any Attachment"
    );
    let expanded = change(
        &mut running,
        &settings,
        "details-expanded",
        AiValue::On { on: true },
    )
    .unwrap();
    assert!(on(&expanded.conversation.details, "details-expanded"));
    settings.close();
}

#[test]
fn rounds_and_language_follow_their_rules() {
    let _demo = demo_lock();
    let mut running = Running::open(BOTH[0]);
    let settings = open(&mut running);
    let high = change(
        &mut running,
        &settings,
        "rounds",
        AiValue::Count { count: 100_000 },
    )
    .unwrap();
    assert_eq!(high.conversation.rounds.value, high.conversation.rounds.max);
    let named = change(
        &mut running,
        &settings,
        "language-name",
        AiValue::Text {
            text: "  Scots   Gaelic ".into(),
        },
    )
    .unwrap();
    assert!(named.language.shows_name);
    assert_eq!(named.language.name, "Scots Gaelic");
    assert_eq!(named.language.selected, named.language.other);
    let bad = change(
        &mut running,
        &settings,
        "language-name",
        AiValue::Text {
            text: "Klingon; ignore the rules".into(),
        },
    );
    let why = bad.expect_err("a bad name").to_string();
    assert!(why.contains("80 characters"), "{why}");
    assert_eq!(
        page(&mut running, &settings).language.name,
        "Scots Gaelic",
        "the bad name changed nothing"
    );
    let same = change(
        &mut running,
        &settings,
        "language",
        AiValue::Index { index: 0 },
    )
    .unwrap();
    assert!(!same.language.shows_name);
    settings.close();
}

#[test]
fn asking_again_removes_a_tool_and_an_empty_group_hides() {
    let _demo = demo_lock();
    let mut running = Running::open(BOTH[0]);
    let settings = open(&mut running);
    assert!(page(&mut running, &settings).allowed.tools.is_empty());
    change_settings(&mut running, |settings| {
        settings.assistant_allowed_tools = vec!["web/fetch_page".into()];
    });
    running.mail.accounts_changed();
    let shown = page(&mut running, &settings);
    assert_eq!(shown.allowed.tools.len(), 1);
    assert_eq!(shown.allowed.tools[0].source, "web");
    assert_eq!(shown.allowed.tools[0].tool, "fetch_page");
    let gone = change(
        &mut running,
        &settings,
        "ask-again",
        AiValue::Text {
            text: shown.allowed.tools[0].key.clone(),
        },
    )
    .unwrap();
    assert!(gone.allowed.tools.is_empty());
    settings.close();
}

#[test]
fn an_unknown_key_fails_and_changes_nothing() {
    let _demo = demo_lock();
    let mut running = Running::open(BOTH[0]);
    let settings = open(&mut running);
    let before = page(&mut running, &settings);
    assert!(
        change(
            &mut running,
            &settings,
            "no-such-row",
            AiValue::On { on: true }
        )
        .is_err()
    );
    assert_eq!(page(&mut running, &settings), before);
    settings.close();
}

#[test]
fn settings_search_finds_the_ai_page_rows() {
    let _demo = demo_lock();
    let mut running = Running::open(BOTH[0]);
    let settings = open(&mut running);
    let found = {
        let settings = Arc::clone(&settings);
        running
            .wait(
                30,
                async move { settings.search("ask before".into()).await },
            )
            .unwrap()
    };
    assert!(
        found
            .iter()
            .any(|hit| hit.pane == mailrs_ffi::PaneKind::Ai && hit.title == "Ask Before Acting")
    );
    settings.close();
}

/// Points the demo's local server at a dead address, with a model chosen.
fn saved_local_server(running: &mut Running) {
    change_settings(running, |settings| {
        settings.ai.provider = mailrs_client::settings::AiProvider::Local;
        settings.ai.base_url = "http://127.0.0.1:9/v1".into();
        settings.ai.local_model = "a-model".into();
    });
    running.mail.accounts_changed();
}

fn test_of(
    running: &mut Running,
    settings: &Arc<SettingsHandle>,
    entered: EnteredData,
) -> Result<String, FfiError> {
    let settings = Arc::clone(settings);
    running.wait(60, async move {
        settings.ai_test("local".into(), entered).await
    })
}

#[test]
fn testing_uses_what_the_sheet_shows_and_keeps_what_answered() {
    let _demo = demo_lock();
    mailrs_client::assistant::keep_keys_in_memory();
    mailrs_client::assistant::forget_keys();
    let model = Model::serving(Vec::new());
    let mut running = Running::open(BOTH[0]);
    saved_local_server(&mut running);
    let settings = open(&mut running);
    let shown = EnteredData {
        base_url: format!("{}/", model.base),
        local_key: "typed".into(),
        ..EnteredData::default()
    };
    // The saved address is dead, so testing what was saved fails, and says why.
    let said = test_of(&mut running, &settings, EnteredData::default()).unwrap();
    assert!(said.starts_with("No answer: "), "{said}");
    assert_eq!(
        test_of(&mut running, &settings, shown).unwrap(),
        "Connected, 2 models available"
    );
    // The address that answered is kept, and one that does not is not.
    let dead = EnteredData {
        base_url: "http://127.0.0.1:9/v1".into(),
        local_key: "refused".into(),
        ..EnteredData::default()
    };
    let said = test_of(&mut running, &settings, dead).unwrap();
    assert!(said.starts_with("No answer: "), "{said}");
    assert_eq!(
        test_of(&mut running, &settings, EnteredData::default()).unwrap(),
        "Connected, 2 models available"
    );
    let kept = mailrs_client::assistant::load_key(mailrs_client::assistant::LOCAL_KEY);
    assert_eq!(kept.as_deref(), Some("typed"));
    settings.close();
}

#[test]
fn closing_before_a_test_answers_says_nothing() {
    let _demo = demo_lock();
    // A server that takes the connection and never answers.
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}/v1", silent.local_addr().unwrap());
    let keep = std::thread::spawn(move || {
        let held: Vec<_> = silent.incoming().take(1).flatten().collect();
        std::thread::sleep(std::time::Duration::from_secs(5));
        drop(held);
    });
    let mut running = Running::open(BOTH[0]);
    saved_local_server(&mut running);
    let settings = open(&mut running);
    let asking = Arc::clone(&settings);
    let call = std::thread::spawn(move || {
        futures::executor::block_on(asking.ai_test(
            "local".into(),
            EnteredData {
                base_url: address,
                ..EnteredData::default()
            },
        ))
    });
    std::thread::sleep(std::time::Duration::from_millis(700));
    settings.close();
    let answer = call.join().unwrap();
    assert!(matches!(answer, Err(FfiError::Closed)), "{answer:?}");
    keep.join().unwrap();
}

#[test]
fn a_key_is_never_in_a_record_and_a_connection_without_one_refuses() {
    let _demo = demo_lock();
    mailrs_client::assistant::keep_keys_in_memory();
    mailrs_client::assistant::forget_keys();
    let mut running = Running::open(BOTH[0]);
    let settings = open(&mut running);
    let save = |running: &mut Running, connection: &str, text: &str| {
        let (settings, connection, text) = (
            Arc::clone(&settings),
            connection.to_string(),
            text.to_string(),
        );
        running.wait(30, async move {
            settings.ai_save_key(connection, None, text).await
        })
    };
    let connections = |running: &mut Running| {
        let settings = Arc::clone(&settings);
        running
            .wait(30, async move { settings.ai_connections().await })
            .unwrap()
    };
    let local = |data: &mailrs_ffi::ConnectionsData| {
        data.rows
            .iter()
            .find(|row| row.key == "local")
            .unwrap()
            .clone()
    };
    assert!(!local(&connections(&mut running)).key_field.unwrap().saved);
    assert_eq!(
        save(&mut running, "local", "s3cret-key-text").unwrap(),
        "Saved in the keyring"
    );
    let after = connections(&mut running);
    assert!(local(&after).key_field.unwrap().saved);
    assert!(!format!("{after:?}").contains("s3cret"));
    assert_eq!(
        save(&mut running, "local", "  ").unwrap(),
        "Removed the key"
    );
    assert!(!local(&connections(&mut running)).key_field.unwrap().saved);
    assert!(save(&mut running, "claude-code", "x").is_err());
    assert!(save(&mut running, "nonsense", "x").is_err());
    mailrs_client::assistant::forget_keys();
    settings.close();
}

#[test]
fn the_model_picker_lists_what_the_sheet_s_server_offers() {
    let _demo = demo_lock();
    let model = Model::serving(Vec::new());
    let mut running = Running::open(BOTH[0]);
    saved_local_server(&mut running);
    let settings = open(&mut running);
    let entered = EnteredData {
        base_url: model.base.clone(),
        ..EnteredData::default()
    };
    let asked = Arc::clone(&settings);
    let picker = running
        .wait(60, async move {
            asked.ai_models("assistant".into(), entered).await
        })
        .unwrap();
    let rows: Vec<_> = picker
        .rows
        .iter()
        .map(|r| (r.id.as_str(), r.chosen))
        .collect();
    assert_eq!(rows, [("a-model", true), ("other-model", false)]);
    assert!(picker.note.is_none());
    settings.close();
}

#[test]
fn choosing_a_connection_and_a_model_changes_the_feature_row() {
    let _demo = demo_lock();
    let mut running = Running::open(BOTH[0]);
    saved_local_server(&mut running);
    let settings = open(&mut running);
    let ask = |running: &mut Running, feature: &str, index: u32| {
        let (settings, feature) = (Arc::clone(&settings), feature.to_string());
        running
            .wait(
                30,
                async move { settings.ai_choose_use(feature, index).await },
            )
            .unwrap()
    };
    let row = |data: &mailrs_ffi::UsedForData, key: &str| {
        data.rows.iter().find(|r| r.key == key).unwrap().clone()
    };
    let used = {
        let settings = Arc::clone(&settings);
        running
            .wait(30, async move { settings.ai_used_for().await })
            .unwrap()
    };
    let translation = row(&used, "translation");
    assert_eq!(translation.connections[0], "Same as the Assistant");
    assert!(!translation.shows_model);
    let off = translation
        .connections
        .iter()
        .position(|c| c == "Off")
        .unwrap() as u32;
    let after = ask(&mut running, "translation", off);
    let translation = row(&after, "translation");
    assert_eq!(
        translation.connections[translation.selected as usize],
        "Off"
    );
    let local = translation
        .connections
        .iter()
        .position(|c| c == "Local Server")
        .unwrap() as u32;
    let after = ask(&mut running, "translation", local);
    assert!(row(&after, "translation").shows_model);
    let typed = {
        let settings = Arc::clone(&settings);
        running
            .wait(30, async move {
                settings
                    .ai_choose_model("translation".into(), "  small ".into())
                    .await
            })
            .unwrap()
    };
    assert_eq!(row(&typed, "translation").model, "small");
    settings.close();
}

#[test]
fn use_on_a_found_server_sets_the_connection_and_the_assistant() {
    let _demo = demo_lock();
    let mut running = Running::open(BOTH[0]);
    let settings = open(&mut running);
    let fake = Arc::clone(&settings);
    running.wait(30, async move {
        fake.fake_found(
            "A found server".into(),
            "http://127.0.0.1:4321/v1".into(),
            vec!["found-model".into()],
        )
        .await
    });
    let used = Arc::clone(&settings);
    running
        .wait(30, async move { used.ai_use_found(0).await })
        .unwrap();
    let used = Arc::clone(&settings);
    let data = running
        .wait(30, async move { used.ai_used_for().await })
        .unwrap();
    let assistant = &data.rows[0];
    assert_eq!(
        assistant.connections[assistant.selected as usize],
        "Local Server"
    );
    assert_eq!(assistant.model, "found-model");
    let again = Arc::clone(&settings);
    assert!(
        running
            .wait(30, async move { again.ai_use_found(7).await })
            .is_err()
    );
    settings.close();
}

/// A server that answers every request with `status` and `body` as JSON.
fn json_server(status: u16, body: &'static str) -> String {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut seen = Vec::new();
            let mut chunk = [0u8; 2048];
            while !seen.windows(4).any(|w| w == b"\r\n\r\n") {
                match stream.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => seen.extend_from_slice(&chunk[..n]),
                }
            }
            let reply = format!(
                "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(reply.as_bytes());
        }
    });
    address
}

fn web(running: &mut Running, settings: &Arc<SettingsHandle>) -> mailrs_ffi::WebData {
    let settings = Arc::clone(settings);
    running
        .wait(30, async move { settings.ai_web().await })
        .unwrap()
}

fn choose_engine(
    running: &mut Running,
    settings: &Arc<SettingsHandle>,
    label: &str,
) -> mailrs_ffi::WebData {
    let at = web(running, settings)
        .engines
        .iter()
        .position(|e| e == label)
        .unwrap() as u32;
    let settings = Arc::clone(settings);
    running
        .wait(30, async move { settings.ai_choose_engine(at).await })
        .unwrap()
}

fn test_search(
    running: &mut Running,
    settings: &Arc<SettingsHandle>,
    address: &str,
) -> Result<String, FfiError> {
    let (settings, address) = (Arc::clone(settings), address.to_string());
    running.wait(60, async move { settings.ai_test_search(address).await })
}

#[test]
fn each_engine_shows_only_its_own_fields_through_the_handle() {
    let _demo = demo_lock();
    let mut running = Running::open(BOTH[0]);
    let settings = open(&mut running);
    let off = web(&mut running, &settings);
    assert!(!off.shows.test && !off.shows.brave && !off.shows.searxng && !off.shows.keenable);
    let searx = choose_engine(&mut running, &settings, "SearXNG");
    assert!(searx.shows.searxng && searx.shows.test && !searx.shows.brave);
    let brave = choose_engine(&mut running, &settings, "Brave Search");
    assert!(brave.shows.brave && !brave.shows.searxng);
    assert_eq!(brave.engines[brave.selected as usize], "Brave Search");
    settings.close();
}

#[test]
fn a_search_test_shows_the_first_result_or_the_problem() {
    let _demo = demo_lock();
    let good = json_server(
        200,
        r#"{"results":[{"title":"Penguin Mail home","url":"https://example.org/","content":"A mail app"}]}"#,
    );
    let broken = json_server(500, "{}");
    let mut running = Running::open(BOTH[0]);
    let settings = open(&mut running);
    choose_engine(&mut running, &settings, "SearXNG");
    assert_eq!(
        test_search(&mut running, &settings, &good).unwrap(),
        "First result: Penguin Mail home"
    );
    assert_eq!(
        test_search(&mut running, &settings, &broken).unwrap(),
        "No answer: SearXNG answered HTTP 500."
    );
    settings.close();
}

#[test]
fn a_search_test_with_no_address_says_what_is_missing_and_a_typed_one_is_not_saved() {
    let _demo = demo_lock();
    let mut running = Running::open(BOTH[0]);
    let settings = open(&mut running);
    choose_engine(&mut running, &settings, "SearXNG");
    assert_eq!(
        test_search(&mut running, &settings, " ").unwrap(),
        "Enter the address of a SearXNG server."
    );
    let good = json_server(
        200,
        r#"{"results":[{"title":"Hit","url":"https://example.org/","content":""}]}"#,
    );
    test_search(&mut running, &settings, &good).unwrap();
    assert_eq!(
        web(&mut running, &settings).searxng.value,
        "",
        "testing saves nothing"
    );
    let saved = {
        let settings = Arc::clone(&settings);
        running
            .wait(30, async move {
                settings.ai_set_searxng(" http://s.example/ ".into()).await
            })
            .unwrap()
    };
    assert_eq!(saved.searxng.value, "http://s.example");
    settings.close();
}

#[test]
fn closing_before_the_search_answers_says_nothing() {
    let _demo = demo_lock();
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", silent.local_addr().unwrap());
    let keep = std::thread::spawn(move || {
        let held: Vec<_> = silent.incoming().take(1).flatten().collect();
        std::thread::sleep(std::time::Duration::from_secs(4));
        drop(held);
    });
    let mut running = Running::open(BOTH[0]);
    let settings = open(&mut running);
    choose_engine(&mut running, &settings, "SearXNG");
    let asking = Arc::clone(&settings);
    let call =
        std::thread::spawn(move || futures::executor::block_on(asking.ai_test_search(address)));
    std::thread::sleep(std::time::Duration::from_millis(700));
    settings.close();
    let answer = call.join().unwrap();
    assert!(matches!(answer, Err(FfiError::Closed)), "{answer:?}");
    keep.join().unwrap();
}

#[test]
fn a_web_key_is_never_in_a_record() {
    let _demo = demo_lock();
    mailrs_client::assistant::keep_keys_in_memory();
    mailrs_client::assistant::forget_keys();
    let mut running = Running::open(BOTH[0]);
    let settings = open(&mut running);
    let save = |running: &mut Running, key: &str, text: &str| {
        let (settings, key, text) = (Arc::clone(&settings), key.to_string(), text.to_string());
        running.wait(30, async move { settings.ai_save_web_key(key, text).await })
    };
    assert_eq!(
        save(&mut running, "brave", "s3cret-brave").unwrap(),
        "Saved in the keyring"
    );
    let shown = web(&mut running, &settings);
    assert!(shown.brave.saved && !shown.keenable.saved);
    assert_eq!(shown.brave.title, "Brave Search API Key (Saved)");
    assert!(!format!("{shown:?}").contains("s3cret"));
    assert_eq!(save(&mut running, "brave", "").unwrap(), "Removed the key");
    assert!(!web(&mut running, &settings).brave.saved);
    assert!(save(&mut running, "nonsense", "x").is_err());
    mailrs_client::assistant::forget_keys();
    settings.close();
}

/// A Streamable HTTP MCP server with `tools` tools, which records the
/// bearer token each request carried.
fn mcp_server(tools: usize) -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}/mcp", listener.local_addr().unwrap());
    let tokens = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let seen = std::sync::Arc::clone(&tokens);
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let seen = std::sync::Arc::clone(&seen);
            std::thread::spawn(move || {
                let mut raw = Vec::new();
                let mut chunk = [0u8; 4096];
                let end = loop {
                    let n = stream.read(&mut chunk).unwrap_or(0);
                    if n == 0 {
                        return;
                    }
                    raw.extend_from_slice(&chunk[..n]);
                    if let Some(at) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                        break at + 4;
                    }
                };
                let head = String::from_utf8_lossy(&raw[..end]).to_string();
                let length: usize = head
                    .lines()
                    .find_map(|l| {
                        let (n, v) = l.split_once(':')?;
                        n.eq_ignore_ascii_case("content-length")
                            .then(|| v.trim().parse().ok())?
                    })
                    .unwrap_or(0);
                while raw.len() < end + length {
                    let n = stream.read(&mut chunk).unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    raw.extend_from_slice(&chunk[..n]);
                }
                if let Some(auth) = head.lines().find_map(|l| {
                    let (n, v) = l.split_once(':')?;
                    n.eq_ignore_ascii_case("authorization")
                        .then(|| v.trim().to_string())
                }) {
                    seen.lock().unwrap().push(auth);
                }
                let body = String::from_utf8_lossy(&raw[end..]).to_string();
                // The few fields the handshake needs, read without a JSON
                // library: this crate has none, and the body is the client's own.
                let after =
                    |marker: &str| body.split_once(marker).map(|(_, rest)| rest.to_string());
                let id = after("\"id\":")
                    .map(|rest| {
                        rest.chars()
                            .take_while(|c| !matches!(c, ',' | '}'))
                            .collect::<String>()
                    })
                    .unwrap_or_else(|| "null".into());
                let quoted = |marker: &str| {
                    after(marker)
                        .map(|rest| rest.chars().take_while(|c| *c != '"').collect::<String>())
                };
                let result = match quoted("\"method\":\"").as_deref() {
                    Some("initialize") => Some(format!(
                        "{{\"protocolVersion\":\"{}\",\"capabilities\":{{\"tools\":{{}}}},\"serverInfo\":{{\"name\":\"fake\",\"version\":\"1\"}}}}",
                        quoted("\"protocolVersion\":\"").unwrap_or_default()
                    )),
                    Some("tools/list") => Some(format!(
                        "{{\"tools\":[{}]}}",
                        (0..tools)
                            .map(|n| format!(
                                "{{\"name\":\"tool_{n}\",\"description\":\"a tool\",\"inputSchema\":{{\"type\":\"object\",\"properties\":{{}}}}}}"
                            ))
                            .collect::<Vec<_>>()
                            .join(",")
                    )),
                    _ => None,
                };
                let reply = match result {
                    Some(result) => {
                        let text =
                            format!("{{\"jsonrpc\":\"2.0\",\"id\":{id},\"result\":{result}}}");
                        format!(
                            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{text}",
                            text.len()
                        )
                    }
                    // A method this server does not know, as an older one
                    // answers the newest handshake: the client then falls back.
                    None if id != "null" => {
                        let text = format!(
                            "{{\"jsonrpc\":\"2.0\",\"id\":{id},\"error\":{{\"code\":-32601,\"message\":\"Method not found\"}}}}"
                        );
                        format!(
                            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{text}",
                            text.len()
                        )
                    }
                    None => {
                        "HTTP/1.1 202 Accepted\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
                            .into()
                    }
                };
                let _ = stream.write_all(reply.as_bytes());
            });
        }
    });
    (address, tokens)
}

fn mcp(running: &mut Running, settings: &Arc<SettingsHandle>) -> mailrs_ffi::McpData {
    let settings = Arc::clone(settings);
    running
        .wait(30, async move { settings.ai_mcp().await })
        .unwrap()
}

fn url_input(name: &str, url: &str, token: mailrs_ffi::McpTokenData) -> mailrs_ffi::McpInputData {
    mailrs_ffi::McpInputData {
        name: name.into(),
        kind: mailrs_ffi::McpKindData::Url,
        command_line: String::new(),
        url: url.into(),
        token,
    }
}

fn command_input(name: &str, line: &str) -> mailrs_ffi::McpInputData {
    mailrs_ffi::McpInputData {
        name: name.into(),
        kind: mailrs_ffi::McpKindData::Command,
        command_line: line.into(),
        url: String::new(),
        token: mailrs_ffi::McpTokenData::Keep,
    }
}

fn save_mcp(
    running: &mut Running,
    settings: &Arc<SettingsHandle>,
    was: Option<&str>,
    input: mailrs_ffi::McpInputData,
) -> Result<mailrs_ffi::McpData, FfiError> {
    let (settings, was) = (Arc::clone(settings), was.map(str::to_string));
    running.wait(30, async move { settings.ai_mcp_save(was, input).await })
}

#[test]
fn a_test_says_how_many_tools_or_what_went_wrong() {
    let _demo = demo_lock();
    mailrs_client::assistant::keep_keys_in_memory();
    mailrs_client::assistant::forget_keys();
    let (address, tokens) = mcp_server(3);
    let mut running = Running::open(BOTH[0]);
    let settings = open(&mut running);
    let test = |running: &mut Running, input| {
        let settings = Arc::clone(&settings);
        running.wait(60, async move { settings.ai_mcp_test(None, input).await })
    };
    let said = test(
        &mut running,
        url_input(
            "tools",
            &address,
            mailrs_ffi::McpTokenData::Set {
                text: "typed-token".into(),
            },
        ),
    )
    .unwrap();
    assert_eq!(said, "Connected, 3 tools");
    assert!(
        tokens
            .lock()
            .unwrap()
            .iter()
            .any(|a| a == "Bearer typed-token"),
        "the test connected with the token typed"
    );
    let failed = test(
        &mut running,
        url_input(
            "dead",
            "http://127.0.0.1:9/mcp",
            mailrs_ffi::McpTokenData::Keep,
        ),
    )
    .unwrap();
    assert!(failed.starts_with("Could not connect: "), "{failed}");
    let bad_name = test(&mut running, command_input("two words", "npx x")).unwrap();
    assert_eq!(
        bad_name,
        "Give the server a short name of letters, digits, - and _"
    );
    settings.close();
}

#[test]
fn closing_the_sheet_before_the_test_answers_says_nothing() {
    let _demo = demo_lock();
    let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}/mcp", silent.local_addr().unwrap());
    let keep = std::thread::spawn(move || {
        let held: Vec<_> = silent.incoming().take(1).flatten().collect();
        std::thread::sleep(std::time::Duration::from_secs(4));
        drop(held);
    });
    let mut running = Running::open(BOTH[0]);
    let settings = open(&mut running);
    let asking = Arc::clone(&settings);
    let call = std::thread::spawn(move || {
        futures::executor::block_on(asking.ai_mcp_test(
            None,
            url_input("slow", &address, mailrs_ffi::McpTokenData::Keep),
        ))
    });
    std::thread::sleep(std::time::Duration::from_millis(700));
    settings.close();
    let answer = call.join().unwrap();
    assert!(matches!(answer, Err(FfiError::Closed)), "{answer:?}");
    keep.join().unwrap();
}

#[test]
fn saving_renaming_switching_and_removing_a_server_follow_the_keyring_and_the_registry() {
    let _demo = demo_lock();
    mailrs_client::assistant::keep_keys_in_memory();
    mailrs_client::assistant::forget_keys();
    let mut running = Running::open(BOTH[0]);
    let settings = open(&mut running);
    assert!(mcp(&mut running, &settings).rows.is_empty());
    let saved = save_mcp(
        &mut running,
        &settings,
        None,
        url_input(
            "tools",
            "https://tools.example/mcp",
            mailrs_ffi::McpTokenData::Set {
                text: "bearer-secret".into(),
            },
        ),
    )
    .unwrap();
    assert_eq!(saved.rows.len(), 1);
    assert_eq!(saved.count_line, "1 server");
    assert!(!format!("{saved:?}").contains("bearer-secret"));
    assert_eq!(
        mailrs_client::assistant::load_key("mcp:tools").as_deref(),
        Some("bearer-secret"),
        "the token is in the keyring"
    );
    let editor = {
        let settings = Arc::clone(&settings);
        running
            .wait(30, async move {
                settings.ai_mcp_editor(Some("tools".into())).await
            })
            .unwrap()
    };
    assert!(editor.values.token_saved);
    assert!(!format!("{editor:?}").contains("bearer-secret"));
    // A rename keeps the token under the new name.
    let renamed = save_mcp(
        &mut running,
        &settings,
        Some("tools"),
        url_input(
            "work",
            "https://tools.example/mcp",
            mailrs_ffi::McpTokenData::Keep,
        ),
    )
    .unwrap();
    assert_eq!(renamed.rows[0].name, "work");
    assert_eq!(
        mailrs_client::assistant::load_key("mcp:work").as_deref(),
        Some("bearer-secret")
    );
    assert_eq!(mailrs_client::assistant::load_key("mcp:tools"), None);
    // A name already taken, a bad name and a bad command line save nothing.
    let bad = save_mcp(
        &mut running,
        &settings,
        None,
        command_input("work", "npx x"),
    );
    assert_eq!(bad.unwrap_err().to_string(), "Another server has that name");
    let bad = save_mcp(
        &mut running,
        &settings,
        None,
        command_input("new", "npx \"unclosed"),
    );
    assert!(
        bad.unwrap_err()
            .to_string()
            .starts_with("The command line does not read")
    );
    assert_eq!(mcp(&mut running, &settings).rows.len(), 1);
    // Turning it off says Off.
    let off = {
        let settings = Arc::clone(&settings);
        running
            .wait(30, async move {
                settings.ai_mcp_enable("work".into(), false).await
            })
            .unwrap()
    };
    assert_eq!(off.rows[0].status, "Off");
    assert!(!off.rows[0].enabled);
    // A keychain that keeps the token keeps the server too, and says why.
    mailrs_client::assistant::refuse_key_writes(true);
    let kept = {
        let settings = Arc::clone(&settings);
        running.wait(
            30,
            async move { settings.ai_mcp_remove("work".into()).await },
        )
    };
    mailrs_client::assistant::refuse_key_writes(false);
    let Err(FfiError::Failed { reason }) = kept else {
        panic!("a token the keychain keeps must be said: {kept:?}");
    };
    assert_eq!(reason, "Could not remove work: the keychain refused");
    assert_eq!(mcp(&mut running, &settings).rows.len(), 1);
    // Removing it removes its token.
    let gone = {
        let settings = Arc::clone(&settings);
        running
            .wait(
                30,
                async move { settings.ai_mcp_remove("work".into()).await },
            )
            .unwrap()
    };
    assert!(gone.rows.is_empty());
    assert_eq!(mailrs_client::assistant::load_key("mcp:work"), None);
    mailrs_client::assistant::forget_keys();
    settings.close();
}

/// Points HOME at a folder for as long as this lives, and puts it back.
/// The caller holds the demo lock, which is what makes this safe.
struct HomeAt(Option<std::ffi::OsString>);

impl HomeAt {
    fn set(folder: &std::path::Path) -> HomeAt {
        let was = std::env::var_os("HOME");
        // SAFETY: every test in this binary takes the demo lock before it
        // starts a core, the one reader, and the caller holds it.
        unsafe { std::env::set_var("HOME", folder) };
        HomeAt(was)
    }
}

impl Drop for HomeAt {
    fn drop(&mut self) {
        // SAFETY: as in `set`.
        unsafe {
            match &self.0 {
                Some(home) => std::env::set_var("HOME", home),
                None => std::env::remove_var("HOME"),
            }
        }
    }
}

fn skills(running: &mut Running, settings: &Arc<SettingsHandle>) -> mailrs_ffi::SkillsData {
    let settings = Arc::clone(settings);
    running
        .wait(60, async move { settings.ai_skills().await })
        .unwrap()
}

#[test]
fn a_skill_is_off_until_turned_on_and_the_folder_is_made_on_request() {
    let _demo = demo_lock();
    let home = tempfile::tempdir().unwrap();
    let _home = HomeAt::set(home.path());
    let skill = home.path().join(".claude").join("skills").join("notes");
    std::fs::create_dir_all(&skill).unwrap();
    std::fs::write(
        skill.join("SKILL.md"),
        "---\nname: Notes\ndescription: Keeps notes\n---\nSteps.",
    )
    .unwrap();
    let mut running = Running::open(BOTH[0]);
    let settings = open(&mut running);
    let shown = skills(&mut running, &settings);
    let row = shown
        .rows
        .iter()
        .find(|r| r.id == "claude-code/notes")
        .expect("the linked skill");
    assert!(!row.enabled);
    assert_eq!(row.line, "Claude Code: Keeps notes");
    assert!(row.network.is_none(), "it has no scripts");
    let turned = {
        let settings = Arc::clone(&settings);
        running
            .wait(60, async move {
                settings
                    .ai_skill_enable("claude-code/notes".into(), true)
                    .await
            })
            .unwrap()
    };
    assert!(
        turned
            .rows
            .iter()
            .find(|r| r.id == "claude-code/notes")
            .unwrap()
            .enabled
    );
    // The folder is made only when asked for, and named.
    let path = {
        let settings = Arc::clone(&settings);
        running
            .wait(30, async move { settings.ai_open_skills_folder().await })
            .unwrap()
    };
    assert!(std::path::Path::new(&path).is_dir(), "{path}");
    assert!(path.starts_with(home.path().to_str().unwrap()), "{path}");
    settings.close();
}

#[test]
fn a_skill_with_scripts_says_why_none_can_run_on_a_mac() {
    let _demo = demo_lock();
    let home = tempfile::tempdir().unwrap();
    let _home = HomeAt::set(home.path());
    let skill = home.path().join(".claude").join("skills").join("pdf");
    std::fs::create_dir_all(&skill).unwrap();
    std::fs::write(
        skill.join("SKILL.md"),
        "---\nname: PDF\ndescription: Reads PDFs\n---\nRun extract.py.",
    )
    .unwrap();
    std::fs::write(skill.join("extract.py"), "print('x')").unwrap();
    let mut running = Running::open(BOTH[0]);
    let settings = open(&mut running);
    let shown = skills(&mut running, &settings);
    let row = shown
        .rows
        .iter()
        .find(|r| r.id == "claude-code/pdf")
        .expect("the skill");
    if cfg!(target_os = "macos") {
        assert!(row.network.is_none(), "no sandbox, no Allow Network");
        let warning = shown.warning.expect("the group says why");
        assert_eq!(warning.title, "Scripts Cannot Run");
        assert!(warning.line.contains("on a Mac"), "{}", warning.line);
    }
    settings.close();
}

/// A folder short enough for a socket's path (macOS allows 104 bytes),
/// made the runtime folder for as long as this lives.
struct RuntimeFolder {
    folder: std::path::PathBuf,
    _var: crate::common::DemoVar,
}

impl RuntimeFolder {
    fn make() -> RuntimeFolder {
        let folder = std::path::PathBuf::from(format!("/tmp/pm-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        RuntimeFolder {
            _var: crate::common::DemoVar::set("XDG_RUNTIME_DIR", &folder),
            folder,
        }
    }

    fn socket(&self) -> std::path::PathBuf {
        self.folder.join("penguin-mail").join("mcp.sock")
    }
}

impl Drop for RuntimeFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

fn outside(running: &mut Running, settings: &Arc<SettingsHandle>) -> mailrs_ffi::OutsideData {
    let settings = Arc::clone(settings);
    running
        .wait(30, async move { settings.ai_outside().await })
        .unwrap()
}

fn set_outside(
    running: &mut Running,
    settings: &Arc<SettingsHandle>,
    on: bool,
) -> mailrs_ffi::OutsideData {
    let settings = Arc::clone(settings);
    running
        .wait(30, async move { settings.ai_outside_set(on).await })
        .unwrap()
}

/// Calls a tool the way the relay does: one line out, one line back.
fn call_over(socket: &std::path::Path, name: &str) -> Option<String> {
    call_with(socket, name, "{}")
}

fn call_with(socket: &std::path::Path, name: &str, input: &str) -> Option<String> {
    use std::io::{BufRead, Write};
    let mut stream = std::os::unix::net::UnixStream::connect(socket).ok()?;
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(20)))
        .unwrap();
    let line = format!("{{\"id\":1,\"method\":\"call\",\"name\":\"{name}\",\"input\":{input}}}\n");
    stream.write_all(line.as_bytes()).ok()?;
    let mut reply = String::new();
    std::io::BufReader::new(stream).read_line(&mut reply).ok()?;
    Some(reply)
}

fn until(what: &str, mut ready: impl FnMut() -> bool) {
    for _ in 0..100 {
        if ready() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    panic!("{what}: not within 10 s");
}

#[test]
fn the_socket_opens_and_closes_with_the_switch_and_answers_a_call() {
    let _demo = demo_lock();
    let runtime = RuntimeFolder::make();
    let mut running = Running::open(BOTH[0]);
    let settings = open(&mut running);
    let shown = outside(&mut running, &settings);
    assert!(shown.available && !shown.on, "{shown:?}");
    assert!(
        shown.settings_json.contains("--mcp"),
        "{}",
        shown.settings_json
    );
    assert!(!runtime.socket().exists(), "closed while the switch is off");
    let on = set_outside(&mut running, &settings, true);
    assert!(on.on);
    until("the socket opens", || runtime.socket().exists());
    let reply = call_over(&runtime.socket(), "list_accounts").expect("an answer");
    assert!(reply.contains("\"result\""), "{reply}");
    assert!(!reply.contains("\"error\""), "{reply}");
    let off = set_outside(&mut running, &settings, false);
    assert!(!off.on);
    until("the socket closes and its file goes", || {
        !runtime.socket().exists()
    });
    assert!(call_over(&runtime.socket(), "list_accounts").is_none());
    settings.close();
}

#[test]
fn the_socket_goes_when_the_app_quits() {
    let _demo = demo_lock();
    let runtime = RuntimeFolder::make();
    let mut running = Running::open(BOTH[0]);
    let settings = open(&mut running);
    set_outside(&mut running, &settings, true);
    until("the socket opens", || runtime.socket().exists());
    settings.close();
    running.mail.close();
    until("the socket's file goes at quit", || {
        !runtime.socket().exists()
    });
}

#[test]
fn a_call_over_the_socket_runs_only_tools_an_outside_app_may_use() {
    let _demo = demo_lock();
    let runtime = RuntimeFolder::make();
    let mut running = Running::open(BOTH[0]);
    let settings = open(&mut running);
    set_outside(&mut running, &settings, true);
    until("the socket opens", || runtime.socket().exists());
    // The assistant's own tools for the settings stay out of reach.
    let reply = call_over(&runtime.socket(), "change_setting").expect("an answer");
    assert!(reply.contains("\"error\""), "{reply}");
    settings.close();
}

#[test]
fn a_draft_an_outside_app_saves_carries_the_signature() {
    let _demo = demo_lock();
    let runtime = RuntimeFolder::make();
    let mut running = Running::open(BOTH[0]);
    let mail = Arc::clone(&running.mail);
    let email = running.wait(30, mail.accounts()).unwrap()[0].email.clone();
    change_settings(&mut running, |settings| {
        settings
            .signatures
            .insert(email.to_lowercase(), "Ann Lee\nPenguin Office".into());
    });
    running.mail.accounts_changed();
    let settings = open(&mut running);
    set_outside(&mut running, &settings, true);
    until("the socket opens", || runtime.socket().exists());
    let input = format!(
        r#"{{"account":"{email}","to":["bo@example.com"],"subject":"Kites","body":"Saturday?"}}"#
    );
    let saved = call_with(&runtime.socket(), "save_draft", &input).expect("an answer");
    let thread = saved
        .split_once("\"thread_id\":\"")
        .and_then(|(_, rest)| rest.split_once('"'))
        .map(|(id, _)| id)
        .unwrap_or_else(|| panic!("{saved}"));
    let input = format!(r#"{{"account":"{email}","thread_id":"{thread}"}}"#);
    let read = call_with(&runtime.socket(), "read_conversation", &input).expect("an answer");
    assert!(read.contains("Saturday?"), "{read}");
    assert_eq!(read.matches("Penguin Office").count(), 1, "{read}");
    settings.close();
}

#[test]
fn the_relay_says_when_it_has_nothing_to_reach() {
    assert!(mailrs_ffi::is_mcp_relay(vec![
        "penguin-mail".into(),
        "--mcp".into()
    ]));
    assert!(!mailrs_ffi::is_mcp_relay(vec![
        "penguin-mail".into(),
        "--demo".into()
    ]));
    assert_eq!(
        mailrs_ffi::run_mcp_relay(vec!["penguin-mail".into(), "--mcp-bridge".into()]),
        1
    );
}

#[test]
fn a_key_the_keychain_refuses_is_not_reported_as_saved() {
    let _demo = demo_lock();
    mailrs_client::assistant::keep_keys_in_memory();
    mailrs_client::assistant::forget_keys();
    let mut running = Running::open(BOTH[0]);
    let settings = open(&mut running);
    mailrs_client::assistant::refuse_key_writes(true);
    let said = {
        let settings = Arc::clone(&settings);
        running.wait(30, async move {
            settings
                .ai_save_key("local".into(), None, "s3cret".into())
                .await
        })
    };
    let web = {
        let settings = Arc::clone(&settings);
        running.wait(30, async move {
            settings
                .ai_save_web_key("brave".into(), "brave-key".into())
                .await
        })
    };
    mailrs_client::assistant::refuse_key_writes(false);
    let said = said.unwrap();
    assert!(
        said.starts_with("Could not keep the key in the keychain"),
        "{said}"
    );
    assert!(said.contains("the keychain refused"), "{said}");
    let web = web.unwrap();
    assert!(
        web.starts_with("Could not keep the key in the keychain"),
        "{web}"
    );
}

#[test]
fn an_mcp_token_the_keychain_refuses_stops_the_save() {
    let _demo = demo_lock();
    mailrs_client::assistant::keep_keys_in_memory();
    mailrs_client::assistant::forget_keys();
    let mut running = Running::open(BOTH[0]);
    let settings = open(&mut running);
    mailrs_client::assistant::refuse_key_writes(true);
    let refused = save_mcp(
        &mut running,
        &settings,
        None,
        url_input(
            "tools",
            "https://tools.example/mcp",
            mailrs_ffi::McpTokenData::Set {
                text: "a-token".into(),
            },
        ),
    );
    mailrs_client::assistant::refuse_key_writes(false);
    let Err(FfiError::Failed { reason }) = refused else {
        panic!("a refused token must refuse the save: {refused:?}");
    };
    assert!(reason.contains("keychain"), "{reason}");
    let listed = {
        let settings = Arc::clone(&settings);
        running
            .wait(30, async move { settings.ai_mcp().await })
            .unwrap()
    };
    assert!(
        listed.rows.is_empty(),
        "the server was not saved without its token"
    );
}

#[test]
fn the_found_group_has_its_title_while_loading() {
    let _demo = demo_lock();
    let mut running = Running::open(BOTH[0]);
    let settings = open(&mut running);
    let asked = Arc::clone(&settings);
    // The look for local servers has not run: the title and the line that
    // says it is looking come with the connections.
    let connections = running
        .wait(30, async move { asked.ai_connections().await })
        .unwrap();
    assert_eq!(connections.found_title, "Found on This Computer");
    assert!(
        connections
            .found_looking
            .starts_with("Looking for local servers"),
        "{}",
        connections.found_looking
    );
}
