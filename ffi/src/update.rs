//! Looking for a newer release of the Mac app and putting it in, for Swift.
//! The rules are `mailrs_client::update`, which the GTK app follows too,
//! and the install is `mailrs_client::update::mac_install`.

use std::cell::{OnceCell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use futures::future::LocalBoxFuture;
use mailrs_client::about::REPOSITORY;
use mailrs_client::sending::Clock;
use mailrs_client::settings::Change;
use mailrs_client::update::mac::{self, Copy};
use mailrs_client::update::mac_install::Site;
use mailrs_client::update::version::Version;
use mailrs_client::update::{self, Blockers, Restart, State, Step, github};
use mailrs_domain::translate::gettext;

use crate::events::EngineEvent;
use crate::listing::OwnerClock;
use crate::owner::Owned;
use crate::{FfiError, PenguinMail};

/// The first timed check waits for the app to settle after it starts, and
/// the timer then looks at the clock each hour. The check itself runs once
/// a day.
const FIRST_CHECK: Duration = Duration::from_secs(5 * 60);
const TICK: Duration = Duration::from_secs(60 * 60);

/// How long the app is up before its predecessor goes: long enough for the
/// first window to draw.
const SETTLED: Duration = Duration::from_secs(10);

/// What a button about the update does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum UpdateStep {
    Check,
    Install,
    Restart,
}

/// A button or a menu entry, greyed out without a step.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct UpdateButtonData {
    pub title: String,
    pub step: Option<UpdateStep>,
    /// The one most people want to press now.
    pub suggested: bool,
}

/// Where the check for a newer release and its install stand.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct UpdateStatusData {
    /// The app menu's entry.
    pub menu: UpdateButtonData,
    /// The About window's button. None for the demo, a build tree and a
    /// copy Homebrew updates, which offer no check.
    pub button: Option<UpdateButtonData>,
    /// A check or an install is running.
    pub busy: bool,
    /// What the About window says of it, when there is something to say.
    pub line: Option<String>,
    /// Why an install did not work.
    pub detail: Option<String>,
    /// The release's page on GitHub, once one is out.
    pub page: Option<String>,
}

/// Whether the app may restart into the new version now.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum UpdateRestart {
    Now,
    /// Something finishes on its own, such as a message inside its Undo
    /// Send delay: ask again in `seconds`, and say `line` meanwhile.
    Later { seconds: u32, line: String },
    /// The person has something open that a restart would lose.
    Ask { line: String },
    /// No update waits for a restart.
    Nothing,
}

/// The owner's side of the check.
pub(crate) struct Updates {
    copy: Copy,
    client: OnceCell<github::Client>,
    state: RefCell<State>,
    /// Why the last install did not work, when more than that is known.
    problem: RefCell<Option<String>>,
    /// The page of the last release found.
    page: RefCell<Option<String>>,
    /// The delete of the last update's files, while it may still run.
    clearing: RefCell<Option<tokio::task::JoinHandle<()>>>,
}

/// How long a restart waits for sync or Undo Send before it looks again,
/// as in the GTK app.
const RETRY_RESTART: u32 = 10;

impl Updates {
    pub(crate) fn new(demo: bool) -> Updates {
        // As in the GTK app, a demo pointed at a test release server looks
        // for releases, so the update can be tried without an account.
        let build = demo && std::env::var_os("PENGUIN_MAIL_RELEASES_URL").is_none();
        Updates {
            copy: match build {
                true => Copy::Build,
                false => mac::this_copy(),
            },
            client: OnceCell::new(),
            state: RefCell::new(State::Idle),
            problem: RefCell::new(None),
            page: RefCell::new(None),
            clearing: RefCell::new(None),
        }
    }

    pub(crate) fn can_check(&self) -> bool {
        self.copy == Copy::Zip
    }

    /// Whether the menu bar icon's menu offers a check: not over an install.
    pub(crate) fn offers_check(&self) -> bool {
        self.can_check() && !self.state.borrow().installing()
    }

