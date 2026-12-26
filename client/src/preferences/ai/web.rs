//! Settings > AI > Web Search: whether the assistant may search the web,
//! and which engine a local model searches with. Each engine shows only
//! the rows that set it up, and Test runs one search.

use mailrs_domain::translate::{fill, gettext};

use crate::assistant::sources::web::{self, SearchEngine};
use crate::assistant::{self, BRAVE_KEY, KEENABLE_KEY};
use crate::settings::{AiSettings, Choice, WebSearch};

/// What a key field of this group saves under, by the name a call uses.
pub const BRAVE: &str = "brave";
pub const KEENABLE: &str = "keenable";

/// The group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Web {
    pub title: String,
    pub description: String,
    pub engine_title: String,
    pub engines: Vec<String>,
    pub selected: usize,
    pub brave: KeyRow,
    pub searxng: AddressRow,
    pub keenable: KeyRow,
    pub test: TestRow,
    pub shows: Shows,
}

/// A key field: whether a key is saved, never the key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyRow {
    /// What [`save_key_name`] takes.
    pub key: String,
    pub title: String,
    pub saved: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddressRow {
    pub title: String,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestRow {
    pub title: String,
    pub line: String,
    pub label: String,
    pub searching: String,
}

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

/// The group as the settings and the keyring leave it. `saved` says
/// whether a key is held under an entry name.
pub fn web(ai: &AiSettings, saved: impl Fn(&str) -> bool) -> Web {
    let (brave, keenable) = (saved(BRAVE_KEY), saved(KEENABLE_KEY));
    Web {
        title: gettext("Web Search"),
        description: gettext(
            "Lets the assistant search the web and read pages. Claude searches with \
             Anthropic's own tools. Any other model searches with the engine chosen here, \
             which receives every query.",
        ),
        engine_title: gettext("Search With"),
        engines: WebSearch::ALL.iter().map(|c| c.label()).collect(),
        selected: ai.web_search.index() as usize,
        brave: KeyRow {
            key: BRAVE.into(),
            title: brave_title(brave),
            saved: brave,
        },
        searxng: AddressRow {
            title: gettext("SearXNG Server Address"),
            value: ai.searxng_url.clone(),
        },
        keenable: KeyRow {
            key: KEENABLE.into(),
            title: keenable_title(keenable),
            saved: keenable,
        },
        test: TestRow {
            title: gettext("Test the Search"),
            line: gettext("Runs one search and shows the first result"),
            label: gettext("Test"),
            searching: gettext("Searching…"),
        },
        shows: shows(ai.web_search),
    }
}

/// The entry a key field saves under.
pub fn save_key_name(key: &str) -> Option<&'static str> {
    match key {
        BRAVE => Some(BRAVE_KEY),
        KEENABLE => Some(KEENABLE_KEY),
        _ => None,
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
