//! The bridge between a frontend and the sync core. The frontend owns the
//! main thread; a tokio runtime runs the engine and every database and
//! network call. The UI hands futures to `Core::call` and awaits the
//! result on its main loop, which in the GTK app is GLib's.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use mailrs_discover::{Found, JmapFound, Net, RealNet, Security, SrvRecord};
use mailrs_domain::{
    Account, AccountId, AccountState, ChangeEvent, MailSet, Provider, SignInClient, Target,
};
use mailrs_pgp::{Pgp, PgpError};
use mailrs_smime::{Smime, SmimeError};
use mailrs_store::services::{FoundService, Miss, ServiceKind};
use mailrs_store::{Db, StoreError, accounts};
use mailrs_sync::config::{Config, config_path, data_dir, migrate_old_dirs};
use mailrs_sync::lock::{LockError, SyncLock};
use mailrs_sync::passwords::{PasswordStore, Secrets};
use mailrs_sync::read_inbox::MarkedRead;
use mailrs_sync::services::finding;
use mailrs_sync::sign_in::app_password::{
    NewGmailImap, check_gmail, gmail_imap_signed_in, read_pasted,
};
use mailrs_sync::sign_in::own_client::{OwnClient, saved_project};
use mailrs_sync::sign_in::{
    Browser, BrowserReady, BrowserSignInError, CalendarClient, ClientSource, JmapBrowser,
    KeptClient, NewCalDav, NewImap, NewJmap, NewPop3, Wanted, caldav_signed_in,
    caldav_signed_in_again, calendar_consent, check_pop3, google_sign_in, imap_signed_in,
    in_browser, jmap_in_browser, jmap_signed_in, kept_own_client, pop3_signed_in,
};
use mailrs_sync::{
    AccountServices, AccountSettings, AccountSync, Accounts, BackendError, Clients, Connector,
    ContactBook, Failure, History, Imported, Invitations, KeptImport, MailAction, MailActions,
    Mailboxes, MovedFrom, OneClick, Outbox, Outcome, SyncEngine, SyncError, Undone, connect_caldav,
    connect_imap, connect_jmap, connect_pop3, now_millis, pop3_servers_for, servers_for,
};

use crate::add_account::lookup::{Check, Heard, check_of_url};
use crate::add_account::{Attempt, JmapAttempt};
use crate::assistant::run::{Background, Modules};
use crate::demo::{self, DemoMail};
use crate::starting::{self, Connected, Starting};
use mailrs_domain::translate::{fill, gettext, with_reason};

mod goa;

/// The store could not be updated to this version, and the copy taken
/// before the attempt was put back. Startup shows this with a way to
/// report it, since only a fixed release can open the store again.
#[derive(Debug, thiserror::Error)]
#[error("{message}")]
pub struct StoreNotUpdated {
    pub message: String,
}

pub type Engine = SyncEngine;
pub type Sync = AccountSync;
pub type Actions = MailActions<RunningEngine>;
/// Reads mailboxes for the window and the assistant alike.
pub type Lists = Mailboxes<RunningEngine>;
/// Changes an account's Gmail settings for the dialogs and the assistant
/// alike. See `mailrs_sync::AccountSettings`.
pub type GmailSettings = AccountSettings<RunningEngine>;
/// Reads the accounts' Google contacts. See `mailrs_sync::ContactBook`.
pub type Contacts = ContactBook<RunningEngine>;
/// Reads the invitations in mail and answers them. See
/// `mailrs_sync::Invitations`.
pub type Events = Invitations<RunningEngine>;
/// Holds the messages waiting to go out and sends them when it can. See
/// `mailrs_sync::Outbox`.
pub type Waiting = Outbox<RunningEngine>;
/// Keeps the local copy of every account's calendars fresh. See
/// `mailrs_sync::calendar_copy::CalendarCopy`. Built over `RunningEngine`,
/// not `SyncEngine`, like every other module here: a changed sync setting
/// replaces the engine, and a copy holding the old one would go stale.
pub type CalendarCopy = mailrs_sync::calendar_copy::CalendarCopy<RunningEngine>;

/// The engine that runs now. Changing the sync settings replaces it, so mail
/// actions look accounts up here rather than keep one engine.
#[derive(Default)]
pub struct RunningEngine(Mutex<Option<Arc<Engine>>>);

impl RunningEngine {
    fn current(&self) -> Option<Arc<Engine>> {
        self.lock().clone()
    }

    fn replace(&self, engine: Option<Arc<Engine>>) -> Option<Arc<Engine>> {
        std::mem::replace(&mut *self.lock(), engine)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Option<Arc<Engine>>> {
        self.0.lock().expect("engine lock poisoned")
    }
}

impl RunningEngine {
    /// Starts the account in the engine that runs now.
    pub fn start_account(&self, account_id: AccountId, services: AccountServices) {
        if let Some(engine) = self.current() {
            engine.start_account(account_id, services);
        }
    }

    /// Stops the account in the engine that runs now.
    pub fn stop_account(&self, account_id: AccountId) {
        if let Some(engine) = self.current() {
            engine.stop_account(account_id);
        }
    }
}

impl Accounts for RunningEngine {
    fn account(&self, account_id: AccountId) -> Option<Arc<Sync>> {
        self.current()?.account(account_id).ok()
    }
}

pub struct Core {
    runtime: tokio::runtime::Runtime,
    pub db: Db,
    /// The import under way, or just ended. It is here so that it runs on
    /// when the dialog closes.
    pub importing: RefCell<Option<Arc<crate::import::job::Job>>>,
    pub demo: bool,
    /// Where the mail store lives, for About's backup line.
    pub store_path: PathBuf,
    /// The sample accounts' servers, in demo mode only.
    demo_mail: Option<Arc<DemoMail>>,
    engine: Arc<RunningEngine>,
    actions: Arc<Actions>,
    lists: Arc<Lists>,
    gmail_settings: Arc<GmailSettings>,
    contacts: Arc<Contacts>,
    invitations: Arc<Events>,
    calendar: Arc<mailrs_sync::Calendar<RunningEngine>>,
    calendar_copy: Arc<CalendarCopy>,
    outbox: Arc<Waiting>,
    rules: Arc<mailrs_sync::rules::RulesEngine<RunningEngine>>,
    /// The sync settings and, for accounts added through the old setup
    /// page, their own Google client.
    config: RefCell<Config>,
    /// The person's own gpg, found once at startup. With none, every
    /// OpenPGP control stays out of the window rather than failing later.
    pgp: Option<Pgp>,
    /// What a test says the engines hold, in place of the person's own gpg
    /// and gpgsm. While it is set it is the whole truth about both.
    #[cfg(any(test, feature = "fake"))]
    fake_keys: RefCell<Option<crate::protection::FakeKeys>>,
    /// Their gpgsm, found the same way, for the S/MIME half of the same
    /// controls.
    smime: Option<Smime>,
    /// What the engines said about signed messages this run, so reopening
    /// one does not start gpg again. Memory only.
    pub verdicts: RefCell<crate::protection::remembered::Verdicts>,
    /// Why the last search found no calendar or contacts server for an
    /// account, read from the store at startup and kept by each search, so
    /// Preferences words its Not Available lines without waiting.
    misses: RefCell<HashMap<(AccountId, ServiceKind), Miss>>,
    /// The IMAP accounts whose server also speaks JMAP, with the session
    /// to sign in to, as `look_for_jmap` found them.
    switch_offers: RefCell<HashMap<AccountId, JmapFound>>,
    /// The desktop's Online Accounts, or a stand-in in the demo.
    goa: Arc<dyn mailrs_sync::goa::OnlineAccounts>,
    /// What the app last read from it.
    goa_state: Arc<goa::GoaState>,
    /// The watch on it, while one runs.
    goa_watch: RefCell<Option<tokio::task::JoinHandle<()>>>,
    /// Whether an account reads through Online Accounts.
    goa_linked: Cell<bool>,
    /// The accounts `look_for_jmap` has looked at this run, found or not.
    switch_looked: RefCell<HashSet<AccountId>>,
    /// Where each kind of account keeps what signs it in: the keyring, or
    /// memory in the demo, which never touches the person's keyring.
    secrets: Secrets,
    events_tx: async_channel::Sender<ChangeEvent>,
    pub events: async_channel::Receiver<ChangeEvent>,
    started_tx: async_channel::Sender<AccountId>,
    /// Each account whose sync started, once per start.
    pub started: async_channel::Receiver<AccountId>,
    in_flight: Arc<AtomicUsize>,
    /// Whether the computer has a network, as the network monitor last
    /// said. A new engine, after a change to the sync settings, starts
    /// from this rather than from the engine's own guess.
    network: Cell<bool>,
    /// Whether the main window is open, as `set_window_open` last said.
    /// False until the first `show_window`, so a process that starts in
    /// the tray with `--background` polls at the tray's own pace rather
    /// than the window's; a new engine, after a change to the sync
    /// settings, starts from this rather than reopening as the window.
    window_open: Cell<bool>,
    /// The person chose to keep less mail since the app started. It stays
    /// set, so a later settings change cannot drop the pending rewrite.
    kept_less: Cell<bool>,
    /// Keeps `penguin-mail-cli sync` off this store while the app runs.
    /// Changing the sync settings restarts the engine in this process, so
    /// the lock stays with the core rather than with one engine.
    /// The demo takes none.
    _sync_lock: Option<SyncLock>,
    /// The demo's own folder, holding its store and settings, removed
    /// when the core closes. Last, so the store closes before it goes.
    demo_folder: Option<crate::demo::folder::DemoFolder>,
}

/// Counts a user operation until its task finishes, even if nobody awaits it.
struct InFlight(Arc<AtomicUsize>);

impl InFlight {
    fn new(counter: &Arc<AtomicUsize>) -> Self {
        counter.fetch_add(1, Ordering::SeqCst);
        InFlight(Arc::clone(counter))
    }
}

impl Drop for InFlight {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Core {
    /// The demo's own folder, where its settings belong too. None outside
    /// the demo.
    pub fn demo_folder(&self) -> Option<&Path> {
        self.demo_folder.as_ref().map(|folder| folder.path())
    }

    /// The in-memory Gmail behind a demo Gmail account, for tests that
    /// check what went out, this crate's and other crates'.
    #[cfg(any(test, feature = "fake"))]
    pub fn demo_gmail(&self, account_id: AccountId) -> Option<Arc<mailrs_sync::fake::FakeGmail>> {
        self.demo_mail.as_ref()?.gmail(account_id)
    }

    /// The in-memory IMAP server behind a demo IMAP account, for tests
    /// that deliver mail to it.
    #[cfg(any(test, feature = "fake"))]
    pub fn demo_imap(&self, account_id: AccountId) -> Option<Arc<mailrs_sync::fake::FakeImap>> {
        self.demo_mail.as_ref()?.imap(account_id)
    }

    /// Opens the store and starts syncing every account.
    pub fn open(demo: bool) -> Result<Rc<Core>> {
        // The AI keys live outside `secrets`, so they are told apart here.
        if demo {
            crate::assistant::keep_keys_in_memory();
        }
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("mailrs-sync")
            .thread_stack_size(mailrs_sync::WORKER_STACK)
            .enable_all()
            .build()
            .context("could not start the async runtime")?;
        let demo_folder = demo
            .then(crate::demo::folder::DemoFolder::make)
            .transpose()
            .context("could not make the demo's folder")?;
        let dir = if let Some(folder) = &demo_folder {
            folder.path().to_path_buf()
        } else {
            migrate_old_dirs();
            mailrs_sync::config::secure_dirs();
            data_dir()?
        };
        std::fs::create_dir_all(&dir)
            .with_context(|| format!("could not create {}", dir.display()))?;
        // The demo's store is its own and new each run, so nothing else
        // could be syncing it.
        let sync_lock = match (!demo).then(|| take_sync_lock(&dir)).transpose() {
            Ok(lock) => lock,
            Err(LockError::Held) => bail!(gettext(
                "Another copy of Penguin Mail, or penguin-mail-cli sync, is syncing your \
                 mail. Stop it, then open Penguin Mail again."
            )),
            Err(err) => return Err(err.into()),
        };
        let db_path: PathBuf = dir.join("mailrs.db");
        let db = match Db::open(&db_path) {
            Ok(db) => db,
            Err(err @ StoreError::Migration { .. }) => {
                tracing::error!(error = %err, "the mail store could not be updated");
                return Err(StoreNotUpdated {
                    message: gettext(
                        "Penguin Mail could not update its mail store, and kept the old one.",
                    ),
                }
                .into());
            }
            Err(err) => return Err(err.into()),
        };
        // A first run has no config file and needs none: new accounts sign
        // in with the client the build carries.
        let config = if demo {
            Config::default()
        } else {
            match Config::load(&config_path()?) {
                Ok(config) => config,
                Err(err) if err.is_missing() => Config::default(),
                Err(err) => return Err(err.into()),
            }
        };
        // Connections check the certificates the person accepted before any
        // account starts.
        match runtime.block_on(db.read(mailrs_store::certificates::all)) {
            Ok(rows) => mailrs_tls::set_pins(pins_of(rows)),
            Err(err) => tracing::warn!(%err, "could not read the accepted certificates"),
        }
        let demo_mail = if demo {
            let seeded = runtime.block_on(demo::seed(&db, now_millis()))?;
            Some(Arc::new(seeded))
        } else {
            None
        };
        let (events_tx, events) = async_channel::bounded(mailrs_sync::events::CHANNEL_EVENTS);
        let (started_tx, started) = async_channel::unbounded();
        let engine = Arc::new(RunningEngine::default());
        // The demo's newsletters point at addresses nobody owns, so its
        // one-click requests go to a fake.
        let one_click = match demo {
            true => OneClick::Fake(Arc::default()),
            false => OneClick::Web,
        };
        let actions = Arc::new(MailActions::new(Arc::clone(&engine), db.clone(), one_click));
        let lists = Arc::new(Mailboxes::new(Arc::clone(&engine), db.clone()));
        let rules = Arc::new(mailrs_sync::rules::RulesEngine::new(
            Arc::clone(&engine),
            db.clone(),
            Arc::clone(&actions),
        ));
        let gmail_settings = Arc::new(AccountSettings::new(Arc::clone(&engine), db.clone()));
        let photo_dir = contact_photo_dir(demo, &dir);
        if demo {
            let photos = photo_dir.clone();
            runtime.block_on(db.write(move |c| demo::seed_contacts(c, &photos)))?;
            runtime.block_on(db.write(|c| demo::seed_tasks(c, now_millis())))?;
            demo::seed_logos(&logo_dir(Some(&dir)));
        }
        let contacts = Arc::new(ContactBook::new(Arc::clone(&engine), db.clone(), photo_dir));
        let outbox = Arc::new(Outbox::new(Arc::clone(&engine), db.clone()));
        let calendar_copy = Arc::new(CalendarCopy::new(Arc::clone(&engine), db.clone()));
        let invitations = Arc::new(Invitations::new(
            Arc::clone(&engine),
            db.clone(),
            Arc::clone(&calendar_copy),
        ));
        // A change still waiting on its Undo toast when the app last
        // stopped has no toast left to close over it, so this run queues
        // it before anything reads or sends the account it belongs to.
        runtime.block_on(calendar_copy.recover_holds())?;
        let calendar = Arc::new(mailrs_sync::Calendar::new(
            Arc::clone(&engine),
            db.clone(),
            Arc::clone(&calendar_copy),
        ));
        let misses = runtime
            .block_on(db.read(mailrs_store::services::all_misses))?
            .into_iter()
            .map(|(account, kind, miss)| ((account, kind), miss))
            .collect();
        let core = Rc::new(Core {
            runtime,
            db,
            demo,
            importing: RefCell::default(),
            store_path: db_path.clone(),
            demo_mail,
            engine,
            actions,
            lists,
            gmail_settings,
            contacts,
            invitations,
            calendar,
            calendar_copy,
            outbox,
            rules,
            config: RefCell::new(config),
            pgp: found(|| Pgp::find().ok()),
            #[cfg(any(test, feature = "fake"))]
            fake_keys: RefCell::default(),
            smime: found(|| Smime::find().ok()),
            verdicts: RefCell::default(),
            misses: RefCell::new(misses),
            switch_offers: RefCell::default(),
            goa: online_accounts(demo),
            goa_state: Arc::default(),
            goa_watch: RefCell::new(None),
            goa_linked: Cell::new(false),
            switch_looked: RefCell::default(),
            secrets: match demo {
                true => Secrets::memory(),
                false => Secrets::keyring(),
            },
            events_tx,
            events,
            started_tx,
            started,
            in_flight: Arc::new(AtomicUsize::new(0)),
            network: Cell::new(
                !demo
                    || demo_network_start(std::env::var("MAILRS_DEMO_NETWORK").ok().as_deref())
                        .unwrap_or(true),
            ),
            window_open: Cell::new(false),
            kept_less: Cell::new(false),
            _sync_lock: sync_lock,
            demo_folder,
        });
        core.start_engine();
        Ok(core)
    }

