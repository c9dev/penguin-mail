//! What Settings > AI says about how the assistant behaves: the safety
//! switches, how much the models think, the conversation's details and
//! length, the language of the answers, and the outside tools the person
//! answered Always Allow.
//!
//! The Mac app draws this page from [`page`] and sends each change back
//! through [`change`], so a switch there does what the GTK page's control
//! does, by the same [`Change`]. Connections, the models, Web Search and
//! the sources each have a module of their own.

use mailrs_domain::translate::{fill, gettext};

use super::pane::{self, Group, Row};
use crate::assistant::language;
use crate::settings::{AiChange, Change, Choice, MAX_ROUNDS, MIN_ROUNDS, Settings, WebSearch};
use crate::translation;

pub mod connections;
pub mod mcp;
pub mod skills;
pub mod web;

/// The keys of the rows [`page`] offers, which [`change`] takes back.
pub mod key {
    pub const ASK_BEFORE_ACTING: &str = "ask-before-acting";
    pub const ANALYSIS_TOOLS: &str = "analysis-tools";
    pub const IMAGE_ATTACHMENTS: &str = "image-attachments";
    pub const FILE_ATTACHMENTS: &str = "file-attachments";
    pub const ASSISTANT_REASONING: &str = "assistant-reasoning";
    pub const TRANSLATION_REASONING: &str = "translation-reasoning";
    pub const BOOKINGS_REASONING: &str = "bookings-reasoning";
    pub const DETAILS_EXPANDED: &str = "details-expanded";
    pub const ROUNDS: &str = "rounds";
    pub const LANGUAGE: &str = "language";
    pub const LANGUAGE_NAME: &str = "language-name";
    pub const ASK_AGAIN: &str = "ask-again";
    pub const SERVER_ADDRESS: &str = "server-address";
    pub const API_PROVIDER: &str = "api-provider";
    pub const WEB_ENGINE: &str = "web-engine";
    pub const SEARXNG_URL: &str = "searxng-url";
}

/// What a row's control hands back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    On(bool),
    Count(usize),
    Index(usize),
    Text(String),
}

/// The page, group by group in the order the GTK page shows them.
#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    pub safety: Group,
    pub allowed: Allowed,
    pub language: LanguageChoice,
    pub reasoning: Group,
    pub conversation: Conversation,
}

/// The outside tools that run without asking. The group is hidden while
/// there are none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Allowed {
    pub title: String,
    pub description: String,
    pub tools: Vec<AllowedTool>,
}

impl Allowed {
    pub fn visible(&self) -> bool {
        !self.tools.is_empty()
    }
}

/// One tool answered Always Allow, and the way to be asked again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AllowedTool {
    /// What [`change`] takes under [`key::ASK_AGAIN`].
    pub key: String,
    pub tool: String,
    pub source: String,
    pub ask_again: String,
    /// What the Ask Again button is called for a screen reader.
    pub ask_again_name: String,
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

/// The details switch and the number of requests a turn may make.
#[derive(Debug, Clone, PartialEq)]
pub struct Conversation {
    pub title: String,
    pub details: Group,
    pub rounds: Rounds,
}

/// A stepper over a number of requests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rounds {
    pub key: String,
    pub title: String,
    pub line: String,
    pub value: usize,
    pub min: usize,
    pub max: usize,
}

fn switch(key: &str, title: String, line: Option<String>, on: bool) -> Row {
    Row::Switch {
        key: key.into(),
        title,
        line,
        on,
        enabled: true,
    }
}

pub fn page(settings: &Settings) -> Page {
    Page {
        safety: safety(settings),
        allowed: allowed(settings),
        language: language_choice(settings),
        reasoning: reasoning(settings),
        conversation: conversation(settings),
    }
}

fn safety(settings: &Settings) -> Group {
    let ai = &settings.ai;
    Group {
        title: Some(gettext("Safety")),
        description: None,
        rows: vec![
            switch(
                key::ASK_BEFORE_ACTING,
                gettext("Ask Before Acting"),
                Some(gettext(
                    "Approve each message the assistant sends and each change to Gmail \
                     settings, such as automatic replies and rules",
                )),
                ai.confirm_actions,
            ),
            switch(
                key::ANALYSIS_TOOLS,
                gettext("Allow Tools in Summaries and Explanations"),
                Some(gettext(
                    "Allow these chats to read other mail, take actions, and contact external services. Off by default.",
                )),
                ai.analysis_tools,
            ),
            // Any attachment takes in images too, so while it is on the
            // image switch shows on and cannot be turned off.
            Row::Switch {
                key: key::IMAGE_ATTACHMENTS.into(),
                title: gettext("Allow Image Attachments"),
                line: Some(gettext(
                    "Let AI read attached PNG, JPEG, GIF and WebP images. Files go to the selected provider when requested. Off by default.",
                )),
                on: ai.image_attachments || ai.file_attachments,
                enabled: !ai.file_attachments,
            },
            switch(
                key::FILE_ATTACHMENTS,
                gettext("Allow Any Attachment"),
                Some(gettext(
                    "Also allow original documents and other files, including images. Up to 5 MB per file; supported formats depend on the provider. Files are never executed. Off by default.",
                )),
                ai.file_attachments,
            ),
        ],
    }
}

