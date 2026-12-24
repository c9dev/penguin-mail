//! Running a GnuPG program, `gpg` or `gpgsm`, the one way both engines do.
//!
//! Every call in `mailrs_pgp` and `mailrs_smime` ends up here. Nothing reads
//! what the programs print for a human, because that text is translated and
//! changes between releases; the machine-readable status lines are the
//! interface. The two programs report through the same library, so the
//! lines, the pipes and the rule about asking the person anything are the
//! same for both, and live here once.

use std::io::{Read as _, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use crate::status::{Trust, Verdict};

/// The prefix GnuPG puts on every status line.
const STATUS: &str = "[GNUPG:] ";

/// Keeps a console program from opening a console window of its own when
/// the app has none, as the Windows release build has not. It does
/// nothing elsewhere.
pub fn hide_console(command: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

/// Whether a run may put a pinentry window in front of the person.
///
/// Reading a message must never do that: a stranger's signature asks
/// gpg-agent to mark a root trusted, and gpg-agent asks through a window,
/// so opening the inbox would mean a window per message. Only a run that
/// needs the person's own secret key, to decrypt or to sign, may ask for
/// the passphrase that unlocks it, and so may importing a file the person
/// picked, since a PKCS#12 file opens with a passphrase of its own. Every
/// run names one of the two, so a new call cannot forget the rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pinentry {
    /// `--pinentry-mode error`: a request becomes an error, and the
    /// status lines say what that left unanswered.
    Never,
    /// The person's own pinentry, for the passphrase of their secret key.
    MayAsk,
}

/// One GnuPG binary, run against the person's own home or another one.
#[derive(Debug, Clone)]
pub struct Program {
    path: PathBuf,
    home: Option<PathBuf>,
}

impl Program {
    /// The first of `names` on `path`, in the order given.
    pub fn find_on(path: &str, names: &[&str]) -> Option<Program> {
        let path = names.iter().find_map(|name| lookup(path, name))?;
        Some(Program { path, home: None })
    }

    /// The binary the runs start.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Runs against another GNUPGHOME than the person's own. Tests keep a
    /// keyring of their own this way.
    pub fn with_home(mut self, home: impl Into<PathBuf>) -> Self {
        self.home = Some(home.into());
        self
    }

    /// When the keys, the certificates or the trust in them last changed:
    /// the newest change time among the files GnuPG keeps them in, in the
    /// home this program runs against. `None` when none of them exists.
    /// An answer about a signature holds only while this stays the same.
    pub fn keyring_stamp(&self) -> Option<std::time::SystemTime> {
        let home = match &self.home {
            Some(home) => home.clone(),
            None => match std::env::var_os("GNUPGHOME") {
                Some(home) => PathBuf::from(home),
                None => PathBuf::from(std::env::var_os("HOME")?).join(".gnupg"),
            },
        };
        [
            "pubring.kbx",
            "pubring.gpg",
            "trustdb.gpg",
            "trustlist.txt",
            "public-keys.d/pubring.db",
        ]
        .iter()
        .filter_map(|file| std::fs::metadata(home.join(file)).ok()?.modified().ok())
        .max()
    }

    /// Runs the program with `input` on its stdin. `args` adds what the one
    /// call needs; the flags every call wants are already set, and
    /// `pinentry` says whether this run may ask the person anything.
    ///
    /// The status lines come back on a pipe of their own rather than
    /// beside the human messages on stderr. Those messages quote whatever
    /// a sender put in a user id, a subject or a file name, and a line in
    /// one that looked like a status line would otherwise be read as one.
    ///
    /// The run reads at most [`MOST_OUTPUT`] bytes from each pipe. When the
    /// program writes more, the run kills it and returns an error of kind
    /// [`std::io::ErrorKind::FileTooLarge`].
    pub fn run(
        &self,
        input: &[u8],
        pinentry: Pinentry,
        args: impl FnOnce(&mut Command),
    ) -> std::io::Result<Run> {
        #[cfg(windows)]
        let inheriting = inheritable_handles();
        let (mut command, mut status_reader, status_writer) = self.command(pinentry, args)?;
        let spawned = command.spawn();
        // The child holds its own copy now. Keeping this one open would
        // leave the status pipe without an end, and the read below would
        // wait for ever.
        uninherit(&status_writer);
        #[cfg(windows)]
        drop(inheriting);
        drop(status_writer);
        drop(command);
        let mut child = spawned?;
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| std::io::Error::other("no stdin to write to"))?;
        // Writing the whole input before reading a byte deadlocks as soon as
        // the program fills an output pipe, which a message of any size
        // does. One thread writes and one reads the status lines while this
        // one reads stdout.
        let Some(mut stdout) = child.stdout.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(std::io::Error::other("no stdout to read"));
        };
        let (out, status) = std::thread::scope(|scope| {
            scope.spawn(move || {
                // The program closing the pipe early, as it does when it
                // turns the arguments down, is not worth reporting: the
                // status lines say why.
                let _ = stdin.write_all(input);
            });
            let status = scope.spawn(move || capped(&mut status_reader));
            let out = capped(&mut stdout);
            if out.is_none() {
                // Stopping it here, by its pid, ends the decompression at
                // once, and closes the status pipe the other thread waits
                // on. The kill comes before stdout closes: a closed pipe
                // would let the program move on, and start something that
                // holds the status pipe open, before the kill lands.
                let _ = child.kill();
            }
            drop(stdout);
            (out, status.join().ok().flatten())
        });
        let exit = child.wait();
        let (Some(out), Some(status)) = (out, status) else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(too_large());
        };
        Ok(Run {
            out,
            status: status_lines(&status),
            ok: exit?.success(),
        })
    }

    /// Like [`Program::run`], for a run that must not take longer than
    /// `limit`. gpgsm checking a signature asks dirmngr whether a
    /// certificate was revoked, and dirmngr waits on the certificate
    /// authority's server for as long as that server keeps the connection
    /// open, which can be for ever.
    ///
    /// When the limit passes, the program and everything it started are
    /// killed — its process group on Unix, the Job it runs in on Windows —
    /// the program is reaped so no zombie stays behind, and the answer is
    /// an error of kind [`std::io::ErrorKind::TimedOut`]. The agent and
    /// dirmngr leave a Unix group as they start, so they keep running for
    /// the next call; they stay in a Windows Job, so a killed run starts
    /// them again next time. Output past [`MOST_OUTPUT`] ends the run the
    /// same way, with an error of kind [`std::io::ErrorKind::FileTooLarge`].
    pub fn run_within(
        &self,
        limit: Duration,
        input: &[u8],
        pinentry: Pinentry,
        args: impl FnOnce(&mut Command),
    ) -> std::io::Result<Run> {
        let deadline = Instant::now() + limit;
        #[cfg(windows)]
        let inheriting = inheritable_handles();
        let (mut command, status_reader, status_writer) = self.command(pinentry, args)?;
        own_group(&mut command);
        let spawned = command.spawn();
        uninherit(&status_writer);
        #[cfg(windows)]
        drop(inheriting);
        drop(status_writer);
        drop(command);
        let mut child = spawned?;
        let group = group_of(&child);
        let (Some(mut stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            kill_group(group, &mut child);
            let _ = child.wait();
            return Err(std::io::Error::other("no pipes to talk to the program"));
        };
        // These threads are not scoped, unlike the ones in `run`: a
        // process that outlives the program could hold a pipe open after
        // the limit, and the answer must not wait for it. So they own what
        // they touch, and the input goes over as a copy.
        let input = input.to_vec();
        std::thread::spawn(move || {
            let _ = stdin.write_all(&input);
        });
        let (sent, received) = mpsc::channel();
        // Set by a reader that passed the cap, for the loop below to stop
        // the program rather than wait for it to finish writing.
        let over = Arc::new(AtomicBool::new(false));
        let read = |pipe: Box<dyn std::io::Read + Send>, which: Pipe| {
            let sent = sent.clone();
            let over = Arc::clone(&over);
            std::thread::spawn(move || {
                let bytes = capped(pipe).unwrap_or_else(|| {
                    over.store(true, Ordering::Relaxed);
                    Vec::new()
                });
                let _ = sent.send((which, bytes));
            });
        };
        read(Box::new(stdout), Pipe::Out);
        read(Box::new(status_reader), Pipe::Status);
        drop(sent);
        let exit = loop {
            if over.load(Ordering::Relaxed) {
                kill_group(group, &mut child);
                let _ = child.wait();
                return Err(too_large());
            }
            if let Some(exit) = child.try_wait()? {
                break exit;
            }
            if Instant::now() >= deadline {
                kill_group(group, &mut child);
                let _ = child.wait();
                return Err(timed_out(limit));
            }
            std::thread::sleep(POLL);
        };
        let (mut out, mut status) = (Vec::new(), Vec::new());
        for _ in 0..2 {
            let left = deadline.saturating_duration_since(Instant::now());
            match received.recv_timeout(left) {
                Ok((Pipe::Out, bytes)) => out = bytes,
                Ok((Pipe::Status, bytes)) => status = bytes,
                // The program has exited, so what still holds a pipe is
                // something it started. The group outlives its leader
                // while any member runs, so its id is still theirs.
                Err(_) => {
                    kill_group(group, &mut child);
                    return Err(timed_out(limit));
                }
            }
        }
        // The program can exit on its own once a reader stops at the cap
        // and closes its end of the pipe, before the loop above sees it.
        if over.load(Ordering::Relaxed) {
            return Err(too_large());
        }
        Ok(Run {
            out,
            status: status_lines(&status),
            ok: exit.success(),
        })
    }

    /// The command every run starts from, with the status pipe it reports
    /// on. `args` adds what the one call needs.
    fn command(
        &self,
        pinentry: Pinentry,
        args: impl FnOnce(&mut Command),
    ) -> std::io::Result<(Command, std::io::PipeReader, std::io::PipeWriter)> {
        let (status_reader, status_writer) = std::io::pipe()?;
        let mut command = Command::new(&self.path);
        hide_console(&mut command);
        command.args(["--batch", "--no-tty"]);
        status_fd(&mut command, &status_writer)?;
        if let Some(home) = &self.home {
            command.arg("--homedir").arg(home);
        }
        if pinentry == Pinentry::Never {
            command.args(["--pinentry-mode", "error"]);
        }
        args(&mut command);
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        Ok((command, status_reader, status_writer))
    }
}

