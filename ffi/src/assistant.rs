//! The assistant for Swift: its pane, its model menu and the tools it runs
//! on the owner's thread.
//!
//! `mailrs_client::assistant::pane::Pane` holds the chat; this file gives
//! it a window to tell (Swift's sink), runs what it asks for (the model's
//! answer, the tool calls, the approval cards) and answers Swift's calls.
//! A call after the handle closed, or an answer for a turn that is no
//! longer the running one, changes nothing.

mod data;
mod desk;

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use std::time::Instant;

use futures::FutureExt;
use futures::future::LocalBoxFuture;
use mailrs_client::assistant::models::{self, ModelCache};
use mailrs_client::assistant::pane::{Change, Pane, Screen, Started, Submit};
use mailrs_client::assistant::run::{Background, Desk, Effects, OnScreen, Tools};
use mailrs_client::assistant::sources::Verdict;
use mailrs_client::assistant::{self, Analysis, ToolRequest, words};
use mailrs_client::settings::Change as SettingsChange;
use mailrs_domain::ThreadSummary;

pub use data::{AssistantChange, AssistantState};
pub use data::{
    AttachmentChipData, BlockData, CardData, ItemData, RowData, SpanData, ToolStateData, TurnData,
    TurnMarkData,
};
use desk::{AssistantDesk, AssistantEffects, Known};

use crate::listing::ThreadKey;
use crate::owner::Owned;
use crate::thread::{PermissionAskData, ThreadHandle};
use crate::{FfiError, PenguinMail};

static NEXT_ASSISTANT: AtomicU64 = AtomicU64::new(0);

/// What an open assistant tells Swift.
#[uniffi::export(with_foreign)]
pub trait AssistantSink: Send + Sync {
    /// The pane changed. Changes come in the order they happened.
    fn changed(&self, change: AssistantChange);
    /// A tool found an account lacking a Google permission: the question
    /// Grant Access puts.
    fn permission(&self, ask: PermissionAskData);
    /// The Google Cloud project has `service` switched off. The page at
    /// `enable_url` turns it on.
    fn api_off(&self, service: String, enable_url: String);
    /// Open this address in the person's browser.
    fn open_url(&self, url: String);
    /// Put this text on the pasteboard.
    fn copy(&self, text: String);
    /// Select this conversation in the main window.
    fn show_thread(&self, key: ThreadKey);
}

/// The answer to a card.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum VerdictData {
    Allow,
    AlwaysAllow,
    DontAllow,
}

impl From<VerdictData> for Verdict {
    fn from(verdict: VerdictData) -> Self {
        match verdict {
            VerdictData::Allow => Verdict::Once,
            VerdictData::AlwaysAllow => Verdict::Always,
            VerdictData::DontAllow => Verdict::Deny,
        }
    }
}

/// What a starting suggestion does when picked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum StarterKind {
    Ask,
    Summarize,
    Explain,
}

/// The explicit requests about one conversation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum AnalysisKind {
    Summarize,
    Explain,
}

impl From<AnalysisKind> for Analysis {
    fn from(kind: AnalysisKind) -> Self {
        match kind {
            AnalysisKind::Summarize => Analysis::Summarize,
            AnalysisKind::Explain => Analysis::Explain,
        }
    }
}

/// One starting suggestion.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct StarterData {
    pub text: String,
    /// The heading it sits under; neighbors with one heading share it.
    pub group: String,
    pub kind: StarterKind,
}

/// One switch of the Tools popover.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ToolSwitchData {
    pub title: String,
    pub description: String,
}

/// The pane's fixed words.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AssistantWords {
    pub intro: String,
    pub placeholder: String,
    pub setup_title: String,
    pub setup_body: String,
    pub setup_button: String,
    pub starters: Vec<StarterData>,
    /// MCP Servers, then Skills.
    pub tools: Vec<ToolSwitchData>,
    pub tools_footer: String,
    pub search_name: String,
    pub waiting_note: String,
}

/// The View menu's Assistant item.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AssistantMenuData {
    pub title: String,
    pub key: Option<crate::commands::KeyEquivalentData>,
}

/// One model of the model menu.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ModelRowData {
    pub id: String,
    pub caption: String,
    pub chosen: bool,
}

