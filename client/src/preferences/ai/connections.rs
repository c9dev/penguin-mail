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
use std::path::PathBuf;

pub use mailrs_ai::{AiError, ApiProvider, Detected, detect};
use mailrs_ai::{CliTool, Model, ModelList, ProviderConfig};
use mailrs_domain::translate::{fill, fill_plural, gettext};

use crate::assistant::{self, ANTHROPIC_KEY, LOCAL_KEY};
pub use crate::settings::AiProvider;
use crate::settings::{AiChange, AiSettings, Change, Choice, Feature, Use};

/// A connection's name in a call: stable, and not a translated word.
pub fn connection_key(connection: AiProvider) -> &'static str {
    match connection {
        AiProvider::Off => "off",
        AiProvider::Local => "local",
        AiProvider::Anthropic => "anthropic",
        AiProvider::ClaudeCode => "claude-code",
        AiProvider::Grok => "grok",
        AiProvider::Copilot => "copilot",
        AiProvider::OpenCode => "opencode",
        AiProvider::Api => "api",
    }
}

pub fn connection_of(key: &str) -> Option<AiProvider> {
    AiProvider::ALL
        .iter()
        .copied()
        .find(|connection| connection_key(*connection) == key)
}

/// A feature's name in a call.
pub fn feature_key(feature: Feature) -> &'static str {
    match feature {
        Feature::Assistant => "assistant",
        Feature::Translation => "translation",
        Feature::Unsubscribe => "unsubscribe",
        Feature::Bookings => "bookings",
    }
}

pub fn feature_of(key: &str) -> Option<Feature> {
    Feature::ALL
        .into_iter()
        .find(|feature| feature_key(*feature) == key)
}

/// Where the programs a connection runs through were found, and which keys
/// the keyring holds. Built once per look at the page; tests build their own.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Where {
    pub claude: Option<PathBuf>,
    pub cli: Vec<(CliTool, Option<PathBuf>)>,
    /// The names of the keys that are saved.
    pub saved: Vec<String>,
}

impl Where {
    /// Looks on this computer. The key cache is what the startup preload
    /// read, so a read the keychain refused is simply not there.
    pub fn look() -> Where {
        let names = [
            LOCAL_KEY.to_string(),
            ANTHROPIC_KEY.to_string(),
            assistant::BRAVE_KEY.to_string(),
            assistant::KEENABLE_KEY.to_string(),
        ]
        .into_iter()
            .chain(ApiProvider::ALL.map(ApiProvider::key_name));
        Where {
            claude: mailrs_ai::find_program("claude"),
            cli: CliTool::ALL
                .into_iter()
                .map(|tool| (tool, mailrs_ai::find_program(tool.program())))
                .collect(),
            saved: names
                .filter(|name| assistant::load_key(name).is_some())
                .collect(),
        }
    }

    pub fn has_key(&self, name: &str) -> bool {
        self.saved.iter().any(|saved| saved == name)
    }

    fn program(&self, tool: CliTool) -> Option<&PathBuf> {
        self.cli
            .iter()
            .find(|(t, _)| *t == tool)
            .and_then(|(_, path)| path.as_ref())
    }
}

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

/// The whole group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connections {
    pub title: String,
    pub description: String,
    pub rows: Vec<ConnectionRow>,
}

/// One connection and the fields that set it up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionRow {
    pub key: String,
    pub label: String,
    pub subtitle: String,
    pub address: Option<AddressField>,
    pub key_field: Option<KeyField>,
    pub provider: Option<ProviderField>,
    pub test_title: String,
    pub test_label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddressField {
    pub title: String,
    pub value: String,
}

/// A key field. The key itself never leaves the keyring.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyField {
    pub title: String,
    pub saved: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderField {
    pub title: String,
    pub labels: Vec<String>,
    pub selected: usize,
}