/// How often a run with a limit looks at whether the program has exited.
/// A gpgsm verify takes about a tenth of a second, so this adds little.
const POLL: Duration = Duration::from_millis(5);

/// Which pipe a reader thread emptied.
enum Pipe {
    Out,
    Status,
}

/// The most a run reads from the program's stdout, or from its status
/// pipe. OpenPGP data can hold compressed packets, so a message of a few
/// kilobytes can open to gigabytes, and gpg writes whatever it opens. 64
/// MiB is the cap the POP3 reader puts on one message, and Gmail and most
/// servers refuse mail above 25 to 50 MB, so no real message opens to more.
pub const MOST_OUTPUT: usize = 64 << 20;

/// What `pipe` holds, or `None` once it passes [`MOST_OUTPUT`], where the
/// reading stops.
fn capped(pipe: impl std::io::Read) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    let limit = u64::try_from(MOST_OUTPUT)
        .unwrap_or(u64::MAX)
        .saturating_add(1);
    let _ = pipe.take(limit).read_to_end(&mut bytes);
    (bytes.len() <= MOST_OUTPUT).then_some(bytes)
}

/// The error a run returns when the program wrote more than
/// [`MOST_OUTPUT`]. Callers match on its kind.
fn too_large() -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::FileTooLarge,
        format!("the output passed {} MiB", MOST_OUTPUT >> 20),
    )
}