    /// Whether this copy has a client for a sign-in on `browser`'s page:
    /// the build's own, or for Google an own client the environment names,
    /// or the one an account signing in again kept, which `own_account`
    /// says it has. A copy built from source without the release values
    /// has no built-in client. Half an own client counts as one, so the
    /// sign-in goes on to say which value is missing.
    pub fn built_with_sign_in(&self, browser: Browser, own_account: bool) -> bool {
        let clients = Clients::current();
        match browser {
            Browser::Google => {
                own_account
                    || !matches!(
                        google_sign_in(&clients, None),
                        Err(BrowserSignInError::NoClient(_))
                    )
            }
            Browser::Microsoft => {
                // An own client named in the environment counts as a
                // client even in a build without the built-in one, as a
                // Google sign-in takes the environment's own client even
                // when the build has none.
                clients.own_microsoft.is_some() || clients.microsoft.is_some()
            }
        }
    }

    /// Where the client of a Google sign-in started now would come from,
    /// with `chosen` the setup's client, or why it cannot start. The
    /// environment is read again on each call. An account's kept client is
    /// not looked up here, so a sign-in again that would take it reads as
    /// the built-in one.
    pub fn google_sign_in_client(
        &self,
        chosen: Option<&OwnClient>,
    ) -> Result<ClientSource, BrowserSignInError> {
        google_sign_in(&Clients::current().with_chosen(chosen.cloned()), None)
            .map(|choice| choice.source)
    }

    /// What connecting, signing in and forgetting an account needs, with
    /// the settings as they are now.
    fn connector(&self) -> Connector {
        Connector {
            db: self.db.clone(),
            config: self.config.borrow().clone(),
            clients: Clients::current(),
            secrets: self.secrets.clone(),
            goa: self.goa.clone(),
        }
    }

    /// The sync section of `config.toml`.
    pub fn sync_config(&self) -> mailrs_sync::config::SyncConfig {
        self.config.borrow().sync.clone()
    }

    /// Where the client of a Google sign-in for `address` would come
    /// from, with `chosen` the setup's client: as
    /// [`Core::google_sign_in_client`], and the account's kept client when
    /// `address` is an account that signed in through its own project.
    /// Unlike that one it never fails: a sign-in that cannot start says
    /// so itself.
    pub async fn google_sign_in_source(
        &self,
        chosen: Option<&OwnClient>,
        address: Option<String>,
    ) -> ClientSource {
        if let Ok(source @ (ClientSource::Environment | ClientSource::Setup)) =
            self.google_sign_in_client(chosen)
        {
            return source;
        }
        let Some(address) = address else {
            return ClientSource::BuiltIn;
        };
        let own = self
            .read(move |c| {
                // The Google account at the address, which may sit beside a
                // mail account of another provider that holds the same one.
                let Some(account) = accounts::accounts_at(c, &address)?
                    .into_iter()
                    .find(|a| a.provider == mailrs_domain::Provider::Gmail)
                else {
                    return Ok(false);
                };
                Ok(accounts::google_sign_ins(c)?
                    .get(&account.id)
                    .is_some_and(|sign_in| sign_in.client() == SignInClient::Own))
            })
            .await
            .unwrap_or(false);
        if own {
            ClientSource::Kept
        } else {
            ClientSource::BuiltIn
        }
    }

    /// Google Cloud's page of the project the Gmail account at `address`
    /// signs in through, for Preferences' link.
    pub async fn own_project_page(&self, address: String) -> String {
        let connector = self.connector();
        let kept = self
            .call(async move {
                let Connector {
                    db,
                    config,
                    secrets,
                    ..
                } = &connector;
                kept_own_client(db, config, secrets, &address).await
            })
            .await;
        let project = match kept {
            Ok(KeptClient::Found(own)) => own.project_id().map(str::to_string),
            _ => None,
        };
        crate::own_project::project_page(project.as_deref())
    }

    /// The Google project kept from an earlier setup, if there is one.
    /// The demo keeps none.
    pub async fn saved_project(&self) -> Option<OwnClient> {
        if self.demo {
            return None;
        }
        let secrets = self.secrets.clone();
        self.call(async move { Ok::<_, anyhow::Error>(saved_project(&secrets).await) })
            .await
            .ok()
            .flatten()
    }

    /// The step of the own Google project setup the person reached.
    pub fn google_setup_step(&self) -> Option<u8> {
        self.config.borrow().google_setup_step
    }

    /// Remembers the setup step reached, or `None` once the setup ends.
    /// Writes `config.toml`; the demo keeps it in memory. Unlike
    /// `update_sync` it leaves the engine running.
    pub fn set_google_setup_step(&self, step: Option<u8>) -> Result<()> {
        let updated = {
            let mut config = self.config.borrow_mut();
            if config.google_setup_step == step {
                return Ok(());
            }
            config.google_setup_step = step;
            config.clone()
        };
        if !self.demo {
            updated.save(&config_path()?)?;
        }
        Ok(())
    }

    /// Forgets the saved setup step after the setup's client signed an
    /// account in. A file that will not write is logged; the sign-in holds.
    fn finish_google_setup(&self) {
        if let Err(err) = self.set_google_setup_step(None) {
            tracing::warn!(%err, "could not clear the saved Google setup step");
        }
    }

    /// Saves new sync settings and restarts every account's loop with them.
    /// Demo mode keeps them in memory only.
    pub fn update_sync(&self, sync: mailrs_sync::config::SyncConfig) -> Result<()> {
        let updated = {
            let mut config = self.config.borrow_mut();
            if config.sync == sync {
                return Ok(());
            }
            let before = config.engine_config().window_days;
            config.sync = sync;
            if mailrs_sync::window_longer(before, config.engine_config().window_days) {
                self.kept_less.set(true);
            }
            config.clone()
        };
        if !self.demo {
            updated.save(&config_path()?)?;
        }
        if let Some(engine) = self.engine.replace(None) {
            engine.shutdown();
        }
        self.start_engine();
        Ok(())
    }

    fn start_engine(&self) {
        let config = self.config.borrow().clone();
        let (engine, engine_events) = SyncEngine::new(self.db.clone(), config.engine_config());
        let engine = Arc::new(engine);
        engine.set_network(self.network.get());
        engine.set_window_open(self.window_open.get());
        if self.kept_less.get() {
            engine.give_back_when_followed();
        }
        self.engine.replace(Some(Arc::clone(&engine)));
        let forward = self.events_tx.clone();
        self.runtime.spawn(async move {
            while let Ok(event) = engine_events.recv().await {
                if forward.send(event).await.is_err() {
                    break;
                }
            }
        });
        let reach = Arc::new(Reach {
            connector: Connector {
                db: self.db.clone(),
                config,
                clients: Clients::built_in(),
                secrets: self.secrets.clone(),
                goa: self.goa.clone(),
            },
            demo: self.demo_mail.clone(),
        });
        let (running, events, started) = (
            Arc::clone(&self.engine),
            self.events_tx.clone(),
            self.started_tx.clone(),
        );
        let db = self.db.clone();
        self.runtime.spawn(async move {
            let Ok(all) = db.read(accounts::list_accounts).await else {
                return;
            };
            let port = Arc::new(EnginePort {
                engine,
                running,
                db,
                events,
                started,
            });
            let connect = move |account: Account| {
                let reach = Arc::clone(&reach);
                async move { reach.connect(&account).await }
            };
            starting::start_each(all, connect, port, starting::Waits::APP).await;
        });
    }

    /// The tokio runtime, for a port that has to start its own work there.
    pub fn runtime(&self) -> tokio::runtime::Handle {
        self.runtime.handle().clone()
    }

    /// Runs `future` on the tokio runtime and waits for it from the GTK loop.
    ///
    /// `future` is boxed at once, its error made an `anyhow::Error`, and
    /// the rest happens in `call_boxed`, generic over the answer alone: the
    /// app calls this from a few hundred places, and each would otherwise
    /// build its own copy of the whole call.
    pub fn call<T, E, F>(&self, future: F) -> impl Future<Output = Result<T>> + use<'_, T, E, F>
    where
        F: Future<Output = std::result::Result<T, E>> + Send + 'static,
        T: Send + 'static,
        E: Into<anyhow::Error> + Send + 'static,
    {
        self.call_boxed(boxed(future))
    }

    async fn call_boxed<T: Send + 'static>(&self, future: BoxedCall<T>) -> Result<T> {
        let guard = InFlight::new(&self.in_flight);
        let (done, answer) = tokio::sync::oneshot::channel();
        let task = erased(async move {
            let _guard = guard;
            let _ = done.send(future.await);
        });
        let running = self.runtime.spawn(task);
        match answer.await {
            Ok(result) => result,
            // The task ended without answering: it panicked, or the runtime
            // is shutting down. Its handle says which.
            Err(_) => match running.await {
                Err(err) => Err(anyhow!("background task failed: {err}")),
                Ok(()) => Err(anyhow!("background task failed")),
            },
        }
    }

    /// Runs an account's call without losing its provider when a server
    /// asks us to wait. Keep the original error as the source for callers
    /// that still need to inspect it.
    pub fn call_for<T, E, F>(
        &self,
        account_id: AccountId,
        future: F,
    ) -> impl Future<Output = Result<T>> + use<'_, T, E, F>
    where
        F: Future<Output = std::result::Result<T, E>> + Send + 'static,
        T: Send + 'static,
        E: Into<anyhow::Error> + Send + 'static,
    {
        self.call_for_boxed(account_id, boxed(future))
    }

    async fn call_for_boxed<T: Send + 'static>(
        &self,
        account_id: AccountId,
        future: BoxedCall<T>,
    ) -> Result<T> {
        let result = self.call_boxed(future).await;
        let Err(err) = result else {
            return result;
        };
        if !matches!(
            err.downcast_ref::<SyncError>(),
            Some(SyncError::Backend(BackendError::RateLimited(_)))
        ) {
            return Err(err);
        }
        // This runs on the GTK loop, which has no tokio context, so the
        // lookup goes through `read`, which runs it on the runtime.
        let provider = self
            .read(move |c| accounts::account(c, account_id))
            .await
            .ok()
            .flatten()
            .map(|account| mailrs_discover::resolved_provider_name(account.provider_name()))
            .unwrap_or_default();
        if provider.is_empty() {
            return Err(err);
        }
        Err(err.context(SyncError::asked_to_wait(&provider)))
    }

    /// Whether this computer has a gpg to run. Without one the window
    /// offers nothing about OpenPGP.
    pub fn has_gpg(&self) -> bool {
        #[cfg(any(test, feature = "fake"))]
        if let Some(fake) = self.fake_keys.borrow().as_ref() {
            return fake.pgp.is_some();
        }
        self.pgp.is_some()
    }

    /// Has this core answer for the engines from `keys` instead of running
    /// gpg and gpgsm, so a test reads nobody's own keyring. None goes back
    /// to the real ones.
    #[cfg(any(test, feature = "fake"))]
    pub fn fake_the_engines(&self, keys: Option<crate::protection::FakeKeys>) {
        *self.fake_keys.borrow_mut() = keys;
    }

    /// What a test says the engines hold, if it said.
    #[cfg(any(test, feature = "fake"))]
    pub fn faked_keys(&self) -> Option<crate::protection::FakeKeys> {
        self.fake_keys.borrow().clone()
    }

    /// Runs one call against the person's gpg and waits for it from the
    /// GTK loop. gpg puts a pinentry in front of them and waits as long as
    /// they take to type, so the call goes to a blocking thread rather
    /// than onto a runtime worker with the mail on it.
    pub async fn gpg<T, F>(&self, run: F) -> Result<T>
    where
        F: FnOnce(&Pgp) -> std::result::Result<T, PgpError> + Send + 'static,
        T: Send + 'static,
    {
        let pgp = self
            .pgp
            .clone()
            .ok_or_else(|| anyhow!(crate::pgp::explain(&PgpError::NoGpg)))?;
        self.call(async move {
            let answered = tokio::task::spawn_blocking(move || run(&pgp)).await?;
            // The engine's own words are for a log. Whatever reaches a
            // person from here, a toast or a line on the card, is theirs.
            answered.map_err(|err| anyhow!(crate::pgp::explain(&err)))
        })
        .await
    }

    /// When the keyring the engine for `opening` reads against last
    /// changed, which is how long a remembered answer holds.
    pub fn keyring_stamp(
        &self,
        opening: crate::protection::Engine,
    ) -> Option<std::time::SystemTime> {
        match opening {
            crate::protection::Engine::Pgp(_) => self.pgp.as_ref()?.keyring_stamp(),
            crate::protection::Engine::Smime(_) => self.smime.as_ref()?.keyring_stamp(),
        }
    }

    /// Whether this computer has a gpgsm to run. Without one the window
    /// offers nothing about S/MIME.
    pub fn has_gpgsm(&self) -> bool {
        #[cfg(any(test, feature = "fake"))]
        if let Some(fake) = self.fake_keys.borrow().as_ref() {
            return fake.smime.is_some();
        }
        self.smime.is_some()
    }

    /// Runs one call against the person's gpgsm, on a blocking thread for
    /// the reason [`Core::gpg`] gives.
    pub async fn gpgsm<T, F>(&self, run: F) -> Result<T>
    where
        F: FnOnce(&Smime) -> std::result::Result<T, SmimeError> + Send + 'static,
        T: Send + 'static,
    {
        let smime = self
            .smime
            .clone()
            .ok_or_else(|| anyhow!(crate::smime::explain(&SmimeError::NoGpgsm)))?;
        self.call(async move {
            let answered = tokio::task::spawn_blocking(move || run(&smime)).await?;
            answered.map_err(|err| anyhow!(crate::smime::explain(&err)))
        })
        .await
    }

    /// User operations, such as a send or an archive, that have not finished.
    pub fn busy(&self) -> bool {
        self.in_flight.load(Ordering::SeqCst) > 0
    }

    /// Runs a read query on the store's reader pool.
    pub async fn read<T, F>(&self, query: F) -> Result<T>
    where
        F: FnOnce(&rusqlite::Connection) -> mailrs_store::Result<T> + Send + 'static,
        T: Send + 'static,
    {
        let db = self.db.clone();
        self.call(async move { db.read(query).await }).await
    }

    /// Runs a change on the store's writer thread.
    pub async fn write<T, F>(&self, change: F) -> Result<T>
    where
        F: FnOnce(&rusqlite::Connection) -> mailrs_store::Result<T> + Send + 'static,
        T: Send + 'static,
    {
        let db = self.db.clone();
        self.call(async move { db.write(change).await }).await
    }

    /// Runs `future` on the tokio runtime without waiting.
    pub fn spawn<F>(&self, future: F)
    where
        F: Future<Output = ()> + Send + 'static,
    {
        self.runtime.spawn(erased(future));
    }

    pub fn account(&self, account_id: AccountId) -> Option<Arc<Sync>> {
        self.engine.account(account_id)
    }

    /// Whether the account's rules, or some of them, run on this
    /// computer.
    pub fn rules_here(&self, account_id: AccountId) -> bool {
        self.account(account_id)
            .and_then(|sync| sync.services().rules.as_ref().map(|r| r.runs_here()))
            .unwrap_or(false)
    }

