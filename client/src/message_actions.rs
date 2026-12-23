//! Message actions: programs the person names in Preferences, which a
//! message can be handed to from its menu or from the More menu.
//!
//! The program gets the message as an `.eml` file, the RFC 822 bytes the
//! server holds, named by `%f` in its arguments. Its headers come as
//! environment variables too, so a short script need not read MIME. No
//! shell runs between the app and the program, and nothing from the
//! message ever becomes a word of the command line, so a subject cannot
//! smuggle in a command.
//!
//! The exit status says whether the hand-off worked. On success the
//! program may answer on its standard output with one line, a JSON object
//! (the reply, see [`Reply`]) with words for the toast and a few
//! follow-ups the window carries out the way a press of its own buttons
//! would. The reply is read as untrusted: keys outside the list are left
//! out with a line in the log, and none of them can run anything.
//!
//! New mail can run an action too, with nobody watching. Those runs go one
//! after another, never on old mail ([`fresh`]), and their replies change
//! mail through the engine ([`changes`]), since no window need be open.
//!
//! A program a person started never outlives the window: [`stop_picked`]
//! ends those runs, with the processes they started, and takes their files
//! away. One that new mail started goes on in the tray until the app
//! quits, in [`stop_all`]. A file a crash left behind goes at the next
//! start, in [`sweep`].

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use mailrs_domain::{Address, EpochMillis, FlagColor, Label, LabelKind, MessageMeta, Role};
use mailrs_sync::{MailAction, TriageAction};
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};

use crate::assistant::run::future_instant;
use crate::offered::Filing;
use crate::packaging::Packaging;

pub mod follow_up;
pub mod form;
pub mod hand;
pub mod new_mail;
pub mod words;

pub use crate::settings::message_actions::MessageAction;

/// How long a program may take before the app stops it and says so.
pub const TIMEOUT: Duration = Duration::from_secs(120);

/// How many runs new mail may leave waiting for their turn. Mail past it
/// is left out, so a flood of it cannot keep programs running for days.
pub const MOST_WAITING: usize = 200;

/// How old a new message may be to run an action. An account catching up
/// after a week away still counts, and old mail that turns up in an inbox,
/// such as an archive somebody imports, does not.
const FRESH: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// The word, or part of a word, that stands for the message's file.
const FILE: &str = "%f";

/// The reply format this app reads. A reply naming a later one is still
/// read for the keys this one knows.
pub const REPLY_VERSION: u64 = 1;

/// The most characters of a program's words a toast carries.
const SAID_CHARS: usize = 200;

/// The most a program's reply may be. A longer one is no reply at all.
const REPLY_BYTES: usize = 64 * 1024;

/// How much of the end of a program's errors is kept.
const ERROR_BYTES: usize = 4 * 1024;

/// How long to wait for the rest of the output once the program has
/// ended. A process it left behind can hold the pipes open for good.
const LAST_WORDS: Duration = Duration::from_millis(500);

/// Whether a build for `packaging` can start programs of this computer. A
/// Flatpak and a snap see only the programs inside their own sandbox.
pub fn runs_in(packaging: Packaging) -> bool {
    packaging.sandbox_name().is_none()
}

/// The folder the messages' files are written to.
pub fn folder() -> PathBuf {
    crate::folders::cache()
        .join(mailrs_sync::config::DIR_NAME)
        .join("message-actions")
}

/// What hands a message to an action. The program learns which one as
/// `event` in the payload on its standard input and as
/// `PENGUIN_MAIL_EVENT`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// The person picks the action from a message's menu, the More menu or
    /// a list row's menu.
    Menu,
    /// A new message is in an inbox once the local rules had it.
    NewMail,
    /// The person presses Send Test Message in the action's dialog. The
    /// reply changes nothing.
    Test,
}

impl Event {
    /// The name the payload and `PENGUIN_MAIL_EVENT` give it.
    pub fn name(self) -> &'static str {
        match self {
            Event::Menu => "menu",
            Event::NewMail => "new_mail",
            Event::Test => "test",
        }
    }
}

/// What a program learns about the message besides its bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Facts {
    /// What handed the message over.
    pub event: Event,
    /// The `Message-ID` header, or empty when the message has none.
    pub message_id: String,
    pub from: String,
    pub to: String,
    pub cc: String,
    pub subject: String,
    /// When the message was sent, as RFC 3339 in UTC.
    pub date: String,
    /// The address of the account the message is in.
    pub account: String,
    /// The mailbox it was picked from, as the window names it.
    pub mailbox: String,
}

impl Facts {
    pub fn of(event: Event, meta: &MessageMeta, account: &str, mailbox: &str) -> Facts {
        Facts {
            event,
            message_id: meta.rfc822_msgid.clone().unwrap_or_default(),
            from: meta.from.as_ref().map(written).unwrap_or_default(),
            to: meta.to.iter().map(written).collect::<Vec<_>>().join(", "),
            cc: meta.cc.iter().map(written).collect::<Vec<_>>().join(", "),
            subject: meta.subject.clone(),
            date: chrono::DateTime::from_timestamp_millis(meta.date)
                .map(|date| date.to_rfc3339())
                .unwrap_or_default(),
            account: account.to_string(),
            mailbox: mailbox.to_string(),
        }
    }

    /// The variables the program runs with, beside the action's own.
    fn environment(&self, file: &Path) -> Vec<(&'static str, String)> {
        [
            ("PENGUIN_MAIL_EVENT", self.event.name().to_string()),
            ("PENGUIN_MAIL_FILE", file.to_string_lossy().into_owned()),
            ("PENGUIN_MAIL_MESSAGE_ID", self.message_id.clone()),
            ("PENGUIN_MAIL_FROM", self.from.clone()),
            ("PENGUIN_MAIL_TO", self.to.clone()),
            ("PENGUIN_MAIL_CC", self.cc.clone()),
            ("PENGUIN_MAIL_SUBJECT", self.subject.clone()),
            ("PENGUIN_MAIL_DATE", self.date.clone()),
            ("PENGUIN_MAIL_ACCOUNT", self.account.clone()),
            ("PENGUIN_MAIL_MAILBOX", self.mailbox.clone()),
        ]
        .into_iter()
        // A variable cannot hold a NUL, and one in a header would stop
        // the program from starting at all.
        .map(|(name, value)| (name, cut_variable(value.replace('\0', ""))))
        .collect()
    }
}