fn timed_out(limit: Duration) -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::TimedOut,
        format!("no answer within {} seconds", limit.as_secs_f32()),
    )
}

/// The status lines in what the program wrote to the status pipe, without
/// the prefix. Anything else on that pipe is not a status line.
fn status_lines(bytes: &[u8]) -> Vec<String> {
    String::from_utf8_lossy(bytes)
        .lines()
        .filter_map(|line| line.strip_prefix(STATUS).map(str::to_string))
        .collect()
}

/// Starts the program as the leader of a process group of its own, so a
/// run that goes over its limit can stop whatever the program started as
/// well.
#[cfg(unix)]
fn own_group(command: &mut Command) {
    use std::os::unix::process::CommandExt;
    command.process_group(0);
}

/// Windows gives the child a Job after it spawns instead; see `Job`.
#[cfg(not(unix))]
fn own_group(_command: &mut Command) {}

/// What `kill_group` stops: the process group the program leads on Unix,
/// the Job holding it on Windows.
#[cfg(not(windows))]
type Group = u32;
#[cfg(windows)]
type Group = Option<Job>;

/// Names what `kill_group` stops: the pid of the child, whose process
/// group [`own_group`] made its own.
#[cfg(not(windows))]
fn group_of(child: &std::process::Child) -> Group {
    child.id()
}