    /// Runs the account's local rules over its new Inbox mail.
    pub async fn run_rules(&self, account_id: AccountId) -> Result<mailrs_sync::rules::Ran> {
        let rules = Arc::clone(&self.rules);
        self.call(async move { rules.run_due(account_id).await })
            .await
    }

    /// What `rules` would do to the mail stored in `place`. Writes nothing.
    pub async fn plan_rules(
        &self,
        account_id: AccountId,
        rules: Vec<mailrs_domain::Filter>,
        place: mailrs_domain::MailSet,
        progress: Arc<mailrs_sync::rules::run_now::Progress>,
    ) -> Result<mailrs_sync::rules::run_now::RunPlan> {
        let engine = Arc::clone(&self.rules);
        self.call(async move { engine.plan(account_id, &rules, &place, &progress).await })
            .await
    }

    /// Runs a plan `plan_rules` made, as undoable batches.
    pub async fn apply_rules(
        &self,
        plan: mailrs_sync::rules::run_now::RunPlan,
        progress: Arc<mailrs_sync::rules::run_now::Progress>,
    ) -> Result<mailrs_sync::rules::run_now::RunDone> {
        let engine = Arc::clone(&self.rules);
        self.call(
            async move { Ok::<_, std::convert::Infallible>(engine.apply(&plan, &progress).await) },
        )
        .await
    }

    /// Takes back the batches a run made, newest first.
    pub async fn undo_rules(
        &self,
        recorded: Vec<mailrs_sync::Recorded>,
    ) -> Result<mailrs_sync::rules::run_now::RunUndone> {
        let engine = Arc::clone(&self.rules);
        self.call(async move { Ok::<_, std::convert::Infallible>(engine.undo(&recorded).await) })
            .await
    }

    /// Sends rule changes that waited for a ManageSieve server.
    pub async fn send_rule_changes(&self, account_id: AccountId) -> Result<mailrs_sync::SentRules> {
        let settings = Arc::clone(&self.gmail_settings);
        self.call(async move { settings.send_rule_changes(account_id).await })
            .await
    }

    /// Mail actions and the undo stack behind them. See
    /// `mailrs_sync::MailActions`.
    pub fn actions(&self) -> Arc<Actions> {
        Arc::clone(&self.actions)
    }

    /// One page of a mailbox, the sidebar counts, and fresh rows for the
    /// threads a change event named. See `mailrs_sync::Mailboxes`.
    pub fn lists(&self) -> Arc<Lists> {
        Arc::clone(&self.lists)
    }

    /// Puts `event` on the engine's channel as sync would, for other
    /// crates' tests of what a window makes of it.
    #[cfg(feature = "fake")]
    pub fn tell_for_tests(&self, event: ChangeEvent) {
        let _ = self.events_tx.try_send(event);
    }

    /// The Gmail settings of every account: automatic replies, rules,
    /// blocked senders, and hidden addresses.
    pub fn gmail_settings(&self) -> Arc<GmailSettings> {
        Arc::clone(&self.gmail_settings)
    }

    /// The accounts' Google contacts: names, photos, and the rest.
    pub fn contacts(&self) -> Arc<Contacts> {
        Arc::clone(&self.contacts)
    }

    /// The invitations in mail: what one says, and the answer the user
    /// sends back.
    pub fn invitations(&self) -> Arc<Events> {
        Arc::clone(&self.invitations)
    }

    /// The account's calendars and the events on them, for what adds an
    /// event on the person's word, such as a calendar file.
    pub fn calendar(&self) -> Arc<mailrs_sync::Calendar<RunningEngine>> {
        Arc::clone(&self.calendar)
    }

    /// The messages waiting to go out: Send Later, and whatever could not
    /// be sent when it was written. See `mailrs_sync::Outbox`.
    pub fn outbox(&self) -> Arc<Waiting> {
        Arc::clone(&self.outbox)
    }

    /// The local copy of every account's calendars, kept fresh on a
    /// timer. See `mailrs_sync::calendar_copy::CalendarCopy`.
    pub fn calendar_copy(&self) -> Arc<CalendarCopy> {
        Arc::clone(&self.calendar_copy)
    }

    /// The modules the assistant's tools work through.
    pub fn modules(&self) -> Modules<RunningEngine> {
        Modules {
            mail: Arc::clone(&self.actions),
            lists: Arc::clone(&self.lists),
            gmail: Arc::clone(&self.gmail_settings),
            calendar: Arc::clone(&self.calendar),
            invitations: Arc::clone(&self.invitations),
            contacts: Arc::clone(&self.contacts),
            rules: Arc::clone(&self.rules),
            accounts: Arc::clone(&self.engine),
            db: self.db.clone(),
        }
    }

    /// Runs a mail action on the tokio runtime, on mail picked from
    /// `from`. See `MailActions::run_from`.
    pub async fn act(
        &self,
        targets: Vec<Target>,
        action: MailAction,
        history: History,
        from: MovedFrom,
    ) -> Outcome {
        let (actions, given) = (Arc::clone(&self.actions), targets.clone());
        let outcome = self
            .call(async move {
                let outcome = actions.run_from(&given, action, history, &from).await;
                Ok::<_, std::convert::Infallible>(outcome)
            })
            .await;
        outcome.unwrap_or_else(|err| Outcome {
            done: vec![],
            failed: targets
                .into_iter()
                .map(|target| Failure {
                    target,
                    error: err.to_string(),
                })
                .collect(),
            recorded: None,
        })
    }

    /// Marks every unread message in each account's inbox read, on its
    /// server as well as here. See `MailActions::read_inboxes`.
    pub async fn read_inboxes(&self, accounts: Vec<AccountId>) -> MarkedRead {
        let actions = Arc::clone(&self.actions);
        self.call(async move {
            Ok::<_, std::convert::Infallible>(
                actions.read_inboxes(&accounts, History::Record).await,
            )
        })
        .await
        .unwrap_or_else(|err| {
            tracing::warn!(error = %err, "marking the inboxes read stopped");
            MarkedRead::default()
        })
    }

    /// Marks every unread message in each `(account, folder)` read, on its
    /// server as well as here. See `MailActions::read_folders`.
    pub async fn read_folders(&self, folders: Vec<(AccountId, MailSet)>) -> MarkedRead {
        let actions = Arc::clone(&self.actions);
        self.call(async move {
            Ok::<_, std::convert::Infallible>(actions.read_folders(&folders, History::Record).await)
        })
        .await
        .unwrap_or_else(|err| {
            tracing::warn!(error = %err, "marking the folder read stopped");
            MarkedRead::default()
        })
    }

    /// Reverses the one action `recorded` names, wherever it sits on the
    /// undo stack. `None` when it is no longer there.
    pub async fn undo_this(&self, recorded: mailrs_sync::Recorded) -> Option<Undone> {
        let actions = Arc::clone(&self.actions);
        self.call(
            async move { Ok::<_, std::convert::Infallible>(actions.undo_this(recorded).await) },
        )
        .await
        .ok()
        .flatten()
    }

    /// Reverses the action on top of the undo stack, from the window or
    /// the assistant. `None` when the stack is empty.
    pub async fn undo(&self) -> Option<Undone> {
        let actions = Arc::clone(&self.actions);
        self.call(async move { Ok::<_, std::convert::Infallible>(actions.undo().await) })
            .await
            .ok()
            .flatten()
    }

    /// Keeps `pins` for `account_id`, so its connections accept those exact
    /// certificates now and after a restart.
    pub async fn keep_certificates(
        &self,
        account_id: AccountId,
        pins: Vec<mailrs_tls::Pin>,
    ) -> Result<()> {
        for pin in &pins {
            mailrs_tls::add_pin(pin.clone());
        }
        self.write(move |c| {
            for pin in pins {
                mailrs_store::certificates::save(
                    c,
                    account_id,
                    &mailrs_store::certificates::Saved {
                        host: pin.host,
                        port: pin.port,
                        sha256: mailrs_tls::to_hex(&pin.sha256),
                    },
                )?;
            }
            Ok(())
        })
        .await
    }

    /// The person accepted the certificate `account_id` waited on: keep it
    /// and connect again at once.
    pub async fn accept_certificate(
        &self,
        account_id: AccountId,
        issue: &mailrs_tls::CertIssue,
    ) -> Result<()> {
        self.keep_certificates(account_id, vec![issue.pin()])
            .await?;
        mailrs_sync::certificate::accepted(account_id, issue);
        self.poke(account_id);
        // The calendar's next read is due now, not in a minute or more.
        self.calendar_copy.permission_changed(account_id);
        // An account whose mail kept working changes no state, so the
        // windows hear here that the notice is over.
        if let Some(sync) = self.account(account_id) {
            self.call(async move { sync.restate().await }).await?;
        }
        Ok(())
    }

    pub fn poke(&self, account_id: AccountId) {
        if let Some(engine) = self.engine.current() {
            engine.poke(account_id);
        }
    }

    /// Checks every account now instead of at its next tick. The kept
    /// Gmail search goes too, since asking for new mail means the folder
    /// on screen should be listed again rather than answered from memory.
    pub fn poke_all(&self) {
        self.forget_remote();
        if let Some(engine) = self.engine.current() {
            engine.refresh_all();
        }
    }

    /// Drops every account's connections and checks now, after the
    /// computer woke or its network changed.
    pub fn reconnect_all(&self) {
        if let Some(engine) = self.engine.current() {
            engine.reconnect_all();
        }
    }

    /// Tells sync whether the computer has a network, so the accounts wait
    /// while it is gone and check for mail as soon as it returns. The
    /// demo's accounts read a sample mailbox and ignore the network, unless
    /// `MAILRS_DEMO_NETWORK` says to follow it.
    pub fn set_network(&self, available: bool) {
        if self.demo
            && demo_network_start(std::env::var("MAILRS_DEMO_NETWORK").ok().as_deref()).is_none()
        {
            return;
        }
        self.network.set(available);
        if let Some(engine) = self.engine.current() {
            engine.set_network(available);
        }
    }

    /// Whether the computer has a network, as `set_network` last said.
    /// Always true in the demo, which never talks to a real network.
    pub fn network(&self) -> bool {
        self.network.get()
    }

    /// Tells sync whether the main window is open, so an account looks at
    /// mailboxes other than its inbox less often while only the tray runs.
    pub fn set_window_open(&self, open: bool) {
        self.window_open.set(open);
        if let Some(engine) = self.engine.current() {
            engine.set_window_open(open);
        }
    }

    /// Whether the main window is open, as `set_window_open` last said.
    pub fn window_open(&self) -> bool {
        self.window_open.get()
    }

    /// Drops the Gmail search the last folder or search listing kept, so
    /// the next listing asks Gmail again.
    pub fn forget_remote(&self) {
        self.lists.forget_remote();
    }

    /// Runs `browser`'s sign-in, keeps the account and its refresh token,
    /// and starts syncing it. `urls` receives the page to open. Each
    /// sign-in asks for every permission Penguin Mail uses; the provider
    /// keeps what the account already granted, so signing in again asks
    /// nothing new. Answers the account and the name the provider knows
    /// the person by. Dropping the sender behind `cancel` stops the wait
    /// for the browser, as Cancel on the waiting page does.
    pub async fn sign_in_in_browser(
        &self,
        browser: Browser,
        urls: async_channel::Sender<String>,
        wanted: Wanted,
        cancel: async_channel::Receiver<()>,
        chosen: Option<OwnClient>,
    ) -> Result<(Account, Option<String>)> {
        if self.demo {
            bail!(gettext("Demo mode cannot add real accounts."));
        }
        let engine = self.running()?;
        let mut connector = self.connector();
        connector.clients = connector.clients.with_chosen(chosen);
        let setup = connector.clients.chosen_google.is_some();
        let calendar_copy = self.calendar_copy();
        let db = self.db.clone();
        let signed = self
            .call(async move {
                let run = in_browser(&connector, browser, wanted, move |url: &str| {
                    let _ = urls.try_send(url.to_string());
                });
                let waited = tokio::select! {
                    waited = tokio::time::timeout(BROWSER_WAIT, run) => waited,
                    _ = cancel.recv() => bail!(gettext("Canceled.")),
                };
                let signed = waited.map_err(|_| BrowserTimedOut)??;
                let signed_id = signed.account.id;
                match signed.services {
                    mailrs_sync::Connected::Ready(services) => {
                        engine.start_account(signed.account.id, services)
                    }
                    // A Gmail account whose mail route still lacks its secret
                    // waits for it, as at any start.
                    mailrs_sync::Connected::NeedsSignIn(_) => {
                        let id = signed.account.id;
                        db.write(move |c| accounts::set_state(c, id, AccountState::NeedsReauth))
                            .await?;
                    }
                }
                // The sign-in may have granted the calendar permission, so the
                // copy stops waiting out an earlier refusal.
                calendar_copy.permission_changed(signed.account.id);
                // Shared mailboxes keep sessions from before this consent.
                // Restart them with the owner's newly saved grant.
                let attached = db
                    .read(move |c| {
                        accounts::shared_microsoft_mailboxes(c, signed_id)?
                            .into_iter()
                            .map(|id| accounts::account(c, id))
                            .collect::<mailrs_store::Result<Vec<_>>>()
                    })
                    .await?;
                for account in attached.into_iter().flatten() {
                    if let mailrs_sync::Connected::Ready(services) =
                        connector.connect(&account).await?
                    {
                        start_shared_mailbox(&db, &engine, &account, signed_id, services).await?;
                    }
                }
                Ok::<_, anyhow::Error>((signed.account, signed.name))
            })
            .await?;
        if setup {
            self.finish_google_setup();
        }
        Ok(signed)
    }

    /// Signs in to a Gmail account with the app password `pasted` holds:
    /// Gmail's servers take the login first, then the account, its servers
    /// and its password are kept and the account starts. Nothing is kept
    /// when the login fails.
    pub async fn sign_in_with_app_password(
        &self,
        address: String,
        pasted: String,
    ) -> Result<Account> {
        if self.demo {
            bail!(gettext("Demo mode cannot add real accounts."));
        }
        let engine = self.running()?;
        let (db, secrets) = (self.db.clone(), self.secrets.clone());
        let reach = Reach {
            connector: self.connector(),
            demo: self.demo_mail.clone(),
        };
        let account = self
            .call(async move {
                let pasted = read_pasted(&pasted);
                let checked = check_gmail(&address, pasted.secret()).await?;
                let new = NewGmailImap {
                    address: address.trim().to_lowercase(),
                    servers: checked.servers,
                    password: pasted.secret().to_string(),
                };
                let account = gmail_imap_signed_in(&db, &secrets, new, now_millis()).await?;
                start_again(&reach, &engine, &db, &account, false).await?;
                Ok::<_, anyhow::Error>(account)
            })
            .await?;
        Ok(account)
    }

    /// The servers for `address`, found the way discovery goes: the
    /// provider table, then DNS, the domain's own files and a probe. The
    /// demo reads the table alone, so it sends nothing anywhere. Each
    /// question discovery sends out, and its answer, goes to `heard` for
    /// the lookup page.
    pub async fn discover(
        &self,
        address: String,
        heard: async_channel::Sender<Heard>,
    ) -> Result<(Found, Option<JmapFound>)> {
        let demo = self.demo;
        self.call(async move {
            // Both lookups share one watched network, so the lookup page
            // ticks off what either of them asks.
            let found = match demo {
                true => {
                    let net = Watched {
                        net: Offline,
                        heard,
                    };
                    tokio::join!(
                        mailrs_discover::find(&net, &address),
                        mailrs_discover::find_jmap(&net, &address)
                    )
                }
                false => {
                    let net = Watched {
                        net: RealNet::new()?,
                        heard,
                    };
                    tokio::join!(
                        mailrs_discover::find(&net, &address),
                        mailrs_discover::find_jmap(&net, &address)
                    )
                }
            };
            Ok::<_, anyhow::Error>(found)
        })
        .await
    }

