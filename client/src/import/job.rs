//! One import under way: a thread reads the source a message at a time and
//! hands small batches to whoever keeps them. It outlives the dialog, which
//! only reads how far it has got.

use std::future::Future;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use mailrs_domain::translate::{fill, gettext};
use mailrs_sync::{Imported, KeptImport};

use super::choice::grouped;
use super::{Source, Why};

/// A batch is one transaction and is held in memory, so both are small.
/// Each batch counts the conversations it adds to again, so a conversation
/// of thousands costs more the fewer messages a batch holds.
const BATCH_MESSAGES: usize = 512;
const BATCH_BYTES: usize = 8 * 1024 * 1024;
/// The most lines of what could not be read. The count goes on past it.
const MOST_LINES: usize = 500;

/// How an import ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum End {
    Done,
    Stopped,
    /// The disk holding the mail store has no room.
    Full,
    /// The source can no longer be reached.
    Gone,
    /// The mail could not be kept, for this reason.
    Failed(String),
}

/// What could not be read in one folder, for one reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub path: String,
    pub why: Why,
    pub count: u64,
}

#[derive(Debug, Clone, Default)]
pub struct Progress {
    /// The folder being copied.
    pub folder: String,
    pub total: u64,
    pub new: u64,
    /// Kept by an earlier run.
    pub already: u64,
    pub unreadable: u64,
    /// The part of `unreadable` left out while looking, outside `total`.
    pub passed_over: u64,
    /// Marked as deleted in an mbox, so left out.
    pub deleted: u64,
    pub lines: Vec<Line>,
    /// A file changed while it was read, so mail may be missing.
    pub changed: bool,
    pub end: Option<End>,
}

impl Progress {
    pub fn done(&self) -> u64 {
        (self.new + self.already + self.unreadable - self.passed_over).min(self.total)
    }

    /// Between 0 and 1, for the bar.
    pub fn fraction(&self) -> f64 {
        match self.total {
            0 => 0.0,
            total => self.done() as f64 / total as f64,
        }
    }

    /// "5,214 of 8,412".
    pub fn of_total(&self) -> String {
        fill(
            &gettext("{done} of {total}"),
            &[
                ("done", &grouped(self.done())),
                ("total", &grouped(self.total)),
            ],
        )
    }

    fn unread(&mut self, path: &[String], why: Why) {
        self.unreadable += 1;
        let path = path.join(" / ");
        if let Some(line) = self
            .lines
            .iter_mut()
            .find(|l| l.path == path && l.why == why)
        {
            line.count += 1;
        } else if self.lines.len() < MOST_LINES {
            self.lines.push(Line {
                path,
                why,
                count: 1,
            });
        }
    }
}

/// An import of the folders `chosen` from a source found at `from`.
pub struct Job {
    source: Arc<Source>,
    chosen: Vec<usize>,
    from: PathBuf,
    stop: AtomicBool,
    gone: AtomicBool,
    progress: Mutex<Progress>,
}

impl Job {
    pub fn new(source: Arc<Source>, chosen: Vec<usize>, from: PathBuf) -> Arc<Job> {
        let mut progress = Progress {
            total: chosen
                .iter()
                .filter_map(|f| source.folders.get(*f))
                .map(|f| f.count)
                .sum(),
            ..Progress::default()
        };
        // What was passed over while looking is part of the result, but not
        // of the messages the bar counts.
        for skipped in &source.skipped {
            progress.unread(&skipped.path, skipped.why);
        }
        progress.passed_over = progress.unreadable;
        // A folder holding nothing but deleted mail cannot be ticked, so its
        // count is said too.
        progress.deleted = source
            .folders
            .iter()
            .enumerate()
            .filter(|(index, folder)| folder.count == 0 || chosen.contains(index))
            .map(|(_, folder)| folder.deleted)
            .sum();
        Arc::new(Job {
            source,
            chosen,
            from,
            stop: AtomicBool::new(false),
            gone: AtomicBool::new(false),
            progress: Mutex::new(progress),
        })
    }