// shortcut: the Job is assigned after the spawn, so a child that starts
// its own children first can escape it; create the process suspended and
// resume it after the assignment if that ever shows.
/// Puts the child into a Job of its own, so stopping the Job stops the
/// processes the program started too, the way killing its process group
/// does on Unix. `None` when the Job could not be made or joined; the
/// kill then falls back to stopping the program alone.
#[cfg(windows)]
fn group_of(child: &std::process::Child) -> Group {
    Job::assign(child)
}

/// Kills every process in the group the program leads. `group` is the
/// program's own pid, which [`own_group`] made the group's id.
#[cfg(unix)]
fn kill_group(group: u32, _child: &mut std::process::Child) {
    if let Ok(group) = i32::try_from(group) {
        // SAFETY: kill takes plain integers and touches no memory. A
        // negative pid names a process group, and this one is ours.
        unsafe {
            libc::kill(-group, libc::SIGKILL);
        }
    }
}

/// Stops the Job, which stops the program and every process it started
/// that stayed in it. The agent and dirmngr do not break away, so they go
/// down with it and start again on the next call.
#[cfg(windows)]
fn kill_group(group: Group, child: &mut std::process::Child) {
    match group {
        Some(job) => job.end(),
        None => {
            let _ = child.kill();
        }
    }
}

#[cfg(not(any(unix, windows)))]
fn kill_group(_group: Group, child: &mut std::process::Child) {
    let _ = child.kill();
}

/// A Windows Job Object: the boundary around the program and everything
/// it starts, so a run over its limit stops the tree the way a
/// process-group kill does on Unix.
#[cfg(windows)]
struct Job(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl Job {
    /// Makes a Job and puts `child` in it. `None` when either step fails.
    fn assign(child: &std::process::Child) -> Option<Job> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::JobObjects::{AssignProcessToJobObject, CreateJobObjectW};
        // SAFETY: the process handle is the child's own, and the Job is
        // closed on the one path where it stays empty.
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job.is_null() {
                return None;
            }
            if AssignProcessToJobObject(job, child.as_raw_handle() as _) == 0 {
                CloseHandle(job);
                return None;
            }
            Some(Job(job))
        }
    }

    /// Stops every process the Job holds at once.
    fn end(&self) {
        // SAFETY: the handle is a live Job this struct owns; 1 is the
        // exit status Windows reports for the processes it stopped.
        unsafe {
            windows_sys::Win32::System::JobObjects::TerminateJobObject(self.0, 1);
        }
    }
}

