//! Scratch copies of attachments, which Quick Look and the desktop's own
//! programs open.
//!
//! A copy can hold what an encrypted message kept from Gmail, so only the
//! person may read it: the folder is 0700 and every file in it 0600. A
//! copy goes when its Quick Look window closes. One handed to another
//! program has no window to wait on, so the copies left from an earlier
//! run go when the next one starts, and a copy of a decrypted file goes
//! when the window that opened it closes, whatever still has it open.

use std::cell::RefCell;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use super::unique_path;

/// The folder the copies go in: the demo's own, so a demo leaves nothing
/// of the person's behind, and otherwise a folder under the cache that
/// the frontend named with `folders::use_these`.
pub fn folder(demo: Option<&Path>) -> PathBuf {
    match demo {
        Some(demo) => demo.join("previews"),
        None => crate::folders::cache()
            .join("penguin-mail")
            .join("previews"),
    }
}

/// Marks a file the mail brought as downloaded from the internet, so
/// Windows warns before it runs a script or an installer. It does nothing
/// elsewhere. A volume with no alternate streams (FAT, exFAT) refuses the
/// mark and the file stays as written.
pub fn mark_from_internet(path: &Path) {
    #[cfg(windows)]
    {
        let mut stream = path.as_os_str().to_owned();
        stream.push(":Zone.Identifier");
        if let Err(err) = fs::write(&stream, "[ZoneTransfer]\r\nZoneId=3\r\n") {
            tracing::debug!("could not mark {} as downloaded: {err}", path.display());
        }
    }
    #[cfg(not(windows))]
    let _ = path;
}

/// Writes `data` under `dir` as `name`, or `name (2)` and so on when that
/// is taken, readable by the person alone. Runs on any thread.
pub fn write(dir: &Path, name: &str, data: &[u8]) -> io::Result<PathBuf> {
    #[cfg(unix)]
    {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
        // A folder an older version made carries the umask's permissions.
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    #[cfg(windows)]
    fs::create_dir_all(dir)?;
    loop {
        let path = unique_path(dir, name);
        let options = {
            let mut options = OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            options.mode(0o600);
            options
        };
        let opened = options.open(&path);
        match opened {
            Ok(mut file) => {
                file.write_all(data)?;
                drop(file);
                mark_from_internet(&path);
                return Ok(path);
            }
            // Another copy took the name between the look and the write.
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    }
}

/// Deletes every copy in `dir`, which only an earlier run can have left.
pub fn sweep(dir: &Path) -> io::Result<()> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err),
    };
    for entry in entries {
        let path = entry?.path();
        if path.is_file() {
            fs::remove_file(&path)?;
        }
    }
    Ok(())
}

/// The copies a window wrote, and which of them came out of encrypted
/// mail.
#[derive(Debug, Default)]
pub struct Scratch {
    kept: RefCell<Vec<(PathBuf, bool)>>,
}

impl Scratch {
    /// Notes a copy written at `path`. `decrypted` marks one whose bytes
    /// Gmail never held.
    pub fn kept(&self, path: PathBuf, decrypted: bool) {
        self.kept.borrow_mut().push((path, decrypted));
    }

    /// Deletes the copy at `path`, once the window showing it has closed.
    ///
    /// Only a copy this one wrote goes: the path comes from the window's
    /// side, and a file the person saved is not ours to delete.
    pub fn forget(&self, path: &Path) {
        let mut kept = self.kept.borrow_mut();
        let before = kept.len();
        kept.retain(|(held, _)| held != path);
        if kept.len() < before {
            remove(path);
        }
    }

    /// Deletes every decrypted copy, as the window that opened them
    /// closes. The rest wait for the next start.
    pub fn forget_decrypted(&self) {
        self.kept.borrow_mut().retain(|(path, decrypted)| {
            if *decrypted {
                remove(path);
            }
            !decrypted
        });
    }

    /// Deletes every copy this one wrote, as the conversation that
    /// previewed them leaves, when no window of ours waits on them.
    pub fn forget_all(&self) {
        for (path, _) in self.kept.take() {
            remove(&path);
        }
    }

