//! OpenAI's Responses API. The newest OpenAI models have no tool calling on
//! Chat Completions, so OpenAI gets its own client. Each request carries the
//! whole chat and stores nothing on OpenAI's side; the model's own output
//! items, reasoning included, go back as they came.

use std::sync::Arc;

use serde_json::{Value, json};

use super::{
    emit, error_text, http_client, network, outcome_text, parse_tool_input, refuse_tool, run_tool,
    too_many_rounds,
};
use crate::history::History;
use crate::sse::SseReader;
use crate::{AgentEvent, AiError, ApiProvider, DEFAULT_ROUNDS, ToolHost, ToolOutcome, ToolSpec};

pub(crate) struct ResponsesChat {
    pub(super) api_key: String,
    pub(super) model: String,
    pub(super) system_prompt: String,
    pub(super) history: History,
    pub(super) rounds: usize,
    pub(crate) format: Option<Value>,
    base_url: String,
    client: reqwest::Client,
}

/// A function call the model made.
struct Call {
    id: String,
    name: String,
    arguments: String,
}

struct Reply {
    text: String,
    /// Every output item, to go back into the next request.
    items: Vec<Value>,
    calls: Vec<Call>,
}

impl ResponsesChat {
    pub(crate) fn new(api_key: String, model: String, system_prompt: String) -> ResponsesChat {
        ResponsesChat::at(
            ApiProvider::OpenAi.base_url().to_string(),
            api_key,
            model,
            system_prompt,
        )
    }

    pub(crate) fn at(
        base_url: String,
        api_key: String,
        model: String,
        system_prompt: String,
    ) -> ResponsesChat {
        ResponsesChat {
            api_key,
            model,
            system_prompt,
            history: History::default(),
            rounds: DEFAULT_ROUNDS,
            format: None,
            base_url,
            client: http_client(),
        }
    }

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
        for _ in 0..rounds {
            let reply = self.round(&specs, events).await?;
            for item in reply.items {
                self.history.push(item);
            }
            if reply.calls.is_empty() {
                return Ok(reply.text);
            }
            for call in reply.calls {
                let outcome = match parse_tool_input(&call.arguments) {
                    Ok(input) => run_tool(host, events, &call.id, &call.name, input).await,
                    Err(message) => {
                        let outcome = ToolOutcome::Err(message);
                        refuse_tool(events, &call.id, &call.name, &call.arguments, &outcome).await;
                        outcome
                    }
                };
                let output = match &outcome {
                    ToolOutcome::File(file) => {
                        json!([{ "type":"input_text", "text":file.summary() }, file.responses()])
                    }
                    ToolOutcome::Ok(_) => json!(outcome_text(&outcome)),
                    ToolOutcome::Err(message) => json!(format!("Error: {message}")),
                };
                self.history.push(json!({
                    "type": "function_call_output",
                    "call_id": call.id,
                    "output": output,
                }));
            }
        }
        Err(too_many_rounds(rounds))
    }

    async fn round(
        &self,
        specs: &[ToolSpec],
        events: &async_channel::Sender<AgentEvent>,
    ) -> Result<Reply, AiError> {
        let mut body = json!({
            "model": self.model,
            "stream": true,
            "store": false,
            "input": self.history.messages(),
            "include": ["reasoning.encrypted_content"],
        });
        if !self.system_prompt.is_empty() {
            body["instructions"] = json!(self.system_prompt);
        }
        if !specs.is_empty() {
            body["tools"] = specs.iter().map(tool_json).collect();
        }
        if let Some(schema) = &self.format {
            body["text"] = json!({"format": {
                "type": "json_schema",
                "name": "answer",
                "schema": schema,
                "strict": false,
            }});
        }
        tracing::debug!(model = %self.model, "responses request");
        let response = self
            .client
            .post(format!("{}/responses", self.base_url))
            .bearer_auth(&self.api_key)
            .json(&body)
            .send()
            .await
            .map_err(network)?;
        if !response.status().is_success() {
            let (status, message) = error_text(response).await;
            return Err(AiError::Api(format!("HTTP {status}: {message}")));
        }
        read_stream(SseReader::new(response), events).await
    }
}

fn tool_json(spec: &ToolSpec) -> Value {
    json!({
        "type": "function",
        "name": spec.name,
        "description": spec.description,
        "parameters": spec.input_schema,
    })
}

async fn read_stream(
    mut sse: SseReader,
    events: &async_channel::Sender<AgentEvent>,
) -> Result<Reply, AiError> {
    let mut reply = Reply {
        text: String::new(),
        items: Vec::new(),
        calls: Vec::new(),
    };
    let mut completed = false;
    while let Some(event) = sse.next().await? {
        let Ok(chunk) = serde_json::from_str::<Value>(&event.data) else {
            continue;
        };
        match chunk["type"].as_str().unwrap_or_default() {
            "response.output_text.delta" => {
                let delta = chunk["delta"].as_str().unwrap_or_default();
                reply.text.push_str(delta);
                emit(events, AgentEvent::Text(delta.to_string())).await;
            }
            "response.reasoning_summary_text.delta" | "response.reasoning_text.delta" => {
                let delta = chunk["delta"].as_str().unwrap_or_default();
                emit(events, AgentEvent::Thinking(delta.to_string())).await;
            }
            "response.output_item.done" => {
                let item = chunk["item"].clone();
                if item["type"] == "function_call" {
                    reply.calls.push(Call {
                        id: item["call_id"].as_str().unwrap_or_default().to_string(),
                        name: item["name"].as_str().unwrap_or_default().to_string(),
                        arguments: item["arguments"].as_str().unwrap_or_default().to_string(),
                    });
                }
                reply.items.push(item);
            }
            "response.completed" => completed = true,
            "response.failed" => {
                let message = chunk["response"]["error"]["message"]
                    .as_str()
                    .unwrap_or("the request failed");
                return Err(AiError::Api(message.to_string()));
            }
            "response.incomplete" => {
                let why = chunk["response"]["incomplete_details"]["reason"]
                    .as_str()
                    .unwrap_or("the reply was cut short");
                return Err(AiError::Api(why.to_string()));
            }
            "error" => {
                let message = chunk["message"].as_str().unwrap_or("unknown error");
                return Err(AiError::Api(message.to_string()));
            }
            _ => {}
        }
    }
    // A proxy that closes the stream cleanly would otherwise pass half a
    // reply for a whole one.
    if !completed {
        return Err(AiError::Api(
            "the connection closed before the reply finished".to_string(),
        ));
    }
    Ok(reply)
}
