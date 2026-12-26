//! The contact form: what it asks, what it checks and what a save
//! writes. The window keeps the widgets and the person's typing; the
//! rules are here. No widgets.

use mailrs_domain::AccountId;
use mailrs_domain::contact::{Changes, Details, Field};
use mailrs_domain::translate::{fill, fill_plural, gettext};
use mailrs_gmail::ContactFields;
use mailrs_store::address_book::{Contact, Link};

use super::book::Data;
use super::lists::List;
use super::people::{self, Person};
use crate::format::account_label;

/// What the form holds, as the person typed it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Values {
    pub name: String,
    pub organization: String,
    pub emails: Vec<String>,
    pub phones: Vec<String>,
    pub birthday: String,
    pub notes: String,
    pub addresses: Vec<[String; 7]>,
    pub urls: Vec<String>,
    pub groups: Vec<String>,
    pub dates: Vec<Field>,
    pub custom: Vec<Field>,
}

fn trimmed(rows: Vec<String>) -> Vec<String> {
    rows.into_iter()
        .map(|r| r.trim().to_string())
        .filter(|r| !r.is_empty())
        .collect()
}

fn fields(rows: Vec<Field>) -> Vec<Field> {
    rows.into_iter()
        .map(|f| Field {
            label: f.label.trim().to_string(),
            value: f.value.trim().to_string(),
        })
        .filter(|f| !f.label.is_empty() || !f.value.is_empty())
        .collect()
}

impl Values {
    /// The values of a saved contact, as the form opens with them.
    pub fn of(contact: &Contact) -> Values {
        let d = &contact.details;
        Values {
            name: contact.name.clone().unwrap_or_default(),
            organization: contact.organization.clone().unwrap_or_default(),
            emails: contact.emails.clone(),
            phones: phones_of(contact),
            birthday: d.birthday.clone(),
            notes: d.notes.clone(),
            addresses: d.addresses.clone(),
            urls: d.urls.clone(),
            groups: d.groups.clone(),
            dates: d.dates.clone(),
            custom: d.custom.clone(),
        }
    }

    /// The values without surrounding spaces and without empty rows, as a
    /// save reads them. The notes keep their spaces.
    pub fn cleaned(self) -> Values {
        Values {
            name: self.name.trim().to_string(),
            organization: self.organization.trim().to_string(),
            emails: trimmed(self.emails),
            phones: trimmed(self.phones),
            birthday: self.birthday.trim().to_string(),
            notes: self.notes,
            addresses: self
                .addresses
                .into_iter()
                .map(|a| a.map(|p| p.trim().to_string()))
                .filter(|a| a.iter().any(|p| !p.is_empty()))
                .collect(),
            urls: trimmed(self.urls),
            groups: trimmed(self.groups),
            dates: fields(self.dates),
            custom: fields(self.custom),
        }
    }
}

/// The phone numbers of a contact: the list when it has one, else the
/// one the row shows.
fn phones_of(contact: &Contact) -> Vec<String> {
    if contact.details.phones.is_empty() {
        contact.phone.iter().cloned().collect()
    } else {
        contact.details.phones.clone()
    }
}

/// What the form does to the photo.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum PhotoChange {
    #[default]
    Keep,
    Remove,
    Replace(Vec<u8>),
}

impl PhotoChange {
    fn bytes(&self) -> Option<Vec<u8>> {
        match self {
            PhotoChange::Keep => None,
            // The provider's way to say remove: an empty photo.
            PhotoChange::Remove => Some(Vec::new()),
            PhotoChange::Replace(bytes) => Some(bytes.clone()),
        }
    }
}

fn changed<T: PartialEq>(old: T, new: T) -> Option<T> {
    (old != new).then_some(new)
}

