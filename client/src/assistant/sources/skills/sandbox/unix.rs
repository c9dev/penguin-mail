//! Running one command under bubblewrap.
//!
//! The sandbox sees the system's programs and libraries read-only, the
//! skill's folder read-only at `/skill`, and one scratch folder it may
//! write at `/work`. It has no home folder, so no mail database, keys,
//! tokens or SSH keys; no session bus or display, since the environment is
//! cleared and `/tmp` and `/run` are empty; and no network unless the skill
//! is allowed one. Every namespace bubblewrap can make is unshared, so the
//! command cannot see or signal the app's own processes either.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use tokio::io::AsyncWriteExt;

use super::{Jail, Limits, Run, collect};

/// The programs a command may start, and nothing from the person's own
/// PATH, which could point into their home folder.
const PATH: &str = "/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin";

/// Nix supplies a fixed tool set at build time, never the person's PATH.
const NIX_RUNTIME: Option<&str> = option_env!("PENGUIN_MAIL_SKILL_RUNTIME");

/// The top-level folders that merged-usr systems such as Ubuntu keep as
/// links into `/usr`.
const USR_LINKS: &[&str] = &["bin", "sbin", "lib", "lib32", "lib64", "libx32"];

/// Files under /etc a program needs to look up a host name and check a
/// certificate. Only a skill allowed the network gets them.
const NETWORK_ETC: &[&str] = &[
    "/etc/resolv.conf",
    "/etc/hosts",
    "/etc/nsswitch.conf",
    "/etc/ssl",
    "/etc/ca-certificates",
];

/// Everything bubblewrap is told, ahead of the command itself.
pub fn arguments(jail: &Jail) -> Vec<OsString> {
    let mut args: Vec<OsString> = Vec::new();
    let mut push = |parts: &[&str]| args.extend(parts.iter().map(OsString::from));
    push(&["--unshare-all"]);
    if jail.network {
        push(&["--share-net"]);
    }
    push(&["--die-with-parent", "--new-session", "--clearenv"]);
    push(&["--setenv", "HOME", "/work"]);
    push(&["--setenv", "LANG", "C.UTF-8"]);
    // The same names the Windows sandbox uses, so a skill's commands work
    // on either side.
    push(&["--setenv", "SKILL", "/skill"]);
    push(&["--setenv", "WORK", "/work"]);
    if let Some(runtime) = NIX_RUNTIME {
        // Store programs name their loaders and libraries by absolute
        // store paths. Profiles and the rest of /nix stay outside.
        push(&["--ro-bind", "/nix/store", "/nix/store"]);
        push(&["--setenv", "PATH", &format!("{runtime}/bin")]);
        push(&["--symlink", &format!("{runtime}/bin"), "/bin"]);
        push(&["--dir", "/usr/bin"]);
        push(&["--symlink", &format!("{runtime}/bin/env"), "/usr/bin/env"]);
        if jail.network {
            push(&[
                "--setenv",
                "SSL_CERT_FILE",
                &format!("{runtime}/etc/ssl/certs/ca-bundle.crt"),
            ]);
        }
    } else {
        push(&["--setenv", "PATH", PATH]);
        push(&["--ro-bind", "/usr", "/usr"]);
        for name in USR_LINKS {
            let top = Path::new("/").join(name);
            match std::fs::read_link(&top) {
                Ok(target) => {
                    let target = target.to_string_lossy().into_owned();
                    push(&["--symlink", &target, &format!("/{name}")]);
                }
                // A system that is not merged-usr keeps real folders here.
                Err(_) if top.is_dir() => {
                    let top = top.to_string_lossy().into_owned();
                    push(&["--ro-bind", &top, &top]);
                }
                Err(_) => {}
            }
        }
        // Debian points commands such as awk at their chosen program through
        // here, so without it they would not start.
        if Path::new("/etc/alternatives").is_dir() {
            push(&["--ro-bind", "/etc/alternatives", "/etc/alternatives"]);
        }
    }
    if jail.network {
        for path in NETWORK_ETC {
            push(&["--ro-bind-try", path, path]);
        }
    }
    push(&["--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp"]);
    args.push("--ro-bind".into());
    args.push(jail.skill.as_os_str().to_owned());
    args.push("/skill".into());
    args.push("--bind".into());
    args.push(jail.work.as_os_str().to_owned());
    args.push("/work".into());
    // bubblewrap builds the sandbox on a fresh tmpfs, which would let a
    // command write anywhere outside the mounts above. Making it read-only
    // last leaves /work and /tmp as the only places to write.
    args.extend(["--remount-ro", "/", "--chdir", "/work"].map(OsString::from));
    args
}

