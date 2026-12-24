use super::*;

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
}

#[test]
fn a_key_field_says_when_its_key_is_saved() {
    assert_eq!(brave_title(false), "Brave Search API Key");
    assert_eq!(brave_title(true), "Brave Search API Key (Saved)");
    assert_eq!(keenable_title(false), "Keenable API Key (Optional)");
    assert_eq!(keenable_title(true), "Keenable API Key (Saved)");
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