fn reasoning(settings: &Settings) -> Group {
    let ai = &settings.ai;
    Group {
        title: Some(gettext("Reasoning")),
        description: Some(gettext(
            "Ask supported models to think before answering. Turning this off can make \
             replies faster. With it on, Claude Code thinks as its own settings say. The \
             other coding tools always use their own settings.",
        )),
        rows: vec![
            switch(
                key::ASSISTANT_REASONING,
                gettext("Assistant Chats"),
                None,
                ai.assistant_reasoning,
            ),
            switch(
                key::TRANSLATION_REASONING,
                gettext("Email Translations"),
                None,
                ai.translation_reasoning,
            ),
            switch(
                key::BOOKINGS_REASONING,
                gettext("Reading Bookings"),
                None,
                ai.bookings_reasoning,
            ),
        ],
    }
}

fn conversation(settings: &Settings) -> Conversation {
    Conversation {
        title: gettext("Conversation"),
        details: Group {
            title: None,
            description: None,
            rows: vec![switch(
                key::DETAILS_EXPANDED,
                gettext("Show Details Expanded"),
                Some(gettext(
                    "Open the model's thinking and each tool it runs as they appear",
                )),
                settings.assistant_details_expanded,
            )],
        },
        rounds: Rounds {
            key: key::ROUNDS.into(),
            title: gettext("Model Requests per Answer"),
            line: gettext(
                "How many times a turn may ask the model before the assistant gives up. Each tool it runs costs one.",
            ),
            value: settings.ai.max_rounds.clamp(MIN_ROUNDS, MAX_ROUNDS),
            min: MIN_ROUNDS,
            max: MAX_ROUNDS,
        },
    }
}

fn allowed(settings: &Settings) -> Allowed {
    Allowed {
        title: gettext("Always Allowed"),
        description: gettext(
            "Tools from outside sources that run without asking. Remove one to be asked \
             again next time.",
        ),
        tools: settings
            .assistant_allowed_tools
            .iter()
            .map(|key| {
                let (source, tool) = split_tool(key);
                AllowedTool {
                    key: key.clone(),
                    tool: tool.to_string(),
                    source: source.to_string(),
                    ask_again: gettext("Ask Again"),
                    ask_again_name: fill(&gettext("Ask again before {tool}"), &[("tool", tool)]),
                }
            })
            .collect(),
    }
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
    let on = |value: Value| match value {
        Value::On(on) => Ok(on),
        _ => Err(wrong_value(key)),
    };
    let ai = |change| Ok(Some(Change::Ai(change)));
    match key {
        key::ASK_BEFORE_ACTING => ai(AiChange::ConfirmActions(on(value)?)),
        key::ANALYSIS_TOOLS => ai(AiChange::AnalysisTools(on(value)?)),
        key::IMAGE_ATTACHMENTS => ai(AiChange::ImageAttachments(on(value)?)),
        key::FILE_ATTACHMENTS => ai(AiChange::FileAttachments(on(value)?)),
        key::ASSISTANT_REASONING => ai(AiChange::AssistantReasoning(on(value)?)),
        key::TRANSLATION_REASONING => ai(AiChange::TranslationReasoning(on(value)?)),
        key::BOOKINGS_REASONING => ai(AiChange::BookingsReasoning(on(value)?)),
        key::DETAILS_EXPANDED => Ok(Some(Change::AssistantDetailsExpanded(on(value)?))),
        key::ROUNDS => match value {
            Value::Count(rounds) => ai(AiChange::MaxRounds(rounds.clamp(MIN_ROUNDS, MAX_ROUNDS))),
            _ => Err(wrong_value(key)),
        },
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
        key::SERVER_ADDRESS => match value {
            Value::Text(address) => ai(AiChange::BaseUrl(
                address.trim().trim_end_matches('/').to_string(),
            )),
            _ => Err(wrong_value(key)),
        },
        key::API_PROVIDER => match value {
            Value::Index(at) => match connections::ApiProvider::ALL.get(at) {
                Some(provider) => ai(AiChange::ApiProvider(*provider)),
                None => Err(wrong_value(key)),
            },
            _ => Err(wrong_value(key)),
        },
        key::WEB_ENGINE => match value {
            Value::Index(at) => match WebSearch::ALL.get(at) {
                Some(engine) => ai(AiChange::WebSearch(*engine)),
                None => Err(wrong_value(key)),
            },
            _ => Err(wrong_value(key)),
        },
        key::SEARXNG_URL => match value {
            Value::Text(address) => ai(AiChange::SearxngUrl(address)),
            _ => Err(wrong_value(key)),
        },
        key::ASK_AGAIN => match value {
            Value::Text(tool) => Ok(Some(Change::ForbidTool(tool))),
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

/// Every row of the page as a Settings search entry.
pub(crate) fn rows(settings: &Settings) -> Vec<pane::Group> {
    let page = page(settings);
    vec![page.safety, page.reasoning, page.conversation.details]
}

#[cfg(test)]
mod tests;