/// The model menu: the connection's list, as far as it is known.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ModelMenuData {
    pub heading: String,
    pub rows: Vec<ModelRowData>,
    pub note: Option<String>,
}

/// The open conversation, as the main window reports it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct OpenConversationData {
    pub key: ThreadKey,
    pub subject: String,
}

/// What the main window shows, which the tools read as "on screen".
#[derive(Debug, Clone, Default, PartialEq, Eq, uniffi::Record)]
pub struct OnScreenData {
    /// The mailbox's title, as the header shows it.
    pub mailbox: String,
    /// The account of the mailbox in view, when it is one account's.
    pub account: Option<i64>,
    pub open: Option<OpenConversationData>,
    pub selected: Vec<ThreadKey>,
}

struct SinkScreen(Arc<dyn AssistantSink>);

impl Screen for SinkScreen {
    fn changed(&self, change: Change) {
        self.0.changed(change.into());
    }

    fn allow(&self, _key: String) {
        // Saved by the open assistant, which holds the owner.
    }
}

/// A screen that also saves an Always Allow answer.
struct OwnerScreen {
    sink: SinkScreen,
    owned: std::rc::Weak<Owned>,
}

impl Screen for OwnerScreen {
    fn changed(&self, change: Change) {
        self.sink.changed(change);
    }

    fn allow(&self, key: String) {
        if let Some(owned) = self.owned.upgrade() {
            owned.change_settings(SettingsChange::AllowTool(key));
        }
    }
}

/// The assistant, as the owner keeps it.
pub(crate) struct OpenAssistant {
    pub(crate) pane: RefCell<Pane>,
    pub(crate) sink: Arc<dyn AssistantSink>,
    owned: std::rc::Weak<Owned>,
    known: Rc<RefCell<Known>>,
    reported: RefCell<OnScreenData>,
    cache: RefCell<ModelCache>,
    closed: Cell<bool>,
}

/// Draws nothing: the assistant outside apps' calls run through.
struct NullScreen;

impl Screen for NullScreen {
    fn changed(&self, _change: Change) {}
    fn allow(&self, _key: String) {}
}

struct NullSink;

impl AssistantSink for NullSink {
    fn changed(&self, _change: AssistantChange) {}
    fn permission(&self, _ask: PermissionAskData) {}
    fn api_off(&self, _service: String, _enable_url: String) {}
    fn open_url(&self, _url: String) {}
    fn copy(&self, _text: String) {}
    fn show_thread(&self, _key: ThreadKey) {}
}

impl OpenAssistant {
    /// An assistant nobody sees, for the calls outside apps make. Its pane
    /// is closed, so every question a tool puts to it is answered No.
    pub(crate) fn headless(owned: &Rc<Owned>) -> Rc<OpenAssistant> {
        let (requests, _) = async_channel::unbounded();
        let (mut pane, _) = Pane::new(Rc::new(NullScreen), requests);
        pane.close();
        Rc::new(OpenAssistant {
            pane: RefCell::new(pane),
            sink: Arc::new(NullSink),
            owned: Rc::downgrade(owned),
            known: Rc::default(),
            reported: RefCell::default(),
            cache: RefCell::default(),
            closed: Cell::new(true),
        })
    }

    /// Runs one call an outside app made: the tools as they are for an
    /// outside client, which is asked nothing.
    pub(crate) async fn run_external(
        self: &Rc<Self>,
        owned: &Rc<Owned>,
        name: &str,
        input: mailrs_client::assistant::relay::Input,
    ) -> assistant::ToolOutcome {
        self.read_known(owned).await;
        Tools::new(
            owned.core.modules(),
            Rc::clone(&owned.core) as Rc<dyn Background>,
            self.desk() as Rc<dyn Desk>,
            self.effects(),
        )
        .external()
        .run(name, input)
        .await
    }

    fn effects(self: &Rc<Self>) -> Rc<dyn Effects> {
        Rc::new(AssistantEffects {
            owned: self.owned.clone(),
            open: Rc::downgrade(self),
        })
    }

    fn desk(&self) -> Rc<AssistantDesk> {
        Rc::new(AssistantDesk {
            owned: self.owned.clone(),
            known: Rc::clone(&self.known),
        })
    }

