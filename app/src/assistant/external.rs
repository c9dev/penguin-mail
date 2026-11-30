//! The tools an outside MCP client may call: the assistant's mail,
//! calendar and contact tools, behind the guard in `mailrs_ai::guard`, run
//! on the window like the assistant's own calls but without questions.

use std::sync::Arc;

use mailrs_ai::guard::Guarded;
use mailrs_ai::{BoxFuture, ToolHost, ToolOutcome, ToolSpec};
use serde_json::Value;

use super::ToolRequest;

/// Everything an outside client can do. Anything not named here (the
/// settings, rules, templates, the shell, files, the open window) stays
/// out of its reach.
pub const TOOLS: &[&str] = &[
    "list_accounts",
    "list_mail",
    "search_mail",
    "read_conversation",
    "read_attachment",
    "send_email",
    "organize",
    "label",
    "mute",
    "delete_forever",
    "find_contact",
    "create_contact",
    "update_contact",
    "delete_contact",
    "list_calendars",
    "list_events",
    "find_free_time",
    "create_event",
    "update_event",
    "delete_event",
    "answer_invitation",
];

struct Window(async_channel::Sender<ToolRequest>);

impl ToolHost for Window {
    fn specs(&self) -> Vec<ToolSpec> {
        super::run::specs()
    }

    fn call(&self, name: String, input: Value) -> BoxFuture<ToolOutcome> {
        let requests = self.0.clone();
        Box::pin(async move {
            let (reply, answer) = async_channel::bounded(1);
            let request = ToolRequest {
                name,
                input,
                picked_files: Arc::default(),
                reply,
            };
            if requests.send(request).await.is_err() {
                return ToolOutcome::Err("Penguin Mail is closing.".into());
            }
            answer
                .recv()
                .await
                .unwrap_or_else(|_| ToolOutcome::Err("Penguin Mail is closing.".into()))
        })
    }
}

/// The host the standing socket serves: calls go to `requests`, which the
/// app answers on the GTK thread.
pub fn host(requests: async_channel::Sender<ToolRequest>) -> Arc<dyn ToolHost> {
    Arc::new(Guarded::new(Window(requests), TOOLS))
}
