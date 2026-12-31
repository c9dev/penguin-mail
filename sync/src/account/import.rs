//! Imported mail. It lives in the place on this computer, which holds the
//! only copy, so each batch goes in whole, with its folders, or not at all.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use mailrs_domain::mailbox::keyword;
use mailrs_domain::translate::gettext;
use mailrs_domain::{
    AccountId, ChangeEvent, EXPORT_MARKER, EpochMillis, IMPORTED_PREFIX, MailboxKind, RemoteMailbox,
};
use mailrs_store::messages::Change;
use mailrs_store::{Db, accounts, local_messages, mailboxes, messages};
use rusqlite::Connection;
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

use super::AccountSync;
use crate::export::Replacing;
use crate::services::{local_meta, place_mailboxes};
use crate::{BackendError, SyncError, now_millis};

/// One message read from the source.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Imported {
    /// The folder it sat in there, outermost first.
    pub folder: Vec<String>,
    pub raw: Vec<u8>,
    pub read: bool,
    pub replied: bool,
    pub starred: bool,
    /// When it arrived, when the source says.
    pub date: Option<EpochMillis>,
}

/// What became of one message of a batch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kept {
    New,
    /// An earlier run kept it; nothing of it was written again.
    Already,
}

/// The place imported mail goes to, made with its Trash, Junk and Archive
/// if this is the first import.
pub async fn make_place(db: &Db) -> Result<AccountId, SyncError> {
    Ok(db
        .write(|c| {
            let id = accounts::insert_local_account(c, now_millis())?;
            let held = mailboxes::listed(c, id)?;
            for mailbox in place_mailboxes() {
                if !held.iter().any(|m| m.id == mailbox.id) {
                    mailboxes::upsert(c, id, &mailbox)?;
                }
            }
            Ok(id)
        })
        .await?)
}

/// The store id of the message `raw` in `folder`. The bytes carry the
/// Message-ID, so two messages that share one still differ here.
fn import_id(folder: &[String], raw: &[u8]) -> String {
    let mut hash = Sha256::new();
    for name in folder {
        hash.update(name.as_bytes());
        hash.update([0]);
    }
    hash.update([0]);
    hash.update(raw);
    let hex: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    format!("{IMPORTED_PREFIX}{hex}")
}

/// The mailbox `folder` files into, made if it is not there. A top folder
/// called Trash, Junk or Archive is the place's own. `held` maps the names
/// of the folders there are to their ids.
fn folder_id(
    c: &Connection,
    account_id: AccountId,
    folder: &[String],
    held: &mut HashMap<String, String>,
    made: &mut bool,
) -> mailrs_store::Result<String> {
    // A slash would nest the folder where the source did not.
    let mut names: Vec<String> = folder
        .iter()
        .map(|name| name.replace('/', "\u{2215}").trim().to_string())
        .filter(|name| !name.is_empty())
        .collect();
    if names.is_empty() {
        names.push(gettext("Imported"));
    }
    if let Some(role) = place_mailboxes().find(|m| m.name.eq_ignore_ascii_case(&names[0])) {
        if names.len() == 1 {
            return Ok(role.id);
        }
        names[0] = role.name;
    }
    let name = names.join("/");
    if let Some(id) = held.get(&name) {
        return Ok(id.clone());
    }
    let mailbox = RemoteMailbox {
        id: format!("folder/{:016x}", rand::random::<u64>()),
        name,
        kind: MailboxKind::Folder,
        role: None,
        color: None,
        hidden: false,
    };
    mailboxes::upsert(c, account_id, &mailbox)?;
    held.insert(mailbox.name, mailbox.id.clone());
    *made = true;
    Ok(mailbox.id)
}

