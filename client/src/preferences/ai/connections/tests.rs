use std::path::PathBuf;

use mailrs_ai::{AiError, ApiProvider, CliTool, Detected, Model, ModelList, ProviderConfig};

use super::*;

fn local_with(base_url: &str) -> AiSettings {
    AiSettings {
        provider: AiProvider::Local,
        base_url: base_url.into(),
        local_model: "a-model".into(),
        ..AiSettings::default()
    }
}

#[test]
fn testing_uses_what_the_sheet_shows_not_what_was_saved() {
    let ai = local_with("http://saved.example/v1");
    let entered = Entered {
        base_url: "  http://typed.example/v1  ".into(),
        local_key: " typed-key ".into(),
        ..Entered::default()
    };
    let config = test_config(&ai, &entered, AiProvider::Local).unwrap();
    let ProviderConfig::OpenAiCompatible {
        base_url,
        api_key,
        model,
    } = config
    else {
        panic!("a local server config");
    };
    assert_eq!(base_url, "http://typed.example/v1");
    assert_eq!(api_key.as_deref(), Some("typed-key"));
    assert_eq!(model, "a-model");
    // Nothing typed falls back on what was saved.
    let saved = test_config(&ai, &Entered::default(), AiProvider::Local).unwrap();
    assert!(matches!(
        saved,
        ProviderConfig::OpenAiCompatible { base_url, .. } if base_url == "http://saved.example/v1"
    ));
}

#[test]
fn a_typed_address_is_trimmed_of_its_trailing_slash() {
    let ai = local_with("http://saved.example/v1");
    let entered = Entered {
        base_url: "http://typed.example/v1/".into(),
        ..Entered::default()
    };
    let ProviderConfig::OpenAiCompatible { base_url, .. } =
        listing_config(&ai, &entered, AiProvider::Local).unwrap()
    else {
        panic!("a local server config");
    };
    assert_eq!(base_url, "http://typed.example/v1");
}

#[test]
fn a_typed_key_and_the_provider_shown_reach_the_hosted_api() {
    let ai = AiSettings::default();
    let at = ApiProvider::ALL
        .iter()
        .position(|p| *p == ApiProvider::Xai)
        .unwrap();
    let entered = Entered {
        api_provider: Some(at),
        api_key: " k ".into(),
        ..Entered::default()
    };
    let config = config(&ai, &entered, AiProvider::Api, " a-model ").unwrap();
    assert!(matches!(
        config,
        ProviderConfig::Api { provider: ApiProvider::Xai, api_key, model }
            if api_key == "k" && model == "a-model"
    ));
    let anthropic = Entered {
        anthropic_key: "ak".into(),
        ..Entered::default()
    };
    assert!(matches!(
        super::config(&ai, &anthropic, AiProvider::Anthropic, "m").unwrap(),
        ProviderConfig::Anthropic { api_key, .. } if api_key == "ak"
    ));
}

#[test]
fn a_key_is_never_in_a_record() {
    assistant::keep_keys_in_memory();
    let name = ApiProvider::Xai.key_name();
    assistant::save_key(&name, "s3cret-key-value");
    let found = Where::look();
    assert!(found.has_key(&name), "a saved key is reported saved");
    let ai = AiSettings {
        api_provider: ApiProvider::Xai,
        ..AiSettings::default()
    };
    let shown = format!("{:?}", connections(&ai, &found));
    assert!(!shown.contains("s3cret"), "{shown}");
    let api = connections(&ai, &found).rows.pop().unwrap();
    assert!(api.key_field.as_ref().unwrap().saved);
    assert!(api.key_field.unwrap().title.ends_with("(Saved)"));
    assistant::save_key(&name, "");
    assert!(!Where::look().has_key(&name), "removing it forgets it");
}

