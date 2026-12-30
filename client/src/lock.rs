//! The app lock, without a toolkit: the file it keeps, the password and the
//! recovery code, the waits after wrong answers, when being away locks, and
//! what a notification may say while the app is locked.
//!
//! The lock keeps a person at the computer out of the app. It encrypts no
//! mail, and whoever can edit these files can remove it.

use std::io::{self, Write};
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use aws_lc_rs::pbkdf2;
use aws_lc_rs::rand::{SecureRandom, SystemRandom};
use mailrs_domain::translate::gettext;
use serde::{Deserialize, Serialize};

use crate::{event_reminders, notify, tasks};

/// The lock's file, beside the settings file.
pub const FILE: &str = "lock.json";

/// What OWASP asks of PBKDF2 with HMAC-SHA256.
const ROUNDS: NonZeroU32 = NonZeroU32::new(600_000).expect("not zero");

/// The shortest password.
pub const SHORTEST: usize = 4;

/// The recovery code's letters and digits: none of 0, 1, I or O, which read
/// as each other. Thirty-two of them, so a random byte picks one evenly.
const ALPHABET: &[u8; 32] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ";

const CODE_LENGTH: usize = 16;

/// The minutes away that "Lock after" offers.
pub const MINUTES: [u32; 4] = [1, 5, 15, 60];

/// What locks the app on its own. Every choice also locks when the screen
/// does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LockAfter {
    ScreenLocks,
    Minutes(u32),
}

impl LockAfter {
    /// What to go by where the system may not say when the screen locks:
    /// a lock waiting for word that never comes would never shut.
    pub fn in_force(self, hears_screen_lock: bool) -> LockAfter {
        match self {
            LockAfter::ScreenLocks if !hears_screen_lock => LockAfter::Minutes(5),
            chosen => chosen,
        }
    }
}

/// A password or a recovery code as the file keeps it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Hashed {
    salt: [u8; 16],
    hash: [u8; 32],
}

impl Hashed {
    fn of(rounds: NonZeroU32, secret: &str) -> Hashed {
        let salt = random();
        let mut hash = [0; 32];
        pbkdf2::derive(
            pbkdf2::PBKDF2_HMAC_SHA256,
            rounds,
            &salt,
            secret.as_bytes(),
            &mut hash,
        );
        Hashed { salt, hash }
    }

    fn matches(&self, rounds: NonZeroU32, secret: &str) -> bool {
        pbkdf2::verify(
            pbkdf2::PBKDF2_HMAC_SHA256,
            rounds,
            &self.salt,
            secret.as_bytes(),
            &self.hash,
        )
        .is_ok()
    }
}

fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    SystemRandom::new()
        .fill(&mut bytes)
        .expect("the system gives random bytes");
    bytes
}

/// A lock that is on. Hashing takes a while on purpose, so [`Lock::new`],
/// [`Lock::opens`] and the rest run off the window's thread.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Lock {
    rounds: NonZeroU32,
    password: Hashed,
    code: Hashed,
    pub after: LockAfter,
    pub fingerprint: bool,
}

/// What the lock's file says.
#[derive(Debug, Clone, PartialEq)]
pub enum State {
    Off,
    On(Lock),
    /// A file is there and does not read, so the app stays locked.
    Broken(PathBuf),
}

/// Reads the lock. Only a missing file means off.
pub fn load(path: &Path) -> State {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return State::Off,
        Err(err) => {
            tracing::warn!(path = %path.display(), error = %err, "the lock's file does not read");
            return State::Broken(path.to_path_buf());
        }
    };
    match serde_json::from_str(&text) {
        Ok(lock) => State::On(lock),
        Err(err) => {
            tracing::warn!(path = %path.display(), error = %err, "the lock's file does not parse");
            State::Broken(path.to_path_buf())
        }
    }
}

impl Lock {
    /// A lock on `password`, and the recovery code to show once.
    pub fn new(password: &str) -> (Lock, String) {
        let code = new_code();
        let lock = Lock {
            rounds: ROUNDS,
            password: Hashed::of(ROUNDS, password),
            code: Hashed::of(ROUNDS, &code),
            after: LockAfter::ScreenLocks,
            fingerprint: true,
        };
        (lock, grouped(&code))
    }

    pub fn opens(&self, password: &str) -> bool {
        self.password.matches(self.rounds, password)
    }

    /// Whether `code` is the recovery code, however it was typed: in either
    /// case, with or without its spaces or dashes.
    pub fn recovers(&self, code: &str) -> bool {
        let code: String = code
            .chars()
            .filter(|c| !c.is_whitespace() && *c != '-')
            .map(|c| c.to_ascii_uppercase())
            .collect();
        self.code.matches(self.rounds, &code)
    }

    pub fn with_password(mut self, password: &str) -> Lock {
        self.password = Hashed::of(self.rounds, password);
        self
    }