    /// Signs in to an IMAP account: tries the login on both servers, then
    /// keeps the account, its servers and its password, and starts
    /// syncing it. Nothing is kept when the login fails. An account
    /// signing in again keeps its mail and starts over with the new
    /// password.
    pub async fn sign_in_imap(&self, attempt: Attempt) -> Result<Account> {
        if self.demo {
            bail!(gettext("Demo mode cannot add real accounts."));
        }
        let engine = self.running()?;
        let (db, passwords) = (self.db.clone(), Arc::clone(&self.secrets.passwords));
        let window_days = self.config.borrow().engine_config().window_days;
        self.call(async move {
            let Attempt {
                address,
                provider_name,
                incoming,
                smtp,
                incoming_login,
                smtp_login,
                password,
                smtp_password,
                ..
            } = attempt;
            // `check` reports which server refused, as a `CheckError` the
            // dialog reads back out of the `anyhow::Error`.
            let checked = mailrs_imap::check(
                &incoming,
                &smtp,
                &incoming_login,
                &smtp_login,
                &password,
                smtp_password.as_deref().unwrap_or(&password),
            )
            .await?;
            let new = NewImap {
                address,
                provider_name,
                servers: servers_for(&incoming, &checked.imap_user, &smtp, &checked.smtp_user),
                password,
                smtp_password,
            };
            let account = imap_signed_in(&db, Arc::clone(&passwords), new, now_millis()).await?;
            let services = connect_imap(&db, passwords, &account, window_days).await?;
            engine.start_account(account.id, services);
            Ok::<_, anyhow::Error>(account)
        })
        .await
    }

    /// Adds a calendar account: tries the login on the CalDAV server at
    /// `url`, then keeps the account, the server and the password, and
    /// starts it, so its calendars are read at the next tick. Nothing is
    /// kept when the login fails.
    pub async fn sign_in_calendar(
        &self,
        url: String,
        user_name: String,
        password: String,
    ) -> Result<Account> {
        let engine = self.calendar_engine()?;
        let (db, passwords, calendar_copy) = (
            self.db.clone(),
            Arc::clone(&self.secrets.passwords),
            self.calendar_copy(),
        );
        self.call(async move {
            let new = NewCalDav {
                url,
                user_name,
                password,
            };
            // A failure is a `CalDavSignInError`, which the dialog reads
            // back out of the `anyhow::Error` to word what went wrong.
            let account = caldav_signed_in(
                &finding::RealProbe,
                &db,
                Arc::clone(&passwords),
                new,
                now_millis(),
            )
            .await?;
            engine.start_account(account.id, connect_caldav(&db, passwords, &account).await?);
            // The same login added again signs its account in again, which
            // the copy reads at once rather than when it is next due.
            calendar_copy.permission_changed(account.id);
            Ok::<_, anyhow::Error>(account)
        })
        .await
    }

    /// The place imported mail goes to, made and started if this is the
    /// first import. Keep batches through `account(id)`, then have the
    /// window read the accounts again.
    pub async fn import_place(&self) -> Result<AccountId> {
        let engine = self.running()?;
        let db = self.db.clone();
        self.call(async move {
            let id = mailrs_sync::make_place(&db).await?;
            if engine.account(id).is_none() {
                engine.start_account(id, AccountServices::place(db, id));
            }
            Ok::<_, anyhow::Error>(id)
        })
        .await
    }

    /// Copies the mail of `job` into the place on this computer. The place
    /// is made or found once, so a batch that follows its removal fails
    /// rather than making it again.
    pub async fn run_import(&self, job: Arc<crate::import::job::Job>) {
        let place = std::cell::OnceCell::new();
        crate::import::job::run(job, |batch| {
            let place = &place;
            async move {
                let id = match place.get() {
                    Some(id) => *id,
                    None => *place.get_or_init({
                        let id = self.import_place().await?;
                        move || id
                    }),
                };
                self.keep_imported(id, batch).await
            }
        })
        .await;
    }

