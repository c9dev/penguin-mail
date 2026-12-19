//! Provider state and the agent loop.

mod anthropic;
mod claude_code;
mod cli;
mod handoff;
mod openai;
mod responses;
mod think;

use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;

use crate::{AgentEvent, AiError, ApiProvider, ModelList, ProviderConfig, ToolHost, ToolOutcome};

pub(crate) use anthropic::AnthropicChat;
#[cfg(test)]
pub(crate) use anthropic::list_models as anthropic_models;
#[cfg(test)]
pub(crate) use anthropic::{takes_format, thinking_request, thinks_unasked};
#[cfg(test)]
pub(crate) use claude_code::catalog_models;
pub(crate) use claude_code::{ClaudeCodeChat, claude_aliases};
pub use cli::CliTool;
pub(crate) use cli::{CliChat, signed_in};
#[cfg(test)]
pub(crate) use cli::{Ctx, copilot_servers, plan as cli_plan};
pub(crate) use openai::{OpenAiChat, model_ids};
pub(crate) use responses::ResponsesChat;
#[cfg(test)]
pub(crate) use think::{Piece, ThinkTags};

/// Longest tool preview shown in the UI, in characters.
const PREVIEW_CHARS: usize = 160;

pub(crate) enum State {
    OpenAi(OpenAiChat),
    Anthropic(AnthropicChat),
    ClaudeCode(ClaudeCodeChat),
    Cli(CliChat),
    Responses(ResponsesChat),
}

impl State {
    pub(crate) fn supports_original_documents(&self) -> bool {
        match self {
            State::ClaudeCode(_) => false,
            State::OpenAi(chat) => chat.profile.is_some(),
            _ => true,
        }
    }

    pub(crate) fn new(config: ProviderConfig, system_prompt: String) -> State {
        match config {
            ProviderConfig::OpenAiCompatible {
                base_url,
                api_key,
                model,
            } => State::OpenAi(OpenAiChat::new(&base_url, api_key, model, system_prompt)),
            ProviderConfig::Anthropic { api_key, model } => State::Anthropic(AnthropicChat::new(
                anthropic::default_base(),
                api_key,
                model,
                system_prompt,
            )),
            ProviderConfig::ClaudeCode { command, model } => {
                State::ClaudeCode(ClaudeCodeChat::new(command, model, system_prompt))
            }
            ProviderConfig::Cli {
                tool,
                command,
                model,
            } => State::Cli(CliChat::new(tool, command, model, system_prompt)),
            ProviderConfig::Api {
                provider: ApiProvider::OpenAi,
                api_key,
                model,
            } => State::Responses(ResponsesChat::new(api_key, model, system_prompt)),
            ProviderConfig::Api {
                provider,
                api_key,
                model,
            } => State::OpenAi(OpenAiChat::named(provider, api_key, model, system_prompt)),
        }
    }

    pub(crate) fn set_provider(&mut self, config: ProviderConfig) {
        match (&mut *self, &config) {
            (
                State::OpenAi(chat),
                ProviderConfig::OpenAiCompatible {
                    base_url,
                    api_key,
                    model,
                },
            ) if chat.profile.is_none() => {
                let base_url = openai::trim_base(base_url);
                if chat.base_url != base_url || chat.api_key != *api_key || chat.model != *model {
                    chat.base_url = base_url;
                    chat.api_key = api_key.clone();
                    chat.model = model.clone();
                    chat.tools_off = false;
                    chat.reasoning_off = false;
                }
                return;
            }
            (State::Anthropic(chat), ProviderConfig::Anthropic { api_key, model }) => {
                if chat.model != *model {
                    chat.history.map_messages(handoff::without_thinking);
                }
                chat.api_key = api_key.clone();
                chat.model = model.clone();
                return;
            }
            (State::ClaudeCode(chat), ProviderConfig::ClaudeCode { command, model }) => {
                chat.command = command.clone();
                chat.model = model.clone().filter(|m| !m.is_empty());
                return;
            }
            (
                State::Cli(chat),
                ProviderConfig::Cli {
                    tool,
                    command,
                    model,
                },
            ) if chat.tool == *tool => {
                chat.command = command.clone();
                chat.model = model.clone().filter(|m| !m.is_empty());
                return;
            }
            (
                State::OpenAi(chat),
                ProviderConfig::Api {
                    provider,
                    api_key,
                    model,
                },
            ) if chat.profile == Some(*provider) => {
                chat.api_key = Some(api_key.clone());
                if chat.model != *model {
                    chat.model = model.clone();
                    chat.reasoning_off = false;
                }
                return;
            }
            (
                State::Responses(chat),
                ProviderConfig::Api {
                    provider: ApiProvider::OpenAi,
                    api_key,
                    model,
                },
            ) => {
                chat.api_key = api_key.clone();
                chat.model = model.clone();
                return;
            }
            _ => {}
        }
        let (prompt, history) = match self {
            State::OpenAi(chat) => (&chat.system_prompt, &mut chat.history),
            State::Anthropic(chat) => (&chat.system_prompt, &mut chat.history),
            State::ClaudeCode(chat) => (&chat.system_prompt, &mut chat.history),
            State::Cli(chat) => (&chat.system_prompt, &mut chat.history),
            State::Responses(chat) => (&chat.system_prompt, &mut chat.history),
        };
        // A new protocol cannot replay another provider's signed thinking
        // or tool calls. Carry their results as text, preserving whole turns.
        history.rollback();
        history.map_messages(handoff::as_text);
        let history = std::mem::take(history);
        let mut next = State::new(config, prompt.clone());
        match &mut next {
            State::OpenAi(chat) => chat.history = history,
            State::Anthropic(chat) => chat.history = history,
            State::ClaudeCode(chat) => chat.history = history,
            State::Cli(chat) => chat.history = history,
            State::Responses(chat) => chat.history = history,
        }
        *self = next;
    }