/// A seccomp program, in the form bubblewrap's `--seccomp` reads, that makes
/// `socket(AF_UNIX, ...)` fail. A skill with the network shares the host's
/// network namespace, which is also where abstract Unix sockets live, such as
/// the X server's: the file system rules cannot hide those, so the command
/// may not make a Unix socket to reach them. `socketpair` stays, which
/// programs use for themselves. Other CPUs get a filter that refuses every
/// system call, so a skill with the network never runs unguarded.
fn no_unix_sockets() -> Vec<u8> {
    #[cfg(target_arch = "x86_64")]
    const ARCH: (u32, u32) = (0xC000_003E, 41);
    #[cfg(target_arch = "aarch64")]
    const ARCH: (u32, u32) = (0xC000_00B7, 198);
    #[cfg(not(any(target_arch = "x86_64", target_arch = "aarch64")))]
    const ARCH: (u32, u32) = (0, 0);
    const LOAD: u16 = 0x20;
    const JEQ: u16 = 0x15;
    const JGE: u16 = 0x35;
    const RET: u16 = 0x06;
    const ALLOW: u32 = 0x7fff_0000;
    const ERRNO: u32 = 0x0005_0000;
    const EPERM: u32 = 1;
    const EACCES: u32 = 13;
    const AF_UNIX: u32 = 1;
    // x86-64 kernels may take a second set of numbers, `socket` among them,
    // with this bit set.
    const X32: u32 = 0x4000_0000;
    // `io_uring_setup`, the same number on both: a ring opens and connects
    // sockets with no system call this filter sees.
    const IO_URING: u32 = 425;
    // Each line is a `struct sock_filter`: code, jump if true, jump if
    // false, and a constant.
    let program: [(u16, u8, u8, u32); 11] = [
        (LOAD, 0, 0, 4),             // the architecture
        (JEQ, 1, 0, ARCH.0),         // ours: go on
        (RET, 0, 0, ERRNO | EPERM),  // another: refuse
        (LOAD, 0, 0, 0),             // the system call
        (JGE, 4, 0, X32),            // the second set: refuse
        (JEQ, 3, 0, IO_URING),       // a ring: refuse
        (JEQ, 0, 3, ARCH.1),         // `socket`: look at its domain
        (LOAD, 0, 0, 16),            // its first argument
        (JEQ, 0, 1, AF_UNIX),        // a Unix socket
        (RET, 0, 0, ERRNO | EACCES), // is refused
        (RET, 0, 0, ALLOW),          // anything else goes
    ];
    program
        .iter()
        .flat_map(|(code, yes, no, k)| {
            let mut line = code.to_ne_bytes().to_vec();
            line.extend([*yes, *no]);
            line.extend(k.to_ne_bytes());
            line
        })
        .collect()
}

/// Where bubblewrap finds the seccomp program in the child.
const SECCOMP_FD: i32 = 3;

