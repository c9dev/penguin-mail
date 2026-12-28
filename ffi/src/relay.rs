//! Other AI Apps: the standing socket outside MCP apps reach the mail
//! tools through, and the relay the executable becomes when one starts it.
//!
//! The socket is open exactly while the Other AI Apps switch is on. A call
//! that comes over it runs on the owner like any tool call but asks no
//! question, and is refused while the switch is off. It needs no window:
//! the owner holds what the tools read.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use mailrs_client::assistant::ToolRequest;
use mailrs_client::assistant::external;
use mailrs_client::assistant::relay::{self, Bridge};
use mailrs_client::core::Core;

use crate::owner::{Owned, Preferences};

/// The standing socket, its queue of calls, and whether it is opening.
pub(crate) struct Outside {
    bridge: RefCell<Option<Bridge>>,
    opening: Cell<bool>,
    tasks_enabled: std::sync::Arc<std::sync::atomic::AtomicBool>,
    requests: async_channel::Sender<ToolRequest>,
    calls: RefCell<Option<async_channel::Receiver<ToolRequest>>>,
    /// What runs the calls: an assistant nobody sees, whose questions are
    /// all refused.
    headless: RefCell<Option<Rc<crate::assistant::OpenAssistant>>>,
}

impl Outside {
    pub(crate) fn new() -> Outside {
        let (requests, calls) = async_channel::unbounded();
        Outside {
            bridge: RefCell::default(),
            opening: Cell::new(false),
            tasks_enabled: std::sync::Arc::new(true.into()),
            requests,
            calls: RefCell::new(Some(calls)),
            headless: RefCell::default(),
        }
    }
}

impl Owned {
    /// Starts running the calls outside apps make, and opens the socket if
    /// the switch is on.
    pub(crate) fn start_outside(self: &Rc<Self>) {
        let Some(calls) = self.outside.calls.borrow_mut().take() else {
            return;
        };
        *self.me.borrow_mut() = Rc::downgrade(self);
        let (on, run) = (Rc::downgrade(self), Rc::downgrade(self));
        self.tasks.spawner().spawn(Box::pin(external::run_queued(
            calls,
            move || {
                on.upgrade()
                    .is_some_and(|owned| owned.settings.settings().mcp_server)
            },
            move |name, input| {
                let run = run.clone();
                async move {
                    match run.upgrade() {
                        Some(owned) => run_outside(&owned, &name, input).await,
                        None => mailrs_client::assistant::ToolOutcome::Err(
                            "Penguin Mail is closing.".into(),
                        ),
                    }
                }
            },
        )));
        self.sync_outside();
    }

    /// Opens or closes the socket outside apps use, to match the setting.
    pub(crate) fn sync_outside(&self) {
        let outside = &self.outside;
        outside.tasks_enabled.store(
            self.settings.settings().tasks_enabled,
            std::sync::atomic::Ordering::Relaxed,
        );
        if !self.settings.settings().mcp_server {
            outside.bridge.take();
            return;
        }
        if outside.bridge.borrow().is_some() || outside.opening.replace(true) {
            return;
        }
        let Some(socket) = relay::standing_socket() else {
            outside.opening.set(false);
            tracing::warn!("no runtime folder of this user, so the MCP server stays off");
            return;
        };
        let host = external::host(outside.requests.clone(), outside.tasks_enabled.clone());
        let (core, settings): (Rc<Core>, Rc<dyn Preferences>) =
            (Rc::clone(&self.core), Rc::clone(&self.settings));
        let me = self.me.borrow().clone();
        self.tasks.spawner().spawn(Box::pin(async move {
            let served = core
                .call(async move { relay::serve(&socket, host).await })
                .await;
            let Some(owned) = me.upgrade() else { return };
            owned.outside.opening.set(false);
            match served {
                // The setting may have gone off while the socket opened.
                Ok(bridge) if settings.settings().mcp_server => {
                    *owned.outside.bridge.borrow_mut() = Some(bridge)
                }
                Ok(_) => {}
                Err(err) => tracing::warn!("the MCP server did not start: {err}"),
            }
        }));
    }
}

/// Runs one outside call: the owner's tools, asking nothing.
async fn run_outside(
    owned: &Rc<Owned>,
    name: &str,
    input: relay::Input,
) -> mailrs_client::assistant::ToolOutcome {
    let headless = {
        let mut slot = owned.outside.headless.borrow_mut();
        Rc::clone(slot.get_or_insert_with(|| crate::assistant::OpenAssistant::headless(owned)))
    };
    headless.run_external(owned, name, input).await
}

/// Runs the relay for `args`, the process's own arguments with the program
/// name first, when they ask for it. The Mac app's executable answers
/// this before it starts any window, as the GTK one does: Claude Code and
/// outside MCP apps start the executable itself with `--mcp-bridge` or
/// `--mcp`.
#[uniffi::export]
pub fn is_mcp_relay(args: Vec<String>) -> bool {
    relay::is_relay(&args)
}

/// Runs the relay until its input closes and answers the process's exit
/// code: 0 for a clean end, 1 when there is no socket to reach.
#[uniffi::export]
pub fn run_mcp_relay(args: Vec<String>) -> i32 {
    relay::run(&args)
}