impl AccountSync {
    /// Keeps a batch of imported messages in one write. A message an
    /// earlier run kept is left as it stands, wherever it has moved since.
    /// Nothing is announced as new mail, so no notification, rule or
    /// new-mail reading runs on it. Opening it later is like opening any
    /// other message, booking reader included when the person turned that
    /// on. The batch is held in memory, so the caller keeps it small.
    pub async fn keep_imported(&self, batch: Vec<Imported>) -> Result<Vec<Kept>, SyncError> {
        if !self.services.is_place() {
            return Err(BackendError::Unsupported.into());
        }
        let account_id = self.account_id;
        // Parsed here, so the writer thread only writes.
        let now = now_millis();
        let parsed: Vec<_> = batch
            .into_iter()
            .map(|message| {
                let id = import_id(&message.folder, &message.raw);
                let keywords: Vec<&str> = [
                    (message.read, keyword::SEEN),
                    (message.replied, keyword::ANSWERED),
                    (message.starred, keyword::FLAGGED),
                ]
                .into_iter()
                .filter_map(|(on, k)| on.then_some(k))
                .collect();
                let (mut meta, links) =
                    local_meta(account_id, &id, &message.raw, "", &keywords, now, true);
                meta.date = message.date.unwrap_or(meta.date);
                (message.folder, message.raw, meta, links)
            })
            .collect();
        let (kept, threads, made) = self
            .db
            .write(move |c| {
                let (mut kept, mut changes, mut made) = (Vec::new(), Vec::new(), false);
                // Read once a batch: listing every folder for every message
                // costs more than the copying once there are thousands.
                let mut folders: HashMap<String, String> = mailboxes::listed(c, account_id)?
                    .into_iter()
                    .filter(|m| m.role.is_none())
                    .map(|m| (m.name, m.id))
                    .collect();
                let mut in_batch = HashSet::new();
                let generation = accounts::sync_cursor(c, account_id)?.sync_gen;
                for (folder, raw, mut meta, links) in parsed {
                    if !in_batch.insert(meta.id.clone())
                        || messages::thread_id_of(c, account_id, &meta.id)?.is_some()
                    {
                        kept.push(Kept::Already);
                        continue;
                    }
                    meta.held.mailboxes =
                        vec![folder_id(c, account_id, &folder, &mut folders, &mut made)?];
                    local_messages::put(c, account_id, &meta.id, &raw)?;
                    changes.push(Change::UpsertLocal {
                        meta: Box::new(meta),
                        generation,
                        links,
                    });
                    kept.push(Kept::New);
                }
                // One apply for the batch counts each conversation once, not
                // once for every message that joins it.
                let threads = messages::apply(c, account_id, &changes)?.threads;
                Ok((kept, threads, made))
            })
            .await?;
        if made {
            self.emit(ChangeEvent::LabelsChanged { account_id });
        }
        self.emit_threads(threads);
        Ok(kept)
    }

    /// Writes every message of this account under `folder`, one mbox file
    /// to a mailbox, nested as the mailboxes are, with its read, replied and
    /// starred marks, so that importing the folder brings it back as it was.
    /// No file already there is written over.
    pub async fn export_folders(&self, folder: &Path) -> Result<(), SyncError> {
        let account_id = self.account_id;
        let (filed, names) = self
            .db
            .read(move |c| {
                Ok((
                    local_messages::filed(c, account_id)?,
                    mailboxes::listed(c, account_id)?,
                ))
            })
            .await?;
        // Says the folder is an export, so an import does not nest its
        // folders inside one named after it.
        tokio::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(folder.join(EXPORT_MARKER))
            .await
            .map_err(SyncError::io)?;
        let mut open: Option<(Option<String>, Replacing)> = None;
        for (message_id, _, mailbox) in filed {
            if open.as_ref().is_none_or(|(at, _)| *at != mailbox) {
                if let Some((_, file)) = open.take() {
                    file.finish().await.map_err(SyncError::io)?;
                }
                let name = names
                    .iter()
                    .find(|m| Some(&m.id) == mailbox.as_ref())
                    .map_or("Mail", |m| m.name.as_str());
                let path = free_path(folder, name).await.map_err(SyncError::io)?;
                let file = Replacing::create(&path).await.map_err(SyncError::io)?;
                open = Some((mailbox, file));
            }
            if let Some((_, file)) = &mut open {
                let entry = self.marked_entry(message_id).await?;
                file.file().write_all(&entry).await.map_err(SyncError::io)?;
            }
        }
        if let Some((_, file)) = open {
            file.finish().await.map_err(SyncError::io)?;
        }
        Ok(())
    }

