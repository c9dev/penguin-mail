//! Booking and account cards as a step of the thread run: once the bodies
//! are here, the store is asked for the cards of the newest message that
//! carries any, after filing what bodies nobody has read for bookings yet
//! hold. The cards go up only when the person shows them.

use super::{ThreadRun, Want};
use crate::open_thread::OpenThread;

impl ThreadRun {
    pub(super) async fn bookings(&self, wanted: &Want<'_>) {
        if wanted.on_screen(|_| self.desk.preferences().show_cards) != Some(true) {
            return;
        }
        // A message in no mailbox has nothing to file its bookings under.
        if wanted.on_screen(|_| self.thread(OpenThread::is_loose)) == Some(Some(true)) {
            return;
        }
        let Some(Some(bodies)) = wanted.on_screen(|_| self.thread(OpenThread::loaded_bodies))
        else {
            return;
        };
        if bodies.is_empty() {
            return;
        }
        let (account_id, thread_id) = (
            wanted.target().account_id,
            wanted.target().thread_id.clone(),
        );
        let Some(found) = wanted
            .ask(
                |effects| effects.bookings(account_id, thread_id, bodies),
                "could not read the booking cards",
            )
            .await
        else {
            return;
        };
        if let Some((message_id, cards)) = found {
            wanted.on_screen(|effects| effects.bookings_known(message_id, cards));
        }
    }
}
