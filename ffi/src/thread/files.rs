//! What an attachment row does on the Mac: show the file in Quick Look,
//! save one file or all of a message's, and shrink the pictures on the
//! rows.
//!
//! `client::attachments` decides which file a row names, where its bytes
//! come from, how a saved file is named and what is said about it. The
//! scratch copy a preview needs is written here and handed to Swift as a
//! path, which Quick Look reads. Swift draws the panel and the folder
//! chooser and shrinks pictures with ImageIO through [`Scaler`].
//!
//! A call that finishes after its conversation moved on gives nothing: the
//! scratch copy it wrote goes, and the answer is `Closed`.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use mailrs_client::attachments::{
    self, Source, all_held, is_message, save_all_of, saved_line, saving_line, source_of,
};
use mailrs_client::open_thread::loose::{account_of, attached};
use mailrs_domain::translate::{fill, gettext, with_reason};
use mailrs_domain::{AccountId, Attachment};

use super::{OpenConversation, ThreadHandle};
use crate::{FfiError, PenguinMail};

/// Shrinks a picture for an attachment row. Swift implements it with
/// ImageIO, so this crate adds no image decoder. Called on a worker
/// thread.
/// The name Save As offers for an attachment the sender called `name`: one
/// every file system takes, with its extension kept.
#[uniffi::export]
pub fn offered_file_name(name: String) -> String {
    mailrs_client::attachments::attachment_name(&name)
}

/// Whether a page whose web process ended is drawn again. `parsed` says it
/// had loaded before, and `since` is how many milliseconds ago the last
/// redraw after a crash was.
#[uniffi::export]
pub fn page_redraws_after_crash(parsed: bool, since: Option<u64>) -> bool {
    mailrs_client::page_crash::redraws(parsed, since.map(std::time::Duration::from_millis))
}

#[uniffi::export(with_foreign)]
pub trait Scaler: Send + Sync {
    /// `bytes` as a PNG whose long edge is at most `edge` pixels, or None
    /// when they are not a picture this computer can read.
    fn shrink(&self, bytes: Vec<u8>, edge: u32) -> Option<Vec<u8>>;
}

/// What previewing one attachment gave.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum PreviewData {
    /// A private copy of the file, which only this person can read, for
    /// Quick Look. Swift gives it back to
    /// [`ThreadHandle::forget_preview`] when the panel closes.
    File { path: String },
    /// A message attached to this one: it opens in a window of its own,
    /// through `ThreadHandle::show_loose` on a conversation Swift opens
    /// for it.
    Message { file: crate::LooseFileData },
    /// Why there is nothing to show, in words for a toast.
    Failed { line: String },
}

/// How Save All went.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SavedAll {
    /// What to say, as the GTK window does. Empty when the conversation
    /// left while the files were written: they are on disk, and nobody is
    /// waiting to be told.
    pub line: String,
    /// The files written, which Swift marks as coming by mail.
    pub paths: Vec<String>,
}

#[uniffi::export]
impl PenguinMail {
    /// Gives Swift's picture shrinker to the core. Until it does, the
    /// attachment rows keep their paperclips.
    pub fn set_scaler(&self, scaler: Arc<dyn Scaler>) {
        self.post(move |owned| {
            owned.scaler.replace(Some(scaler));
        });
    }
}

#[uniffi::export]
impl ThreadHandle {
    /// Writes the attachment `id` names, as [`AttachmentRow::id`] gives
    /// it, to a scratch copy and says where it is. A message attached to
    /// this one is held as a loose message instead, for a window of its own.
    pub async fn preview_attachment(&self, id: String) -> Result<PreviewData, FfiError> {
        let mail = self.mail.upgrade().ok_or(FfiError::Closed)?;
        let key = self.key;
        mail.run(move |owned| {
            let open = owned.threads.borrow().get(&key).cloned();
            Box::pin(async move {
                match open {
                    Some(open) => open.preview(&id).await,
                    None => Err(FfiError::Closed),
                }
            })
        })
        .await?
    }