    /// Ends the import under way, after the batch being written, and forgets
    /// it.
    async fn stop_import(&self) {
        let Some(job) = self.importing.take() else {
            return;
        };
        job.stop();
        let ended = self
            .call(async move {
                while !job.is_over() {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
                Ok::<_, anyhow::Error>(())
            })
            .await;
        if let Err(err) = ended {
            tracing::warn!(%err, "could not wait for the import to stop");
        }
    }

    /// Keeps one batch of imported messages in the place `import_place`
    /// answered with. Keep a batch small: it is held in memory and written
    /// in one transaction.
    pub async fn keep_imported(
        &self,
        place: AccountId,
        batch: Vec<Imported>,
    ) -> Result<Vec<KeptImport>> {
        let sync = self
            .account(place)
            .ok_or_else(|| anyhow::anyhow!(gettext("The account is not connected yet.")))?;
        let engine = self.engine.current();
        self.call(async move {
            let kept = sync.keep_imported(batch).await?;
            // Its loop then looks for the files in what is new.
            if let Some(engine) = engine {
                engine.poke(place);
            }
            Ok::<_, anyhow::Error>(kept)
        })
        .await
    }

    /// Writes all imported mail under `folder`, one mbox file to a mailbox.
    pub async fn export_place(&self, account_id: AccountId, folder: PathBuf) -> Result<()> {
        let sync = self
            .account(account_id)
            .ok_or_else(|| anyhow::anyhow!(gettext("The account is not connected yet.")))?;
        self.call(async move { sync.export_folders(&folder).await })
            .await
    }

    /// Subscribes to the calendar published at `link`, with no sign-in,
    /// and starts reading it. `name` is empty to take the calendar's own.
    /// Answers the holder of subscriptions and the new calendar's id.
    pub async fn subscribe_to_link(
        &self,
        link: String,
        name: String,
    ) -> Result<(AccountId, String)> {
        if let Some(why) = crate::calendar::manage::not_a_feed(&link) {
            anyhow::bail!(why);
        }
        let engine = self.calendar_engine()?;
        let (db, copy) = (self.db.clone(), self.calendar_copy());
        self.call(async move {
            let (holder, id) = copy.subscribe_feed(&link, &name, now_millis()).await?;
            engine.start_account(holder.id, AccountServices::feeds(db, holder.id));
            // The first read fills the calendar; the person sees it fill.
            copy.refresh_feed(holder.id, &id).await?;
            Ok::<_, anyhow::Error>((holder.id, id))
        })
        .await
    }

    /// Reads the subscription `calendar` again now.
    pub async fn refresh_link(&self, account_id: AccountId, calendar: String) -> Result<()> {
        let copy = self.calendar_copy();
        self.call(async move {
            copy.refresh_feed(account_id, &calendar).await?;
            Ok::<_, anyhow::Error>(())
        })
        .await
    }

    /// Signs calendar account `account_id` in again, as its Sign In Again
    /// asks, and starts it over with the new password. It keeps its
    /// calendars; another server or user is refused.
    pub async fn sign_in_calendar_again(
        &self,
        account_id: AccountId,
        url: String,
        user_name: String,
        password: String,
    ) -> Result<Account> {
        let engine = self.calendar_engine()?;
        let (db, passwords, calendar_copy) = (
            self.db.clone(),
            Arc::clone(&self.secrets.passwords),
            self.calendar_copy(),
        );
        self.call(async move {
            let new = NewCalDav {
                url,
                user_name,
                password,
            };
            let account = caldav_signed_in_again(
                &finding::RealProbe,
                &db,
                Arc::clone(&passwords),
                account_id,
                new,
            )
            .await?;
            engine.start_account(account.id, connect_caldav(&db, passwords, &account).await?);
            // The copy stops waiting out the read the old password failed.
            calendar_copy.permission_changed(account.id);
            Ok::<_, anyhow::Error>(account)
        })
        .await
    }

    /// The engine a calendar sign-in starts its account in. The demo adds
    /// no real account.
    fn calendar_engine(&self) -> Result<Arc<RunningEngine>> {
        if self.demo {
            bail!(gettext("Demo mode cannot add real accounts."));
        }
        self.running()
    }

    /// The engine a sign-in starts its account in, once its wait is over.
    /// The sign-in holds this rather than the engine that runs now: a sync
    /// setting changed during the wait replaces the engine, and an account
    /// started in the one that was shut down has no loop.
    fn running(&self) -> Result<Arc<RunningEngine>> {
        match self.engine.current() {
            Some(_) => Ok(Arc::clone(&self.engine)),
            None => Err(anyhow!("sync is not running")),
        }
    }

    /// Signs in to a POP3 account: signs in to the POP3 server, which
    /// must answer UIDL, then to the SMTP server, then keeps the account,
    /// its servers, its removal setting and its password, and starts
    /// downloading. Nothing is kept when a sign-in fails; a failure comes
    /// back as a `CheckError` naming the server, as for IMAP.
    pub async fn sign_in_pop3(&self, attempt: Attempt) -> Result<Account> {
        if self.demo {
            bail!(gettext("Demo mode cannot add real accounts."));
        }
        let engine = self.running()?;
        let (db, passwords) = (self.db.clone(), Arc::clone(&self.secrets.passwords));
        self.call(async move {
            let Attempt {
                address,
                provider_name,
                incoming,
                smtp,
                incoming_login,
                smtp_login,
                password,
                smtp_password,
                pop3_remove,
                ..
            } = attempt;
            let pop3_user = check_pop3(&incoming, &incoming_login, &password).await?;
            let outgoing = smtp_password.as_deref().unwrap_or(&password);
            let smtp_user =
                mailrs_imap::check_smtp(&smtp, &pop3_user, &smtp_login, outgoing).await?;
            let new = NewPop3 {
                address,
                provider_name,
                servers: pop3_servers_for(&incoming, &pop3_user, &smtp, &smtp_user),
                remove: pop3_remove,
                password,
                smtp_password,
            };
            let account = pop3_signed_in(&db, Arc::clone(&passwords), new, now_millis()).await?;
            let services = connect_pop3(&db, passwords, &account).await?;
            engine.start_account(account.id, services);
            Ok::<_, anyhow::Error>(account)
        })
        .await
    }

    /// Signs in to an Exchange Server account: signs in to the server once,
    /// then keeps the account, its address, its user name and its password,
    /// and starts syncing it. An empty `user_name` means the address. Nothing
    /// is kept when the sign-in fails; the failure comes back as an
    /// `EwsError` the dialog reads.
    pub async fn sign_in_exchange(
        &self,
        address: String,
        url: String,
        user_name: String,
        password: String,
    ) -> Result<Account> {
        if self.demo {
            bail!(gettext("Demo mode cannot add real accounts."));
        }
        let engine = self.running()?;
        let (db, passwords) = (self.db.clone(), Arc::clone(&self.secrets.passwords));
        let window_days = self.config.borrow().engine_config().window_days;
        self.call(async move {
            let user_name = if user_name.is_empty() {
                address.clone()
            } else {
                user_name
            };
            let url = mailrs_sync::sign_in::check_ews(&url, &user_name, &password).await?;
            let new = mailrs_sync::sign_in::NewEws {
                address,
                saved: mailrs_store::ews::EwsSaved { url, user_name },
                password,
            };
            let account =
                mailrs_sync::sign_in::ews_signed_in(&db, Arc::clone(&passwords), new, now_millis())
                    .await?;
            let services = mailrs_sync::connect_ews(&db, passwords, &account, window_days).await?;
            engine.start_account(account.id, services);
            Ok::<_, anyhow::Error>(account)
        })
        .await
    }

    /// Where a JMAP well-known URL leads, followed without credentials,
    /// for a bare host typed in Server Settings. `None` when nothing
    /// answers in time; the demo asks nobody.
    pub async fn locate_jmap(&self, url: String) -> Option<String> {
        if self.demo {
            return None;
        }
        self.call(async move {
            let net = RealNet::new()?;
            let led = tokio::time::timeout(mailrs_discover::STEP_LIMIT, net.locate(&url)).await;
            Ok::<_, anyhow::Error>(led.ok().flatten())
        })
        .await
        .ok()
        .flatten()
    }

    /// Signs in to a JMAP account: checks the session with the password or
    /// the token, then keeps the account, its session row and its secret,
    /// and starts syncing it. Nothing is kept when the check fails; the
    /// failure comes back as a `JmapError` the dialog reads. The dialog
    /// has the person's yes for a session outside their domain before it
    /// calls this.
    pub async fn sign_in_jmap(&self, attempt: JmapAttempt) -> Result<Account> {
        if self.demo {
            bail!(gettext("Demo mode cannot add real accounts."));
        }
        let engine = self.running()?;
        let (db, secrets) = (self.db.clone(), self.secrets.clone());
        let window_days = self.config.borrow().engine_config().window_days;
        self.call(async move {
            let JmapAttempt {
                address,
                provider_name,
                session_url,
                token,
                user,
                secret,
                dav_password,
            } = attempt;
            let auth = match token {
                true => mailrs_jmap::Auth::Bearer(secret.clone()),
                false => mailrs_jmap::Auth::Basic {
                    user: user.clone(),
                    password: secret.clone(),
                },
            };
            let client = mailrs_jmap::JmapClient::new(&session_url, auth)?;
            // The account takes the address the person typed, whatever the
            // server names: Cyrus names none, and signing in again must
            // find the account it already is.
            let checked = mailrs_jmap::check(&client).await?;
            let session = &checked.session;
            let saved = mailrs_store::jmap::JmapSaved {
                session_url,
                auth: match token {
                    true => mailrs_store::jmap::JmapAuth::Bearer,
                    false => mailrs_store::jmap::JmapAuth::Basic,
                },
                user_name: (!token && !user.eq_ignore_ascii_case(&address)).then_some(user),
                labels: session.mailboxes_per_email().is_none_or(|most| most > 1),
                capabilities: session
                    .capabilities
                    .keys()
                    .filter(|c| session.offers(c))
                    .cloned()
                    .collect(),
                oauth: None,
                owner: None,
            };
            let new = NewJmap {
                address,
                provider_name,
                saved,
                secret,
                dav_password,
                signed_as: mailrs_sync::sign_in::SignedAs::of(&checked),
            };
            let (account, replaced) = jmap_signed_in(&db, &secrets, new, now_millis()).await?;
            if let Some(grant) = replaced {
                tokio::spawn(grant.revoke());
            }
            let services = connect_jmap(&db, &secrets, &account, window_days).await?;
            engine.start_account(account.id, services);
            Ok::<_, anyhow::Error>(account)
        })
        .await
    }

    /// Whether the JMAP server behind `offer` takes a sign-in in the
    /// browser: its OAuth metadata reads and offers registration. The demo
    /// asks nobody.
    pub async fn jmap_browser_ready(&self, offer: JmapBrowser) -> bool {
        if self.demo {
            return false;
        }
        self.call(async move {
            Ok::<_, anyhow::Error>(mailrs_sync::sign_in::browser_ready(&offer).await)
        })
        .await
        .is_ok_and(|ready| ready != BrowserReady::NotOffered)
    }

    /// Signs in to a JMAP server on its own page in the browser, keeps the
    /// account with its refresh token, and starts its services afresh, so
    /// nothing keeps the session of an earlier grant. `urls` receives each
    /// page to open: a second one comes when the server forgot the client
    /// it had for the account. Dropping the sender behind `cancel` ends
    /// the wait for the browser. Once the browser came back, the sign-in
    /// runs to its end however the dialog moves, so an account is never
    /// left half kept. `dav_password` is the app password the person gave
    /// for a calendar server that refused the browser sign-in.
    pub async fn sign_in_jmap_browser(
        &self,
        offer: JmapBrowser,
        address: String,
        dav_password: Option<String>,
        urls: async_channel::Sender<String>,
        cancel: async_channel::Receiver<()>,
    ) -> Result<Account> {
        if self.demo {
            bail!(gettext("Demo mode cannot add real accounts."));
        }
        let engine = self.running()?;
        let connector = self.connector();
        self.call(async move {
            let open = move |url: &str| {
                let _ = urls.try_send(url.to_string());
            };
            let canceled = async move {
                let _ = cancel.recv().await;
            };
            let signed =
                jmap_in_browser(&connector, offer, &address, dav_password, open, canceled).await?;
            if let mailrs_sync::Connected::Ready(services) = signed.services {
                engine.start_account(signed.account.id, services);
            }
            Ok::<_, anyhow::Error>(signed.account)
        })
        .await
    }

    /// Looks for the account's calendar, contacts and Sieve servers
    /// (calendar and contacts alone for a POP3 account) and keeps what it
    /// finds. A JMAP account keeps none for what its session gives. One
    /// signed in through the browser with no app password takes its
    /// provider's servers from the table instead of looking; any other
    /// that keeps no password such a server takes looks for nothing. A
    /// new confirmed server restarts the account's services, so the
    /// calendar and contacts show without a restart. The demo asks nobody.
    pub async fn find_services(&self, account: Account) -> Result<ServicesFound> {
        if self.demo {
            return Ok(ServicesFound::default());
        }
        let (db, secrets, engine) = (
            self.db.clone(),
            self.secrets.clone(),
            Arc::clone(&self.engine),
        );
        let connector = self.connector();
        let account_id = account.id;
        let found = self
            .call(async move {
                let session = match account.provider {
                    Provider::Jmap => {
                        db.read(move |c| mailrs_store::jmap::load(c, account_id))
                            .await?
                    }
                    _ => None,
                };
                let offers = |capability: &str| {
                    session
                        .as_ref()
                        .is_some_and(|saved| saved.offers(capability))
                };
                let offers_contacts = offers(mailrs_jmap::CONTACTS);
                let Some((host, user, password)) = dav_login(&db, &secrets, &account).await? else {
                    // An account signed in through the browser has no password
                    // to search with: it takes its provider's servers from the
                    // table, on the session's own site, and sends them its token.
                    let Some(saved) = session
                        .as_ref()
                        .filter(|saved| saved.auth == mailrs_store::jmap::JmapAuth::OAuth)
                    else {
                        return Ok(ServicesFound {
                            contacts: offers_contacts,
                            ..ServicesFound::default()
                        });
                    };
                    let (mut found, changed) =
                        finding::keep_oauth_table(&db, &account, &saved.session_url).await?;
                    if saved.offers(mailrs_jmap::CONTACTS) {
                        found.carddav = None;
                        found.carddav_missed = None;
                    }
                    if saved.offers(mailrs_jmap::CALENDARS) {
                        found.caldav = None;
                        found.caldav_missed = None;
                    }
                    if changed {
                        restart_services(&connector, engine, &account).await?;
                    }
                    return Ok(ServicesFound {
                        calendar: found.caldav.is_some(),
                        contacts: found.carddav.is_some() || offers_contacts,
                        rules_on_server: false,
                        calendar_missed: found.caldav_missed,
                        contacts_missed: found.carddav_missed,
                    });
                };
                let net = RealNet::new()?;
                let mut found = finding::find_services(
                    &net,
                    &finding::RealProbe,
                    &account.email,
                    account.provider_name(),
                    &host,
                    &user,
                    &password,
                )
                .await;
                // POP3 mail never reaches a server's rules, so a ManageSieve
                // host found beside a POP3 server is not kept.
                if account.provider == Provider::Pop3 {
                    found.sieve = None;
                }
                // Contacts and rules over JMAP win over a server found beside
                // it, so nothing comes twice.
                if offers_contacts {
                    found.carddav = None;
                    found.carddav_missed = None;
                }
                if offers(mailrs_jmap::SIEVE) {
                    found.sieve = None;
                }
                let changed = finding::keep_found(&db, account.id, &found).await?;
                if changed {
                    restart_services(&connector, engine, &account).await?;
                }
                Ok::<_, anyhow::Error>(ServicesFound {
                    calendar: found.caldav.is_some_and(|f| f.confirmed),
                    contacts: found.carddav.is_some_and(|f| f.confirmed) || offers_contacts,
                    rules_on_server: found.sieve.is_some(),
                    calendar_missed: found.caldav_missed,
                    contacts_missed: found.carddav_missed,
                })
            })
            .await?;
        let mut misses = self.misses.borrow_mut();
        for (kind, missed) in [
            (ServiceKind::CalDav, found.calendar_missed),
            (ServiceKind::CardDav, found.contacts_missed),
        ] {
            match missed {
                Some(miss) => misses.insert((account_id, kind), miss),
                None => misses.remove(&(account_id, kind)),
            };
        }
        Ok(found)
    }

    /// Why the last search found no server for `missing`, a calendar or
    /// contacts, on `account_id`.
    pub fn missed(&self, account_id: AccountId, missing: mailrs_sync::Missing) -> Option<Miss> {
        let kind = match missing {
            mailrs_sync::Missing::Calendar => ServiceKind::CalDav,
            mailrs_sync::Missing::Contacts => ServiceKind::CardDav,
            _ => return None,
        };
        self.misses.borrow().get(&(account_id, kind)).copied()
    }

    /// What was found for the account, for the Preferences rows.
    pub async fn services_found(&self, account_id: AccountId) -> Result<Vec<FoundService>> {
        let db = self.db.clone();
        self.call(async move {
            db.read(move |c| mailrs_store::services::load(c, account_id))
                .await
        })
        .await
    }

    /// Checks a CalDAV or CardDAV address the person typed and uses it,
    /// with the user name and password typed beside it, or the account's
    /// own login where both are empty.
    pub async fn use_typed_server(
        &self,
        account: Account,
        kind: ServiceKind,
        url: String,
        login: (String, String),
    ) -> Result<()> {
        let (db, secrets, engine) = (
            self.db.clone(),
            self.secrets.clone(),
            Arc::clone(&self.engine),
        );
        let connector = self.connector();
        let demo = self.demo;
        self.call(async move {
            // The demo's accounts keep no password a server could take, and
            // its typed servers answer from a stand-in, never the network.
            let own = match demo {
                true => dav_login(&db, &secrets, &account).await.ok().flatten(),
                false => dav_login(&db, &secrets, &account).await?,
            };
            if demo {
                let (user, password) = own
                    .map(|(_, user, password)| (user, password))
                    .unwrap_or_else(|| ("demo".into(), "demo".into()));
                finding::use_typed_login(
                    &mailrs_sync::fake::probe::DemoProbe,
                    &db,
                    Arc::clone(&secrets.passwords),
                    account.id,
                    kind,
                    &url,
                    (user.as_str(), password.as_str()),
                    (login.0.as_str(), login.1.as_str()),
                )
                .await?;
                // The demo's sync runs on fakes that no typed address
                // changes, so there is nothing to start again.
                return Ok(());
            }
            let Some((_, user, password)) = own else {
                bail!(gettext(
                    "This account keeps no password a calendar or contacts server takes."
                ));
            };
            finding::use_typed_login(
                &finding::RealProbe,
                &db,
                Arc::clone(&secrets.passwords),
                account.id,
                kind,
                &url,
                (user.as_str(), password.as_str()),
                (login.0.as_str(), login.1.as_str()),
            )
            .await?;
            settle_certificate(account.id, kind);
            restart_services(&connector, engine, &account).await
        })
        .await
    }

    /// Stops using the CalDAV or CardDAV server an account holds, for a
    /// person who emptied its address.
    pub async fn drop_server(&self, account: Account, kind: ServiceKind) -> Result<()> {
        let (db, engine) = (self.db.clone(), Arc::clone(&self.engine));
        let connector = self.connector();
        let demo = self.demo;
        self.call(async move {
            db.write(move |c| mailrs_store::services::remove(c, account.id, kind))
                .await?;
            settle_certificate(account.id, kind);
            // The demo's sync runs on fakes, so there is nothing to start
            // again, and its accounts keep no password to start with.
            if demo {
                return Ok(());
            }
            restart_services(&connector, engine, &account).await
        })
        .await
    }

    /// The person said yes to a server found outside their domain.
    pub async fn confirm_server(&self, account: Account, kind: ServiceKind) -> Result<()> {
        let (db, secrets, engine) = (
            self.db.clone(),
            self.secrets.clone(),
            Arc::clone(&self.engine),
        );
        let connector = self.connector();
        self.call(async move {
            let Some((_, _, password)) = dav_login(&db, &secrets, &account).await? else {
                bail!(gettext(
                    "This account keeps no password a calendar or contacts server takes."
                ));
            };
            finding::confirm_found(&finding::RealProbe, &db, account.id, kind, &password).await?;
            restart_services(&connector, engine, &account).await
        })
        .await
    }

    /// Whether the IMAP account lists every folder on the server, as last
    /// saved; the subscribed ones alone by default.
    pub async fn all_folders(&self, account_id: AccountId) -> bool {
        self.read(move |c| mailrs_store::accounts::all_folders(c, account_id))
            .await
            .unwrap_or(false)
    }

    /// Saves whether the IMAP account lists every folder, then starts the
    /// account again: the adapter reads the setting when it connects, and
    /// lists its folders afresh as it starts. When the account cannot
    /// start again, the old setting goes back too, so the switch, the
    /// store and the running account agree.
    pub async fn set_all_folders(&self, account: Account, all: bool) -> Result<()> {
        let (db, engine) = (self.db.clone(), Arc::clone(&self.engine));
        let connector = self.connector();
        let id = account.id;
        self.call(async move {
            db.write(move |c| mailrs_store::accounts::set_all_folders(c, id, all))
                .await?;
            if let Err(err) = restart_services(&connector, engine, &account).await {
                db.write(move |c| mailrs_store::accounts::set_all_folders(c, id, !all))
                    .await?;
                return Err(err);
            }
            Ok(())
        })
        .await
    }

    /// Why the account's calendar and contacts servers last refused the
    /// login, for the Preferences rows.
    pub fn login_refusals(&self, account_id: AccountId) -> (Option<String>, Option<String>) {
        let Some(sync) = self.account(account_id) else {
            return (None, None);
        };
        let services = sync.services();
        (
            services.calendar.as_ref().and_then(|c| c.login_refused()),
            services.contacts.as_ref().and_then(|c| c.login_refused()),
        )
    }

    /// Checks access and starts a shared mailbox without keeping another token.
    pub async fn add_shared_mailbox(&self, owner: AccountId, address: String) -> Result<Account> {
        if self.demo {
            bail!(gettext("Demo mode cannot add real accounts."));
        }
        let engine = self.running()?;
        let connector = self.connector();
        let events = self.events_tx.clone();
        self.call(async move {
            let client = connector
                .microsoft_client(owner)
                .await?
                .ok_or(BrowserSignInError::NoClient(Browser::Microsoft))?;
            let (account, services) = mailrs_sync::shared_mailbox::add(
                &connector.db,
                connector.secrets.microsoft,
                client,
                owner,
                address,
                now_millis(),
                connector.config.engine_config().window_days,
            )
            .await?;
            if !start_shared_mailbox(&connector.db, &engine, &account, owner, services).await? {
                bail!(gettext("Canceled."));
            }
            let _ = events
                .send(ChangeEvent::LabelsChanged {
                    account_id: account.id,
                })
                .await;
            Ok::<_, anyhow::Error>(account)
        })
        .await
    }

    /// Stops syncing an account and deletes its local mail and what signs
    /// it in: a Google or Microsoft account's refresh token, an IMAP account's
    /// password. An error means the account is still there.
    pub async fn remove_account(&self, account: Account) -> Result<Removed> {
        // A batch written after the removal would bring the place back.
        if account.provider == Provider::Local {
            self.stop_import().await;
        }
        let (db, secrets, demo) = (self.db.clone(), self.secrets.clone(), self.demo);
        let (engine, actions, calendar_copy) = (
            Arc::clone(&self.engine),
            Arc::clone(&self.actions),
            Arc::clone(&self.calendar_copy),
        );
        self.call(async move {
            // Attachment and secret writes take the same turn as removal.
            // Keep it in this task if the window stops awaiting its answer.
            let _turn = mailrs_sync::sign_in::secrets_turn().await;
            let id = account.id;
            let expected = account.clone();
            let (current, attached) = db
                .read(move |c| {
                    let current = accounts::account(c, id)?.is_some_and(|a| {
                        a.email.eq_ignore_ascii_case(&expected.email)
                            && a.provider == expected.provider
                    });
                    Ok((
                        current,
                        !accounts::shared_microsoft_mailboxes(c, id)?.is_empty(),
                    ))
                })
                .await?;
            if !current {
                bail!(gettext("Canceled."));
            }
            if attached {
                bail!(gettext(
                    "Remove this account's shared mailboxes before removing its sign-in account."
                ));
            }
            if let Some(engine) = engine.current() {
                engine.stop_account(id);
            }
            // Nothing is left to reverse the account's actions through, and
            // its mail goes with it.
            actions.forget_account(id);
            calendar_copy.forget(id);
            let grant = match demo {
                true => None,
                false => mailrs_sync::jmap_grant(&db, &account).await,
            };
            db.write(move |c| accounts::delete_account(c, id)).await?;
            // The account's accepted certificates went with its row.
            mailrs_sync::certificate::clear(id);
            if let Ok(rows) = db.read(mailrs_store::certificates::all).await {
                mailrs_tls::set_pins(pins_of(rows));
            }
            // Only now that the row is gone: retiring the session stops it
            // saving, and the token it answers is the one to revoke.
            let grant = match grant {
                Some(row) => row.retire(&secrets).await,
                None => None,
            };
            // The demo's secrets live in memory, so this never reaches the
            // person's keyring.
            let forgotten = secrets.forget(&account).await;
            // On its own task: the removal never waits on the server. A
            // token the keyring would not delete is worth nothing after it.
            if let Some(grant) = grant {
                tokio::spawn(grant.revoke());
            }
            Ok::<_, anyhow::Error>(match forgotten {
                Ok(()) => Removed::Whole,
                Err(err) => {
                    tracing::warn!(error = %err, "the keyring kept a removed account's sign-in");
                    Removed::SignInKept(err.to_string())
                }
            })
        })
        .await
    }
}

/// How far [`Core::remove_account`] got once the account was gone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Removed {
    Whole,
    /// The keyring would not delete what signs the account in, and why.
    SignInKept(String),
}

impl Removed {
    /// What is said once `account` is gone.
    pub fn line(&self, account: &str) -> String {
        match self {
            Removed::Whole => fill(&gettext("Removed {account}"), &[("account", account)]),
            Removed::SignInKept(reason) => with_reason(
                &gettext("Removed {account}, but could not delete its saved sign-in: {reason}"),
                reason,
                &[("account", account)],
            ),
        }
    }
}

/// The stored certificates as pins; a row that is not 64 hex digits is
/// dropped, so it can never pass a connection.
fn pins_of(rows: Vec<(AccountId, mailrs_store::certificates::Saved)>) -> Vec<mailrs_tls::Pin> {
    rows.into_iter()
        .filter_map(|(_, saved)| {
            Some(mailrs_tls::Pin {
                sha256: mailrs_tls::from_hex(&saved.sha256)?,
                host: saved.host,
                port: saved.port,
            })
        })
        .collect()
}

/// Starts services prepared for an attached mailbox after a network wait.
async fn start_shared_mailbox(
    db: &Db,
    engine: &RunningEngine,
    account: &Account,
    owner: AccountId,
    services: AccountServices,
) -> Result<bool> {
    let _turn = mailrs_sync::sign_in::secrets_turn().await;
    let expected = account.clone();
    let id = account.id;
    let current = db
        .write(move |c| {
            let current = accounts::account(c, id)?.is_some_and(|a| {
                a.email.eq_ignore_ascii_case(&expected.email) && a.provider == Provider::Microsoft
            }) && accounts::microsoft_owner(c, id)? == Some(owner);
            if current {
                accounts::set_state(c, id, AccountState::Ok)?;
            }
            Ok(current)
        })
        .await?;
    if current {
        engine.start_account(id, services);
    }
    Ok(current)
}

/// The IMAP accounts in `accounts` not looked at yet this run, each noted
/// in `looked`. Offline, only those the table answers for: discovery would
/// find nothing, and the account would never be looked at again.
fn to_look(accounts: Vec<Account>, looked: &mut HashSet<AccountId>, online: bool) -> Vec<Account> {
    accounts
        .into_iter()
        .filter(|a| a.provider == Provider::Imap && (online || table_offer(a).is_some()))
        .filter(|a| looked.insert(a.id))
        .collect()
}

