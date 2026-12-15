//! Restart Now, for the switch to the native windows: the app leaves the
//! way Quit leaves, and a small shell waits for this process to end before
//! it opens the app again. The new copy must not start while this one
//! still holds the sync lock, and `open -n` on a bundle starts a second
//! copy, so the wait is the relaunch's own.

use std::ffi::OsString;
use std::path::Path;

/// Waits for the process `$1` to end, then runs the rest of its
/// arguments. The process and the command arrive as arguments, never
/// inside the script, so no name or path reaches the shell's parser.
const WAIT_THEN_RUN: &str =
    "pid=$1; shift; while kill -0 \"$pid\" 2>/dev/null; do sleep 0.2; done; exec \"$@\"";

/// The command line that starts the app again once process `pid` ended:
/// `open -n` on the bundle around `exe`, or `exe` itself outside one, as
/// under `cargo run`. `args` are the flags this copy started with.
pub(crate) fn relaunch(pid: u32, exe: &Path, args: &[OsString]) -> Vec<OsString> {
    let mut argv: Vec<OsString> = vec![
        "/bin/sh".into(),
        "-c".into(),
        WAIT_THEN_RUN.into(),
        "sh".into(),
        pid.to_string().into(),
    ];
    match bundle_of(exe) {
        Some(bundle) => {
            argv.extend(["open".into(), "-n".into(), bundle.as_os_str().to_owned()]);
            if !args.is_empty() {
                argv.push("--args".into());
                argv.extend(args.iter().cloned());
            }
        }
        None => {
            argv.push(exe.as_os_str().to_owned());
            argv.extend(args.iter().cloned());
        }
    }
    argv
}

/// The `.app` folder `exe` runs from, when it sits where a bundle keeps
/// its executable: `Name.app/Contents/MacOS/`.
fn bundle_of(exe: &Path) -> Option<&Path> {
    let macos = exe.parent()?;
    let contents = macos.parent()?;
    let bundle = contents.parent()?;
    let named = |path: &Path, name: &str| path.file_name().is_some_and(|n| n == name);
    let is_app = bundle.extension().is_some_and(|e| e == "app");
    (named(macos, "MacOS") && named(contents, "Contents") && is_app).then_some(bundle)
}

#[cfg(all(target_os = "macos", feature = "native-mac"))]
pub(crate) use glue::now;

#[cfg(all(target_os = "macos", feature = "native-mac"))]
mod glue {
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    use std::rc::Rc;

    use mailrs_domain::translate::gettext;

    use crate::app::App;
    use crate::ui::window::Notice;

    /// Leaves as Quit does, held sends and native composers first, then
    /// starts the relaunch and ends. A relaunch that cannot start says so,
    /// and the app stays as it is.
    pub(crate) fn now(app: &Rc<App>) {
        let weak = Rc::downgrade(app);
        app.leave_with(move || match spawn() {
            Ok(()) => true,
            Err(err) => {
                tracing::warn!(error = %err, "could not start the relaunch");
                if let Some(app) = weak.upgrade() {
                    app.tell_window(Notice::Toast(gettext(
                        "Penguin Mail could not restart. Open it again to use the new setting.",
                    )));
                }
                false
            }
        });
    }

    fn spawn() -> std::io::Result<()> {
        let exe = mailrs_client::exe::launcher()?;
        let args: Vec<_> = std::env::args_os().skip(1).collect();
        let argv = super::relaunch(std::process::id(), &exe, &args);
        // A group of its own, so a terminal's Control-C for this copy
        // does not reach the one waiting to start the next.
        Command::new(&argv[0])
            .args(&argv[1..])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
            .map(drop)
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::path::Path;

    use super::relaunch;

    fn words(argv: &[OsString]) -> Vec<&str> {
        argv.iter().map(|a| a.to_str().unwrap()).collect()
    }

    #[test]
    fn the_relaunch_command_quotes_a_bundle_path_with_spaces() {
        let exe = Path::new("/Applications/Penguin Mail.app/Contents/MacOS/penguin-mail");
        let argv = relaunch(4242, exe, &[]);
        let argv = words(&argv);
        assert_eq!(argv[..2], ["/bin/sh", "-c"]);
        // The script names neither the process nor the path: both arrive
        // as arguments, so no character in them reaches the shell's parser.
        assert!(!argv[2].contains("4242"));
        assert!(!argv[2].contains("Penguin"));
        assert_eq!(
            argv[3..],
            ["sh", "4242", "open", "-n", "/Applications/Penguin Mail.app"]
        );
    }

    #[test]
    fn a_bundle_started_with_flags_gets_them_again() {
        let exe = Path::new("/Applications/Penguin Mail.app/Contents/MacOS/penguin-mail");
        let argv = relaunch(7, exe, &["--demo".into()]);
        assert_eq!(
            words(&argv)[3..],
            [
                "sh",
                "7",
                "open",
                "-n",
                "/Applications/Penguin Mail.app",
                "--args",
                "--demo"
            ]
        );
    }

    #[test]
    fn outside_a_bundle_the_binary_runs_again_with_its_flags() {
        let exe = Path::new("/Users/me/my code/target/debug/penguin-mail");
        let argv = relaunch(7, exe, &["--demo".into()]);
        assert_eq!(
            words(&argv)[3..],
            [
                "sh",
                "7",
                "/Users/me/my code/target/debug/penguin-mail",
                "--demo"
            ]
        );
        // A folder that only looks like a bundle from its name is not one.
        let loose = Path::new("/tmp/Fake.app/penguin-mail");
        assert_eq!(
            words(&relaunch(7, loose, &[]))[3..],
            ["sh", "7", "/tmp/Fake.app/penguin-mail"]
        );
    }
}
