//! Settings > AI > Web Search: whether the assistant may search the web,
//! and which engine a local model searches with. Each engine shows only
//! the rows that set it up, and Test runs one search.

use mailrs_domain::translate::{fill, gettext};

use crate::assistant::sources::web::{self, SearchEngine};
use crate::assistant::{self};
use crate::settings::{AiSettings, WebSearch};

/// Which rows the chosen engine shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shows {
    pub brave: bool,
    pub searxng: bool,
    pub keenable: bool,
    /// Off and Claude's own searching have nothing of ours to test.
    pub test: bool,
}

pub fn shows(engine: WebSearch) -> Shows {
    Shows {
        brave: engine == WebSearch::Brave,
        searxng: engine == WebSearch::Searxng,
        keenable: engine == WebSearch::Keenable,
        test: matches!(
            engine,
            WebSearch::Brave | WebSearch::Searxng | WebSearch::Keenable
        ),
    }
}

pub fn brave_title(saved: bool) -> String {
    match saved {
        true => gettext("Brave Search API Key (Saved)"),
        false => gettext("Brave Search API Key"),
    }
}

/// Keenable searches without a key, so the row says the key is optional.
pub fn keenable_title(saved: bool) -> String {
    match saved {
        true => gettext("Keenable API Key (Saved)"),
        false => gettext("Keenable API Key (Optional)"),
    }
}

/// The engine the Test button searches with: the settings' choice with the
/// address the sheet shows, applied or not, or a sentence saying what is
/// missing.
pub fn engine_for_test(ai: &AiSettings, typed_address: &str) -> Result<SearchEngine, String> {
    let mut ai = ai.clone();
    ai.searxng_url = typed_address.to_string();
    SearchEngine::chosen(&ai, assistant::load_key)
}

/// Runs one search and gives back the first result's title.
pub async fn test_search(engine: SearchEngine) -> Result<String, String> {
    web::test(engine).await
}

/// What the Test row says afterward.
pub fn test_words(result: Result<String, String>) -> String {
    match result {
        Ok(title) => fill(&gettext("First result: {title}"), &[("title", &title)]),
        Err(problem) => fill(&gettext("No answer: {reason}"), &[("reason", &problem)]),
    }
}

#[cfg(test)]
mod tests;
