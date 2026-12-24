//! What Preferences > AI says about the language of the answers and the
//! tools the person answered Always Allow, and the checks behind both.
//! Connections, the models, Web Search and the sources each have a module
//! of their own.

use mailrs_domain::translate::gettext;

use crate::assistant::language;
use crate::settings::{AiChange, Change, Settings};
use crate::translation;

pub mod connections;
pub mod mcp;
pub mod skills;
pub mod web;

/// The keys of the rows [`change`] takes.
pub mod key {
    pub const LANGUAGE: &str = "language";
    pub const LANGUAGE_NAME: &str = "language-name";
}

/// What a row's control hands back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Index(usize),
    Text(String),
}

/// The tool and the source a key names: `source/tool`, or the tool alone
/// for one the app brings.
pub fn split_tool(key: &str) -> (&str, &str) {
    key.split_once('/').unwrap_or(("", key))
}

/// The language of the answers: a choice among the named languages, with
/// Other for a name of the person's own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanguageChoice {
    pub title: String,
    pub description: String,
    /// "Same as Interface", the named languages, then "Other…".
    pub labels: Vec<String>,
    pub selected: usize,
    /// The index of Other.
    pub other: usize,
    pub name_title: String,
    /// What the name field holds. Empty unless the language is the
    /// person's own.
    pub name: String,
    /// Whether the name field shows: only for Other.
    pub shows_name: bool,
    /// What a name that fails the check says.
    pub name_problem: String,
}

pub fn language_choice(settings: &Settings) -> LanguageChoice {
    let languages: Vec<_> = translation::target_languages().collect();
    let mut labels = vec![gettext("Same as Interface")];
    labels.extend(languages.iter().map(|language| language.name()));
    labels.push(gettext("Other…"));
    let other = labels.len() - 1;
    let chosen = &settings.ai.language;
    let selected = if chosen.is_empty() {
        0
    } else {
        languages
            .iter()
            .position(|language| language.english == chosen)
            .map_or(other, |at| at + 1)
    };
    LanguageChoice {
        title: gettext("AI Language"),
        description: gettext(
            "Language for assistant responses, summaries, and translations. Email replies \
             and drafts follow the language of the correspondence unless you ask otherwise.",
        ),
        labels,
        selected,
        other,
        name_title: gettext("Language Name"),
        name: if selected == other {
            chosen.clone()
        } else {
            String::new()
        },
        shows_name: selected == other,
        name_problem: name_problem(),
    }
}

fn name_problem() -> String {
    gettext(
        "Enter a language name of up to 80 characters, using letters, spaces, hyphens, apostrophes, or parentheses.",
    )
}

/// The change a control makes, for the row `key` and what it handed back.
/// `Ok(None)` is a control that changes nothing yet: Other, which waits
/// for a name. An unknown key, or a value of the wrong kind, and a language
/// name that fails its check, are `Err` with words for the person, and
/// change nothing.
pub fn change(key: &str, value: Value) -> Result<Option<Change>, String> {
    let ai = |change| Ok(Some(Change::Ai(change)));
    match key {
        key::LANGUAGE => match value {
            Value::Index(at) => {
                let languages: Vec<_> = translation::target_languages().collect();
                match at {
                    0 => ai(AiChange::Language(String::new())),
                    at if at <= languages.len() => {
                        ai(AiChange::Language(languages[at - 1].english.into()))
                    }
                    // Other waits for its name.
                    at if at == languages.len() + 1 => Ok(None),
                    _ => Err(wrong_value(key)),
                }
            }
            _ => Err(wrong_value(key)),
        },
        key::LANGUAGE_NAME => match value {
            Value::Text(name) => match language::normalize(&name).filter(|name| !name.is_empty()) {
                Some(name) => ai(AiChange::Language(name)),
                None => Err(name_problem()),
            },
            _ => Err(wrong_value(key)),
        },
        _ => Err(wrong_value(key)),
    }
}

/// The name a custom language was normalized to, for the field to show
/// back after a successful apply.
pub fn normalized_name(name: &str) -> Option<String> {
    language::normalize(name).filter(|name| !name.is_empty())
}

/// A key or a value this page does not offer. Only a bug in the caller
/// gets here, so the words are for a log and stay in English.
fn wrong_value(key: &str) -> String {
    format!("The AI page has no control {key:?} that takes that value.")
}

#[cfg(test)]
mod tests;
