//! What Contacts writes: saving, deleting and putting back a contact in
//! its account. The demo keeps contacts in the store alone.

use std::rc::Rc;

use anyhow::{Result, anyhow};
use gtk::glib;
use mailrs_domain::contact::Field;
use mailrs_domain::translate::gettext;
use mailrs_gmail::ContactFields;
use mailrs_store::address_book::{self, Contact};
use mailrs_sync::Permitted;

use crate::app::App;

/// Writes a new contact into `account`, or the changes to `original`, and
/// answers the contact as saved. `demo` is the contact as the demo store
/// should hold it afterwards.
pub async fn save(
    app: &Rc<App>,
    account: mailrs_domain::AccountId,
    original: Option<Contact>,
    mut fields: ContactFields,
    mut demo: Contact,
) -> Result<Contact> {
    if app.core.demo {
        if let Some(bytes) = fields.photo {
            demo.photo_file = None;
            demo.photo_url = None;
            if !bytes.is_empty() {
                let file = format!("demo-{}.png", glib::uuid_string_random());
                let directory = app.core.contacts().photo_dir().to_owned();
                let path = directory.join(&file);
                app.core
                    .call(async move {
                        std::fs::create_dir_all(directory)?;
                        std::fs::write(path, bytes)
                    })
                    .await?;
                demo.photo_url = Some(file.clone());
                demo.photo_file = Some(file);
            }
        }
        let saved = demo.clone();
        app.core
            .write(move |c| address_book::save(c, &[demo]))
            .await?;
        return Ok(saved);
    }
    let book = app.core.contacts();
    if original.is_none() {
        // The editor sends its own key; a contact put back after a delete has none.
        fields
            .creation_key
            .get_or_insert_with(|| glib::uuid_string_random().to_string());
        if fields.address_book.is_none() {
            let books = {
                let service = app.core.contacts();
                app.core
                    .call(async move { service.address_books(account).await })
                    .await?
            };
            // A contact put back after a delete goes to the book that held it.
            let held = books
                .iter()
                .find(|(id, _)| !id.is_empty() && path_of(&demo.resource).starts_with(path_of(id)));
            fields.address_book = held.or(books.first()).map(|(id, _)| id.clone());
        }
    }
    let answer = app
        .core
        .call(async move {
            match original {
                None => book.create(account, &fields, true).await,
                Some(old) => book.update(account, &old.resource, &fields, true).await,
            }
        })
        .await?;
    match answer {
        Permitted::Done(saved) => Ok(saved),
        Permitted::NeedsPermission => Err(anyhow!(gettext(
            "Grant contacts permission in Preferences, then try again."
        ))),
    }
}

/// The path of a CardDAV href, which a server may give whole or from `/`.
fn path_of(href: &str) -> &str {
    href.split_once("://")
        .and_then(|(_, rest)| rest.find('/').map(|at| &rest[at..]))
        .unwrap_or(href)
}

/// Deletes `contact` from its account.
pub async fn delete(app: &Rc<App>, contact: Contact) -> Result<()> {
    if app.core.demo {
        app.core
            .write(move |c| address_book::forget(c, contact.account_id, &[contact.resource]))
            .await?;
        return Ok(());
    }
    let book = app.core.contacts();
    app.core
        .call(async move {
            book.delete(
                contact.account_id,
                contact.resource,
                (!contact.details.revision.is_empty()).then_some(contact.details.revision),
            )
            .await
        })
        .await?;
    Ok(())
}

/// What merging `drop` into `keep` does: the fields to write to `keep`,
/// `keep` as it will stand, what it gains from `drop`, and the one-value
/// fields where both have their own and `drop`'s is left out.
pub struct Merged {
    pub fields: ContactFields,
    pub contact: Contact,
    /// Label and value of each thing `keep` gains.
    pub added: Vec<(String, String)>,
    /// Label and value of what `drop` holds and `keep` does not take.
    pub left_out: Vec<(String, String)>,
}

impl Merged {
    pub fn changes_anything(&self) -> bool {
        !self.added.is_empty()
    }
}

fn digits(number: &str) -> String {
    number.chars().filter(char::is_ascii_digit).collect()
}

fn numbers_of(contact: &Contact) -> Vec<String> {
    let d = &contact.details;
    if d.phones.is_empty() {
        contact.phone.iter().cloned().collect()
    } else {
        d.phones.clone()
    }
}

