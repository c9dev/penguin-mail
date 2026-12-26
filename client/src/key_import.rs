//! What importing an OpenPGP key or an S/MIME certificate says: the
//! words of the file chooser, the report after a run, and the run itself.
//!
//! Both windows draw the same sentences. The run goes through
//! `Core::gpg` or `Core::gpgsm`, so every gpg and gpgsm start is
//! `mailrs_pgp::gnupg::Program::run` with the rules `Pgp::import` and
//! `Smime::import` set: a passphrase-protected secret key may ask, nothing
//! else does. Nothing here starts a program of its own.

use mailrs_domain::translate::{fill, fill_plural, gettext};
use mailrs_pgp::PgpError;
use mailrs_pgp::gnupg::Change;

pub use mailrs_pgp::gnupg::Import;
use mailrs_smime::SmimeError;

use crate::core::Core;

/// Which engine a file goes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Pgp,
    Smime,
}

/// Why an import brought nothing in, in the reader's words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// The passphrase was wrong or never came. Trying again makes sense.
    Passphrase(String),
    /// Anything else: not a key, an unreadable file, a program that would
    /// not run.
    Other(String),
}

/// What the dialog after an import says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub heading: String,
    pub body: String,
    /// One row per key or certificate, the first [`SHOWN`] of them.
    pub lines: Vec<Line>,
    /// How many more came in than the rows show.
    pub more: usize,
    /// Whether to offer Try Again.
    pub retry: bool,
    /// Whether anything came in or changed, which is when the rows that say
    /// what the keyring holds are worth asking again.
    pub changed: bool,
}

/// One key or certificate on the dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    /// The name on it, or its address, or its fingerprint.
    pub title: String,
    /// The address, when the title is the name.
    pub subtitle: Option<String>,
    /// What the import did for it.
    pub status: String,
}

/// How many rows the dialog shows before it counts the rest.
pub const SHOWN: usize = 6;

/// The dialog's words for one import of `kind`.
pub fn report(kind: Kind, outcome: Result<&[Import], Failure>) -> Report {
    let found = match outcome {
        Ok(found) => found,
        Err(failure) => {
            let (body, retry) = match failure {
                Failure::Passphrase(reason) => (reason, true),
                Failure::Other(reason) => (reason, false),
            };
            return Report {
                heading: match kind {
                    Kind::Pgp => gettext("Key Not Imported"),
                    Kind::Smime => gettext("Certificate Not Imported"),
                },
                body,
                lines: Vec::new(),
                more: 0,
                retry,
                changed: false,
            };
        }
    };
    let changed = found
        .iter()
        .filter(|import| import.change != Change::Unchanged)
        .count();
    let secret = found
        .iter()
        .any(|import| import.secret && import.change == Change::New);
    let count = changed.to_string();
    let heading = match (kind, changed) {
        (_, 0) => gettext("Already Imported"),
        (Kind::Pgp, _) => fill_plural(
            "Key Imported",
            "{count} Keys Imported",
            changed,
            &[("count", &count)],
        ),
        (Kind::Smime, _) => fill_plural(
            "Certificate Imported",
            "{count} Certificates Imported",
            changed,
            &[("count", &count)],
        ),
    };
    let body = match (kind, changed, secret) {
        (Kind::Pgp, 0, _) => gettext("gpg already holds everything in this file."),
        (Kind::Smime, 0, _) => gettext("gpgsm already holds everything in this file."),
        (Kind::Pgp, _, true) => gettext(
            "You can sign and decrypt with the secret key now. gpg asks for its passphrase \
             the first time.",
        ),
        (Kind::Smime, _, true) => gettext("You can sign and decrypt with the secret key now."),
        (Kind::Pgp, _, false) => fill_plural(
            "You can encrypt to this person and check their signatures.",
            "You can encrypt to these people and check their signatures.",
            changed,
            &[],
        ),
        (Kind::Smime, _, false) => fill_plural(
            "Penguin Mail can check signatures made with this certificate.",
            "Penguin Mail can check signatures made with these certificates.",
            changed,
            &[],
        ),
    };
    Report {
        heading,
        body,
        lines: found.iter().take(SHOWN).map(line).collect(),
        more: found.len().saturating_sub(SHOWN),
        retry: false,
        changed: changed > 0,
    }
}

/// The row for one key or certificate.
fn line(import: &Import) -> Line {
    let (title, subtitle) = match (&import.name, &import.address) {
        (Some(name), address) => (name.clone(), address.clone()),
        (None, Some(address)) => (address.clone(), None),
        (None, None) => (short(&import.fingerprint), None),
    };
    let status = match (import.change, import.secret) {
        (Change::New, true) => gettext("New, with secret key"),
        (Change::New, false) => gettext("New"),
        (Change::Updated, _) => gettext("Updated"),
        (Change::Unchanged, _) => gettext("Already here"),
    };
    Line {
        title,
        subtitle,
        status,
    }
}