    /// The version of the release that is out.
    pub(crate) fn offered(&self) -> Option<String> {
        match &*self.state.borrow() {
            State::Available(release) => Some(release.version.to_string()),
            _ => None,
        }
    }

    fn client(&self) -> github::Client {
        self.client.get_or_init(github::client).clone()
    }

    fn status(&self) -> UpdateStatusData {
        let state = self.state.borrow();
        let step = |step| match step {
            Step::Install => UpdateStep::Install,
            Step::Restart => UpdateStep::Restart,
            // The reason stands in the About window, so there is no log to
            // open: another check offers the release again.
            Step::Check | Step::Log => UpdateStep::Check,
        };
        let failed = matches!(*state, State::Failed { .. });
        let check = update::about(&State::Idle);
        let about = update::about(&state);
        let (menu, menu_step) = match failed {
            true => update::menu(&State::Idle),
            false => update::menu(&state),
        };
        let line = match (self.copy, &*state) {
            (Copy::Homebrew, _) => Some(gettext("Homebrew updates this copy")),
            (Copy::Build, _) => None,
            // It is checked and waits beside the app until the restart.
            (Copy::Zip, State::Installed(_)) => Some(gettext("Restart to finish updating")),
            (Copy::Zip, _) => about.line,
        };
        UpdateStatusData {
            menu: UpdateButtonData {
                title: menu,
                step: menu_step.map(step).filter(|_| self.can_check()),
                suggested: false,
            },
            button: self.can_check().then(|| UpdateButtonData {
                title: if failed { check.label } else { about.label },
                step: about.step.map(step),
                suggested: about.suggested,
            }),
            busy: about.busy,
            line,
            detail: self.problem.borrow().clone().filter(|_| failed),
            page: self.page.borrow().clone(),
        }
    }
}

impl Owned {
    /// Starts the daily check, for a copy that has releases to follow.
    pub(crate) fn start_update_checks(self: &Rc<Self>) {
        if !self.updates.can_check() {
            return;
        }
        let clock = OwnerClock {
            core: Rc::clone(&self.core),
            tasks: self.tasks.spawner(),
        };
        self.clear_last_update(&clock);
        let weak = Rc::downgrade(self);
        self.tasks.spawner().spawn(Box::pin(async move {
            Clock::sleep(&clock, FIRST_CHECK).await;
            while let Some(owned) = weak.upgrade() {
                owned.check_for_updates(false).await;
                drop(owned);
                Clock::sleep(&clock, TICK).await;
            }
        }));
    }

    /// Says so when the last update did not go in, and once the app has been
    /// up a while takes away what that update left beside it. A new version
    /// that ends before then has its predecessor put back.
    fn clear_last_update(self: &Rc<Self>, clock: &OwnerClock) {
        let Some(site) = Site::of_this_copy() else {
            return;
        };
        let failed = site.failed();
        if let Some(version) = failed {
            tracing::warn!(%version, "the update did not go in");
            let why = gettext("The new version could not take over, so this one stays.");
            self.update_failed(version, why);
        }
        let (weak, up) = (Rc::downgrade(self), Clock::sleep(clock, SETTLED));
        self.tasks.spawner().spawn(Box::pin(async move {
            up.await;
            let Some(owned) = weak.upgrade() else { return };
            if let Some(version) = failed {
                // Going back leaves the store as the newer version left it.
                let newer = owned.core.read(mailrs_store::from_newer).await;
                let line = match newer {
                    Ok(true) => update::failed_on_newer_store_line(version),
                    _ => update::failed_line(version),
                };
                owned.listener.changed(EngineEvent::Notice { line });
            }
            // An install begun meanwhile took it away already.
            if !owned.updates.state.borrow().installing() {
                let clearing = owned.core.runtime().spawn_blocking(move || site.clear());
                owned.updates.clearing.replace(Some(clearing));
            }
        }));
    }

