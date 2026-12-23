//! Looking for a newer release of the Mac app, for Swift. The rules are
//! `mailrs_client::update`, which the GTK app follows too. This copy only
//! says that a release is out and where its page is; it installs nothing.

use std::cell::{OnceCell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use futures::future::LocalBoxFuture;
use mailrs_client::about::REPOSITORY;
use mailrs_client::sending::Clock;
use mailrs_client::settings::Change;
use mailrs_client::update::mac::{self, Copy};
use mailrs_client::update::version::Version;
use mailrs_client::update::{self, State, github};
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

/// A release that is out.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct UpdateOfferData {
    /// "Penguin Mail 1.2.0 is available".
    pub title: String,
    /// The release's page on GitHub.
    pub page: String,
}

/// Where the check for a newer release stands.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct UpdateStatusData {
    /// False for the demo, a build tree and a copy Homebrew updates, which
    /// offer no check.
    pub can_check: bool,
    pub checking: bool,
    /// What the About window says of it, when there is something to say.
    pub line: Option<String>,
    pub offer: Option<UpdateOfferData>,
}

/// The owner's side of the check.
pub(crate) struct Updates {
    copy: Copy,
    client: OnceCell<github::Client>,
    state: RefCell<State>,
}

impl Updates {
    pub(crate) fn new(demo: bool) -> Updates {
        Updates {
            copy: match demo {
                true => Copy::Build,
                false => mac::this_copy(),
            },
            client: OnceCell::new(),
            state: RefCell::new(State::Idle),
        }
    }

    pub(crate) fn can_check(&self) -> bool {
        self.copy == Copy::Zip
    }

    /// The version of the release that is out.
    pub(crate) fn offered(&self) -> Option<String> {
        match &*self.state.borrow() {
            State::Available(release) => Some(release.version.to_string()),
            _ => None,
        }
    }

    fn status(&self) -> UpdateStatusData {
        let state = self.state.borrow();
        let offer = match &*state {
            State::Available(release) => Some(UpdateOfferData {
                title: update::available_line(release.version),
                // Built here rather than taken from the answer, so what
                // opens is the project's own page.
                page: format!("{REPOSITORY}/releases/tag/v{}", release.version),
            }),
            _ => None,
        };
        let line = match (self.copy, &*state) {
            (Copy::Homebrew, _) => Some(gettext("Homebrew updates this copy")),
            (Copy::Build, _) => None,
            (Copy::Zip, State::Checking) => Some(gettext("Checking for Updates…")),
            (Copy::Zip, State::Current) => Some(gettext("Penguin Mail is up to date")),
            (Copy::Zip, State::Unreachable) => {
                Some(gettext("Could not reach GitHub to check for updates"))
            }
            (Copy::Zip, _) => None,
        };
        UpdateStatusData {
            can_check: self.can_check(),
            checking: *state == State::Checking,
            line,
            offer,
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
        let client = self.updates.client.get_or_init(github::client).clone();
        let running = Version::running();
        let found = self
            .core
            .call(async move { mac::newer(&client, running).await })
            .await;
        // A check the person asked for meanwhile has the say.
        if !asked && *self.updates.state.borrow() == State::Checking {
            return None;
        }
        let announced = self.settings.settings().announced_update;
        let done = update::checked(found, asked, before, announced.as_deref(), running);
        let tells = done.announce.filter(|_| !asked);
        if let Some(version) = done.announce {
            self.change_settings(Change::UpdateAnnounced(version.to_string()));
        }
        self.set_update(done.state);
        if tells.is_some()
            && let Some(offer) = self.updates.status().offer
        {
            self.listener.changed(EngineEvent::UpdateFound {
                title: offer.title,
                body: gettext("Get it from its page on GitHub."),
                page: offer.page,
            });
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
