//! Servers that speak OpenAI's chat completions API: LM Studio, Ollama,
//! llama.cpp, vLLM, Unsloth and OpenAI itself.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::{Value, json};

use super::think::{Piece, ThinkTags};
use super::{
    emit, error_text, http_client, network, outcome_text, parse_tool_input, refuse_tool, run_tool,
    too_many_rounds,
};
use crate::history::History;
use crate::sse::SseReader;
use crate::{
    AgentEvent, AiError, ApiProvider, DEFAULT_ROUNDS, Model, ModelList, ToolHost, ToolOutcome,
    ToolSpec,
};

/// Added to the system prompt when the server refuses tool definitions.
const NO_TOOLS_NOTE: &str = "This model runs without tools, so you cannot read, \
change or send mail here. Answer from what the user tells you, and say so if \
they ask you to act on their mail.";

pub(crate) struct OpenAiChat {
    pub(super) base_url: String,
    pub(super) api_key: Option<String>,
    pub(super) model: String,
    pub(super) system_prompt: String,
    pub(super) history: History,
    /// Set once the server rejects `tools`; later requests leave them out.
    pub(super) tools_off: bool,
    pub(super) think: bool,
    /// Some compatible servers reject reasoning controls altogether.
    pub(super) reasoning_off: bool,
    /// Model requests this turn may make, from Preferences.
    pub(super) rounds: usize,
    /// The hosted API this chat talks to, when it is not a local server.
    /// A named API never drops the tools: its error reaches the person.
    pub(super) profile: Option<ApiProvider>,
    client: reqwest::Client,
}

/// A tool call assembled from streamed fragments.
#[derive(Default)]
struct PendingCall {
    id: String,
    name: String,
    arguments: String,
    /// Gemini 3 puts a `thought_signature` here and wants it back with the
    /// call. Kept whole, so whatever a provider adds travels back as sent.
    extra_content: Option<Value>,
}

struct Reply {
    content: String,
    /// The `reasoning_content` of the reply. DeepSeek wants it back after
    /// a tool call: https://api-docs.deepseek.com/guides/thinking_mode
    reasoning: String,
    calls: Vec<PendingCall>,
}

pub(crate) fn trim_base(base_url: &str) -> String {
    base_url.trim().trim_end_matches('/').to_string()
}

impl OpenAiChat {
    pub(crate) fn new(
        base_url: &str,
        api_key: Option<String>,
        model: String,
        system_prompt: String,
    ) -> OpenAiChat {
        OpenAiChat {
            base_url: trim_base(base_url),
            api_key: api_key.filter(|k| !k.is_empty()),
            model,
            system_prompt,
            history: History::default(),
            tools_off: false,
            think: false,
            reasoning_off: false,
            rounds: DEFAULT_ROUNDS,
            profile: None,
            client: http_client(),
        }
    }

    /// A chat with one of the hosted APIs under "API Key".
    #[cfg(test)]
    pub(crate) fn at(mut self, base_url: &str) -> OpenAiChat {
        self.base_url = trim_base(base_url);
        self
    }

    pub(crate) fn named(
        provider: ApiProvider,
        api_key: String,
        model: String,
        system_prompt: String,
    ) -> OpenAiChat {
        let mut chat = OpenAiChat::new(provider.base_url(), Some(api_key), model, system_prompt);
        chat.profile = Some(provider);
        chat
    }

    /// One request at the very least, so a hand-edited setting of zero still
    /// asks the model something before it gives up.
    pub(crate) fn set_rounds(&mut self, rounds: usize) {
        self.rounds = rounds.max(1);
    }

    pub(crate) async fn send(
        &mut self,
        text: String,
        host: Arc<dyn ToolHost>,
        events: &async_channel::Sender<AgentEvent>,
    ) -> Result<String, AiError> {
        self.history.begin(json!({"role": "user", "content": text}));
        let result = self.run(&host, events).await;
        match result {
            Ok(_) => self.history.commit(),
            Err(_) => self.history.rollback(),
        }
        result
    }