    /// Reads what the tools ask of the window without waiting: the
    /// accounts and labels from the store, the rows the person selected
    /// from the lists that hold them.
    async fn read_known(self: &Rc<Self>, owned: &Rc<Owned>) {
        let settings = owned.settings.settings();
        let Ok(accounts) = crate::compose::accounts(owned, &settings).await else {
            return;
        };
        let ids: Vec<_> = accounts.iter().map(|a| a.id).collect();
        let labels = owned
            .core
            .read(move |c| {
                let mut all = std::collections::HashMap::new();
                for id in ids {
                    all.insert(id, mailrs_store::labels::list_labels(c, id)?);
                }
                Ok(all)
            })
            .await
            .unwrap_or_default();
        let reported = self.reported.borrow().clone();
        let mut selected: Vec<ThreadSummary> = Vec::new();
        for list in owned.open_lists() {
            for row in list.rows_for(&reported.selected) {
                if !selected
                    .iter()
                    .any(|have| have.account_id == row.account_id && have.id == row.id)
                {
                    selected.push(row);
                }
            }
        }
        *self.known.borrow_mut() = Known {
            accounts,
            labels,
            on_screen: OnScreen {
                mailbox: reported.mailbox,
                open: reported.open.map(|open| {
                    desk::open_conversation(
                        open.key.account,
                        open.key.thread_id,
                        open.key.message_id,
                        open.subject,
                    )
                }),
                selected,
            },
            account_in_view: reported.account,
        };
    }

    /// Runs the model's tool calls one at a time, each against what the
    /// window shows when its turn comes.
    async fn serve(self: Rc<Self>, requests: async_channel::Receiver<ToolRequest>) {
        while let Ok(request) = requests.recv().await {
            if request.reply.is_closed() {
                continue;
            }
            let outcome = match (self.closed.get(), self.owned.upgrade()) {
                (false, Some(owned)) => {
                    self.read_known(&owned).await;
                    let tools = Tools::new(
                        owned.core.modules(),
                        Rc::clone(&owned.core) as Rc<dyn Background>,
                        self.desk() as Rc<dyn Desk>,
                        self.effects(),
                    )
                    .with_picked_files(request.picked_files.clone())
                    // Stop drops the other end, which calls the tool off
                    // before it asks or changes anything.
                    .with_caller(request.reply.clone());
                    tools.run(&request.name, request.input.clone()).await
                }
                _ => assistant::ToolOutcome::Err("The app is closing.".into()),
            };
            let _ = request.reply.send(outcome).await;
        }
    }

    /// Shows the questions the tools and sources ask, as cards.
    async fn cards(
        self: Rc<Self>,
        asked: async_channel::Receiver<mailrs_client::assistant::sources::ApprovalRequest>,
    ) {
        while let Ok(request) = asked.recv().await {
            self.pane.borrow_mut().card(request);
        }
    }

    /// Runs a question the pane started: feeds it the model's events, then
    /// its answer.
    fn drive(self: &Rc<Self>, owned: &Rc<Owned>, started: Started) {
        let Started {
            turn,
            events,
            answer,
        } = started;
        let late = events.clone();
        let spawner = owned.tasks.spawner();
        let this = Rc::clone(self);
        spawner.spawn(Box::pin(async move {
            while let Ok(event) = events.recv().await {
                this.pane.borrow_mut().event(turn, event);
            }
        }));
        let (this, core) = (Rc::clone(self), Rc::clone(&owned.core));
        spawner.spawn(Box::pin(async move {
            let result = core.call(answer).await;
            let mut pane = this.pane.borrow_mut();
            // The answer can land before every event was drawn, and those
            // belong above the end of the turn.
            pane.drain(turn, &late);
            pane.answered(turn, result.map_err(|err| err.to_string()));
        }));
    }

    /// Ends the chat as the app quits.
    pub(crate) fn close_for_quit(&self) {
        self.close();
    }

    fn close(&self) {
        if !self.closed.replace(true) {
            self.pane.borrow_mut().close();
        }
    }
}

