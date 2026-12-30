//! A Thunderbird profile: where it is, which one is in use, its accounts
//! and folders, and whether Thunderbird has it open.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};

use super::{
    Kind, MOST_DEPTH, ServerAccount, Source, Special, Why, folder_name, list_dir, read_capped,
    special_by_name,
};

/// The ceiling on `prefs.js`, the profile lists and `folderCache.json`.
const MOST_SETTINGS: u64 = 16 * 1024 * 1024;
/// The most entries of one folder directory that are looked at.
const MOST_ENTRIES: usize = 100_000;

/// A profile that may be imported from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    pub dir: PathBuf,
    pub name: String,
}

/// Where Thunderbird keeps its profiles, under the home folder `home`.
pub fn roots(home: &Path) -> Vec<PathBuf> {
    // shortcut: `$XDG_CONFIG_HOME` moved away from `.config` is not looked
    // in; the folder chooser covers it.
    let mut places: Vec<PathBuf> = [
        ".thunderbird",
        ".config/thunderbird",
        "snap/thunderbird/common/.thunderbird",
        "Library/Thunderbird",
        "AppData/Roaming/Thunderbird",
        "AppData/Local/Packages/MozillaThunderbird.MZLA_h5892qc0xkpca/LocalCache/Roaming/Thunderbird",
    ]
    .iter()
    .map(|place| home.join(place))
    .collect();
    for id in [
        "org.mozilla.Thunderbird",
        "org.mozilla.thunderbird",
        "org.mozilla.thunderbird_esr",
    ] {
        let app = home.join(".var/app").join(id);
        places.push(app.join(".thunderbird"));
        places.push(app.join("config/thunderbird"));
    }
    places
}

/// The profiles to offer from every place under `home`.
pub fn profiles(home: &Path) -> Vec<Profile> {
    roots(home)
        .iter()
        .flat_map(|root| profiles_in(root))
        .collect()
}

/// The profiles to offer from one Thunderbird folder. Those an installation
/// starts come before the `Default=1` one, which may be empty. When that
/// leaves a choice, only profiles with accounts stay.
pub fn profiles_in(root: &Path) -> Vec<Profile> {
    let listed = ini(&root.join("profiles.ini"));
    let installs = ini(&root.join("installs.ini"));
    let profile = |path: &str| {
        let name = listed
            .iter()
            .find(|(_, keys)| keys.get("Path").is_some_and(|p| p == path))
            .and_then(|(_, keys)| keys.get("Name").cloned())
            .unwrap_or_else(|| path.to_string());
        Profile {
            dir: root.join(path),
            name,
        }
    };
    let usable = |paths: Vec<&String>| {
        let mut found: Vec<Profile> = Vec::new();
        for path in paths {
            let held = profile(path);
            if held.dir.join("prefs.js").is_file() && found.iter().all(|p| p.dir != held.dir) {
                found.push(held);
            }
        }
        found
    };
    let started = installs
        .iter()
        .chain(
            listed
                .iter()
                .filter(|(name, _)| name.starts_with("Install")),
        )
        .filter_map(|(_, keys)| keys.get("Default"))
        .collect();
    let mut found = usable(started);
    if found.is_empty() {
        let mut all: Vec<_> = listed
            .iter()
            .filter(|(name, _)| name.starts_with("Profile"))
            .collect();
        all.sort_by_key(|(_, keys)| keys.get("Default").is_none_or(|v| v != "1"));
        found = usable(
            all.iter()
                .filter_map(|(_, keys)| keys.get("Path"))
                .collect(),
        );
    }
    if found.len() > 1 && found.iter().any(|p| has_accounts(&p.dir)) {
        found.retain(|p| has_accounts(&p.dir));
    }
    found
}

