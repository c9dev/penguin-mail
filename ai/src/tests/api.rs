//! The hosted APIs under "API Key": OpenAI's Responses API, and the profile
//! of every other provider on the chat completions client.

use std::sync::Arc;

use serde_json::{Value, json};
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use super::{FakeHost, Sequence, drain, sse};
use crate::providers::{OpenAiChat, ResponsesChat};
use crate::{AgentEvent, AiError, ApiProvider};

fn events(items: &[Value]) -> ResponseTemplate {
    let all: Vec<(Option<&str>, Value)> = items.iter().map(|v| (None, v.clone())).collect();
    sse(&all)
}

fn responses_chat(server: &MockServer) -> ResponsesChat {
    ResponsesChat::at(
        format!("{}/v1", server.uri()),
        "sk-test".into(),
        "gpt-6.2-sol".into(),
        "Be brief.".into(),
    )
}

#[tokio::test]
async fn the_responses_api_runs_a_tool_and_sends_its_own_output_back() {
    let server = MockServer::start().await;
    let reasoning =
        json!({"type": "reasoning", "id": "rs_1", "encrypted_content": "blob", "summary": []});
    let call = json!({"type": "function_call", "id": "fc_1", "call_id": "call_1",
        "name": "search_mail", "arguments": "{\"query\":\"x\"}", "status": "completed"});
    let message = json!({"type": "message", "id": "msg_1", "role": "assistant", "status": "completed",
        "content": [{"type": "output_text", "text": "Two hits."}]});
    let first = events(&[
        json!({"type": "response.reasoning_summary_text.delta", "delta": "Thinking."}),
        json!({"type": "response.output_item.done", "item": reasoning}),
        json!({"type": "response.output_item.done", "item": call}),
        json!({"type": "response.completed", "response": {}}),
    ]);
    let second = events(&[
        json!({"type": "response.output_text.delta", "delta": "Two "}),
        json!({"type": "response.output_text.delta", "delta": "hits."}),
        json!({"type": "response.output_item.done", "item": message}),
        json!({"type": "response.completed", "response": {}}),
    ]);
    Mock::given(method("POST"))
        .and(path("/v1/responses"))
        .and(header("authorization", "Bearer sk-test"))
        .respond_with(Sequence::new(vec![first, second]))
        .mount(&server)
        .await;

    let host = Arc::new(FakeHost::default());
    let (tx, rx) = async_channel::unbounded();
    let mut chat = responses_chat(&server);
    let reply = chat
        .send("Find it".into(), host.clone(), &tx)
        .await
        .unwrap();
    assert_eq!(reply, "Two hits.");
    assert_eq!(
        host.calls(),
        vec![("search_mail".to_string(), json!({"query": "x"}))]
    );

    let seen = drain(&rx);
    assert!(seen.contains(&AgentEvent::Thinking("Thinking.".into())));
    assert!(seen.contains(&AgentEvent::Text("Two ".into())));
    assert!(
        matches!(&seen.iter().find(|e| matches!(e, AgentEvent::ToolStarted { .. })),
        Some(AgentEvent::ToolStarted { id, name, .. }) if id == "call_1" && name == "search_mail")
    );

    let requests = server.received_requests().await.unwrap();
    let first: Value = requests[0].body_json().unwrap();
    assert_eq!(first["model"], "gpt-6.2-sol");
    assert_eq!(first["stream"], true);
    assert_eq!(first["store"], false, "nothing stays on OpenAI's side");
    assert_eq!(first["instructions"], "Be brief.");
    assert_eq!(first["include"], json!(["reasoning.encrypted_content"]));
    assert_eq!(
        first["input"],
        json!([{"role": "user", "content": "Find it"}])
    );
    assert_eq!(first["tools"][0]["type"], "function");
    assert_eq!(first["tools"][0]["name"], "search_mail");
    assert!(first["tools"][0]["parameters"].is_object());
    let second: Value = requests[1].body_json().unwrap();
    assert_eq!(second["input"][1], reasoning);
    assert_eq!(second["input"][2], call);
    assert_eq!(
        second["input"][3],
        json!({"type": "function_call_output", "call_id": "call_1", "output": "{\"hits\":2}"})
    );
}

