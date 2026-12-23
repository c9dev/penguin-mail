//! Installing a downloaded release over the running copy.

use std::path::{Component, Path, PathBuf};
use std::process::Stdio;

use sha2::{Digest, Sha256};

use super::version::{Method, Version};
use mailrs_client::packaging::Packaging;

/// How this copy updates itself, or None when it does not. The rpm, a
/// Flatpak and a snap leave it to dnf or their store. Otherwise the
/// binary's path decides: under `/usr` it came from the .deb, inside a
/// cargo `target` directory it is a build tree, which never updates, and
/// anywhere else it came from a tarball or `scripts/install.sh`, into the
/// prefix two levels above it.
pub fn method_for(packaging: Packaging, exe: &Path) -> Option<Method> {
    if packaging.updated_by().is_some() {
        return None;
    }
    // The Linux tarball never fits Windows.
    if cfg!(windows) {
        return windows_method(exe);
    }
    // A macOS app is replaced as a signed bundle, never by the Linux installer.
    if exe.parent().is_some_and(|folder| {
        folder.ends_with("Contents/MacOS") || folder.ends_with("Contents/Resources")
    }) {
        return None;
    }
    if exe.starts_with("/usr") {
        return Some(Method::Deb);
    }
    if exe
        .components()
        .any(|c| c == Component::Normal("target".as_ref()))
    {
        return None;
    }
    let prefix = exe.parent()?.parent()?;
    Some(Method::Local {
        prefix: prefix.to_path_buf(),
    })
}

/// The Windows installer's update, for any copy but a build tree under a
/// cargo `target` folder. It reads the path as text, so it answers the same
/// on every system.
fn windows_method(exe: &Path) -> Option<Method> {
    let path = exe.to_string_lossy().to_lowercase().replace('\\', "/");
    if path.split('/').any(|part| part == "target") {
        None
    } else {
        Some(Method::WindowsInstaller)
    }
}

/// Where the update files of every version are kept.
fn update_dir() -> PathBuf {
    gtk::glib::user_cache_dir()
        .join(mailrs_sync::config::DIR_NAME)
        .join("update")
}

/// Where the files of the update to `version` are kept while it installs.
pub fn work_dir(version: Version) -> PathBuf {
    update_dir().join(version.to_string())
}

/// Removes the update folders of versions older than `running`: each one
/// holds a package and its unpacked tree, tens of megabytes, and nothing
/// else removes them. A newer folder is an update that did not go in, and
/// its log says why.
pub fn clear_old(running: Version) {
    clear_old_in(&update_dir(), running);
}

fn clear_old_in(root: &Path, running: Version) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let old = name
            .to_str()
            .and_then(Version::parse)
            .is_some_and(|version| version < running);
        if !old || !entry.path().is_dir() {
            continue;
        }
        if let Err(err) = std::fs::remove_dir_all(entry.path()) {
            tracing::info!(error = %err, folder = ?name, "could not remove an old update");
        }
    }
}

/// The command that installs the downloaded `setup` over this copy without
/// a window. This copy must quit first: the installer waits for it to
/// leave and then starts the new one, in the tray when `window_open` is
/// false.
pub fn windows_installer(setup: &Path, window_open: bool) -> std::process::Command {
    let mut command = std::process::Command::new(setup);
    command.args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"]);
    // A silent install that fails says why only in its log, kept beside
    // the download for the person to send.
    if let Some(folder) = setup.parent() {
        let mut log = std::ffi::OsString::from("/LOG=");
        log.push(folder.join("setup.log"));
        command.arg(log);
    }
    command.arg(if window_open {
        "/RELAUNCH=window"
    } else {
        "/RELAUNCH=background"
    });
    command
}

/// The checksum `SHA256SUMS` gives for one file, in `sha256sum`'s format.
pub fn expected_sum(sums: &str, file: &str) -> Option<String> {
    sums.lines().find_map(|line| {
        let (sum, name) = line.split_once(char::is_whitespace)?;
        (name.trim_start_matches([' ', '*']) == file).then(|| sum.to_lowercase())
    })
}

/// Refuses a download whose bytes do not hash to what the release lists,
/// and gives back the hash it matched, which the root side checks again.
pub fn verify(path: &Path, sums: &str, file: &str) -> Result<String, String> {
    let expected =
        expected_sum(sums, file).ok_or_else(|| format!("SHA256SUMS does not list {file}"))?;
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let actual: String = Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if actual == expected {
        Ok(actual)
    } else {
        Err(format!("{file} does not match its checksum"))
    }
}