/// An assistant Swift has open. Dropping it closes the assistant.
#[derive(uniffi::Object)]
pub struct AssistantHandle {
    /// Weak, so an open assistant does not keep the core alive.
    mail: Weak<PenguinMail>,
    key: u64,
}

#[uniffi::export]
impl PenguinMail {
    /// Opens the assistant, which draws into `sink`.
    pub async fn open_assistant(
        self: Arc<Self>,
        sink: Arc<dyn AssistantSink>,
    ) -> Result<Arc<AssistantHandle>, FfiError> {
        let key = NEXT_ASSISTANT.fetch_add(1, Ordering::Relaxed);
        self.run(move |owned| -> LocalBoxFuture<'static, ()> {
            Box::pin(async move {
                let (requests, tool_calls) = async_channel::unbounded();
                let screen = OwnerScreen {
                    sink: SinkScreen(Arc::clone(&sink)),
                    owned: Rc::downgrade(&owned),
                };
                let (pane, asked) = Pane::new(Rc::new(screen), requests);
                let open = Rc::new(OpenAssistant {
                    pane: RefCell::new(pane),
                    sink,
                    owned: Rc::downgrade(&owned),
                    known: Rc::default(),
                    reported: RefCell::default(),
                    cache: RefCell::default(),
                    closed: Cell::new(false),
                });
                let settings = owned.settings.settings();
                open.pane.borrow_mut().refresh(&settings);
                let spawner = owned.tasks.spawner();
                spawner.spawn(Box::pin(Rc::clone(&open).serve(tool_calls)));
                spawner.spawn(Box::pin(Rc::clone(&open).cards(asked)));
                owned.assistants.borrow_mut().insert(key, open);
            })
        })
        .await?;
        Ok(Arc::new(AssistantHandle {
            mail: Arc::downgrade(&self),
            key,
        }))
    }

    /// The View menu's item for the assistant: its name, and the key the
    /// shortcut table gives `win.assistant` now. Read again after the
    /// shortcuts change.
    pub fn assistant_menu(&self) -> AssistantMenuData {
        AssistantMenuData {
            title: mailrs_domain::translate::gettext("Assistant"),
            key: crate::commands::key_of("win.assistant"),
        }
    }

    /// The pane's fixed words.
    pub fn assistant_words(&self) -> AssistantWords {
        let [mcp, skills] = words::tool_switches();
        AssistantWords {
            intro: words::intro(),
            placeholder: words::placeholder(),
            setup_title: words::setup_title(),
            setup_body: words::setup_body(),
            setup_button: words::setup_button(),
            starters: words::suggestions()
                .into_iter()
                .map(|s| StarterData {
                    group: words::group_heading(s.group),
                    kind: match s.starter {
                        words::Starter::Ask => StarterKind::Ask,
                        words::Starter::Summarize => StarterKind::Summarize,
                        words::Starter::Explain => StarterKind::Explain,
                    },
                    text: s.text,
                })
                .collect(),
            tools: [mcp, skills]
                .into_iter()
                .map(|s| ToolSwitchData {
                    title: s.title,
                    description: s.description,
                })
                .collect(),
            tools_footer: words::tools_footer(),
            search_name: models::search_name(),
            waiting_note: models::waiting_note(),
        }
    }
}

impl AssistantHandle {
    /// Runs `job` on the owner against this assistant, when both exist.
    async fn on_open<T: Send + 'static>(
        &self,
        job: impl FnOnce(Rc<Owned>, Rc<OpenAssistant>) -> LocalBoxFuture<'static, T> + Send + 'static,
    ) -> Result<Option<T>, FfiError> {
        let Some(mail) = self.mail.upgrade() else {
            return Err(FfiError::Closed);
        };
        let key = self.key;
        mail.run(move |owned| {
            let open = owned.assistants.borrow().get(&key).cloned();
            Box::pin(async move {
                match open {
                    Some(open) => Some(job(owned, open).await),
                    None => None,
                }
            })
        })
        .await
    }

    /// [`AssistantHandle::on_open`] for a call Swift makes and forgets.
    fn post_open(&self, job: impl FnOnce(&Rc<Owned>, &Rc<OpenAssistant>) + Send + 'static) {
        let Some(mail) = self.mail.upgrade() else {
            return;
        };
        let key = self.key;
        mail.post(move |owned| {
            let open = owned.assistants.borrow().get(&key).cloned();
            if let Some(open) = open {
                job(owned, &open);
            }
        });
    }
}

