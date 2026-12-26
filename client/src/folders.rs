//! Where this computer keeps a person's files, as the frontend's toolkit
//! resolves it.
//!
//! The GTK app asks GLib, and on Windows GLib and the `dirs` crate name
//! different folders, so the app says which ones it uses first thing in
//! `main`, with [`use_these`]. Until a frontend has said, as in tests,
//! the folders are the ones `dirs` gives.

use std::path::PathBuf;
use std::sync::OnceLock;

/// The four folders the assistant and the contact photos are kept under.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folders {
    pub cache: PathBuf,
    pub config: PathBuf,
    pub data: PathBuf,
    pub home: PathBuf,
}

static SAID: OnceLock<Folders> = OnceLock::new();

/// Takes the frontend's folders for the rest of the run. The first call
/// wins, since a folder that moved under a running app would split its
/// files between two places.
pub fn use_these(folders: Folders) {
    let _ = SAID.set(folders);
}

fn said_or(pick: impl FnOnce(&Folders) -> &PathBuf, default: Option<PathBuf>) -> PathBuf {
    match SAID.get() {
        Some(folders) => pick(folders).clone(),
        None => default.unwrap_or_else(std::env::temp_dir),
    }
}

/// What can be made again: scratch folders and downloaded photos.
pub fn cache() -> PathBuf {
    said_or(|folders| &folders.cache, dirs::cache_dir())
}

/// What the person set up, such as their skills.
pub fn config() -> PathBuf {
    said_or(|folders| &folders.config, dirs::config_dir())
}

pub fn data() -> PathBuf {
    said_or(|folders| &folders.data, dirs::data_dir())
}

pub fn home() -> PathBuf {
    said_or(|folders| &folders.home, dirs::home_dir())
}

/// Where a file the person did not place goes, such as an export.
pub fn downloads() -> PathBuf {
    dirs::download_dir().unwrap_or_else(home)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frontend_that_said_nothing_gets_the_folders_dirs_gives() {
        // No test says its folders, so this process never has.
        assert_eq!(Some(cache()), dirs::cache_dir());
        assert_eq!(Some(config()), dirs::config_dir());
        assert_eq!(Some(home()), dirs::home_dir());
        assert_eq!(Some(downloads()), dirs::download_dir().or(dirs::home_dir()));
    }
}
