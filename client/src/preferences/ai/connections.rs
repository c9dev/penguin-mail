//! Settings > AI: the connections, what the computer already has, and the
//! model each feature runs on.
//!
//! The Mac app draws these from the records here and answers every control
//! through a function here, so a field there reads and writes what the GTK
//! page's field does. Three rules carry over from that page:
//!
//! - A key field is write-only. A record says whether a key is saved and
//!   never holds one.
//! - Testing a connection and listing its models use what the sheet shows,
//!   [`Entered`], over the saved settings. Testing the saved address while
//!   the person looks at a different one is how a working server gets
//!   reported as broken.
//! - A keychain that refused a read answers "No key saved".

use std::fmt::Display;

pub use mailrs_ai::{AiError, ApiProvider, Detected, detect};
use mailrs_ai::ProviderConfig;

use crate::assistant::{self};
pub use crate::settings::AiProvider;
use crate::settings::{AiChange, AiSettings, Change, Feature, Use};

/// What the sheet shows in its fields, which Test and the model list use
/// over the saved settings.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Entered {
    pub base_url: String,
    pub local_key: String,
    pub anthropic_key: String,
    /// The hosted API shown, by its place in [`ApiProvider::ALL`].
    pub api_provider: Option<usize>,
    pub api_key: String,
}

fn provider_shown(ai: &AiSettings, shown: Option<usize>) -> ApiProvider {
    shown
        .and_then(|at| ApiProvider::ALL.get(at).copied())
        .unwrap_or(ai.api_provider)
}

/// The model a connection's Test button asks: the one a feature already
/// runs there, else the assistant's model for it.
fn model_to_test(ai: &AiSettings, connection: AiProvider) -> String {
    Feature::ALL
        .into_iter()
        .map(|feature| ai.resolved(feature))
        .find(|(on, model)| *on == connection && !model.trim().is_empty())
        .map(|(_, model)| model)
        .unwrap_or_else(|| ai.model_on(connection).to_string())
}

/// The model name a Test asks with. A connection with none chosen yet is
/// still worth testing, and listing models needs no name.
fn test_model(ai: &AiSettings, connection: AiProvider) -> String {
    Some(model_to_test(ai, connection))
        .filter(|model| !model.trim().is_empty())
        .unwrap_or_else(|| "list".to_string())
}

/// A connection with whatever the sheet shows written over the saved
/// settings, ready to talk to `model`. It goes through
/// [`assistant::model_for`] like every feature does, as the assistant on a
/// copy of the settings, so testing a connection builds the same thing
/// using it would.
pub fn config(
    ai: &AiSettings,
    entered: &Entered,
    connection: AiProvider,
    model: &str,
) -> Result<ProviderConfig, String> {
    let mut ai = ai.clone();
    let provider = provider_shown(&ai, entered.api_provider);
    ai.api_provider = provider;
    ai.set_use(
        Feature::Assistant,
        Use::Model {
            connection,
            model: model.to_string(),
        },
    );
    let address = entered.base_url.trim().trim_end_matches('/').to_string();
    if !address.is_empty() {
        ai.base_url = address;
    }
    // A key typed and not applied is still in its field: one that reached
    // the keyring clears it.
    let typed_key = match connection {
        AiProvider::Local => entered.local_key.trim(),
        AiProvider::Anthropic => entered.anthropic_key.trim(),
        AiProvider::Api => entered.api_key.trim(),
        _ => "",
    }
    .to_string();
    if connection == AiProvider::Api && !typed_key.is_empty() {
        return Ok(ProviderConfig::Api {
            provider,
            api_key: typed_key,
            model: model.trim().to_string(),
        });
    }
    if connection == AiProvider::Anthropic && !typed_key.is_empty() {
        // `model_for` refuses for want of a saved key before it could be
        // told about this one, so this answers in its place.
        return Ok(ProviderConfig::Anthropic {
            api_key: typed_key,
            model: model.trim().to_string(),
        });
    }
    let mut config = assistant::model_for(&ai, Feature::Assistant)?;
    if let ProviderConfig::OpenAiCompatible { api_key, .. } = &mut config
        && !typed_key.is_empty()
    {
        *api_key = Some(typed_key);
    }
    Ok(config)
}

/// What the Test button asks: the model a feature already runs on there.
pub fn test_config(
    ai: &AiSettings,
    entered: &Entered,
    connection: AiProvider,
) -> Result<ProviderConfig, String> {
    config(ai, entered, connection, &test_model(ai, connection))
}

/// An error as a sentence, since the errors start in lower case.
pub fn sentence(err: &dyn Display) -> String {
    let text = err.to_string();
    let mut chars = text.chars();
    let start: String = match chars.next() {
        Some(first) => first.to_uppercase().collect(),
        None => return text,
    };
    format!("{start}{}.", chars.as_str().trim_end_matches('.'))
}

/// The change made by choosing the `index`th connection of a feature's
/// row. Staying on a connection keeps the model already chosen there;
/// moving to another starts from the assistant's model on it, which is a
/// model that connection has.
pub fn choose_use(ai: &AiSettings, feature: Feature, index: usize) -> Option<Change> {
    let choice = feature.choices().into_iter().nth(index)?;
    let choice = match choice {
        Use::SameAsAssistant => Use::SameAsAssistant,
        Use::Model { connection, .. } => {
            let model = match ai.use_for(feature) {
                Use::Model {
                    connection: was,
                    model,
                } if was == connection => model,
                _ => ai.model_on(connection).to_string(),
            };
            Use::Model { connection, model }
        }
    };
    Some(Change::Ai(AiChange::Use { feature, choice }))
}

#[cfg(test)]
mod tests;
