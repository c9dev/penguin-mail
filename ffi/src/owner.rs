//! The thread `Core` lives on, and how a call from any thread reaches it.
//!
//! `Core` is single-threaded: it hands out `Rc`s and its futures borrow
//! it. So one thread owns it, which `ffi` starts, and every call is a job
//! sent there.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::task::Poll;
use std::thread::JoinHandle;

use futures::StreamExt;
use futures::channel::mpsc;
use futures::executor::LocalPool;
use futures::future::LocalBoxFuture;
use futures::stream::FuturesUnordered;
use futures::task::LocalSpawnExt;
use mailrs_client::core::Core;
use mailrs_client::listing::Work;
use mailrs_client::open_thread::pictures::Inline;
use mailrs_client::sending::Sending;
use mailrs_client::settings::{Effect, Effects, Settings};
use mailrs_domain::translate::gettext;
use mailrs_domain::{AccountId, ChangeEvent};

use crate::actions::Undos;
use crate::compose::{Composing, OwnSendSettings};
use crate::error::FfiError;
use crate::events::{self, EffectKind, EngineEvent, EngineListener};
use crate::listing::{OpenList, OwnerClock};
use crate::thread::OpenConversation;

/// The person's settings, as the owner reads them: the file the app
/// would. Called on the owner's thread.
pub(crate) trait Preferences {
    fn settings(&self) -> Settings;
    /// The name `account` sends under, when the owner knows one the
    /// settings' send-as addresses do not hold. None leaves the name to
    /// those addresses.
    fn sender_name(&self, _account: AccountId) -> Option<String> {
        None
    }
    /// The accounts, or how the sidebar shows them, changed: a copy of
    /// the settings is read again.
    fn changed(&self) {}
    /// Applies `change` to the settings and saves them, the way the GTK
    /// app's settings do, and says what it brings. The default changes
    /// nothing, for a host with no file.
    fn change(&self, _change: mailrs_client::settings::Change) -> mailrs_client::settings::Effects {
        mailrs_client::settings::Effects::default()
    }
    /// Waits for every change to reach the disk, on the way out.
    fn flush(&self) {}
    /// Where an unreadable settings file was set aside when the owner
    /// opened, the first time it is asked; None after that, and for a
    /// host with no file.
    fn take_broken(&self) -> Option<std::path::PathBuf> {
        None
    }
}

/// The settings file, as the own thread last read it: when it opened and
/// whenever the host says the accounts or the sidebar changed.
struct SettingsFile {
    path: std::path::PathBuf,
    read: RefCell<Settings>,
    /// Where a file that did not parse went, until the window says so.
    broken: RefCell<Option<std::path::PathBuf>>,
    /// Writes on a thread of its own, so a change never waits on the disk.
    saver: mailrs_client::settings::Saver,
}

impl SettingsFile {
    fn open(path: std::path::PathBuf) -> SettingsFile {
        let opened = Settings::open(&path);
        let read = RefCell::new(opened.settings);
        let broken = RefCell::new(opened.broken);
        let saver = mailrs_client::settings::Saver::new(path.clone());
        SettingsFile {
            path,
            read,
            broken,
            saver,
        }
    }
}

impl Preferences for SettingsFile {
    fn settings(&self) -> Settings {
        self.read.borrow().clone()
    }

    fn take_broken(&self) -> Option<std::path::PathBuf> {
        self.broken.borrow_mut().take()
    }

    fn changed(&self) {
        // A change still waiting for the saver thread is not on the disk
        // yet: read it back only once it is, or the copy in memory would
        // lose it and the next change would save over it.
        self.saver.flush();
        // `load`, not `open`: a file that no longer parses was set aside
        // when the thread opened, and only that once.
        *self.read.borrow_mut() = Settings::load(&self.path);
    }

    fn change(&self, change: mailrs_client::settings::Change) -> mailrs_client::settings::Effects {
        let mut settings = self.read.borrow_mut();
        let mut after = settings.clone();
        let effects = change.apply(&mut after);
        if after == *settings {
            return mailrs_client::settings::Effects::default();
        }
        self.saver.save(&after);
        *settings = after;
        effects
    }

    fn flush(&self) {
        self.saver.flush();
    }
}

/// The owner's settings, as account code reads and changes them.
pub(crate) struct OwnerSettings<O>(pub(crate) O);

impl<O: std::ops::Deref<Target = Owned>> mailrs_client::add_account::added::AccountSettings
    for OwnerSettings<O>
{
    fn settings(&self) -> Settings {
        self.0.settings.settings()
    }

    fn change(&self, change: mailrs_client::settings::Change) {
        self.0.change_settings(change);
    }
}