    /// Writes every file of the message `message_id` names into `folder`,
    /// which the person chose, each under a name that is free there.
    pub async fn save_all(&self, message_id: String, folder: String) -> Result<SavedAll, FfiError> {
        let mail = self.mail.upgrade().ok_or(FfiError::Closed)?;
        let key = self.key;
        mail.run(move |owned| {
            let open = owned.threads.borrow().get(&key).cloned();
            Box::pin(async move {
                match open {
                    Some(open) => open.save_all(&message_id, PathBuf::from(folder)).await,
                    None => Err(FfiError::Closed),
                }
            })
        })
        .await?
    }

    /// Deletes the scratch copy at `path`, once the panel showing it has
    /// closed. Only a copy this conversation wrote goes.
    pub fn forget_preview(&self, path: String) {
        self.on_thread(move |open| open.ports.scratch.forget(Path::new(&path)));
    }
}

/// The row an id names: `{message_id}/{index}`.
fn row_of(id: &str) -> Option<(&str, usize)> {
    let (message_id, index) = id.rsplit_once('/')?;
    Some((message_id, index.parse().ok()?))
}

impl OpenConversation {
    /// Fetches the file, writes its scratch copy, and gives the path.
    async fn preview(&self, id: &str) -> Result<PreviewData, FfiError> {
        let found = row_of(id).and_then(|(message_id, index)| {
            self.view.find(|open| {
                let (account_id, attachment, source) = source_of(open, message_id, index)?;
                // A message nested in a loose one acts as the account the
                // loose one was opened with, which a file opened with no
                // account lacks.
                let (_, has_account) = account_of(open);
                Some((
                    open.target(),
                    message_id.to_string(),
                    account_id,
                    attachment,
                    source,
                    (open.subject.clone(), has_account),
                ))
            })
        });
        let Some((target, message_id, account_id, attachment, source, (subject, has_account))) =
            found
        else {
            return Err(FfiError::failed("the attachment is not on screen"));
        };
        let name = attachment.filename.clone();
        let decrypted = matches!(source, Source::Held(_));
        let words = |err: &anyhow::Error| PreviewData::Failed {
            line: with_reason(
                &gettext("Could not open {file}: {reason}"),
                err,
                &[("file", &name)],
            ),
        };
        let data = match self
            .ports
            .bytes(account_id, message_id, &attachment, source)
            .await
        {
            Ok(data) => data,
            Err(err) => return Ok(words(&err)),
        };
        if is_message(&attachment) {
            self.ports.acted("preview").await;
            // The person moved on while the message came: nothing waits.
            if self.closed.get() || !self.view.is_showing(&target) {
                return Err(FfiError::Closed);
            }
            let Some(owned) = self.ports.owner() else {
                return Err(FfiError::Closed);
            };
            let loose = attached(data, account_id, has_account, subject);
            return Ok(PreviewData::Message {
                file: owned.loose.put(loose),
            });
        }
        let written = self.ports.write_scratch(&name, data).await;
        self.ports.acted("preview").await;
        let Ok(path) = written else {
            return Ok(PreviewData::Failed {
                line: fill(&gettext("Could not open {file}"), &[("file", &name)]),
            });
        };
        // The person moved on while the file came: nothing waits for it.
        if self.closed.get() || !self.view.is_showing(&target) {
            let _ = std::fs::remove_file(&path);
            return Err(FfiError::Closed);
        }
        self.ports.scratch.kept(path.clone(), decrypted);
        Ok(PreviewData::File {
            path: path.to_string_lossy().into_owned(),
        })
    }

