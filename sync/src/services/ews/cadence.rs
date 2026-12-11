//! How often an Exchange account looks at its mail: the Inbox every 30
//! seconds while the window is open, every other synced folder every 5
//! minutes, and everything every 15 minutes while only the tray runs.
//! There is no push, so the looks are all there is.

use std::time::Duration;

use mailrs_domain::Role;
use tokio::time::Instant;

use super::Ews;

const INBOX_EVERY: Duration = Duration::from_secs(30);
const OTHERS_EVERY: Duration = Duration::from_secs(5 * 60);
const TRAY_EVERY: Duration = Duration::from_secs(15 * 60);

impl Ews {
    pub(super) fn poll_every(&self) -> Duration {
        match self.known().window_open {
            true => INBOX_EVERY,
            false => TRAY_EVERY,
        }
    }

    /// The folders this look reads, whether it is the slow look that reads
    /// them all, and the count of full checks asked for so far.
    pub(super) fn due(&self, synced: Vec<String>) -> (Vec<String>, bool, u64) {
        let known = self.known();
        let slow = !known.window_open
            || known.full_check_requested != known.full_check_completed
            || known
                .last_slow
                .is_none_or(|at| at.elapsed() >= OTHERS_EVERY);
        let inbox = known.roles.get(&Role::Inbox).cloned();
        let due = match slow {
            true => synced,
            false => synced
                .into_iter()
                .filter(|f| Some(f) == inbox.as_ref())
                .collect(),
        };
        (due, slow, known.full_check_requested)
    }

    /// Whether the folder list is read again on this look, which is how
    /// folders that got mail from a server rule are found.
    pub(super) fn relist_due(&self) -> bool {
        let slow = self.due(Vec::new()).1;
        let known = self.known();
        slow && (known.full_check_requested != known.full_check_completed
            || known
                .last_listed
                .is_none_or(|at| at.elapsed() >= OTHERS_EVERY))
    }

    pub(super) fn slow_poll_done(&self, requested: u64) {
        let mut known = self.known();
        known.last_slow = Some(Instant::now());
        known.full_check_completed = requested;
    }

    pub(super) fn check_every_folder(&self) {
        let mut known = self.known();
        known.full_check_requested = known.full_check_requested.wrapping_add(1);
    }
}