#[test]
fn each_cli_row_says_where_it_was_found_or_how_to_sign_in() {
    let found = Where {
        claude: Some(PathBuf::from("/bin/claude")),
        cli: vec![
            (CliTool::Grok, Some(PathBuf::from("/bin/grok"))),
            (CliTool::Copilot, None),
            (CliTool::OpenCode, None),
        ],
        saved: Vec::new(),
    };
    let rows = connections(&AiSettings::default(), &found).rows;
    let subtitle = |key: &str| {
        rows.iter()
            .find(|row| row.key == key)
            .unwrap()
            .subtitle
            .clone()
    };
    assert_eq!(
        subtitle("claude-code"),
        "Uses your Claude subscription through /bin/claude"
    );
    assert_eq!(subtitle("grok"), "Uses your Grok login through /bin/grok");
    assert!(subtitle("copilot").starts_with("Not found. Install Copilot"));
    assert!(subtitle("copilot").contains(CliTool::Copilot.sign_in_hint()));
    let none = connections(&AiSettings::default(), &Where::default()).rows;
    assert!(
        none.iter()
            .find(|row| row.key == "claude-code")
            .unwrap()
            .subtitle
            .starts_with("Claude Code is not installed.")
    );
}

#[test]
fn the_api_row_says_saved_or_which_variable_it_reads() {
    let (saved_line, saved_title) = api_lines(ApiProvider::Xai, true);
    assert_eq!(
        saved_line,
        format!("{}: Key saved in the keyring", ApiProvider::Xai.name())
    );
    assert!(saved_title.ends_with("API Key (Saved)"));
    let (line, title) = api_lines(ApiProvider::Xai, false);
    assert!(title.ends_with("API Key") && !title.contains("Saved"));
    match ApiProvider::Xai.env_key() {
        Some(_) => assert!(line.contains(ApiProvider::Xai.env_var()), "{line}"),
        None => assert!(line.ends_with("No key saved"), "{line}"),
    }
}

#[test]
fn the_rows_come_in_the_order_the_gtk_page_has_them() {
    let rows = connections(&AiSettings::default(), &Where::default()).rows;
    let keys: Vec<&str> = rows.iter().map(|row| row.key.as_str()).collect();
    assert_eq!(
        keys,
        [
            "local",
            "anthropic",
            "claude-code",
            "grok",
            "copilot",
            "opencode",
            "api"
        ]
    );
    assert!(rows[0].address.is_some() && rows[0].key_field.is_some());
    assert!(rows[6].provider.is_some());
    assert!(rows.iter().all(|row| row.test_label == "Test"));
    assert_eq!(connection_of("opencode"), Some(AiProvider::OpenCode));
    assert_eq!(connection_of("nonsense"), None);
}

#[test]
fn a_feature_on_the_api_connection_follows_a_provider_change() {
    let mut settings = crate::settings::Settings::default();
    settings
        .ai
        .api_models
        .insert(ApiProvider::Xai, "grok-x".into());
    settings.ai.set_use(
        Feature::Bookings,
        Use::Model {
            connection: AiProvider::Api,
            model: "old-model".into(),
        },
    );
    Change::Ai(AiChange::ApiProvider(ApiProvider::Xai)).apply(&mut settings);
    let row = used_for(&settings.ai)
        .rows
        .into_iter()
        .find(|row| row.key == "bookings")
        .unwrap();
    assert_eq!(row.model, "grok-x");
    assert!(row.shows_model);
}

#[test]
fn same_as_the_assistant_is_the_default_for_every_feature_but_the_assistant() {
    let rows = used_for(&AiSettings::default()).rows;
    let assistant = &rows[0];
    assert_eq!(assistant.key, "assistant");
    assert_ne!(assistant.connections[0], "Same as the Assistant");
    for row in &rows[1..] {
        assert_eq!(row.connections[0], "Same as the Assistant", "{}", row.key);
        assert_eq!(row.selected, 0, "{}", row.key);
        assert!(!row.shows_model, "{}", row.key);
    }
}

#[test]
fn off_turns_a_feature_off() {
    let mut settings = crate::settings::Settings::default();
    let rows = used_for(&settings.ai).rows;
    let translation = rows.iter().find(|row| row.key == "translation").unwrap();
    let off = translation
        .connections
        .iter()
        .position(|label| label == "Off")
        .unwrap();
    let change = choose_use(&settings.ai, Feature::Translation, off).unwrap();
    change.apply(&mut settings);
    assert_eq!(
        settings.ai.resolved(Feature::Translation).0,
        AiProvider::Off
    );
    let row = used_for(&settings.ai)
        .rows
        .into_iter()
        .find(|row| row.key == "translation")
        .unwrap();
    assert_eq!(row.connections[row.selected], "Off");
    assert!(!row.shows_model);
    assert!(choose_use(&settings.ai, Feature::Translation, 99).is_none());
}