    pub(crate) fn set_system_prompt(&mut self, prompt: String) {
        match self {
            State::OpenAi(chat) => chat.system_prompt = prompt,
            State::Anthropic(chat) => chat.system_prompt = prompt,
            State::ClaudeCode(chat) => chat.system_prompt = prompt,
            State::Cli(chat) => chat.system_prompt = prompt,
            State::Responses(chat) => chat.system_prompt = prompt,
        }
    }

    /// Reasoning on an OpenAI-compatible server follows its default when
    /// allowed, and asks to skip it otherwise. Claude Code follows its own
    /// settings when allowed and skips thinking otherwise. The other coding
    /// tools have their own settings.
    pub(crate) fn set_thinking(&mut self, on: bool) {
        match self {
            State::Anthropic(chat) => chat.think = on,
            State::OpenAi(chat) => chat.think = on,
            State::ClaudeCode(chat) => chat.think = on,
            State::Cli(_) | State::Responses(_) => {}
        }
    }

    /// Only Anthropic's API takes a schema for the reply. The other
    /// providers answer from the prompt, which says the shape in words.
    pub(crate) fn set_format(&mut self, schema: Value) {
        match self {
            State::Anthropic(chat) => chat.format = Some(schema),
            State::ClaudeCode(chat) => chat.format = Some(schema),
            State::Cli(chat) => chat.format = Some(schema),
            State::Responses(chat) => chat.format = Some(schema),
            State::OpenAi(_) => {}
        }
    }

    /// Anthropic's API and Claude Code bring their own web tools. A local
    /// server has none, and the app offers its own through the tool host.
    pub(crate) fn set_web(&mut self, on: bool) {
        match self {
            State::Anthropic(chat) => chat.web = on,
            State::ClaudeCode(chat) => chat.web = on,
            State::OpenAi(_) | State::Cli(_) | State::Responses(_) => {}
        }
    }

    /// How many model requests one turn may make before it gives up.
    /// Claude Code runs its own turns and keeps its own count.
    pub(crate) fn set_rounds(&mut self, rounds: usize) {
        match self {
            State::OpenAi(chat) => chat.set_rounds(rounds),
            State::Anthropic(chat) => chat.set_rounds(rounds),
            State::Responses(chat) => chat.set_rounds(rounds),
            State::ClaudeCode(_) | State::Cli(_) => {}
        }
    }

    pub(crate) async fn send(
        &mut self,
        text: String,
        host: Arc<dyn ToolHost>,
        events: async_channel::Sender<AgentEvent>,
    ) -> Result<String, AiError> {
        match self {
            State::OpenAi(chat) => chat.send(text, host, &events).await,
            State::Anthropic(chat) => chat.send(text, host, &events).await,
            State::ClaudeCode(chat) => chat.send(text, host, &events).await,
            State::Cli(chat) => chat.send(text, host, &events).await,
            State::Responses(chat) => chat.send(text, host, &events).await,
        }
    }
}

pub(crate) async fn list_models(config: &ProviderConfig) -> Result<ModelList, AiError> {
    match config {
        ProviderConfig::OpenAiCompatible {
            base_url, api_key, ..
        } => openai::list_models(&openai::trim_base(base_url), api_key.as_deref()).await,
        ProviderConfig::Anthropic { api_key, .. } => {
            anthropic::list_models(&anthropic::default_base(), api_key).await
        }
        ProviderConfig::ClaudeCode { command, .. } => claude_code::list_models(command).await,
        ProviderConfig::Cli { tool, command, .. } => cli::list_models(*tool, command).await,
        ProviderConfig::Api {
            provider, api_key, ..
        } => {
            let mut found =
                openai::list_models(&openai::trim_base(provider.base_url()), Some(api_key)).await?;
            // Gemini names its models `models/<id>`, and takes the bare id.
            for model in &mut found.models {
                if let Some(id) = model.id.strip_prefix("models/") {
                    model.id = id.to_string();
                }
            }
            found.models.retain(|model| provider.lists(&model.id));
            Ok(found)
        }
    }
}

