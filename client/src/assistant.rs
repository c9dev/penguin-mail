//! The assistant: which model to use, what it may do, and how its tool
//! calls reach the window. The GTK pane lives in `mailrs::ui::assistant`.

pub mod chat;
pub mod external;
mod host;
pub mod pane;
pub mod language;
pub mod links;
pub mod markdown;
pub mod models;
mod prompt;
pub mod reading;
pub mod relay;
pub mod run;
pub mod sources;
pub mod turn;
pub mod words;
pub mod writing;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

use mailrs_ai::{ApiProvider, ProviderConfig};
use mailrs_gmail::{KeyringTokenStore, TokenStore};

pub use host::{Host, ToolRequest};
pub use mailrs_ai::ToolOutcome;
pub use prompt::SYSTEM_PROMPT;

use crate::settings::{AiProvider, AiSettings, Feature};
use mailrs_domain::translate::{fill, gettext};

/// The keyring service that holds the assistant's API keys.
const KEY_SERVICE: &str = "mailrs-ai";

/// Keyring entry names, one per service that takes a key.
pub const LOCAL_KEY: &str = "local";
pub const ANTHROPIC_KEY: &str = "anthropic";
pub const BRAVE_KEY: &str = "brave-search";
pub const KEENABLE_KEY: &str = "keenable-search";

fn keys() -> KeyringTokenStore {
    KeyringTokenStore::with_service(KEY_SERVICE)
}

/// Keys read from the keyring, so the GTK thread never waits on it.
static CACHE: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);

/// Set by a test that saves keys, so nothing reaches the person's own
/// keyring: a save then changes the cache and no more.
#[cfg(any(test, feature = "fake"))]
static MEMORY_ONLY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Set by a test that wants the keyring to refuse a write.
#[cfg(any(test, feature = "fake"))]
static REFUSE_WRITES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Makes every key write fail (or work again), for tests of the line that
/// says a key was not kept.
#[cfg(any(test, feature = "fake"))]
pub fn refuse_key_writes(refuse: bool) {
    REFUSE_WRITES.store(refuse, std::sync::atomic::Ordering::SeqCst);
}

/// Keeps every key this process saves in memory from now on, for tests.
#[cfg(any(test, feature = "fake"))]
pub fn keep_keys_in_memory() {
    MEMORY_ONLY.store(true, std::sync::atomic::Ordering::SeqCst);
}

/// Forgets every key the cache holds, for tests that save some.
#[cfg(any(test, feature = "fake"))]
pub fn forget_keys() {
    *CACHE
        .lock()
        .expect("the key cache lock is never poisoned") = Some(HashMap::new());
}

/// Reads every key from the keyring on a background thread. Call once at
/// startup; until it finishes, no key is known.
pub fn preload_keys() {
    std::thread::spawn(|| {
        let store = keys();
        let names = [LOCAL_KEY, ANTHROPIC_KEY, BRAVE_KEY, KEENABLE_KEY]
            .map(str::to_string)
            .into_iter()
            .chain(ApiProvider::ALL.map(ApiProvider::key_name));
        let found: HashMap<String, String> = names
            .filter_map(|name| {
                let key = store.load(&name).ok().flatten()?;
                (!key.is_empty()).then_some((name, key))
            })
            .collect();
        let mut cache = CACHE.lock().expect("the key cache lock is never poisoned");
        // Keys saved while loading win over what the keyring had.
        let mut merged = found;
        merged.extend(cache.take().unwrap_or_default());
        *cache = Some(merged);
    });
}

/// A stored API key, or `None` when there is none or it hasn't loaded yet.
pub fn load_key(name: &str) -> Option<String> {
    CACHE
        .lock()
        .expect("the key cache lock is never poisoned")
        .as_ref()
        .and_then(|keys| keys.get(name).cloned())
}