/// The last sixteen hex digits of a fingerprint in groups of four, the
/// way GnuPG prints a long key id, for a key that names nobody.
fn short(fingerprint: &str) -> String {
    let tail = fingerprint
        .get(fingerprint.len().saturating_sub(16)..)
        .unwrap_or(fingerprint);
    tail.as_bytes()
        .chunks(4)
        .map(|group| String::from_utf8_lossy(group).into_owned())
        .collect::<Vec<_>>()
        .join(" ")
}

/// The row under the others when more came in than they show.
pub fn more_text(more: usize) -> String {
    fill_plural(
        "And {count} more",
        "And {count} more",
        more,
        &[("count", &more.to_string())],
    )
}

/// The words for a file that could not be read from disk.
pub fn unreadable(file: &str, reason: &str) -> Failure {
    Failure::Other(fill(
        &gettext("Could not read {file}: {reason}"),
        &[("file", file), ("reason", reason)],
    ))
}

/// The words and file kinds of the file chooser for one engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picker {
    /// The chooser's title.
    pub title: String,
    /// The name of the filter that lists the files that hold one.
    pub name: String,
    /// Suffixes of those files, without the dot.
    pub suffixes: Vec<&'static str>,
    /// What the Import button is called for a screen reader.
    pub button_name: String,
}

/// The chooser's words for `kind`.
pub fn picker(kind: Kind) -> Picker {
    match kind {
        Kind::Pgp => Picker {
            title: gettext("Import OpenPGP Keys"),
            name: gettext("OpenPGP Keys"),
            suffixes: vec!["asc", "gpg", "pgp", "key"],
            button_name: gettext("Import OpenPGP Keys"),
        },
        Kind::Smime => Picker {
            title: gettext("Import S/MIME Certificates"),
            name: gettext("Certificates"),
            suffixes: vec!["p12", "pfx", "pem", "crt", "cer"],
            button_name: gettext("Import S/MIME Certificates"),
        },
    }
}

/// Why gpg brought nothing in, in the reader's words.
pub fn failure_of_pgp(err: &PgpError) -> Failure {
    Failure::Other(crate::pgp::explain(err))
}

/// Why gpgsm brought nothing in. A wrong or missing passphrase is worth
/// another try; the rest is not.
pub fn failure_of_smime(err: &SmimeError) -> Failure {
    let words = crate::smime::explain(err);
    match err {
        SmimeError::WrongPassphrase | SmimeError::NoPassphrase => Failure::Passphrase(words),
        _ => Failure::Other(words),
    }
}