#[test]
fn staying_on_a_connection_keeps_its_model_and_moving_starts_from_the_assistants() {
    let mut settings = crate::settings::Settings::default();
    settings.ai.local_model = "assistant-model".into();
    settings.ai.anthropic_model = "claude-x".into();
    settings.ai.set_use(
        Feature::Translation,
        Use::Model {
            connection: AiProvider::Local,
            model: "own-model".into(),
        },
    );
    let at = |connection| {
        Feature::Translation
            .choices()
            .iter()
            .position(|c| matches!(c, Use::Model { connection: k, .. } if *k == connection))
            .unwrap()
    };
    let stay = choose_use(&settings.ai, Feature::Translation, at(AiProvider::Local)).unwrap();
    stay.apply(&mut settings);
    assert_eq!(
        settings.ai.use_for(Feature::Translation),
        Use::Model {
            connection: AiProvider::Local,
            model: "own-model".into()
        }
    );
    let moved = choose_use(
        &settings.ai,
        Feature::Translation,
        at(AiProvider::Anthropic),
    )
    .unwrap();
    moved.apply(&mut settings);
    assert_eq!(
        settings.ai.use_for(Feature::Translation),
        Use::Model {
            connection: AiProvider::Anthropic,
            model: "claude-x".into()
        }
    );
}

#[test]
fn a_typed_model_is_trimmed_and_needs_a_connection_of_its_own() {
    let mut settings = crate::settings::Settings::default();
    settings.ai.provider = AiProvider::Local;
    let change = choose_model(&settings.ai, Feature::Assistant, "  qwen ").unwrap();
    change.apply(&mut settings);
    assert_eq!(settings.ai.local_model, "qwen");
    assert!(choose_model(&settings.ai, Feature::Translation, "x").is_none());
    settings.ai.provider = AiProvider::Off;
    assert!(choose_model(&settings.ai, Feature::Assistant, "x").is_none());
}

fn detected(config: ProviderConfig, models: &[&str], sign_in: Option<&'static str>) -> Detected {
    Detected {
        label: "Something found".into(),
        config,
        models: models.iter().map(|m| m.to_string()).collect(),
        sign_in,
    }
}

#[test]
fn use_on_a_found_server_sets_the_connection_and_the_assistant() {
    let mut settings = crate::settings::Settings::default();
    let item = detected(
        ProviderConfig::OpenAiCompatible {
            base_url: "http://localhost:1234/v1".into(),
            api_key: None,
            model: String::new(),
        },
        &["qwen", "llama"],
        None,
    );
    let used = use_found(&item);
    assert_eq!(used.connection, AiProvider::Local);
    for change in used.changes {
        change.apply(&mut settings);
    }
    move_assistant(&settings.ai, used.connection)
        .unwrap()
        .apply(&mut settings);
    assert_eq!(settings.ai.base_url, "http://localhost:1234/v1");
    assert_eq!(settings.ai.provider, AiProvider::Local);
    assert_eq!(settings.ai.local_model, "qwen");
}

#[test]
fn use_on_a_found_key_saves_the_key_and_picks_its_provider() {
    let item = detected(
        ProviderConfig::Api {
            provider: ApiProvider::Xai,
            api_key: "found-key".into(),
            model: String::new(),
        },
        &["grok-4"],
        None,
    );
    let used = use_found(&item);
    assert_eq!(used.connection, AiProvider::Api);
    assert_eq!(
        used.keys,
        vec![(ApiProvider::Xai.key_name(), "found-key".to_string())]
    );
    assert_eq!(
        used.changes,
        vec![Change::Ai(AiChange::ApiProvider(ApiProvider::Xai))]
    );
    let cli = use_found(&detected(
        ProviderConfig::Cli {
            tool: CliTool::Grok,
            command: PathBuf::from("/bin/grok"),
            model: None,
        },
        &[],
        None,
    ));
    assert_eq!(cli.connection, AiProvider::Grok);
    assert!(cli.keys.is_empty() && cli.changes.is_empty());
}

