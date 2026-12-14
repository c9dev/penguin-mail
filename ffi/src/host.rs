//! Where Swift's windows and the host's meet, in both directions.
//!
//! Swift asks for a window still drawn by GTK through the [`Handover`],
//! by intent alone: `ffi` hands the request to a callback the app
//! supplies and never names GTK. The app opens Swift's own windows through
//! the [`NativeWindows`] Swift registers.

use std::sync::{Arc, Mutex};

use crate::compose::DraftData;
use crate::listing::ThreadKey;
use crate::owner::{Command, Owner, lock};

/// A window Swift asks the host for.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum HandoverRequest {
    AddAccount,
    /// Preferences, on the page with this name, such as "accounts".
    OpenPreferences {
        page: String,
    },
    OpenCalendar,
    OpenContacts,
    OpenAssistant,
}

/// What the app does with a [`HandoverRequest`]. It runs on the owner,
/// which is GTK's main thread when the app hosts the core.
pub type HandoverCallback = Box<dyn Fn(HandoverRequest) + Send + Sync>;

type Callback = Arc<dyn Fn(HandoverRequest) + Send + Sync>;

/// Swift's one way to a window the host still draws.
#[derive(uniffi::Object)]
pub struct Handover {
    owner: Arc<Owner>,
    /// The app's callback. None until the app supplies one, and always
    /// None on the own thread, where no host window exists.
    app: Mutex<Option<Callback>>,
    /// Closed with the core, after which nothing is handed over.
    gone: async_channel::Receiver<()>,
}

#[uniffi::export]
impl Handover {
    pub fn add_account(&self) {
        self.send(HandoverRequest::AddAccount);
    }

    pub fn open_preferences(&self, page: String) {
        self.send(HandoverRequest::OpenPreferences { page });
    }

    pub fn open_calendar(&self) {
        self.send(HandoverRequest::OpenCalendar);
    }

    pub fn open_contacts(&self) {
        self.send(HandoverRequest::OpenContacts);
    }

    pub fn open_assistant(&self) {
        self.send(HandoverRequest::OpenAssistant);
    }
}

impl Handover {
    pub(crate) fn new(owner: Arc<Owner>, gone: async_channel::Receiver<()>) -> Handover {
        Handover {
            owner,
            app: Mutex::new(None),
            gone,
        }
    }

    pub(crate) fn set(&self, callback: HandoverCallback) {
        *lock(&self.app) = Some(Arc::from(callback));
    }

    /// Lets the app's callback go, on the calling thread. The hosting app
    /// closes the core on its main thread, where its callback may only be
    /// dropped.
    pub(crate) fn forget(&self) {
        let callback = lock(&self.app).take();
        drop(callback);
    }

    /// Hands `request` to the app's callback on the owner. With no app to
    /// take it, or once the core closed, it goes nowhere.
    fn send(&self, request: HandoverRequest) {
        if self.gone.is_closed() {
            return;
        }
        let Some(app) = lock(&self.app).clone() else {
            tracing::info!(?request, "no host window to hand this to; dropped");
            return;
        };
        let command: Command = Box::new(move |_owned| {
            app(request);
            Box::pin(async {})
        });
        // Refused only once the owner closed.
        let _ = self.owner.send(command);
    }
}

/// The windows Swift draws, which the app opens: from the Dock, the tray,
/// a notification or a `mailto:` link. Swift implements it and registers
/// it at start; it is called on the owner's thread, so an implementation
/// hops to its own actor.
#[uniffi::export(with_foreign)]
#[async_trait::async_trait]
pub trait NativeWindows: Send + Sync {
    /// Shows the main window, opening it when none is open.
    fn open_main(&self);
    /// Shows the main window on the conversation `key`, as a notification
    /// asks.
    fn open_thread(&self, key: ThreadKey);
    /// Opens a composer on `draft`.
    fn open_composer(&self, draft: DraftData);
    /// Brings a native window to the front, and says whether one was open
    /// to bring.
    fn bring_forward(&self) -> bool;
    /// Keeps what every open composer holds, for the app quitting: each
    /// saves its message or, when it holds nothing, throws it away. False
    /// when one could not be saved; that composer stays open and says why.
    async fn save_all(&self) -> bool;
}