#[cfg(windows)]
impl Drop for Job {
    fn drop(&mut self) {
        // SAFETY: closing a handle this struct owns. Dropping the Job
        // kills nothing on its own: no `KILL_ON_JOB_CLOSE` limit went on
        // it, so a run that ended in time leaves its tree alone.
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

/// Hands the write end of the status pipe to the child as its fd 3 and
/// tells the program to write there.
#[cfg(unix)]
fn status_fd(command: &mut Command, writer: &std::io::PipeWriter) -> std::io::Result<()> {
    use std::os::fd::AsRawFd;
    use std::os::unix::process::CommandExt;
    const FD: i32 = 3;
    let fd = writer.as_raw_fd();
    command.arg("--status-fd").arg(FD.to_string());
    // SAFETY: the closure runs in the child between fork and exec, where
    // only async-signal-safe calls are allowed; dup2 and fcntl are, and it
    // touches no memory the parent shares. dup2 leaves the copy without
    // close-on-exec, so fd 3 survives into the program; when the pipe
    // already sits at fd 3 there is nothing to copy and the flag comes off
    // by hand.
    unsafe {
        command.pre_exec(move || {
            let done = if fd == FD {
                libc::fcntl(FD, libc::F_SETFD, 0)
            } else {
                libc::dup2(fd, FD)
            };
            match done {
                -1 => Err(std::io::Error::last_os_error()),
                _ => Ok(()),
            }
        });
    }
    Ok(())
}

/// Held from the moment a handle is flagged inheritable until it is
/// cleared again, because a flagged handle leaks into any other process
/// spawned in between. The sandbox runner takes it too.
///
/// shortcut: only these two spawn paths take it, so a std spawn anywhere
/// else can still inherit a flagged handle; wrap those spawns too if one
/// ever runs beside them.
#[cfg(windows)]
pub fn inheritable_handles() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Hands the write end of the status pipe to the child as an inherited
/// handle and tells the program to write there. A native GnuPG build for
/// Windows, such as Gpg4win's, reads the number after `--status-fd` as a
/// HANDLE rather than a file descriptor; a build for MSYS or Cygwin
/// cannot, which is part of why [`search_path`] prefers the native
/// installs.
#[cfg(windows)]
fn status_fd(command: &mut Command, writer: &std::io::PipeWriter) -> std::io::Result<()> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::{HANDLE_FLAG_INHERIT, SetHandleInformation};
    let handle = writer.as_raw_handle();
    // SAFETY: the flag goes on a pipe handle this call owns; `uninherit`
    // takes it back off once the child holds its own copy, so no process
    // the program starts can inherit it and hold the pipe open.
    if unsafe { SetHandleInformation(handle as _, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    command
        .arg("--status-fd")
        .arg((handle as usize).to_string());
    Ok(())
}

#[cfg(not(any(unix, windows)))]
fn status_fd(_command: &mut Command, _writer: &std::io::PipeWriter) -> std::io::Result<()> {
    Err(std::io::Error::other(
        "GnuPG status lines need a pipe of their own, which this system cannot give",
    ))
}

/// Takes the inherit flag back off the status pipe's write end after the
/// spawn copied it into the child: a process the program starts later
/// must not inherit this one and hold the pipe open past the program's
/// end. A no-op where no flag ever went on.
#[cfg(windows)]
fn uninherit(writer: &std::io::PipeWriter) {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::{HANDLE_FLAG_INHERIT, SetHandleInformation};
    // SAFETY: the same handle `status_fd` flagged; a failure only leaves
    // the flag on until the writer drops, which is the same span.
    unsafe {
        SetHandleInformation(writer.as_raw_handle() as _, HANDLE_FLAG_INHERIT, 0);
    }
}

#[cfg(not(windows))]
fn uninherit(_writer: &std::io::PipeWriter) {}

/// One run of gpg or gpgsm.
pub struct Run {
    /// What the program wrote to stdout: a signature, the plain text, a
    /// listing.
    pub out: Vec<u8>,
    /// The status lines it wrote, in order, without the prefix.
    pub status: Vec<String>,
    pub ok: bool,
}

impl Run {
    /// The rest of the first status line that starts with `keyword`.
    pub fn field(&self, keyword: &str) -> Option<&str> {
        self.status.iter().find_map(|line| {
            line.strip_prefix(keyword)
                .filter(|rest| rest.is_empty() || rest.starts_with(' '))
                .map(str::trim)
        })
    }

    pub fn says(&self, keyword: &str) -> bool {
        self.field(keyword).is_some()
    }

    /// Every signature the status lines describe, in order.
    pub fn signatures(&self) -> Vec<Seen> {
        seen(&self.status)
    }
}

/// One signature as the status lines describe it, before either engine
/// says what it means: gpg names a key by its id and a user id, gpgsm a
/// certificate by its fingerprint and its subject.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seen {
    pub verdict: Verdict,
    /// The first word after the verdict: a key id for gpg, a fingerprint
    /// for gpgsm.
    pub id: Option<String>,
    /// The rest of that line: a user id or a subject.
    pub name: Option<String>,
    /// From `VALIDSIG`, for a signature the program could check.
    pub fingerprint: Option<String>,
    /// From the `TRUST_` line, or `None` when there was none.
    pub trust: Option<Trust>,
    /// The number after the trust keyword. gpg writes 0 there; gpgsm
    /// writes the GnuPG error code that kept the chain from validating,
    /// such as 94 (`GPG_ERR_CERT_REVOKED`) for a revoked certificate.
    pub trust_code: Option<u32>,
}

/// Every signature in `status`, in order. Each `NEWSIG` starts the next
/// one, and the lines before the first belong to one of their own, which
/// is how a program that writes no `NEWSIG` reads.
pub fn seen<S: AsRef<str>>(status: &[S]) -> Vec<Seen> {
    let mut groups: Vec<Vec<&str>> = vec![Vec::new()];
    for line in status {
        let line = line.as_ref();
        if split(line).0 == "NEWSIG" {
            groups.push(Vec::new());
        } else if let Some(group) = groups.last_mut() {
            group.push(line);
        }
    }
    groups.into_iter().filter_map(|group| one(&group)).collect()
}

/// The signature one group of lines describes, if any.
fn one(lines: &[&str]) -> Option<Seen> {
    let mut found: Option<Seen> = None;
    let mut fingerprint = None;
    let mut trust = None;
    let mut trust_code = None;
    for line in lines {
        let (keyword, rest) = split(line);
        let verdict = match keyword {
            "GOODSIG" => Verdict::Good,
            "BADSIG" => Verdict::Bad,
            "EXPKEYSIG" => Verdict::ExpiredKey,
            "REVKEYSIG" => Verdict::RevokedKey,
            "EXPSIG" => Verdict::Expired,
            // `ERRSIG <keyid> <algo> <hash> <class> <time> <rc>`, where 9
            // means gpg has no key for the signer.
            "ERRSIG" => match rest.split_whitespace().nth(5) {
                Some("9") => Verdict::NoKey,
                _ => Verdict::Unchecked,
            },
            // gpg says this beside `ERRSIG 9`, and on its own when it read
            // a signature it could not even look a key up for.
            "NO_PUBKEY" => Verdict::NoKey,
            // gpgsm reports a certificate it could not find against the
            // step that went looking, rather than as an `ERRSIG`.
            "ERROR" if rest.starts_with("verify.findkey") => {
                found.get_or_insert(Seen {
                    verdict: Verdict::NoKey,
                    id: None,
                    name: None,
                    fingerprint: None,
                    trust: None,
                    trust_code: None,
                });
                continue;
            }
            "VALIDSIG" => {
                fingerprint = rest.split_whitespace().next().map(str::to_string);
                continue;
            }
            "TRUST_UNDEFINED" | "TRUST_NEVER" | "TRUST_MARGINAL" | "TRUST_FULLY"
            | "TRUST_ULTIMATE" => {
                trust = Some(trust_of(keyword));
                trust_code = rest
                    .split_whitespace()
                    .next()
                    .and_then(|code| code.parse().ok());
                continue;
            }
            _ => continue,
        };
        // A verdict line settles the signature; `NO_PUBKEY` and `ERRSIG`
        // arrive as a pair about the same one, in either order.
        let settled = found
            .as_ref()
            .is_some_and(|seen| !matches!(seen.verdict, Verdict::NoKey | Verdict::Unchecked));
        if settled {
            continue;
        }
        let (id, name) = match rest.split_once(' ') {
            Some((id, name)) => (id, Some(name.trim().to_string())),
            None => (rest, None),
        };
        let unnamed = matches!(verdict, Verdict::NoKey | Verdict::Unchecked);
        let verdict = match (&found, verdict) {
            // gpg knew the key was missing before it gave up.
            (Some(seen), Verdict::Unchecked) if seen.verdict == Verdict::NoKey => Verdict::NoKey,
            (_, verdict) => verdict,
        };
        found = Some(Seen {
            verdict,
            id: (!id.is_empty()).then(|| id.to_string()),
            name: name.filter(|_| !unnamed),
            fingerprint: None,
            trust: None,
            trust_code: None,
        });
    }
    found.map(|seen| Seen {
        fingerprint,
        trust,
        trust_code,
        ..seen
    })
}

fn trust_of(keyword: &str) -> Trust {
    match keyword {
        "TRUST_NEVER" => Trust::Never,
        "TRUST_MARGINAL" => Trust::Marginal,
        "TRUST_FULLY" => Trust::Full,
        "TRUST_ULTIMATE" => Trust::Ultimate,
        _ => Trust::Unknown,
    }
}

fn split(line: &str) -> (&str, &str) {
    match line.split_once(' ') {
        Some((keyword, rest)) => (keyword, rest.trim_start()),
        None => (line, ""),
    }
}

/// One key or certificate a file brought in, as gpg and gpgsm report it
/// when they import.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Import {
    pub fingerprint: String,
    /// What the import changed for it.
    pub change: Change,
    /// Whether the file carried its secret key.
    pub secret: bool,
    /// Who it names, as the person would say it: the name of a user id,
    /// or a certificate's common name. The status lines carry none; the
    /// engine fills it in from a listing afterwards.
    pub name: Option<String>,
    pub address: Option<String>,
}

/// What an import changed for one key or certificate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// The keyring did not hold it before, or held it without the secret
    /// key that came in now.
    New,
    /// The keyring held it, and the file added user ids, signatures or
    /// subkeys to it.
    Updated,
    /// The keyring already held everything the file carried.
    Unchanged,
}