#[tokio::test]
async fn the_responses_api_shows_its_error_and_keeps_the_chat_clean() {
    let server = MockServer::start().await;
    let rejected = ResponseTemplate::new(400)
        .set_body_json(json!({"error": {"message": "Unsupported parameter: include"}}));
    let answer = events(&[
        json!({"type": "response.output_text.delta", "delta": "Hi."}),
        json!({"type": "response.completed", "response": {}}),
    ]);
    Mock::given(method("POST"))
        .and(path("/v1/responses"))
        .respond_with(Sequence::new(vec![rejected, answer]))
        .mount(&server)
        .await;
    let (tx, _rx) = async_channel::unbounded();
    let mut chat = responses_chat(&server);
    let err = chat
        .send("One".into(), Arc::new(FakeHost::default()), &tx)
        .await
        .unwrap_err();
    assert!(
        matches!(err, AiError::Api(ref m) if m.contains("Unsupported parameter")),
        "{err}"
    );
    chat.send("Two".into(), Arc::new(FakeHost::default()), &tx)
        .await
        .unwrap();
    let requests = server.received_requests().await.unwrap();
    let second: Value = requests[1].body_json().unwrap();
    assert_eq!(second["input"], json!([{"role": "user", "content": "Two"}]));
}

#[tokio::test]
async fn a_responses_stream_that_ends_without_completing_is_an_error() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/responses"))
        .respond_with(events(&[
            json!({"type": "response.output_text.delta", "delta": "Half"}),
        ]))
        .mount(&server)
        .await;
    let (tx, _rx) = async_channel::unbounded();
    let err = responses_chat(&server)
        .send("Read".into(), Arc::new(crate::NoTools), &tx)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("closed before"), "{err}");
}

#[tokio::test]
async fn the_responses_api_takes_the_answer_schema() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/responses"))
        .respond_with(events(&[
            json!({"type": "response.output_text.delta", "delta": "{}"}),
            json!({"type": "response.failed", "response": {"error": {"message": "overloaded"}}}),
        ]))
        .mount(&server)
        .await;
    let (tx, _rx) = async_channel::unbounded();
    let mut chat = responses_chat(&server);
    chat.format = Some(json!({"type": "object"}));
    let err = chat
        .send("Read".into(), Arc::new(crate::NoTools), &tx)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("overloaded"), "{err}");
    let body: Value = server.received_requests().await.unwrap()[0]
        .body_json()
        .unwrap();
    assert_eq!(body["text"]["format"]["type"], "json_schema");
    assert_eq!(body["text"]["format"]["schema"], json!({"type": "object"}));
    assert!(body.get("tools").is_none(), "a reader has no tools");
}

fn chat_stream(text: &str) -> ResponseTemplate {
    events(&[json!({"choices": [{"delta": {"content": text}, "finish_reason": "stop"}]})])
}

#[tokio::test]
async fn a_named_provider_shows_the_tools_error_where_a_local_server_drops_them() {
    let server = MockServer::start().await;
    let rejected = ResponseTemplate::new(400)
        .set_body_json(json!({"error": {"message": "tools are not supported for this model"}}));
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(Sequence::new(vec![rejected, chat_stream("Hi.")]))
        .mount(&server)
        .await;
    let (tx, _rx) = async_channel::unbounded();
    let mut chat = OpenAiChat::named(ApiProvider::Groq, "k".into(), "m".into(), String::new())
        .at(&format!("{}/v1", server.uri()));
    let err = chat
        .send("Hello".into(), Arc::new(FakeHost::default()), &tx)
        .await
        .unwrap_err();
    assert!(err.to_string().contains("tools are not supported"), "{err}");
    assert_eq!(
        server.received_requests().await.unwrap().len(),
        1,
        "no retry without tools"
    );
}