/// The key a connection saves under, for the provider shown. None for a
/// connection with no key.
pub fn key_name(ai: &AiSettings, connection: AiProvider, shown: Option<usize>) -> Option<String> {
    match connection {
        AiProvider::Local => Some(LOCAL_KEY.to_string()),
        AiProvider::Anthropic => Some(ANTHROPIC_KEY.to_string()),
        AiProvider::Api => Some(provider_shown(ai, shown).key_name()),
        _ => None,
    }
}

fn provider_shown(ai: &AiSettings, shown: Option<usize>) -> ApiProvider {
    shown
        .and_then(|at| ApiProvider::ALL.get(at).copied())
        .unwrap_or(ai.api_provider)
}

/// What saving `text` did, for the toast.
pub fn saved_words(text: &str) -> String {
    if text.trim().is_empty() {
        gettext("Removed the key")
    } else {
        gettext("Saved in the keyring")
    }
}

/// What a key the keychain refused says, for the line under the field. The
/// key works until the app quits.
pub fn not_kept_words(reason: &str) -> String {
    fill(
        &gettext("Could not keep the key in the keychain ({reason}). It works until you quit."),
        &[("reason", reason)],
    )
}

fn key_state(saved: bool) -> String {
    if saved {
        gettext("Key saved in the keyring")
    } else {
        gettext("No key saved")
    }
}

/// What a coding-agent CLI's row says: where it was found, or how to get it.
fn cli_subtitle(tool: CliTool, found: &Where) -> String {
    let Some(path) = found.program(tool) else {
        return fill(
            &gettext("Not found. Install {tool} and sign in by running {command}."),
            &[("tool", tool.name()), ("command", tool.sign_in_hint())],
        );
    };
    fill(
        &gettext("Uses your {tool} login through {path}"),
        &[("tool", tool.name()), ("path", &path.display().to_string())],
    )
}

/// The hosted API's subtitle and key field title for the provider shown.
fn api_lines(provider: ApiProvider, saved: bool) -> (String, String) {
    let state = if saved {
        gettext("Key saved in the keyring")
    } else if provider.env_key().is_some() {
        fill(
            &gettext("Using the key in {variable}"),
            &[("variable", provider.env_var())],
        )
    } else {
        gettext("No key saved")
    };
    let title = if saved {
        fill(
            &gettext("{provider} API Key (Saved)"),
            &[("provider", provider.name())],
        )
    } else {
        fill(
            &gettext("{provider} API Key"),
            &[("provider", provider.name())],
        )
    };
    (format!("{}: {state}", provider.name()), title)
}