/// A stored key, read from the keyring itself when the startup preload did
/// not cover it, as for an MCP server's token. It can wait on the keyring,
/// so it belongs off the GTK thread.
pub fn read_key(name: &str) -> Option<String> {
    if let Some(key) = load_key(name) {
        return Some(key);
    }
    // A test that keeps its keys in memory has no keyring to ask.
    #[cfg(any(test, feature = "fake"))]
    if MEMORY_ONLY.load(std::sync::atomic::Ordering::SeqCst) {
        return None;
    }
    let key = keys().load(name).ok().flatten().filter(|k| !k.is_empty())?;
    CACHE
        .lock()
        .expect("the key cache lock is never poisoned")
        .get_or_insert_with(HashMap::new)
        .insert(name.to_string(), key.clone());
    Some(key)
}

/// Carries a stored key to another name. The keyring is asked in the
/// background, and the old key goes only once the new one is kept, so a
/// keyring that refuses either step does not cost the person the key.
pub fn move_key(from: &str, to: &str) {
    let (from, to) = (from.to_string(), to.to_string());
    let carry = move || {
        let Some(key) = read_key(&from) else { return };
        let newer = {
            let mut cache = CACHE.lock().expect("the key cache lock is never poisoned");
            let keys = cache.get_or_insert_with(HashMap::new);
            let newer = keys.contains_key(&to);
            keys.entry(to.clone()).or_insert_with(|| key.clone());
            newer
        };
        // A key saved under the new name meanwhile is the one to keep.
        if newer {
            return save_key(&from, "");
        }
        #[cfg(any(test, feature = "fake"))]
        if MEMORY_ONLY.load(std::sync::atomic::Ordering::SeqCst) {
            return save_key(&from, "");
        }
        match keys().save(&to, &key) {
            Ok(()) => save_key(&from, ""),
            Err(err) => tracing::warn!(error = %err, "could not move the assistant's API key"),
        }
    };
    #[cfg(any(test, feature = "fake"))]
    if MEMORY_ONLY.load(std::sync::atomic::Ordering::SeqCst) {
        return carry();
    }
    std::thread::spawn(carry);
}

/// Puts a key in the cache, or takes it out when empty.
fn remember_key(name: &str, key: &str) {
    let mut cache = CACHE.lock().expect("the key cache lock is never poisoned");
    let keys = cache.get_or_insert_with(HashMap::new);
    if key.is_empty() {
        keys.remove(name);
    } else {
        keys.insert(name.to_string(), key.to_string());
    }
}

/// Writes a key to the keyring, or deletes it when empty, and says why a
/// refusal was one. A test that keeps keys in memory never reaches it.
fn write_keyring(name: &str, key: &str) -> Result<(), String> {
    #[cfg(any(test, feature = "fake"))]
    {
        if REFUSE_WRITES.load(std::sync::atomic::Ordering::SeqCst) {
            return Err("the keychain refused".to_string());
        }
        if MEMORY_ONLY.load(std::sync::atomic::Ordering::SeqCst) {
            return Ok(());
        }
    }
    let store = keys();
    let result = if key.is_empty() {
        store.delete(name)
    } else {
        store.save(name, key)
    };
    result.map_err(|err| err.to_string())
}

/// Stores an API key, or removes it when empty. The keyring write happens
/// in the background.
pub fn save_key(name: &str, key: &str) {
    let (name, key) = (name.to_string(), key.trim().to_string());
    remember_key(&name, &key);
    std::thread::spawn(move || {
        if let Err(err) = write_keyring(&name, &key) {
            tracing::warn!(error = %err, "could not store the assistant's API key");
        }
    });
}

/// Stores an API key as `save_key` does, but waits for the keyring and
/// says when it refused. The key still works until the app quits, since the
/// cache holds it. It can wait on the keyring, so it belongs off the thread
/// that draws.
pub fn store_key(name: &str, key: &str) -> Result<(), String> {
    let key = key.trim();
    remember_key(name, key);
    write_keyring(name, key)
}

