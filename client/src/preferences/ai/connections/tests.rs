use mailrs_ai::{ApiProvider, ProviderConfig};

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