    /// One message as an mbox entry, its marks written the way mbox readers
    /// keep them.
    async fn marked_entry(&self, message_id: String) -> Result<Vec<u8>, SyncError> {
        let account_id = self.account_id;
        let raw = self
            .mail
            .fetch_raw(std::slice::from_ref(&message_id))
            .await?
            .pop()
            .ok_or(BackendError::NotFound)?;
        let (date, keywords) = self
            .db
            .read(move |c| local_messages::marks(c, account_id, &message_id))
            .await?;
        let mut body = raw.bytes;
        mailrs_mime::head::strip_marks(&mut body);
        let has = |k: &str| keywords.iter().any(|held| held == k);
        let end = match body.split(|b| *b == b'\n').next() {
            Some(line) if line.ends_with(b"\r") => "\r\n",
            _ => "\n",
        };
        let mut head = format!(
            "Status: {}{end}X-Status: {}{}{end}",
            if has(keyword::SEEN) { "RO" } else { "O" },
            if has(keyword::ANSWERED) { "A" } else { "" },
            if has(keyword::FLAGGED) { "F" } else { "" },
        );
        // A message with no date of its own would come back dated the day
        // of that import.
        let dated = body[..mailrs_mime::head::header_end(&body)]
            .split(|b| *b == b'\n')
            .any(|line| line.len() > 5 && line[..5].eq_ignore_ascii_case(b"date:"));
        if !dated && let Some(date) = chrono::DateTime::from_timestamp_millis(date) {
            head.push_str(&format!("Date: {}{end}", date.to_rfc2822()));
        }
        let mut marked = head.into_bytes();
        marked.append(&mut body);
        let mut entry = Vec::new();
        crate::export::append(&mut entry, &marked);
        Ok(entry)
    }
}

/// A file under `folder` for the mailbox `name`, with its folders made,
/// that nothing holds yet. The names came from imported files, so none can
/// step out of `folder` or hide.
async fn free_path(folder: &Path, name: &str) -> std::io::Result<PathBuf> {
    let parts: Vec<String> = name.split('/').map(safe_name).collect();
    let Some((leaf, above)) = parts.split_last() else {
        return Ok(folder.join("Mail.mbox"));
    };
    let mut dir = folder.to_path_buf();
    for part in above {
        // A file may hold the name, as `X.mbox` does for the folder `X`.
        let mut next = dir.join(part);
        let mut at = 1;
        while tokio::fs::metadata(&next).await.is_ok_and(|m| !m.is_dir()) {
            at += 1;
            next = dir.join(format!("{part} {at}"));
        }
        dir = next;
    }
    tokio::fs::create_dir_all(&dir).await?;
    let mut path = dir.join(format!("{leaf}.mbox"));
    let mut at = 1;
    while tokio::fs::try_exists(&path).await? {
        at += 1;
        path = dir.join(format!("{leaf} {at}.mbox"));
    }
    Ok(path)
}

/// The most bytes of a name, which leaves room for `.mbox` and a number
/// within the 255 a file system takes.
const NAME_BYTES: usize = 200;

/// `name` as one file name on any system.
fn safe_name(name: &str) -> String {
    let mut clean: String = name
        .chars()
        .map(|c| match c {
            c if c.is_control() || "<>:\"/\\|?*".contains(c) => '_',
            c => c,
        })
        .collect();
    clean.truncate(clean.floor_char_boundary(NAME_BYTES));
    // Windows drops a dot or a space at the end of a name.
    let clean = clean
        .trim()
        .trim_start_matches('.')
        .trim_end_matches(['.', ' ']);
    // Windows keeps these for its devices, whatever follows the dot.
    let stem = clean.split('.').next().unwrap_or_default().trim_end();
    let stem = stem.to_ascii_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.ends_with(|c: char| c.is_ascii_digit());
    match clean {
        "" => "_".to_string(),
        clean if device => format!("_{clean}"),
        clean => clean.to_string(),
    }
}