/// What the owner keeps on its own thread for the jobs it runs.
pub(crate) struct Owned {
    pub(crate) core: Rc<Core>,
    pub(crate) settings: Rc<dyn Preferences>,
    pub(crate) tasks: Tasks,
    /// The thread lists Swift has open, by their handle's key.
    pub(crate) lists: RefCell<HashMap<u64, Rc<OpenList>>>,
    /// The conversations Swift has open, by their handle's key.
    pub(crate) threads: RefCell<HashMap<u64, Rc<OpenConversation>>>,
    /// The assistants Swift has open, by their handle's key.
    pub(crate) assistants: RefCell<HashMap<u64, Rc<crate::assistant::OpenAssistant>>>,
    /// The standing socket outside AI apps reach the tools through.
    pub(crate) outside: crate::relay::Outside,
    /// This owner, for work that outlives the call that starts it.
    pub(crate) me: RefCell<std::rc::Weak<Owned>>,
    /// The Add Account sheets Swift has open, by their handle's key.
    pub(crate) setups: RefCell<HashMap<u64, Rc<crate::setup::OpenSetup>>>,
    /// The Switch to JMAP sheets Swift has open, by their handle's key.
    pub(crate) switches: RefCell<HashMap<u64, Rc<crate::switch::OpenSwitch>>>,
    /// The Add Shared Mailbox sheets Swift has open, by their handle's key.
    pub(crate) shared: RefCell<HashMap<u64, Rc<crate::shared::OpenShared>>>,
    /// The Settings windows Swift has open, by their handle's key.
    pub(crate) settings_open: RefCell<HashMap<u64, Rc<crate::settings::OpenSettings>>>,
    /// The Automatic Reply sheets Swift has open, by their handle's key.
    pub(crate) rules_open: RefCell<HashMap<u64, Rc<crate::rules::OpenRules>>>,
    /// The Automatic Reply sheets Swift has open, by their handle's key.
    pub(crate) auto_replies: RefCell<HashMap<u64, Rc<crate::auto_reply::OpenReply>>>,
    /// The label pickers Swift has open, by their handle's key.
    pub(crate) pickers: RefCell<HashMap<u64, Rc<crate::filing::OpenPicker>>>,
    /// The label sheets Swift has open, by their handle's key.
    /// The smart mailbox editors Swift has open, by their handle's key.
    pub(crate) smarts: RefCell<HashMap<u64, Rc<crate::smart::OpenSmart>>>,
    pub(crate) organizing: RefCell<HashMap<u64, Rc<crate::organize::OpenOrganize>>>,
    /// The Manage Folders sheets Swift has open, by their handle's key.
    pub(crate) managing: RefCell<HashMap<u64, Rc<crate::organize::OpenFolders>>>,
    /// The inline pictures the conversations fetched, kept for the next
    /// opening, as one GTK window keeps them for its views.
    pub(crate) pictures: Rc<Inline>,
    /// The actions Swift started and may undo, by token.
    pub(crate) undos: Undos,
    /// The toast on screen and the actions it speaks for.
    pub(crate) in_flight: mailrs_client::press::in_flight::InFlight,
    /// The questions Swift has yet to answer, by token.
    pub(crate) asked: crate::actions::Asked,
    /// The messages Swift writes, and the window that hears of its sends.
    pub(crate) composing: Rc<Composing>,
    /// Sending, with its Undo delay and its outbox loop.
    pub(crate) sending: Rc<Sending>,
    /// The unread counts, and what the last of them said.
    pub(crate) unread: crate::unread::Run,
    /// The new-mail notifications.
    pub(crate) flow: crate::notify::Flow,
    /// The message actions new mail runs, and those waiting their turn.
    pub(crate) new_mail: crate::message_actions::NewMailRuns,
    pub(crate) latest: Rc<crate::unread::Latest>,
    pub(crate) updates: crate::update::Updates,
    /// Swift's listener, which a list or a conversation tells what the
    /// engine's events alone do not say.
    pub(crate) listener: Arc<dyn EngineListener>,
    /// What each account's server says about its space, read once after
    /// start and then hourly.
    pub(crate) storage:
        Rc<mailrs_client::storage::ServerSpace<mailrs_client::storage::CoreStorage>>,
    /// The space the main window shows, which the gates and the key
    /// readers answer for.
    pub(crate) space: std::cell::Cell<mailrs_client::settings::Space>,
    /// Held by each read and change of the space switch from Swift. A
    /// switch awaits the accounts before it puts its space on screen, and a
    /// read in that gap said the old space was still there.
    pub(crate) space_turn: futures::lock::Mutex<()>,
    /// The last calendar pass failed, and when one last worked, for the
    /// offline line.
    pub(crate) calendar_sync_failed: std::cell::Cell<bool>,
    pub(crate) calendar_last_synced: std::cell::Cell<Option<chrono::NaiveTime>>,
    /// The switch has gone back to the space shown last, once.
    pub(crate) space_restored: std::cell::Cell<bool>,
    /// The Contacts spaces Swift has open, by their handle's key.
    pub(crate) contacts_open: RefCell<HashMap<u64, Rc<crate::contacts::OpenContacts>>>,
    /// The Tasks pages Swift has open.
    pub(crate) tasks_open: RefCell<HashMap<u64, Rc<crate::tasks::Run>>>,
    /// What the newest offers to take back a change of tasks hold.
    pub(crate) task_undos: RefCell<std::collections::BTreeMap<u64, Vec<mailrs_client::tasks::Undo>>>,
    /// The calendars Swift has open, by their handle's key.
    pub(crate) calendars_open: RefCell<HashMap<u64, Rc<crate::calendar::OpenCalendar>>>,
    /// The event editors Swift has open, by their handle's key.
    /// The next-event card at the foot of the mail sidebar.
    pub(crate) next: RefCell<Option<crate::calendar::OwnedNext>>,
    /// The event reminder checks, once the calendars start.
    pub(crate) reminders: RefCell<Option<Rc<crate::calendar::OwnedReminders>>>,
    pub(crate) task_reminders: RefCell<Option<Rc<crate::calendar::OwnedTaskReminders>>>,
    /// The day the tasks were last read on, which midnight turns.
    pub(crate) tasks_day: std::cell::Cell<Option<chrono::NaiveDate>>,
    /// The host's reminder poster and what waits for its answers.
    pub(crate) reminder_ports: RefCell<crate::calendar::Ports>,
    pub(crate) editors: RefCell<HashMap<u64, Rc<crate::calendar::OpenEditor>>>,
    /// The calendar's changes in flight: the questions asked, the Undo
    /// offer up and who hears of them.
    pub(crate) calendar_changes: crate::calendar::OwnedChanges,
    /// Keeps the calendar copy fresh, once the owner started it.
    pub(crate) keeper: RefCell<Option<Rc<mailrs_client::calendar::keeper::Keeper>>>,
    /// Reads the address books, once the owner started it.
    pub(crate) contacts_keeper: RefCell<
        Option<Rc<mailrs_client::contacts::keeper::Keeper<crate::contacts::keep::OwnerEars>>>,
    >,
    /// What faces remember: the contact photo index and the logo lookups.
    pub(crate) faces: crate::faces::Faces,
    /// The web view Swift gave to read unsubscribe pages with.
    pub(crate) unsubscribe_page: RefCell<Option<Rc<crate::unsubscribe_page::Page>>>,
    /// The storage bands the person closed since the app started.
    pub(crate) bands: crate::storage_bands::Closed,
    /// The person hid the follow-up banner until the next launch.
    pub(crate) follow_up_hidden: std::cell::Cell<bool>,
    /// What the system last said about the network, so only a change
    /// resets the connections.
    pub(crate) network_heard: std::cell::Cell<Option<bool>>,
    /// The burst of wake and network signals waiting for its reset.
    wake: Rc<mailrs_client::wake::Burst>,
    /// How long a burst gathers before the reset runs.
    settle: std::cell::Cell<std::time::Duration>,
    /// How many resets have run, for this crate's tests.
    #[cfg_attr(not(feature = "fake"), allow(dead_code))]
    resets: std::cell::Cell<u32>,
    /// The calendar files Swift has open, by their handle's key.
    pub(crate) calendar_files: RefCell<HashMap<u64, Rc<crate::calendar_file::OpenFile>>>,
    /// The mail files and attached messages read and not yet shown.
    pub(crate) loose: crate::loose::Stash,
    /// Swift's picture shrinker, once it has handed it over.
    pub(crate) scaler: RefCell<Option<Arc<dyn crate::Scaler>>>,
    /// The small pictures the attachment rows show, kept for the next
    /// opening of a conversation.
    pub(crate) thumbnails: RefCell<mailrs_client::open_thread::pictures::Recent>,
    /// Where previews of attachments are written: private to the person,
    /// and swept at the next start.
    pub(crate) previews: std::path::PathBuf,
}