/// Every key or certificate an import reported, each once, in the order
/// of the `IMPORT_OK` lines.
///
/// `IMPORT_OK <reason> <fingerprint>` carries a bit field: 1 for a new
/// key, 2, 4 and 8 for new user ids, signatures and subkeys, and 16 for
/// a secret key. gpg writes one line for the public half and another for
/// the secret half of the same key, so lines are merged by fingerprint.
/// gpgsm never sets 16; [`import_counts`] says whether it read a secret key.
pub fn imports<S: AsRef<str>>(status: &[S]) -> Vec<Import> {
    let mut found: Vec<Import> = Vec::new();
    for line in status {
        let (keyword, rest) = split(line.as_ref());
        if keyword != "IMPORT_OK" {
            continue;
        }
        let mut words = rest.split_whitespace();
        let (Some(reason), Some(fingerprint)) = (
            words.next().and_then(|reason| reason.parse::<u32>().ok()),
            words.next(),
        ) else {
            continue;
        };
        let change = match reason {
            reason if reason & 1 != 0 => Change::New,
            reason if reason & (2 | 4 | 8) != 0 => Change::Updated,
            _ => Change::Unchanged,
        };
        let secret = reason & 16 != 0;
        match found
            .iter_mut()
            .find(|import| import.fingerprint == fingerprint)
        {
            Some(import) => {
                import.secret |= secret;
                import.change = more(import.change, change);
            }
            None => found.push(Import {
                fingerprint: fingerprint.to_string(),
                change,
                secret,
                name: None,
                address: None,
            }),
        }
    }
    found
}

