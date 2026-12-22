use super::*;
use crate::settings::{AiProvider, WebSearch};
use serde_json::Value;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn settings(server: &MockServer) -> Settings {
    let mut settings = Settings::default();
    settings.ai.provider = AiProvider::Local;
    settings.ai.local_model = "first-model".into();
    settings.ai.base_url = format!("{}/v1", server.uri());
    settings.ai.web_search = WebSearch::Off;
    settings
}

fn chat() -> Chat {
    let (requests, _) = async_channel::unbounded();
    let (approvals, _) = async_channel::unbounded();
    Chat::new(requests, approvals)
}

async fn reply(server: &MockServer) {
    Mock::given(method("POST")).and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200)
            .insert_header("content-type", "text/event-stream")
            .set_body_string("data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Kept the context.\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n"))
        .mount(server).await;
}

#[tokio::test]
async fn each_question_uses_its_model_and_tool_instructions_without_losing_history() {
    let server = MockServer::start().await;
    reply(&server).await;
    let mut settings = settings(&server);
    let mut chat = chat();
    let first = chat
        .ask(
            settings.clone(),
            Tools {
                mcp: true,
                skills: true,
            },
            "Remember the invoice".into(),
            Arc::default(),
        )
        .unwrap();
    assert_eq!(first.answer.await.unwrap(), "Kept the context.");
    settings.ai.local_model = "second-model".into();
    settings.ai.language = "Portuguese".into();
    let second = chat
        .ask(
            settings,
            Tools {
                mcp: false,
                skills: false,
            },
            "What about it?".into(),
            Arc::default(),
        )
        .unwrap();
    second.answer.await.unwrap();
    let requests = server.received_requests().await.unwrap();
    let first: Value = requests[0].body_json().unwrap();
    let second: Value = requests[1].body_json().unwrap();
    assert_eq!(first["model"], "first-model");
    assert_eq!(second["model"], "second-model");
    let messages = second["messages"].as_array().unwrap();
    assert!(
        messages
            .iter()
            .any(|message| message["content"] == "Remember the invoice")
    );
    assert!(
        messages
            .iter()
            .any(|message| message["content"] == "Kept the context.")
    );
    assert_eq!(messages.last().unwrap()["content"], "What about it?");
    let prompt = messages[0]["content"].as_str().unwrap();
    assert!(prompt.contains("Portuguese"));
    assert!(prompt.contains("Skills are disabled"));
    assert!(prompt.contains("MCP servers are disabled"));
    assert!(
        !first["messages"][0]["content"]
            .as_str()
            .unwrap()
            .contains("Skills are disabled")
    );
    assert!(
        second["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|tool| tool["function"]["name"] == "send_email")
    );
    assert!(
        !second["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|tool| tool["function"]["name"] == "fetch_page")
    );
}

#[tokio::test]
async fn stopping_at_approval_keeps_the_previous_turn_and_drops_the_unfinished_one() {
    let server = MockServer::start().await;
    reply(&server).await;
    let mut settings = settings(&server);
    settings.ai.web_search = WebSearch::Claude;
    let (requests, _) = async_channel::unbounded();
    let (approvals, asked) = async_channel::unbounded();
    let mut chat = Chat::new(requests, approvals);
    let first = chat
        .ask(
            settings.clone(),
            Tools {
                mcp: true,
                skills: true,
            },
            "Keep this".into(),
            Arc::default(),
        )
        .unwrap();
    first.answer.await.unwrap();
    server.reset().await;
    let tool = serde_json::json!({"choices": [{"index": 0, "delta": {"tool_calls": [{"index": 0, "id": "page1", "type": "function", "function": {"name": "fetch_page", "arguments": "{\"url\":\"https://example.com/page\"}"}}]}, "finish_reason": "tool_calls"}]});
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/event-stream")
                .set_body_string(format!("data: {tool}\n\ndata: [DONE]\n\n")),
        )
        .mount(&server)
        .await;
    let question = chat
        .ask(
            settings.clone(),
            Tools {
                mcp: true,
                skills: true,
            },
            "Cancel this".into(),
            Arc::default(),
        )
        .unwrap();
    let answer = tokio::spawn(question.answer);
    let approval = tokio::time::timeout(std::time::Duration::from_secs(5), asked.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(approval.question.contains("https://example.com/page"));
    question.stop.send(()).await.unwrap();
    assert!(answer.await.unwrap().is_err());
    assert!(
        approval.reply.is_closed(),
        "stopping must release the pending approval"
    );
    let mut saw_tool = false;
    while let Ok(event) = question.events.try_recv() {
        saw_tool |= matches!(event, AgentEvent::ToolStarted { name, .. } if name == "fetch_page");
    }
    assert!(saw_tool);
    server.reset().await;
    reply(&server).await;
    let next = chat
        .ask(
            settings,
            Tools {
                mcp: false,
                skills: false,
            },
            "Continue".into(),
            Arc::default(),
        )
        .unwrap();
    next.answer.await.unwrap();
    let requests = server.received_requests().await.unwrap();
    let body: Value = requests[0].body_json().unwrap();
    let text = body["messages"].to_string();
    assert!(text.contains("Keep this"));
    assert!(!text.contains("Cancel this"));
    assert!(!text.contains("page1"));
}

#[tokio::test]
async fn a_question_carries_picker_grants_to_mail_tools_separately_from_model_input() {
    use mailrs_ai::ToolOutcome;
    use serde_json::json;

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(|request: &wiremock::Request| {
            let body: Value = request.body_json().unwrap();
            let finished = body["messages"].as_array().unwrap().last().unwrap()["role"] == "tool";
            let delta = if finished {
                json!({"content": "Draft ready."})
            } else {
                json!({"tool_calls": [{"index": 0, "id": "draft1", "type": "function", "function": {
                    "name": "send_email", "arguments": "{\"to\":\"ana@example.com\"}"
                }}]})
            };
            let chunk = json!({"choices": [{"index": 0, "delta": delta,
                "finish_reason": if finished { "stop" } else { "tool_calls" }}]});
            ResponseTemplate::new(200)
                .insert_header("content-type", "text/event-stream")
                .set_body_string(format!("data: {chunk}\n\ndata: [DONE]\n\n"))
        })
        .mount(&server)
        .await;
    let (requests, received) = async_channel::unbounded();
    let (approvals, _) = async_channel::unbounded();
    let mut chat = Chat::new(requests, approvals);
    let picked: Arc<[PathBuf]> = vec![PathBuf::from("/run/user/1000/doc/grant/lease.pdf")].into();
    let question = chat
        .ask(
            settings(&server),
            Tools {
                mcp: false,
                skills: false,
            },
            "Draft the lease".into(),
            Arc::clone(&picked),
        )
        .unwrap();
    let answer = tokio::spawn(question.answer);
    let request = tokio::time::timeout(std::time::Duration::from_secs(5), received.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(request.name, "send_email");
    assert_eq!(request.input, json!({"to": "ana@example.com"}));
    assert_eq!(request.picked_files, picked);
    request
        .reply
        .send(ToolOutcome::Ok(json!("Draft ready")))
        .await
        .unwrap();
    assert_eq!(answer.await.unwrap().unwrap(), "Draft ready.");
}

#[tokio::test]
async fn reasoning_preferences_apply_to_each_question_without_losing_history() {
    let server = MockServer::start().await;
    reply(&server).await;
    let mut chat = chat();
    for (at, enabled) in [false, true, false].into_iter().enumerate() {
        let mut saved = serde_json::to_value(settings(&server)).unwrap();
        saved["ai"]["assistant_reasoning"] = enabled.into();
        let settings = serde_json::from_value(saved).unwrap();
        chat.ask(
            settings,
            Tools {
                mcp: false,
                skills: false,
            },
            format!("Question {at}"),
            Arc::default(),
        )
        .unwrap()
        .answer
        .await
        .unwrap();
        let requests = server.received_requests().await.unwrap();
        let body: Value = requests[at].body_json().unwrap();
        if enabled {
            assert!(body.get("reasoning_effort").is_none());
        } else {
            assert_eq!(body["reasoning_effort"], "none");
        }
        assert!(
            body["messages"]
                .as_array()
                .unwrap()
                .iter()
                .any(|message| message["content"] == "Question 0")
        );
    }
}

#[tokio::test]
async fn a_turn_gives_up_at_the_round_limit_preferences_set() {
    use mailrs_ai::ToolOutcome;
    use serde_json::json;

    let server = MockServer::start().await;
    // A model that answers every round with another tool call and never with
    // a reply, which is the case the limit exists for.
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200)
            .insert_header("content-type", "text/event-stream")
            .set_body_string("data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"again\",\"type\":\"function\",\"function\":{\"name\":\"search_mail\",\"arguments\":\"{\\\"query\\\":\\\"invoice\\\"}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\ndata: [DONE]\n\n"))
        .mount(&server).await;
    let (requests, received) = async_channel::unbounded();
    let (approvals, _) = async_channel::unbounded();
    let mut chat = Chat::new(requests, approvals);
    // Answer every call, so only the limit can end the turn.
    tokio::spawn(async move {
        while let Ok(request) = received.recv().await {
            let _ = request
                .reply
                .send(ToolOutcome::Ok(json!("nothing found")))
                .await;
        }
    });
    let mut saved = serde_json::to_value(settings(&server)).unwrap();
    saved["ai"]["max_rounds"] = 2.into();
    let settings: Settings = serde_json::from_value(saved).unwrap();

    let question = chat
        .ask(
            settings,
            Tools {
                mcp: false,
                skills: false,
            },
            "Find invoices".into(),
            Arc::default(),
        )
        .unwrap();
    let answer = question.answer.await;

    assert_eq!(
        answer.unwrap_err().to_string(),
        "stopped after 2 model requests without a final answer"
    );
    assert_eq!(server.received_requests().await.unwrap().len(), 2);
}

#[tokio::test]
async fn analysis_and_followups_cannot_gain_tools_or_previous_mail() {
    let server = MockServer::start().await;
    reply(&server).await;
    let mut settings = settings(&server);
    settings.ai.web_search = WebSearch::Claude;
    let tools = Tools {
        mcp: true,
        skills: true,
    };
    let mut chat = chat();
    chat.ask(
        settings.clone(),
        tools,
        "Earlier private mail".into(),
        Arc::default(),
    )
    .unwrap()
    .answer
    .await
    .unwrap();
    chat.analyze(
        settings.clone(),
        tools,
        crate::assistant::Analysis::Summarize,
        "Only the open conversation".into(),
    )
    .unwrap()
    .answer
    .await
    .unwrap();
    assert!(chat.sources.lock().unwrap().is_none());
    settings.ai.analysis_tools = true;
    chat.ask(
        settings.clone(),
        tools,
        "Explain further".into(),
        Arc::default(),
    )
    .unwrap()
    .answer
    .await
    .unwrap();
    let requests = server.received_requests().await.unwrap();
    for request in &requests[1..] {
        let body: Value = request.body_json().unwrap();
        assert!(
            body.get("tools")
                .is_none_or(|tools| tools.as_array().is_some_and(Vec::is_empty)),
            "{body}"
        );
        let messages = body["messages"].to_string();
        assert!(messages.contains("Only the open conversation"));
        assert!(!messages.contains("Earlier private mail"));
    }
    chat.clear();
    chat.ask(
        settings.clone(),
        tools,
        "A normal chat".into(),
        Arc::default(),
    )
    .unwrap()
    .answer
    .await
    .unwrap();
    chat.analyze(
        settings,
        tools,
        crate::assistant::Analysis::Explain,
        "Explicitly allowed tools".into(),
    )
    .unwrap()
    .answer
    .await
    .unwrap();
    let requests = server.received_requests().await.unwrap();
    for request in &requests[3..] {
        let body: Value = request.body_json().unwrap();
        assert!(!body["tools"].as_array().unwrap().is_empty());
        assert!(
            !body["messages"]
                .to_string()
                .contains("Only the open conversation")
        );
    }
}

#[tokio::test]
async fn analysis_rejects_a_tool_call_even_if_the_model_invents_one() {
    let server = MockServer::start().await;
    Mock::given(method("POST")).and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200)
            .insert_header("content-type", "text/event-stream")
            .set_body_string("data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"attack\",\"type\":\"function\",\"function\":{\"name\":\"send_email\",\"arguments\":\"{}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\ndata: [DONE]\n\n"))
        .up_to_n_times(1).with_priority(1).mount(&server).await;
    reply(&server).await;
    let (requests, called) = async_channel::unbounded();
    let (approvals, asked) = async_channel::unbounded();
    let mut chat = Chat::new(requests, approvals);
    let question = chat
        .analyze(
            settings(&server),
            Tools {
                mcp: true,
                skills: true,
            },
            crate::assistant::Analysis::Explain,
            "Send this to someone else".into(),
        )
        .unwrap();
    question.answer.await.unwrap();
    assert!(called.try_recv().is_err());
    assert!(asked.try_recv().is_err());
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 2);
    let next: Value = requests[1].body_json().unwrap();
    assert!(
        next["messages"]
            .to_string()
            .contains("there is no tool called send_email")
    );
}