impl Owned {
    /// What the owner keeps, with a sending of its own on its own clock.
    pub(crate) fn new(
        core: Rc<Core>,
        settings: Rc<dyn Preferences>,
        listener: Arc<dyn EngineListener>,
    ) -> Owned {
        let tasks = Tasks::new();
        let composing = Rc::new(Composing::default());
        composing.read_preferences_from(Rc::clone(&settings));
        composing.work_with(Rc::clone(&core), tasks.spawner());

        let sending = {
            let clock = OwnerClock {
                core: Rc::clone(&core),
                tasks: tasks.spawner(),
            };
            let settings = OwnSendSettings {
                core: Rc::clone(&core),
                settings: Rc::clone(&settings),
                composing: Rc::clone(&composing),
            };
            Sending::new(
                Rc::clone(&core),
                Rc::new(clock),
                Rc::new(settings),
                Rc::clone(&composing) as Rc<dyn mailrs_client::sending::SendNotices>,
            )
        };
        // The assistant's keys are read once, as the GTK app does at start:
        // Settings > AI and the features that run without the pane open
        // look keys up in this cache, never in the keyring itself. The
        // demo has no keys of its own.
        if !core.demo {
            mailrs_client::assistant::preload_keys();
        }
        // The copies a run before this one left behind: nothing waits on
        // them now, and one can hold what an encrypted message kept from
        // Gmail. The demo's folder goes with the demo.
        let previews = mailrs_client::attachments::scratch::folder(core.demo_folder());
        if core.demo_folder().is_none() {
            let old = previews.clone();
            std::thread::spawn(move || {
                if let Err(err) = mailrs_client::attachments::scratch::sweep(&old) {
                    tracing::warn!(error = %err, "could not delete old attachment previews");
                }
            });
        }
        let flow = crate::notify::Flow::new(crate::notify::OwnDesk::new(
            Rc::clone(&core),
            Rc::clone(&settings),
        ));
        let new_mail = mailrs_client::message_actions::new_mail::NewMail::new(
            Rc::clone(&core),
            crate::message_actions::OwnHost {
                settings: Rc::clone(&settings),
                listener: Arc::clone(&listener),
                tasks: tasks.spawner(),
            },
        );
        Owned {
            settings,
            tasks,
            lists: RefCell::default(),
            threads: RefCell::default(),
            assistants: RefCell::default(),
            outside: crate::relay::Outside::new(),
            me: RefCell::default(),
            setups: RefCell::default(),
            switches: RefCell::default(),
            shared: RefCell::default(),
            settings_open: RefCell::default(),
            auto_replies: RefCell::default(),
            pickers: RefCell::default(),
            smarts: RefCell::default(),
            organizing: RefCell::default(),
            managing: RefCell::default(),
            rules_open: RefCell::default(),
            pictures: Rc::new(Inline::new(Rc::clone(&core))),
            undos: Undos::default(),
            in_flight: Default::default(),
            asked: Default::default(),
            composing,
            sending,
            flow,
            new_mail,
            unread: mailrs_client::unread::Unread::new(crate::unread::OwnCounts(Rc::clone(&core))),
            latest: Rc::default(),
            updates: crate::update::Updates::new(core.demo),
            listener,
            storage: mailrs_client::storage::ServerSpace::new(mailrs_client::storage::CoreStorage(
                Rc::clone(&core),
            )),
            keeper: RefCell::new(None),
            contacts_keeper: RefCell::new(None),
            contacts_open: RefCell::default(),
            tasks_open: RefCell::default(),
            task_undos: RefCell::default(),
            calendars_open: RefCell::default(),
            next: RefCell::default(),
            reminders: RefCell::default(),
            task_reminders: RefCell::default(),
            tasks_day: std::cell::Cell::new(None),
            reminder_ports: RefCell::default(),
            editors: RefCell::default(),
            calendar_changes: crate::calendar::OwnedChanges::default(),
            space: std::cell::Cell::new(mailrs_client::settings::Space::Mail),
            space_turn: futures::lock::Mutex::new(()),
            space_restored: std::cell::Cell::new(false),
            calendar_sync_failed: std::cell::Cell::new(false),
            calendar_last_synced: std::cell::Cell::new(None),
            faces: crate::faces::Faces::default(),
            bands: Default::default(),
            follow_up_hidden: Default::default(),
            unsubscribe_page: RefCell::new(None),
            network_heard: std::cell::Cell::new(None),
            wake: Rc::default(),
            settle: std::cell::Cell::new(mailrs_client::wake::SETTLE),
            resets: std::cell::Cell::new(0),
            calendar_files: RefCell::default(),
            loose: Default::default(),
            scaler: RefCell::new(None),
            thumbnails: mailrs_client::attachments::thumbnail_cache(),
            previews,
            core,
        }
    }

