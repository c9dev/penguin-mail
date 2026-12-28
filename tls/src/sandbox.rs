//! The computer's own trusted certificates, inside a Flatpak.
//!
//! The sandbox's `/etc/ssl` holds the runtime's list, so a root certificate
//! the person added to their computer is missing from it. Flatpak offers the
//! computer's list through p11-kit alone, which rustls does not read. The
//! runtime's `trust` tool does, and rustls reads the file it writes when
//! `SSL_CERT_FILE` names it.

use std::path::Path;
use std::process::Command;

/// Makes every later connection trust what the computer trusts. Outside a
/// Flatpak nothing changes. When the list cannot be read, the runtime's own
/// list counts.
///
/// # Safety
///
/// It sets an environment variable, so no other thread may be running.
pub unsafe fn trust_what_the_computer_trusts() {
    if !Path::new("/.flatpak-info").exists() {
        return;
    }
    // The sandbox has this folder to itself.
    let Some(folder) = std::env::var_os("XDG_RUNTIME_DIR") else {
        return;
    };
    let file = Path::new(&folder).join("penguin-mail-trusted.pem");
    if std::env::var_os("SSL_CERT_FILE").is_some_and(|named| keeps(Path::new(&named), &file)) {
        return;
    }
    // SAFETY: the caller says no other thread is running.
    unsafe {
        if extract(&file) {
            std::env::set_var("SSL_CERT_FILE", &file);
        } else {
            eprintln!("could not read the computer's certificates; using the runtime's");
            std::env::remove_var("SSL_CERT_FILE");
        }
    }
}

/// Whether the person's own `SSL_CERT_FILE` stands. An app that restarts
/// hands on `ours`, which is read again, and a path from outside the sandbox
/// may name nothing in here.
fn keeps(named: &Path, ours: &Path) -> bool {
    named != ours && named.is_file()
}

/// Writes the certificates the computer trusts for servers to `file`, and
/// says whether it holds any. It takes about 40 ms; `timeout` keeps a
/// p11-kit that hangs from holding the window back.
fn extract(file: &Path) -> bool {
    let done = Command::new("timeout")
        .args(["5", "trust", "extract", "--overwrite"])
        .args(["--format=pem-bundle", "--filter=ca-anchors"])
        .arg("--purpose=server-auth")
        .arg(file)
        .status();
    done.is_ok_and(|status| status.success())
        && std::fs::read_to_string(file).is_ok_and(|pem| pem.contains("BEGIN CERTIFICATE"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_that_cannot_be_written_is_not_used() {
        assert!(!extract(Path::new("/nonexistent/trusted.pem")));
    }

    #[test]
    fn only_a_list_the_person_named_and_that_exists_is_kept() {
        let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        let ours = Path::new("/run/penguin-mail-trusted.pem");
        assert!(keeps(&here, ours));
        assert!(!keeps(&here, &here), "a restart reads the list again");
        assert!(!keeps(Path::new("/nonexistent/ca.pem"), ours));
    }

    /// Run inside the Flatpak runtime with its p11-kit socket.
    #[test]
    #[ignore = "needs a Flatpak sandbox"]
    fn a_root_added_to_the_computer_is_trusted() {
        // SAFETY: run with `--test-threads=1`.
        unsafe { trust_what_the_computer_trusts() };
        let file = std::env::var("SSL_CERT_FILE").expect("a list was read");
        let pem = std::fs::read_to_string(file).unwrap();
        println!("{} certificates", pem.matches("BEGIN CERTIFICATE").count());
        crate::client_config(443).unwrap();
    }
}
