//! When a composer saves its message without being asked, and what it says
//! of where the draft is kept. The window decides nothing of this: it reads
//! the answers here, so the GTK and Mac composers save alike.

use std::time::Duration;

use mailrs_domain::translate::{fill, gettext};

/// How often a composer looks at its message.
pub const TICK: Duration = Duration::from_secs(5);
/// A writer who pauses this long gets a save at once.
pub const QUIET: Duration = Duration::from_secs(5);
/// A writer who never pauses gets one this often.
pub const CAP: Duration = Duration::from_secs(30);
/// After saves fail the wait doubles, up to this.
pub const MAX_RETRY: Duration = Duration::from_secs(300);

/// Whether a quiet save is due: a pause of the writer or a quiet stretch
/// since the last save, and after failures a wait measured from the last
/// attempt, failure included, so a backoff backs off from the attempt that
/// failed rather than from a success that may be hours old.
pub fn due(fails: u32, quiet: bool, since: Duration) -> bool {
    match fails {
        0 => quiet || since >= CAP,
        fails => since >= wait_after(fails),
    }
}

/// How long to wait after `fails` failed saves before trying again.
fn wait_after(fails: u32) -> Duration {
    CAP.saturating_mul(1 << fails.min(4)).min(MAX_RETRY)
}

/// How long the writer's last edit rests before a save, in seconds: the quiet
/// time while saves work, and the backoff once they fail. `quiet` says the
/// writer has rested that long already, which asks for no wait at all.
pub fn wait(fails: u32, quiet: bool) -> Duration {
    match (fails, quiet) {
        (0, true) => Duration::ZERO,
        (0, false) => QUIET,
        (fails, _) => wait_after(fails),
    }
}

/// What a composer is doing, as far as saving is concerned.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct State {
    /// The person turned Autosave Drafts on.
    pub enabled: bool,
    /// The message is read-only: the server holds it.
    pub locked: bool,
    /// The message went out or is on its way.
    pub handed: bool,
    pub closing: bool,
    /// A dialog is up, such as the question about a missing file.
    pub prompting: bool,
    /// The message waits out the Undo Send delay.
    pub send_queued: bool,
    /// A schedule's hold is being set.
    pub holding: bool,
    /// A save or a send is running.
    pub busy: bool,
    /// Something changed since the last save.
    pub dirty: bool,
    /// Nothing worth a draft is written.
    pub blank: bool,
    /// The message goes out encrypted, or the writer meant it to.
    pub secret: bool,
}

impl State {
    /// Whether a quiet save may happen now. Anything the person is
    /// mid-way through is left alone, and an encrypted draft is not saved
    /// quietly at all: a save that seals asks for a passphrase, and one
    /// asked every few seconds is worse than no autosave.
    pub fn should_save(&self) -> bool {
        self.enabled
            && !self.locked
            && !self.handed
            && !self.closing
            && !self.prompting
            && !self.send_queued
            && !self.holding
            && !self.busy
            && self.dirty
            && !self.blank
            && !self.secret
    }
}

/// Where closing the composer says the draft is kept.
pub fn kept_line(provider: Option<&str>, local: bool) -> String {
    if local {
        return gettext("The draft is kept on this computer, so you can finish it later here.");
    }
    match provider.filter(|name| !name.is_empty()) {
        Some(provider) => fill(
            &gettext("The draft is kept in {provider}, so you can finish it later on any device."),
            &[("provider", provider)],
        ),
        None => {
            gettext("The draft is kept in your account, so you can finish it later on any device.")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    #[test]
    fn an_autosave_backs_off_from_the_attempt_that_failed() {
        // A writer who paused gets a save at once; one who is running
        // on waits out the quiet cap.
        assert!(due(0, true, secs(0)));
        assert!(!due(0, false, secs(29)));
        assert!(due(0, false, secs(30)));
        // Once saves have started failing, the wait runs from the last
        // attempt (the failed one included) and doubles, capped.
        // Hours since the last success may not mean trying again on
        // every tick.
        assert!(!due(1, false, secs(59)));
        assert!(due(1, false, secs(60)));
        assert!(!due(2, false, secs(119)));
        assert!(!due(9, false, secs(299)));
        assert!(due(9, false, secs(300)));
        // A pause does not hurry a failing save: the backoff stands.
        assert!(!due(1, true, secs(30)));
    }

    #[test]
    fn the_wait_is_the_quiet_time_until_saves_fail_and_the_backoff_after() {
        assert_eq!(wait(0, true), Duration::ZERO);
        assert_eq!(wait(0, false), QUIET);
        assert_eq!(wait(1, false), secs(60));
        assert_eq!(wait(3, true), secs(240), "a pause does not hurry a failing save");
        assert_eq!(wait(9, false), MAX_RETRY);
    }

    fn ready() -> State {
        State {
            enabled: true,
            dirty: true,
            ..State::default()
        }
    }

    #[test]
    fn the_same_state_never_saves_while_a_dialog_is_up() {
        assert!(ready().should_save());
        for stop in [
            State { prompting: true, ..ready() },
            State { locked: true, ..ready() },
            State { handed: true, ..ready() },
            State { closing: true, ..ready() },
            State { send_queued: true, ..ready() },
            State { holding: true, ..ready() },
            State { busy: true, ..ready() },
            State { enabled: false, ..ready() },
            State { dirty: false, ..ready() },
            State { blank: true, ..ready() },
        ] {
            assert!(!stop.should_save(), "{stop:?}");
        }
    }

    #[test]
    fn an_encrypted_draft_is_never_saved_quietly() {
        assert!(!State { secret: true, ..ready() }.should_save());
    }

    #[test]
    fn draft_kept_says_local_or_the_provider() {
        assert_eq!(
            kept_line(Some("Fastmail"), false),
            "The draft is kept in Fastmail, so you can finish it later on any device."
        );
        let here = kept_line(Some("Gmail"), true);
        assert!(here.contains("this computer"), "{here}");
        assert!(!here.contains("any device"), "{here}");
        let unnamed = kept_line(None, false);
        assert!(!unnamed.contains("Gmail"), "{unnamed}");
        assert!(unnamed.contains("your account"), "{unnamed}");
        assert!(!unnamed.contains("this computer"), "{unnamed}");
    }
}