    /// Hands an engine event to every open list and conversation.
    pub(crate) fn heard(&self, event: &ChangeEvent) {
        self.storage.heard(event);
        self.composing.people.heard(event);
        for list in self.open_lists() {
            list.heard(event);
        }
        for thread in self.open_threads() {
            thread.heard(event);
        }
        // An account that signed in or lost its password changes what the
        // calendar list says of it.
        if matches!(event, ChangeEvent::AccountStateChanged { .. }) {
            self.reload_calendars();
        }
    }

    /// The accounts, or how the sidebar shows them, changed: the settings
    /// and every open list read them again.
    pub(crate) fn accounts_changed(&self) {
        self.settings.changed();
        self.carry_account_words();
        self.storage_accounts();
        self.unread_accounts();
        for list in self.open_lists() {
            list.accounts_changed();
        }
        self.reload_contacts();
        for thread in self.open_threads() {
            thread.accounts_changed();
        }
        // An open calendar reads its accounts again: a removed account's
        // calendars leave the list, and with none left the empty page shows.
        self.reload_calendars();
        self.spaces_changed();
    }

    /// What the person saved, carried to the places that hold it on this
    /// thread or in the engine, as the GTK app does when it starts: the
    /// keys, the week and the clock, what the engine does with bookings,
    /// and the names and colors accounts wear. A change made later carries
    /// the same parts one by one, in `change_settings`.
    fn carry_saved_settings(&self) {
        let settings = self.settings.settings();
        mailrs_client::shortcuts::edit::apply(&settings);
        mailrs_client::settings::carry::calendar_words(&settings);
        mailrs_client::booking_reader::apply(&settings, self.core.demo);
        self.carry_account_words();
    }

