//! What the person picked: a Thunderbird folder or profile, an mbox, an
//! `.eml` file, a Maildir or Maildir++, a mailbox exported from Apple Mail,
//! or a folder holding any of these.

use std::io::{self, Read};
use std::path::{Path, PathBuf};

use mailrs_domain::EXPORT_MARKER;

use super::{
    Kind, MOST_DEPTH, Source, Why, folder_name, list_dir, mbox, open_file, special_by_name,
    thunderbird,
};

/// The most files and directories looked at, so a picked home folder ends.
const MOST_ENTRIES: usize = 500_000;

/// Looks at `picked` and says what mail it holds. A Thunderbird folder with
/// several profiles gives the first; [`thunderbird::profiles_in`] lists them.
pub fn scan(picked: &Path) -> io::Result<Source> {
    let meta = std::fs::metadata(picked)?;
    // The person chose this one, so a link here is followed, once.
    let picked = &std::fs::canonicalize(picked)?;
    let name = picked
        .file_name()
        .map_or_else(|| "_".to_string(), |n| n.to_string_lossy().into_owned());
    let mut source = Source::default();
    if meta.is_dir() {
        if picked.join("prefs.js").is_file() {
            return thunderbird::read(picked);
        }
        if let Some(profile) = thunderbird::profiles_in(picked).into_iter().next() {
            return thunderbird::read(&profile.dir);
        }
        // An export holds the folders themselves, so the folder picked is
        // not one of them.
        if picked.join(EXPORT_MARKER).is_file() {
            source.local_root = Some(label(&name));
        }
        let mut left = MOST_ENTRIES;
        walk(&mut source, picked, vec![label(&name)], &mut left);
    } else {
        let path = vec![label(&name)];
        let kind = if is_eml(&name) {
            Some(Kind::Eml)
        } else {
            match sniff(picked)? {
                (Sniffed::Mbox, _) => Some(Kind::Mbox),
                (Sniffed::Message, _) => Some(Kind::Eml),
                (Sniffed::Other, _) => None,
            }
        };
        match kind {
            Some(kind) => source.add(path, None, kind, picked.to_path_buf()),
            None => source.skip(path, Why::NotMail),
        }
    }
    source.count();
    Ok(source)
}

pub(super) fn is_eml(name: &str) -> bool {
    Path::new(name)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("eml"))
}

/// A file or directory name as a folder name, without what only says how
/// it is stored.
fn label(name: &str) -> String {
    let stem = [".mbox", ".sbd", ".eml"]
        .iter()
        .find_map(|end| {
            let at = name.len().checked_sub(end.len())?;
            (at > 0 && name.get(at..)?.eq_ignore_ascii_case(end)).then(|| &name[..at])
        })
        .unwrap_or(name);
    folder_name(stem)
}

enum Sniffed {
    Mbox,
    Message,
    Other,
}

/// What a file starts like, with the bytes read to tell. Blank lines before
/// an mbox's first `From ` line are passed over.
fn sniff(path: &Path) -> io::Result<(Sniffed, Vec<u8>)> {
    let mut start = Vec::new();
    open_file(path)?.take(8 * 1024).read_to_end(&mut start)?;
    let text = start
        .iter()
        .position(|b| !matches!(b, b'\r' | b'\n'))
        .map_or(&[][..], |at| &start[at..]);
    let kind = if text.starts_with(b"From ") {
        Sniffed::Mbox
    } else if mbox::header_line(&start) {
        Sniffed::Message
    } else {
        Sniffed::Other
    };
    Ok((kind, start))
}

/// Whether a file nobody named `.eml` is a saved message: an MH folder calls
/// its own `1`, `2` and so on. Any other file must open with headers only
/// mail has, so that a settings file with `name: value` lines stays out.
pub(super) fn is_message_file(path: &Path) -> bool {
    let name = path.file_name().map(|n| n.to_string_lossy());
    let name = name.as_deref().unwrap_or_default();
    if is_eml(name) {
        return true;
    }
    if is_other_mail(name) {
        return false;
    }
    let Ok((Sniffed::Message, start)) = sniff(path) else {
        return false;
    };
    let numbered = !name.is_empty() && name.bytes().all(|b| b.is_ascii_digit());
    numbered || has_mail_headers(&start)
}

fn has_mail_headers(start: &[u8]) -> bool {
    let (mut server, mut from, mut dated) = (false, false, false);
    for line in start
        .split(|b| *b == b'\n' || *b == b'\r')
        .filter(|line| !line.is_empty())
    {
        if matches!(line.first(), Some(b' ' | b'\t')) {
            continue;
        }
        if !mbox::header_line(line) {
            break;
        }
        let name = line.split(|b| *b == b':').next().unwrap_or_default();
        let is = |names: &[&str]| {
            names
                .iter()
                .any(|n| name.eq_ignore_ascii_case(n.as_bytes()))
        };
        server |= is(&["Received", "Return-Path", "Message-ID", "Delivered-To"]);
        from |= is(&["From"]);
        dated |= is(&["Date", "Subject"]);
    }
    // `from:` and `to:` alone could be any settings file.
    from && dated || server && (from || dated)
}

