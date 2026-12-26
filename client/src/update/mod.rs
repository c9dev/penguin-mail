//! Finding a newer release: where an update stands, when a check runs and
//! what it came to. The GTK app installs one in `app/src/update/`, the Mac
//! app in [`mac_install`].

pub mod edition;
pub mod github;
pub mod mac;
pub mod mac_install;
pub mod signature;
pub mod version;

use std::path::PathBuf;

use mailrs_domain::translate::{fill, gettext};

use version::{Method, Release, Version};

/// Where an update stands. The window's banner and the tray read it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    Idle,
    /// A check the person asked for is on its way.
    Checking,
    /// The last check found nothing newer than this copy.
    Current,
    /// The last check the person asked for could not reach GitHub.
    Unreachable,
    Available(Release),
    /// The Mac preview's time is over: this release holds the app under its
    /// main name, which the preview does not install itself.
    Moved(Release),
    Installing(Version),
    /// Installed, and waiting for the app to restart into it.
    Installed(Version),
    Failed {
        version: Version,
        log: PathBuf,
    },
}

impl State {
    /// An install is under way or done and waits for the restart.
    pub fn installing(&self) -> bool {
        matches!(self, State::Installing(_) | State::Installed(_))
    }
}

/// A release that has something for this copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    Newer(Release),
    /// See [`State::Moved`].
    Moved(Release),
}

/// Whether `release` is something to offer this copy: newer than it, with
/// the files its way of updating needs.
pub fn worth_offering(release: &Release, running: Version, method: &Method) -> bool {
    release.version > running && version::pick(release, method).is_some()
}

/// What keeps an installed update from restarting the app this moment.
#[derive(Debug, Clone, Copy)]
pub struct Blockers {
    pub syncing: bool,
    /// A message is inside its Undo Send delay.
    pub sending: bool,
    pub composing: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Restart {
    Now,
    /// Try again shortly: the work in the way finishes on its own.
    Later,
    /// Leave it to the person. Drafts save only when they ask, so restarting
    /// under an open composer would lose what they wrote.
    Ask,
}

pub fn when_to_restart(blockers: Blockers) -> Restart {
    if blockers.composing {
        Restart::Ask
    } else if blockers.syncing || blockers.sending {
        Restart::Later
    } else {
        Restart::Now
    }
}

const DAY: i64 = 86_400;

/// Whether a timed check should run. The app restarts itself whenever its
/// window has been closed a while, so a check on every start would ask
/// GitHub many times a day.
pub fn due(last: Option<i64>, now: i64) -> bool {
    last.is_none_or(|last| now - last >= DAY)
}

/// Whether a check runs at `now`. One the person asked for always does; a
/// timed one runs once a day, while the setting `on` allows it. Neither runs
/// over an install.
pub fn may_check(state: &State, asked: bool, on: bool, last: Option<i64>, now: i64) -> bool {
    !state.installing() && (asked || (on && due(last, now)))
}

/// Whether the answer to a check comes too late to count, with things at
/// `state` by now: an install began, or the person asked for a check of
/// their own while a timed one ran.
pub fn overtaken(state: &State, asked: bool) -> bool {
    state.installing() || (!asked && *state == State::Checking)
}

/// What a finished check leaves behind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checked {
    pub state: State,
    /// Tell the person about this release: they asked, or have not heard of
    /// it before.
    pub announce: Option<Version>,
    /// The answer to a check the person asked for that found nothing.
    pub answer: Option<String>,
}

/// Reads what a check found: a release this copy can use, or none, or no
/// answer. `before` is where things stood, and `announced` the version the
/// person was last told of.
pub fn checked(
    found: anyhow::Result<Option<Found>>,
    asked: bool,
    before: State,
    announced: Option<&str>,
    running: Version,
) -> Checked {
    match found {
        Ok(Some(found)) => {
            let (version, state) = match found {
                Found::Newer(release) => (release.version, State::Available(release)),
                Found::Moved(release) => (release.version, State::Moved(release)),
            };
            let new = announced != Some(version.to_string().as_str());
            Checked {
                announce: (new || asked).then_some(version),
                state,
                answer: None,
            }
        }
        Ok(None) => Checked {
            state: State::Current,
            announce: None,
            answer: asked.then(|| {
                fill(
                    &gettext("Penguin Mail {version} is up to date"),
                    &[("version", &running.to_string())],
                )
            }),
        },
        Err(err) => {
            tracing::info!(error = %err, "could not check for updates");
            Checked {
                // A check nobody asked for fails quietly and leaves whatever
                // was offered before on offer.
                state: if asked { State::Unreachable } else { before },
                announce: None,
                answer: asked.then(|| gettext("Could not reach GitHub to check for updates")),
            }
        }
    }
}

/// What a button about the update does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Check,
    Install,
    Restart,
    /// Opens the log of an install that failed.
    Log,
}