pub fn connections(ai: &AiSettings, found: &Where) -> Connections {
    let row = |connection: AiProvider, subtitle: String| ConnectionRow {
        key: connection_key(connection).into(),
        label: connection.label(),
        subtitle,
        address: None,
        key_field: None,
        provider: None,
        test_title: gettext("Test the Connection"),
        test_label: gettext("Test"),
    };
    let mut rows = Vec::new();
    rows.push(ConnectionRow {
        address: Some(AddressField {
            title: gettext("Server Address"),
            value: ai.base_url.clone(),
        }),
        key_field: Some(KeyField {
            title: gettext("API Key (Optional)"),
            saved: found.has_key(LOCAL_KEY),
        }),
        ..row(AiProvider::Local, ai.base_url.clone())
    });
    let anthropic_saved = found.has_key(ANTHROPIC_KEY);
    rows.push(ConnectionRow {
        key_field: Some(KeyField {
            title: if anthropic_saved {
                gettext("Anthropic API Key (Saved)")
            } else {
                gettext("Anthropic API Key")
            },
            saved: anthropic_saved,
        }),
        ..row(AiProvider::Anthropic, key_state(anthropic_saved))
    });
    rows.push(row(
        AiProvider::ClaudeCode,
        match &found.claude {
            Some(path) => fill(
                &gettext("Uses your Claude subscription through {path}"),
                &[("path", &path.display().to_string())],
            ),
            None => assistant::missing_claude(),
        },
    ));
    for tool in CliTool::ALL {
        rows.push(row(AiProvider::of_cli(tool), cli_subtitle(tool, found)));
    }
    let provider = ai.api_provider;
    let saved = found.has_key(&provider.key_name());
    let (subtitle, title) = api_lines(provider, saved);
    rows.push(ConnectionRow {
        key_field: Some(KeyField { title, saved }),
        provider: Some(ProviderField {
            title: gettext("Provider"),
            labels: ApiProvider::ALL
                .iter()
                .map(|p| p.name().to_string())
                .collect(),
            selected: ApiProvider::ALL
                .iter()
                .position(|p| *p == provider)
                .unwrap_or(0),
        }),
        ..row(AiProvider::Api, subtitle)
    });
    Connections {
        title: gettext("Connections"),
        description: format!(
            "{} {}",
            gettext(
                "A local server is LM Studio, Ollama, or any server with OpenAI's API. Local \
                 models keep your mail on this computer. With Anthropic or a Claude \
                 subscription, what a feature reads goes to Anthropic.",
            ),
            gettext(
                "With Grok, Copilot, OpenCode, or an API key, what a feature reads \
                 goes to the provider you choose.",
            ),
        ),
        rows,
    }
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

/// What the model list asks, with a model name standing in, for asking a
/// server what it offers before a model has been chosen.
pub fn listing_config(
    ai: &AiSettings,
    entered: &Entered,
    connection: AiProvider,
) -> Result<ProviderConfig, String> {
    config(ai, entered, connection, "list")
}

/// Keeps the address typed for the local server, once a server answered
/// there. Until then a wrong one must not replace the one that works.
pub fn keep_address(ai: &AiSettings, entered: &Entered) -> Option<Change> {
    let address = entered.base_url.trim().trim_end_matches('/');
    let new = !address.is_empty() && address != ai.base_url;
    new.then(|| Change::Ai(AiChange::BaseUrl(address.to_string())))
}

/// A one-line check that the provider answers.
pub async fn test(config: &ProviderConfig) -> Result<String, AiError> {
    mailrs_ai::test(config).await
}

/// The toast a test ends in.
pub fn test_words(result: Result<String, AiError>) -> String {
    match result {
        Ok(answer) => answer,
        Err(err) => fill(
            &gettext("No answer: {reason}"),
            &[("reason", &err.to_string())],
        ),
    }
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

/// Everything under Used For.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsedFor {
    pub title: String,
    pub description: String,
    pub rows: Vec<UseRow>,
}

/// One feature: where it runs and on which model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UseRow {
    pub key: String,
    pub title: String,
    pub description: String,
    pub connection_title: String,
    /// Same as the Assistant (for every feature but the assistant), then
    /// each connection, Off among them.
    pub connections: Vec<String>,
    pub selected: usize,
    pub model_title: String,
    pub model: String,
    /// Off and Same as the Assistant have no model to name.
    pub shows_model: bool,
    pub picker_title: String,
    pub search_title: String,
}

pub fn used_for(ai: &AiSettings) -> UsedFor {
    UsedFor {
        title: gettext("Used For"),
        description: gettext("Each feature sends what it reads to the model chosen for it."),
        rows: Feature::ALL.into_iter().map(|f| use_row(ai, f)).collect(),
    }
}

