//! The AI page's safety, reasoning, conversation, language and Always
//! Allowed groups, as `mailrs_client::preferences::ai` describes them.

use mailrs_client::preferences::ai::{self, Value};

use super::SettingsHandle;
use super::panes::{PaneGroup, groups};
use crate::error::FfiError;

/// What a control on the AI page hands back.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum AiValue {
    On { on: bool },
    Count { count: u32 },
    Index { index: u32 },
    Text { text: String },
}

impl From<AiValue> for Value {
    fn from(value: AiValue) -> Value {
        match value {
            AiValue::On { on } => Value::On(on),
            AiValue::Count { count } => Value::Count(count as usize),
            AiValue::Index { index } => Value::Index(index as usize),
            AiValue::Text { text } => Value::Text(text),
        }
    }
}

/// One tool answered Always Allow.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AllowedToolData {
    /// What to hand back under the `ask-again` key.
    pub key: String,
    pub tool: String,
    pub source: String,
    pub ask_again: String,
    /// What the Ask Again button is called for a screen reader.
    pub ask_again_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AllowedData {
    pub title: String,
    pub description: String,
    /// Empty hides the group.
    pub tools: Vec<AllowedToolData>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AiLanguageData {
    pub title: String,
    pub description: String,
    pub labels: Vec<String>,
    pub selected: u32,
    /// The index of Other, which shows the name field.
    pub other: u32,
    pub name_title: String,
    pub name: String,
    pub shows_name: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RoundsData {
    pub key: String,
    pub title: String,
    pub line: String,
    pub value: u32,
    pub min: u32,
    pub max: u32,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct AiConversationData {
    pub title: String,
    pub details: PaneGroup,
    pub rounds: RoundsData,
}

/// The groups of the AI page this module owns, top to bottom as the GTK
/// page shows them.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct AiPageData {
    pub safety: PaneGroup,
    pub allowed: AllowedData,
    pub language: AiLanguageData,
    pub reasoning: PaneGroup,
    pub conversation: AiConversationData,
}

fn one(group: mailrs_client::preferences::pane::Group) -> PaneGroup {
    groups(vec![group]).remove(0)
}

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

impl From<ai::Page> for AiPageData {
    fn from(page: ai::Page) -> AiPageData {
        AiPageData {
            safety: one(page.safety),
            allowed: AllowedData {
                title: page.allowed.title,
                description: page.allowed.description,
                tools: page
                    .allowed
                    .tools
                    .into_iter()
                    .map(|t| AllowedToolData {
                        key: t.key,
                        tool: t.tool,
                        source: t.source,
                        ask_again: t.ask_again,
                        ask_again_name: t.ask_again_name,
                    })
                    .collect(),
            },
            language: AiLanguageData {
                title: page.language.title,
                description: page.language.description,
                labels: page.language.labels,
                selected: count(page.language.selected),
                other: count(page.language.other),
                name_title: page.language.name_title,
                name: page.language.name,
                shows_name: page.language.shows_name,
            },
            reasoning: one(page.reasoning),
            conversation: AiConversationData {
                title: page.conversation.title,
                details: one(page.conversation.details),
                rounds: RoundsData {
                    key: page.conversation.rounds.key,
                    title: page.conversation.rounds.title,
                    line: page.conversation.rounds.line,
                    value: count(page.conversation.rounds.value),
                    min: count(page.conversation.rounds.min),
                    max: count(page.conversation.rounds.max),
                },
            },
        }
    }
}

#[uniffi::export]
impl SettingsHandle {
    /// The AI page's safety, reasoning, conversation, language and Always
    /// Allowed groups.
    pub async fn ai_page(&self) -> Result<AiPageData, FfiError> {
        self.ask(|owned, _| Box::pin(async move { ai::page(&owned.settings.settings()).into() }))
            .await
    }

    /// Makes the change the control `key` stands for, and answers the page
    /// as it reads afterward. A language name that fails its check, and a
    /// key or value the page does not offer, answer Failed with words for
    /// the person and change nothing; Other changes nothing yet.
    pub async fn ai_change(&self, key: String, value: AiValue) -> Result<AiPageData, FfiError> {
        let made = self
            .ask(move |owned, _| {
                Box::pin(async move {
                    if let Some(change) = ai::change(&key, value.into())? {
                        owned.change_settings(change);
                    }
                    Ok::<AiPageData, String>(ai::page(&owned.settings.settings()).into())
                })
            })
            .await?;
        made.map_err(FfiError::failed)
    }
}