pub(crate) async fn test(config: &ProviderConfig) -> Result<String, AiError> {
    match config {
        ProviderConfig::OpenAiCompatible { .. }
        | ProviderConfig::Anthropic { .. }
        | ProviderConfig::Api { .. } => {
            let models = list_models(config).await?.models;
            Ok(match models.len() {
                1 => "Connected, 1 model available".to_string(),
                n => format!("Connected, {n} models available"),
            })
        }
        ProviderConfig::ClaudeCode { command, .. } => claude_code::test(command).await,
        ProviderConfig::Cli { tool, command, .. } => cli::test(*tool, command).await,
    }
}

/// An HTTP client for streaming model replies. It has no overall timeout,
/// because a reply with tool calls can take minutes.
pub(crate) fn http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .read_timeout(Duration::from_secs(300))
        .build()
        .unwrap_or_default()
}

pub(crate) fn network(e: reqwest::Error) -> AiError {
    AiError::Network(e.to_string())
}

/// Turns a failed response into an error message, preferring the JSON
/// `error.message` field that OpenAI and Anthropic both send.
pub(crate) async fn error_text(response: reqwest::Response) -> (u16, String) {
    let status = response.status().as_u16();
    let body = response.text().await.unwrap_or_default();
    let parsed: Option<Value> = serde_json::from_str(&body).ok();
    let message = parsed.as_ref().and_then(|v| {
        v["error"]["message"]
            .as_str()
            .or_else(|| v["error"].as_str())
            .or_else(|| v["message"].as_str())
            .map(str::to_string)
    });
    let message = message.unwrap_or_else(|| truncate(body.trim(), 500));
    (status, message)
}

/// Says the turn gave up, with the number the person set, since a nameless
/// "too many requests" tells them nothing about where to push.
pub(crate) fn too_many_rounds(rounds: usize) -> AiError {
    AiError::Other(format!(
        "stopped after {rounds} model requests without a final answer"
    ))
}

/// Sends an event to the UI. A closed channel means nobody is watching,
/// and the turn carries on.
pub(crate) async fn emit(events: &async_channel::Sender<AgentEvent>, event: AgentEvent) {
    let _ = events.send(event).await;
}

/// Runs one tool through the host and reports it to the UI.
pub(crate) async fn run_tool(
    host: &Arc<dyn ToolHost>,
    events: &async_channel::Sender<AgentEvent>,
    id: &str,
    name: &str,
    input: Value,
) -> ToolOutcome {
    emit(
        events,
        AgentEvent::ToolStarted {
            id: id.to_string(),
            name: name.to_string(),
            input: input.clone(),
        },
    )
    .await;
    tracing::debug!(tool = name, "running tool");
    let outcome = host.call(name.to_string(), input).await;
    finish_tool(events, id, name, &outcome).await;
    outcome
}

/// Reports a call that never reached the host, because its input was not
/// JSON the tool could take. The UI shows the raw text it came as.
pub(crate) async fn refuse_tool(
    events: &async_channel::Sender<AgentEvent>,
    id: &str,
    name: &str,
    raw: &str,
    outcome: &ToolOutcome,
) {
    emit(
        events,
        AgentEvent::ToolStarted {
            id: id.to_string(),
            name: name.to_string(),
            input: Value::String(raw.to_string()),
        },
    )
    .await;
    finish_tool(events, id, name, outcome).await;
}

pub(crate) async fn finish_tool(
    events: &async_channel::Sender<AgentEvent>,
    id: &str,
    name: &str,
    outcome: &ToolOutcome,
) {
    let ok = !matches!(outcome, ToolOutcome::Err(_));
    let output = outcome_text(outcome);
    emit(
        events,
        AgentEvent::ToolFinished {
            id: id.to_string(),
            name: name.to_string(),
            ok,
            preview: preview(&output),
            output,
        },
    )
    .await;
}

/// What the model reads as the tool's result.
pub(crate) fn outcome_text(outcome: &ToolOutcome) -> String {
    match outcome {
        ToolOutcome::File(file) => file.summary(),
        ToolOutcome::Ok(Value::String(text)) => text.clone(),
        ToolOutcome::Ok(value) => value.to_string(),
        ToolOutcome::Err(message) => message.clone(),
    }
}

/// The first line of `text`, cut to fit a tool row in the UI.
pub(crate) fn preview(text: &str) -> String {
    let mut lines = text.trim().lines();
    let cut = truncate(lines.next().unwrap_or(""), PREVIEW_CHARS);
    if lines.next().is_some() && !cut.ends_with('…') {
        format!("{cut}…")
    } else {
        cut
    }
}

pub(crate) fn truncate(text: &str, max_chars: usize) -> String {
    match text.char_indices().nth(max_chars) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_string(),
    }
}

/// Parses a tool's accumulated argument string. Empty means no arguments.
pub(crate) fn parse_tool_input(raw: &str) -> Result<Value, String> {
    if raw.trim().is_empty() {
        return Ok(Value::Object(Default::default()));
    }
    match serde_json::from_str::<Value>(raw) {
        Ok(value @ Value::Object(_)) => Ok(value),
        Ok(_) => Err(format!("tool input must be a JSON object, got: {raw}")),
        Err(e) => Err(format!("tool input is not valid JSON ({e}): {raw}")),
    }
}