fn use_row(ai: &AiSettings, feature: Feature) -> UseRow {
    let choices = feature.choices();
    let current = ai.use_for(feature);
    let (on, model) = match &current {
        Use::Model { connection, model } => (*connection, model.clone()),
        Use::SameAsAssistant => (AiProvider::Off, String::new()),
    };
    UseRow {
        key: feature_key(feature).into(),
        title: feature.label(),
        description: feature.description(),
        connection_title: gettext("Connection"),
        connections: choices.iter().map(Use::label).collect(),
        selected: choices
            .iter()
            .position(|choice| choice.same_choice(&current))
            .unwrap_or(0),
        model_title: gettext("Model"),
        model,
        shows_model: on != AiProvider::Off,
        picker_title: gettext("Models You Can Use"),
        search_title: gettext("Search models"),
    }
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

/// The change made by typing or picking a model for a feature, on the
/// connection it runs on now. None for a feature that follows the
/// assistant or is off: it has no model of its own to name.
pub fn choose_model(ai: &AiSettings, feature: Feature, model: &str) -> Option<Change> {
    let Use::Model { connection, .. } = ai.use_for(feature) else {
        return None;
    };
    if connection == AiProvider::Off {
        return None;
    }
    Some(Change::Ai(AiChange::Use {
        feature,
        choice: Use::Model {
            connection,
            model: model.trim().to_string(),
        },
    }))
}

/// The model picker for a feature's row: what the connection offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picker {
    pub rows: Vec<PickRow>,
    /// A sentence about what the list lacks, or why it failed.
    pub note: Option<String>,
    /// The search field shows only past this many rows.
    pub searchable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickRow {
    pub id: String,
    pub name: String,
    pub alias: bool,
    pub chosen: bool,
    /// The id under the name, when it says something the name does not.
    pub subtitle: Option<String>,
}

/// More rows than this and the picker offers a search field.
pub const SEARCH_FROM: usize = 8;

/// The first entry, which empties the field. Claude Code picks its own
/// model then; the other connections need a name.
fn default_label(connection: AiProvider) -> Option<String> {
    match connection {
        AiProvider::ClaudeCode => Some(gettext("Claude Code's own default")),
        // OpenCode's own default is a free tier that runs out.
        AiProvider::Grok | AiProvider::Copilot => Some(fill(
            &gettext("{tool}'s own default"),
            &[("tool", &connection.label())],
        )),
        _ => None,
    }
}

/// What the picker shows for `listed`, marking `chosen`.
pub fn picker(connection: AiProvider, chosen: &str, listed: Result<ModelList, String>) -> Picker {
    let listed = match listed {
        Ok(listed) => listed,
        Err(problem) => {
            return Picker {
                rows: Vec::new(),
                note: Some(problem),
                searchable: false,
            };
        }
    };
    let chosen = chosen.trim();
    let mut models: Vec<Model> = Vec::new();
    if let Some(label) = default_label(connection) {
        models.push(Model::named(String::new(), label));
    }
    models.extend(listed.models.iter().cloned());
    let rows: Vec<PickRow> = models
        .iter()
        .map(|model| {
            let name = if model.name.is_empty() {
                &model.id
            } else {
                &model.name
            };
            PickRow {
                id: model.id.clone(),
                name: name.clone(),
                alias: model.alias,
                chosen: model.id == chosen,
                subtitle: (!model.id.is_empty() && model.id != *name).then(|| model.id.clone()),
            }
        })
        .collect();
    let mut notes: Vec<String> = Vec::new();
    if listed.models.is_empty() {
        notes.push(gettext(
            "This provider lists no models. Type a name in the field instead.",
        ));
    }
    if let Some(from_provider) = &listed.note {
        notes.push(from_provider.clone());
    }
    Picker {
        searchable: rows.len() > SEARCH_FROM,
        rows,
        note: (!notes.is_empty()).then(|| notes.join(" ")),
    }
}

/// True when every word of `query` is in the row's name or id.
pub fn picker_matches(row: &PickRow, query: &str) -> bool {
    let text = format!("{} {}", row.name, row.subtitle.as_deref().unwrap_or("")).to_lowercase();
    query
        .to_lowercase()
        .split_whitespace()
        .all(|word| text.contains(word))
}

/// Servers, coding-agent CLIs and API keys found on this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundGroup {
    pub title: String,
    pub looking: String,
    pub nothing_title: String,
    pub nothing_line: String,
    pub rows: Vec<FoundRow>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundRow {
    pub label: String,
    pub subtitle: String,
    /// False for a tool that is installed but not signed in: it has no Use.
    pub usable: bool,
    pub use_label: String,
    pub use_name: String,
}

pub fn found_group(items: &[Detected]) -> FoundGroup {
    FoundGroup {
        title: gettext("Found on This Computer"),
        looking: gettext("Looking for local servers, coding-agent tools, and API keys…"),
        nothing_title: gettext("Nothing found"),
        nothing_line: gettext(
            "Start LM Studio's server or Ollama, install Claude Code, \
             Grok, Copilot, or OpenCode, or set an API key variable such as \
             OPENAI_API_KEY, then open Preferences again.",
        ),
        rows: items.iter().map(found_row).collect(),
    }
}

fn found_row(item: &Detected) -> FoundRow {
    let subtitle = match item.models.len() {
        _ if item.sign_in.is_some() => fill(
            &gettext("Not signed in. Run {command} in a terminal, then open Preferences again."),
            &[("command", item.sign_in.unwrap_or_default())],
        ),
        0 => String::new(),
        1 => item.models[0].clone(),
        n => fill_plural(
            "{model} and {count} more",
            "{model} and {count} more",
            n - 1,
            &[("model", &item.models[0]), ("count", &(n - 1).to_string())],
        ),
    };
    FoundRow {
        label: item.label.clone(),
        subtitle,
        usable: item.sign_in.is_none(),
        use_label: gettext("Use"),
        use_name: fill(&gettext("Use {provider}"), &[("provider", &item.label)]),
    }
}

/// What Use does for a found item: the keys to save, the changes to make
/// in order, and the connection the assistant moves onto afterward.
#[derive(Debug, Clone, PartialEq)]
pub struct UseFound {
    pub keys: Vec<(String, String)>,
    pub changes: Vec<Change>,
    pub connection: AiProvider,
}

pub fn use_found(item: &Detected) -> UseFound {
    let first = item.models.first().cloned().unwrap_or_default();
    // The connection is saved first, so moving the assistant onto it picks
    // up the model just found.
    match item.config.clone() {
        ProviderConfig::OpenAiCompatible { base_url, .. } => UseFound {
            keys: Vec::new(),
            changes: vec![Change::Ai(AiChange::LocalServer {
                base_url,
                model: first,
            })],
            connection: AiProvider::Local,
        },
        ProviderConfig::Anthropic { api_key, .. } => UseFound {
            keys: vec![(ANTHROPIC_KEY.to_string(), api_key)],
            changes: Vec::new(),
            connection: AiProvider::Anthropic,
        },
        ProviderConfig::ClaudeCode { command, .. } => UseFound {
            keys: Vec::new(),
            changes: vec![Change::Ai(AiChange::ClaudeCommand(
                command.display().to_string(),
            ))],
            connection: AiProvider::ClaudeCode,
        },
        ProviderConfig::Cli { tool, .. } => UseFound {
            keys: Vec::new(),
            changes: Vec::new(),
            connection: AiProvider::of_cli(tool),
        },
        ProviderConfig::Api {
            provider, api_key, ..
        } => UseFound {
            keys: vec![(provider.key_name(), api_key)],
            changes: vec![Change::Ai(AiChange::ApiProvider(provider))],
            connection: AiProvider::Api,
        },
    }
}

/// The change that moves the assistant onto `connection`, as picking it in
/// the assistant's own drop-down does.
pub fn move_assistant(ai: &AiSettings, connection: AiProvider) -> Option<Change> {
    let index = Feature::Assistant.choices().iter().position(
        |choice| matches!(choice, Use::Model { connection: c, .. } if *c == connection),
    )?;
    choose_use(ai, Feature::Assistant, index)
}

/// One local server found, as a test of the page makes it.
#[cfg(any(test, feature = "fake"))]
pub fn fake_server(label: String, base_url: String, models: Vec<String>) -> Detected {
    Detected {
        label,
        config: ProviderConfig::OpenAiCompatible {
            base_url,
            api_key: None,
            model: String::new(),
        },
        models,
        sign_in: None,
    }
}

#[cfg(test)]
mod tests;