impl Facts {
    /// The payload on the program's standard input: one JSON object
    /// naming the event, the file and the message, so one program can take
    /// several events and read them the way a webhook reads its body.
    pub fn payload(&self, file: &Path) -> String {
        serde_json::json!({
            "version": REPLY_VERSION,
            "event": self.event.name(),
            "file": file.to_string_lossy(),
            "account": self.account,
            "mailbox": self.mailbox,
            "message": {
                "message_id": self.message_id,
                "from": self.from,
                "to": self.to,
                "cc": self.cc,
                "subject": self.subject,
                "date": self.date,
            },
        })
        .to_string()
    }
}

/// The most a variable holds. Linux refuses to start a program with one
/// over 128 KB and Windows takes 32,767 characters, so a message with
/// thousands of recipients would not start at all. The payload on
/// standard input keeps the full value.
const VARIABLE_BYTES: usize = 16 * 1024;

/// `value` cut to `VARIABLE_BYTES`, after the last whole recipient when it
/// is a list of them.
fn cut_variable(value: String) -> String {
    if value.len() <= VARIABLE_BYTES {
        return value;
    }
    let mut end = VARIABLE_BYTES;
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    let kept = &value[..end];
    kept[..kept.rfind(", ").unwrap_or(end)].to_string()
}

/// An address as a header writes it: `Ana <ana@example.com>`.
fn written(address: &Address) -> String {
    match address
        .name
        .as_deref()
        .filter(|name| !name.trim().is_empty())
    {
        Some(name) => format!("{name} <{}>", address.email),
        None => address.email.clone(),
    }
}

/// The message a run hands over out of `messages`, a thread's stored
/// messages oldest first: the one `message_id` names, or with none, the
/// newest one that is not an unsent draft, as Reply picks it.
pub fn pick(messages: Vec<MessageMeta>, message_id: Option<&str>) -> Option<MessageMeta> {
    match message_id {
        Some(id) => messages.into_iter().find(|m| m.id == id),
        // An unsent draft of the person's own is not the conversation's
        // news, as Reply skips it too.
        None => {
            let newest = messages.iter().rposition(|m| !m.in_role(Role::Drafts));
            match newest {
                Some(at) => messages.into_iter().nth(at),
                None => messages.into_iter().last(),
            }
        }
    }
}

/// The action's arguments with `%f` put in for the file.
pub fn arguments(action: &MessageAction, file: &Path) -> Vec<String> {
    let file = file.to_string_lossy();
    action
        .args
        .iter()
        .map(|arg| arg.replace(FILE, &file))
        .collect()
}

/// How one run ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The program exited with status 0, saying this.
    Done(Reply),
    /// It exited with another status, or was ended by a signal when
    /// `code` is `None`. `said` is the last line it wrote to its errors.
    Failed {
        code: Option<i32>,
        said: Option<String>,
    },
    /// It ran past [`TIMEOUT`] and was stopped.
    TimedOut,
    /// It never started: the file could not be written or the program
    /// could not be run, for this reason.
    NotStarted(String),
    /// [`stop_all`] ended it, or came before it could start.
    Stopped,
}

/// The programs running now, for [`stop_all`].
static RUNNING: Mutex<Running> = Mutex::new(Running {
    stops: 0,
    quits: 0,
    programs: Vec::new(),
});

struct Running {
    /// How often the runs a person started were stopped, which tells one
    /// asked for before the last time from one asked for since.
    stops: u64,
    /// The same for every run, whatever started it.
    quits: u64,
    programs: Vec<Program>,
}

struct Program {
    /// Its process id, and on Unix its process group's.
    id: u32,
    file: PathBuf,
    /// A person started it, rather than new mail.
    picked: bool,
}

fn running() -> MutexGuard<'static, Running> {
    RUNNING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Leave to run programs, until they are next stopped. Taken when a run
/// is asked for, so a selection still being worked through when the
/// window closes starts no more of them.
#[derive(Debug, Clone, Copy)]
pub struct Leave {
    /// `None` for a run of new mail, which the window's closing leaves be.
    stops: Option<u64>,
    quits: u64,
}

impl Leave {
    /// For a run a person asks for: until the window closes.
    pub fn now() -> Leave {
        let running = running();
        Leave {
            stops: Some(running.stops),
            quits: running.quits,
        }
    }

    /// For a run new mail starts: until the app quits.
    pub fn until_quit() -> Leave {
        Leave {
            stops: None,
            quits: running().quits,
        }
    }

    fn holds(self, running: &Running) -> bool {
        self.quits == running.quits && self.stops.is_none_or(|stops| stops == running.stops)
    }
}

/// Ends every program an action started, with the processes it started in
/// turn, and takes their files away, before this returns: the app may be
/// about to exit.
pub fn stop_all() {
    let mut running = running();
    running.quits += 1;
    running.stop(|_| true);
}

/// Ends the programs a person started, as [`stop_all`] ends every one, and
/// leaves the ones new mail started: the window closed, and the app may
/// stay in the tray.
pub fn stop_picked() {
    let mut running = running();
    running.stops += 1;
    running.stop(|program| program.picked);
}

impl Running {
    fn stop(&mut self, which: impl Fn(&Program) -> bool) {
        for program in self.programs.extract_if(.., |program| which(program)) {
            kill(program.id);
            let _ = std::fs::remove_file(&program.file);
        }
    }
}

/// Ends the program `id` and the processes it started.
#[cfg(unix)]
fn kill(id: u32) {
    // 0 would reach this app's own group.
    let Ok(group @ 1..) = i32::try_from(id) else {
        return;
    };
    // SAFETY: `kill` takes no pointers. The program leads a group of its
    // own, so the negative id reaches it and what it started, and nothing
    // of this app.
    unsafe {
        libc::kill(-group, libc::SIGKILL);
    }
}