/// The bigger of two changes reported for the same key.
fn more(one: Change, other: Change) -> Change {
    match (one, other) {
        (Change::New, _) | (_, Change::New) => Change::New,
        (Change::Updated, _) | (_, Change::Updated) => Change::Updated,
        _ => Change::Unchanged,
    }
}

/// The totals at the end of an import.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImportCounts {
    /// How many keys or certificates the program found in the file.
    pub considered: u64,
    /// How many secret keys it found.
    pub secret_read: u64,
    /// How many of those were new to the keyring.
    pub secret_imported: u64,
}

/// The totals from the `IMPORT_RES` line, which both programs write once
/// at the end: the count first, then the secret keys read and imported
/// as the tenth and eleventh numbers. `None` when there is no such line.
pub fn import_counts<S: AsRef<str>>(status: &[S]) -> Option<ImportCounts> {
    let rest = status.iter().find_map(|line| {
        let (keyword, rest) = split(line.as_ref());
        (keyword == "IMPORT_RES").then_some(rest)
    })?;
    let numbers: Vec<u64> = rest
        .split_whitespace()
        .map(|number| number.parse().unwrap_or_default())
        .collect();
    let number = |index: usize| numbers.get(index).copied().unwrap_or_default();
    Some(ImportCounts {
        considered: number(0),
        secret_read: number(9),
        secret_imported: number(10),
    })
}

/// The address at the end of a status line that leads with a reason code,
/// such as `INV_RECP <reason> <recipient>`.
pub fn named(rest: &str) -> String {
    rest.split_once(' ')
        .map_or(rest, |(_, who)| who)
        .trim()
        .to_string()
}

/// How a program should be asked for the key or certificate belonging to
/// one address. The angle brackets make it an exact match on the address
/// rather than a search for that text anywhere in a user id, so asking for
/// `ann@example.com` cannot land on one that spells itself
/// `ann@example.com.example.net`.
pub fn user_id(address: &str) -> String {
    format!("<{}>", address.trim().trim_matches(['<', '>']))
}

/// The first entry of `path` holding an executable file called `name`.
fn lookup(path: &str, name: &str) -> Option<PathBuf> {
    std::env::split_paths(path)
        .flat_map(|dir| candidates(dir.join(name)))
        .find(|candidate| is_program(candidate))
}

/// The files `name` can resolve to. Windows names its executables with an
/// extension, the way `CreateProcess` finds `gpg.exe` for `gpg`.
#[cfg(windows)]
fn candidates(program: PathBuf) -> [PathBuf; 2] {
    [program.with_extension("exe"), program]
}

#[cfg(not(windows))]
fn candidates(program: PathBuf) -> [PathBuf; 1] {
    [program]
}

