//! What the Import Mail dialog decides before anything is copied: what was
//! found where the person pointed, which folders are ticked, what the
//! counts are, and the words that say so.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};

use mailrs_domain::translate::{fill, fill_plural, gettext, pgettext};

use super::thunderbird::{self, Profile};
use super::{Source, Special, Why, files};

/// The program the mail comes from, as the person picked it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Thunderbird,
    AppleMail,
    Files,
}

/// What is at a path.
#[derive(Debug)]
pub enum Found {
    /// Thunderbird keeps several sets of mail there.
    Several(Vec<Profile>),
    /// Thunderbird has it open.
    Open,
    /// Mail to choose from, read from this file or folder.
    Mail(Box<Source>, PathBuf),
    /// No mail to copy. `deleted` counts what an mbox marks as deleted.
    Nothing { deleted: u64 },
}

/// Looks at `picked`. Reads every message once to count it, so call it off
/// the interface thread.
pub fn look(picked: &Path) -> io::Result<Found> {
    let mut at = picked.to_path_buf();
    if !at.join("prefs.js").is_file() {
        let mut profiles = thunderbird::profiles_in(&at);
        match profiles.len() {
            0 => {}
            1 => at = profiles.remove(0).dir,
            _ => return Ok(Found::Several(profiles)),
        }
    }
    if thunderbird::is_open(&at) {
        return Ok(Found::Open);
    }
    let source = files::scan(&at)?;
    Ok(
        match source.folders.iter().all(|f| f.count == 0)
            && source.servers.is_empty()
            && source.skipped.is_empty()
        {
            true => Found::Nothing {
                deleted: source.folders.iter().map(|f| f.deleted).sum(),
            },
            false => Found::Mail(Box::new(source), at),
        },
    )
}

