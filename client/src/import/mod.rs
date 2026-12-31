//! Reading mail another program kept on this computer: Thunderbird,
//! mailboxes exported from Apple Mail, and mail files. Nothing here writes,
//! locks or moves anything in the source, and no password store is opened.
//!
//! The input is taken as hostile. Symbolic links inside the chosen folder
//! are not followed, only regular files are opened, one message is held at
//! a time, and folders, nesting and file sizes have ceilings.

use std::collections::BTreeSet;
use std::fs::{File, ReadDir};
use std::io::{self, BufReader, Read};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use mailrs_domain::EpochMillis;

pub mod choice;
pub mod files;
pub mod job;
pub mod mbox;
pub mod status;
pub mod thunderbird;

#[cfg(test)]
mod tests;

/// The most folders one source brings.
const MOST_FOLDERS: usize = 10_000;
/// The deepest a folder may sit.
const MOST_DEPTH: usize = 32;

/// What was found where the person pointed.
#[derive(Debug, Default)]
pub struct Source {
    pub folders: Vec<Folder>,
    /// Accounts whose mail is on a server: offered as accounts to add.
    pub servers: Vec<ServerAccount>,
    /// What was passed over while looking, so nothing is dropped unsaid.
    pub skipped: Vec<Skipped>,
    /// The name Thunderbird gives the folders that belong to no account.
    /// What is in it goes straight into the place on this computer.
    pub local_root: Option<String>,
}

/// One folder of mail.
#[derive(Debug)]
pub struct Folder {
    /// Its names from the top. Thunderbird's start with the account's.
    pub path: Vec<String>,
    /// How many items [`Source::messages`] yields for it: messages and
    /// unreadable ones, deleted mail left out.
    pub count: u64,
    /// Messages an mbox marks as deleted, which are not yielded.
    pub deleted: u64,
    pub special: Option<Special>,
    kind: Kind,
    at: PathBuf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Mbox,
    Maildir,
    /// The `.eml` files of one directory.
    Emls,
    /// One message file.
    Eml,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Special {
    Inbox,
    Sent,
    Drafts,
    Trash,
    Junk,
    Archive,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerAccount {
    pub address: String,
}

/// A folder or file that was not read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skipped {
    pub path: Vec<String>,
    pub why: Why,
}

/// Why something could not be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    TooLarge,
    NotMail,
    /// A kind of mail file that is not read, such as Outlook's.
    Format,
    /// The system would not give its bytes.
    Read(io::ErrorKind),
    /// A symbolic link, which is not followed.
    Link,
    TooDeep,
    TooMany,
    /// Thunderbird keeps it outside the profile folder.
    Outside,
}

/// One message, ready to be kept.
#[derive(Debug, PartialEq, Eq)]
pub struct Message {
    /// Index into [`Source::folders`].
    pub folder: usize,
    pub raw: Vec<u8>,
    pub read: bool,
    pub replied: bool,
    pub starred: bool,
    pub date: Option<EpochMillis>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unreadable {
    /// Index into [`Source::folders`].
    pub folder: usize,
    pub why: Why,
}

impl Source {
    /// The messages of the folders at `chosen`, read as they are asked for.
    pub fn messages(&self, chosen: &[usize]) -> Messages<'_> {
        Messages {
            source: self,
            chosen: Vec::from(chosen).into_iter(),
            now: None,
            changed: BTreeSet::new(),
            deleted: 0,
        }
    }

    fn add(&mut self, path: Vec<String>, special: Option<Special>, kind: Kind, at: PathBuf) {
        if self.folders.len() >= MOST_FOLDERS {
            self.skip(path, Why::TooMany);
            return;
        }
        self.folders.push(Folder {
            path,
            count: 0,
            deleted: 0,
            special,
            kind,
            at,
        });
    }

    /// Records each reason a bounded number of times, so a folder of a
    /// million links does not fill memory.
    fn skip(&mut self, path: Vec<String>, why: Why) {
        if self.skipped.len() < MOST_FOLDERS {
            self.skipped.push(Skipped { path, why });
        }
    }

    fn count(&mut self) {
        for index in 0..self.folders.len() {
            let mut messages = self.messages(&[index]);
            let count = messages.by_ref().count() as u64;
            let deleted = messages.deleted;
            self.folders[index].count = count;
            self.folders[index].deleted = deleted;
        }
    }
}