/// The main menu's entry for `state`. No step greys it out, which is right
/// while a check or an install is running.
pub fn menu(state: &State) -> (String, Option<Step>) {
    match state {
        State::Available(release) => (
            with_version(&gettext("Install Update {version}"), release.version),
            Some(Step::Install),
        ),
        State::Installing(_) => (gettext("Installing Update…"), None),
        State::Installed(_) => (gettext("Restart to Update"), Some(Step::Restart)),
        State::Failed { .. } => (gettext("Show Update Log"), Some(Step::Log)),
        State::Checking => (gettext("Checking for Updates…"), None),
        State::Idle | State::Current | State::Unreachable | State::Moved(_) => {
            (gettext("Check for Updates"), Some(Step::Check))
        }
    }
}

/// The About window's button and the line beside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct About {
    pub label: String,
    pub step: Option<Step>,
    /// A check or an install is running.
    pub busy: bool,
    /// The button is what most people want to press now.
    pub suggested: bool,
    pub line: Option<String>,
}

/// How the About window shows `state`.
pub fn about(state: &State) -> About {
    let check = |line| (gettext("Check for Updates"), Some(Step::Check), line);
    let (label, step, line) = match state {
        State::Idle => check(None),
        State::Checking => (gettext("Checking…"), None, None),
        State::Current => check(Some(gettext("Penguin Mail is up to date"))),
        State::Unreachable => check(Some(gettext(
            "Could not reach GitHub. Check your connection and try again.",
        ))),
        State::Available(release) => (
            with_version(&gettext("Install {version}"), release.version),
            Some(Step::Install),
            Some(with_version(
                &gettext("Version {version} is available"),
                release.version,
            )),
        ),
        State::Moved(release) => check(Some(moved_line(release.version))),
        State::Installing(version) => (
            gettext("Installing…"),
            None,
            Some(with_version(
                &gettext("Installing version {version}"),
                *version,
            )),
        ),
        State::Installed(version) => (
            gettext("Restart to Update"),
            Some(Step::Restart),
            Some(with_version(
                &gettext("Version {version} is installed"),
                *version,
            )),
        ),
        State::Failed { version, .. } => (
            gettext("Show Log"),
            Some(Step::Log),
            Some(failed_line(*version)),
        ),
    };
    About {
        label,
        step,
        busy: matches!(state, State::Checking | State::Installing(_)),
        suggested: matches!(step, Some(Step::Install | Step::Restart)),
        line,
    }
}

fn with_version(words: &str, version: Version) -> String {
    fill(words, &[("version", &version.to_string())])
}

/// The line that says an install did not work.
pub fn failed_line(version: Version) -> String {
    with_version(&gettext("The update to {version} failed"), version)
}

/// The line after an update that failed once it had changed how the mail
/// is stored: this older version opens the store, but what the new one
/// added may not show.
pub fn failed_on_newer_store_line(version: Version) -> String {
    with_version(
        &gettext(
            "The update to {version} failed after it had changed how your mail is stored. \
             Some of what it saved may not show until {version} is installed again.",
        ),
        version,
    )
}

/// The start failure page's button that puts back the version an update
/// just replaced.
pub fn go_back_words(version: Version) -> String {
    with_version(&gettext("Go Back to {version}"), version)
}

/// The line that says a release is out.
pub fn available_line(version: Version) -> String {
    with_version(&gettext("Penguin Mail {version} is available"), version)
}

/// The title of the notification that says the preview's time is over.
pub fn moved_title() -> String {
    gettext("The preview has ended")
}