/// Why an install stopped, and the log that says more.
#[derive(Debug)]
pub struct Failed {
    pub reason: String,
    pub log: PathBuf,
}

/// What pkexec runs as root for a .deb, with the checked hash as `$1` and
/// the package as `$2`. The file sits in a folder its owner can change
/// while the password prompt is up, so root copies it into a folder only
/// root can write, hashes that copy, and installs the copy only if the
/// hash is the one that was checked. It reads nothing from the
/// environment: the commands are found on a fixed path, and the
/// two arguments are the only input. `APT` is the apt-get to run.
const ROOT_SCRIPT: &str = r#"set -eu
umask 077
PATH=/usr/sbin:/usr/bin:/sbin:/bin
dir=$(mktemp -d /var/tmp/penguin-mail-update.XXXXXX)
trap 'rm -rf "$dir"' EXIT
cp -- "$2" "$dir/package.deb"
sum=$(sha256sum "$dir/package.deb")
[ "${sum%% *}" = "$1" ] || { echo "the package changed after it was checked" >&2; exit 3; }
chmod 711 "$dir"
chmod 644 "$dir/package.deb"
APT install -y "$dir/package.deb""#;

/// The exit status of [`ROOT_SCRIPT`] for a package that changed.
const PACKAGE_CHANGED: i32 = 3;

/// pkexec exits 126 when the person dismisses the password dialog, and 127
/// when they may not act as root at all.
const PKEXEC_REFUSED: [i32; 2] = [126, 127];