/// The iterator [`Source::messages`] gives.
pub struct Messages<'a> {
    source: &'a Source,
    chosen: std::vec::IntoIter<usize>,
    now: Option<Open>,
    changed: BTreeSet<usize>,
    deleted: u64,
}

/// The folder being read.
struct Open {
    folder: usize,
    from: From,
}

enum From {
    Mbox {
        reader: mbox::Reader<BufReader<File>>,
        path: PathBuf,
        stamp: Stamp,
    },
    Files {
        single: Option<PathBuf>,
        /// Directories still to list, with whether each is a `new/`.
        dirs: Vec<(PathBuf, bool)>,
        // Boxed: on Windows a listing is over 600 bytes.
        entries: Option<(Box<ReadDir>, bool)>,
    },
}

/// A file's size and date, to tell whether it changed under the reader.
type Stamp = Option<(u64, Option<SystemTime>)>;

fn stamp(path: &Path) -> Stamp {
    let meta = std::fs::symlink_metadata(path).ok()?;
    Some((meta.len(), meta.modified().ok()))
}

impl Messages<'_> {
    /// Folders in which a file's size or date changed while it was read, so
    /// far. Mail may be missing from them.
    pub fn changed(&self) -> &BTreeSet<usize> {
        &self.changed
    }

    fn open(&self, folder: usize) -> Result<Open, Why> {
        let held = &self.source.folders[folder];
        let at = held.at.clone();
        let dirs = match held.kind {
            Kind::Mbox => {
                let before = stamp(&at);
                let file = open_file(&at).map_err(|err| Why::Read(err.kind()))?;
                return Ok(Open {
                    folder,
                    from: From::Mbox {
                        reader: mbox::Reader::new(BufReader::new(file)),
                        path: at,
                        stamp: before,
                    },
                });
            }
            Kind::Maildir => vec![(at.join("new"), true), (at.join("cur"), false)],
            Kind::Emls => vec![(at.clone(), false)],
            Kind::Eml => Vec::new(),
        };
        Ok(Open {
            folder,
            from: From::Files {
                single: (held.kind == Kind::Eml).then_some(at),
                dirs,
                entries: None,
            },
        })
    }

    /// The next item of the open folder, `None` when it is done.
    fn read(&mut self, open: &mut Open) -> Option<Result<Message, Unreadable>> {
        let folder = open.folder;
        let unreadable = |why| Some(Err(Unreadable { folder, why }));
        let kind = self.source.folders[folder].kind;
        match &mut open.from {
            From::Mbox {
                reader,
                path,
                stamp: before,
            } => loop {
                match reader.next() {
                    Ok(Some(mbox::Entry::Message(raw))) => {
                        match message(folder, raw, None, false) {
                            Some(message) => return Some(Ok(message)),
                            None => self.deleted += 1,
                        }
                    }
                    Ok(Some(mbox::Entry::TooLarge)) => return unreadable(Why::TooLarge),
                    Ok(Some(mbox::Entry::NotMail)) => return unreadable(Why::NotMail),
                    ended => {
                        if stamp(path) != *before {
                            self.changed.insert(folder);
                        }
                        // The reader gives nothing after an error.
                        return match ended {
                            Err(err) => unreadable(Why::Read(err.kind())),
                            _ => None,
                        };
                    }
                }
            },
            From::Files {
                single,
                dirs,
                entries,
            } => loop {
                let (path, new) = if let Some(path) = single.take() {
                    (path, false)
                } else if let Some((list, new)) = entries {
                    match list.next() {
                        Some(Ok(entry)) => {
                            let name = entry.file_name();
                            let name = name.to_string_lossy();
                            let wanted = match kind {
                                Kind::Maildir => !name.starts_with('.'),
                                _ => {
                                    !name.starts_with('.') && files::is_message_file(&entry.path())
                                }
                            };
                            if !wanted || entry.file_type().is_ok_and(|t| t.is_dir()) {
                                continue;
                            }
                            (entry.path(), *new)
                        }
                        Some(Err(err)) => {
                            *entries = None;
                            return unreadable(Why::Read(err.kind()));
                        }
                        None => {
                            *entries = None;
                            continue;
                        }
                    }
                } else {
                    let (dir, new) = dirs.pop()?;
                    match list_dir(&dir) {
                        Ok(list) => *entries = Some((Box::new(list), new)),
                        // A Maildir need not have a `new/`.
                        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                        Err(err) => return unreadable(Why::Read(err.kind())),
                    }
                    continue;
                };
                if std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_symlink()) {
                    return unreadable(Why::Link);
                }
                let before = stamp(&path);
                let read = read_capped(&path, crate::mail_file::MOST_BYTES);
                if stamp(&path) != before {
                    self.changed.insert(folder);
                }
                let mut raw = match read {
                    Ok(Some(raw)) => raw,
                    Ok(None) => return unreadable(Why::TooLarge),
                    Err(err) => return unreadable(Why::Read(err.kind())),
                };
                // Some programs save one message as a one-entry mbox.
                if raw.starts_with(b"From ") {
                    let line = raw.iter().position(|b| *b == b'\n');
                    raw.drain(..line.map_or(raw.len(), |at| at + 1));
                }
                if !raw
                    .split(|b| *b == b'\n')
                    .next()
                    .is_some_and(mbox::header_line)
                {
                    return unreadable(Why::NotMail);
                }
                let name = path.file_name().map(|n| n.to_string_lossy());
                let maildir =
                    (kind == Kind::Maildir).then(|| (name.as_deref().unwrap_or_default(), new));
                match message(folder, raw, maildir, kind != Kind::Maildir) {
                    Some(message) => return Some(Ok(message)),
                    None => self.deleted += 1,
                }
            },
        }
    }
}