    /// A new recovery code in place of the old one, which stops working.
    pub fn with_new_code(mut self) -> (Lock, String) {
        let code = new_code();
        self.code = Hashed::of(self.rounds, &code);
        (self, grouped(&code))
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        let text = serde_json::to_string(self).map_err(io::Error::other)?;
        crate::settings::write_private(path, &text)
    }
}

fn new_code() -> String {
    random::<CODE_LENGTH>()
        .iter()
        .map(|byte| char::from(ALPHABET[usize::from(byte % 32)]))
        .collect()
}

/// The code in fours, as it is shown and written down.
fn grouped(code: &str) -> String {
    code.as_bytes()
        .chunks(4)
        .map(|four| String::from_utf8_lossy(four))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The recovery code in a file of the person's choosing, which only they
/// can read. Written to that very path, as an export is: a sandbox's portal
/// hands out the one file, and no room beside it to rename from.
pub fn save_code(path: &Path, code: &str) -> io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(false);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(path)?;
    // A file that was there keeps its mode until told. A disk with no modes,
    // as a USB stick has none, refuses and still takes the code.
    #[cfg(unix)]
    let _ = file.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o600));
    file.set_len(0)?;
    writeln!(file, "{code}")?;
    file.sync_all()
}

/// Wrong answers in a row, for the password and the recovery code together.
/// Kept in memory only.
#[derive(Debug, Default)]
pub struct Tries {
    wrong: u32,
    until: Option<Instant>,
}

impl Tries {
    /// The answers allowed before each further one has to wait.
    const FREE: u32 = 5;
    const FIRST: Duration = Duration::from_secs(5);
    const LONGEST: Duration = Duration::from_secs(5 * 60);

    pub fn wrong(&mut self, now: Instant) {
        self.wrong = self.wrong.saturating_add(1);
        if let Some(over) = self.wrong.checked_sub(Self::FREE) {
            let wait = Self::FIRST * (1 << over.min(10));
            self.until = Some(now + wait.min(Self::LONGEST));
        }
    }

    pub fn right(&mut self) {
        *self = Tries::default();
    }

    /// How long until the next answer is looked at.
    pub fn wait(&self, now: Instant) -> Option<Duration> {
        self.until
            .and_then(|until| until.checked_duration_since(now))
            .filter(|left| !left.is_zero())
    }
}

/// Whether nobody has touched the app for as long as `after` allows. The
/// monotonic clock stops while the computer sleeps, so the wall clock is
/// read too and the longer of the two counts.
pub fn away_too_long(after: LockAfter, idle_mono: Duration, idle_wall: Duration) -> bool {
    match after {
        LockAfter::ScreenLocks => false,
        LockAfter::Minutes(minutes) => {
            idle_mono.max(idle_wall) >= Duration::from_secs(u64::from(minutes) * 60)
        }
    }
}

/// The id of the one new-mail notice that stands while the app is locked.
pub const MAIL_NOTICE: &str = "locked-mail";

fn unlock_to_see() -> String {
    gettext("Unlock Penguin Mail to see it")
}

/// `notice` without a word of who wrote or what, and no buttons. Where a
/// click leads is kept.
pub fn locked_mail(notice: notify::Notice) -> notify::Notice {
    notify::Notice {
        title: gettext("New mail"),
        subtitle: String::new(),
        body: unlock_to_see(),
        buttons: Vec::new(),
        ..notice
    }
}

pub fn locked_event(notice: event_reminders::notice::Notice) -> event_reminders::notice::Notice {
    event_reminders::notice::Notice {
        title: gettext("Event reminder"),
        body: unlock_to_see(),
        buttons: Vec::new(),
        ..notice
    }
}

/// A task's notice has Mark Done and Snooze added by the host, which
/// leaves them off while the app is locked.
pub fn locked_task(notice: tasks::reminding::Notice) -> tasks::reminding::Notice {
    tasks::reminding::Notice {
        title: gettext("Task reminder"),
        body: unlock_to_see(),
        ..notice
    }
}

/// What a tool call from another app gets back while the app is locked.
pub const REFUSED: &str = "Penguin Mail is locked. Unlock it and try again.";

#[cfg(test)]
mod tests {
    use super::*;

    fn saved() -> (tempfile::TempDir, PathBuf, Lock, String) {
        let dir = tempfile::tempdir().expect("a temporary folder");
        let path = dir.path().join(FILE);
        let (lock, code) = Lock::new("correct horse");
        lock.save(&path).expect("the lock saves");
        (dir, path, lock, code)
    }

    #[test]
    fn a_saved_lock_opens_to_its_password_and_no_other() {
        let (_dir, path, ..) = saved();
        let State::On(lock) = load(&path) else {
            panic!("the lock should be on");
        };
        assert!(lock.opens("correct horse"));
        assert!(!lock.opens("Correct horse"));
        assert!(!lock.opens(""));
    }

    #[test]
    fn the_file_holds_neither_the_password_nor_the_code() {
        let (_dir, path, _, code) = saved();
        let text = std::fs::read_to_string(&path).expect("the file reads");
        assert!(!text.contains("correct horse"));
        assert!(!text.contains(&code.replace(' ', "")));
        assert!(!text.contains(&code[..4]) || !text.contains(&code[5..9]));
    }

