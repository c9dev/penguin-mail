//! Making, renaming and deleting a label or folder: what each sheet asks
//! and says, for every window that offers them.

use mailrs_domain::translate::{fill, gettext};

use crate::offered::Filing;
use crate::sidebar::tree::Refusal;

/// A sheet that asks for a name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NameForm {
    pub heading: String,
    /// What the sheet says under the heading, when it says anything.
    pub body: Option<String>,
    pub placeholder: String,
    /// The text the field starts with.
    pub start: String,
    pub verb: String,
}

/// The sheet for a new one, nested under `parent` when given.
pub fn new_form(filing: Filing, parent: Option<&str>) -> NameForm {
    NameForm {
        heading: filing.new_heading(),
        body: None,
        placeholder: gettext("Name, or Parent/Name to nest it"),
        start: parent.map(|p| format!("{p}/")).unwrap_or_default(),
        verb: gettext("Create"),
    }
}

/// The sheet that renames the one called `current`.
pub fn rename_form(filing: Filing, current: &str) -> NameForm {
    NameForm {
        heading: filing.rename_heading(),
        body: Some(filing.rename_body()),
        placeholder: String::new(),
        start: current.to_string(),
        verb: gettext("Rename"),
    }
}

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

/// What the window says once `name` is made.
pub fn created_line(name: &str) -> String {
    fill(&gettext("Created “{name}”"), &[("name", name)])
}

/// Gmail's color number `index` of the palette, or none past its end.
pub fn color(index: usize) -> Option<mailrs_gmail::LabelColor> {
    let (background, text) = crate::format::LABEL_COLORS.get(index)?;
    Some(mailrs_gmail::LabelColor {
        background_color: background.to_string(),
        text_color: text.to_string(),
    })
}

/// What a dropped label that cannot land says.
pub fn refusal(filing: Filing, refusal: &Refusal) -> String {
    match refusal {
        Refusal::OwnSubtree => filing.inside_itself(),
        Refusal::Taken(name) => filing.name_taken(name),
    }
}

/// What the window says for an account that is not running.
pub fn not_connected() -> String {
    gettext("That account is not connected")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_one_nests_under_its_parent_by_a_typed_slash() {
        let form = new_form(Filing::Labels, Some("Work"));
        assert_eq!(form.heading, "New Label");
        assert_eq!(form.start, "Work/");
        assert_eq!(form.verb, "Create");
        assert_eq!(new_form(Filing::Folders, None).heading, "New Folder");
        assert_eq!(new_form(Filing::Folders, None).start, "");
    }

    #[test]
    fn a_rename_starts_on_the_current_name() {
        let form = rename_form(Filing::Folders, "Work/Tax");
        assert_eq!(form.heading, "Rename Folder");
        assert_eq!(form.start, "Work/Tax");
        assert!(form.body.is_some());
    }

    #[test]
    fn a_delete_says_what_happens_to_the_mail() {
        let label = delete_question(Filing::Labels, "Receipts", "Gmail");
        assert_eq!(label.heading, "Delete “Receipts”?");
        assert!(label.body.contains("stays in Gmail"), "{}", label.body);
        let folder = delete_question(Filing::Folders, "Receipts", "");
        assert_ne!(folder.body, label.body, "a folder holds the only copy");
        assert_eq!(deleted_line("Receipts"), "Deleted “Receipts”");
    }

    #[test]
    fn a_color_is_a_pair_from_gmails_palette() {
        assert!(color(0).is_some());
        assert!(color(crate::format::LABEL_COLORS.len()).is_none());
    }

    #[test]
    fn a_refused_drop_says_why() {
        assert_eq!(
            refusal(Filing::Labels, &Refusal::OwnSubtree),
            Filing::Labels.inside_itself()
        );
        assert!(refusal(Filing::Labels, &Refusal::Taken("A".into())).contains("A"));
    }
}
