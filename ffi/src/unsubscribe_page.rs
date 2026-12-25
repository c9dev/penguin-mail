//! Reading a list's unsubscribe page out of sight, with a web view Swift
//! owns. `client::unsubscribe_page::hidden` does all of the run: how long a
//! page gets, what is read off it, what may be pressed. Swift is only the
//! engine under it. It loads an address and runs a script in the page, and
//! it says what its view saw: a load starting, ending or failing, an
//! alert, a script's answer.
//!
//! Every call from Rust to the host is a plain call and every answer comes
//! back through [`UnsubscribePage`], because a foreign object cannot be
//! awaited from the owner's thread. A script's answer carries the token
//! the call gave it.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use futures::FutureExt;
use futures::channel::oneshot;
use futures::future::LocalBoxFuture;
use mailrs_client::unsubscribe_page::hidden::{Engine, Hidden, State, Waits};

use crate::owner::Owned;
use crate::{FfiError, PenguinMail};

/// The web view that reads an unsubscribe page. Swift implements it with a
/// `WKWebView` that is never put in a window and keeps nothing: a
/// non-persistent data store, no pop-ups, no downloads, no permission
/// requests, and no navigation the page starts for itself unless
/// [`UnsubscribePage::may_navigate`] says yes. It fetches no pictures, and
/// loads no page before they are blocked: the page is read as text, and a
/// tracking picture would tell the sender it was opened. Every call comes on the
/// owner's thread, so an implementation hops to its own actor.
#[uniffi::export(with_foreign)]
pub trait UnsubscribeHost: Send + Sync {
    /// Starts loading `url`, replacing the page. Says `load_started` when
    /// the load begins and `load_finished` or `load_failed` when it ends.
    fn load(&self, url: String);
    /// The address of the page the view stands on now, after redirects.
    fn at(&self) -> String;
    /// Runs `script` in the page's own world and says its answer, a string,
    /// through `script_answered` or `script_failed` with the same `token`.
    fn run(&self, token: u64, script: String);
    /// Throws the view away for a new one with a data store of its own:
    /// no cookies, cache or storage a page set survives into the next run.
    /// Rust calls it before each page is read and after each run ends, as
    /// the GTK app starts a new view for every run.
    fn reset(&self);
}

/// What the owner keeps of the host: the run over it, and the scripts it
/// has been asked to run and not answered.
pub(crate) struct Page {
    pub(crate) hidden: Rc<Hidden<HostEngine>>,
    host: Arc<dyn UnsubscribeHost>,
    state: Rc<State>,
    answers: Rc<Answers>,
    /// Who holds the view: each run that takes it gets the next number,
    /// and a run that finds its number gone has lost the page it read.
    lease: Cell<u64>,
    /// True while a run is awaiting the view, reading or pressing.
    busy: Cell<bool>,
}

#[derive(Default)]
struct Answers {
    next: Cell<u64>,
    waiting: RefCell<HashMap<u64, oneshot::Sender<Result<String, String>>>>,
}

/// The host as the run's engine.
pub(crate) struct HostEngine {
    host: Arc<dyn UnsubscribeHost>,
    answers: Rc<Answers>,
}

impl Engine for HostEngine {
    fn start(_: Rc<State>) -> HostEngine {
        unreachable!("a host engine is made with its host")
    }

    fn load(&self, url: &str) {
        self.host.load(url.to_string());
    }

    fn at(&self) -> String {
        self.host.at()
    }

    fn run(&self, script: &str) -> LocalBoxFuture<'_, Result<String, String>> {
        let token = self.answers.next.get() + 1;
        self.answers.next.set(token);
        let (tell, hear) = oneshot::channel();
        self.answers.waiting.borrow_mut().insert(token, tell);
        self.host.run(token, script.to_string());
        async move {
            hear.await
                .unwrap_or_else(|_| Err("the view went away".to_string()))
        }
        .boxed_local()
    }
}

impl Page {
    fn new(owned: &Rc<Owned>, host: Arc<dyn UnsubscribeHost>) -> Page {
        let answers = Rc::new(Answers::default());
        let shared: Rc<RefCell<Option<Rc<State>>>> = Rc::default();
        let clock = crate::listing::OwnerClock {
            core: Rc::clone(&owned.core),
            tasks: owned.tasks.spawner(),
        };
        let kept = Arc::clone(&host);
        let hidden = Hidden::over(
            {
                let (shared, answers) = (Rc::clone(&shared), Rc::clone(&answers));
                move |state| {
                    *shared.borrow_mut() = Some(state);
                    HostEngine { host, answers }
                }
            },
            Rc::new(clock),
            Waits::default(),
        );
        let state = shared.borrow_mut().take().expect("the engine was made");
        Page {
            hidden: Rc::new(hidden),
            host: kept,
            state,
            answers,
            lease: Cell::new(0),
            busy: Cell::new(false),
        }
    }
}

/// What the host's view tells Rust, as it happens.
#[derive(uniffi::Object)]
pub struct UnsubscribePage {
    mail: std::sync::Weak<PenguinMail>,
}

