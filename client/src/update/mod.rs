//! Finding a newer release: where an update stands, when a check runs and
//! what it came to. GTK also installs one (`app/src/update/`); the Mac app
//! points at the release's page.

pub mod github;
pub mod mac;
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
    found: anyhow::Result<Option<Release>>,
    asked: bool,
    before: State,
    announced: Option<&str>,
    running: Version,
) -> Checked {
    match found {
        Ok(Some(release)) => {
            let new = announced != Some(release.version.to_string().as_str());
            Checked {
                announce: (new || asked).then_some(release.version),
                state: State::Available(release),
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

/// The line that says a release is out.
pub fn available_line(version: Version) -> String {
    fill(
        &gettext("Penguin Mail {version} is available"),
        &[("version", &version.to_string())],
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
    fn a_release_is_announced_once_unless_the_person_asks() {
        let check = |asked, announced| {
            let found = Ok(Some(release("0.2.0")));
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