#[cfg(windows)]
fn kill(id: u32) {
    use std::os::windows::process::CommandExt;
    if id == 0 {
        return;
    }
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let ended = std::process::Command::new("taskkill")
        .args(["/T", "/F", "/PID", &id.to_string()])
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    if let Err(err) = ended {
        tracing::warn!(%err, "could not stop a message action's program");
    }
}

/// Takes away the files a crash left in `folder`. Only for the start of
/// the app, when no program runs yet.
pub fn sweep(folder: &Path) {
    let Ok(files) = std::fs::read_dir(folder) else {
        return;
    };
    for file in files.flatten() {
        let name = file.file_name();
        let name = name.to_string_lossy();
        if name.starts_with("message-") && name.ends_with(".eml") {
            let _ = std::fs::remove_file(file.path());
        }
    }
}

/// Hands `raw` to `action` in a file under `folder`, waits up to
/// `timeout` for it, and takes the file away again.
pub async fn run(
    action: &MessageAction,
    raw: &[u8],
    facts: &Facts,
    folder: &Path,
    timeout: Duration,
    leave: Leave,
) -> Outcome {
    let file = match Handed::write(folder, raw).await {
        Ok(file) => file,
        Err(err) => return Outcome::NotStarted(err.to_string()),
    };
    let start = |program: &str| {
        let mut command = tokio::process::Command::new(program);
        command
            .args(arguments(action, &file.path))
            .envs(&action.env)
            .envs(facts.environment(&file.path))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        // A group of its own, so stopping it reaches what it started too.
        #[cfg(unix)]
        command.process_group(0);
        // An app started from the Finder gets a PATH without Homebrew's
        // folder, for its own search and for the program's.
        #[cfg(target_os = "macos")]
        if !action.env.contains_key("PATH") {
            command.env("PATH", mailrs_pgp::gnupg::search_path());
        }
        // No console window opens beside the app.
        #[cfg(windows)]
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        command.spawn()
    };
    let (mut child, id) = {
        // Held from the check to the entry, so `stop_all` either keeps the
        // program from starting or finds it in the list.
        let mut running = running();
        if !leave.holds(&running) {
            return Outcome::Stopped;
        }
        #[allow(unused_mut)]
        let mut started = start(&action.command);
        // Windows runs a `.cmd` or `.bat` script only by its full name.
        #[cfg(windows)]
        if matches!(&started, Err(err) if err.kind() == std::io::ErrorKind::NotFound)
            && let Some(script) = mailrs_ai::mcp::script_for(&action.command)
        {
            started = start(&script);
        }
        let child = match started {
            Ok(child) => child,
            Err(err) => return Outcome::NotStarted(err.to_string()),
        };
        // A program that has already ended has no id, and there is
        // nothing left to stop.
        let id = child.id().unwrap_or_default();
        running.programs.push(Program {
            id,
            file: file.path.clone(),
            picked: leave.stops.is_some(),
        });
        (child, id)
    };
    // The payload is written beside the wait, so a program that never
    // reads its input cannot stall the run on a full pipe. It may also
    // close its input early, and that is no failure.
    if let Some(mut input) = child.stdin.take() {
        let payload = facts.payload(&file.path);
        tokio::spawn(async move {
            let _ = input.write_all(payload.as_bytes()).await;
        });
    }
    let said = Output::collect(child.stdout.take(), Keep::Start(REPLY_BYTES));
    let errors = Output::collect(child.stderr.take(), Keep::End(ERROR_BYTES));
    let ended = tokio::time::timeout(timeout, child.wait()).await;
    let stopped = {
        let mut running = running();
        let before = running.programs.len();
        running.programs.retain(|program| program.id != id);
        running.programs.len() == before
    };
    match ended {
        _ if stopped => Outcome::Stopped,
        Err(_) => {
            kill(id);
            let _ = child.wait().await;
            Outcome::TimedOut
        }
        Ok(Err(err)) => Outcome::Failed {
            code: None,
            said: Some(err.to_string()),
        },
        Ok(Ok(status)) if status.success() => match said.finish().await {
            Some(said) => Outcome::Done(read_reply(&said)),
            None => {
                tracing::warn!("a message action printed too much to be a reply");
                Outcome::Done(Reply::default())
            }
        },
        Ok(Ok(status)) => Outcome::Failed {
            code: status.code(),
            said: errors.finish().await.as_deref().and_then(last_line),
        },
    }
}

/// Which part of a program's output is kept.
#[derive(Clone, Copy)]
enum Keep {
    /// All of it up to this many bytes, and nothing of a longer one.
    Start(usize),
    /// The last bytes, this many.
    End(usize),
}

/// One of a program's output pipes, read to its end so the program never
/// waits on a full one, and kept only up to a limit.
struct Output {
    kept: Arc<Mutex<Kept>>,
    reading: tokio::task::JoinHandle<()>,
}

#[derive(Default)]
struct Kept {
    bytes: Vec<u8>,
    too_long: bool,
}

impl Output {
    fn collect(pipe: Option<impl AsyncRead + Unpin + Send + 'static>, keep: Keep) -> Output {
        let kept = Arc::new(Mutex::new(Kept::default()));
        let into = Arc::clone(&kept);
        let reading = tokio::spawn(async move {
            let Some(mut pipe) = pipe else { return };
            let mut chunk = [0; 4096];
            while let Ok(read @ 1..) = pipe.read(&mut chunk).await {
                into.lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner())
                    .take(&chunk[..read], keep);
            }
        });
        Output { kept, reading }
    }

    /// What the program wrote, or `None` when it was longer than a
    /// [`Keep::Start`] allows.
    async fn finish(mut self) -> Option<String> {
        if tokio::time::timeout(LAST_WORDS, &mut self.reading)
            .await
            .is_err()
        {
            self.reading.abort();
        }
        let kept = self
            .kept
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        (!kept.too_long).then(|| String::from_utf8_lossy(&kept.bytes).into_owned())
    }
}