/// Adds to `keep` whatever it lacks from `drop`, which the merge then deletes. A field that holds one
/// value keeps `keep`'s, and `drop`'s goes on `left_out` to show.
pub fn merge_into(keep: &Contact, drop: &Contact) -> Merged {
    let mut contact = keep.clone();
    let mut fields = ContactFields::default();
    let mut added = Vec::new();
    let mut left_out = Vec::new();
    let mut emails = keep.emails.clone();
    for email in &drop.emails {
        if !emails.iter().any(|e| e.eq_ignore_ascii_case(email)) {
            added.push((gettext("Email"), email.clone()));
            emails.push(email.clone());
        }
    }
    if emails.len() > keep.emails.len() {
        contact.emails = emails.clone();
        fields.emails = Some(emails);
    }
    let mut urls = keep.details.urls.clone();
    for url in &drop.details.urls {
        if !urls.contains(url) {
            added.push((gettext("Website"), url.clone()));
            urls.push(url.clone());
        }
    }
    if urls.len() > keep.details.urls.len() {
        contact.details.urls = urls.clone();
        fields.details.urls = Some(urls);
    }
    // The dates and the fields the person named themselves.
    let mut labelled = |mine: &[Field], theirs: &[Field]| -> Option<Vec<Field>> {
        let mut all = mine.to_vec();
        for field in theirs {
            if !all.contains(field) {
                added.push((field.label.clone(), field.value.clone()));
                all.push(field.clone());
            }
        }
        (all.len() > mine.len()).then_some(all)
    };
    if let Some(dates) = labelled(&keep.details.dates, &drop.details.dates) {
        contact.details.dates = dates.clone();
        fields.details.dates = Some(dates);
    }
    if let Some(custom) = labelled(&keep.details.custom, &drop.details.custom) {
        contact.details.custom = custom.clone();
        fields.details.custom = Some(custom);
    }
    let mut phones = numbers_of(keep);
    let before = phones.len();
    for number in numbers_of(drop) {
        if !phones.iter().any(|p| digits(p) == digits(&number)) {
            added.push((gettext("Phone"), number.clone()));
            phones.push(number);
        }
    }
    if phones.len() > before {
        contact.phone = phones.first().cloned();
        contact.details.phones = phones.clone();
        fields.phones = Some(phones);
    }
    let mut addresses = keep.details.addresses.clone();
    let before = addresses.len();
    for address in &drop.details.addresses {
        if !addresses.contains(address) {
            let line = address
                .iter()
                .filter(|part| !part.is_empty())
                .map(|part| part.replace('\n', ", "))
                .collect::<Vec<_>>()
                .join(", ");
            added.push((gettext("Address"), line));
            addresses.push(address.clone());
        }
    }
    if addresses.len() > before {
        contact.details.addresses = addresses.clone();
        fields.details.addresses = Some(addresses);
    }
    let mut one = |label: String, mine: &str, theirs: &str| -> Option<String> {
        if theirs.is_empty() || mine == theirs {
            None
        } else if mine.is_empty() {
            added.push((label, theirs.to_string()));
            Some(theirs.to_string())
        } else {
            left_out.push((label, theirs.to_string()));
            None
        }
    };
    if let Some(organization) = one(
        gettext("Organization"),
        keep.organization.as_deref().unwrap_or_default(),
        drop.organization.as_deref().unwrap_or_default(),
    ) {
        contact.organization = Some(organization.clone());
        fields.organization = Some(organization);
    }
    if let Some(birthday) = one(
        gettext("Birthday"),
        &keep.details.birthday,
        &drop.details.birthday,
    ) {
        contact.details.birthday = birthday.clone();
        fields.details.birthday = Some(birthday);
    }
    if let Some(notes) = one(gettext("Notes"), &keep.details.notes, &drop.details.notes) {
        contact.details.notes = notes.clone();
        fields.details.notes = Some(notes);
    }
    let mut groups = keep.details.groups.clone();
    let before = groups.len();
    for group in &drop.details.groups {
        if !groups.contains(group) {
            added.push((gettext("Groups"), group.clone()));
            groups.push(group.clone());
        }
    }
    if groups.len() > before {
        fields.expected_groups = Some(keep.details.groups.clone());
        contact.details.groups = groups.clone();
        fields.details.groups = Some(groups);
    }
    Merged {
        fields,
        contact,
        added,
        left_out,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(name: &str) -> Contact {
        Contact {
            account_id: 1,
            resource: name.into(),
            name: Some(name.into()),
            emails: vec!["ann@example.com".into()],
            ..Default::default()
        }
    }

    #[test]
    fn a_merge_adds_what_only_the_deleted_contact_holds() {
        let mut keep = card("keep");
        keep.details.phones = vec!["+1 555 0100".into()];
        keep.details.notes = "Keep's note".into();
        let mut drop = card("drop");
        drop.details.phones = vec!["+1 (555) 0100".into(), "+1 555 0199".into()];
        drop.details.birthday = "1990-04-12".into();
        drop.details.notes = "Drop's note".into();
        drop.details.groups = vec!["Family".into()];
        let merged = merge_into(&keep, &drop);
        assert_eq!(merged.contact.details.birthday, "1990-04-12");
        assert_eq!(
            merged.contact.details.phones.len(),
            2,
            "a number is added once"
        );
        assert_eq!(merged.contact.details.groups, ["Family"]);
        assert_eq!(merged.contact.details.notes, "Keep's note");
        assert_eq!(
            merged.left_out,
            [("Notes".to_string(), "Drop's note".to_string())]
        );
        assert_eq!(
            merged.fields.details.birthday.as_deref(),
            Some("1990-04-12")
        );
        assert!(merge_into(&keep, &keep).added.is_empty());

        let mut drop = card("drop");
        drop.emails = vec!["ANN@example.com".into(), "ann@home.example".into()];
        drop.organization = Some("Harbor Lane".into());
        drop.details.urls = vec!["https://ann.example".into()];
        drop.details.dates = vec![Field {
            label: "Anniversary".into(),
            value: "2015-06-01".into(),
        }];
        let merged = merge_into(&keep, &drop);
        assert_eq!(
            merged.fields.emails.as_deref(),
            Some(&["ann@example.com".to_string(), "ann@home.example".into()][..])
        );
        assert_eq!(merged.fields.organization.as_deref(), Some("Harbor Lane"));
        assert_eq!(merged.contact.details.urls, ["https://ann.example"]);
        assert_eq!(merged.contact.details.dates.len(), 1);
        assert_eq!(merged.added.len(), 4, "each one shows on the page");
    }
    #[test]
    fn a_whole_href_and_a_path_compare_by_path() {
        assert_eq!(
            super::path_of("https://dav.example/u/work/c1.vcf"),
            "/u/work/c1.vcf"
        );
        assert_eq!(super::path_of("/u/work/"), "/u/work/");
        assert!(
            super::path_of("https://dav.example/u/work/c1.vcf")
                .starts_with(super::path_of("/u/work/"))
        );
    }
}