/// The table's JMAP session for an IMAP account whose provider it names,
/// with no network at all.
fn table_offer(account: &Account) -> Option<JmapFound> {
    if account.provider != Provider::Imap {
        return None;
    }
    let name = mailrs_discover::resolved_provider_name(account.provider_name());
    let provider = mailrs_discover::jmap_named(&name)?;
    let session_url = mailrs_discover::jmap_session_named(&name)?;
    Some(JmapFound {
        session_url,
        source: mailrs_discover::Source::Table,
        confirm: false,
        provider: Some(provider),
    })
}

impl Core {
    /// The IMAP accounts whose server also speaks JMAP, as far as the
    /// looks so far found.
    pub fn switchable(&self) -> HashSet<AccountId> {
        self.switch_offers.borrow().keys().copied().collect()
    }

    /// The JMAP session `account` can switch to: the one a look found, or
    /// the table's before the look has run.
    pub fn offer_of(&self, account: &Account) -> Option<JmapFound> {
        self.switch_offers
            .borrow()
            .get(&account.id)
            .cloned()
            .or_else(|| table_offer(account))
    }

    /// Looks once a run for a JMAP session for each IMAP account: the
    /// table first, then discovery on the address's domain. Answers
    /// whether it found a new one. The demo asks nobody. A session outside
    /// the address's domain that the table does not name is no offer: the
    /// switch dialog has no place to ask whether the person trusts it.
    pub async fn look_for_jmap(&self, accounts: Vec<Account>) -> bool {
        let online = self.demo || self.network.get();
        let fresh = to_look(accounts, &mut self.switch_looked.borrow_mut(), online);
        let mut found_any = false;
        for account in fresh {
            let found = match table_offer(&account) {
                Some(found) => Some(found),
                None if self.demo => None,
                None => {
                    let email = account.email.clone();
                    let looked = self
                        .call(async move {
                            let net = RealNet::new()?;
                            Ok::<_, anyhow::Error>(mailrs_discover::find_jmap(&net, &email).await)
                        })
                        .await;
                    // A look that could not start says nothing about the
                    // server, so the account is looked at again later.
                    if looked.is_err() {
                        self.switch_looked.borrow_mut().remove(&account.id);
                    }
                    looked.ok().flatten().filter(|found| !found.confirm)
                }
            };
            if let Some(found) = found {
                self.switch_offers.borrow_mut().insert(account.id, found);
                found_any = true;
            }
        }
        found_any
    }

    /// Switches `account` to JMAP. Its outgoing mail waits and its loop
    /// stops while the switch runs; afterwards the account starts again on
    /// whatever the store names, JMAP or still IMAP, whether or not the
    /// switch went through.
    pub async fn switch_to_jmap(
        &self,
        account: Account,
        how: mailrs_sync::switch::SwitchSignIn,
    ) -> Result<mailrs_sync::switch::Switched> {
        let engine = self.running()?;
        let (db, secrets, outbox, demo) = (
            self.db.clone(),
            self.secrets.clone(),
            Arc::clone(&self.outbox),
            self.demo,
        );
        let reach = Reach {
            connector: self.connector(),
            demo: self.demo_mail.clone(),
        };
        let switched = self
            .call(async move {
                let id = account.id;
                // A send already under way finishes first; anything due
                // later waits for the account the switch leaves.
                let _held = outbox.hold(id).await;
                // Kept past the stop: it reads from the IMAP server the
                // drafts Send Later messages name.
                let imap = engine.account(id);
                engine.stop_account(id);
                let switched = match demo {
                    true => Err(anyhow!(gettext("The demo cannot switch accounts."))),
                    false => mailrs_sync::switch::to_jmap(&db, &secrets, &account, imap.as_deref(), how)
                        .await
                        .map_err(anyhow::Error::from),
                };
                drop(imap);
                let now = match &switched {
                    Ok(switched) => Some(switched.account.clone()),
                    Err(_) => db.read(move |c| accounts::account(c, id)).await.ok().flatten(),
                };
                let moved = switched.is_ok();
                if let Err(err) = start_again(&reach, &engine, &db, &now.unwrap_or(account), moved).await {
                    tracing::warn!(account = id, error = %err, "could not start the account again after the switch");
                }
                switched
            })
            .await?;
        let id = switched.account.id;
        self.switch_offers.borrow_mut().remove(&id);
        // Undo would reverse an action through the IMAP ids the switch
        // replaced.
        self.actions.forget_account(id);
        Ok(switched)
    }
}

impl Core {
    /// The client the calendar of `account` already goes through, for the
    /// page that offers it. New in the demo and when nothing can say.
    pub async fn calendar_client(&self, account: Account) -> CalendarClient {
        if self.demo {
            return CalendarClient::New;
        }
        let connector = self.connector();
        self.call(async move { mailrs_sync::sign_in::calendar_client(&connector, &account).await })
            .await
            .unwrap_or_else(|err| {
                tracing::warn!(%err, "could not tell what the calendar signed in through");
                CalendarClient::New
            })
    }

    /// Asks Google for the calendar, contacts and Drive access of
    /// `account`, a Gmail account whose mail comes over IMAP, and starts
    /// the account again with them. It goes through `chosen`, the project
    /// the person set up for it, else as
    /// [`mailrs_sync::sign_in::calendar_consent`] says. Its mail
    /// route stays as it was. `urls` gets Google's page, and closing the
    /// channel behind `cancel` ends the wait and leaves the account as it
    /// was.
    pub async fn connect_calendar(
        &self,
        account: Account,
        chosen: Option<OwnClient>,
        urls: async_channel::Sender<String>,
        cancel: async_channel::Receiver<()>,
    ) -> Result<Account> {
        if self.demo {
            bail!(gettext("The demo cannot connect a calendar."));
        }
        let engine = self.running()?;
        let db = self.db.clone();
        let connector = self.connector();
        let reach = Reach {
            connector: self.connector(),
            demo: self.demo_mail.clone(),
        };
        self.call(async move {
            let open = move |url: &str| {
                let _ = urls.try_send(url.to_string());
            };
            let consent = calendar_consent(&connector, &account, chosen, open);
            let signed = tokio::select! {
                waited = tokio::time::timeout(BROWSER_WAIT, consent) => waited
                    .map_err(|_| BrowserTimedOut)??,
                _ = cancel.recv() => bail!(gettext("Canceled.")),
            };
            // The account's services read the new token once its loop starts again.
            engine.stop_account(signed.id);
            if let Err(err) = start_again(&reach, &engine, &db, &signed, false).await {
                tracing::warn!(account = signed.id, error = %err, "could not start the account again after its calendar consent");
            }
            Ok::<_, anyhow::Error>(signed)
        })
        .await
    }
}

impl Core {
    /// Signs in on the JMAP server's own page in the browser for Switch to
    /// JMAP, and hands back the grant; nothing is kept until the switch
    /// runs. The account goes on syncing over IMAP while the browser is
    /// open. `urls` and `cancel` work as for [`Core::sign_in_jmap_browser`].
    pub async fn switch_grant(
        &self,
        offer: JmapBrowser,
        address: String,
        urls: async_channel::Sender<String>,
        cancel: async_channel::Receiver<()>,
    ) -> Result<mailrs_sync::sign_in::BrowserGrant> {
        if self.demo {
            bail!(gettext("The demo cannot switch accounts."));
        }
        self.call(async move {
            let open = move |url: &str| {
                let _ = urls.try_send(url.to_string());
            };
            let canceled = async move {
                let _ = cancel.recv().await;
            };
            Ok::<_, anyhow::Error>(
                mailrs_sync::sign_in::browser_grant(offer, &address, open, canceled).await?,
            )
        })
        .await
    }
}

/// Nobody came back from the browser within [`BROWSER_WAIT`]. Its own type
/// lets the own-project setup tell a wait that ran out from other errors.
#[derive(Debug, thiserror::Error)]
#[error("{}", gettext("Gave up waiting for the browser after five minutes."))]
pub struct BrowserTimedOut;

/// Starts `account`'s loop on the services the store names for it now,
/// or marks it as needing a sign-in when nothing signs it in. Once a
/// switch went through, its local rules move into the server's Sieve
/// script first, where the server runs one and takes them.
async fn start_again(
    reach: &Reach,
    engine: &RunningEngine,
    db: &Db,
    account: &Account,
    switched: bool,
) -> Result<()> {
    match reach.connect(account).await? {
        Connected::Ready(mut services) => {
            if switched {
                mailrs_sync::switch::move_rules(&mut services).await;
            }
            engine.start_account(account.id, services);
        }
        Connected::NeedsSignIn => {
            let id = account.id;
            db.write(move |c| accounts::set_state(c, id, AccountState::NeedsReauth))
                .await?;
        }
    }
    Ok(())
}

/// What a search for an IMAP or POP3 account's other servers found in use.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ServicesFound {
    pub calendar: bool,
    pub contacts: bool,
    pub rules_on_server: bool,
    /// Why no calendar server was found, when none was.
    pub calendar_missed: Option<Miss>,
    /// Why no contacts server was found, when none was.
    pub contacts_missed: Option<Miss>,
}

impl Core {
    /// The outgoing password `account_id` keeps apart from its incoming
    /// one, for Server Settings to hold when the account signs in again,
    /// so signing in leaves it in place. `None` when it has none or the
    /// keyring would not say.
    pub async fn outgoing_password(&self, account_id: AccountId) -> Option<String> {
        let passwords = Arc::clone(&self.secrets.passwords);
        let read = self
            .call(async move {
                tokio::task::spawn_blocking(move || passwords.load_outgoing(account_id))
                    .await
                    .map_err(anyhow::Error::from)?
                    .map_err(anyhow::Error::from)
            })
            .await;
        read.unwrap_or_else(|err| {
            tracing::warn!(account = account_id, error = %err, "could not read the outgoing password");
            None
        })
    }
}

/// What a DAV or ManageSieve server takes for `account`: the host to look
/// beside, the user name and the password. An IMAP or POP3 account gives
/// its incoming server's host, the user name it took and its password. A
/// JMAP account looks beside its provider's IMAP host, or its session's,
/// and signs in with the app password kept for DAV, or its own password
/// over Basic. `None` when a JMAP account keeps no password such a server
/// would take.
pub async fn dav_login(
    db: &Db,
    secrets: &Secrets,
    account: &Account,
) -> anyhow::Result<Option<(String, String, String)>> {
    let id = account.id;
    if account.provider == Provider::CalDav {
        // A calendar account has no mail server: its login is the one its
        // calendar server took, and its password is the only one kept.
        let row = db
            .read(move |c| mailrs_store::services::load(c, id))
            .await?
            .into_iter()
            .find(|f| f.kind == ServiceKind::CalDav)
            .ok_or_else(|| anyhow!("no calendar server kept"))?;
        let passwords = Arc::clone(&secrets.passwords);
        let password = tokio::task::spawn_blocking(move || passwords.load(id))
            .await??
            .ok_or_else(|| anyhow!("no password kept"))?;
        let host = url::Url::parse(&row.url)
            .ok()
            .and_then(|u| u.host_str().map(str::to_string))
            .unwrap_or_default();
        return Ok(Some((host, row.user_name, password)));
    }
    if account.provider != Provider::Jmap {
        let saved = db
            .read(move |c| {
                Ok(match mailrs_store::servers::load(c, id)? {
                    Some(servers) => Some(servers.imap),
                    None => mailrs_store::servers::load_pop3(c, id)?.map(|servers| servers.pop3),
                })
            })
            .await?
            .ok_or_else(|| anyhow!("no servers kept"))?;
        let passwords = Arc::clone(&secrets.passwords);
        let password = tokio::task::spawn_blocking(move || passwords.load(id))
            .await??
            .ok_or_else(|| anyhow!("no password kept"))?;
        return Ok(Some((saved.host, saved.user_name, password)));
    }
    let saved = db
        .read(move |c| mailrs_store::jmap::load(c, id))
        .await?
        .ok_or_else(|| anyhow!("no session kept"))?;
    let host = mailrs_discover::jmap_named(account.provider_name())
        .and_then(|p| p.imap_host)
        .or_else(|| {
            url::Url::parse(&saved.session_url)
                .ok()
                .and_then(|u| u.host_str().map(str::to_string))
        })
        .unwrap_or_default();
    let user = saved
        .user_name
        .clone()
        .unwrap_or_else(|| account.email.clone());
    let (dav, jmap) = (Arc::clone(&secrets.passwords), Arc::clone(&secrets.jmap));
    let password = match tokio::task::spawn_blocking(move || dav.load(id)).await?? {
        Some(password) => Some(password),
        None if saved.auth == mailrs_store::jmap::JmapAuth::Basic => {
            tokio::task::spawn_blocking(move || jmap.load(id)).await??
        }
        None => None,
    };
    Ok(password.map(|password| (host, user, password)))
}

/// The account's `kind` server was replaced or dropped, so no notice
/// asks about the old one's certificate. The restart that follows tells
/// the windows.
fn settle_certificate(account_id: AccountId, kind: ServiceKind) {
    use mailrs_sync::certificate::{Part, settle};
    let part = match kind {
        ServiceKind::CardDav => Part::Contacts,
        _ => Part::Calendar,
    };
    settle(account_id, part);
}

/// Builds the account's services again from the store and restarts its
/// loop on them, so a server found or typed serves at once.
async fn restart_services(
    connector: &Connector,
    engine: Arc<RunningEngine>,
    account: &Account,
) -> anyhow::Result<()> {
    match connector.connect(account).await? {
        mailrs_sync::Connected::Ready(services) => engine.start_account(account.id, services),
        mailrs_sync::Connected::NeedsSignIn(_) => {
            // The account's own sign-in is missing. Not a `SyncError`, which
            // `typed_servers::problem` reads as the found server's refusal.
            return Err(BackendError::NeedsReauth.into());
        }
    }
    Ok(())
}

/// `future` as the one task type the app spawns. tokio builds its task
/// code (polling, waking, catching a panic, dropping) for each future type
/// it is given, and the app spawns from several hundred call sites, each
/// an `async` block of its own type. Boxed, each site costs one
/// allocation and the task code exists once: with `Db::read` boxed the
/// same way, the app crate's LLVM IR went from 6.09 to 5.01 million lines.
/// A caller's future for `Core::call`, boxed and with its error turned
/// into an `anyhow::Error`, so the code that runs it is built once per
/// answer type rather than once per caller.
type BoxedCall<T> = std::pin::Pin<Box<dyn Future<Output = Result<T>> + Send>>;

fn boxed<T, E, F>(future: F) -> BoxedCall<T>
where
    F: Future<Output = std::result::Result<T, E>> + Send + 'static,
    E: Into<anyhow::Error>,
{
    Box::pin(async move { future.await.map_err(Into::into) })
}

fn erased(
    future: impl Future<Output = ()> + Send + 'static,
) -> std::pin::Pin<Box<dyn Future<Output = ()> + Send>> {
    Box::pin(future)
}

/// The assistant's tools run on the GTK thread and hand their store and
/// Gmail calls here, so they reach the same runtime and the same busy count
/// as the window's own calls.
impl Background for Core {
    fn start(&self, task: std::pin::Pin<Box<dyn Future<Output = ()> + Send>>) {
        let guard = InFlight::new(&self.in_flight);
        self.runtime.spawn(async move {
            let _guard = guard;
            task.await;
        });
    }
}

/// The desktop's Online Accounts. The demo holds one Google account of its
/// own, so the pages that use it can be seen without touching the person's.
fn online_accounts(demo: bool) -> Arc<dyn mailrs_sync::goa::OnlineAccounts> {
    if !demo {
        return mailrs_sync::goa::session();
    }
    let fake = mailrs_sync::goa::fake::FakeAccounts::new();
    fake.add(mailrs_sync::goa::GoaAccount {
        id: "account_1_0".into(),
        identity: "dana@example.com".into(),
        presentation: "dana@example.com".into(),
        mail_disabled: false,
        calendar_disabled: false,
        contacts_disabled: false,
        attention_needed: false,
    });
    fake
}