/// The fields of `values` that differ from `original`, which is what an
/// update writes. `values` should be [`Values::cleaned`].
pub fn changes(original: &Contact, values: &Values, photo: &PhotoChange) -> ContactFields {
    let before = &original.details;
    ContactFields {
        name: changed(
            original.name.clone().unwrap_or_default(),
            values.name.clone(),
        ),
        organization: changed(
            original.organization.clone().unwrap_or_default(),
            values.organization.clone(),
        ),
        emails: changed(original.emails.clone(), values.emails.clone()),
        phones: changed(phones_of(original), values.phones.clone()),
        photo: photo.bytes(),
        details: Changes {
            birthday: changed(before.birthday.clone(), values.birthday.clone()),
            notes: changed(before.notes.clone(), values.notes.clone()),
            addresses: changed(before.addresses.clone(), values.addresses.clone()),
            urls: changed(before.urls.clone(), values.urls.clone()),
            groups: changed(before.groups.clone(), values.groups.clone()),
            dates: changed(before.dates.clone(), values.dates.clone()),
            custom: changed(before.custom.clone(), values.custom.clone()),
        },
        expected_revision: (!before.revision.is_empty()).then(|| before.revision.clone()),
        expected_groups: None,
        creation_key: None,
        address_book: None,
    }
}

/// Whether a new contact can be saved: it has a name or an address, and
/// some account keeps contacts.
pub fn can_save_new(values: &Values, has_target: bool) -> bool {
    has_target
        && (!values.name.trim().is_empty() || values.emails.iter().any(|e| !e.trim().is_empty()))
}

/// Refuses a save the form cannot make, in the words the person reads.
/// `owner_reads` is whether the account that would keep the contact still
/// reads contacts.
pub fn check(values: &Values, owner_reads: bool, demo: bool) -> Result<(), String> {
    if values.name.is_empty() && values.emails.is_empty() {
        return Err(gettext("Enter a name or an email address."));
    }
    if values
        .emails
        .iter()
        .any(|e| !e.contains('@') || e.chars().any(char::is_whitespace))
    {
        return Err(gettext("Enter a valid email address."));
    }
    if !demo && !owner_reads {
        return Err(gettext("Contacts access for this account was turned off."));
    }
    Ok(())
}

/// What a failed save says.
pub fn saved_error(reason: &str) -> String {
    fill(
        &gettext("Could not save the contact: {reason}"),
        &[("reason", reason)],
    )
}

/// What a save comes to.
#[derive(Debug, Clone, PartialEq)]
pub enum Plan {
    /// A saved contact, with nothing changed: close the form.
    Nothing,
    /// Write `fields` to the account, and keep `demo` in the demo's store.
    Write {
        fields: Box<ContactFields>,
        demo: Box<Contact>,
    },
}

/// Plans a save of `values`, which should be [`Values::cleaned`], into
/// `owner`. `original` is the contact being edited, none for a new one;
/// `key` names a new contact in the demo's store.
pub fn plan(
    original: Option<&Contact>,
    owner: AccountId,
    values: Values,
    photo: &PhotoChange,
    key: &str,
) -> Plan {
    let new = original.is_none();
    let base = original.cloned().unwrap_or_default();
    let mut fields = changes(&base, &values, photo);
    if new && fields.name.is_none() {
        fields.name = Some(values.name.clone());
    }
    if fields.details.groups.is_some() {
        // A save must not drop a group the contact was read with.
        fields.expected_groups = (!new).then(|| base.details.groups.clone());
    }
    if !new && fields.is_empty() {
        return Plan::Nothing;
    }
    let demo = Contact {
        account_id: owner,
        resource: if new {
            format!("demo/{key}")
        } else {
            base.resource.clone()
        },
        name: Some(values.name),
        organization: Some(values.organization),
        emails: values.emails,
        phone: values.phones.first().cloned(),
        details: Details {
            phones: values.phones,
            birthday: values.birthday,
            notes: values.notes,
            addresses: values.addresses,
            urls: values.urls,
            groups: values.groups,
            dates: values.dates,
            custom: values.custom,
            ..Default::default()
        },
        ..base
    };
    Plan::Write {
        fields: Box::new(fields),
        demo: Box::new(demo),
    }
}

/// How one row of a section is typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shape {
    /// One text per row.
    Plain,
    /// A label and a value.
    Labeled,
    /// The seven parts of a postal address.
    Address,
}