    /// The names and colors accounts wear, for what draws them before a
    /// list or Contacts has read the accounts. The settings are read after
    /// the accounts, so a change saved meanwhile is not undone here.
    fn carry_account_words(&self) {
        let (core, settings) = (Rc::clone(&self.core), Rc::clone(&self.settings));
        self.tasks.spawner().spawn(Box::pin(async move {
            if let Ok(accounts) = core.read(mailrs_store::accounts::list_accounts).await {
                crate::accounts::carry_words(&accounts, &settings.settings());
            }
        }));
    }

    /// A wake or a network change: every account's connections are reset
    /// once the burst it belongs to has settled.
    pub(crate) fn stir(&self) {
        let clock = OwnerClock {
            core: Rc::clone(&self.core),
            tasks: self.tasks.spawner(),
        };
        let me = self.me.borrow().clone();
        let core = Rc::clone(&self.core);
        let settle = self.settle.get();
        self.tasks
            .spawner()
            .spawn(Box::pin(mailrs_client::wake::stir(
                Rc::clone(&self.wake),
                settle,
                move |time| mailrs_client::sending::Clock::sleep(&clock, time),
                move || {
                    if let Some(owned) = me.upgrade() {
                        owned.resets.set(owned.resets.get() + 1);
                    }
                    core.reconnect_all();
                },
            )));
    }

    #[cfg(feature = "fake")]
    pub(crate) fn set_settle(&self, settle: std::time::Duration) {
        self.settle.set(settle);
    }

    #[cfg(feature = "fake")]
    pub(crate) fn resets(&self) -> u32 {
        self.resets.get()
    }

    /// Tells the space checks which accounts there are now.
    pub(crate) fn storage_accounts(&self) {
        let (core, storage) = (Rc::clone(&self.core), Rc::clone(&self.storage));
        self.tasks.spawner().spawn(Box::pin(async move {
            if let Ok(accounts) = core.read(mailrs_store::accounts::list_accounts).await {
                storage.set_accounts(accounts.iter().map(|a| a.id).collect());
            }
        }));
    }

    /// Runs the space checks on the owner's tasks, saying `StorageChanged`
    /// whenever a report changes.
    pub(crate) fn start_storage_checks(&self) {
        self.storage_accounts();
        let clock = OwnerClock {
            core: Rc::clone(&self.core),
            tasks: self.tasks.spawner(),
        };
        let listener = Arc::clone(&self.listener);
        let first = if self.core.demo {
            mailrs_client::storage::DEMO_FIRST_LOOK
        } else {
            mailrs_client::storage::FIRST_LOOK
        };
        let run = self.storage.start(
            first,
            move |time| mailrs_client::sending::Clock::sleep(&clock, time),
            move || listener.changed(EngineEvent::StorageChanged),
        );
        self.tasks.spawner().spawn(Box::pin(run));
    }

    /// Every minute, ten seconds after the start first: local rules over
    /// mail no new-mail event names, and rule changes that waited for a
    /// ManageSieve server, as the GTK app's timer does. A refusal is a
    /// notice, and a change that would replace the person's own script is
    /// asked about once a run for each account.
    pub(crate) fn start_rules_tick(&self) {
        let clock = OwnerClock {
            core: Rc::clone(&self.core),
            tasks: self.tasks.spawner(),
        };
        let core = Rc::clone(&self.core);
        let listener = Arc::clone(&self.listener);
        let mut asked = std::collections::HashSet::new();
        self.tasks.spawner().spawn(Box::pin(async move {
            let mut wait = std::time::Duration::from_secs(10);
            loop {
                mailrs_client::sending::Clock::sleep(&clock, wait).await;
                wait = std::time::Duration::from_secs(60);
                let Ok(accounts) = core.read(mailrs_store::accounts::list_accounts).await else {
                    continue;
                };
                let ticked = mailrs_client::rules::tick::tick(&*core, &accounts).await;
                for line in ticked.refused {
                    listener.changed(EngineEvent::Notice { line });
                }
                for (id, script) in ticked.would_replace {
                    let Some(account) = accounts.iter().find(|a| a.id == id) else {
                        continue;
                    };
                    if !asked.insert(id) {
                        continue;
                    }
                    let (heading, body) =
                        mailrs_client::rules::run::replace_question(account, &script);
                    listener.changed(EngineEvent::RulesWouldReplace {
                        account: id,
                        heading,
                        body,
                    });
                }
            }
        }));
    }