    /// The app is about to quit the way the person asked, which is no sign
    /// that a new version failed.
    pub(crate) async fn update_quits(&self) {
        if !self.updates.can_check() {
            return;
        }
        if let Some(site) = Site::of_this_copy() {
            let quits = self.core.runtime().spawn_blocking(move || site.quits());
            let _ = quits.await;
        }
    }

    fn update_failed(&self, version: Version, why: String) {
        self.updates.problem.replace(Some(why));
        self.set_update(State::Failed {
            version,
            log: PathBuf::new(),
        });
    }

    /// Downloads the release that is out and checks it. The app changes
    /// only when it restarts.
    async fn install_update(&self) {
        let State::Available(release) = self.updates.state.borrow().clone() else {
            return;
        };
        let Some(site) = Site::of_this_copy() else {
            return;
        };
        let version = release.version;
        self.set_update(State::Installing(version));
        // Both work on the folder beside the app.
        let clearing = self.updates.clearing.take();
        if let Some(clearing) = clearing {
            let _ = clearing.await;
        }
        let client = self.updates.client();
        let done = self
            .core
            .call(async move { anyhow::Ok(site.prepare(&client, &release).await) })
            .await;
        match done.map_err(|err| err.to_string()).flatten() {
            Ok(()) => {
                tracing::info!(%version, "the update waits for a restart");
                self.set_update(State::Installed(version));
            }
            Err(why) => {
                tracing::warn!(%version, reason = %why, "the update failed");
                self.update_failed(version, why);
            }
        }
    }

    fn update_restart(&self, form_open: bool) -> UpdateRestart {
        if !matches!(*self.updates.state.borrow(), State::Installed(_)) {
            return UpdateRestart::Nothing;
        }
        let blockers = Blockers {
            syncing: self.core.busy(),
            sending: self.sending.holding() > 0,
            // The quit itself keeps every composer's words, so only a form
            // that has no draft stands in the way.
            composing: form_open,
        };
        match update::when_to_restart(blockers) {
            Restart::Now => UpdateRestart::Now,
            Restart::Later => UpdateRestart::Later {
                seconds: RETRY_RESTART,
                line: gettext("Penguin Mail restarts once your mail is sent"),
            },
            Restart::Ask => UpdateRestart::Ask {
                line: gettext("Finish or close the open form first, then restart"),
            },
        }
    }

    fn set_update(&self, state: State) {
        self.updates.state.replace(state);
        self.listener.changed(EngineEvent::UpdateChanged);
    }

    /// Asks GitHub for a newer release, and gives the answer to say when
    /// the person asked and there is none.
    async fn check_for_updates(&self, asked: bool) -> Option<String> {
        if !self.updates.can_check() {
            return None;
        }
        let settings = self.settings.settings();
        let now = mailrs_sync::now_millis() / 1000;
        let before = self.updates.state.borrow().clone();
        // A second press while one is on its way waits for that one.
        if before == State::Checking {
            return None;
        }
        let (on, last) = (settings.check_for_updates, settings.last_update_check);
        if !update::may_check(&before, asked, on, last, now) {
            return None;
        }
        self.change_settings(Change::UpdateChecked(now));
        if asked {
            self.set_update(State::Checking);
        }
        let client = self.updates.client();
        let running = Version::running();
        let found = self
            .core
            .call(async move { mac::newer(&client, running).await })
            .await;
        // Install may have been pressed while GitHub answered, and a check the
        // person asked for meanwhile has the say.
        let now = self.updates.state.borrow().clone();
        if update::overtaken(&now, asked) {
            return None;
        }
        let announced = self.settings.settings().announced_update;
        let done = update::checked(found, asked, before, announced.as_deref(), running);
        let tells = done.announce.filter(|_| !asked);
        if let Some(version) = done.announce {
            self.change_settings(Change::UpdateAnnounced(version.to_string()));
        }
        let moved = matches!(done.state, State::Moved(_));
        if let State::Available(release) | State::Moved(release) = &done.state {
            // Built here rather than taken from the answer, so what opens
            // is the project's own page.
            let page = format!("{REPOSITORY}/releases/tag/v{}", release.version);
            self.updates.page.replace(Some(page));
        }
        self.set_update(done.state);
        if let Some(version) = tells {
            let (title, body) = match moved {
                true => (
                    update::moved_title(),
                    gettext("Click to see how to get Penguin Mail."),
                ),
                false => (
                    update::available_line(version),
                    gettext("Click to see it and install it."),
                ),
            };
            self.listener.changed(EngineEvent::UpdateFound { title, body });
        }
        done.answer
    }
}