impl Kept {
    fn take(&mut self, chunk: &[u8], keep: Keep) {
        match keep {
            Keep::Start(most) => {
                if self.too_long || self.bytes.len() + chunk.len() > most {
                    self.too_long = true;
                    self.bytes = Vec::new();
                } else {
                    self.bytes.extend_from_slice(chunk);
                }
            }
            Keep::End(most) => {
                self.bytes.extend_from_slice(chunk);
                let over = self.bytes.len().saturating_sub(most);
                self.bytes.drain(..over);
            }
        }
    }
}

/// The message's file, which goes when this is dropped.
struct Handed {
    path: PathBuf,
}

impl Handed {
    /// Writes `raw` to a new file only this user can read, under a name
    /// nobody can guess, in `folder`, which only this user can open.
    async fn write(folder: &Path, raw: &[u8]) -> std::io::Result<Handed> {
        tokio::fs::create_dir_all(folder).await?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            tokio::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o700)).await?;
        }
        let path = folder.join(format!("message-{:016x}.eml", rand::random::<u64>()));
        let mut options = tokio::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        options.mode(0o600);
        let mut file = options.open(&path).await?;
        let handed = Handed { path };
        file.write_all(raw).await?;
        file.flush().await?;
        Ok(handed)
    }
}

impl Drop for Handed {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// What a program answered on its standard output. Every field is
/// optional, and a program that prints nothing asks for nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reply {
    /// Words for the toast in place of the app's own.
    pub toast: Option<String>,
    /// A label to add, by the name the sidebar shows.
    pub label: Option<String>,
    /// A label to take off, by the same name.
    pub remove_label: Option<String>,
    /// A flag to put on in this colour, or `Some(None)` to take it off.
    pub flag: Option<Option<FlagColor>>,
    /// Mark the message read, or unread for `false`.
    pub mark_read: Option<bool>,
    /// Words to open a reply to the message with. The person sends it, or
    /// does not: nothing here sends mail.
    pub draft_reply: Option<String>,
    /// Mark the message as junk, or as not junk for `false`.
    pub junk: Option<bool>,
    /// The folder or label to move the message to, by the name the sidebar
    /// shows.
    pub move_to: Option<String>,
    /// Archive the conversation and bring it back to the inbox then.
    pub remind: Option<EpochMillis>,
    /// Archive the message.
    pub archive: bool,
}

/// Where a reply asks for its message to go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Destination<'a> {
    Junk,
    NotJunk,
    /// The folder or label with this name.
    Named(&'a str),
    /// Out of the inbox until this moment.
    Later(EpochMillis),
    Archive,
}

impl Reply {
    /// The one place the message goes. A message can only go to one, so of
    /// several asked for, junk wins over a folder, a folder over a
    /// reminder and a reminder over the archive.
    pub fn destination(&self) -> Option<Destination<'_>> {
        let junk = self.junk.map(|junk| match junk {
            true => Destination::Junk,
            false => Destination::NotJunk,
        });
        junk.or_else(|| self.move_to.as_deref().map(Destination::Named))
            .or_else(|| self.remind.map(Destination::Later))
            .or_else(|| self.archive.then_some(Destination::Archive))
    }
}

/// Whether `message` is new enough at `now` for new mail to run an action
/// on it, and still where new mail lands.
pub fn fresh(message: &MessageMeta, now: EpochMillis) -> bool {
    message.in_role(Role::Inbox) && now - message.date <= FRESH.as_millis() as EpochMillis
}

/// The label or folder of the person's own in `labels` that `name` names.
pub fn label_named<'a>(labels: &'a [Label], name: &str) -> Option<&'a Label> {
    labels
        .iter()
        .find(|label| label.kind == LabelKind::User && label.name.eq_ignore_ascii_case(name))
}

/// What a reply asks for, as changes the engine makes with no window open.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Changes {
    /// In the order to make them.
    pub actions: Vec<MailAction>,
    /// The names the account has no label or folder for.
    pub missing: Vec<String>,
}

/// What `reply` asks for on a new message in the inbox of an account with
/// these `labels`, which `filing` says are labels or folders. A draft is
/// left out: mail from a stranger must not open a window by itself. So is
/// not junk, since a message in the inbox is none.
pub fn changes(reply: &Reply, labels: &[Label], filing: Filing) -> Changes {
    let mut changes = Changes::default();
    let named = |name: &str| label_named(labels, name).map(|label| label.id.clone());
    let label_of = |name: &str| named(name).filter(|_| filing == Filing::Labels);
    if let Some(name) = &reply.label {
        match label_of(name) {
            Some(id) => changes.triage(TriageAction::AddLabel(id)),
            None => changes.missing.push(name.clone()),
        }
    }
    if let Some(name) = &reply.remove_label {
        match label_of(name) {
            Some(id) => changes.triage(TriageAction::RemoveLabel(id)),
            None => changes.missing.push(name.clone()),
        }
    }
    if let Some(color) = reply.flag {
        changes.actions.push(MailAction::Flag(color));
    }
    match reply.mark_read {
        Some(true) => changes.triage(TriageAction::MarkRead),
        Some(false) => changes.triage(TriageAction::MarkUnread),
        None => {}
    }
    match reply.destination() {
        Some(Destination::Junk) => changes.triage(TriageAction::Junk),
        Some(Destination::Named(name)) => match (named(name), filing) {
            // Out of the inbox and under the label, as a drop on it does.
            (Some(id), Filing::Labels) => {
                changes.triage(TriageAction::AddLabel(id));
                changes.triage(TriageAction::Archive);
            }
            (Some(id), _) => changes.triage(TriageAction::MoveTo(id)),
            (None, _) => changes.missing.push(name.to_string()),
        },
        Some(Destination::Later(at)) => changes.actions.push(MailAction::Remind { at }),
        Some(Destination::Archive) => changes.triage(TriageAction::Archive),
        Some(Destination::NotJunk) | None => {}
    }
    changes
}

impl Changes {
    fn triage(&mut self, action: TriageAction) {
        self.actions.push(MailAction::Triage(action));
    }
}

/// Reads a program's standard output. One line that is a JSON object is a
/// [`Reply`], and anything else is no reply at all.
pub fn read_reply(stdout: &str) -> Reply {
    let text = stdout.trim();
    if text.is_empty() {
        return Reply::default();
    }
    match serde_json::from_str::<Value>(text) {
        Ok(Value::Object(keys)) if text.lines().count() == 1 => reply_of(keys),
        _ => {
            tracing::warn!("a message action printed something that is not a one-line reply");
            Reply::default()
        }
    }
}