/// Mail kept in a way that is not read here.
fn is_other_mail(name: &str) -> bool {
    has_extension(name, &["emlx", "msg", "pst", "ost", "olm", "dbx"])
}

fn has_extension(name: &str, wanted: &[&str]) -> bool {
    Path::new(name)
        .extension()
        .is_some_and(|e| wanted.iter().any(|w| e.eq_ignore_ascii_case(w)))
}

/// Whether a link's name alone shows it holds no mail, such as the `lock`
/// Thunderbird leaves in its profile.
fn plainly_not_mail(name: &str) -> bool {
    name == "lock"
        || Path::new(name).extension().is_some()
            && !is_other_mail(name)
            && !has_extension(name, &["eml", "mbox", "mbx", "sbd"])
}

fn is_maildir(dir: &Path) -> bool {
    let real = |name: &str| std::fs::symlink_metadata(dir.join(name)).is_ok_and(|m| m.is_dir());
    real("cur") && (real("new") || real("tmp"))
}

/// Adds the mail under `dir`, whose folder path is `path`.
fn walk(source: &mut Source, dir: &Path, path: Vec<String>, left: &mut usize) {
    let list = match list_dir(dir) {
        Ok(list) => list,
        Err(err) => return source.skip(path, Why::Read(err.kind())),
    };
    let maildir = is_maildir(dir);
    let name = dir.file_name().map(|n| n.to_string_lossy().to_lowercase());
    // Apple Mail exports a mailbox as `Name.mbox/mbox`.
    let apple = name.is_some_and(|n| n.ends_with(".mbox"));
    let mut dirs: Vec<(String, PathBuf)> = Vec::new();
    let mut mboxes: Vec<(String, PathBuf)> = Vec::new();
    let mut emls = false;
    for entry in list {
        let Ok(entry) = entry else { continue };
        if *left == 0 {
            source.skip(path.clone(), Why::TooMany);
            break;
        }
        *left -= 1;
        let name = entry.file_name().to_string_lossy().into_owned();
        // A Maildir++ keeps its folders in hidden directories.
        let hidden = name.starts_with('.');
        if maildir && matches!(name.as_str(), "cur" | "new" | "tmp") || hidden && !maildir {
            continue;
        }
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_symlink() {
            if plainly_not_mail(&name) {
                continue;
            }
            let mut link = path.clone();
            link.push(label(&name));
            source.skip(link, Why::Link);
        } else if kind.is_dir() {
            if !hidden || is_maildir(&entry.path()) {
                dirs.push((name, entry.path()));
            }
        } else if maildir || hidden || !kind.is_file() {
        } else if is_eml(&name) {
            emls = true;
        } else {
            let mut failed = path.clone();
            failed.push(label(&name));
            match sniff(&entry.path()) {
                Ok(_) if is_other_mail(&name) => source.skip(failed, Why::Format),
                Ok((Sniffed::Mbox, _)) => mboxes.push((name, entry.path())),
                Ok((_, start)) if is_message_file(&entry.path()) => emls |= !start.is_empty(),
                // Named as a mailbox, yet it does not read as one.
                Ok((_, start)) if has_extension(&name, &["mbox", "mbx"]) && !start.is_empty() => {
                    source.skip(failed, Why::NotMail);
                }
                Ok(_) => {}
                Err(err) => source.skip(failed, Why::Read(err.kind())),
            }
        }
    }
    let special = path.last().and_then(|name| special_by_name(name));
    if maildir {
        source.add(path.clone(), special, Kind::Maildir, dir.to_path_buf());
    } else if emls {
        source.add(path.clone(), special, Kind::Emls, dir.to_path_buf());
    }
    mboxes.sort();
    for (name, at) in mboxes {
        let mut below = path.clone();
        if !(apple && name == "mbox") {
            below.push(label(&name));
        }
        let special = below.last().and_then(|name| special_by_name(name));
        source.add(below, special, Kind::Mbox, at);
    }
    dirs.sort();
    for (name, at) in dirs {
        let mut below = path.clone();
        // `.a.b` is folder b inside a.
        match name.strip_prefix('.') {
            Some(nested) if nested.split('.').any(|part| !part.is_empty()) => below.extend(
                nested
                    .split('.')
                    .filter(|part| !part.is_empty())
                    .take(MOST_DEPTH + 1)
                    .map(folder_name),
            ),
            // Every level adds a name, so the depth ceiling holds.
            _ => below.push(label(&name)),
        }
        if below.len() > MOST_DEPTH {
            source.skip(below, Why::TooDeep);
        } else {
            walk(source, &at, below, left);
        }
    }
}