    /// Writes each file of one message into `folder`.
    async fn save_all(&self, message_id: &str, folder: PathBuf) -> Result<SavedAll, FfiError> {
        let found = self
            .view
            .find(|open| save_all_of(open, message_id).map(|all| (open.target(), all)));
        let Some((target, all)) = found else {
            return Err(FfiError::failed("the message has no files to save"));
        };
        let have_account = self.ports.account(all.account_id);
        if !all_held(&all.files, &all.held) && !have_account {
            return Err(FfiError::failed("the account has stopped syncing"));
        }
        self.view.sink.toast(saving_line(all.files.len()));
        let mut saved = Vec::new();
        let mut failed: Vec<String> = Vec::new();
        for (index, attachment) in all.files {
            let source = match all.held.get(index) {
                Some(data) => Source::Held(data.clone()),
                None => match attachment.attachment_id.clone() {
                    Some(attachment_id) => Source::Fetch { attachment_id },
                    None => continue,
                },
            };
            let name = attachment.filename.clone();
            let written = match self
                .ports
                .bytes(all.account_id, message_id.to_string(), &attachment, source)
                .await
            {
                Ok(data) => self.ports.write_free(&folder, &name, data).await,
                Err(err) => Err(err),
            };
            match written {
                Ok(path) => saved.push(path.to_string_lossy().into_owned()),
                Err(_) => failed.push(name),
            }
        }
        self.ports.acted("save_all").await;
        // The files are written whatever happened to the window, as GTK
        // keeps an action whose dialog closed, and Swift still marks each
        // as one that came by mail: only the words are dropped.
        if self.closed.get() || !self.view.is_showing(&target) {
            return Ok(SavedAll {
                line: String::new(),
                paths: saved,
            });
        }
        Ok(SavedAll {
            line: saved_line(saved.len(), &failed, &folder),
            paths: saved,
        })
    }

    /// The copies of decrypted files go when the person leaves the
    /// conversation that opened them, which is as long as they live.
    pub(super) fn leave_previews(&self) {
        self.ports.scratch.forget_decrypted();
    }
}

impl super::ports::Ports {
    /// Whether the account can fetch files.
    pub(super) fn account(&self, account_id: AccountId) -> bool {
        self.core.account(account_id).is_some()
    }

    /// The bytes of one file: the ones already held, or the server's.
    pub(super) async fn bytes(
        &self,
        account_id: AccountId,
        message_id: String,
        _attachment: &Attachment,
        source: Source,
    ) -> anyhow::Result<Vec<u8>> {
        match source {
            Source::Held(data) => Ok(data),
            Source::Fetch { attachment_id } => {
                let sync = self
                    .core
                    .account(account_id)
                    .ok_or_else(|| anyhow::anyhow!("the account has stopped syncing"))?;
                self.core
                    .call_for(account_id, async move {
                        sync.attachment(&message_id, &attachment_id).await
                    })
                    .await
            }
        }
    }

    /// Writes a private scratch copy under `name`.
    pub(super) async fn write_scratch(&self, name: &str, data: Vec<u8>) -> anyhow::Result<PathBuf> {
        let (dir, name) = (self.previews.clone(), name.to_string());
        self.core
            .call(async move {
                Ok::<_, anyhow::Error>(
                    tokio::task::spawn_blocking(move || {
                        attachments::scratch::write(&dir, &name, &data)
                    })
                    .await??,
                )
            })
            .await
    }

    /// Writes `data` into `folder` under a name that is free there.
    pub(super) async fn write_free(
        &self,
        folder: &Path,
        name: &str,
        data: Vec<u8>,
    ) -> anyhow::Result<PathBuf> {
        let (folder, name) = (folder.to_path_buf(), name.to_string());
        self.core
            .call(async move {
                Ok::<_, anyhow::Error>(
                    tokio::task::spawn_blocking(move || {
                        attachments::save_under_free_name(&folder, &name, |path| {
                            std::fs::write(path, data)
                        })
                    })
                    .await??,
                )
            })
            .await
    }

    /// Lets this crate's tests hold the answer of `call`, once its work is
    /// done and before it leaves.
    pub(super) async fn acted(&self, call: &str) {
        #[cfg(feature = "fake")]
        if let Some(wait) = self.hold.as_ref().and_then(|hold| hold.acted(call)) {
            wait.await;
        }
        #[cfg(not(feature = "fake"))]
        let _ = call;
    }
}