#[uniffi::export]
impl AssistantHandle {
    /// Everything the pane shows now, for a window that draws it anew.
    pub async fn state(&self) -> Result<AssistantState, FfiError> {
        let state = self
            .on_open(|_, open| {
                Box::pin(async move { AssistantState::from(open.pane.borrow().snapshot()) })
            })
            .await?;
        state.ok_or(FfiError::Closed)
    }

    /// Reads the connection and its model again, after a setting changed.
    pub fn refresh(&self) {
        self.post_open(|owned, open| {
            let settings = owned.settings.settings();
            open.pane.borrow_mut().refresh(&settings);
        });
    }

    /// Sends what the question box holds. `true` when the box should empty:
    /// the question went, or the model could not be asked and the pane says
    /// why. `false` while a turn runs or when the box holds nothing.
    pub async fn submit(&self, text: String) -> Result<bool, FfiError> {
        let taken = self
            .on_open(move |owned, open| {
                Box::pin(async move {
                    let settings = owned.settings.settings();
                    let submitted = open.pane.borrow_mut().submit(&text, &settings);
                    match submitted {
                        Submit::Keep => false,
                        Submit::Taken(started) => {
                            if let Some(started) = started {
                                open.drive(&owned, started);
                            }
                            true
                        }
                    }
                })
            })
            .await?;
        Ok(taken.unwrap_or(false))
    }

    /// Asks something as if it were typed, as a starting suggestion does.
    pub async fn ask(&self, text: String) -> Result<bool, FfiError> {
        let taken = self
            .on_open(move |owned, open| {
                Box::pin(async move {
                    let settings = owned.settings.settings();
                    let started = open.pane.borrow_mut().ask(text, &settings);
                    match started {
                        Some(started) => {
                            open.drive(&owned, started);
                            true
                        }
                        None => false,
                    }
                })
            })
            .await?;
        Ok(taken.unwrap_or(false))
    }

    /// Starts a fresh chat about the conversation `thread` shows. `false`
    /// when a turn runs or the conversation has no text to send yet; the
    /// pane then says why.
    pub async fn analyze(
        &self,
        kind: AnalysisKind,
        thread: Arc<ThreadHandle>,
    ) -> Result<bool, FfiError> {
        let thread_key = thread.key();
        let started = self
            .on_open(move |owned, open| {
                Box::pin(async move {
                    let settings = owned.settings.settings();
                    let shown = owned.threads.borrow().get(&thread_key).cloned();
                    let context = shown
                        .and_then(|shown| shown.read(mailrs_client::assistant::analysis_context));
                    let context = match context {
                        Some(Ok(context)) => context,
                        Some(Err(problem)) => {
                            open.pane.borrow_mut().note(problem, true);
                            return false;
                        }
                        None => return false,
                    };
                    let started = open
                        .pane
                        .borrow_mut()
                        .analyze(&settings, kind.into(), context);
                    match started {
                        Some(started) => {
                            open.drive(&owned, started);
                            true
                        }
                        None => false,
                    }
                })
            })
            .await?;
        Ok(started.unwrap_or(false))
    }

    /// Ends the running turn, keeping what it did.
    pub fn stop(&self) {
        self.post_open(|_, open| {
            open.pane.borrow_mut().stop();
        });
    }

    /// Starts over with an empty chat. A running turn is left alone.
    pub fn new_chat(&self) {
        self.post_open(|_, open| open.pane.borrow_mut().reset());
    }

    /// The person's answer to a card.
    pub fn decide(&self, card: u64, verdict: VerdictData) {
        self.post_open(move |_, open| open.pane.borrow_mut().decide(card, verdict.into()));
    }

    /// Attaches files to the next question.
    pub fn attach(&self, paths: Vec<String>) {
        self.post_open(move |_, open| {
            open.pane
                .borrow_mut()
                .attach(paths.into_iter().map(PathBuf::from).collect());
        });
    }

