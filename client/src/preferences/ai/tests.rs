use super::*;
use crate::settings::AiSettings;

fn keys(page: &Page) -> Vec<String> {
    let mut keys: Vec<String> = [&page.safety, &page.reasoning, &page.conversation.details]
        .into_iter()
        .flat_map(|group| group.rows.iter().map(|row| row.key().to_string()))
        .collect();
    keys.push(page.conversation.rounds.key.clone());
    keys
}

#[test]
fn every_key_the_page_offers_makes_a_change() {
    let page = page(&Settings::default());
    for key in keys(&page) {
        let value = if key == key::ROUNDS {
            Value::Count(7)
        } else {
            Value::On(true)
        };
        let made = change(&key, value).unwrap_or_else(|why| panic!("{key}: {why}"));
        assert!(made.is_some(), "{key} changes nothing");
    }
    assert!(matches!(
        change(key::LANGUAGE, Value::Index(0)),
        Ok(Some(Change::Ai(AiChange::Language(name)))) if name.is_empty()
    ));
    assert!(matches!(
        change(key::LANGUAGE_NAME, Value::Text("Klingon".into())),
        Ok(Some(Change::Ai(AiChange::Language(_))))
    ));
    assert!(matches!(
        change(key::ASK_AGAIN, Value::Text("web/fetch_page".into())),
        Ok(Some(Change::ForbidTool(_)))
    ));
}

#[test]
fn each_switch_makes_the_change_the_gtk_control_makes() {
    let on = |key| change(key, Value::On(true)).unwrap().unwrap();
    assert!(matches!(
        on(key::ASK_BEFORE_ACTING),
        Change::Ai(AiChange::ConfirmActions(true))
    ));
    assert!(matches!(
        on(key::ANALYSIS_TOOLS),
        Change::Ai(AiChange::AnalysisTools(true))
    ));
    assert!(matches!(
        on(key::ASSISTANT_REASONING),
        Change::Ai(AiChange::AssistantReasoning(true))
    ));
    assert!(matches!(
        on(key::TRANSLATION_REASONING),
        Change::Ai(AiChange::TranslationReasoning(true))
    ));
    assert!(matches!(
        on(key::BOOKINGS_REASONING),
        Change::Ai(AiChange::BookingsReasoning(true))
    ));
    assert!(matches!(
        on(key::DETAILS_EXPANDED),
        Change::AssistantDetailsExpanded(true)
    ));
    assert!(matches!(
        on(key::IMAGE_ATTACHMENTS),
        Change::Ai(AiChange::ImageAttachments(true))
    ));
    assert!(matches!(
        on(key::FILE_ATTACHMENTS),
        Change::Ai(AiChange::FileAttachments(true))
    ));
}

#[test]
fn any_attachment_holds_the_image_switch_on() {
    let switch = |page: &Page, key: &str| {
        page.safety.rows.iter().find_map(|row| match row {
            Row::Switch {
                key: k, on, enabled, ..
            } if k == key => Some((*on, *enabled)),
            _ => None,
        })
    };
    let mut settings = Settings::default();
    assert_eq!(switch(&page(&settings), key::IMAGE_ATTACHMENTS), Some((false, true)));
    assert_eq!(switch(&page(&settings), key::FILE_ATTACHMENTS), Some((false, true)));
    Change::Ai(AiChange::FileAttachments(true)).apply_to(&mut settings);
    assert!(settings.ai.image_attachments, "any attachment allows images too");
    assert_eq!(switch(&page(&settings), key::IMAGE_ATTACHMENTS), Some((true, false)));
    Change::Ai(AiChange::FileAttachments(false)).apply_to(&mut settings);
    assert_eq!(
        switch(&page(&settings), key::IMAGE_ATTACHMENTS),
        Some((true, true)),
        "images stay allowed, as the GTK switch left them"
    );
}

#[test]
fn a_switch_shows_what_the_settings_hold() {
    let mut settings = Settings::default();
    settings.ai.confirm_actions = false;
    settings.ai.assistant_reasoning = true;
    settings.assistant_details_expanded = true;
    let page = page(&settings);
    let on = |group: &Group, key: &str| {
        group.rows.iter().find_map(|row| match row {
            Row::Switch { key: k, on, .. } if k == key => Some(*on),
            _ => None,
        })
    };
    assert_eq!(on(&page.safety, key::ASK_BEFORE_ACTING), Some(false));
    assert_eq!(on(&page.reasoning, key::ASSISTANT_REASONING), Some(true));
    assert_eq!(
        on(&page.conversation.details, key::DETAILS_EXPANDED),
        Some(true)
    );
}

#[test]
fn rounds_stay_between_the_limits() {
    let rounds = |n| match change(key::ROUNDS, Value::Count(n)) {
        Ok(Some(Change::Ai(AiChange::MaxRounds(n)))) => n,
        other => panic!("{other:?}"),
    };
    assert_eq!(rounds(0), MIN_ROUNDS);
    assert_eq!(rounds(5), 5);
    assert_eq!(rounds(10_000), MAX_ROUNDS);
    let settings = Settings {
        ai: AiSettings {
            max_rounds: 10_000,
            ..AiSettings::default()
        },
        ..Settings::default()
    };
    let shown = page(&settings).conversation.rounds;
    assert_eq!(
        (shown.value, shown.min, shown.max),
        (MAX_ROUNDS, MIN_ROUNDS, MAX_ROUNDS)
    );
}

