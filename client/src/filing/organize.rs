//! Making, renaming and deleting a label or folder: what each sheet asks
//! and says, for every window that offers them.

use mailrs_domain::translate::{fill, gettext};

use crate::offered::Filing;

/// The question before a label or folder goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeleteQuestion {
    pub heading: String,
    pub body: String,
    pub verb: String,
}

/// What deleting `name` asks. `provider` is the name of the service that
/// keeps the mail, which a label leaves behind.
pub fn delete_question(filing: Filing, name: &str, provider: &str) -> DeleteQuestion {
    DeleteQuestion {
        heading: fill(&gettext("Delete “{name}”?"), &[("name", name)]),
        body: filing.delete_body(provider),
        verb: gettext("Delete"),
    }
}

/// What the window says once `name` is deleted.
pub fn deleted_line(name: &str) -> String {
    fill(&gettext("Deleted “{name}”"), &[("name", name)])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_delete_says_what_happens_to_the_mail() {
        let label = delete_question(Filing::Labels, "Receipts", "Gmail");
        assert_eq!(label.heading, "Delete “Receipts”?");
        assert!(label.body.contains("stays in Gmail"), "{}", label.body);
        let folder = delete_question(Filing::Folders, "Receipts", "");
        assert_ne!(folder.body, label.body, "a folder holds the only copy");
        assert_eq!(deleted_line("Receipts"), "Deleted “Receipts”");
    }
}