    async fn run(
        &mut self,
        host: &Arc<dyn ToolHost>,
        events: &async_channel::Sender<AgentEvent>,
    ) -> Result<String, AiError> {
        let specs = host.specs();
        let rounds = self.rounds;
        for round in 0..rounds {
            let mut reply = self.round(&specs, events).await?;
            for (index, call) in reply.calls.iter_mut().enumerate() {
                if call.id.is_empty() {
                    call.id = format!("call_{round}_{index}");
                }
            }
            self.history
                .push(assistant_message(&reply, self.profile.is_some()));
            if reply.calls.is_empty() {
                return Ok(reply.content);
            }
            let mut files = Vec::new();
            for call in reply.calls {
                let outcome = match parse_tool_input(&call.arguments) {
                    Ok(input) => run_tool(host, events, &call.id, &call.name, input).await,
                    Err(message) => {
                        let outcome = ToolOutcome::Err(message);
                        refuse_tool(events, &call.id, &call.name, &call.arguments, &outcome).await;
                        outcome
                    }
                };
                let content = match &outcome {
                    ToolOutcome::File(file) => match file.openai() {
                        Ok(block) => {
                            files.push(json!({"type":"text", "text":file.summary()}));
                            files.push(block);
                            file.summary()
                        }
                        Err(error) => format!("Error: {error}"),
                    },
                    ToolOutcome::Ok(_) => outcome_text(&outcome),
                    ToolOutcome::Err(message) => format!("Error: {message}"),
                };
                self.history.push(json!({
                    "role": "tool",
                    "tool_call_id": call.id,
                    "content": content,
                }));
            }
            if !files.is_empty() {
                self.history.push(json!({"role":"user", "content":files}));
            }
        }
        Err(too_many_rounds(rounds))
    }

    /// Each rejected optional field is removed once before retrying.
    async fn round(
        &mut self,
        specs: &[ToolSpec],
        events: &async_channel::Sender<AgentEvent>,
    ) -> Result<Reply, AiError> {
        loop {
            let with_tools = !self.tools_off && !specs.is_empty();
            let response = self.post(specs, with_tools).await?;
            if response.status().is_success() {
                return read_stream(SseReader::new(response), events).await;
            }
            let (status, message) = error_text(response).await;
            if matches!(status, 400 | 422)
                && !self.think
                && !self.reasoning_off
                && message.to_lowercase().contains("reasoning_effort")
            {
                tracing::warn!(
                    status,
                    "server rejected reasoning control; using its default"
                );
                self.reasoning_off = true;
                continue;
            }
            if with_tools
                && self.profile.is_none()
                && (400..500).contains(&status)
                && mentions_tools(&message)
            {
                tracing::warn!(status, "server rejected tools; continuing without them");
                self.tools_off = true;
                continue;
            }
            return Err(AiError::Api(format!("HTTP {status}: {message}")));
        }
    }

    async fn post(
        &self,
        specs: &[ToolSpec],
        with_tools: bool,
    ) -> Result<reqwest::Response, AiError> {
        let mut messages = Vec::new();
        let system = match (self.system_prompt.is_empty(), self.tools_off) {
            (true, false) => None,
            (true, true) => Some(NO_TOOLS_NOTE.to_string()),
            (false, false) => Some(self.system_prompt.clone()),
            (false, true) => Some(format!("{}\n\n{NO_TOOLS_NOTE}", self.system_prompt)),
        };
        if let Some(system) = system {
            messages.push(json!({"role": "system", "content": system}));
        }
        messages.extend(self.history.messages());
        let mut body = json!({
            "model": self.model,
            "stream": true,
            "messages": messages,
        });
        let takes_none = self
            .profile
            .is_none_or(|provider| provider.takes_no_reasoning(&self.model));
        if !self.think && !self.reasoning_off && takes_none {
            body["reasoning_effort"] = json!("none");
        }
        if with_tools {
            body["tools"] = specs.iter().map(tool_json).collect();
        }
        tracing::debug!(url = %self.base_url, model = %self.model, with_tools, "chat completion request");
        let mut request = self
            .client
            .post(format!("{}/chat/completions", self.base_url))
            .json(&body);
        if let Some(key) = &self.api_key {
            request = request.bearer_auth(key);
        }
        request.send().await.map_err(network)
    }
}

fn tool_json(spec: &ToolSpec) -> Value {
    json!({
        "type": "function",
        "function": {
            "name": spec.name,
            "description": spec.description,
            "parameters": spec.input_schema,
        }
    })
}

fn mentions_tools(message: &str) -> bool {
    let message = message.to_lowercase();
    message.contains("tool") || message.contains("function")
}

/// The assistant's turn as the history keeps it. `named` is a hosted API,
/// which may insist on getting its reasoning back with a tool call; a local
/// server has no use for the reasoning, which would only fill the request.
fn assistant_message(reply: &Reply, named: bool) -> Value {
    let mut message = json!({"role": "assistant", "content": reply.content});
    if named && !reply.calls.is_empty() && !reply.reasoning.is_empty() {
        message["reasoning_content"] = json!(reply.reasoning);
    }
    if !reply.calls.is_empty() {
        message["tool_calls"] = reply
            .calls
            .iter()
            .map(|call| {
                let mut json = json!({
                    "id": call.id,
                    "type": "function",
                    "function": {"name": call.name, "arguments": call.arguments},
                });
                if let Some(extra) = &call.extra_content {
                    json["extra_content"] = extra.clone();
                }
                json
            })
            .collect();
    }
    message
}