/// The sections of an `.ini` file, in order.
fn ini(path: &Path) -> Vec<(String, HashMap<String, String>)> {
    let mut sections: Vec<(String, HashMap<String, String>)> = Vec::new();
    let Ok(Some(bytes)) = read_capped(path, MOST_SETTINGS) else {
        return sections;
    };
    for line in String::from_utf8_lossy(&bytes).lines() {
        let line = line.trim();
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            sections.push((name.to_string(), HashMap::new()));
        } else if let Some((key, value)) = line.split_once('=')
            && let Some((_, keys)) = sections.last_mut()
        {
            keys.insert(key.to_string(), value.to_string());
        }
    }
    sections
}

/// The mail settings of `prefs.js`.
struct Prefs(HashMap<String, String>);

impl Prefs {
    fn load(profile: &Path) -> io::Result<Prefs> {
        let bytes = read_capped(&profile.join("prefs.js"), MOST_SETTINGS)?
            .ok_or(io::ErrorKind::FileTooLarge)?;
        Ok(Prefs(
            String::from_utf8_lossy(&bytes)
                .lines()
                .filter_map(pref)
                .collect(),
        ))
    }

    fn get(&self, key: &str) -> &str {
        self.0.get(key).map_or("", String::as_str)
    }

    fn server(&self, server: &str, key: &str) -> &str {
        self.get(&format!("mail.server.{server}.{key}"))
    }

    /// Each account's server and its first identity.
    fn accounts(&self) -> impl Iterator<Item = (&str, &str)> {
        self.get("mail.accountmanager.accounts")
            .split(',')
            .filter(|account| !account.is_empty())
            .take(super::MOST_FOLDERS)
            .map(|account| {
                let server = self.get(&format!("mail.account.{account}.server"));
                let identities = self.get(&format!("mail.account.{account}.identities"));
                (server, identities.split(',').next().unwrap_or(""))
            })
    }
}

/// One `user_pref("mail.…", value);` line.
fn pref(line: &str) -> Option<(String, String)> {
    let rest = line.trim().strip_prefix("user_pref(\"")?;
    let (key, rest) = rest.split_once('"')?;
    if !key.starts_with("mail.") {
        return None;
    }
    let value = rest.strip_prefix(',')?.trim().strip_suffix(");")?;
    let value = match value.strip_prefix('"').and_then(|v| v.strip_suffix('"')) {
        Some(text) => unescape(text),
        None => value.to_string(),
    };
    Some((key.to_string(), value))
}

/// The text of a JavaScript string literal.
fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    let mut high = None;
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        let digits = match chars.next() {
            Some('u') => 4,
            Some('x') => 2,
            Some('n') => {
                out.push('\n');
                continue;
            }
            Some(other) => {
                out.push(other);
                continue;
            }
            None => break,
        };
        let hex: String = chars.by_ref().take(digits).collect();
        let Ok(code) = u32::from_str_radix(&hex, 16) else {
            continue;
        };
        // A character past U+FFFF arrives as two halves.
        match (high.take(), code) {
            (_, 0xd800..0xdc00) => high = Some(code),
            (Some(high), 0xdc00..0xe000) => out.extend(char::from_u32(
                0x10000 + ((high - 0xd800) << 10) + (code - 0xdc00),
            )),
            _ => out.extend(char::from_u32(code)),
        }
    }
    out
}

fn has_accounts(profile: &Path) -> bool {
    Prefs::load(profile).is_ok_and(|prefs| {
        prefs
            .accounts()
            .any(|(server, _)| !matches!(prefs.server(server, "type"), "" | "none"))
    })
}

/// Folder flags of `nsMsgFolderFlags`.
fn special_by_flags(flags: u64) -> Option<Special> {
    [
        (0x100, Special::Trash),
        (0x200, Special::Sent),
        (0x400, Special::Drafts),
        (0x1000, Special::Inbox),
        (0x4000, Special::Archive),
        (0x4000_0000, Special::Junk),
    ]
    .into_iter()
    .find_map(|(bit, special)| (flags & bit != 0).then_some(special))
}

/// What `folderCache.json` says about each folder: keyed by the path of its
/// file on the computer that wrote it, its real name and its flags.
type Cache = HashMap<String, (String, u64)>;