/// The Thunderbird profiles with mail under the home folder `home`, each
/// once, though two places may lead to it.
pub fn profiles(home: &Path) -> Vec<Profile> {
    let mut seen = Vec::new();
    thunderbird::profiles(home)
        .into_iter()
        .filter(|profile| {
            let real = std::fs::canonicalize(&profile.dir).unwrap_or_else(|_| profile.dir.clone());
            let new = !seen.contains(&real);
            seen.push(real);
            new
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tick {
    Off,
    /// Some of what is under the row.
    Mixed,
    On,
}

/// One row of the folder list: a folder, or a name that only holds others.
#[derive(Debug)]
pub struct Row {
    pub name: String,
    pub depth: usize,
    /// Messages in it and under it.
    pub count: u64,
    /// The folders it and the rows under it stand for.
    under: Vec<usize>,
}

/// The folder list and what is ticked in it.
#[derive(Debug, Default)]
pub struct Choice {
    rows: Vec<Row>,
    counts: Vec<u64>,
    ticked: Vec<bool>,
}

#[derive(Default)]
struct Node {
    name: String,
    folder: Option<usize>,
    children: Vec<usize>,
}

impl Choice {
    /// Every folder with mail in it, as a tree. Trash and Junk start
    /// unticked.
    pub fn new(source: &Source) -> Choice {
        let mut nodes = vec![Node::default()];
        let mut named: HashMap<(usize, &str), usize> = HashMap::new();
        for (index, folder) in source.folders.iter().enumerate() {
            if folder.count == 0 {
                continue;
            }
            let mut at = 0;
            for (depth, name) in folder.path.iter().enumerate() {
                let last = depth + 1 == folder.path.len();
                let held = named.get(&(at, name.as_str())).copied();
                // Two folders of one name stay two rows.
                let held = held.filter(|node| !(last && nodes[*node].folder.is_some()));
                at = held.unwrap_or_else(|| {
                    let node = nodes.len();
                    nodes.push(Node {
                        name: name.clone(),
                        ..Node::default()
                    });
                    nodes[at].children.push(node);
                    named.insert((at, name), node);
                    node
                });
            }
            nodes[at].folder = Some(index);
        }
        let mut choice = Choice {
            rows: Vec::new(),
            counts: source.folders.iter().map(|f| f.count).collect(),
            ticked: source
                .folders
                .iter()
                .map(|f| f.count > 0 && !matches!(f.special, Some(Special::Trash | Special::Junk)))
                .collect(),
        };
        for child in &nodes[0].children {
            choice.lay(&nodes, *child, 0);
        }
        choice
    }

    /// Adds `node` and what is under it. A source nests 32 deep at most.
    fn lay(&mut self, nodes: &[Node], node: usize, depth: usize) {
        let held = &nodes[node];
        let at = self.rows.len();
        self.rows.push(Row {
            name: held.name.clone(),
            depth,
            count: 0,
            under: held.folder.into_iter().collect(),
        });
        for child in &held.children {
            let first = self.rows.len();
            self.lay(nodes, *child, depth + 1);
            let under = self.rows[first].under.clone();
            self.rows[at].under.extend(under);
        }
        self.rows[at].count = self.rows[at].under.iter().map(|f| self.counts[*f]).sum();
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn tick(&self, row: usize) -> Tick {
        let under = &self.rows[row].under;
        match under.iter().filter(|f| self.ticked[**f]).count() {
            0 => Tick::Off,
            n if n == under.len() => Tick::On,
            _ => Tick::Mixed,
        }
    }

    /// Ticks or unticks a row with everything under it.
    pub fn set(&mut self, row: usize, on: bool) {
        for folder in &self.rows[row].under {
            self.ticked[*folder] = on;
        }
    }

    pub fn chosen(&self) -> Vec<usize> {
        (0..self.ticked.len()).filter(|f| self.ticked[*f]).collect()
    }

    /// How many messages the ticked folders hold.
    pub fn total(&self) -> u64 {
        self.chosen().iter().map(|f| self.counts[*f]).sum()
    }
}

/// `count` with its thousands set apart the way the language does it.
pub fn grouped(count: u64) -> String {
    // Translators: what stands between the thousands of a number, such as
    // the comma of 8,412. A language that uses a space writes a no-break
    // space.
    let mark = pgettext("thousands separator", ",");
    let digits = count.to_string();
    let mut out = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            out.push_str(&mark);
        }
        out.push(digit);
    }
    out
}

/// Says how much was left out for being marked as deleted.
pub fn left_out(deleted: u64) -> String {
    fill_plural(
        "{count} message was marked as deleted and was not copied.",
        "{count} messages were marked as deleted and were not copied.",
        usize::try_from(deleted).unwrap_or(usize::MAX),
        &[("count", &grouped(deleted))],
    )
}

/// The words of the button that starts the import.
pub fn import_button(total: u64) -> String {
    fill_plural(
        "Import {count} Message",
        "Import {count} Messages",
        usize::try_from(total).unwrap_or(usize::MAX),
        &[("count", &grouped(total))],
    )
}

/// Why something was not read, as one sentence.
pub fn why(why: Why) -> String {
    match why {
        Why::TooLarge => gettext("It is larger than 64 MB."),
        Why::NotMail => gettext("It is not mail."),
        Why::Format => gettext("Penguin Mail cannot read this kind of file."),
        Why::Read(io::ErrorKind::NotFound) => gettext("It is no longer there."),
        Why::Read(io::ErrorKind::PermissionDenied) => {
            gettext("Penguin Mail is not allowed to read it.")
        }
        Why::Read(_) => gettext("The computer could not read it."),
        Why::Link => gettext("It is only a shortcut to another place, so it was not copied."),
        Why::TooDeep => gettext("It sits inside too many folders."),
        Why::TooMany => gettext("There are too many folders or files to read them all."),
        Why::Outside => gettext("Thunderbird keeps it outside its own folder."),
    }
}

/// The three steps to Thunderbird's folder in this system's file chooser,
/// as markup.
pub fn folder_steps() -> [String; 3] {
    let bold = |text: &str| format!("<b>{text}</b>");
    let key = |text: &str| {
        format!(
            "<span weight=\"bold\" size=\"smaller\" background=\"#808080\" \
             background_alpha=\"22%\">\u{2009}{text}\u{2009}</span>"
        )
    };
    let first = fill(
        &gettext("Choose {button} below."),
        &[("button", &bold(&gettext("Open Folder")))],
    );
    if cfg!(target_os = "macos") {
        [
            first,
            fill(
                &gettext("Press {keys} to show hidden folders."),
                &[(
                    "keys",
                    &format!("{} {} {}", key("\u{2318}"), key("\u{21e7}"), key(".")),
                )],
            ),
            fill(
                &gettext("Open {library}, then {folder}, in your home folder and choose {button}."),
                &[
                    ("library", &bold("Library")),
                    ("folder", &bold("Thunderbird")),
                    ("button", &bold(&pgettext("file chooser button", "Open"))),
                ],
            ),
        ]
    } else if cfg!(windows) {
        [
            first,
            fill(
                &gettext("Click the address bar, type {path} and press {key}."),
                &[("path", &bold("%APPDATA%")), ("key", &key("Enter"))],
            ),
            fill(
                &gettext("Open {folder} and choose {button}."),
                &[
                    ("folder", &bold("Thunderbird")),
                    ("button", &bold(&gettext("Select Folder"))),
                ],
            ),
        ]
    } else {
        [
            first,
            fill(
                &gettext("Press {keys} to show hidden folders."),
                &[("keys", &format!("{} {}", key("Ctrl"), key("H")))],
            ),
            fill(
                &gettext("Open {folder} or {other} in your home folder and choose {button}."),
                &[
                    ("folder", &bold(".thunderbird")),
                    ("other", &bold(".config/thunderbird")),
                    ("button", &bold(&gettext("Select"))),
                ],
            ),
        ]
    }
}