/// What the About window says then, over the link to the release's page.
pub fn moved_line(version: Version) -> String {
    with_version(
        &gettext(
            "The preview has ended: this app is now Penguin Mail. Download version {version} \
             from the release page. Your mail and settings stay.",
        ),
        version,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn version(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    #[test]
    fn an_open_composer_asks_and_busy_work_waits() {
        let b = |syncing, sending, composing| Blockers {
            syncing,
            sending,
            composing,
        };
        assert_eq!(when_to_restart(b(false, false, false)), Restart::Now);
        assert_eq!(when_to_restart(b(true, false, false)), Restart::Later);
        assert_eq!(when_to_restart(b(false, true, false)), Restart::Later);
        assert_eq!(when_to_restart(b(true, true, true)), Restart::Ask);
    }

    #[test]
    fn a_release_without_this_installs_files_is_not_offered() {
        let release = |assets: &[&str]| Release {
            version: version("0.2.0"),
            page: String::new(),
            assets: assets
                .iter()
                .map(|name| version::Asset {
                    name: (*name).into(),
                    url: String::new(),
                    api: None,
                    size: None,
                })
                .collect(),
        };
        let method = Method::Deb;
        let files = [
            format!(
                "penguin-mail_0.2.0_{}.deb",
                if cfg!(target_arch = "aarch64") {
                    "arm64"
                } else {
                    "amd64"
                }
            ),
            "SHA256SUMS".to_string(),
        ];
        let names: Vec<&str> = files.iter().map(String::as_str).collect();
        assert!(worth_offering(&release(&names), version("0.1.0"), &method));
        assert!(!worth_offering(&release(&[]), version("0.1.0"), &method));
        assert!(!worth_offering(&release(&names), version("0.2.0"), &method));
    }

    #[test]
    fn an_install_under_way_is_not_taken_for_a_check_to_answer() {
        assert!(State::Installing(version("0.2.0")).installing());
        assert!(State::Installed(version("0.2.0")).installing());
        assert!(!State::Current.installing());
    }

    #[test]
    fn a_timed_check_waits_a_day_after_the_last() {
        assert!(due(None, 1_000));
        assert!(!due(Some(1_000), 1_000 + 3_600));
        assert!(due(Some(1_000), 1_000 + DAY));
    }

    fn release(text: &str) -> Release {
        Release {
            version: version(text),
            page: String::new(),
            assets: Vec::new(),
        }
    }

    #[test]
    fn a_timed_check_minds_the_switch_and_the_day_and_an_asked_one_neither() {
        let idle = State::Idle;
        assert!(may_check(&idle, true, false, Some(0), 1));
        assert!(may_check(&idle, false, true, None, 1));
        assert!(!may_check(&idle, false, false, None, 1));
        assert!(!may_check(&idle, false, true, Some(0), 1));
        let installing = State::Installing(version("0.2.0"));
        assert!(!may_check(&installing, true, true, None, 1));
    }

    #[test]
    fn the_button_offers_the_next_step_and_none_while_one_runs() {
        let about_and_menu = |state: State| {
            let (shown, (_, step)) = (about(&state), menu(&state));
            assert_eq!(shown.step, step);
            assert_eq!(shown.step.is_none(), shown.busy);
            (shown.label, step, shown.line)
        };
        let out = about_and_menu(State::Available(release("0.2.0")));
        assert_eq!(out.0, "Install 0.2.0");
        assert_eq!(out.1, Some(Step::Install));
        assert_eq!(out.2.as_deref(), Some("Version 0.2.0 is available"));
        assert_eq!(about_and_menu(State::Checking).1, None);
        assert_eq!(
            about_and_menu(State::Installing(version("0.2.0"))).1,
            None
        );
        let ready = about_and_menu(State::Installed(version("0.2.0")));
        assert_eq!(ready.1, Some(Step::Restart));
        assert_eq!(about_and_menu(State::Unreachable).1, Some(Step::Check));
    }

    #[test]
    fn an_answer_that_comes_after_install_was_pressed_changes_nothing() {
        for asked in [false, true] {
            assert!(overtaken(&State::Installing(version("0.2.0")), asked));
            assert!(overtaken(&State::Installed(version("0.2.0")), asked));
            assert!(!overtaken(&State::Available(release("0.2.0")), asked));
        }
        assert!(overtaken(&State::Checking, false));
        assert!(!overtaken(&State::Checking, true));
    }

    #[test]
    fn a_release_is_announced_once_unless_the_person_asks() {
        let check = |asked, announced| {
            let found = Ok(Some(Found::Newer(release("0.2.0"))));
            checked(found, asked, State::Idle, announced, version("0.1.0"))
        };
        let first = check(false, None);
        assert_eq!(first.announce, Some(version("0.2.0")));
        assert_eq!(first.state, State::Available(release("0.2.0")));
        assert_eq!(check(false, Some("0.2.0")).announce, None);
        assert_eq!(check(false, Some("0.1.9")).announce, first.announce);
        assert_eq!(check(true, Some("0.2.0")).announce, first.announce);
    }

    #[test]
    fn a_preview_that_ended_is_told_once_and_offers_no_install() {
        let check = |asked, announced| {
            let found = Ok(Some(Found::Moved(release("0.2.0"))));
            checked(found, asked, State::Idle, announced, version("0.1.0"))
        };
        let first = check(false, None);
        assert_eq!(first.announce, Some(version("0.2.0")));
        assert_eq!(first.state, State::Moved(release("0.2.0")));
        assert_eq!(check(false, Some("0.2.0")).announce, None);
        let shown = about(&first.state);
        assert_eq!((shown.step, shown.busy), (Some(Step::Check), false));
        assert_eq!(menu(&first.state).1, Some(Step::Check));
        let line = shown.line.unwrap();
        assert!(line.contains("0.2.0") && line.contains("has ended"), "{line}");
    }

    #[test]
    fn a_check_that_finds_nothing_answers_only_the_person_who_asked() {
        let check = |found, asked| {
            let before = State::Available(release("0.2.0"));
            checked(found, asked, before, None, version("0.1.0"))
        };
        let current = check(Ok(None), true);
        assert_eq!(current.state, State::Current);
        assert_eq!(
            current.answer.as_deref(),
            Some("Penguin Mail 0.1.0 is up to date")
        );
        assert_eq!(check(Ok(None), false).answer, None);
        let failed = check(Err(anyhow::anyhow!("offline")), true);
        assert_eq!(failed.state, State::Unreachable);
        assert!(failed.answer.is_some());
        // What was on offer stays there.
        let quiet = check(Err(anyhow::anyhow!("offline")), false);
        assert_eq!(quiet.state, State::Available(release("0.2.0")));
        assert_eq!(quiet.answer, None);
    }
}
