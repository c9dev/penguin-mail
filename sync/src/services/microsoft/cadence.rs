//! How often a Microsoft account looks at its mail: the Inbox every 30
//! seconds while the window is open, every other synced folder every 5
//! minutes, and everything every 15 minutes while only the tray runs.
//! Graph cannot push to the app, so the looks are all there is.

use std::time::Duration;

use tokio::time::Instant;

use super::{GraphApi, Microsoft};
use mailrs_domain::Role;

const INBOX_EVERY: Duration = Duration::from_secs(30);
const OTHERS_EVERY: Duration = Duration::from_secs(5 * 60);
const TRAY_EVERY: Duration = Duration::from_secs(15 * 60);

impl<G: GraphApi> Microsoft<G> {
    pub(super) fn poll_every(&self) -> Duration {
        match self.known().window_open {
            true => INBOX_EVERY,
            false => TRAY_EVERY,
        }
    }

    /// The folders this look covers, and whether the slow poll is due: the
    /// Inbox each time, the rest when the slow poll comes round, and all of
    /// them at every look while only the tray runs or after the engine was
    /// poked (Check for Mail, a send, a saved draft, the network coming
    /// back). The number is the latest poke this look answers, for
    /// [`Self::slow_poll_done`].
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

    /// Whether this look lists the folders again: when it is a slow one, and
    /// either someone asked for a check or five minutes passed since the
    /// last listing. A tray-only account looks every 15 minutes or after a
    /// poke, so pokes are the only way it would list more often.
    pub(super) fn relist_due(&self) -> bool {
        let slow = self.due(Vec::new()).1;
        let known = self.known();
        slow && (known.full_check_requested != known.full_check_completed
            || known
                .last_listed
                .is_none_or(|at| at.elapsed() >= OTHERS_EVERY))
    }

    /// Notes that a look read every synced folder, answering the pokes up
    /// to the one numbered `requested`. A poke during the look stays due.
    pub(super) fn slow_poll_done(&self, requested: u64) {
        let mut known = self.known();
        known.last_slow = Some(Instant::now());
        known.full_check_completed = requested;
    }

    /// Makes the next look read every synced folder. The engine calls it
    /// on every poke, not only for Check for Mail.
    pub(super) fn check_every_folder(&self) {
        let mut known = self.known();
        known.full_check_requested = known.full_check_requested.wrapping_add(1);
    }
}