/// Which list of the values a section holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SectionKind {
    Emails,
    Phones,
    Addresses,
    Urls,
    Groups,
    Dates,
    Custom,
}

/// One list of rows in the form: its title, its Add line, the label of
/// each part of a row, and the rows it opens with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    pub kind: SectionKind,
    pub shape: Shape,
    /// The heading, none for the sections drawn with the name.
    pub title: Option<String>,
    pub add: String,
    pub labels: Vec<String>,
    /// The label of the first row when it differs from the others.
    pub first: Option<String>,
    pub rows: Vec<Vec<String>>,
    /// A new contact opens with this many empty rows.
    pub at_least: usize,
}

/// A form, opened.
#[derive(Debug, Clone, PartialEq)]
pub struct Open {
    /// The contact being edited, none for a new one.
    pub original: Option<Contact>,
    pub new: bool,
    pub title: String,
    /// The accounts a contact can be saved to.
    pub targets: Vec<AccountId>,
    /// The account chosen at first, an index into `targets`.
    pub chosen: usize,
    /// The contacts of the person that can be edited, one per account.
    pub others: Vec<Contact>,
    pub hint: String,
    pub values: Values,
    pub sections: Vec<Section>,
    pub has_photo: bool,
    /// What a new contact says when there is no account to save to.
    pub no_targets: Option<String>,
}

fn section(
    kind: SectionKind,
    title: Option<String>,
    add: String,
    labels: Vec<String>,
    first: Option<String>,
    rows: Vec<Vec<String>>,
    at_least: usize,
) -> Section {
    let shape = match kind {
        SectionKind::Addresses => Shape::Address,
        SectionKind::Dates | SectionKind::Custom => Shape::Labeled,
        _ => Shape::Plain,
    };
    Section {
        kind,
        shape,
        title,
        add,
        labels,
        first,
        rows,
        at_least,
    }
}

/// The lists of rows of the form, filled from `values`.
pub fn sections(values: &Values, new: bool) -> Vec<Section> {
    let plain = |rows: &[String]| rows.iter().map(|r| vec![r.clone()]).collect::<Vec<_>>();
    let pairs = |rows: &[Field]| {
        rows.iter()
            .map(|f| vec![f.label.clone(), f.value.clone()])
            .collect::<Vec<_>>()
    };
    let one = usize::from(new);
    vec![
        section(
            SectionKind::Emails,
            None,
            gettext("Add email"),
            vec![gettext("Other email")],
            Some(gettext("Email")),
            plain(&values.emails),
            one,
        ),
        section(
            SectionKind::Phones,
            None,
            gettext("Add phone"),
            vec![gettext("Phone")],
            None,
            plain(&values.phones),
            one,
        ),
        section(
            SectionKind::Addresses,
            Some(gettext("Postal addresses")),
            gettext("Add postal address"),
            vec![
                gettext("PO box"),
                gettext("Extended address"),
                gettext("Street"),
                gettext("City"),
                gettext("Region"),
                gettext("Postal code"),
                gettext("Country"),
            ],
            None,
            values.addresses.iter().map(|a| a.to_vec()).collect(),
            0,
        ),
        section(
            SectionKind::Urls,
            Some(gettext("Websites")),
            gettext("Add website"),
            vec![gettext("Website")],
            None,
            plain(&values.urls),
            0,
        ),
        section(
            SectionKind::Groups,
            Some(gettext("Groups")),
            gettext("Add group"),
            vec![gettext("Group")],
            None,
            plain(&values.groups),
            0,
        ),
        section(
            SectionKind::Dates,
            Some(gettext("Other dates")),
            gettext("Add date"),
            vec![gettext("Label"), gettext("Date")],
            None,
            pairs(&values.dates),
            0,
        ),
        section(
            SectionKind::Custom,
            Some(gettext("Custom fields")),
            gettext("Add custom field"),
            vec![gettext("Label"), gettext("Value")],
            None,
            pairs(&values.custom),
            0,
        ),
    ]
}

