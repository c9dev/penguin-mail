use super::*;
use crate::preferences::ai::{self, Value, key};
use crate::settings::{AiChange, Change};

fn on(engine: WebSearch) -> AiSettings {
    AiSettings {
        web_search: engine,
        ..AiSettings::default()
    }
}

#[test]
fn each_engine_shows_only_its_own_fields() {
    let rows = |engine| {
        let s = shows(engine);
        (s.brave, s.searxng, s.keenable, s.test)
    };
    assert_eq!(rows(WebSearch::Off), (false, false, false, false));
    assert_eq!(rows(WebSearch::Claude), (false, false, false, false));
    assert_eq!(rows(WebSearch::Brave), (true, false, false, true));
    assert_eq!(rows(WebSearch::Searxng), (false, true, false, true));
    assert_eq!(rows(WebSearch::Keenable), (false, false, true, true));
    let page = web(&on(WebSearch::Searxng), |_| false);
    assert_eq!(page.shows, shows(WebSearch::Searxng));
    assert_eq!(page.engines[page.selected], "SearXNG");
}

#[test]
fn the_test_row_hides_for_off_and_claudes_own() {
    for engine in [WebSearch::Off, WebSearch::Claude] {
        assert!(!web(&on(engine), |_| false).shows.test, "{engine:?}");
    }
    assert!(web(&on(WebSearch::Brave), |_| false).shows.test);
}

#[test]
fn brave_and_keenable_titles_say_saved() {
    let none = web(&on(WebSearch::Brave), |_| false);
    assert_eq!(none.brave.title, "Brave Search API Key");
    assert_eq!(none.keenable.title, "Keenable API Key (Optional)");
    let both = web(&on(WebSearch::Brave), |_| true);
    assert_eq!(both.brave.title, "Brave Search API Key (Saved)");
    assert_eq!(both.keenable.title, "Keenable API Key (Saved)");
    assert!(both.brave.saved && both.keenable.saved);
    let only_brave = web(&on(WebSearch::Brave), |name| name == BRAVE_KEY);
    assert!(only_brave.brave.saved && !only_brave.keenable.saved);
    assert!(!format!("{both:?}").contains("secret"));
}

#[test]
fn a_search_test_with_no_address_says_what_is_missing() {
    let said = engine_for_test(&on(WebSearch::Searxng), "  ").unwrap_err();
    assert_eq!(said, "Enter the address of a SearXNG server.");
    let engine = engine_for_test(&on(WebSearch::Searxng), " http://search.example/ ").unwrap();
    assert_eq!(
        engine,
        SearchEngine::Searxng {
            base: "http://search.example".into()
        }
    );
    // The typed address wins over the saved one.
    let saved = AiSettings {
        web_search: WebSearch::Searxng,
        searxng_url: "http://saved.example".into(),
        ..AiSettings::default()
    };
    assert!(matches!(
        engine_for_test(&saved, "http://typed.example").unwrap(),
        SearchEngine::Searxng { base } if base == "http://typed.example"
    ));
    assert!(engine_for_test(&on(WebSearch::Off), "").is_err());
}

#[test]
fn a_search_test_shows_the_first_result_or_the_problem() {
    assert_eq!(
        test_words(Ok("Penguin Mail".into())),
        "First result: Penguin Mail"
    );
    assert_eq!(
        test_words(Err("SearXNG answered HTTP 500.".into())),
        "No answer: SearXNG answered HTTP 500."
    );
}

#[test]
fn the_engine_and_the_address_change_what_the_settings_hold() {
    let mut settings = crate::settings::Settings::default();
    let Ok(Some(engine)) = ai::change(key::WEB_ENGINE, Value::Index(3)) else {
        panic!("a change");
    };
    assert_eq!(engine, Change::Ai(AiChange::WebSearch(WebSearch::Searxng)));
    engine.apply_to(&mut settings);
    let Ok(Some(address)) = ai::change(key::SEARXNG_URL, Value::Text(" http://s.example/ ".into()))
    else {
        panic!("a change");
    };
    address.apply_to(&mut settings);
    assert_eq!(settings.ai.web_search, WebSearch::Searxng);
    assert_eq!(settings.ai.searxng_url, "http://s.example");
    assert!(ai::change(key::WEB_ENGINE, Value::Index(99)).is_err());
}

#[test]
fn a_key_field_names_the_entry_it_saves_under() {
    assert_eq!(save_key_name(BRAVE), Some(BRAVE_KEY));
    assert_eq!(save_key_name(KEENABLE), Some(KEENABLE_KEY));
    assert_eq!(save_key_name("local"), None);
}