/// Where contact photos are kept: the cache directory, since Google
/// serves them again whenever they are wanted. Demo photos sit beside the
/// demo's throwaway store.
fn contact_photo_dir(demo: bool, data_dir: &std::path::Path) -> PathBuf {
    if demo {
        return data_dir.join("contact-photos");
    }
    crate::folders::cache()
        .join(mailrs_sync::config::DIR_NAME)
        .join("contact-photos")
}

/// Where sender logos are kept: the cache directory, since a lookup finds
/// them again. The demo's sit in its own folder.
pub fn logo_dir(demo_folder: Option<&std::path::Path>) -> PathBuf {
    match demo_folder {
        Some(folder) => folder.join("sender-logos"),
        None => crate::folders::cache()
            .join(mailrs_sync::config::DIR_NAME)
            .join("sender-logos"),
    }
}

/// Whether a demo follows the network, and whether it starts with one.
/// `MAILRS_DEMO_NETWORK=off` starts the demo offline, `on` online, and
/// either makes it follow `Core::set_network` as a real core does, to see
/// an offline start. Without it the demo ignores the network.
fn demo_network_start(variable: Option<&str>) -> Option<bool> {
    variable.map(|value| value != "off")
}

/// What connecting an account at startup needs: the store, the settings,
/// the build's clients and the secrets, or the demo's sample servers.
struct Reach {
    connector: Connector,
    demo: Option<Arc<DemoMail>>,
}

impl Reach {
    /// The account's services, or that it needs to sign in again. A
    /// missing token or password is recorded in the store by the connect
    /// that finds it.
    async fn connect(&self, account: &Account) -> Result<Connected<AccountServices>> {
        if let Some(demo) = self.demo.as_deref() {
            // `MAILRS_DEMO_STUCK_KEYRING` names an account whose start
            // waits on a keyring that never answers, to see what the
            // sidebar says then.
            if std::env::var("MAILRS_DEMO_STUCK_KEYRING")
                .is_ok_and(|id| id == account.id.to_string())
            {
                return Err(SyncError::NoAnswer(mailrs_sync::KEYRING).into());
            }
            // `MAILRS_DEMO_REFUSED_KEYRING` names an account whose keychain
            // item was refused, as a Deny click does, to see how the app
            // asks to sign in again.
            if std::env::var("MAILRS_DEMO_REFUSED_KEYRING")
                .is_ok_and(|id| id == account.id.to_string())
            {
                return Ok(Connected::NeedsSignIn);
            }
            // The demo's accounts talk to their sample servers and need no
            // client and no secret.
            return demo
                .services(account.id)
                .map(Connected::Ready)
                .ok_or_else(|| anyhow!("the demo has no mailbox for {}", account.email));
        }
        Ok(match self.connector.connect(account).await? {
            mailrs_sync::Connected::Ready(services) => Connected::Ready(services),
            mailrs_sync::Connected::NeedsSignIn(_) => Connected::NeedsSignIn,
        })
    }
}

/// Where starting an account lands in the app: the engine it was meant
/// for, the store, and the window through the change events.
struct EnginePort {
    engine: Arc<SyncEngine>,
    running: Arc<RunningEngine>,
    db: Db,
    events: async_channel::Sender<ChangeEvent>,
    started: async_channel::Sender<AccountId>,
}

impl EnginePort {
    /// Whether the engine this start was meant for still runs. Changing
    /// the sync settings replaces it, and the new one starts every
    /// account itself.
    fn current(&self) -> bool {
        self.running
            .current()
            .is_some_and(|now| Arc::ptr_eq(&now, &self.engine))
    }
}

impl Starting<AccountServices> for EnginePort {
    fn start(&self, account: AccountId, services: AccountServices) {
        if self.current() {
            self.engine.start_account(account, services);
            let _ = self.started.try_send(account);
        }
    }

    /// The engine never runs an account that did not start, so the store
    /// and the sidebar hear its state here.
    async fn report(&self, account_id: AccountId, state: AccountState) {
        let marked = self
            .db
            .write(move |c| accounts::set_state(c, account_id, state))
            .await;
        if let Err(err) = marked {
            tracing::warn!(account = account_id, %err, "could not record the account's state");
        }
        let _ = self
            .events
            .send(ChangeEvent::AccountStateChanged { account_id, state })
            .await;
    }

    async fn wanted(&self, account_id: AccountId) -> bool {
        self.current()
            && matches!(
                self.db
                    .read(move |c| accounts::account(c, account_id))
                    .await,
                Ok(Some(_))
            )
    }
}

/// A network that answers nothing, for the demo: discovery then finds
/// what the provider table knows and sends nothing anywhere.
struct Offline;

impl Net for Offline {
    async fn mx(&self, _domain: &str) -> Vec<String> {
        Vec::new()
    }

    async fn srv(&self, _name: &str) -> Vec<SrvRecord> {
        Vec::new()
    }

    async fn get(&self, _url: &str) -> Option<String> {
        None
    }

    async fn reaches(&self, _host: &str, _port: u16, _security: Security) -> bool {
        false
    }
}

/// How long a browser sign-in waits for the person to finish on the
/// provider's page. The waiting page counts it down.
pub const BROWSER_WAIT: std::time::Duration = std::time::Duration::from_secs(300);

/// A network that tells the lookup page each time discovery asks it
/// something and each time the answer comes back. The page reads nothing
/// else from it, so the answers themselves never leave discovery.
struct Watched<N> {
    net: N,
    heard: async_channel::Sender<Heard>,
}

impl<N: Net> Watched<N> {
    async fn asking<T>(
        &self,
        check: Check,
        ask: impl Future<Output = T>,
        found: impl Fn(&T) -> bool,
    ) -> T {
        let _ = self.heard.try_send(Heard::Asked(check));
        let answer = ask.await;
        let _ = self.heard.try_send(Heard::Answered(check, found(&answer)));
        answer
    }
}

impl<N: Net> Net for Watched<N> {
    async fn mx(&self, domain: &str) -> Vec<String> {
        self.asking(Check::Mx, self.net.mx(domain), |hosts| !hosts.is_empty())
            .await
    }

    async fn srv(&self, name: &str) -> Vec<SrvRecord> {
        self.asking(Check::Common, self.net.srv(name), |records| {
            !records.is_empty()
        })
        .await
    }

    async fn get(&self, url: &str) -> Option<String> {
        self.asking(check_of_url(url), self.net.get(url), Option::is_some)
            .await
    }

    async fn locate(&self, url: &str) -> Option<String> {
        self.asking(check_of_url(url), self.net.locate(url), Option::is_some)
            .await
    }

    async fn reaches(&self, host: &str, port: u16, security: Security) -> bool {
        self.asking(
            Check::Common,
            self.net.reaches(host, port, security),
            |ok| *ok,
        )
        .await
    }
}

#[cfg(test)]
thread_local! {
    /// Opens the next cores on this thread without gpg or gpgsm, so a test
    /// that has an engine fail never runs the person's own.
    pub(crate) static WITHOUT_ENGINES: Cell<bool> = const { Cell::new(false) };
}

/// The engine `find` finds, or none for a test that asked for none.
fn found<T>(find: impl FnOnce() -> Option<T>) -> Option<T> {
    #[cfg(test)]
    if WITHOUT_ENGINES.get() {
        return None;
    }
    find()
}

#[cfg(test)]
pub(crate) mod tests {
    use std::rc::Rc;
    use std::sync::{Arc, Mutex, PoisonError};

    use super::{Core, Removed, demo_network_start};
    use mailrs_domain::{GmailSignIn, Provider};
    use mailrs_store::accounts;
    use mailrs_sync::sign_in::ClientSource;

    /// A keyring that gives nothing back and deletes nothing.
    struct Locked;

    impl mailrs_gmail::TokenStore for Locked {
        fn load(&self, _: &str) -> Result<Option<String>, mailrs_gmail::GmailError> {
            Ok(None)
        }
        fn save(&self, _: &str, _: &str) -> Result<(), mailrs_gmail::GmailError> {
            Err(mailrs_gmail::GmailError::Keyring("locked".into()))
        }
        fn delete(&self, _: &str) -> Result<(), mailrs_gmail::GmailError> {
            Err(mailrs_gmail::GmailError::Keyring("locked".into()))
        }
    }

    #[test]
    fn a_removed_account_whose_sign_in_stays_is_gone_and_says_so() {
        let _demo = DEMO.lock().unwrap_or_else(PoisonError::into_inner);
        for locked in [false, true] {
            let mut core = Core::open(true).unwrap();
            if locked {
                Rc::get_mut(&mut core).unwrap().secrets.google = Arc::new(Locked);
            }
            let left = core.runtime.block_on(async {
                let all = core.db.read(accounts::list_accounts).await.unwrap();
                let account = all.into_iter().find(|a| a.provider == Provider::Gmail);
                let account = account.unwrap();
                let (id, email) = (account.id, account.email.clone());
                let removed = core.remove_account(account).await.unwrap();
                let line = removed.line(&email);
                assert_eq!(removed == Removed::Whole, !locked, "{line}");
                assert_eq!(line.contains("locked"), locked, "{line}");
                assert!(line.starts_with(&format!("Removed {email}")), "{line}");
                core.db.read(move |c| accounts::account(c, id)).await
            });
            assert!(left.unwrap().is_none());
        }
    }

    #[test]
    fn a_demo_told_to_start_offline_follows_the_network() {
        assert_eq!(demo_network_start(None), None, "the demo ignores it");
        assert_eq!(demo_network_start(Some("off")), Some(false));
        assert_eq!(demo_network_start(Some("on")), Some(true));
    }
    use mailrs_sync::sign_in::own_client::OwnClient;

    /// Each `Core::open(true)` makes a demo folder of its own
    /// (`DemoFolder::make` numbers them), so the tests here share no file.
    /// Each core also starts a runtime and seeds a whole demo store, so the
    /// tests hold this for as long as a core lives and the run keeps one
    /// in memory at a time. Other modules' tests that open a demo core
    /// take it too.
    pub(crate) static DEMO: Mutex<()> = Mutex::new(());

    /// A sign-in waits seconds or minutes for the server or the browser, and
    /// a sync setting changed meanwhile replaces the engine. The account the
    /// sign-in then starts must run in the engine that runs now.
    #[test]
    fn an_account_started_after_the_sync_settings_changed_runs_in_the_new_engine() {
        let _demo = DEMO.lock().unwrap_or_else(PoisonError::into_inner);
        let core = Core::open(true).unwrap();
        let held = core.running().unwrap();
        let mut changed = core.config.borrow().sync.clone();
        changed.window_days = Some(changed.window_days.unwrap_or(0) + 1);
        core.update_sync(changed).unwrap();
        core.runtime.block_on(async {
            let id = core
                .db
                .write(|c| {
                    Ok(accounts::insert_microsoft_account(
                        c,
                        "late@contoso.com",
                        "Microsoft 365",
                        0,
                    )?
                    .unwrap())
                })
                .await
                .unwrap();
            held.start_account(
                id,
                mailrs_sync::AccountServices::fake_microsoft(Arc::new(
                    mailrs_sync::fake::FakeGraph::default(),
                )),
            );
            assert!(core.account(id).is_some(), "the account has no loop");
        });
    }

    #[test]
    fn attaching_a_shared_mailbox_while_removal_waits_keeps_its_owner_running() {
        let _demo = DEMO.lock().unwrap_or_else(PoisonError::into_inner);
        let core = Core::open(true).unwrap();
        let engine = core.engine.current().unwrap();
        core.runtime.block_on(async {
            let owner = core
                .db
                .write(|c| {
                    let id = accounts::insert_microsoft_account(
                        c,
                        "owner@contoso.com",
                        "Microsoft 365",
                        0,
                    )?
                    .unwrap();
                    Ok(accounts::account(c, id)?.unwrap())
                })
                .await
                .unwrap();
            engine.start_account(
                owner.id,
                mailrs_sync::AccountServices::fake_microsoft(Arc::new(
                    mailrs_sync::fake::FakeGraph::default(),
                )),
            );
            let turn = mailrs_sync::sign_in::secrets_turn().await;
            let removal = core.remove_account(owner.clone());
            tokio::pin!(removal);
            assert!(
                tokio::time::timeout(std::time::Duration::from_millis(100), &mut removal)
                    .await
                    .is_err()
            );
            assert!(
                engine.account(owner.id).is_ok(),
                "removal must wait before stopping the owner"
            );
            core.db
                .write(move |c| {
                    accounts::insert_shared_microsoft(c, owner.id, "sales@contoso.com", 0)
                })
                .await
                .unwrap()
                .unwrap();
            drop(turn);
            assert!(removal.await.is_err());
            assert!(
                engine.account(owner.id).is_ok(),
                "a refused removal must keep the owner running"
            );
        });
    }

    #[tokio::test]
    async fn prepared_shared_services_cannot_replace_a_reused_mailbox_id() {
        let dir = tempfile::tempdir().unwrap();
        let db = mailrs_store::Db::open(&dir.path().join("mail.db")).unwrap();
        let (owner, shared) = db
            .write(|c| {
                let owner =
                    accounts::insert_microsoft_account(c, "owner@contoso.com", "Microsoft 365", 0)?
                        .unwrap();
                let shared =
                    accounts::insert_shared_microsoft(c, owner, "sales@contoso.com", 0)?.unwrap();
                Ok((owner, accounts::account(c, shared)?.unwrap()))
            })
            .await
            .unwrap();
        let old_id = shared.id;
        let replacement = db
            .write(move |c| {
                accounts::delete_account(c, old_id)?;
                accounts::insert_microsoft_account(c, "replacement@contoso.com", "Microsoft 365", 0)
            })
            .await
            .unwrap()
            .unwrap();
        assert_eq!(replacement, old_id);
        let (engine, _) = mailrs_sync::SyncEngine::new(db.clone(), Default::default());
        let running = super::RunningEngine::default();
        running.replace(Some(Arc::new(engine)));
        let engine = running.current().unwrap();
        engine.set_network(false);
        engine.start_account(
            replacement,
            mailrs_sync::AccountServices::fake_microsoft(Arc::new(
                mailrs_sync::fake::FakeGraph::default(),
            )),
        );
        let before = engine.account(replacement).unwrap();
        super::start_shared_mailbox(
            &db,
            &running,
            &shared,
            owner,
            mailrs_sync::AccountServices::fake_microsoft(Arc::new(
                mailrs_sync::fake::FakeGraph::default(),
            )),
        )
        .await
        .unwrap();
        assert!(
            Arc::ptr_eq(&before, &engine.account(replacement).unwrap()),
            "prepared services must not replace another account's engine"
        );
    }

    #[tokio::test]
    async fn prepared_shared_services_require_the_original_owner_link() {
        let dir = tempfile::tempdir().unwrap();
        let db = mailrs_store::Db::open(&dir.path().join("mail.db")).unwrap();
        let (owner, other, shared) = db
            .write(|c| {
                let owner =
                    accounts::insert_microsoft_account(c, "owner@contoso.com", "Microsoft 365", 0)?
                        .unwrap();
                let other =
                    accounts::insert_microsoft_account(c, "other@contoso.com", "Microsoft 365", 0)?
                        .unwrap();
                let shared =
                    accounts::insert_shared_microsoft(c, owner, "sales@contoso.com", 0)?.unwrap();
                accounts::set_state(c, shared, mailrs_domain::AccountState::NeedsReauth)?;
                Ok((owner, other, accounts::account(c, shared)?.unwrap()))
            })
            .await
            .unwrap();
        let (engine, _) = mailrs_sync::SyncEngine::new(db.clone(), Default::default());
        let running = super::RunningEngine::default();
        running.replace(Some(Arc::new(engine)));
        let engine = running.current().unwrap();
        engine.set_network(false);
        let id = shared.id;
        db.write(move |c| {
            c.execute(
                "UPDATE microsoft_shared SET owner_id = ?1 WHERE account_id = ?2",
                [other, id],
            )?;
            Ok(())
        })
        .await
        .unwrap();
        assert!(
            !super::start_shared_mailbox(
                &db,
                &running,
                &shared,
                owner,
                mailrs_sync::AccountServices::fake_microsoft(Arc::new(
                    mailrs_sync::fake::FakeGraph::default()
                ))
            )
            .await
            .unwrap()
        );
        assert!(engine.account(id).is_err());
        assert_eq!(
            db.read(move |c| accounts::account(c, id))
                .await
                .unwrap()
                .unwrap()
                .state,
            mailrs_domain::AccountState::NeedsReauth
        );
        assert!(
            super::start_shared_mailbox(
                &db,
                &running,
                &shared,
                other,
                mailrs_sync::AccountServices::fake_microsoft(Arc::new(
                    mailrs_sync::fake::FakeGraph::default()
                ))
            )
            .await
            .unwrap()
        );
        assert!(engine.account(id).is_ok());
        assert_eq!(
            db.read(move |c| accounts::account(c, id))
                .await
                .unwrap()
                .unwrap()
                .state,
            mailrs_domain::AccountState::Ok
        );
        engine.stop_account(id);
        db.write(move |c| accounts::delete_account(c, id))
            .await
            .unwrap();
        assert!(
            !super::start_shared_mailbox(
                &db,
                &running,
                &shared,
                other,
                mailrs_sync::AccountServices::fake_microsoft(Arc::new(
                    mailrs_sync::fake::FakeGraph::default()
                ))
            )
            .await
            .unwrap()
        );
        assert!(engine.account(id).is_err());
    }