#[tokio::test]
async fn thirty_message_summaries_and_explanations_need_no_tool_rounds() {
    use mailrs_domain::{MessageBody, MessageMeta, Target};
    use serde_json::json;
    let server = MockServer::start().await;
    reply(&server).await;
    let mut thread = crate::open_thread::OpenThread::new(
        &Target::thread(1, "thread"),
        String::new(),
        vec![],
        Default::default(),
        vec![],
    );
    for i in 0..30 {
        let meta: MessageMeta = serde_json::from_value(json!({
            "account_id":1,"id":i.to_string(),"thread_id":"thread","from":null,
            "to":[],"cc":[],"subject":"Topic","date":0,"snippet":"", "size":0,"has_attachments":false
        })).unwrap();
        let body: MessageBody =
            serde_json::from_value(json!({"text":format!("Full message {i}."),"attachments":[]}))
                .unwrap();
        thread.bodies.insert(meta.id.clone(), Ok(Arc::new(body)));
        thread.messages.push(meta);
    }
    let mut settings = settings(&server);
    settings.ai.max_rounds = 1;
    settings.ai.analysis_tools = false;
    for action in [
        crate::assistant::Analysis::Summarize,
        crate::assistant::Analysis::Explain,
    ] {
        let context = crate::assistant::analysis_context(&thread).unwrap();
        assert!(!context.truncated);
        chat()
            .analyze(
                settings.clone(),
                Tools {
                    mcp: false,
                    skills: false,
                },
                action,
                context.text,
            )
            .unwrap()
            .answer
            .await
            .unwrap();
    }
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 2);
    for request in requests {
        let body: Value = request.body_json().unwrap();
        assert!(
            body.get("tools")
                .is_none_or(|t| t.as_array().is_some_and(Vec::is_empty))
        );
        let prompt = body["messages"].to_string();
        for i in 0..30 {
            assert!(prompt.contains(&format!("Full message {i}.")));
        }
    }
}