impl UnsubscribePage {
    fn page(&self, job: impl FnOnce(&Page) + Send + 'static) {
        if let Some(mail) = self.mail.upgrade() {
            mail.post(move |owned| {
                let page = owned.unsubscribe_page.borrow().clone();
                if let Some(page) = page {
                    job(&page);
                }
            });
        }
    }
}

#[uniffi::export]
impl UnsubscribePage {
    /// A load began.
    pub fn load_started(&self) {
        self.page(|page| page.state.started());
    }

    /// The page, and the redirects an unsubscribe link starts, are loaded.
    pub fn load_finished(&self) {
        self.page(|page| page.state.finished());
    }

    /// The load failed, with the reason the view gave.
    pub fn load_failed(&self, reason: String) {
        self.page(move |page| page.state.arrived(Err(reason)));
    }

    /// The page showed an alert, which some pages use to say the result.
    pub fn alerted(&self, message: String) {
        self.page(move |page| page.state.alerted(message));
    }

    /// A script's answer.
    pub fn script_answered(&self, token: u64, answer: String) {
        self.page(move |page| {
            if let Some(tell) = page.answers.waiting.borrow_mut().remove(&token) {
                let _ = tell.send(Ok(answer));
            }
        });
    }

    /// A script that threw, or that the view could not run.
    pub fn script_failed(&self, token: u64, reason: String) {
        self.page(move |page| {
            if let Some(tell) = page.answers.waiting.borrow_mut().remove(&token) {
                let _ = tell.send(Err(reason));
            }
        });
    }

    /// Whether the page may go somewhere now: while the first page settles
    /// and while a form is being pressed, but not on its own in between.
    pub async fn may_navigate(&self) -> bool {
        self.asked(|state| state.may_navigate()).await
    }

    /// Whether a `confirm()` the page asks gets OK: only during a press,
    /// which the person already said yes to.
    pub async fn confirms(&self) -> bool {
        self.asked(|state| state.confirms()).await
    }
}

impl UnsubscribePage {
    async fn asked(&self, ask: impl FnOnce(&State) -> bool + Send + 'static) -> bool {
        let Some(mail) = self.mail.upgrade() else {
            return false;
        };
        mail.run(move |owned| {
            Box::pin(async move {
                owned
                    .unsubscribe_page
                    .borrow()
                    .as_ref()
                    .is_some_and(|page| ask(&page.state))
            })
        })
        .await
        .unwrap_or(false)
    }
}

#[uniffi::export]
impl PenguinMail {
    /// Gives Rust the web view to read unsubscribe pages with, and the
    /// object the view reports to. Until it is set, a list whose way out is
    /// a page goes to the person's own browser, as it does for a build with
    /// no such view.
    pub async fn set_unsubscribe_host(
        self: Arc<Self>,
        host: Arc<dyn UnsubscribeHost>,
    ) -> Result<Arc<UnsubscribePage>, FfiError> {
        let weak = Arc::downgrade(&self);
        self.run(move |owned| {
            Box::pin(async move {
                let page = Page::new(&owned, host);
                owned.unsubscribe_page.replace(Some(Rc::new(page)));
                Arc::new(UnsubscribePage { mail: weak })
            })
        })
        .await
    }
}

impl Owned {
    /// Takes the view for a run: a new view that kept nothing of the last,
    /// and the number that names the run's hold on it. `None` while another
    /// run is awaiting the view, or when there is no host.
    pub(crate) fn claim_page(&self) -> Option<u64> {
        let page = self.unsubscribe_page.borrow().clone()?;
        if page.busy.get() {
            return None;
        }
        let lease = page.lease.get() + 1;
        page.lease.set(lease);
        page.host.reset();
        page.answers.waiting.borrow_mut().clear();
        Some(lease)
    }

    /// Whether the run holding `lease` still has the page it read.
    pub(crate) fn holds_page(&self, lease: u64) -> bool {
        self.unsubscribe_page
            .borrow()
            .as_ref()
            .is_some_and(|page| page.lease.get() == lease)
    }

    /// Marks the view as awaited by a run, or free again.
    pub(crate) fn set_page_busy(&self, busy: bool) {
        if let Some(page) = self.unsubscribe_page.borrow().as_ref() {
            page.busy.set(busy);
        }
    }

    /// Throws away what the run holding `lease` read, unless another run
    /// has taken the view since.
    pub(crate) fn release_page(&self, lease: u64) {
        let page = self.unsubscribe_page.borrow().clone();
        if let Some(page) = page
            && page.lease.get() == lease
        {
            page.host.reset();
            page.answers.waiting.borrow_mut().clear();
        }
    }

    /// The hidden page the host reads with, if Swift gave one.
    pub(crate) fn hidden_page(&self) -> Option<Rc<Hidden<HostEngine>>> {
        self.unsubscribe_page
            .borrow()
            .as_ref()
            .map(|page| Rc::clone(&page.hidden))
    }
}