#[uniffi::export]
impl PenguinMail {
    /// Where the check for a newer release stands, read again after
    /// `UpdateChanged`.
    pub async fn update_status(&self) -> Result<UpdateStatusData, FfiError> {
        self.run(|owned| Box::pin(async move { owned.updates.status() }))
            .await
    }

    /// Downloads and checks the release that is out, and answers when that
    /// is over. `update_status` says how it went.
    pub async fn install_update(&self) -> Result<(), FfiError> {
        self.run(|owned| -> LocalBoxFuture<'static, ()> {
            Box::pin(async move { owned.install_update().await })
        })
        .await
    }

    /// Whether the app may quit now to restart into the update. `form_open`
    /// says a sheet is up in one of the windows.
    pub async fn update_restart(&self, form_open: bool) -> Result<UpdateRestart, FfiError> {
        self.run(move |owned| Box::pin(async move { owned.update_restart(form_open) }))
            .await
    }

    /// Check for Updates. Gives the words to say when nothing newer is out
    /// or GitHub did not answer; a release that is out is in
    /// `update_status`.
    pub async fn check_for_updates(&self) -> Result<Option<String>, FfiError> {
        self.run(|owned| -> LocalBoxFuture<'static, Option<String>> {
            Box::pin(async move { owned.check_for_updates(true).await })
        })
        .await
    }
}

/// The last thing an app that restarts into an update does, once its core
/// is closed: puts the new app in its place and leaves a script that opens
/// it with `arguments` after this process ends. When the new app cannot go
/// in, the same script opens this one again, which then says so. False when
/// nothing will open the app.
#[uniffi::export]
pub fn finish_update(arguments: Vec<String>) -> bool {
    let Some(site) = Site::of_this_copy() else {
        return false;
    };
    if let Err(err) = site.swap() {
        tracing::warn!(error = %err, "the update could not go in");
    }
    let started = site.reopen(std::process::id(), &arguments);
    if let Err(err) = &started {
        tracing::warn!(error = %err, "nothing will open the app again");
    }
    started.is_ok()
}

/// The start failure page's button that puts back the version the last
/// update replaced, while that version waits beside this app: a new version
/// that runs but cannot open its store is not rolled back by itself. None
/// when nothing waits.
#[uniffi::export]
pub fn go_back_button() -> Option<String> {
    Site::of_this_copy()?.previous().map(update::go_back_words)
}

/// Puts the version the last update replaced back in this app's place, in
/// one step, and leaves a script that opens it with `arguments` once this
/// process ends. False when the app in place did not change.
#[uniffi::export]
pub fn go_back_to_previous(arguments: Vec<String>) -> bool {
    let Some(site) = Site::of_this_copy() else {
        return false;
    };
    if let Err(err) = site.go_back() {
        tracing::warn!(error = %err, "could not go back to the earlier version");
        return false;
    }
    if let Err(err) = site.reopen(std::process::id(), &arguments) {
        tracing::warn!(error = %err, "nothing will open the earlier version");
    }
    true
}

/// `--put-back APP`, which the script that watches a new version asks of
/// this older one's program when the new one did not come up: this app,
/// waiting beside APP, takes its place again in one step.
#[uniffi::export]
pub fn put_back_update(app: String) -> bool {
    let Some(site) = Site::named(std::path::Path::new(&app)) else {
        return false;
    };
    match site.go_back() {
        Ok(()) => true,
        Err(err) => {
            tracing::warn!(error = %err, "could not put the earlier version back");
            false
        }
    }
}