#[test]
fn found_rows_say_what_each_offers_and_hide_use_when_not_signed_in() {
    let items = vec![
        detected(
            ProviderConfig::OpenAiCompatible {
                base_url: "http://localhost:1/v1".into(),
                api_key: None,
                model: String::new(),
            },
            &["one", "two", "three"],
            None,
        ),
        detected(
            ProviderConfig::Cli {
                tool: CliTool::Copilot,
                command: PathBuf::from("/bin/copilot"),
                model: None,
            },
            &[],
            Some("copilot login"),
        ),
    ];
    let group = found_group(&items);
    assert_eq!(group.rows[0].subtitle, "one and 2 more");
    assert!(group.rows[0].usable);
    assert!(!group.rows[1].usable);
    assert!(group.rows[1].subtitle.contains("copilot login"));
    assert_eq!(group.rows[0].use_name, "Use Something found");
    assert!(found_group(&[]).rows.is_empty());
}

#[test]
fn a_failed_test_says_why() {
    let said = test_words(Err(AiError::Network("connection refused".into())));
    assert_eq!(
        said,
        "No answer: could not reach the model: connection refused"
    );
    assert_eq!(test_words(Ok("It works.".into())), "It works.");
    assert_eq!(sentence(&"the thing broke."), "The thing broke.");
}

#[test]
fn the_picker_marks_the_chosen_model_and_offers_a_default_for_coding_tools() {
    let listed = ModelList::new(vec![
        Model::named("opus", "Claude Opus"),
        Model::new("sonnet"),
    ]);
    let picked = picker(AiProvider::ClaudeCode, "sonnet", Ok(listed.clone()));
    assert_eq!(picked.rows[0].name, "Claude Code's own default");
    assert!(picked.rows[0].id.is_empty());
    assert!(picked.rows[2].chosen && !picked.rows[1].chosen);
    assert_eq!(picked.rows[1].subtitle.as_deref(), Some("opus"));
    assert_eq!(picked.rows[2].subtitle, None);
    assert!(!picked.searchable && picked.note.is_none());
    let local = picker(AiProvider::Local, "", Ok(listed));
    assert_eq!(local.rows.len(), 2);
}

#[test]
fn an_empty_or_failed_list_says_so_and_search_matches_every_word() {
    let empty = picker(AiProvider::Local, "", Ok(ModelList::new(Vec::new())));
    assert!(empty.rows.is_empty());
    assert!(empty.note.unwrap().contains("lists no models"));
    let failed = picker(AiProvider::Local, "", Err("Could not reach it.".into()));
    assert_eq!(failed.note.as_deref(), Some("Could not reach it."));
    let many = ModelList::new((0..9).map(|n| Model::new(format!("m-{n}"))).collect());
    let picked = picker(AiProvider::Local, "", Ok(many));
    assert!(picked.searchable);
    assert!(picker_matches(&picked.rows[3], "M- 3"));
    assert!(!picker_matches(&picked.rows[3], "m-4"));
}

#[test]
fn saving_says_saved_or_removed_and_names_the_key() {
    assert_eq!(saved_words("abc"), "Saved in the keyring");
    assert_eq!(saved_words("  "), "Removed the key");
    let ai = AiSettings::default();
    assert_eq!(
        key_name(&ai, AiProvider::Local, None).as_deref(),
        Some(LOCAL_KEY)
    );
    assert_eq!(
        key_name(&ai, AiProvider::Anthropic, None).as_deref(),
        Some(ANTHROPIC_KEY)
    );
    let at = ApiProvider::ALL
        .iter()
        .position(|p| *p == ApiProvider::Xai)
        .unwrap();
    assert_eq!(
        key_name(&ai, AiProvider::Api, Some(at)),
        Some(ApiProvider::Xai.key_name())
    );
    assert_eq!(key_name(&ai, AiProvider::ClaudeCode, None), None);
}

#[test]
fn an_address_that_answered_is_kept_only_when_it_is_a_new_one() {
    let ai = local_with("http://saved.example/v1");
    let kept = |typed: &str| {
        let entered = Entered {
            base_url: typed.into(),
            ..Entered::default()
        };
        match keep_address(&ai, &entered) {
            Some(Change::Ai(AiChange::BaseUrl(address))) => Some(address),
            None => None,
            other => panic!("another change: {other:?}"),
        }
    };
    assert_eq!(
        kept(" https://typed.example/v1/ ").as_deref(),
        Some("https://typed.example/v1")
    );
    assert_eq!(kept("http://saved.example/v1/"), None);
    assert_eq!(kept("  "), None);
}