fn reply_of(keys: serde_json::Map<String, Value>) -> Reply {
    let mut reply = Reply::default();
    for (key, value) in keys {
        let read = match (key.as_str(), &value) {
            ("version", Value::Number(version)) => {
                if version.as_u64() != Some(REPLY_VERSION) {
                    tracing::warn!(%version, "a message action replied in a later format");
                }
                true
            }
            ("toast", Value::String(words)) => {
                reply.toast = Some(cleaned(words)).filter(|words| !words.is_empty());
                true
            }
            ("label", Value::String(name)) if !name.trim().is_empty() => {
                reply.label = Some(name.trim().to_string());
                true
            }
            ("remove_label", Value::String(name)) if !name.trim().is_empty() => {
                reply.remove_label = Some(name.trim().to_string());
                true
            }
            ("remind", Value::String(when)) => match future_instant(when) {
                Ok(at) => {
                    reply.remind = Some(at);
                    true
                }
                Err(_) => false,
            },
            ("flag", Value::String(color)) if color == "none" => {
                reply.flag = Some(None);
                true
            }
            ("flag", Value::String(color)) => match color.parse() {
                Ok(color) => {
                    reply.flag = Some(Some(color));
                    true
                }
                Err(_) => false,
            },
            ("mark_read", Value::Bool(read)) => {
                reply.mark_read = Some(*read);
                true
            }
            ("draft_reply", Value::String(words)) if !words.trim().is_empty() => {
                reply.draft_reply = Some(drafted(words));
                true
            }
            ("junk", Value::Bool(junk)) => {
                reply.junk = Some(*junk);
                true
            }
            ("move", Value::String(name)) if !name.trim().is_empty() => {
                reply.move_to = Some(name.trim().to_string());
                true
            }
            ("archive", Value::Bool(archive)) => {
                reply.archive = *archive;
                true
            }
            _ => false,
        };
        if !read {
            tracing::warn!(
                key,
                "a message action's reply has a key this app does not read"
            );
        }
    }
    reply
}

/// A program's words for a draft: line breaks and tabs stay, any other
/// control character goes.
fn drafted(words: &str) -> String {
    words
        .replace("\r\n", "\n")
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect::<String>()
        .trim()
        .to_string()
}

/// The last line with words in it, for a failure's toast.
pub fn last_line(text: &str) -> Option<String> {
    text.lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .map(cleaned)
}