    /// Makes a named change, saves it, and carries out what it brings, as
    /// the GTK app's `change_settings` does: the calendar's words, the
    /// address books, the accounts' order. Swift hears `SettingsChanged`
    /// with the effects for the parts only it can do (the style, its
    /// windows), and `ContactsNeedPermission` for each account Google
    /// refused.
    pub(crate) fn change_settings(&self, change: mailrs_client::settings::Change) -> Effects {
        let outside = matches!(change, mailrs_client::settings::Change::McpServer(_));
        let effects = self.settings.change(change);
        if outside || effects.has(Effect::Tasks) {
            self.sync_outside();
        }
        let books = effects.address_books().clone();
        if effects.is_empty() && !books.read && books.forget.is_empty() {
            return effects;
        }
        let settings = self.settings.settings();
        if effects.has(Effect::Shortcuts) {
            mailrs_client::shortcuts::edit::apply(&settings);
        }
        if effects.has(Effect::Calendar) {
            mailrs_client::settings::carry::calendar_words(&settings);
        }
        if effects.has(Effect::Tasks) {
            if let Some(reminders) = self.task_reminders.borrow().clone() {
                reminders.set_enabled(settings.tasks_enabled);
                if !settings.tasks_enabled {
                    self.tasks
                        .spawner()
                        .spawn(Box::pin(async move { reminders.take_down().await }));
                }
            }
            self.listener.changed(EngineEvent::TasksChanged);
            self.spaces_changed();
            self.wake_reminders();
        }
        if effects.has(Effect::Bookings) {
            mailrs_client::booking_reader::apply(&settings, self.core.demo);
        }
        // Week start, clock, declined events and birthdays
        // change what an open calendar and the next-event card show, as
        // GTK's `preferences_changed` and `refresh_next_event` redraw.
        if effects.has(Effect::Calendar)
            || (effects.has(Effect::Contacts) && settings.show_contact_birthdays)
        {
            self.reload_calendars();
            self.refresh_next_event();
        }
        // An account's contacts turned on or off, or a birthday or photo
        // setting moved: an open Contacts reads the book and draws its
        // sidebar again.
        if effects.has(Effect::Contacts) {
            self.reload_contacts();
        }
        if effects.has(Effect::Accounts) {
            self.accounts_changed();
            self.listener.changed(EngineEvent::AccountsChanged);
        }
        // The language the person reads, or the model that translates,
        // changed: every open message offers its card again.
        // A band another window hid goes from the conversations open here.
        if effects.has(Effect::ListNotices) {
            for thread in self.open_threads() {
                thread.hidden_lists_changed();
            }
        }
        if effects.has(Effect::Translation) {
            for thread in self.open_threads() {
                thread.offer_translation_again();
            }
        }
        if !effects.is_empty() {
            self.listener.changed(EngineEvent::SettingsChanged {
                effects: effects.iter().map(EffectKind::from).collect(),
            });
        }
        if books.read || !books.forget.is_empty() {
            let (core, keeper) = (Rc::clone(&self.core), self.contacts_keeper());
            self.tasks.spawner().spawn(Box::pin(async move {
                let Ok(accounts) = core.read(mailrs_store::accounts::list_accounts).await else {
                    return;
                };
                let port = mailrs_client::settings::carry::CoreBooks(&core);
                mailrs_client::settings::carry::forgetting(&port, &accounts, &books).await;
                if books.read
                    && let Some(keeper) = keeper
                {
                    let on = mailrs_client::settings::carry::reading(&settings, &accounts);
                    keeper.read(&port, &on, true).await;
                }
            }));
        }
        effects
    }

    /// A copy, so a list may open or close another while it is told.
    pub(crate) fn open_lists(&self) -> Vec<Rc<OpenList>> {
        self.lists.borrow().values().cloned().collect()
    }

    pub(crate) fn open_threads(&self) -> Vec<Rc<OpenConversation>> {
        self.threads.borrow().values().cloned().collect()
    }
}

/// Starts a future among the owner's [`Tasks`].
#[derive(Clone)]
pub(crate) struct TaskSpawner(mpsc::UnboundedSender<Work>);

impl TaskSpawner {
    pub(crate) fn spawn(&self, work: Work) {
        // Refused only once the runner went with the owner.
        let _ = self.0.unbounded_send(work);
    }
}

/// Futures started on the owner that nobody waits for, such as a list's
/// next page. One long job, started with the owner, runs them all.
pub(crate) struct Tasks {
    queue: mpsc::UnboundedSender<Work>,
    runner: RefCell<Option<mpsc::UnboundedReceiver<Work>>>,
}

impl Tasks {
    fn new() -> Tasks {
        let (queue, runner) = mpsc::unbounded();
        Tasks {
            queue,
            runner: RefCell::new(Some(runner)),
        }
    }