    pub fn unattach(&self, index: u32) {
        self.post_open(move |_, open| open.pane.borrow_mut().unattach(index as usize));
    }

    /// The person ticked or unticked line `index` of the mailing-list card
    /// `card`. A line still being read stays unticked.
    pub fn tick(&self, card: u64, index: u32, ticked: bool) {
        self.post_open(move |_, open| {
            open.pane.borrow_mut().tick(card, index as usize, ticked);
        });
    }

    /// The Tools switches, which apply to the next question.
    pub fn set_tools(&self, mcp: bool, skills: bool) {
        self.post_open(move |_, open| open.pane.borrow_mut().set_tools(mcp, skills));
    }

    /// What the main window shows now. The tools read it as "on screen".
    pub fn report_on_screen(&self, shown: OnScreenData) {
        self.post_open(move |_, open| *open.reported.borrow_mut() = shown);
    }

    /// The model menu for what the person typed in its search field.
    pub async fn models(&self, query: String) -> Result<ModelMenuData, FfiError> {
        let menu = self
            .on_open(move |owned, open| {
                Box::pin(async move {
                    // The list can take seconds, and the person can choose a
                    // model or another connection meanwhile. The menu is
                    // built from the settings as they are when the list
                    // answers, and the list is asked for again only when
                    // the connection it came from is gone.
                    let mut settings = owned.settings.settings();
                    let (settings, ai, provider, found) = loop {
                        let ai = settings.ai.clone();
                        let provider = ai.provider;
                        if provider == mailrs_client::settings::AiProvider::Off {
                            return ModelMenuData {
                                heading: String::new(),
                                rows: Vec::new(),
                                note: None,
                            };
                        }
                        let asked = models::list_config(&ai, provider);
                        let found = match asked.clone() {
                            Err(problem) => Err(problem),
                            Ok(config) => {
                                let query_config = config.clone();
                                let core = Rc::clone(&owned.core);
                                let request = open.cache.borrow_mut().request(
                                    config,
                                    Instant::now(),
                                    move || {
                                        async move {
                                            core.call(
                                                async move { models::list(&query_config).await },
                                            )
                                            .await
                                            .map_err(|err| err.to_string())
                                        }
                                        .boxed_local()
                                    },
                                );
                                request.await
                            }
                        };
                        let now = owned.settings.settings();
                        if models::list_config(&now.ai, now.ai.provider) == asked {
                            let (ai, provider) = (now.ai.clone(), now.ai.provider);
                            break (now, ai, provider, found);
                        }
                        settings = now;
                    };
                    let menu = models::menu(&ai, provider, found);
                    if let Some((id, caption)) = menu.current()
                        && !open.closed.get()
                    {
                        let mut pane = open.pane.borrow_mut();
                        pane.known_model(provider, id, caption);
                        pane.refresh(&settings);
                    }
                    ModelMenuData {
                        heading: menu.heading,
                        rows: menu
                            .rows
                            .iter()
                            .filter(|row| models::matches(row, &query))
                            .map(|row| ModelRowData {
                                id: row.id.clone(),
                                caption: row.caption.clone(),
                                chosen: row.chosen,
                            })
                            .collect(),
                        note: menu.note,
                    }
                })
            })
            .await?;
        menu.ok_or(FfiError::Closed)
    }

    /// Makes `id` the assistant's model on its connection. A running turn,
    /// another connection or the model already in use changes nothing.
    pub fn choose_model(&self, id: String) {
        self.post_open(move |owned, open| {
            let settings = owned.settings.settings();
            let running = open.pane.borrow().is_running();
            if let Some(change) = models::choose(&settings.ai, settings.ai.provider, &id, running) {
                owned.change_settings(change);
                let settings = owned.settings.settings();
                open.pane.borrow_mut().refresh(&settings);
            }
        });
    }

    /// Closes the assistant: nothing it still runs reaches Swift again.
    pub fn close(&self) {
        let key = self.key;
        if let Some(mail) = self.mail.upgrade() {
            mail.post(move |owned| {
                if let Some(open) = owned.assistants.borrow_mut().remove(&key) {
                    open.close();
                }
            });
        }
    }
}

impl Drop for AssistantHandle {
    fn drop(&mut self) {
        self.close();
    }
}