/// The line that deletes the contact a form edits, none when the account
/// keeps the contact read only.
pub fn delete_line(contact: &Contact) -> Option<String> {
    (!contact.details.read_only).then(|| {
        fill(
            &gettext("Delete {name} from {account}"),
            &[
                ("name", contact.display()),
                ("account", &account_label(contact.account_id).short),
            ],
        )
    })
}

/// The words above a new contact's form.
pub fn new_hint() -> String {
    gettext(
        "A new contact is saved into one account. The other accounts do not get a copy. Add a name or an email. Save stays off until one of those is filled in.",
    )
}

/// Opens the form for `contact`, or a new contact with none. `list` is
/// the list on screen and `targets` the accounts that keep contacts.
pub fn open(data: &Data, contact: Option<&Contact>, list: &List, targets: &[AccountId]) -> Open {
    let contacts = &data.contacts;
    let new = contact.is_none();
    let original = contact.cloned().unwrap_or_default();
    let key = (original.account_id, original.resource.clone());
    let person = contact.and_then(|_| {
        data.grouped.iter().find(|p| {
            p.members
                .iter()
                .any(|&i| (contacts[i].account_id, contacts[i].resource.clone()) == key)
        })
    });
    let others: Vec<Contact> = person
        .map(|p| {
            people::editable_members(p, contacts, &data.links)
                .into_iter()
                .map(|i| contacts[i].clone())
                .collect()
        })
        .unwrap_or_default();
    let chosen = targets
        .iter()
        .position(|a| *a == original.account_id)
        .unwrap_or_else(|| match list {
            List::Account(id) => targets.iter().position(|a| a == id).unwrap_or(0),
            _ => 0,
        });
    let values = Values::of(&original);
    let hint = match contact {
        Some(c) => edit_hint(c, contacts, &data.links, person, list),
        None => new_hint(),
    };
    Open {
        sections: sections(&values, new),
        values,
        new,
        title: if new {
            gettext("New contact")
        } else {
            gettext("Edit contact")
        },
        targets: targets.to_vec(),
        chosen,
        others,
        hint,
        has_photo: original.photo_file.is_some(),
        no_targets: (new && targets.is_empty())
            .then(|| gettext("Turn contacts on for an account first.")),
        original: contact.cloned(),
    }
}