fn folder_cache(profile: &Path) -> Cache {
    let Ok(Some(bytes)) = read_capped(&profile.join("folderCache.json"), MOST_SETTINGS) else {
        return Cache::new();
    };
    let Ok(serde_json::Value::Object(held)) = serde_json::from_slice(&bytes) else {
        return Cache::new();
    };
    held.into_iter()
        .map(|(key, value)| {
            let key = key.replace('\\', "/");
            let key = key.strip_suffix(".msf").unwrap_or(&key).to_string();
            let name = value["folderName"].as_str().unwrap_or("").to_string();
            (key, (name, value["flags"].as_u64().unwrap_or(0)))
        })
        .collect()
}

/// Reads a profile: the folders kept only on this computer, and the
/// accounts whose mail is on a server.
pub fn read(profile: &Path) -> io::Result<Source> {
    let prefs = Prefs::load(profile)?;
    let cache = folder_cache(profile);
    let mut source = Source::default();
    let mut seen = HashSet::new();
    for (server, identity) in prefs.accounts() {
        if !seen.insert(server) {
            continue;
        }
        let user = prefs.server(server, "userName");
        let host = prefs.server(server, "hostname");
        match prefs.server(server, "type") {
            "imap" => {
                let email = prefs.get(&format!("mail.identity.{identity}.useremail"));
                let address = if !email.is_empty() {
                    email.to_string()
                } else if user.contains('@') {
                    user.to_string()
                } else {
                    format!("{user}@{host}")
                };
                let account = ServerAccount { address };
                if !source.servers.contains(&account) {
                    source.servers.push(account);
                }
            }
            "pop3" | "none" => {
                let name = prefs.server(server, "name");
                let name = folder_name(if name.is_empty() { host } else { name });
                let Some(dir) = inside(profile, prefs.server(server, "directory-rel")) else {
                    source.skip(vec![name], Why::Outside);
                    continue;
                };
                // The cache is keyed by the path this had when it was
                // written, which is only ever compared, never opened.
                let was = prefs.server(server, "directory").replace('\\', "/");
                if prefs.server(server, "type") == "none" {
                    source.local_root = Some(name.clone());
                }
                let walk = Walk { cache: &cache, was };
                walk.folders(&mut source, &dir, "", vec![name], None);
            }
            // News and feeds are not mail.
            _ => {}
        }
    }
    source.count();
    Ok(source)
}

/// The directory `[ProfD]a/b` names, only when it stays in the profile and
/// passes through no link.
fn inside(profile: &Path, rel: &str) -> Option<PathBuf> {
    let rel = rel.strip_prefix("[ProfD]")?;
    let mut dir = profile.to_path_buf();
    for part in rel.split(['/', '\\']) {
        let mut parts = Path::new(part).components();
        if !matches!(
            (parts.next(), parts.next()),
            (Some(std::path::Component::Normal(_)), None)
        ) {
            return None;
        }
        dir.push(part);
        if std::fs::symlink_metadata(&dir).is_ok_and(|m| m.is_symlink()) {
            return None;
        }
    }
    Some(dir)
}

/// Whether Thunderbird would not take this name for a folder.
fn ignored(name: &str) -> bool {
    let low = name.to_lowercase();
    name.starts_with(['.', '#'])
        || name.ends_with('~')
        || [".msf", ".snm", ".toc", ".mozmsgs"]
            .iter()
            .any(|end| low.ends_with(end))
        || matches!(
            low.as_str(),
            "msgfilterrules.dat"
                | "rules.dat"
                | "rulesbackup.dat"
                | "popstate.dat"
                | "sort.dat"
                | "filterlog.html"
                | "junklog.html"
                | "mailfilt.log"
                | "filters.js"
        )
        || low.starts_with("feeds.")
        || low.starts_with("feeditems")
}

/// A folder's own file or maildir, and the directory of its children.
type Found = (Option<(Kind, PathBuf)>, Option<PathBuf>);

