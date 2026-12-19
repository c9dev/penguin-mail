//! Importing an OpenPGP key or an S/MIME certificate from a file the
//! person picked. Swift shows the chooser and reads the file; what the
//! chooser says, what the run does and what the report says are Rust's.
//!
//! The run goes through `Core::gpg` and `Core::gpgsm`, so every program
//! start is `mailrs_pgp::gnupg::Program::run` with the rules the engines
//! set: nothing here starts gpg itself, and Swift never sees a passphrase.

use mailrs_client::key_import::{self, Failure, Kind};

use crate::compose::Answer;
use crate::{FfiError, PenguinMail};

/// Which engine a file goes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum KeyKind {
    OpenPgp,
    Smime,
}

impl KeyKind {
    fn of(self) -> Kind {
        match self {
            KeyKind::OpenPgp => Kind::Pgp,
            KeyKind::Smime => Kind::Smime,
        }
    }
}

/// What the file chooser for one kind says and lists.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ImportPickerData {
    pub title: String,
    /// The filter's name, over the files that hold a key or certificate.
    pub name: String,
    /// Those files' suffixes, without the dot.
    pub suffixes: Vec<String>,
    /// What the Import button is called for a screen reader.
    pub button_name: String,
}

/// One key or certificate on the report.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ImportLineData {
    pub title: String,
    pub subtitle: Option<String>,
    /// What the import did for it.
    pub status: String,
}

/// What the dialog after an import says.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ImportReportData {
    pub heading: String,
    pub body: String,
    pub lines: Vec<ImportLineData>,
    /// "And 3 more", when more came in than the rows show.
    pub more: Option<String>,
    /// Offer Try Again.
    pub retry: bool,
    /// Something came in or changed, so the key rows should be read again.
    pub changed: bool,
}

fn data_of(
    kind: Kind,
    outcome: Result<&[mailrs_client::key_import::Import], Failure>,
) -> ImportReportData {
    let said = key_import::report(kind, outcome);
    ImportReportData {
        heading: said.heading,
        body: said.body,
        lines: said
            .lines
            .into_iter()
            .map(|line| ImportLineData {
                title: line.title,
                subtitle: line.subtitle,
                status: line.status,
            })
            .collect(),
        more: (said.more > 0).then(|| key_import::more_text(said.more)),
        retry: said.retry,
        changed: said.changed,
    }
}

#[uniffi::export]
impl PenguinMail {
    /// The chooser's words for `kind`.
    pub async fn import_picker(&self, kind: KeyKind) -> Result<ImportPickerData, FfiError> {
        self.run(move |_| -> Answer<ImportPickerData> {
            Box::pin(async move {
                let picker = key_import::picker(kind.of());
                Ok(ImportPickerData {
                    title: picker.title,
                    name: picker.name,
                    suffixes: picker.suffixes.into_iter().map(String::from).collect(),
                    button_name: picker.button_name,
                })
            })
        })
        .await?
    }

    /// Imports the bytes of a file the person picked and says how it
    /// went. A report always comes back, a refusal included, so the
    /// window draws one thing. What came in stays in the keyring when the
    /// window has closed before the answer.
    pub async fn import_keys(
        &self,
        kind: KeyKind,
        bytes: Vec<u8>,
    ) -> Result<ImportReportData, FfiError> {
        self.run(move |owned| -> Answer<ImportReportData> {
            Box::pin(async move {
                let kind = kind.of();
                let outcome = key_import::import(&owned.core, kind, &bytes).await;
                Ok(data_of(kind, outcome.as_deref().map_err(Clone::clone)))
            })
        })
        .await?
    }

    /// The report for a file that could not be read from disk.
    pub async fn unreadable_file(
        &self,
        kind: KeyKind,
        name: String,
        reason: String,
    ) -> Result<ImportReportData, FfiError> {
        self.run(move |_| -> Answer<ImportReportData> {
            Box::pin(async move {
                Ok(data_of(
                    kind.of(),
                    Err(key_import::unreadable(&name, &reason)),
                ))
            })
        })
        .await?
    }
}