/// The model a feature runs on, with keys from the keyring. This is the one
/// way to a `ProviderConfig`, so every feature names itself and gets the
/// model chosen for it on the AI page.
pub fn model_for(ai: &AiSettings, feature: Feature) -> Result<ProviderConfig, String> {
    let (connection, model) = ai.resolved(feature);
    let model = model.trim().to_string();
    match connection {
        AiProvider::Off => Err(match feature {
            Feature::Assistant => gettext("The assistant is off. Choose a model in Preferences."),
            Feature::Translation => {
                gettext("Translation has no model. Choose one in Preferences, on the AI page.")
            }
            Feature::Unsubscribe => {
                gettext("Unsubscribing has no model. Choose one in Preferences, on the AI page.")
            }
            Feature::Bookings => {
                gettext("Reading bookings has no model. Choose one in Preferences, on the AI page.")
            }
        }),
        AiProvider::Local => {
            if model.is_empty() {
                return Err(gettext(
                    "Choose a model for the local server in Preferences.",
                ));
            }
            Ok(ProviderConfig::OpenAiCompatible {
                base_url: ai.base_url.trim().to_string(),
                api_key: load_key(LOCAL_KEY),
                model,
            })
        }
        AiProvider::Anthropic => {
            let api_key = load_key(ANTHROPIC_KEY)
                .or_else(|| std::env::var("ANTHROPIC_API_KEY").ok())
                .ok_or_else(|| gettext("Add an Anthropic API key in Preferences."))?;
            Ok(ProviderConfig::Anthropic { api_key, model })
        }
        AiProvider::Api => {
            let provider = ai.api_provider;
            if model.is_empty() {
                return Err(fill(
                    &gettext("Choose a model for {provider} in Preferences."),
                    &[("provider", provider.name())],
                ));
            }
            let api_key = load_key(&provider.key_name())
                .or_else(|| provider.env_key())
                .ok_or_else(|| {
                    fill(
                        &gettext("Add a {provider} API key in Preferences."),
                        &[("provider", provider.name())],
                    )
                })?;
            Ok(ProviderConfig::Api {
                provider,
                api_key,
                model,
            })
        }
        cli @ (AiProvider::Grok | AiProvider::Copilot | AiProvider::OpenCode) => {
            let tool = cli.cli().expect("these connections are CLIs");
            // OpenCode's default model is a free tier that runs out.
            if tool == mailrs_ai::CliTool::OpenCode && model.is_empty() {
                return Err(fill(
                    &gettext("Choose a model for {provider} in Preferences."),
                    &[("provider", tool.name())],
                ));
            }
            let command = mailrs_ai::find_program(tool.program()).ok_or_else(|| {
                fill(
                    &gettext("{tool} is not installed. Install it and sign in, then try again."),
                    &[("tool", tool.name())],
                )
            })?;
            Ok(ProviderConfig::Cli {
                tool,
                command,
                model: Some(model).filter(|m| !m.is_empty()),
            })
        }
        AiProvider::ClaudeCode => {
            let saved = ai.claude_command.trim();
            let command = if saved.is_empty() {
                mailrs_ai::find_program("claude").ok_or_else(missing_claude)?
            } else {
                PathBuf::from(saved)
            };
            Ok(ProviderConfig::ClaudeCode {
                command,
                model: Some(model).filter(|m| !m.is_empty()),
            })
        }
    }
}

/// Whether the assistant has a model to answer with, as far as the
/// settings say: a connection other than Off, and for a local server a
/// model named. The keyring is not read, so asking costs nothing; a
/// missing key shows in the pane when the question goes.
pub fn offers_summary(ai: &AiSettings) -> bool {
    match ai.resolved(Feature::Assistant) {
        (AiProvider::Off, _) => false,
        (AiProvider::Local | AiProvider::Api | AiProvider::OpenCode, model) => {
            !model.trim().is_empty()
        }
        _ => true,
    }
}