struct Walk<'a> {
    cache: &'a Cache,
    was: String,
}

impl Walk<'_> {
    /// Adds the folders in `dir`. `rel` is its path under the server's
    /// directory, `path` the names that led to it.
    fn folders(
        &self,
        source: &mut Source,
        dir: &Path,
        rel: &str,
        path: Vec<String>,
        inherited: Option<Special>,
    ) {
        let list = match list_dir(dir) {
            Ok(list) => list,
            // An account that never fetched mail has no directory.
            Err(err) if err.kind() == io::ErrorKind::NotFound => return,
            Err(err) => return source.skip(path, Why::Read(err.kind())),
        };
        // By name on disk, sorted so a run is like the one before.
        let mut found: BTreeMap<String, Found> = BTreeMap::new();
        for (seen, entry) in list.enumerate() {
            let Ok(entry) = entry else { continue };
            if seen >= MOST_ENTRIES {
                source.skip(path.clone(), Why::TooMany);
                break;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if ignored(&name) {
                continue;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let at = entry.path();
            if kind.is_symlink() {
                let mut link = path.clone();
                link.push(folder_name(&name));
                source.skip(link, Why::Link);
            } else if kind.is_file() {
                found.entry(name).or_default().0 = Some((Kind::Mbox, at));
            } else if kind.is_dir() {
                // A folder may be named `x.sbd`: what it holds decides.
                if at.join("cur").is_dir() && at.join("tmp").is_dir() {
                    found.entry(name).or_default().0 = Some((Kind::Maildir, at));
                } else if let Some(stem) = name.strip_suffix(".sbd") {
                    found.entry(stem.to_string()).or_default().1 = Some(at);
                }
            }
        }
        for (name, (own, children)) in found {
            let key = format!("{}/{rel}{name}", self.was);
            let (real, flags) = self
                .cache
                .get(&key)
                .map_or(("", 0), |(real, flags)| (real.as_str(), *flags));
            let shown = folder_name(if real.is_empty() { &name } else { real });
            let special = special_by_flags(flags)
                .or_else(|| special_by_name(&shown).filter(|_| rel.is_empty()))
                .or(inherited);
            let mut below = path.clone();
            below.push(shown);
            if let Some((kind, at)) = own {
                source.add(below.clone(), special, kind, at);
            }
            if let Some(children) = children {
                if below.len() > MOST_DEPTH {
                    source.skip(below, Why::TooDeep);
                    continue;
                }
                // Folders under Trash or Junk start unticked with it.
                let passed = special.filter(|s| matches!(s, Special::Trash | Special::Junk));
                self.folders(
                    source,
                    &children,
                    &format!("{rel}{name}.sbd/"),
                    below,
                    passed,
                );
            }
        }
    }
}

/// Whether Thunderbird has the profile open, asked without taking the lock.
#[cfg(unix)]
pub fn is_open(profile: &Path) -> bool {
    use std::os::fd::AsRawFd;
    let Ok(file) = super::open_file(&profile.join(".parentlock")) else {
        return false;
    };
    // SAFETY: an all-zero `flock` is a valid value, and F_GETLK only writes
    // into the one it is given, which lives through the call.
    unsafe {
        let mut lock: libc::flock = std::mem::zeroed();
        lock.l_type = libc::F_WRLCK as _;
        lock.l_whence = libc::SEEK_SET as _;
        libc::fcntl(file.as_raw_fd(), libc::F_GETLK, &mut lock) == 0
            && lock.l_type != libc::F_UNLCK as libc::c_short
    }
}

/// Whether Thunderbird has the profile open: it shares `parent.lock` with
/// nobody while it runs.
#[cfg(windows)]
pub fn is_open(profile: &Path) -> bool {
    const SHARING_VIOLATION: i32 = 32;
    std::fs::File::open(profile.join("parent.lock"))
        .is_err_and(|err| err.raw_os_error() == Some(SHARING_VIOLATION))
}