    /// How many copies are kept, for tests.
    pub fn count(&self) -> usize {
        self.kept.borrow().len()
    }
}

fn remove(path: &Path) {
    if let Err(err) = fs::remove_file(path)
        && err.kind() != io::ErrorKind::NotFound
    {
        tracing::warn!(error = %err, "could not delete an attachment preview");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A path nobody previewed is not ours to delete, whoever asks.
    #[test]
    fn forgetting_a_path_that_was_never_kept_deletes_nothing() {
        let home = tempfile::tempdir().unwrap();
        let theirs = home.path().join("saved.pdf");
        fs::write(&theirs, b"the person's own file").unwrap();
        let scratch = Scratch::default();
        scratch.forget(&theirs);
        assert!(theirs.exists());
        let ours = home.path().join("preview.pdf");
        fs::write(&ours, b"a copy").unwrap();
        scratch.kept(ours.clone(), false);
        scratch.forget(&ours);
        assert!(!ours.exists());
    }

    #[cfg(unix)]
    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[cfg(unix)]
    #[test]
    fn scratch_files_are_private_and_swept() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join("previews");
        // An older version made the folder with the umask's permissions.
        fs::create_dir(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
        let path = write(&dir, "salary.pdf", b"secret").unwrap();
        assert_eq!(mode(&dir), 0o700);
        assert_eq!(mode(&path), 0o600);
        assert_eq!(fs::read(&path).unwrap(), b"secret");
        sweep(&dir).unwrap();
        assert!(!path.exists());
        assert!(dir.exists(), "the folder stays for the next preview");
        sweep(&home.path().join("never-made")).unwrap();
    }

    #[test]
    fn a_second_preview_of_the_same_name_gets_a_name_of_its_own() {
        let home = tempfile::tempdir().unwrap();
        let first = write(home.path(), "a.png", b"1").unwrap();
        let second = write(home.path(), "a.png", b"2").unwrap();
        assert_ne!(first, second);
        assert_eq!(fs::read(&first).unwrap(), b"1");
        assert_eq!(fs::read(&second).unwrap(), b"2");
    }

    #[test]
    fn a_start_deletes_what_the_last_run_left_behind() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join("previews");
        let left = write(&dir, "old.jpg", b"x").unwrap();
        sweep(&dir).unwrap();
        assert!(!left.exists());
        assert!(dir.exists(), "the folder stays for the next preview");
        sweep(&home.path().join("never-made")).unwrap();
    }

    #[test]
    fn a_preview_goes_when_its_window_closes() {
        let home = tempfile::tempdir().unwrap();
        let scratch = Scratch::default();
        let path = write(home.path(), "photo.jpg", b"x").unwrap();
        scratch.kept(path.clone(), false);
        scratch.forget(&path);
        assert!(!path.exists());
    }

    #[test]
    fn decrypted_previews_go_with_the_window_and_the_rest_wait() {
        let home = tempfile::tempdir().unwrap();
        let scratch = Scratch::default();
        let secret = write(home.path(), "contract.pdf", b"s").unwrap();
        let plain = write(home.path(), "menu.pdf", b"p").unwrap();
        scratch.kept(secret.clone(), true);
        scratch.kept(plain.clone(), false);
        scratch.forget_decrypted();
        assert!(!secret.exists());
        assert!(plain.exists(), "another program may still have it open");
    }

    #[test]
    fn a_conversation_that_leaves_takes_all_its_copies() {
        let home = tempfile::tempdir().unwrap();
        let scratch = Scratch::default();
        let one = write(home.path(), "a.pdf", b"s").unwrap();
        let two = write(home.path(), "b.pdf", b"p").unwrap();
        scratch.kept(one.clone(), true);
        scratch.kept(two.clone(), false);
        scratch.forget_all();
        assert!(!one.exists() && !two.exists());
        assert_eq!(scratch.count(), 0);
    }
}