/// Imports `file` through the engine for `kind`. The demo runs nothing: its
/// core would reach the person's own keyring, which a throwaway store of
/// sample accounts has no business changing.
pub async fn import(core: &Core, kind: Kind, file: &[u8]) -> Result<Vec<Import>, Failure> {
    if core.demo {
        return Err(Failure::Other(gettext(
            "Importing keys is turned off in the demo.",
        )));
    }
    // The engines run on a blocking thread, which takes its own copy.
    let bytes = file.to_vec();
    match kind {
        Kind::Pgp => match core.gpg(move |pgp| Ok(pgp.import(&bytes))).await {
            Ok(found) => found.map_err(|err| failure_of_pgp(&err)),
            Err(err) => Err(Failure::Other(err.to_string())),
        },
        Kind::Smime => match core.gpgsm(move |smime| Ok(smime.import(&bytes))).await {
            Ok(found) => found.map_err(|err| failure_of_smime(&err)),
            Err(err) => Err(Failure::Other(err.to_string())),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn import(change: Change, secret: bool) -> Import {
        Import {
            fingerprint: "0D89BEDC149B58A80A07BF825DC5D8408E896ECA".into(),
            change,
            secret,
            name: Some("Ada Lovelace".into()),
            address: Some("ada@example.test".into()),
        }
    }

    #[test]
    fn one_new_key_names_its_owner_and_address() {
        let said = report(Kind::Pgp, Ok(&[import(Change::New, false)]));
        assert_eq!(said.heading, "Key Imported");
        assert_eq!(
            said.lines,
            [Line {
                title: "Ada Lovelace".into(),
                subtitle: Some("ada@example.test".into()),
                status: "New".into(),
            }]
        );
        assert_eq!(
            said.body,
            "You can encrypt to this person and check their signatures."
        );
        assert!(!said.retry);
    }

    #[test]
    fn the_heading_counts_what_changed() {
        let found = [
            import(Change::New, false),
            import(Change::Updated, false),
            import(Change::Unchanged, false),
        ];
        let said = report(Kind::Pgp, Ok(&found));
        assert_eq!(said.heading, "2 Keys Imported");
        assert_eq!(said.lines[1].status, "Updated");
        assert_eq!(said.lines[2].status, "Already here");
    }

    #[test]
    fn a_new_secret_key_says_what_it_is_for() {
        let said = report(Kind::Smime, Ok(&[import(Change::New, true)]));
        assert_eq!(said.heading, "Certificate Imported");
        assert_eq!(said.lines[0].status, "New, with secret key");
        assert_eq!(
            said.body,
            "You can sign and decrypt with the secret key now."
        );
    }

    #[test]
    fn a_file_the_keyring_already_holds_says_nothing_changed() {
        let said = report(Kind::Smime, Ok(&[import(Change::Unchanged, true)]));
        assert_eq!(said.heading, "Already Imported");
        assert_eq!(said.body, "gpgsm already holds everything in this file.");
        assert_eq!(said.lines[0].status, "Already here");
    }

    #[test]
    fn a_wrong_passphrase_offers_another_try() {
        let said = report(
            Kind::Smime,
            Err(Failure::Passphrase(
                "That passphrase does not open this file.".into(),
            )),
        );
        assert_eq!(said.heading, "Certificate Not Imported");
        assert_eq!(said.body, "That passphrase does not open this file.");
        assert!(said.retry);
        assert!(said.lines.is_empty());
    }

    #[test]
    fn a_file_that_is_not_a_key_offers_no_second_try() {
        let said = report(
            Kind::Pgp,
            Err(Failure::Other("This file holds no OpenPGP key.".into())),
        );
        assert_eq!(said.heading, "Key Not Imported");
        assert!(!said.retry);
    }

    #[test]
    fn a_long_file_shows_some_rows_and_counts_the_rest() {
        let found = vec![import(Change::New, false); SHOWN + 3];
        let said = report(Kind::Pgp, Ok(&found));
        assert_eq!(said.lines.len(), SHOWN);
        assert_eq!(said.more, 3);
        assert_eq!(more_text(said.more), "And 3 more");
    }

    #[test]
    fn a_key_without_a_name_goes_by_its_address_or_its_fingerprint() {
        let mut bare = import(Change::New, false);
        bare.name = None;
        assert_eq!(line(&bare).title, "ada@example.test");
        assert_eq!(line(&bare).subtitle, None);
        bare.address = None;
        assert_eq!(line(&bare).title, "5DC5 D840 8E89 6ECA");
    }

    #[test]
    fn a_report_says_whether_anything_changed() {
        let new = report(Kind::Pgp, Ok(&[import(Change::New, false)]));
        let updated = report(Kind::Pgp, Ok(&[import(Change::Updated, false)]));
        let held = report(Kind::Pgp, Ok(&[import(Change::Unchanged, false)]));
        let failed = report(Kind::Pgp, Err(Failure::Other("no".into())));
        assert!(new.changed && updated.changed);
        assert!(!held.changed && !failed.changed);
    }

    #[test]
    fn a_wrong_passphrase_is_a_passphrase_failure() {
        assert!(matches!(
            failure_of_smime(&SmimeError::WrongPassphrase),
            Failure::Passphrase(_)
        ));
    }

    #[test]
    fn a_missing_passphrase_is_a_passphrase_failure() {
        assert!(matches!(
            failure_of_smime(&SmimeError::NoPassphrase),
            Failure::Passphrase(_)
        ));
    }

    #[test]
    fn any_other_smime_error_is_not_retried() {
        assert!(matches!(
            failure_of_smime(&SmimeError::NoGpgsm),
            Failure::Other(_)
        ));
        assert!(matches!(
            failure_of_pgp(&PgpError::NoGpg),
            Failure::Other(_)
        ));
    }

    #[test]
    fn the_picker_lists_the_suffixes_of_each_kind() {
        assert_eq!(picker(Kind::Pgp).suffixes, ["asc", "gpg", "pgp", "key"]);
        assert_eq!(
            picker(Kind::Smime).suffixes,
            ["p12", "pfx", "pem", "crt", "cer"]
        );
        assert_eq!(picker(Kind::Smime).name, "Certificates");
    }

    #[test]
    fn the_picker_names_the_button_for_a_screen_reader() {
        assert_eq!(picker(Kind::Pgp).button_name, "Import OpenPGP Keys");
        assert_eq!(
            picker(Kind::Smime).button_name,
            "Import S/MIME Certificates"
        );
    }

    #[test]
    fn an_unreadable_file_names_the_file_and_the_reason() {
        assert_eq!(
            unreadable("ada.asc", "Permission denied"),
            Failure::Other("Could not read ada.asc: Permission denied".into())
        );
    }
}