#[tokio::test]
async fn reasoning_none_goes_only_where_the_provider_takes_it() {
    for (provider, model, sent) in [
        (ApiProvider::Xai, "grok-4.7", false),
        (ApiProvider::Xai, "grok-4.3", true),
        (ApiProvider::Groq, "openai/gpt-oss-120b", false),
        (ApiProvider::Cerebras, "qwen-3.8-27b", true),
        (ApiProvider::Gemini, "gemini-3-pro", false),
        (ApiProvider::Gemini, "gemini-2.5-flash", true),
        (ApiProvider::DeepSeek, "deepseek-chat", false),
        (ApiProvider::AiApi, "glm-5.3-flash", true),
        (ApiProvider::AiApi, "glm-5.4", false),
    ] {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/chat/completions"))
            .and(header("authorization", "Bearer k"))
            .respond_with(chat_stream("Hi."))
            .mount(&server)
            .await;
        let (tx, _rx) = async_channel::unbounded();
        let mut chat = OpenAiChat::named(provider, "k".into(), model.into(), String::new())
            .at(&format!("{}/v1", server.uri()));
        chat.send("Hello".into(), Arc::new(FakeHost::default()), &tx)
            .await
            .unwrap();
        let body: Value = server.received_requests().await.unwrap()[0]
            .body_json()
            .unwrap();
        assert_eq!(
            body.get("reasoning_effort") == Some(&json!("none")),
            sent,
            "{provider:?} {model}"
        );
        for field in [
            "presence_penalty",
            "frequency_penalty",
            "stop",
            "logprobs",
            "logit_bias",
        ] {
            assert!(body.get(field).is_none(), "{field} breaks xAI and Groq");
        }
    }
}

#[test]
fn every_provider_has_its_own_address_key_and_variable() {
    let mut urls: Vec<_> = ApiProvider::ALL.iter().map(|p| p.base_url()).collect();
    urls.sort();
    urls.dedup();
    assert_eq!(urls.len(), ApiProvider::ALL.len());
    let mut keys: Vec<_> = ApiProvider::ALL.iter().map(|p| p.key_name()).collect();
    keys.sort();
    keys.dedup();
    assert_eq!(keys.len(), ApiProvider::ALL.len());
    assert_eq!(ApiProvider::OpenAi.key_name(), "api-openai");
    assert_eq!(ApiProvider::Xai.env_var(), "XAI_API_KEY");
    assert_eq!(ApiProvider::DeepSeek.env_var(), "DEEPSEEK_API_KEY");
    for provider in ApiProvider::ALL {
        assert!(provider.base_url().starts_with("https://"));
        assert!(!provider.name().is_empty());
    }
}

#[test]
fn settings_name_a_provider_by_the_same_word_every_time() {
    let all: Vec<String> = ApiProvider::ALL
        .iter()
        .map(|p| {
            serde_json::to_value(p)
                .unwrap()
                .as_str()
                .unwrap()
                .to_string()
        })
        .collect();
    assert_eq!(
        all,
        [
            "openai",
            "xai",
            "gemini",
            "mistral",
            "openrouter",
            "groq",
            "deepseek",
            "together",
            "fireworks",
            "cerebras",
            "aiapi-network"
        ]
    );
}

#[test]
fn openai_lists_only_chat_models() {
    assert!(ApiProvider::OpenAi.lists("gpt-6.2-sol"));
    assert!(!ApiProvider::OpenAi.lists("text-embedding-4-large"));
    assert!(!ApiProvider::OpenAi.lists("gpt-realtime-2"));
    assert!(ApiProvider::Mistral.lists("mistral-embed"));
    assert!(ApiProvider::AiApi.lists("glm-5.3-flash"));
    assert!(!ApiProvider::AiApi.lists("gemini-3.1-flash-image"));
}

#[tokio::test]
async fn responses_receive_native_file_tool_output() {
    let server = MockServer::start().await;
    let first = events(&[
        json!({"type":"response.output_item.done","item":{"type":"function_call","call_id":"a","name":"search_mail","arguments":"{\"query\":\"photo\"}"}}),
        json!({"type":"response.completed","response":{}}),
    ]);
    let last = events(&[
        json!({"type":"response.output_text.delta","delta":"A picture."}),
        json!({"type":"response.completed","response":{}}),
    ]);
    Mock::given(method("POST"))
        .and(path("/v1/responses"))
        .respond_with(Sequence::new(vec![first, last]))
        .expect(2)
        .mount(&server)
        .await;
    let (tx, _) = async_channel::unbounded();
    responses_chat(&server)
        .send("Read the photo".into(), Arc::new(super::FileHost), &tx)
        .await
        .unwrap();
    let sent: Value = server.received_requests().await.unwrap()[1]
        .body_json()
        .unwrap();
    let result = sent["input"].as_array().unwrap().last().unwrap();
    assert_eq!(result["type"], "function_call_output");
    assert_eq!(result["output"][1]["type"], "input_image");
    assert!(
        result["output"][1]["image_url"]
            .as_str()
            .unwrap()
            .starts_with("data:image/png;base64,")
    );
}