/// One line a program wrote, made fit for a toast: control characters
/// out, ends trimmed, and cut short.
fn cleaned(line: &str) -> String {
    let line: String = line
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let line = line.trim();
    match line.char_indices().nth(SAID_CHARS) {
        Some((end, _)) => format!("{}…", &line[..end]),
        None => line.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(id: &str) -> MessageMeta {
        MessageMeta {
            account_id: 1,
            id: id.to_string(),
            thread_id: "t1".to_string(),
            rfc822_msgid: Some("<kite@example.com>".to_string()),
            from: Some(Address {
                name: Some("Ana".to_string()),
                email: "ana@example.com".to_string(),
            }),
            to: vec![
                Address {
                    name: None,
                    email: "me@example.com".to_string(),
                },
                Address {
                    name: Some("Bo".to_string()),
                    email: "bo@example.com".to_string(),
                },
            ],
            cc: Vec::new(),
            subject: "Kite plans".to_string(),
            date: 1_700_000_000_000,
            snippet: String::new(),
            size: 0,
            has_attachments: false,
            held: Default::default(),
            roles: vec![],
            list_unsubscribe: None,
            one_click: false,
        }
    }

    fn action(command: &str, args: &[&str]) -> MessageAction {
        MessageAction {
            name: "Hand off".to_string(),
            command: command.to_string(),
            args: args.iter().map(|a| a.to_string()).collect(),
            ..Default::default()
        }
    }

    fn facts() -> Facts {
        Facts::of(Event::Menu, &meta("m1"), "me@example.com", "Inbox")
    }

    #[test]
    fn a_long_variable_is_cut_after_its_last_whole_recipient() {
        let recipient = "Ana Lima <ana.lima@example.com>";
        let many = vec![recipient; 10_000].join(", ");
        let cut = cut_variable(many.clone());
        assert!(cut.len() <= VARIABLE_BYTES);
        assert!(cut.ends_with(recipient));
        assert!(many.starts_with(&cut));
        let short = "me@example.com".to_string();
        assert_eq!(cut_variable(short.clone()), short);
        // No separator to cut at, and a character across the limit.
        let wide = "\u{e9}".repeat(VARIABLE_BYTES);
        assert_eq!(cut_variable(wide).len(), VARIABLE_BYTES);
    }

    #[test]
    fn a_huge_recipient_list_keeps_the_variable_short_and_the_payload_whole() {
        let mut facts = facts();
        facts.to = vec!["Ana Lima <ana.lima@example.com>"; 10_000].join(", ");
        let file = Path::new("/tmp/m.eml");
        let to = facts
            .environment(file)
            .into_iter()
            .find(|(name, _)| *name == "PENGUIN_MAIL_TO")
            .map(|(_, value)| value)
            .unwrap();
        assert!(to.len() <= VARIABLE_BYTES);
        let payload: Value = serde_json::from_str(&facts.payload(file)).unwrap();
        assert_eq!(payload["message"]["to"], facts.to.as_str());
    }

    #[test]
    fn the_facts_are_written_the_way_headers_write_them() {
        let facts = facts();
        assert_eq!(facts.message_id, "<kite@example.com>");
        assert_eq!(facts.from, "Ana <ana@example.com>");
        assert_eq!(facts.to, "me@example.com, Bo <bo@example.com>");
        assert_eq!(facts.cc, "");
        assert_eq!(facts.date, "2023-11-14T22:13:20+00:00");
    }

    #[test]
    fn a_nul_in_a_header_does_not_stop_the_program_starting() {
        let mut facts = facts();
        facts.subject = "Kite\0plans".to_string();
        let env = facts.environment(Path::new("/tmp/m.eml"));
        assert!(env.contains(&("PENGUIN_MAIL_SUBJECT", "Kiteplans".to_string())));
    }

    #[test]
    fn percent_f_stands_for_the_file_wherever_it_is_in_a_word() {
        let action = action("archive", &["--file=%f", "%f", "--subject", "%s"]);
        assert_eq!(
            arguments(&action, Path::new("/cache/m.eml")),
            vec!["--file=/cache/m.eml", "/cache/m.eml", "--subject", "%s"]
        );
    }

    #[test]
    fn a_conversation_hands_over_its_newest_message_that_is_no_draft() {
        let mut draft = meta("m3");
        draft.roles = vec![Role::Drafts];
        let picked = pick(vec![meta("m1"), meta("m2"), draft.clone()], None);
        assert_eq!(picked.map(|m| m.id), Some("m2".into()));
        assert_eq!(pick(vec![draft], None).map(|m| m.id), Some("m3".into()));
    }

    #[test]
    fn a_conversation_hands_over_its_newest_message_and_a_message_row_itself() {
        let thread = vec![meta("a"), meta("b"), meta("c")];
        assert_eq!(pick(thread.clone(), None).map(|m| m.id), Some("c".into()));
        assert_eq!(
            pick(thread.clone(), Some("a")).map(|m| m.id),
            Some("a".into())
        );
        assert_eq!(pick(thread, Some("z")), None);
    }

    #[test]
    fn only_one_line_of_json_is_a_reply() {
        assert_eq!(
            read_reply("{\"toast\": \"Saved as case 42\"}\n")
                .toast
                .as_deref(),
            Some("Saved as case 42")
        );
        assert_eq!(read_reply("Saved as case 42\n"), Reply::default());
        assert_eq!(read_reply("{\n\"archive\": true\n}"), Reply::default());
        assert_eq!(read_reply("done\n{\"archive\": true}"), Reply::default());
        assert_eq!(read_reply("[true]"), Reply::default());
        assert_eq!(read_reply(""), Reply::default());
    }

    #[test]
    fn a_json_reply_asks_for_follow_ups_from_the_list_only() {
        let reply = read_reply(
            r#"{"version": 1, "toast": "Filed", "label": " Filed ", "remove_label": "To File", "flag": "green", "mark_read": true, "draft_reply": "Hi,\n\nthanks\u0007.\n", "junk": false, "move": " Cases ", "remind": "2999-01-02T03:04:05Z", "archive": true, "run": "rm -rf ~", "open_url": "https://example.com"}"#,
        );
        assert_eq!(
            reply,
            Reply {
                toast: Some("Filed".into()),
                label: Some("Filed".into()),
                remove_label: Some("To File".into()),
                flag: Some(Some(FlagColor::Green)),
                mark_read: Some(true),
                draft_reply: Some("Hi,\n\nthanks.".into()),
                junk: Some(false),
                move_to: Some("Cases".into()),
                remind: Some(32_472_241_445_000),
                archive: true,
            }
        );
    }

    #[test]
    fn a_flag_comes_off_and_a_reminder_needs_a_time_to_come() {
        assert_eq!(read_reply(r#"{"flag": "none"}"#).flag, Some(None));
        assert!(
            read_reply(r#"{"remind": "2999-01-02T09:00"}"#)
                .remind
                .is_some()
        );
        assert_eq!(read_reply(r#"{"remind": "2001-01-02T09:00"}"#).remind, None);
        assert_eq!(read_reply(r#"{"remind": "soon"}"#).remind, None);
    }

    #[test]
    fn a_message_goes_to_one_place() {
        let to = |json: &str| {
            let reply = read_reply(json);
            reply.destination().map(|to| format!("{to:?}"))
        };
        assert_eq!(
            to(r#"{"junk": true, "move": "Cases", "archive": true}"#).as_deref(),
            Some("Junk")
        );
        assert_eq!(to(r#"{"junk": false}"#).as_deref(), Some("NotJunk"));
        assert_eq!(
            to(r#"{"move": "Cases", "archive": true}"#).as_deref(),
            Some("Named(\"Cases\")")
        );
        assert_eq!(
            to(r#"{"remind": "2999-01-02T03:04:05Z", "archive": true}"#).as_deref(),
            Some("Later(32472241445000)")
        );
        assert_eq!(to(r#"{"archive": true}"#).as_deref(), Some("Archive"));
        assert_eq!(to(r#"{"label": "Filed"}"#), None);
    }

    #[test]
    fn a_reply_key_of_the_wrong_kind_is_left_out() {
        let reply = read_reply(
            r#"{"flag": "plaid", "archive": "yes", "label": 3, "junk": 1, "move": " ", "draft_reply": ["Hi"]}"#,
        );
        assert_eq!(reply, Reply::default());
    }

    #[test]
    fn broken_json_asks_for_nothing() {
        assert_eq!(read_reply("{\"toast\": "), Reply::default());
        assert_eq!(read_reply("{} {}"), Reply::default());
    }

    #[test]
    fn a_toast_is_one_short_line() {
        let long = "x".repeat(500);
        let toast = read_reply(&format!(r#"{{"toast": "{long}"}}"#))
            .toast
            .expect("a toast");
        assert_eq!(toast.chars().count(), SAID_CHARS + 1);
        let reply = read_reply(r#"{"toast": "two\nlines\u001b[31m"}"#);
        assert_eq!(reply.toast.as_deref(), Some("two lines [31m"));
    }

    #[test]
    fn a_failure_says_the_last_line_written_to_errors() {
        assert_eq!(
            last_line("warming up\nno such case\n\n").as_deref(),
            Some("no such case")
        );
        assert_eq!(last_line("  \n"), None);
    }

    #[cfg(unix)]
    mod running {
        use super::*;

        /// `stop_all` reaches every run of the process, so the test that
        /// calls it must not share it with the others.
        static ONE_AT_A_TIME: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

        async fn run_sh(script: &str, timeout: Duration) -> Outcome {
            let _alone = ONE_AT_A_TIME.lock().await;
            run_sh_alone(script, timeout).await
        }

        async fn run_sh_alone(script: &str, timeout: Duration) -> Outcome {
            let folder = tempfile::tempdir().unwrap();
            let action = action("sh", &["-c", script, "sh", "%f"]);
            let raw = b"Subject: Kite plans\r\n\r\nHi";
            let outcome = run(&action, raw, &facts(), folder.path(), timeout, Leave::now()).await;
            let left: Vec<_> = std::fs::read_dir(folder.path()).unwrap().collect();
            assert!(left.is_empty(), "the message's file stays behind");
            outcome
        }

        #[test]
        fn stopping_no_program_leaves_this_process_alone() {
            // Id 0 is what a program that already ended reports. Sent on,
            // it would reach this test's own process group.
            kill(0);
        }

        #[tokio::test]
        async fn a_message_to_thousands_of_recipients_still_starts_the_program() {
            let _alone = ONE_AT_A_TIME.lock().await;
            let folder = tempfile::tempdir().unwrap();
            let script = r#"test ${#PENGUIN_MAIL_TO} -le 16384 \
                && printf '{"toast": "%s"}' "$(wc -c)""#;
            let action = action("sh", &["-c", script]);
            let mut facts = facts();
            // About 330 KB, over the 128 KB Linux takes in one variable.
            facts.to = vec!["Ana Lima <ana.lima@example.com>"; 10_000].join(", ");
            let outcome = run(
                &action,
                b"Subject: Kite plans\r\n\r\nHi",
                &facts,
                folder.path(),
                Duration::from_secs(10),
                Leave::now(),
            )
            .await;
            let Outcome::Done(reply) = outcome else {
                panic!("the program did not run: {outcome:?}");
            };
            let read: usize = reply.toast.unwrap().trim().parse().unwrap();
            assert!(read > facts.to.len(), "the payload holds the full list");
        }

        #[tokio::test]
        async fn the_program_reads_the_file_and_the_headers() {
            let outcome = run_sh(
                r#"grep -q "Kite plans" "$1" && test "$1" = "$PENGUIN_MAIL_FILE" \
                   && printf '{"toast": "%s"}' "$PENGUIN_MAIL_FROM""#,
                TIMEOUT,
            )
            .await;
            assert_eq!(
                outcome,
                Outcome::Done(Reply {
                    toast: Some("Ana <ana@example.com>".into()),
                    ..Reply::default()
                })
            );
        }

        #[tokio::test]
        async fn the_program_gets_the_payload_on_its_input() {
            let outcome = run_sh(
                r#"grep -q '"event":"menu"' && test "$PENGUIN_MAIL_EVENT" = menu && echo '{"toast": "read"}'"#,
                TIMEOUT,
            )
            .await;
            assert_eq!(
                outcome,
                Outcome::Done(Reply {
                    toast: Some("read".into()),
                    ..Reply::default()
                })
            );
        }

        #[tokio::test]
        async fn a_failure_carries_its_status_and_last_error_line() {
            let outcome =
                run_sh("echo '{\"archive\": true}'; echo nope >&2; exit 3", TIMEOUT).await;
            assert_eq!(
                outcome,
                Outcome::Failed {
                    code: Some(3),
                    said: Some("nope".into()),
                }
            );
        }

        #[tokio::test]
        async fn a_program_that_runs_too_long_is_stopped() {
            let outcome = run_sh("sleep 30", Duration::from_millis(200)).await;
            assert_eq!(outcome, Outcome::TimedOut);
        }

        #[cfg(target_os = "macos")]
        #[tokio::test]
        async fn a_program_finds_what_homebrew_installed() {
            let script = r#"for dir in /opt/homebrew/bin /opt/local/bin; do
                case ":$PATH:" in *":$dir:"*) ;; *) echo "no $dir" >&2; exit 1 ;; esac
            done"#;
            let outcome = run_sh(script, TIMEOUT).await;
            assert_eq!(outcome, Outcome::Done(Reply::default()));
        }

        #[tokio::test]
        async fn a_program_that_is_not_there_never_starts() {
            let folder = tempfile::tempdir().unwrap();
            let action = action("/nonexistent/penguin-mail-action", &[]);
            let _alone = ONE_AT_A_TIME.lock().await;
            let outcome = run(&action, b"", &facts(), folder.path(), TIMEOUT, Leave::now()).await;
            assert!(matches!(outcome, Outcome::NotStarted(_)), "{outcome:?}");
        }

        #[tokio::test]
        async fn the_file_and_its_folder_are_private() {
            let outcome = run_sh(
                r#"printf '{"toast": "%s %s"}' "$(stat -c %a "$1" || stat -f %Lp "$1")" \
                   "$(stat -c %a "$(dirname "$1")" || stat -f %Lp "$(dirname "$1")")""#,
                TIMEOUT,
            )
            .await;
            let Outcome::Done(reply) = outcome else {
                panic!("{outcome:?}");
            };
            assert_eq!(reply.toast.as_deref(), Some("600 700"));
        }

        #[tokio::test]
        async fn a_flood_of_output_is_no_reply_and_holds_nothing_up() {
            let outcome = run_sh(
                "head -c 5000000 /dev/zero | tr '\\0' x; echo; echo '{\"archive\": true}'",
                TIMEOUT,
            )
            .await;
            assert_eq!(outcome, Outcome::Done(Reply::default()));
        }

        #[tokio::test]
        async fn a_flood_of_errors_keeps_its_end() {
            let outcome = run_sh(
                "head -c 5000000 /dev/zero | tr '\\0' x >&2; echo >&2; echo nope >&2; exit 1",
                TIMEOUT,
            )
            .await;
            assert_eq!(
                outcome,
                Outcome::Failed {
                    code: Some(1),
                    said: Some("nope".into()),
                }
            );
        }

        #[tokio::test]
        async fn a_process_left_behind_does_not_hold_up_the_answer() {
            let outcome = run_sh(
                "sleep 5 & echo '{\"toast\": \"done\"}'",
                Duration::from_secs(3),
            )
            .await;
            assert!(matches!(outcome, Outcome::Done(_)), "{outcome:?}");
        }

        #[tokio::test]
        async fn a_timeout_ends_what_the_program_started_too() {
            let mark = tempfile::tempdir().unwrap();
            let late = mark.path().join("late");
            let script = format!("(sleep 1; touch '{}') & wait", late.display());
            assert_eq!(
                run_sh(&script, Duration::from_millis(200)).await,
                Outcome::TimedOut
            );
            tokio::time::sleep(Duration::from_millis(1500)).await;
            assert!(!late.exists(), "a child outlived the timeout");
        }

        #[tokio::test]
        async fn closing_the_window_leaves_a_run_new_mail_started() {
            let _alone = ONE_AT_A_TIME.lock().await;
            let folder = tempfile::tempdir().unwrap();
            let start = |leave| {
                let (action, folder) = (action("sleep", &["30"]), folder.path().to_path_buf());
                tokio::spawn(
                    async move { run(&action, b"", &facts(), &folder, TIMEOUT, leave).await },
                )
            };
            let (picked, new_mail) = (start(Leave::now()), start(Leave::until_quit()));
            while running().programs.len() < 2 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            stop_picked();
            assert_eq!(picked.await.unwrap(), Outcome::Stopped);
            assert_eq!(running().programs.len(), 1);
            assert!(!new_mail.is_finished());
            stop_all();
            assert_eq!(new_mail.await.unwrap(), Outcome::Stopped);
        }

        #[tokio::test]
        async fn stopping_ends_a_run_and_refuses_the_ones_asked_for_before() {
            let _alone = ONE_AT_A_TIME.lock().await;
            let before = Leave::now();
            let (outcome, ()) = tokio::join!(run_sh_alone("sleep 30", TIMEOUT), async {
                while running().programs.is_empty() {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                stop_all();
            });
            assert_eq!(outcome, Outcome::Stopped);
            let folder = tempfile::tempdir().unwrap();
            let action = action("true", &[]);
            let next = run(&action, b"", &facts(), folder.path(), TIMEOUT, before).await;
            assert_eq!(next, Outcome::Stopped);
            assert_eq!(
                run_sh_alone("true", TIMEOUT).await,
                Outcome::Done(Reply::default())
            );
        }
    }

    #[test]
    fn only_recent_mail_in_the_inbox_counts_as_new() {
        const DAY: EpochMillis = 24 * 60 * 60 * 1000;
        let mut message = meta("m1");
        message.roles = vec![Role::Inbox];
        assert!(fresh(&message, message.date + DAY));
        assert!(!fresh(&message, message.date + 8 * DAY), "old mail");
        message.roles = vec![Role::Archive];
        assert!(!fresh(&message, message.date), "filed since");
    }

    #[test]
    fn a_reply_to_new_mail_becomes_changes_the_engine_makes() {
        let label = |id: &str, name: &str| Label {
            role: None,
            account_id: 1,
            id: id.to_string(),
            name: name.to_string(),
            kind: LabelKind::User,
            color: None,
        };
        let labels = [label("L1", "Work"), label("L2", "Cases")];
        let triage = MailAction::Triage;
        let reply = read_reply(
            r#"{"label": "work", "remove_label": "Gone", "flag": "none", "mark_read": true, "move": "Cases", "draft_reply": "Hi"}"#,
        );
        let made = changes(&reply, &labels, Filing::Labels);
        assert_eq!(
            made.actions,
            vec![
                triage(TriageAction::AddLabel("L1".into())),
                MailAction::Flag(None),
                triage(TriageAction::MarkRead),
                triage(TriageAction::AddLabel("L2".into())),
                triage(TriageAction::Archive),
            ]
        );
        assert_eq!(made.missing, vec!["Gone"]);
        let made = changes(&reply, &labels, Filing::Folders);
        assert_eq!(
            made.actions.last(),
            Some(&triage(TriageAction::MoveTo("L2".into())))
        );
        assert_eq!(made.missing, vec!["work", "Gone"], "folders are no labels");
        let not_junk = read_reply(r#"{"junk": false, "archive": true}"#);
        assert_eq!(
            changes(&not_junk, &labels, Filing::Labels),
            Changes::default()
        );
    }

    #[test]
    fn a_sweep_takes_the_messages_a_crash_left_and_nothing_else() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("message-00.eml"), "x").unwrap();
        std::fs::write(folder.path().join("notes.txt"), "x").unwrap();
        sweep(folder.path());
        let left: Vec<_> = std::fs::read_dir(folder.path())
            .unwrap()
            .map(|file| file.unwrap().file_name())
            .collect();
        assert_eq!(left, vec!["notes.txt"]);
        sweep(&folder.path().join("missing"));
    }

    #[test]
    fn a_package_in_a_sandbox_runs_no_programs() {
        assert!(!runs_in(Packaging::Flatpak));
        assert!(!runs_in(Packaging::Snap));
        assert!(runs_in(Packaging::Native));
        assert!(runs_in(Packaging::AppImage));
    }

    #[test]
    fn an_action_is_on_until_it_is_turned_off() {
        let saved: MessageAction =
            toml::from_str("name = \"File\"\ncommand = \"file-message\"\n").unwrap();
        assert!(saved.enabled);
        let written = toml::to_string(&saved).unwrap();
        assert!(!written.contains("enabled"), "{written}");
        let off = MessageAction {
            enabled: false,
            ..saved
        };
        let read: MessageAction = toml::from_str(&toml::to_string(&off).unwrap()).unwrap();
        assert_eq!(read, off);
    }

    #[test]
    fn the_payload_names_the_event_the_file_and_the_message() {
        let mut facts = facts();
        facts.event = Event::Test;
        let payload: Value =
            serde_json::from_str(&facts.payload(Path::new("/cache/m.eml"))).unwrap();
        assert_eq!(payload["event"], "test");
        assert_eq!(payload["file"], "/cache/m.eml");
        assert_eq!(payload["account"], "me@example.com");
        assert_eq!(payload["message"]["from"], "Ana <ana@example.com>");
        assert_eq!(payload["message"]["message_id"], "<kite@example.com>");
    }
}
