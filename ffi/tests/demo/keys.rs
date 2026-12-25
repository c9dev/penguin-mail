//! Importing a key or a certificate through `PenguinMail`.
//!
//! The demo core must never touch the keyring of whoever runs the tests,
//! so what a real gpg does with a file is tested where a GnuPG home of its
//! own can be given (`pgp/tests/import.rs`, `smime/tests/import.rs`). Here
//! the words and the demo's refusal.

use std::sync::Arc;

use mailrs_ffi::KeyKind;

use crate::common::{BOTH, Running, demo_lock};

/// A key file that would import if anything ran: the armor's frame is
/// enough, since the demo must refuse before gpg reads a byte.
const ARMOR: &[u8] =
    b"-----BEGIN PGP PUBLIC KEY BLOCK-----\n\nmDMEZ\n-----END PGP PUBLIC KEY BLOCK-----\n";

#[test]
fn the_demo_never_imports_into_a_real_keyring() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        let report = running
            .wait(30, mail.import_keys(KeyKind::OpenPgp, ARMOR.to_vec()))
            .unwrap();
        assert_eq!(report.heading, "Key Not Imported", "{mode:?}");
        assert_eq!(
            report.body, "Importing keys is turned off in the demo.",
            "{mode:?}"
        );
        assert!(
            !report.retry && !report.changed && report.lines.is_empty(),
            "{mode:?}"
        );
        let mail = Arc::clone(&running.mail);
        let report = running
            .wait(30, mail.import_keys(KeyKind::Smime, ARMOR.to_vec()))
            .unwrap();
        assert_eq!(report.heading, "Certificate Not Imported", "{mode:?}");
    }
}

#[test]
fn the_picker_words_come_from_rust() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        let picker = running
            .wait(30, mail.import_picker(KeyKind::OpenPgp))
            .unwrap();
        assert_eq!(picker.title, "Import OpenPGP Keys", "{mode:?}");
        assert_eq!(picker.name, "OpenPGP Keys", "{mode:?}");
        assert_eq!(picker.suffixes, ["asc", "gpg", "pgp", "key"], "{mode:?}");
        assert_eq!(picker.button_name, "Import OpenPGP Keys", "{mode:?}");
        let mail = Arc::clone(&running.mail);
        let picker = running
            .wait(30, mail.import_picker(KeyKind::Smime))
            .unwrap();
        assert_eq!(
            picker.suffixes,
            ["p12", "pfx", "pem", "crt", "cer"],
            "{mode:?}"
        );
    }
}

#[test]
fn a_file_that_could_not_be_read_says_why() {
    for mode in BOTH {
        let _demo = demo_lock();
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        let report = running
            .wait(
                30,
                mail.unreadable_file(KeyKind::Smime, "ada.p12".into(), "Permission denied".into()),
            )
            .unwrap();
        assert_eq!(report.heading, "Certificate Not Imported", "{mode:?}");
        assert_eq!(
            report.body, "Could not read ada.p12: Permission denied",
            "{mode:?}"
        );
        assert!(!report.retry, "{mode:?}");
    }
}