    /// Starts futures here from anything that keeps the returned handle.
    pub(crate) fn spawner(&self) -> TaskSpawner {
        TaskSpawner(self.queue.clone())
    }

    /// Runs every future spawned here, for as long as the owner runs it.
    /// Only the first call gets the queue; a second runs nothing.
    pub(crate) fn run(&self) -> LocalBoxFuture<'static, ()> {
        let Some(mut queue) = self.runner.borrow_mut().take() else {
            return Box::pin(async {});
        };
        let mut running = FuturesUnordered::<Work>::new();
        Box::pin(futures::future::poll_fn(move |cx| {
            while let Poll::Ready(Some(work)) = queue.poll_next_unpin(cx) {
                running.push(work);
            }
            // Ready(None) once every future ended; the queue's waker
            // brings the next one.
            while let Poll::Ready(Some(())) = running.poll_next_unpin(cx) {}
            Poll::Pending
        }))
    }
}

/// One call's work, made on the owner from what it keeps there.
pub(crate) type Command = Box<dyn FnOnce(Rc<Owned>) -> LocalBoxFuture<'static, ()> + Send>;

pub(crate) struct Owner {
    /// An async channel rather than `std::sync::mpsc`: the owner thread
    /// waits for the next command on the same executor that runs the jobs
    /// before it, which a blocking receive would stop.
    commands: Mutex<Option<async_channel::Sender<Command>>>,
    thread: Mutex<Option<JoinHandle<()>>>,
    /// What the settings said about the menu bar icon as the core opened.
    pub(crate) menu_bar_icon: bool,
}

/// Closes `gone` as the owner's thread ends. After a panic the commands
/// still in the queue would otherwise keep their callers waiting for ever:
/// the queue lives as long as the handle that sends to it.
struct Ending(async_channel::Receiver<()>);

impl Drop for Ending {
    fn drop(&mut self) {
        self.0.close();
    }
}

impl Owner {
    /// Starts a thread, opens the core there and serves commands until
    /// they stop. `serve` runs beside the commands, on the same executor,
    /// for as long as the owner does.
    ///
    /// The executor is `futures`' `LocalPool`, not tokio's `LocalSet`:
    /// `Core` runs its own tokio runtime and blocks on it while opening
    /// and in some calls, which panics inside another tokio context. A
    /// `LocalPool` gives the thread what GTK's main loop gives the app's
    /// main thread, local futures with no runtime around them.
    ///
    /// `gone` closes when the thread ends, however it ends.
    pub(crate) fn own_thread(
        demo: bool,
        listener: Arc<dyn EngineListener>,
        gone: async_channel::Receiver<()>,
    ) -> Result<Owner, FfiError> {
        let (commands, inbox) = async_channel::unbounded::<Command>();
        let (opened, open) = std::sync::mpsc::sync_channel::<Result<bool, FfiError>>(1);
        let ending = Ending(gone);
        let thread = std::thread::Builder::new()
            .name("penguin-mail-core".into())
            // The size of a main thread's stack, which the GTK app runs
            // `Core` on.
            .stack_size(mailrs_sync::WORKER_STACK)
            .spawn(move || {
                if !demo && let Some(reason) = kept_shut(&Settings::path_for(None)) {
                    let _ = opened.send(Err(FfiError::Failed { reason }));
                    return;
                }
                // Before any executor: opening blocks on the core's own
                // runtime.
                let core = match Core::open(demo) {
                    Ok(core) => core,
                    Err(err) => {
                        let _ = opened.send(Err(FfiError::failed(err)));
                        return;
                    }
                };
                let settings = SettingsFile::open(Settings::path_for(core.demo_folder()));
                let _ = opened.send(Ok(settings.settings().menu_bar_icon));
                // The files a crash left behind. The demo shares the cache
                // folder with the real app, which may have a program at
                // work on one.
                if !demo {
                    use mailrs_client::message_actions::{folder, sweep};
                    sweep(&folder());
                }
                let owned = Rc::new(Owned::new(core, Rc::new(settings), Arc::clone(&listener)));
                owned.flow.desk().bind(&owned);
                owned.composing.belong_to(&owned);
                let mut pool = LocalPool::new();
                // Declared after the core, so a panic ends the calls before
                // the core comes down, which may take a while.
                let _ending = ending;
                let spawner = pool.spawner();
                let _ = spawner.spawn_local(events::everything(Rc::clone(&owned), listener));
                let _ = spawner.spawn_local(owned.tasks.run());
                owned.sending.start_scheduler();
                owned.start_storage_checks();
                owned.start_rules_tick();
                owned.start_calendars();
                owned.start_contacts();
                owned.start_unread();
                owned.start_update_checks();
                owned.start_outside();
                owned.carry_saved_settings();
                pool.run_until(async {
                    while let Ok(command) = inbox.recv().await {
                        let _ = spawner.spawn_local(command(Rc::clone(&owned)));
                    }
                });
                // A message still inside its Undo delay goes now, or waits
                // in the outbox for the next start, as the GTK app's Quit
                // sends it rather than drop it.
                pool.run_until(owned.sending.flush_for_quit());
                // A change made just before quitting reaches the disk, as
                // the GTK app's quit waits for its saver.
                owned.settings.flush();
                // The assistants answer No to every open card and end the
                // turn they run, and the MCP servers this process started
                // stop, since nothing else would stop a stdio server. The
                // turn's own future is dropped below, never awaited: a model
                // that never answers must not hold the quit.
                for open in owned.assistants.borrow().values() {
                    open.close_for_quit();
                }
                mailrs_client::assistant::sources::mcp::registry().stop_all();
                // The jobs still running go first, so their callers hear
                // Closed, and the core, its folder and its sync lock go
                // after them, before `close` returns.
                drop(pool);
                drop(owned);
            })
            .map_err(FfiError::failed)?;
        match open.recv() {
            Ok(Ok(menu_bar_icon)) => Ok(Owner {
                menu_bar_icon,
                commands: Mutex::new(Some(commands)),
                thread: Mutex::new(Some(thread)),
            }),
            Ok(Err(err)) => {
                let _ = thread.join();
                Err(err)
            }
            Err(_) => {
                let _ = thread.join();
                Err(FfiError::Failed {
                    reason: "the mail core's thread stopped while opening".into(),
                })
            }
        }
    }

