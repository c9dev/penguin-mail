//! The look through older mail for the All Attachments page: the names and
//! sizes of the files in messages whose text was never stored.
//!
//! It runs only once the person has opened the page, newest mail first, a
//! few messages a tick. Nothing here stores a body: only the file rows and
//! the mark that the message has been looked at.
//!
//! shortcut: a look fetches each message's text parts as well as the names,
//! use a names-only request if the traffic is a complaint.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use mailrs_domain::ChangeEvent;
use mailrs_store::{bodies, files};

use super::AccountSync;
use crate::{BackendError, SyncError};

/// Whether anybody has opened the page. The window sets it from the
/// settings.
static LOOKING: AtomicBool = AtomicBool::new(false);

pub fn set_looking(on: bool) {
    LOOKING.store(on, Ordering::Relaxed);
}

/// Messages one step looks at.
const STEP: usize = 10;

/// How often at most an account says its files changed while more wait.
const SAY_EVERY: Duration = Duration::from_secs(1);

impl AccountSync {
    /// Looks through the newest messages with files that nobody has.
    /// Returns whether more wait. Offline it does nothing and counts
    /// nothing; a sign-in that needs care goes up.
    pub(crate) async fn files_step(&self) -> Result<bool, SyncError> {
        if !LOOKING.load(Ordering::Relaxed) {
            return Ok(false);
        }
        let local = self.mail.capabilities().local_mailboxes;
        if !local && !self.network_available() {
            return Ok(false);
        }
        let account_id = self.account_id;
        let todo = self
            .db
            .read(move |c| files::to_look_at(c, account_id, STEP))
            .await?;
        if todo.is_empty() {
            return Ok(false);
        }
        let mut more = todo.len() == STEP;
        for (id, _) in todo {
            let key = id.clone();
            let stored = self
                .db
                .read(move |c| bodies::peek_body(c, account_id, &key))
                .await?;
            let read = match stored {
                Some(body) => Ok((body, true)),
                None if local => self
                    .raw(&id)
                    .await
                    .map(|raw| (mailrs_mime::read(&raw), true)),
                None => self.download_body(&id, false).await,
            };
            match read {
                Ok((body, true)) => {
                    self.db
                        .write(move |c| files::put(c, account_id, &id, &body))
                        .await?;
                }
                // A text part did not arrive, so which pictures the HTML
                // draws is not known.
                Ok((_, false)) => {
                    self.db
                        .write(move |c| files::tried(c, account_id, &id))
                        .await?;
                }
                Err(SyncError::Store(err)) => return Err(err.into()),
                // The connection went: the message has had no look.
                Err(SyncError::Backend(BackendError::Offline(_))) => {
                    more = false;
                    break;
                }
                Err(SyncError::Backend(
                    err @ (BackendError::NeedsReauth | BackendError::NeedsPermission),
                )) => return Err(err.into()),
                Err(err) => {
                    tracing::warn!(account = account_id, %err, "could not look through a message for its files");
                    self.db
                        .write(move |c| files::tried(c, account_id, &id))
                        .await?;
                    // The server is struggling: leave the rest for later.
                    if matches!(&err, SyncError::Backend(e) if e.is_transient()) {
                        more = false;
                        break;
                    }
                }
            }
        }
        self.say_files_changed(more);
        Ok(more)
    }

    fn say_files_changed(&self, more: bool) {
        let mut said = self
            .files_said
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if more && said.is_some_and(|at| at.elapsed() < SAY_EVERY) {
            return;
        }
        *said = Some(Instant::now());
        drop(said);
        self.emit(ChangeEvent::FilesChanged {
            account_id: self.account_id,
        });
    }
}