/// Whether a header bar's assistant toggle should show, and whether it
/// should show pressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AssistantToggle {
    /// Shown under the same condition Summarize offers itself
    /// ([`offers_summary`]): hidden while the assistant is off in
    /// Preferences.
    pub visible: bool,
    /// Pressed while the assistant's panel is open.
    pub pressed: bool,
}

/// The reading pane's and the calendar's assistant toggle, from the
/// assistant's settings and whether its panel is open now.
pub fn assistant_toggle(ai: &AiSettings, panel_open: bool) -> AssistantToggle {
    AssistantToggle {
        visible: offers_summary(ai),
        pressed: panel_open,
    }
}

/// `text` with every character a label would hide or misread swapped for a
/// visible `⟨U+XXXX⟩` mark: control characters (GTK stops reading at a zero
/// byte) and the invisible and direction-changing ones. Line breaks and tabs
/// stay. Every approval question goes through this before it is shown.
pub fn show_marks(text: &str) -> String {
    let mut shown = String::with_capacity(text.len());
    for c in text.chars() {
        if mailrs_mime::is_hidden(c) && !matches!(c, '\n' | '\r' | '\t') {
            shown.push_str(&format!("⟨U+{:04X}⟩", c as u32));
        } else {
            shown.push(c);
        }
    }
    shown
}

pub fn missing_claude() -> String {
    if cfg!(feature = "packaging-snap") {
        gettext("Copy Claude Code into the snap's common folder and sign in inside the snap.")
    } else {
        gettext("Claude Code is not installed. Install it and sign in, then try again.")
    }
}

/// An explicit request about the conversation on screen.
#[derive(Clone, Copy)]
pub enum Analysis {
    Summarize,
    Explain,
}

impl Analysis {
    pub fn question(self) -> String {
        match self {
            Self::Summarize => gettext("Summarize this conversation"),
            Self::Explain => gettext("Explain this conversation"),
        }
    }
}

pub struct AnalysisContext {
    pub text: String,
    pub truncated: bool,
}

const ANALYSIS_MESSAGE_CHARS: usize = 8_000;
// Count serialized bytes so headers, JSON escaping and message count share the cap.
const ANALYSIS_CONTEXT_BYTES: usize = 64_000;