    /// A new job for the same folders, for what a stopped or failed one
    /// left out. What is kept already is skipped.
    pub fn again(&self) -> Arc<Job> {
        Job::new(
            Arc::clone(&self.source),
            self.chosen.clone(),
            self.from.clone(),
        )
    }

    pub fn from(&self) -> &std::path::Path {
        &self.from
    }

    pub fn progress(&self) -> Progress {
        self.held().clone()
    }

    pub fn is_over(&self) -> bool {
        self.held().end.is_some()
    }

    /// Ends the import after the batch being written. What is in stays.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    pub fn is_stopping(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    fn held(&self) -> MutexGuard<'_, Progress> {
        self.progress.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The folder as it is filed in the place on this computer.
    fn folder(&self, index: usize) -> Vec<String> {
        let path = &self.source.folders[index].path;
        match path.split_first() {
            Some((top, rest))
                if !rest.is_empty() && self.source.local_root.as_ref() == Some(top) =>
            {
                rest.to_vec()
            }
            _ => path.clone(),
        }
    }

    /// The reading half, on a thread of its own.
    fn read(&self, to: async_channel::Sender<Vec<Imported>>) {
        let mut messages = self.source.messages(&self.chosen);
        let (mut batch, mut bytes) = (Vec::new(), 0);
        while !self.is_stopping() {
            let Some(item) = messages.next() else { break };
            match item {
                Ok(message) => {
                    bytes += message.raw.len();
                    batch.push(Imported {
                        folder: self.folder(message.folder),
                        raw: message.raw,
                        read: message.read,
                        replied: message.replied,
                        starred: message.starred,
                        date: message.date,
                    });
                }
                Err(failed) => {
                    let path = &self.source.folders[failed.folder].path;
                    self.held().unread(path, failed.why);
                    if matches!(failed.why, Why::Read(_)) && !self.from.exists() {
                        self.gone.store(true, Ordering::Relaxed);
                        break;
                    }
                }
            }
            if batch.len() >= BATCH_MESSAGES || bytes >= BATCH_BYTES {
                bytes = 0;
                if to.send_blocking(std::mem::take(&mut batch)).is_err() {
                    return;
                }
            }
        }
        // Set before `to` drops, which is what tells the keeper to finish.
        self.held().changed = !messages.changed().is_empty();
        if !batch.is_empty() && !self.is_stopping() {
            let _ = to.send_blocking(batch);
        }
    }
}

/// Copies the job's mail, handing each batch to `keep`. Dropping the
/// future, as quitting does, ends the reading thread too.
pub async fn run<K, F>(job: Arc<Job>, mut keep: K)
where
    K: FnMut(Vec<Imported>) -> F,
    F: Future<Output = anyhow::Result<Vec<KeptImport>>>,
{
    let (to, from) = async_channel::bounded(1);
    let reading = Arc::clone(&job);
    let spawned = std::thread::Builder::new()
        .name("import".into())
        .spawn(move || reading.read(to));
    let mut failed = spawned.err().map(|err| End::Failed(err.to_string()));
    while failed.is_none() && !job.is_stopping() {
        let Ok(batch) = from.recv().await else { break };
        if job.is_stopping() {
            break;
        }
        let folder = batch.last().map(|m| m.folder.join(" / "));
        match keep(batch).await {
            Ok(kept) => {
                let mut progress = job.held();
                let already = kept.iter().filter(|k| **k == KeptImport::Already).count() as u64;
                progress.already += already;
                progress.new += kept.len() as u64 - already;
                progress.folder = folder.unwrap_or_default();
            }
            Err(err) => {
                let full = err.chain().any(mailrs_store::is_disk_full);
                failed = Some(match full {
                    true => End::Full,
                    false => End::Failed(err.to_string()),
                });
            }
        }
    }
    // Lets a reader waiting to hand over a batch go.
    drop(from);
    let end = failed.unwrap_or_else(|| {
        if job.gone.load(Ordering::Relaxed) {
            End::Gone
        } else if job.is_stopping() {
            End::Stopped
        } else {
            End::Done
        }
    });
    job.held().end = Some(end);
}