async fn read_stream(
    mut sse: SseReader,
    events: &async_channel::Sender<AgentEvent>,
) -> Result<Reply, AiError> {
    let mut content = String::new();
    let mut reasoning_content = String::new();
    let mut finish: Option<String> = None;
    let mut done = false;
    let mut tags = ThinkTags::default();
    let mut calls: BTreeMap<u64, PendingCall> = BTreeMap::new();
    while let Some(event) = sse.next().await? {
        if event.data.trim() == "[DONE]" {
            done = true;
            break;
        }
        let chunk: Value = serde_json::from_str(&event.data)
            .map_err(|e| AiError::Api(format!("unreadable stream chunk: {e}")))?;
        if let Some(error) = chunk.get("error") {
            let message = error["message"].as_str().unwrap_or("unknown error");
            return Err(AiError::Api(message.to_string()));
        }
        let Some(choice) = chunk["choices"].get(0) else {
            continue;
        };
        if let Some(reason) = choice["finish_reason"].as_str() {
            finish = Some(reason.to_string());
        }
        let delta = &choice["delta"];
        if let Some(text) = delta["reasoning_content"].as_str() {
            reasoning_content.push_str(text);
        }
        // LM Studio, vLLM and DeepSeek name the field `reasoning_content`;
        // Ollama and OpenRouter name it `reasoning`.
        let reasoning = delta["reasoning_content"]
            .as_str()
            .or_else(|| delta["reasoning"].as_str());
        if let Some(thinking) = reasoning
            && !thinking.is_empty()
        {
            emit(events, AgentEvent::Thinking(thinking.to_string())).await;
        }
        if let Some(text) = delta["content"].as_str() {
            give(tags.push(text), &mut content, events).await;
        }
        for fragment in delta["tool_calls"].as_array().into_iter().flatten() {
            let index = fragment["index"].as_u64().unwrap_or(0);
            let call = calls.entry(index).or_default();
            if let Some(id) = fragment["id"].as_str()
                && call.id.is_empty()
            {
                call.id = id.to_string();
            }
            if let Some(name) = fragment["function"]["name"].as_str()
                && call.name.is_empty()
            {
                call.name = name.to_string();
            }
            if let Some(arguments) = fragment["function"]["arguments"].as_str() {
                call.arguments.push_str(arguments);
            }
            if !fragment["extra_content"].is_null() {
                call.extra_content = Some(fragment["extra_content"].clone());
            }
        }
    }
    give(tags.finish(), &mut content, events).await;
    // A reply the server cut short must not pass for a whole one: Apply
    // would put half a draft over the person's text.
    match finish.as_deref() {
        Some("length") => {
            return Err(AiError::Api(
                "the reply hit the model's length limit before it finished".to_string(),
            ));
        }
        Some("content_filter") => {
            return Err(AiError::Api(
                "the provider's content filter stopped the reply before it finished".to_string(),
            ));
        }
        // Some local servers end with `[DONE]` and give no reason.
        None if !done => {
            return Err(AiError::Api(
                "the connection closed before the reply finished".to_string(),
            ));
        }
        _ => {}
    }
    Ok(Reply {
        content,
        reasoning: reasoning_content,
        calls: calls.into_values().collect(),
    })
}

/// Streams reply text to the UI and keeps it for the history. Reasoning
/// goes to the UI alone: the model does not need its old thoughts back,
/// and they would fill the chat.
async fn give(
    pieces: Vec<Piece>,
    content: &mut String,
    events: &async_channel::Sender<AgentEvent>,
) {
    for piece in pieces {
        match piece {
            Piece::Text(text) => {
                content.push_str(&text);
                emit(events, AgentEvent::Text(text)).await;
            }
            Piece::Thinking(text) => emit(events, AgentEvent::Thinking(text)).await,
        }
    }
}

pub(crate) async fn list_models(
    base_url: &str,
    api_key: Option<&str>,
) -> Result<ModelList, AiError> {
    let mut request = http_client().get(format!("{base_url}/models"));
    if let Some(key) = api_key.filter(|k| !k.is_empty()) {
        request = request.bearer_auth(key);
    }
    let response = request.send().await.map_err(network)?;
    if !response.status().is_success() {
        let (status, message) = error_text(response).await;
        return Err(AiError::Api(format!("HTTP {status}: {message}")));
    }
    let body: Value = response.json().await.map_err(network)?;
    Ok(ModelList::new(parse_models(&body)))
}

/// The models in an OpenAI-style `/models` answer, by id, sorted and with
/// repeats dropped. The id carries the version and any quantization suffix,
/// so it is kept whole.
pub(crate) fn parse_models(body: &Value) -> Vec<Model> {
    let mut ids = model_ids(body);
    ids.sort_by_key(|id| id.to_lowercase());
    ids.dedup();
    ids.into_iter().map(Model::new).collect()
}

/// The `data[].id` list both OpenAI and Anthropic return from `/models`.
pub(crate) fn model_ids(body: &Value) -> Vec<String> {
    body["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| m["id"].as_str().map(str::to_string))
        .collect()
}