    #[test]
    fn removing_the_place_during_an_import_leaves_nothing_behind() {
        use crate::import::{files, job};
        let _demo = DEMO.lock().unwrap_or_else(PoisonError::into_inner);
        let core = Core::open(true).expect("the demo core opens");
        let dir = tempfile::tempdir().unwrap();
        let mbox: String = (0..2_000)
            .map(|n| format!("From - x\nSubject: {n}\nMessage-ID: <{n}@x>\n\nb\n\n"))
            .collect();
        std::fs::write(dir.path().join("Box"), mbox).unwrap();
        let source = Arc::new(files::scan(dir.path()).unwrap());
        let job = job::Job::new(source, vec![0], dir.path().to_path_buf());
        core.importing.replace(Some(Arc::clone(&job)));
        core.runtime.block_on(async {
            let remove = async {
                while job.progress().new == 0 {
                    tokio::time::sleep(std::time::Duration::from_millis(1)).await;
                }
                let held = core.db.read(accounts::list_accounts).await.unwrap();
                let place = held.into_iter().find(|a| a.provider == Provider::Local);
                core.remove_account(place.unwrap()).await.unwrap();
                assert!(job.is_over(), "removal waits for the import");
            };
            tokio::join!(core.run_import(Arc::clone(&job)), remove);
        });
        assert_eq!(job.progress().end, Some(job::End::Stopped));
        assert!(core.importing.borrow().is_none());
        let held = core
            .runtime
            .block_on(core.db.read(accounts::list_accounts))
            .unwrap();
        assert!(held.iter().all(|a| a.provider != Provider::Local));
    }

    #[test]
    fn an_account_call_keeps_its_provider_and_original_error() {
        let _demo = DEMO.lock().unwrap_or_else(PoisonError::into_inner);
        let core = Core::open(true).expect("the demo core opens");
        let account = running_fastmail(&core);
        let err = core
            .runtime
            .block_on(core.call_for(account.id, async {
                Err::<(), _>(mailrs_sync::SyncError::Backend(
                    mailrs_sync::BackendError::RateLimited(None),
                ))
            }))
            .unwrap_err();
        assert_eq!(err.to_string(), "Fastmail asked Penguin Mail to wait");
        assert!(matches!(
            err.downcast_ref::<mailrs_sync::SyncError>(),
            Some(mailrs_sync::SyncError::Backend(
                mailrs_sync::BackendError::RateLimited(_)
            ))
        ));
        let unknown = core
            .runtime
            .block_on(core.call_for(-1, async {
                Err::<(), _>(mailrs_sync::SyncError::Backend(
                    mailrs_sync::BackendError::RateLimited(None),
                ))
            }))
            .unwrap_err();
        assert_eq!(unknown.to_string(), "The server asked Penguin Mail to wait");
    }

    /// The GTK loop polls `call_for` with no tokio context. A rate-limited
    /// answer used to read the store from there, and that read panicked
    /// with "there is no reactor running", so the mail never opened.
    #[test]
    fn a_rate_limited_call_keeps_its_provider_outside_the_runtime() {
        let _demo = DEMO.lock().unwrap_or_else(PoisonError::into_inner);
        let core = Core::open(true).expect("the demo core opens");
        let account = running_fastmail(&core);
        let err = futures::executor::block_on(core.call_for(account.id, async {
            Err::<(), _>(mailrs_sync::SyncError::Backend(
                mailrs_sync::BackendError::RateLimited(None),
            ))
        }))
        .unwrap_err();
        assert_eq!(err.to_string(), "Fastmail asked Penguin Mail to wait");
    }

    #[tokio::test]
    async fn an_account_without_a_calendar_password_skips_the_search() {
        let dir = tempfile::tempdir().unwrap();
        let db = mailrs_store::Db::open(&dir.path().join("mail.db")).unwrap();
        let secrets = mailrs_sync::passwords::Secrets::memory();
        let account = db
            .write(|c| {
                let id = mailrs_store::accounts::insert_jmap_account(
                    c,
                    "me@fastmail.com",
                    "Fastmail",
                    0,
                )?
                .unwrap();
                mailrs_store::jmap::save(
                    c,
                    id,
                    &mailrs_store::jmap::JmapSaved {
                        session_url: "https://api.fastmail.com/jmap/session".into(),
                        auth: mailrs_store::jmap::JmapAuth::Bearer,
                        user_name: None,
                        labels: true,
                        capabilities: vec![mailrs_jmap::MAIL.into()],
                        oauth: None,
                        owner: None,
                    },
                )?;
                Ok(mailrs_store::accounts::account(c, id)?.unwrap())
            })
            .await
            .unwrap();
        assert_eq!(
            super::dav_login(&db, &secrets, &account).await.unwrap(),
            None
        );
    }

    #[tokio::test]
    async fn a_token_account_signs_in_to_dav_with_its_app_password_beside_the_imap_host() {
        use mailrs_sync::passwords::PasswordStore;

        let dir = tempfile::tempdir().unwrap();
        let db = mailrs_store::Db::open(&dir.path().join("mail.db")).unwrap();
        let secrets = mailrs_sync::passwords::Secrets::memory();
        let account = db
            .write(|c| {
                let id = mailrs_store::accounts::insert_jmap_account(
                    c,
                    "me@fastmail.com",
                    "Fastmail",
                    0,
                )?
                .unwrap();
                mailrs_store::jmap::save(
                    c,
                    id,
                    &mailrs_store::jmap::JmapSaved {
                        session_url: "https://api.fastmail.com/jmap/session".into(),
                        auth: mailrs_store::jmap::JmapAuth::Bearer,
                        user_name: None,
                        labels: true,
                        capabilities: vec![mailrs_jmap::MAIL.into()],
                        oauth: None,
                        owner: None,
                    },
                )?;
                Ok(mailrs_store::accounts::account(c, id)?.unwrap())
            })
            .await
            .unwrap();
        secrets.jmap.save(account.id, "token").unwrap();
        secrets.passwords.save(account.id, "app").unwrap();
        let login = super::dav_login(&db, &secrets, &account).await.unwrap();
        assert_eq!(
            login,
            Some((
                "imap.fastmail.com".into(),
                "me@fastmail.com".into(),
                "app".into()
            ))
        );
    }

    #[test]
    fn the_setup_step_is_kept_in_memory_in_the_demo_and_cleared_by_none() {
        let _demo = DEMO.lock().unwrap_or_else(PoisonError::into_inner);
        let core = Core::open(true).expect("the demo core opens");
        assert_eq!(core.google_setup_step(), None);
        core.set_google_setup_step(Some(3)).unwrap();
        assert_eq!(core.google_setup_step(), Some(3));
        core.finish_google_setup();
        assert_eq!(core.google_setup_step(), None);
    }

    #[test]
    fn a_sign_in_again_of_an_own_account_goes_through_its_kept_client() {
        let _demo = DEMO.lock().unwrap_or_else(PoisonError::into_inner);
        let core = Core::open(true).expect("the demo core opens");
        let accounts = core
            .runtime
            .block_on(core.db.read(mailrs_store::accounts::list_accounts))
            .expect("the demo lists its accounts");
        let gmail = accounts
            .into_iter()
            .find(|a| a.provider == Provider::Gmail)
            .expect("the demo has a Gmail account");
        let (id, email) = (gmail.id, gmail.email.clone());
        core.runtime
            .block_on(core.db.write(move |c| {
                accounts::set_gmail_sign_in(c, id, &GmailSignIn::OwnProject)?;
                Ok(())
            }))
            .unwrap();
        let source = |chosen: Option<&OwnClient>, address: Option<&str>| {
            core.runtime
                .block_on(core.google_sign_in_source(chosen, address.map(str::to_string)))
        };
        assert_eq!(source(None, Some(&email)), ClientSource::Kept);
        let setup = OwnClient::new("123-abc.apps.googleusercontent.com", "x");
        assert_eq!(source(Some(&setup), Some(&email)), ClientSource::Setup);
        assert_eq!(
            source(None, Some("nobody@gmail.example")),
            ClientSource::BuiltIn
        );
        assert_eq!(source(None, None), ClientSource::BuiltIn);
    }

    #[test]
    fn the_demo_keeps_no_google_project() {
        let _demo = DEMO.lock().unwrap_or_else(PoisonError::into_inner);
        let core = Core::open(true).expect("the demo core opens");
        assert!(core.runtime.block_on(core.saved_project()).is_none());
    }

    #[test]
    fn every_tool_run_shares_one_calendar() {
        let _demo = DEMO.lock().unwrap_or_else(PoisonError::into_inner);
        let core = Core::open(true).expect("the demo core opens");
        assert!(Arc::ptr_eq(
            &core.modules().calendar,
            &core.modules().calendar
        ));
    }

    /// A core built for the tray, as `--background` starts one, never
    /// told the window is open. A settings change restarts the engine and
    /// must not wake it back up.
    #[test]
    fn a_core_that_never_opened_a_window_starts_its_engine_closed() {
        let _demo = DEMO.lock().unwrap_or_else(PoisonError::into_inner);
        let core = Core::open(true).expect("the demo core opens");
        assert!(
            !core
                .engine
                .current()
                .expect("an engine is running")
                .window_open(),
            "nobody has shown a window yet"
        );

        core.update_sync(mailrs_sync::config::SyncConfig {
            poll_seconds: Some(60),
            ..Default::default()
        })
        .expect("the demo keeps new settings in memory");

        assert!(
            !core
                .engine
                .current()
                .expect("an engine is running")
                .window_open(),
            "restarting the engine for new settings must not open it"
        );
    }

    /// Once a window has shown, the state survives a settings restart, so
    /// the account does not fall back to the tray's slower pace while the
    /// window is still on screen.
    #[test]
    fn window_open_survives_a_settings_restart() {
        let _demo = DEMO.lock().unwrap_or_else(PoisonError::into_inner);
        let core = Core::open(true).expect("the demo core opens");
        core.set_window_open(true);

        core.update_sync(mailrs_sync::config::SyncConfig {
            poll_seconds: Some(60),
            ..Default::default()
        })
        .expect("the demo keeps new settings in memory");

        assert!(
            core.engine
                .current()
                .expect("an engine is running")
                .window_open(),
            "the new engine keeps the window open"
        );
    }

    /// Offline, discovery cannot answer, so an account that needs it is
    /// not marked as looked at, and the look runs once the network is back.
    #[test]
    fn an_account_looked_for_offline_is_looked_for_again_online() {
        let imap = |id, email: &str, name: Option<&str>| mailrs_domain::Account {
            mail_off: false,
            id,
            email: email.into(),
            state: mailrs_domain::AccountState::Ok,
            provider: mailrs_domain::Provider::Imap,
            provider_name: name.map(str::to_string),
        };
        let accounts = vec![
            imap(1, "me@fastmail.com", Some("Fastmail")),
            imap(2, "me@example.org", None),
        ];
        let mut looked = std::collections::HashSet::new();
        let ids = |list: Vec<mailrs_domain::Account>| list.iter().map(|a| a.id).collect::<Vec<_>>();
        assert_eq!(
            ids(super::to_look(accounts.clone(), &mut looked, false)),
            [1],
            "the table needs no network"
        );
        assert_eq!(
            ids(super::to_look(accounts.clone(), &mut looked, true)),
            [2]
        );
        assert!(
            super::to_look(accounts, &mut looked, true).is_empty(),
            "once a run"
        );
    }

    #[test]
    fn fastmail_is_switchable_from_the_table_alone() {
        let account = mailrs_domain::Account {
            mail_off: false,
            id: 1,
            email: "me@fastmail.com".into(),
            state: mailrs_domain::AccountState::Ok,
            provider: mailrs_domain::Provider::Imap,
            provider_name: Some("Fastmail".into()),
        };
        let found = super::table_offer(&account).expect("the table names Fastmail's session");
        assert_eq!(found.session_url, "https://api.fastmail.com/jmap/session");
        let gmail = mailrs_domain::Account {
            provider: mailrs_domain::Provider::Gmail,
            ..account
        };
        assert!(
            super::table_offer(&gmail).is_none(),
            "only an IMAP account switches"
        );
    }

    /// The demo's Fastmail account, once its loop runs.
    fn running_fastmail(core: &Core) -> mailrs_domain::Account {
        let accounts = core
            .runtime
            .block_on(core.db.read(mailrs_store::accounts::list_accounts))
            .expect("the demo lists its accounts");
        let fastmail = accounts
            .into_iter()
            .find(|a| a.email == "dana@fastmail.example")
            .expect("the demo has a Fastmail account");
        for _ in 0..200 {
            if core
                .engine
                .current()
                .is_some_and(|e| e.account(fastmail.id).is_ok())
            {
                return fastmail;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        panic!("the Fastmail account never started");
    }

    #[test]
    fn a_failed_switch_leaves_the_account_running_as_imap() {
        let _demo = DEMO.lock().unwrap_or_else(PoisonError::into_inner);
        let core = Core::open(true).expect("the demo core opens");
        let fastmail = running_fastmail(&core);
        let before = core
            .engine
            .current()
            .and_then(|e| e.account(fastmail.id).ok())
            .expect("it runs");
        let to = mailrs_sync::switch::SwitchTo {
            session_url: "https://api.fastmail.com/jmap/session".into(),
            token: true,
            user: fastmail.email.clone(),
            secret: "not a token".into(),
        };

        let switched = futures::executor::block_on(core.switch_to_jmap(
            fastmail.clone(),
            mailrs_sync::switch::SwitchSignIn::Typed(to),
        ));

        assert!(switched.is_err(), "the demo switches nothing");
        let after = core
            .engine
            .current()
            .and_then(|e| e.account(fastmail.id).ok())
            .expect("it runs again");
        assert!(
            !Arc::ptr_eq(&before, &after),
            "the switch stopped it and started it again"
        );
        let id = fastmail.id;
        let stored = core
            .runtime
            .block_on(
                core.db
                    .read(move |c| mailrs_store::accounts::account(c, id)),
            )
            .unwrap()
            .unwrap();
        assert_eq!(stored.provider, mailrs_domain::Provider::Imap);
    }
}

/// The lock on the store in `dir`, waiting a few seconds for a copy that
/// is handing over to this one: a restart on Windows starts the new copy
/// before the old one has quit and let go of the lock. A copy that keeps
/// syncing still stops this one.
fn take_sync_lock(dir: &Path) -> Result<SyncLock, LockError> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        match SyncLock::take(dir) {
            Err(LockError::Held) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            taken => return taken,
        }
    }
}

#[cfg(test)]
mod sync_lock_tests {
    use super::take_sync_lock;
    use mailrs_sync::lock::SyncLock;

    #[test]
    fn a_copy_handing_over_lets_the_new_one_start() {
        let dir = tempfile::tempdir().unwrap();
        let old = SyncLock::take(dir.path()).unwrap();
        let leaving = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(300));
            drop(old);
        });
        assert!(take_sync_lock(dir.path()).is_ok());
        leaving.join().unwrap();
    }
}