/// The words above the form of a saved contact, naming the account it
/// will change.
pub fn edit_hint(
    contact: &Contact,
    contacts: &[Contact],
    links: &[Link],
    person: Option<&Person>,
    list: &List,
) -> String {
    let account = account_label(contact.account_id).short;
    let mine = (contact.account_id, contact.resource.clone());
    let linked = links.iter().find(|l| l.a == mine || l.b == mine);
    let other_of = |l: &Link| {
        let key = if l.a == mine { &l.b } else { &l.a };
        contacts
            .iter()
            .find(|c| (c.account_id, c.resource.clone()) == *key)
    };
    if let Some(link) = linked
        && let Some(other) = other_of(link)
    {
        let shown_here = (link.shown_a && link.a == mine) || (!link.shown_a && link.b == mine);
        let other_account = account_label(other.account_id).short;
        return if shown_here && !matches!(list, List::Account(_)) {
            fill(
                &gettext(
                    "Editing the {account} contact. The All contacts row uses this name. {other_account} still has {other}, and linking does not change that record. Nothing is written until you press Save.",
                ),
                &[
                    ("account", &account),
                    ("other_account", &other_account),
                    ("other", other.display()),
                ],
            )
        } else {
            fill(
                &gettext(
                    "Editing the {account} contact for {name}. {other_account} keeps {other}. Nothing is written until you press Save.",
                ),
                &[
                    ("account", &account),
                    ("name", contact.display()),
                    ("other_account", &other_account),
                    ("other", other.display()),
                ],
            )
        };
    }
    let across: Vec<String> = person
        .map(|p| {
            p.accounts
                .iter()
                .filter(|a| **a != contact.account_id)
                .map(|a| account_label(*a).short)
                .collect()
        })
        .unwrap_or_default();
    if across.is_empty() {
        fill(
            &gettext("Editing the {account} contact. Nothing is written until you press Save."),
            &[("account", &account)],
        )
    } else {
        let refs: Vec<&str> = across.iter().map(String::as_str).collect();
        fill_plural(
            "Editing the {account} contact. {others} keeps its own. Nothing is written until you press Save.",
            "Editing the {account} contact. {others} keep their own. Nothing is written until you press Save.",
            across.len(),
            &[
                ("account", &account),
                ("others", &crate::protection::joined(&refs)),
            ],
        )
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use mailrs_domain::{Account, AccountState};
    use mailrs_store::address_book::Link as Joined;

    use super::*;
    use crate::contacts::book::{Stored, Switches, build};
    use crate::format::{AccountName, set_account_labels};
    use crate::settings::Settings;

    fn contact(account: AccountId, resource: &str, name: &str, emails: &[&str]) -> Contact {
        Contact {
            account_id: account,
            resource: resource.into(),
            name: Some(name.into()),
            emails: emails.iter().map(|e| e.to_string()).collect(),
            ..Contact::default()
        }
    }

    fn data_of(contacts: Vec<Contact>, links: Vec<Joined>) -> Data {
        set_account_labels(HashMap::from([
            (
                1,
                AccountName {
                    short: "Work".into(),
                    full: "a".into(),
                },
            ),
            (
                2,
                AccountName {
                    short: "Fernwood".into(),
                    full: "b".into(),
                },
            ),
        ]));
        let accounts: Vec<Account> = [(1, "a@x.example"), (2, "b@x.example")]
            .iter()
            .map(|(id, email)| Account {
                mail_off: false,
                id: *id,
                email: email.to_string(),
                state: AccountState::Ok,
                provider: Default::default(),
                provider_name: None,
            })
            .collect();
        let settings = Settings {
            contact_accounts: vec!["a@x.example".into(), "b@x.example".into()],
            ..Settings::default()
        };
        build(
            Stored {
                contacts,
                links,
                correspondents: Vec::new(),
                images: Vec::new(),
                seen: HashMap::new(),
            },
            &accounts,
            false,
            &settings,
            &Switches::default(),
            |_| false,
        )
        .data
    }

    fn mara() -> Contact {
        let mut c = contact(1, "a", "Mara Voss", &["mara@x.example"]);
        c.organization = Some("Fernwood".into());
        c.phone = Some("+1 555 0100".into());
        c.details.groups = vec!["Family".into()];
        c.details.revision = "r1".into();
        c
    }

    #[test]
    fn the_delete_line_names_the_contact_and_its_account_and_a_read_only_one_has_none() {
        data_of(vec![], vec![]);
        let mut ours = contact(1, "r1", "Ada Lovelace", &["ada@x.example"]);
        assert_eq!(
            delete_line(&ours).as_deref(),
            Some("Delete Ada Lovelace from Work")
        );
        ours.details.read_only = true;
        assert_eq!(delete_line(&ours), None);
    }

    #[test]
    fn a_form_with_nothing_changed_plans_nothing() {
        let c = mara();
        let values = Values::of(&c).cleaned();
        assert_eq!(
            plan(Some(&c), 1, values, &PhotoChange::Keep, "k"),
            Plan::Nothing
        );
    }

    #[test]
    fn only_the_changed_fields_are_written() {
        let c = mara();
        let mut values = Values::of(&c);
        values.organization = "  Birchwood ".into();
        values.phones = vec!["+1 555 0100".into(), "+1 555 0101".into()];
        let Plan::Write { fields, demo } =
            plan(Some(&c), 1, values.cleaned(), &PhotoChange::Keep, "k")
        else {
            panic!("a change plans a write");
        };
        assert_eq!(fields.organization.as_deref(), Some("Birchwood"));
        assert_eq!(
            fields.phones,
            Some(vec!["+1 555 0100".to_string(), "+1 555 0101".to_string()])
        );
        assert_eq!(fields.name, None);
        assert_eq!(fields.emails, None);
        assert_eq!(fields.details.groups, None);
        assert_eq!(fields.expected_revision.as_deref(), Some("r1"));
        assert_eq!(demo.resource, "a");
        assert_eq!(demo.phone.as_deref(), Some("+1 555 0100"));
        assert_eq!(demo.organization.as_deref(), Some("Birchwood"));
    }

    #[test]
    fn a_changed_group_list_carries_the_groups_it_was_read_with() {
        let c = mara();
        let mut values = Values::of(&c);
        values.groups.push("Team".into());
        let Plan::Write { fields, .. } = plan(Some(&c), 1, values, &PhotoChange::Keep, "k") else {
            panic!("a change plans a write");
        };
        assert_eq!(fields.expected_groups, Some(vec!["Family".to_string()]));
        assert_eq!(
            fields.details.groups,
            Some(vec!["Family".to_string(), "Team".to_string()])
        );
    }

    #[test]
    fn a_photo_change_is_a_change_and_removing_writes_an_empty_photo() {
        let c = mara();
        let values = Values::of(&c);
        let Plan::Write { fields, .. } =
            plan(Some(&c), 1, values.clone(), &PhotoChange::Remove, "k")
        else {
            panic!("a photo change plans a write");
        };
        assert_eq!(fields.photo, Some(Vec::new()));
        let Plan::Write { fields, .. } =
            plan(Some(&c), 1, values, &PhotoChange::Replace(vec![1, 2]), "k")
        else {
            panic!("a photo change plans a write");
        };
        assert_eq!(fields.photo, Some(vec![1, 2]));
    }

    #[test]
    fn a_new_contact_needs_a_name_or_an_address() {
        assert!(!can_save_new(&Values::default(), true));
        let named = Values {
            name: "Nina".into(),
            ..Values::default()
        };
        assert!(can_save_new(&named, true));
        assert!(!can_save_new(&named, false));
        let addressed = Values {
            emails: vec!["n@x.example".into()],
            ..Values::default()
        };
        assert!(can_save_new(&addressed, true));
        assert_eq!(
            check(&Values::default(), true, false),
            Err("Enter a name or an email address.".to_string())
        );
        let Plan::Write { fields, demo } = plan(
            None,
            2,
            addressed.clone().cleaned(),
            &PhotoChange::Keep,
            "key-1",
        ) else {
            panic!("a new contact is always written");
        };
        // A new contact is written with its name even when it is empty.
        assert_eq!(fields.name.as_deref(), Some(""));
        assert_eq!(demo.resource, "demo/key-1");
        assert_eq!(demo.account_id, 2);
    }

    #[test]
    fn an_address_without_an_at_sign_or_with_a_space_is_refused() {
        let with = |e: &str| Values {
            emails: vec![e.to_string()],
            ..Values::default()
        };
        for bad in ["nina", "nina @x.example"] {
            assert_eq!(
                check(&with(bad), true, false),
                Err("Enter a valid email address.".to_string()),
                "{bad}"
            );
        }
        assert_eq!(check(&with("nina@x.example"), true, false), Ok(()));
    }

    #[test]
    fn an_account_turned_off_refuses_the_save() {
        let values = Values {
            name: "Nina".into(),
            ..Values::default()
        };
        assert_eq!(
            check(&values, false, false),
            Err("Contacts access for this account was turned off.".to_string())
        );
        // The demo has no switch to turn off.
        assert_eq!(check(&values, false, true), Ok(()));
        assert_eq!(
            saved_error("network down"),
            "Could not save the contact: network down"
        );
    }

    #[test]
    fn cleaning_drops_blank_rows_and_trims() {
        let values = Values {
            name: " Nina ".into(),
            emails: vec![" n@x.example ".into(), "  ".into()],
            addresses: vec![Default::default()],
            dates: vec![Field {
                label: " ".into(),
                value: String::new(),
            }],
            notes: " keep my spaces ".into(),
            ..Values::default()
        }
        .cleaned();
        assert_eq!(values.name, "Nina");
        assert_eq!(values.emails, ["n@x.example"]);
        assert!(values.addresses.is_empty() && values.dates.is_empty());
        assert_eq!(values.notes, " keep my spaces ");
    }

    #[test]
    fn the_new_contact_goes_to_the_open_accounts_list() {
        let data = data_of(vec![mara()], Vec::new());
        let opened = open(&data, None, &List::Account(2), &[1, 2]);
        assert!(opened.new);
        assert_eq!(opened.chosen, 1);
        assert_eq!(opened.title, "New contact");
        assert_eq!(opened.hint, new_hint());
        assert_eq!(open(&data, None, &List::All, &[1, 2]).chosen, 0);
        assert_eq!(open(&data, None, &List::Account(9), &[1, 2]).chosen, 0);
        // A new contact opens with an empty email and phone to type into.
        assert_eq!(opened.sections[0].at_least, 1);
        let none = open(&data, None, &List::All, &[]);
        assert_eq!(
            none.no_targets.as_deref(),
            Some("Turn contacts on for an account first.")
        );
    }

    #[test]
    fn an_edited_contact_opens_in_its_own_account() {
        let data = data_of(vec![mara()], Vec::new());
        let opened = open(&data, Some(&data.contacts[0]), &List::All, &[2, 1]);
        assert!(!opened.new);
        assert_eq!(opened.title, "Edit contact");
        assert_eq!(opened.chosen, 1);
        assert_eq!(
            opened.sections[0].rows,
            [vec!["mara@x.example".to_string()]]
        );
        assert_eq!(opened.sections[0].first.as_deref(), Some("Email"));
        assert_eq!(opened.sections[1].rows, [vec!["+1 555 0100".to_string()]]);
        assert_eq!(opened.sections[2].labels.len(), 7);
        assert_eq!(opened.sections[5].shape, Shape::Labeled);
        assert!(!opened.has_photo);
        assert_eq!(
            opened.hint,
            "Editing the Work contact. Nothing is written until you press Save."
        );
    }

    fn owen() -> Data {
        data_of(
            vec![
                contact(1, "a", "Owen Mercer", &["owen.mercer@x.example"]),
                contact(2, "b", "Owen M.", &["owen@m.example"]),
            ],
            vec![Joined {
                a: (1, "a".into()),
                b: (2, "b".into()),
                shown_a: true,
            }],
        )
    }

    #[test]
    fn a_linked_contact_says_the_all_contacts_row_uses_this_name() {
        let data = owen();
        let opened = open(&data, Some(&data.contacts[0]), &List::All, &[1, 2]);
        assert!(opened.hint.contains("The All contacts row uses this name."));
        assert!(opened.hint.contains("Fernwood still has Owen M."));
        // Only the contact the row shows can be edited.
        assert_eq!(opened.others.len(), 1);
        let in_account = open(&data, Some(&data.contacts[0]), &List::Account(1), &[1, 2]);
        assert!(
            in_account
                .hint
                .starts_with("Editing the Work contact for Owen Mercer.")
        );
        let other = open(&data, Some(&data.contacts[1]), &List::All, &[1, 2]);
        assert!(
            other
                .hint
                .starts_with("Editing the Fernwood contact for Owen M.. Work keeps")
        );
    }

    #[test]
    fn the_hint_names_the_accounts_that_keep_their_own() {
        let data = data_of(
            vec![
                contact(1, "a", "Priya Raman", &["priya@fern.example"]),
                contact(2, "b", "Priya Raman", &["priya@fern.example"]),
            ],
            Vec::new(),
        );
        let opened = open(&data, Some(&data.contacts[0]), &List::All, &[1, 2]);
        assert_eq!(
            opened.hint,
            "Editing the Work contact. Fernwood keeps its own. Nothing is written until you press Save."
        );
        assert_eq!(opened.others.len(), 2);
    }

    #[test]
    fn the_sections_name_every_row_kind_once() {
        let kinds: Vec<SectionKind> = sections(&Values::default(), true)
            .iter()
            .map(|s| s.kind)
            .collect();
        assert_eq!(
            kinds,
            [
                SectionKind::Emails,
                SectionKind::Phones,
                SectionKind::Addresses,
                SectionKind::Urls,
                SectionKind::Groups,
                SectionKind::Dates,
                SectionKind::Custom
            ]
        );
    }
}