    #[test]
    fn the_code_opens_however_it_is_typed_and_a_new_one_stops_it() {
        let (_dir, _, lock, code) = saved();
        assert_eq!(code.len(), 19, "four groups of four");
        assert!(lock.recovers(&code.to_lowercase().replace(' ', "-")));

        let (lock, new) = lock.with_new_code();

        assert!(lock.recovers(&new));
        assert!(!lock.recovers(&code));
    }

    #[test]
    fn a_new_password_keeps_the_recovery_code() {
        let (_dir, _, lock, code) = saved();

        let lock = lock.with_password("battery staple");

        assert!(lock.opens("battery staple"));
        assert!(!lock.opens("correct horse"));
        assert!(lock.recovers(&code));
    }

    #[test]
    fn only_a_missing_file_means_off() {
        let (_dir, path, ..) = saved();
        let text = std::fs::read_to_string(&path).expect("the file reads");
        std::fs::write(&path, &text[..text.len() / 2]).expect("the file writes");
        assert_eq!(load(&path), State::Broken(path.clone()));

        std::fs::remove_file(&path).expect("the file goes");
        assert_eq!(load(&path), State::Off);
    }

    #[cfg(unix)]
    #[test]
    fn only_its_owner_reads_the_file() {
        use std::os::unix::fs::PermissionsExt;

        let (_dir, path, ..) = saved();
        let mode = std::fs::metadata(&path).expect("it is there").permissions();
        assert_eq!(mode.mode() & 0o777, 0o600);
    }

    #[test]
    fn five_wrong_answers_are_free_and_the_waits_after_double_up_to_five_minutes() {
        let now = Instant::now();
        let mut tries = Tries::default();
        let waits: Vec<u64> = (0..16)
            .map(|_| {
                tries.wrong(now);
                tries.wait(now).map_or(0, |left| left.as_secs())
            })
            .collect();
        assert_eq!(
            waits,
            [0, 0, 0, 0, 5, 10, 20, 40, 80, 160, 300, 300, 300, 300, 300, 300]
        );
        tries.right();
        assert_eq!(tries.wait(now), None);
    }

    #[test]
    fn time_asleep_counts_as_time_away() {
        let after = LockAfter::Minutes(5);
        let second = Duration::from_secs(1);
        let hour = Duration::from_secs(3600);
        assert!(away_too_long(after, second, hour));
        assert!(away_too_long(after, hour, Duration::ZERO), "a clock set back");
        assert!(!away_too_long(after, second, second));
        assert!(!away_too_long(LockAfter::ScreenLocks, hour, hour));
    }

    #[test]
    fn without_word_of_the_screen_the_lock_shuts_after_five_minutes() {
        let screen = LockAfter::ScreenLocks;
        assert_eq!(screen.in_force(false), LockAfter::Minutes(5));
        assert_eq!(screen.in_force(true), screen);
        let hour = LockAfter::Minutes(60);
        assert_eq!(hour.in_force(false), hour);
    }

    #[test]
    fn a_locked_notice_says_nothing_of_who_what_or_where() {
        let event = locked_event(event_reminders::notice::Notice {
            id: "e".into(),
            title: "Dentist".into(),
            body: "Ana, Main Street".into(),
            buttons: vec![event_reminders::notice::Button::Snooze],
            target: "k".into(),
        });
        assert_eq!(
            (event.title.as_str(), event.id.as_str(), event.target.as_str()),
            ("Event reminder", "e", "k")
        );
        assert_eq!(event.body, "Unlock Penguin Mail to see it");
        assert!(event.buttons.is_empty());

        let task = locked_task(tasks::reminding::Notice {
            task: 7,
            id: "t".into(),
            title: "Task: call Ana".into(),
            body: "From Ana".into(),
        });
        assert_eq!((task.task, task.title.as_str()), (7, "Task reminder"));
        assert_eq!(task.body, "Unlock Penguin Mail to see it");
    }

    #[test]
    fn the_saved_code_replaces_a_file_and_only_its_owner_reads_it() {
        let dir = tempfile::tempdir().expect("a temporary folder");
        let path = dir.path().join("code.txt");
        std::fs::write(&path, "a longer text that was there before\n").expect("writes");
        #[cfg(unix)]
        std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o644))
            .expect("sets the mode");

        save_code(&path, "ABCD EFGH").expect("saves");

        assert_eq!(std::fs::read_to_string(&path).expect("reads"), "ABCD EFGH\n");
        #[cfg(unix)]
        {
            let mode = std::os::unix::fs::PermissionsExt::mode(
                &std::fs::metadata(&path).expect("metadata").permissions(),
            );
            assert_eq!(mode & 0o777, 0o600);
        }
        // Nothing is left beside it.
        assert_eq!(std::fs::read_dir(dir.path()).expect("lists").count(), 1);
    }
}