impl Iterator for Messages<'_> {
    type Item = Result<Message, Unreadable>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let mut open = match self.now.take() {
                Some(open) => open,
                None => {
                    let folder = self.chosen.next()?;
                    if folder >= self.source.folders.len() {
                        continue;
                    }
                    match self.open(folder) {
                        Ok(open) => open,
                        Err(why) => return Some(Err(Unreadable { folder, why })),
                    }
                }
            };
            if let Some(item) = self.read(&mut open) {
                self.now = Some(open);
                return Some(item);
            }
        }
    }
}

/// `raw` as a message to keep, or `None` when it was deleted. A message
/// that is a file of its own was never deleted, whatever its sender wrote in
/// its headers.
fn message(
    folder: usize,
    mut raw: Vec<u8>,
    maildir: Option<(&str, bool)>,
    own_file: bool,
) -> Option<Message> {
    let marks = status::marks(&raw, maildir);
    if marks.deleted && !own_file {
        return None;
    }
    let date = status::date(&raw);
    status::strip(&mut raw);
    Some(Message {
        folder,
        raw,
        read: marks.read,
        replied: marks.replied,
        starred: marks.starred,
        date,
    })
}

/// Opens a regular file for reading. A link is refused, and so is a pipe,
/// which would otherwise hold the reader for ever.
fn open_file(path: &Path) -> io::Result<File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(not(unix))]
    if std::fs::symlink_metadata(path)?.is_symlink() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(file)
}

/// The whole file, or `None` when it is over `most` bytes.
fn read_capped(path: &Path, most: u64) -> io::Result<Option<Vec<u8>>> {
    let file = open_file(path)?;
    if file.metadata()?.len() > most {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    file.take(most + 1).read_to_end(&mut bytes)?;
    Ok((bytes.len() as u64 <= most).then_some(bytes))
}

/// Lists a directory that is not itself a link.
fn list_dir(path: &Path) -> io::Result<ReadDir> {
    if !std::fs::symlink_metadata(path)?.is_dir() {
        return Err(io::ErrorKind::NotADirectory.into());
    }
    std::fs::read_dir(path)
}

/// A folder name that is safe to show and to join into a path: no control
/// characters, no separator, never `.` or `..`.
fn folder_name(name: &str) -> String {
    let name: String = name
        .chars()
        .filter(|c| !c.is_control())
        .map(|c| match c {
            // Look-alikes, so the name reads as the person wrote it.
            '/' => '\u{2215}',
            '\\' => '\u{29f5}',
            c => c,
        })
        .take(255)
        .collect();
    match name.trim() {
        "" | "." | ".." => "_".to_string(),
        name => name.to_string(),
    }
}

/// What a folder is for, going by its name.
fn special_by_name(name: &str) -> Option<Special> {
    Some(match name.to_ascii_lowercase().as_str() {
        "inbox" => Special::Inbox,
        "sent" | "sent items" | "sent messages" => Special::Sent,
        "drafts" => Special::Drafts,
        "trash" | "deleted items" | "deleted messages" => Special::Trash,
        "junk" | "spam" | "junk e-mail" => Special::Junk,
        "archive" | "archives" => Special::Archive,
        _ => return None,
    })
}