/// Where the engines look for their program: PATH, and on Windows the
/// directories Gpg4win and the GnuPG VS-Desktop package install into
/// first. A gpg built for MSYS or Cygwin can sit on PATH — Git for
/// Windows ships one — and it reads `--status-fd` as a Unix file
/// descriptor a handle cannot be, so the native installs win the search.
#[cfg(windows)]
pub fn search_path() -> String {
    let install = [
        r"C:\Program Files\Gpg4win\bin",
        r"C:\Program Files (x86)\Gpg4win\bin",
        r"C:\Program Files\GnuPG\bin",
        r"C:\Program Files (x86)\GnuPG\bin",
        r"C:\Program Files\GnuPG VS-Desktop\bin",
        r"C:\Program Files (x86)\GnuPG VS-Desktop\bin",
    ];
    let path = std::env::var_os("PATH").unwrap_or_default();
    let dirs = install
        .iter()
        .map(PathBuf::from)
        .filter(|dir| dir.is_dir())
        .chain(std::env::split_paths(&path));
    std::env::join_paths(dirs)
        .map(|joined| joined.to_string_lossy().into_owned())
        .unwrap_or_else(|_| path.to_string_lossy().into_owned())
}

/// Where the engines look for their program: PATH, and on macOS the folders
/// the usual installs put gpg in. A program started from the Finder gets
/// `/usr/bin:/bin:/usr/sbin:/sbin`, which holds none of them.
#[cfg(not(windows))]
pub fn search_path() -> String {
    let path = std::env::var("PATH").unwrap_or_default();
    #[cfg(target_os = "macos")]
    return search_path_with(&path, MAC_INSTALLS);
    #[cfg(not(target_os = "macos"))]
    path
}

/// Homebrew on Apple silicon and on Intel, MacPorts, and GPG Suite.
#[cfg(any(test, target_os = "macos"))]
const MAC_INSTALLS: &[&str] = &[
    "/opt/homebrew/bin",
    "/usr/local/bin",
    "/opt/local/bin",
    "/usr/local/MacGPG2/bin",
];

/// `path` with each of `folders` after it, left out when `path` has it.
#[cfg(any(test, target_os = "macos"))]
fn search_path_with(path: &str, folders: &[&str]) -> String {
    let mut dirs: Vec<String> = std::env::split_paths(path)
        .map(|dir| dir.to_string_lossy().into_owned())
        .filter(|dir| !dir.is_empty())
        .collect();
    for folder in folders {
        if !dirs.iter().any(|dir| dir == folder) {
            dirs.push((*folder).to_string());
        }
    }
    dirs.join(":")
}

#[cfg(unix)]
fn is_program(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
}

/// Whether `path` can answer status lines on a pipe of its own. A gpg or
/// gpgsm built for MSYS or Cygwin reads `--status-fd` as a Unix file
/// descriptor a handle cannot be, so one found beside its POSIX runtime —
/// Git for Windows ships one that way — is skipped rather than found.
#[cfg(windows)]
fn is_program(path: &Path) -> bool {
    let posix = path.parent().is_some_and(|dir| {
        ["msys-2.0.dll", "cygwin1.dll"]
            .iter()
            .any(|runtime| dir.join(runtime).is_file())
    });
    path.is_file() && !posix
}

#[cfg(not(any(unix, windows)))]
fn is_program(path: &Path) -> bool {
    path.is_file()
}

#[cfg(test)]
mod search_tests {
    use super::*;

    #[test]
    fn a_folder_after_path_is_searched() {
        assert_eq!(
            search_path_with("/usr/bin:/bin", &["/opt/homebrew/bin", "/usr/local/bin"]),
            "/usr/bin:/bin:/opt/homebrew/bin:/usr/local/bin"
        );
    }

    #[test]
    fn a_folder_path_already_names_is_not_added_twice() {
        assert_eq!(
            search_path_with("/opt/homebrew/bin:/bin", &["/opt/homebrew/bin"]),
            "/opt/homebrew/bin:/bin"
        );
    }

    #[test]
    fn an_empty_path_still_searches_the_installs() {
        assert_eq!(search_path_with("", &["/opt/homebrew/bin"]), "/opt/homebrew/bin");
    }

    #[test]
    fn the_mac_installs_name_homebrew_macports_and_gpg_suite() {
        assert!(MAC_INSTALLS.contains(&"/opt/homebrew/bin"));
        assert!(MAC_INSTALLS.contains(&"/opt/local/bin"));
        assert!(MAC_INSTALLS.contains(&"/usr/local/MacGPG2/bin"));
    }
}