/// Runs `bash -c command` in the sandbox, feeding it `stdin`.
///
/// When the time runs out, bubblewrap is killed. `--die-with-parent` takes
/// the sandbox's first process with it, and since that process is the
/// first in its own PID namespace, the kernel then kills every process the
/// command started, however it detached them.
pub async fn run(
    jail: &Jail<'_>,
    command: &str,
    stdin: Option<&str>,
    limits: Limits,
) -> std::io::Result<Run> {
    let (reader, writer) = std::io::pipe()?;
    let mut held = None;
    let mut child = {
        // The command holds its own copies of the pipe's writing end until
        // it is dropped, and the reader sees the end of the output only once
        // every copy is closed, so it lives in this block alone.
        let mut command_line = tokio::process::Command::new(jail.program);
        command_line.args(arguments(jail));
        if jail.network {
            // The filter goes in a pipe small enough to hold it whole, and
            // the child gets the reading end as its file 3.
            let (filter, mut writer) = std::io::pipe()?;
            std::io::Write::write_all(&mut writer, &no_unix_sockets())?;
            drop(writer);
            command_line.args(["--seccomp", &SECCOMP_FD.to_string()]);
            use std::os::fd::AsRawFd;
            let from = filter.as_raw_fd();
            unsafe extern "C" {
                fn dup2(from: i32, to: i32) -> i32;
            }
            // SAFETY: `dup2` is async-signal-safe, which is all `pre_exec`
            // may call; it also clears the close-on-exec flag on the copy.
            unsafe {
                command_line.pre_exec(move || match dup2(from, SECCOMP_FD) {
                    -1 => Err(std::io::Error::last_os_error()),
                    _ => Ok(()),
                });
            }
            // Kept open until the child has started.
            held = Some(filter);
        }
        command_line
            .arg("--")
            .args(["/bin/bash", "-c", command])
            .stdin(if stdin.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(writer.try_clone()?)
            .stderr(writer)
            .kill_on_drop(true);
        command_line.spawn()?
    };
    drop(held);
    let cap = limits.output;
    let collected = tokio::task::spawn_blocking(move || collect(reader, cap));
    if let (Some(text), Some(mut pipe)) = (stdin, child.stdin.take()) {
        let text = text.to_string();
        // A command that never reads its input must not hold up the rest.
        tokio::spawn(async move {
            let _ = pipe.write_all(text.as_bytes()).await;
        });
    }
    let (status, timed_out) = match tokio::time::timeout(limits.time, child.wait()).await {
        Ok(status) => (Some(status?), false),
        Err(_) => {
            let _ = child.start_kill();
            let _ = child.wait().await;
            (None, true)
        }
    };
    let (bytes, truncated) = collected.await.map_err(std::io::Error::other)?;
    Ok(Run {
        output: String::from_utf8_lossy(&bytes).into_owned(),
        truncated,
        exit_code: status.and_then(|status| status.code()),
        timed_out,
    })
}

/// Where bubblewrap is, if it is installed.
pub fn find_bwrap() -> Option<PathBuf> {
    let on_path = std::env::var_os("PATH")
        .into_iter()
        .flat_map(|paths| std::env::split_paths(&paths).collect::<Vec<_>>())
        .map(|dir| dir.join("bwrap"));
    std::iter::once(PathBuf::from("/usr/bin/bwrap"))
        .chain(on_path)
        .find(|path| path.is_file())
}

pub(super) fn probe() -> Result<PathBuf, String> {
    let Some(bwrap) = find_bwrap() else {
        return Err(mailrs_domain::translate::gettext(
            "Skill scripts need bubblewrap, which is not installed. Install the bubblewrap package to run them.",
        ));
    };
    let empty = std::env::temp_dir();
    let jail = Jail {
        program: &bwrap,
        skill: &empty,
        work: &empty,
        network: false,
    };
    let output = std::process::Command::new(&bwrap)
        .args(arguments(&jail))
        .args(["--", "/bin/true"])
        .stdin(Stdio::null())
        .output();
    match output {
        Ok(output) if output.status.success() => Ok(bwrap),
        Ok(output) => Err(mailrs_domain::translate::fill(
            &mailrs_domain::translate::gettext(
                "Skill scripts cannot run: bubblewrap failed to start a sandbox ({reason}).",
            ),
            &[("reason", String::from_utf8_lossy(&output.stderr).trim())],
        )),
        Err(err) => Err(mailrs_domain::translate::fill(
            &mailrs_domain::translate::gettext(
                "Skill scripts cannot run: bubblewrap failed to start a sandbox ({reason}).",
            ),
            &[("reason", &err.to_string())],
        )),
    }
}