/// Snapshot only the messages being displayed, without model-directed reads.
pub fn analysis_context(
    thread: &crate::open_thread::OpenThread,
) -> Result<AnalysisContext, String> {
    let mut messages = Vec::new();
    let mut truncated = false;
    let mut full = false;
    let mut bytes = r#"{"messages":[],"truncated":false}"#.len();
    for message in thread.messages.iter().filter(|message| {
        thread
            .only_message
            .as_ref()
            .is_none_or(|only| only == &message.id)
    }) {
        let body = thread
            .bodies
            .get(&message.id)
            .and_then(|body| body.as_ref().ok())
            .ok_or_else(|| {
                gettext("Wait for the conversation to finish loading, then try again.")
            })?;
        if full {
            continue;
        }
        let mut text = crate::compose::body_text(body);
        let cut = text
            .char_indices()
            .nth(ANALYSIS_MESSAGE_CHARS)
            .map(|(index, _)| index);
        if let Some(index) = cut {
            text.truncate(index);
            truncated = true;
        }
        let entry = serde_json::json!({
            "from": message.from,
            "to": message.to,
            "date": message.date,
            "subject": message.subject,
            "text": text,
            "truncated": cut.is_some(),
        });
        let size = entry.to_string().len() + usize::from(!messages.is_empty());
        if bytes + size > ANALYSIS_CONTEXT_BYTES {
            if messages.is_empty() {
                return Err(gettext("This message's headers are too large to analyze."));
            }
            truncated = true;
            full = true;
        } else {
            bytes += size;
            messages.push(entry);
        }
    }
    if messages.is_empty() {
        return Err(gettext("Open a conversation first."));
    }
    Ok(AnalysisContext {
        text: serde_json::json!({"messages": messages, "truncated": truncated}).to_string(),
        truncated,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::Use;

    #[test]
    fn a_question_shows_control_and_hidden_characters_as_marks() {
        assert_eq!(show_marks("Minutes\u{0}x"), "Minutes⟨U+0000⟩x");
        assert_eq!(show_marks("a\u{202E}b\u{200B}"), "a⟨U+202E⟩b⟨U+200B⟩");
        assert_eq!(show_marks("a\u{00AD}b\u{061C}"), "a⟨U+00AD⟩b⟨U+061C⟩");
        assert_eq!(show_marks("one\n\ttwo é"), "one\n\ttwo é");
    }

    #[test]
    fn with_no_model_a_feature_says_so_rather_than_failing() {
        let off = AiSettings::default();
        assert!(matches!(off.provider, AiProvider::Off));
        let problem = model_for(&off, Feature::Translation)
            .expect_err("a provider that is off has nowhere to send");
        assert!(problem.contains("Preferences"), "{problem}");
    }

    #[test]
    fn analysis_reads_only_displayed_messages_and_requires_their_bodies() {
        use mailrs_domain::{MessageBody, MessageMeta, Target};
        let message = |id: &str| -> MessageMeta {
            serde_json::from_value(serde_json::json!({
                "account_id": 1, "id": id, "thread_id": "thread",
                "rfc822_msgid": null, "from": null, "to": [], "cc": [],
                "subject": "Subject", "date": 0, "snippet": "Not the full message",
                "size": 0, "has_attachments": false
            }))
            .unwrap()
        };
        let mut thread = crate::open_thread::OpenThread::new(
            &Target::thread(1, "thread"),
            "Subject".into(),
            vec![message("shown"), message("other")],
            HashMap::new(),
            vec![],
        );
        assert!(analysis_context(&thread).is_err());
        let body: MessageBody = serde_json::from_value(serde_json::json!({
            "text": "Displayed mail", "attachments": []
        }))
        .unwrap();
        thread
            .bodies
            .insert("shown".into(), Ok(std::sync::Arc::new(body)));
        assert!(
            analysis_context(&thread).is_err(),
            "the second body is missing"
        );
        thread.only_message = Some("shown".into());
        let context = analysis_context(&thread).unwrap();
        let value: serde_json::Value = serde_json::from_str(&context.text).unwrap();
        assert_eq!(value["messages"].as_array().unwrap().len(), 1);
        assert_eq!(value["messages"][0]["text"], "Displayed mail");
        thread.only_message = Some("absent".into());
        assert!(analysis_context(&thread).is_err());
    }

    #[test]
    fn analysis_bounds_long_bodies_and_serialized_conversations() {
        use mailrs_domain::{MessageBody, MessageMeta, Target};
        let mut thread = crate::open_thread::OpenThread::new(
            &Target::thread(1, "thread"),
            String::new(),
            vec![],
            HashMap::new(),
            vec![],
        );
        let message: MessageMeta = serde_json::from_value(serde_json::json!({
            "account_id": 1, "id": "0", "thread_id": "thread",
            "rfc822_msgid": null, "from": null, "to": [], "cc": [],
            "subject": "Subject", "date": 0, "snippet": "", "size": 0,
            "has_attachments": false
        }))
        .unwrap();
        let body = |text: String| -> std::sync::Arc<MessageBody> {
            std::sync::Arc::new(
                serde_json::from_value(serde_json::json!({
                    "text": text, "attachments": []
                }))
                .unwrap(),
            )
        };
        thread.messages.push(message.clone());
        // The old reader kept 8,000 characters; multibyte text must stay valid.
        thread
            .bodies
            .insert("0".into(), Ok(body("é🦀".repeat(52_000))));
        let context = analysis_context(&thread).unwrap();
        let value: serde_json::Value = serde_json::from_str(&context.text).unwrap();
        assert!(context.truncated);
        assert_eq!(value["truncated"], true);
        assert_eq!(value["messages"][0]["truncated"], true);
        assert_eq!(
            value["messages"][0]["text"]
                .as_str()
                .unwrap()
                .chars()
                .count(),
            ANALYSIS_MESSAGE_CHARS
        );
        assert!(context.text.len() <= ANALYSIS_CONTEXT_BYTES);

        thread
            .bodies
            .insert("0".into(), Ok(body("x".repeat(ANALYSIS_MESSAGE_CHARS))));
        assert!(!analysis_context(&thread).unwrap().truncated);
        // Escaping and large headers count, even when every body is within its limit.
        for index in 1..100 {
            let mut message = message.clone();
            message.id = index.to_string();
            message.subject = "\"\\".repeat(1_000);
            thread.bodies.insert(
                message.id.clone(),
                Ok(body("\u{1}".repeat(ANALYSIS_MESSAGE_CHARS))),
            );
            thread.messages.push(message);
        }
        let context = analysis_context(&thread).unwrap();
        let value: serde_json::Value = serde_json::from_str(&context.text).unwrap();
        let included = value["messages"].as_array().unwrap();
        assert!(context.truncated);
        assert!(included.len() > 1 && included.len() < thread.messages.len());
        assert!(context.text.len() <= ANALYSIS_CONTEXT_BYTES);
        assert_eq!(value["messages"][1]["truncated"], false);
        thread.bodies.remove("99");
        assert!(
            analysis_context(&thread).is_err(),
            "even omitted messages must have finished loading"
        );
        thread.only_message = Some("0".into());
        assert!(!analysis_context(&thread).unwrap().truncated);
        thread.messages[0].subject = "x".repeat(ANALYSIS_CONTEXT_BYTES);
        assert!(
            analysis_context(&thread).is_err(),
            "oversized headers must not bypass the budget"
        );
    }

    fn local(model: &str) -> AiSettings {
        AiSettings {
            provider: AiProvider::Local,
            base_url: "http://127.0.0.1:1234/v1".into(),
            local_model: model.into(),
            ..AiSettings::default()
        }
    }

    fn model_of(config: ProviderConfig) -> String {
        match config {
            ProviderConfig::OpenAiCompatible { model, .. } => model,
            other => panic!("expected the local server, got {other:?}"),
        }
    }

    #[test]
    fn a_feature_following_the_assistant_gets_the_assistants_model() {
        let ai = local("qwen3");
        assert_eq!(ai.use_for(Feature::Translation), Use::SameAsAssistant);
        assert_eq!(
            model_for(&ai, Feature::Translation),
            model_for(&ai, Feature::Assistant)
        );
        assert_eq!(
            model_of(model_for(&ai, Feature::Translation).unwrap()),
            "qwen3"
        );
    }

    #[test]
    fn a_feature_with_a_model_of_its_own_gets_that_one() {
        let mut ai = local("qwen3");
        ai.set_use(
            Feature::Translation,
            Use::Model {
                connection: AiProvider::Local,
                model: " gemma-3 ".into(),
            },
        );
        assert_eq!(
            model_of(model_for(&ai, Feature::Translation).unwrap()),
            "gemma-3"
        );
        assert_eq!(
            model_of(model_for(&ai, Feature::Assistant).unwrap()),
            "qwen3"
        );
    }

    #[test]
    fn a_feature_can_be_off_while_the_assistant_runs() {
        let mut ai = local("qwen3");
        ai.set_use(
            Feature::Translation,
            Use::Model {
                connection: AiProvider::Off,
                model: String::new(),
            },
        );
        let problem = model_for(&ai, Feature::Translation).expect_err("translation is off");
        assert!(problem.contains("Translation"), "{problem}");
        assert!(model_for(&ai, Feature::Assistant).is_ok());
    }

    #[test]
    fn with_the_assistant_off_a_follower_says_it_has_no_model() {
        let ai = AiSettings::default();
        for feature in Feature::ALL {
            let problem = model_for(&ai, feature).expect_err("nothing is chosen");
            assert!(problem.contains("Preferences"), "{feature:?}: {problem}");
        }
    }

    #[test]
    fn a_local_server_needs_a_model_name() {
        let problem = model_for(&local("  "), Feature::Assistant).expect_err("no model");
        assert!(problem.contains("local server"), "{problem}");
    }

    fn on_api(provider: ApiProvider, model: &str) -> AiSettings {
        let mut ai = AiSettings {
            provider: AiProvider::Api,
            api_provider: provider,
            ..AiSettings::default()
        };
        ai.api_models.insert(provider, model.into());
        ai
    }

    #[test]
    fn an_api_connection_uses_the_key_saved_for_its_provider() {
        CACHE
            .lock()
            .unwrap()
            .get_or_insert_with(HashMap::new)
            .insert(ApiProvider::Mistral.key_name(), "saved-key".into());
        assert_eq!(
            model_for(
                &on_api(ApiProvider::Mistral, " mistral-large "),
                Feature::Assistant
            ),
            Ok(ProviderConfig::Api {
                provider: ApiProvider::Mistral,
                api_key: "saved-key".into(),
                model: "mistral-large".into(),
            })
        );
        // The same key is not another provider's.
        let other = model_for(&on_api(ApiProvider::Fireworks, "m"), Feature::Assistant);
        if ApiProvider::Fireworks.env_key().is_none() {
            let problem = other.expect_err("no Fireworks key");
            assert!(problem.contains("Fireworks"), "{problem}");
        }
    }

    #[test]
    fn an_api_connection_and_opencode_need_a_model_name() {
        let problem =
            model_for(&on_api(ApiProvider::OpenAi, " "), Feature::Assistant).expect_err("no model");
        assert!(problem.contains("OpenAI"), "{problem}");
        let ai = AiSettings {
            provider: AiProvider::OpenCode,
            ..AiSettings::default()
        };
        let problem = model_for(&ai, Feature::Assistant).expect_err("no model");
        assert!(problem.contains("OpenCode"), "{problem}");
        assert!(!offers_summary(&ai));
        assert!(!offers_summary(&on_api(ApiProvider::OpenAi, "")));
        assert!(offers_summary(&on_api(ApiProvider::OpenAi, "gpt-6.2-sol")));
        let grok = AiSettings {
            provider: AiProvider::Grok,
            ..AiSettings::default()
        };
        assert!(offers_summary(&grok), "Grok has a default model");
    }

    #[test]
    fn summarize_waits_for_an_assistant_with_a_model() {
        let mut ai = crate::settings::AiSettings::default();
        assert!(!offers_summary(&ai), "the assistant starts off");
        ai.provider = crate::settings::AiProvider::Local;
        assert!(!offers_summary(&ai), "a local server with no model named");
        ai.local_model = "qwen3".into();
        assert!(offers_summary(&ai));
        ai.provider = crate::settings::AiProvider::Anthropic;
        assert!(offers_summary(&ai));
    }

    #[test]
    fn the_assistant_toggle_hides_while_the_assistant_is_off() {
        let ai = crate::settings::AiSettings::default();
        assert_eq!(
            assistant_toggle(&ai, false),
            AssistantToggle {
                visible: false,
                pressed: false
            }
        );
    }

    #[test]
    fn the_assistant_toggle_shows_and_follows_the_panel_once_the_assistant_has_a_model() {
        let ai = crate::settings::AiSettings {
            provider: crate::settings::AiProvider::Anthropic,
            ..Default::default()
        };
        assert_eq!(
            assistant_toggle(&ai, false),
            AssistantToggle {
                visible: true,
                pressed: false
            }
        );
        assert_eq!(
            assistant_toggle(&ai, true),
            AssistantToggle {
                visible: true,
                pressed: true
            }
        );
    }
}
