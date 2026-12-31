//! Sender warnings as a step of the thread run, and the two buttons on
//! one that the run answers. Move to Junk is the window's own Junk.

use mailrs_domain::translate::{fill, gettext};

use super::{ThreadRun, Want};
use crate::open_thread::OpenThread;

impl ThreadRun {
    pub(super) async fn warnings(&self, wanted: &Want<'_>) {
        let Some(Some(received)) = wanted.on_screen(|_| self.thread(OpenThread::to_judge)) else {
            return;
        };
        if received.is_empty() {
            return;
        }
        let account_id = wanted.target().account_id;
        let own = self.desk.own_addresses();
        let Some(judged) = wanted
            .ask(
                |effects| effects.warnings(account_id, own, received),
                "could not look at who the thread is from",
            )
            .await
        else {
            return;
        };
        let mut found = judged.warnings;
        wanted.on_screen(|effects| {
            if judged.counting {
                self.thread(|open| open.keep_warnings(&mut found));
            }
            effects.warnings_known(found);
        });
    }

    /// I Know This Address, and the Undo that follows it.
    pub async fn know_sender(&self, message_id: String, known: bool) {
        let Some(wanted) = self.on_screen() else {
            return;
        };
        let Some(Some(address)) =
            wanted.on_screen(|_| self.find(|open| open.warned_address(&message_id)))
        else {
            return;
        };
        let Some(done) = wanted
            .wait(|effects| effects.know_sender(address, known))
            .await
        else {
            return;
        };
        match done {
            Ok(()) => {
                wanted.on_screen(|effects| effects.sender_known(message_id, known));
            }
            Err(problem) => {
                let said = fill(
                    &gettext("Could not save this address: {reason}"),
                    &[("reason", &problem)],
                );
                wanted.anyway(|effects| effects.toast(said));
            }
        }
    }
}