/// Installs `package` over this copy, writing everything the installer says
/// to `install.log` in `work`. A .deb goes through apt as root. A tarball
/// unpacks into `work` and runs its own `install-files.sh`, which leaves the
/// person's login item as it is.
pub async fn run(
    method: &Method,
    version: Version,
    package: &Path,
    sum: &str,
    work: &Path,
) -> Result<(), Failed> {
    // The Windows installer cannot run while this copy does, so it starts
    // as the app quits; see `App::restart_for_update`.
    if *method == Method::WindowsInstaller {
        return Ok(());
    }
    let log = work.join("install.log");
    let fail = |reason: String| Failed {
        reason,
        log: log.clone(),
    };
    std::fs::create_dir_all(work).map_err(|e| fail(e.to_string()))?;
    let out = std::fs::File::create(&log).map_err(|e| fail(e.to_string()))?;
    let output = || out.try_clone().map_err(|e| fail(e.to_string()));
    let mut command = match method {
        Method::Deb => {
            // The hash goes to a root shell, so it must be a bare hash.
            if sum.len() != 64 || !sum.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(fail("the checked hash is not a SHA-256 sum".into()));
            }
            let mut pkexec = tokio::process::Command::new("pkexec");
            pkexec
                .args([
                    "/bin/sh",
                    "-c",
                    &ROOT_SCRIPT.replace("APT", "apt-get"),
                    "sh",
                ])
                .arg(sum)
                .arg(package);
            pkexec
        }
        Method::WindowsInstaller => unreachable!("returned above"),
        Method::MacApp => unreachable!("the SwiftUI app installs nothing"),
        Method::Local { prefix } => {
            let unpacked = tokio::process::Command::new("tar")
                .arg("-xzf")
                .arg(package)
                .arg("-C")
                .arg(work)
                .stdin(Stdio::null())
                .stdout(output()?)
                .stderr(output()?)
                .status()
                .await
                .map_err(|e| fail(e.to_string()))?;
            if !unpacked.success() {
                return Err(fail(format!("could not unpack {}", package.display())));
            }
            let tree = work.join(super::version::tarball_name(&version));
            let mut script = tokio::process::Command::new(tree.join("install-files.sh"));
            script
                .arg(&tree)
                .env("PREFIX", prefix)
                .env("NO_AUTOSTART", "1");
            script
        }
    };
    let status = command
        .stdin(Stdio::null())
        .stdout(output()?)
        .stderr(output()?)
        .status()
        .await
        .map_err(|e| fail(e.to_string()))?;
    match status.code() {
        Some(0) => Ok(()),
        Some(code) if *method == Method::Deb && PKEXEC_REFUSED.contains(&code) => {
            Err(fail("the password prompt was dismissed".into()))
        }
        Some(PACKAGE_CHANGED) if *method == Method::Deb => Err(fail(
            "the package changed after it was checked, so nothing was installed".into(),
        )),
        _ => Err(fail(format!("the installer stopped with {status}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_update_folders_go_and_a_failed_updates_stays() {
        let dir = tempfile::tempdir().unwrap();
        for version in ["1.0.8", "1.0.9", "1.1.0", "1.2.0"] {
            let work = dir.path().join(version);
            std::fs::create_dir_all(work.join("tree")).unwrap();
            std::fs::write(work.join("package.deb"), b"x").unwrap();
        }
        clear_old_in(dir.path(), Version::parse("1.1.0").unwrap());
        assert!(!dir.path().join("1.0.8").exists());
        assert!(!dir.path().join("1.0.9").exists());
        assert!(dir.path().join("1.1.0/package.deb").exists());
        assert!(
            dir.path().join("1.2.0").exists(),
            "the log of an update that failed stays"
        );
    }

    #[test]
    fn a_nix_install_never_offers_to_replace_its_store_path() {
        assert_eq!(
            method_for(
                Packaging::Nix,
                Path::new("/nix/store/abc-penguin-mail-1.0.9/bin/.penguin-mail-wrapped")
            ),
            None,
        );
    }

    #[test]
    fn a_windows_install_updates_through_its_installer() {
        let exe = Path::new(r"C:\Users\a\AppData\Local\Programs\Penguin Mail\bin\penguin-mail.exe");
        assert_eq!(windows_method(exe), Some(Method::WindowsInstaller));
    }

    #[test]
    fn a_windows_build_tree_never_updates() {
        let exe = Path::new(r"C:\src\mail\target\release\penguin-mail.exe");
        assert_eq!(windows_method(exe), None);
    }

    #[cfg(not(windows))]
    #[test]
    fn the_binary_path_says_how_this_copy_was_installed() {
        let native = |exe: &str| method_for(Packaging::Native, Path::new(exe));
        assert_eq!(native("/usr/bin/penguin-mail"), Some(Method::Deb));
        assert_eq!(
            native("/home/ann/.local/bin/penguin-mail"),
            Some(Method::Local {
                prefix: "/home/ann/.local".into()
            })
        );
        assert_eq!(native("/home/ann/mail/target/release/penguin-mail"), None);
        assert_eq!(
            native("/Applications/Penguin Mail.app/Contents/MacOS/penguin-mail"),
            None
        );
        assert_eq!(
            native("/Applications/Penguin Mail.app/Contents/Resources/penguin-mail"),
            None
        );
    }

    #[test]
    fn a_package_something_else_updates_has_no_method() {
        // The rpm and the Arch package both install under /usr as the .deb
        // does, but dnf and pacman, not apt, bring their new versions.
        assert_eq!(
            method_for(Packaging::Rpm, Path::new("/usr/bin/penguin-mail")),
            None
        );
        assert_eq!(
            method_for(Packaging::Arch, Path::new("/usr/bin/penguin-mail")),
            None
        );
        assert_eq!(
            method_for(Packaging::Flatpak, Path::new("/app/bin/penguin-mail")),
            None
        );
        assert_eq!(
            method_for(
                Packaging::Snap,
                Path::new("/snap/penguin-mail/12/usr/bin/penguin-mail")
            ),
            None
        );
    }

    #[test]
    fn the_sums_file_names_each_file_once() {
        let sums = "AA11  penguin-mail_0.2.0_amd64.deb\nbb22 *penguin-mail-0.2.0-x86_64.tar.gz\n";
        assert_eq!(
            expected_sum(sums, "penguin-mail-0.2.0-x86_64.tar.gz").as_deref(),
            Some("bb22")
        );
        assert_eq!(
            expected_sum(sums, "penguin-mail_0.2.0_amd64.deb").as_deref(),
            Some("aa11")
        );
        assert_eq!(expected_sum(sums, "other"), None);
    }

    #[test]
    fn a_download_that_does_not_match_its_sum_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("pkg");
        std::fs::write(&file, b"hello").unwrap();
        let good = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824  pkg\n";
        assert!(verify(&file, good, "pkg").is_ok());
        assert!(verify(&file, &good.replace("2cf2", "0000"), "pkg").is_err());
        assert!(verify(&file, good, "missing").is_err());
    }

    /// Runs [`ROOT_SCRIPT`] as the test's user with `sum` as the checked
    /// hash, over a stand-in for apt-get that records the file it is
    /// given. `swap` changes the package after the hash was taken, as a
    /// program with the person's rights could while the prompt is up.
    #[cfg(unix)]
    fn root_script_run(sum: &str, swap: bool) -> (Option<i32>, Option<(String, Vec<u8>)>) {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let package = dir.path().join("pkg.deb");
        std::fs::write(&package, if swap { b"evil!" } else { b"hello" }).unwrap();
        let (path, bytes) = (dir.path().join("path"), dir.path().join("bytes"));
        let apt = dir.path().join("apt-get");
        std::fs::write(
            &apt,
            format!(
                "#!/bin/sh\nprintf '%s' \"$3\" > {}\ncat \"$3\" > {}\n",
                path.display(),
                bytes.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&apt, std::fs::Permissions::from_mode(0o755)).unwrap();
        let status = std::process::Command::new("/bin/sh")
            .arg("-c")
            .arg(ROOT_SCRIPT.replace("APT", apt.to_str().unwrap()))
            .arg("sh")
            .arg(sum)
            .arg(&package)
            .status()
            .unwrap();
        let installed = std::fs::read_to_string(&path)
            .ok()
            .zip(std::fs::read(&bytes).ok());
        (status.code(), installed)
    }

    #[cfg(unix)]
    const HELLO: &str = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";

    #[cfg(unix)]
    #[test]
    fn root_installs_a_copy_of_the_package_it_hashed() {
        let (code, installed) = root_script_run(HELLO, false);
        assert_eq!(code, Some(0));
        let (path, bytes) = installed.expect("apt-get was run");
        assert!(path.starts_with("/var/tmp/penguin-mail-update."), "{path}");
        assert_eq!(bytes, b"hello");
    }

    #[cfg(unix)]
    #[test]
    fn root_refuses_a_package_swapped_after_the_check() {
        let (code, installed) = root_script_run(HELLO, true);
        assert_eq!(code, Some(PACKAGE_CHANGED));
        assert!(installed.is_none(), "apt-get ran on the swapped package");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_tarball_installs_into_the_prefix_through_its_own_script() {
        let dir = tempfile::tempdir().unwrap();
        let name = super::super::version::tarball_name(&Version::parse("9.9.9").unwrap());
        let name = name.as_str();
        let tree = dir.path().join("src").join(name);
        std::fs::create_dir_all(tree.join("bin")).unwrap();
        std::fs::write(tree.join("bin/penguin-mail"), "new").unwrap();
        // Stands in for install-files.sh: copies the binary and says what
        // it was told about the login item.
        let script = tree.join("install-files.sh");
        std::fs::write(
            &script,
            "#!/bin/sh\nset -e\nmkdir -p \"$PREFIX/bin\"\n\
             cp \"$1/bin/penguin-mail\" \"$PREFIX/bin/\"\n\
             echo \"autostart=$NO_AUTOSTART\"\n",
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let package = dir.path().join(format!("{name}.tar.gz"));
        assert!(
            std::process::Command::new("tar")
                .arg("-czf")
                .arg(&package)
                .arg("-C")
                .arg(dir.path().join("src"))
                .arg(name)
                .status()
                .unwrap()
                .success()
        );
        let prefix = dir.path().join("prefix");
        let work = dir.path().join("work");
        let method = Method::Local {
            prefix: prefix.clone(),
        };
        run(
            &method,
            Version::parse("9.9.9").unwrap(),
            &package,
            "",
            &work,
        )
        .await
        .unwrap();
        assert_eq!(
            std::fs::read_to_string(prefix.join("bin/penguin-mail")).unwrap(),
            "new"
        );
        let log = std::fs::read_to_string(work.join("install.log")).unwrap();
        assert!(log.contains("autostart=1"), "{log}");
    }

    /// Runs the real `scripts/install-files.sh` into `prefix` with `home` as
    /// HOME, from a tree holding the files it copies.
    #[cfg(unix)]
    fn install_files(dir: &Path, prefix: &Path, home: &Path) {
        let tree = dir.join("tree");
        std::fs::create_dir_all(tree.join("bin")).unwrap();
        for name in ["penguin-mail", "penguin-mail-cli"] {
            std::fs::write(tree.join("bin").join(name), "#!/bin/sh\n").unwrap();
        }
        std::fs::create_dir_all(tree.join("share/icons/hicolor")).unwrap();
        std::fs::create_dir_all(tree.join("share/applications")).unwrap();
        std::fs::copy(
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/data/io.github.c9dev.PenguinMail.desktop"
            ),
            tree.join("share/applications/io.github.c9dev.PenguinMail.desktop"),
        )
        .unwrap();
        let output = std::process::Command::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../scripts/install-files.sh"
        ))
        .arg(&tree)
        .env("PREFIX", prefix)
        .env("HOME", home)
        .env_remove("NO_AUTOSTART")
        .output()
        .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    /// The program an Exec line starts, read the way GLib launches a
    /// desktop entry: the key file's string rule, `%%` as a field code,
    /// then the shell's quoting.
    #[cfg(unix)]
    fn program(entry: &Path) -> String {
        let file = gtk::glib::KeyFile::new();
        file.load_from_file(entry, gtk::glib::KeyFileFlags::NONE)
            .unwrap();
        let exec = file.string("Desktop Entry", "Exec").unwrap();
        let argv = gtk::glib::shell_parse_argv(exec.replace("%%", "%")).unwrap();
        argv[0].to_str().unwrap().to_string()
    }

    #[cfg(unix)]
    #[test]
    fn the_install_script_quotes_a_prefix_with_a_space() {
        let dir = tempfile::tempdir().unwrap();
        let prefix = dir.path().join(r#"Penguin Mail $HOME `x` "y" \z 100%"#);
        let home = dir.path().join("home");
        install_files(dir.path(), &prefix, &home);

        let exe = prefix.join("bin/penguin-mail");
        let quoted = crate::autostart::exec_argument(&exe);
        let launcher = prefix.join("share/applications/io.github.c9dev.PenguinMail.desktop");
        let text = std::fs::read_to_string(&launcher).unwrap();
        assert!(text.contains(&format!("\nExec={quoted} %u\n")), "{text}");
        assert!(
            text.contains(&format!("\nExec={quoted} --compose\n")),
            "{text}"
        );
        assert_eq!(program(&launcher), exe.to_str().unwrap());

        let login = home.join(".config/autostart/io.github.c9dev.PenguinMail.desktop");
        let text = std::fs::read_to_string(&login).unwrap();
        assert!(
            text.contains(&format!("\nExec={quoted} --background\n")),
            "{text}"
        );
        assert_eq!(program(&login), exe.to_str().unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn a_login_item_carried_from_an_old_name_quotes_the_prefix_too() {
        let dir = tempfile::tempdir().unwrap();
        let prefix = dir.path().join("Penguin Mail");
        let home = dir.path().join("home");
        let autostart = home.join(".config/autostart");
        std::fs::create_dir_all(&autostart).unwrap();
        std::fs::write(
            autostart.join("dev.mailrs.Mailrs.desktop"),
            "[Desktop Entry]\nType=Application\nName=mailrs\n\
             Exec=/old/bin/mailrs --background\nIcon=dev.mailrs.Mailrs\n\
             X-GNOME-Autostart-enabled=false\n",
        )
        .unwrap();
        install_files(dir.path(), &prefix, &home);

        let exe = prefix.join("bin/penguin-mail");
        let login = autostart.join("io.github.c9dev.PenguinMail.desktop");
        let text = std::fs::read_to_string(&login).unwrap();
        let quoted = crate::autostart::exec_argument(&exe);
        assert!(
            text.contains(&format!("\nExec={quoted} --background\n")),
            "{text}"
        );
        // The person had turned it off, and it stays off.
        assert!(text.contains("X-GNOME-Autostart-enabled=false"), "{text}");
        assert_eq!(program(&login), exe.to_str().unwrap());
        assert!(!autostart.join("dev.mailrs.Mailrs.desktop").exists());
    }

    #[tokio::test]
    async fn a_package_that_will_not_unpack_reports_its_log() {
        let dir = tempfile::tempdir().unwrap();
        let method = Method::Local {
            prefix: dir.path().join("prefix"),
        };
        let missing = dir.path().join("nothing.tar.gz");
        let work = dir.path().join("work");
        let failed = run(
            &method,
            Version::parse("9.9.9").unwrap(),
            &missing,
            "",
            &work,
        )
        .await
        .unwrap_err();
        assert_eq!(failed.log, work.join("install.log"));
        assert!(failed.reason.contains("could not unpack"));
    }
}
