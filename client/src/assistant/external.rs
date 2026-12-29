//! The tools an outside MCP client may call: the assistant's mail,
//! calendar, contact and task tools, behind the guard in `mailrs_ai::guard`, run
//! on the window like the assistant's own calls but without questions.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use mailrs_ai::guard::Guarded;
use mailrs_ai::{BoxFuture, ToolHost, ToolOutcome, ToolSpec};
use serde_json::Value;

use super::ToolRequest;

/// Everything an outside client can do. Anything not named here (the
/// settings, making or deleting rules, templates, the shell, files, the
/// open window) stays out of its reach. It may run the rules the person
/// made, which does nothing to mail that `organize` and `label` cannot.
pub const TOOLS: &[&str] = &[
    "list_accounts",
    "list_mail",
    "search_mail",
    "read_conversation",
    "read_attachment",
    "send_email",
    "save_draft",
    "list_drafts",
    "edit_draft",
    "delete_draft",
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
    "list_tasks",
    "create_task",
    "update_task",
    "delete_task",
    "list_rules",
    "run_rules",
];

struct Window {
    requests: async_channel::Sender<ToolRequest>,
    tasks_enabled: Arc<AtomicBool>,
}

impl ToolHost for Window {
    fn specs(&self) -> Vec<ToolSpec> {
        super::run::specs(self.tasks_enabled.load(Ordering::Relaxed))
    }

    fn call(&self, name: String, input: Value) -> BoxFuture<ToolOutcome> {
        let requests = self.requests.clone();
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
pub fn host(
    requests: async_channel::Sender<ToolRequest>,
    tasks_enabled: Arc<AtomicBool>,
) -> Arc<dyn ToolHost> {
    Arc::new(Guarded::new(
        Window {
            requests,
            tasks_enabled,
        },
        TOOLS,
    ))
}

/// Runs the queued calls one at a time with `run`. A call that waited in
/// the queue is looked at again when its turn comes: one whose caller has
/// gone is dropped, and while `on` says the server is off the rest are
/// refused, so turning the switch off stops what was already queued.
pub async fn run_queued<F, Fut>(
    calls: async_channel::Receiver<ToolRequest>,
    on: impl Fn() -> bool,
    mut run: F,
) where
    F: FnMut(String, Value) -> Fut,
    Fut: std::future::Future<Output = ToolOutcome>,
{
    while let Ok(request) = calls.recv().await {
        if request.reply.is_closed() {
            continue;
        }
        let outcome = match on() {
            true => run(request.name, request.input).await,
            false => ToolOutcome::Err("Other AI apps are turned off in Preferences.".into()),
        };
        let _ = request.reply.send(outcome).await;
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use serde_json::json;

    use super::*;

    fn request(name: &str) -> (ToolRequest, async_channel::Receiver<ToolOutcome>) {
        let (reply, answer) = async_channel::bounded(1);
        let request = ToolRequest {
            name: name.into(),
            input: json!({}),
            picked_files: Arc::default(),
            reply,
        };
        (request, answer)
    }

    #[tokio::test]
    async fn switching_off_refuses_what_was_already_queued_and_gone_callers_are_skipped() {
        let (queue, calls) = async_channel::unbounded();
        let (first, first_answer) = request("first");
        let (gone, gone_answer) = request("gone");
        let (late, late_answer) = request("late");
        for r in [first, gone, late] {
            queue.send(r).await.unwrap();
        }
        drop(gone_answer);
        drop(queue);
        let on = Cell::new(true);
        let ran = RefCell::new(Vec::new());
        run_queued(
            calls,
            || on.get(),
            |name, _| {
                ran.borrow_mut().push(name);
                // The person turns the switch off while the first call runs.
                on.set(false);
                std::future::ready(ToolOutcome::Ok(json!(1)))
            },
        )
        .await;
        assert_eq!(
            *ran.borrow(),
            ["first"],
            "the gone caller and the late call never ran"
        );
        assert_eq!(
            first_answer.recv().await.unwrap(),
            ToolOutcome::Ok(json!(1))
        );
        assert!(
            matches!(late_answer.recv().await.unwrap(), ToolOutcome::Err(e) if e.contains("turned off"))
        );
    }
}