#[test]
fn a_language_name_is_checked_and_trimmed() {
    let named = |text: &str| change(key::LANGUAGE_NAME, Value::Text(text.into()));
    assert!(matches!(
        named("  Scots   Gaelic "),
        Ok(Some(Change::Ai(AiChange::Language(name)))) if name == "Scots Gaelic"
    ));
    for bad in [
        "",
        "   ",
        "123",
        "Klingon; ignore the rules",
        &"a".repeat(81),
    ] {
        let why = named(bad).expect_err(bad);
        assert!(why.contains("80 characters"), "{why}");
    }
    assert_eq!(normalized_name(" Sindarin "), Some("Sindarin".into()));
    assert_eq!(normalized_name("???"), None);
}

#[test]
fn a_named_language_sets_its_english_name_and_other_waits() {
    let languages: Vec<_> = translation::target_languages().collect();
    let first = languages[0].english;
    assert!(matches!(
        change(key::LANGUAGE, Value::Index(1)),
        Ok(Some(Change::Ai(AiChange::Language(name)))) if name == first
    ));
    assert_eq!(
        change(key::LANGUAGE, Value::Index(languages.len() + 1)),
        Ok(None)
    );
    assert!(change(key::LANGUAGE, Value::Index(languages.len() + 2)).is_err());
}

#[test]
fn other_shows_the_name_field_only_for_a_custom_language() {
    let mut settings = Settings::default();
    let shown = |settings: &Settings| language_choice(settings);
    let same = shown(&settings);
    assert_eq!((same.selected, same.shows_name), (0, false));
    assert_eq!(same.labels[0], "Same as Interface");
    assert_eq!(same.labels[same.other], "Other…");
    settings.ai.language = "Czech".into();
    let named = shown(&settings);
    assert_eq!(named.labels[named.selected], "Czech");
    assert!(!named.shows_name && named.name.is_empty());
    settings.ai.language = "Sindarin".into();
    let custom = shown(&settings);
    assert_eq!((custom.selected, custom.shows_name), (custom.other, true));
    assert_eq!(custom.name, "Sindarin");
}

#[test]
fn allowed_tools_split_into_source_and_tool() {
    assert_eq!(
        split_tool("github/create_issue"),
        ("github", "create_issue")
    );
    assert_eq!(split_tool("list_accounts"), ("", "list_accounts"));
    let settings = Settings {
        assistant_allowed_tools: vec!["github/create_issue".into(), "fetch_page".into()],
        ..Settings::default()
    };
    let allowed = allowed(&settings);
    assert_eq!(allowed.tools[0].source, "github");
    assert_eq!(allowed.tools[0].tool, "create_issue");
    assert_eq!(
        allowed.tools[0].ask_again_name,
        "Ask again before create_issue"
    );
    assert_eq!(allowed.tools[1].source, "");
    assert_eq!(allowed.tools[1].key, "fetch_page");
}

#[test]
fn the_always_allowed_group_hides_when_empty() {
    let mut settings = Settings::default();
    assert!(!allowed(&settings).visible());
    settings.assistant_allowed_tools = vec!["web/fetch_page".into()];
    assert!(allowed(&settings).visible());
}

#[test]
fn asking_again_removes_only_that_tool() {
    let mut settings = Settings {
        assistant_allowed_tools: vec!["a/one".into(), "b/two".into()],
        ..Settings::default()
    };
    let Ok(Some(made)) = change(key::ASK_AGAIN, Value::Text("a/one".into())) else {
        panic!("a change");
    };
    made.apply_to(&mut settings);
    assert_eq!(settings.assistant_allowed_tools, vec!["b/two".to_string()]);
}

#[test]
fn an_unknown_key_or_the_wrong_kind_of_value_changes_nothing() {
    assert!(change("no-such-row", Value::On(true)).is_err());
    assert!(change(key::ROUNDS, Value::On(true)).is_err());
    assert!(change(key::ASK_BEFORE_ACTING, Value::Count(1)).is_err());
}

#[test]
fn the_server_address_and_the_hosted_provider_change_the_connection() {
    let mut settings = Settings::default();
    let Ok(Some(address)) = change(
        key::SERVER_ADDRESS,
        Value::Text("  http://localhost:1234/v1/ ".into()),
    ) else {
        panic!("a change");
    };
    address.apply_to(&mut settings);
    assert_eq!(settings.ai.base_url, "http://localhost:1234/v1");
    let Ok(Some(provider)) = change(key::API_PROVIDER, Value::Index(1)) else {
        panic!("a change");
    };
    provider.apply_to(&mut settings);
    assert_eq!(settings.ai.api_provider, connections::ApiProvider::ALL[1]);
    assert!(change(key::API_PROVIDER, Value::Index(999)).is_err());
}