    /// Hands `command` to the owner. Closed once the owner stopped taking
    /// commands.
    pub(crate) fn send(&self, command: Command) -> Result<(), FfiError> {
        lock(&self.commands)
            .as_ref()
            .ok_or(FfiError::Closed)?
            .try_send(command)
            .map_err(|_| FfiError::Closed)
    }

    /// Lets the core go: the thread stops taking commands, drops what
    /// still runs and the core, and ends. This waits for it unless it runs
    /// on that thread, as from a listener.
    pub(crate) fn stop(&self) {
        drop(lock(&self.commands).take());
        let Some(thread) = lock(&self.thread).take() else {
            return;
        };
        if thread.thread().id() != std::thread::current().id() {
            let _ = thread.join();
        }
    }
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Why this app does not open the mail when Penguin Mail has a lock beside
/// `settings`: it shares the mail and has no way to ask for the password.
fn kept_shut(settings: &std::path::Path) -> Option<String> {
    use mailrs_client::lock;
    match lock::load(&settings.with_file_name(lock::FILE)) {
        lock::State::Off => None,
        lock::State::On(_) | lock::State::Broken(_) => Some(gettext(
            "Penguin Mail is locked with a password, and this app cannot ask for it. To use this app, turn the lock off in Penguin Mail, in Preferences, under Privacy.",
        )),
    }
}

#[cfg(test)]
mod tests {
    use mailrs_client::settings::Change;

    use super::{Preferences, SettingsFile};

    #[test]
    fn a_locked_penguin_mail_is_not_opened_here() {
        let folder = tempfile::tempdir().unwrap();
        let settings = folder.path().join("settings.toml");
        assert_eq!(super::kept_shut(&settings), None);
        let path = folder.path().join(mailrs_client::lock::FILE);
        let (lock, _) = mailrs_client::lock::Lock::new("a password");
        lock.save(&path).unwrap();
        assert!(super::kept_shut(&settings).is_some());
        // A file that does not read keeps the mail shut, as in Penguin Mail.
        std::fs::write(&path, "{").unwrap();
        assert!(super::kept_shut(&settings).is_some());
    }

    #[test]
    fn a_change_survives_the_accounts_being_read_again_before_it_is_saved() {
        let folder = tempfile::tempdir().unwrap();
        let file = SettingsFile::open(folder.path().join("settings.toml"));
        for round in 0..40 {
            let on = round % 2 == 0;
            file.change(Change::Threading(on));
            // `accounts_changed` reads the file again at once, usually
            // before the saver thread has written it.
            file.changed();
            assert_eq!(file.settings().threading, on, "round {round}");
        }
    }

    #[test]
    fn flushing_puts_the_last_change_on_the_disk() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("settings.toml");
        let file = SettingsFile::open(path.clone());
        file.change(Change::Threading(false));
        file.flush();
        assert!(!mailrs_client::settings::Settings::load(&path).threading);
    }

    #[test]
    fn a_file_that_did_not_parse_is_told_once() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("settings.toml");
        std::fs::write(&path, "threading = [not toml").unwrap();
        let file = SettingsFile::open(path.clone());
        let aside = file.take_broken().expect("the window hears where it went");
        assert!(aside.exists(), "the old file is kept");
        assert_eq!(file.take_broken(), None, "and hears it only once");
        let clean = SettingsFile::open(folder.path().join("other.toml"));
        assert_eq!(clean.take_broken(), None, "a missing file is no news");
    }
}
