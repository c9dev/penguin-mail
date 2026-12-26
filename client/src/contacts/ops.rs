//! What Contacts writes: saving, deleting and putting back a contact in its
//! account, linking two, saving someone from mail, and the remote images
//! switch. The demo keeps contacts in the store alone. Both apps write
//! through a [`Port`]; the core's is [`CoreWriter`].

use std::path::PathBuf;

use anyhow::{Result, anyhow};
use mailrs_domain::contact::Field;
use mailrs_domain::translate::{fill_plural, gettext};
use mailrs_domain::{AccountId, EpochMillis};
pub use mailrs_gmail::ContactFields;
use mailrs_store::address_book::{self, Contact, Link};
use mailrs_store::image_senders::{self, ImageSender};
use mailrs_sync::Permitted;
pub use rusqlite::Connection;

use crate::core::Core;

/// Where contacts are written: the store, and the account's address book.
#[allow(async_fn_in_trait)]
pub trait Port {
    /// Whether this is the demo, which keeps its contacts in the store.
    fn demo(&self) -> bool;
    /// Where the photos of contacts are kept.
    fn photo_dir(&self) -> PathBuf;
    /// A fresh random key, as a UUID.
    fn new_key(&self) -> String;
    /// Runs a change on the store.
    async fn write<T, F>(&self, change: F) -> Result<T>
    where
        F: FnOnce(&rusqlite::Connection) -> mailrs_store::Result<T> + Send + 'static,
        T: Send + 'static;
    /// Writes a photo file.
    async fn put_photo(&self, path: PathBuf, bytes: Vec<u8>) -> Result<()>;
    /// The account's address books: their href and name.
    async fn books(&self, account: AccountId) -> Result<Vec<(String, String)>>;
    async fn create(&self, account: AccountId, fields: ContactFields)
    -> Result<Permitted<Contact>>;
    async fn update(
        &self,
        account: AccountId,
        resource: String,
        fields: ContactFields,
    ) -> Result<Permitted<Contact>>;
    /// Deletes the contact from its account.
    async fn remove(&self, contact: Contact) -> Result<()>;
}

/// The core, as contacts are written through it.
pub struct CoreWriter<'a>(pub &'a Core);

impl Port for CoreWriter<'_> {
    fn demo(&self) -> bool {
        self.0.demo
    }

    fn photo_dir(&self) -> PathBuf {
        self.0.contacts().photo_dir().to_owned()
    }

    fn new_key(&self) -> String {
        random_uuid()
    }

    async fn write<T, F>(&self, change: F) -> Result<T>
    where
        F: FnOnce(&rusqlite::Connection) -> mailrs_store::Result<T> + Send + 'static,
        T: Send + 'static,
    {
        self.0.write(change).await
    }

    async fn put_photo(&self, path: PathBuf, bytes: Vec<u8>) -> Result<()> {
        self.0
            .call(async move {
                if let Some(dir) = path.parent() {
                    std::fs::create_dir_all(dir)?;
                }
                std::fs::write(path, bytes)
            })
            .await
    }

    async fn books(&self, account: AccountId) -> Result<Vec<(String, String)>> {
        let service = self.0.contacts();
        self.0
            .call(async move { service.address_books(account).await })
            .await
    }

    async fn create(
        &self,
        account: AccountId,
        fields: ContactFields,
    ) -> Result<Permitted<Contact>> {
        let book = self.0.contacts();
        self.0
            .call(async move { book.create(account, &fields, true).await })
            .await
    }

    async fn update(
        &self,
        account: AccountId,
        resource: String,
        fields: ContactFields,
    ) -> Result<Permitted<Contact>> {
        let book = self.0.contacts();
        self.0
            .call(async move { book.update(account, &resource, &fields, true).await })
            .await
    }

    async fn remove(&self, contact: Contact) -> Result<()> {
        let book = self.0.contacts();
        self.0
            .call(async move {
                book.delete(
                    contact.account_id,
                    contact.resource,
                    (!contact.details.revision.is_empty()).then_some(contact.details.revision),
                )
                .await
            })
            .await
    }
}

/// A random version 4 UUID, written out.
pub fn random_uuid() -> String {
    let bits: u128 = rand::random();
    let bits = (bits & !(0xf << 76) | (0x4 << 76)) & !(0x3 << 62) | (0x2 << 62);
    let hex = format!("{bits:032x}");
    format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}

/// The path of a CardDAV href, which a server may give whole or from `/`.
fn path_of(href: &str) -> &str {
    href.split_once("://")
        .and_then(|(_, rest)| rest.find('/').map(|at| &rest[at..]))
        .unwrap_or(href)
}

/// Writes a new contact into `account`, or the changes to `original`, and
/// answers the contact as saved. `demo` is the contact as the demo store
/// should hold it afterwards.
pub async fn save(
    port: &impl Port,
    account: AccountId,
    original: Option<Contact>,
    mut fields: ContactFields,
    mut demo: Contact,
) -> Result<Contact> {
    if port.demo() {
        if let Some(bytes) = fields.photo {
            demo.photo_file = None;
            demo.photo_url = None;
            if !bytes.is_empty() {
                let file = format!("demo-{}.png", port.new_key());
                port.put_photo(port.photo_dir().join(&file), bytes).await?;
                demo.photo_url = Some(file.clone());
                demo.photo_file = Some(file);
            }
        }
        let saved = demo.clone();
        port.write(move |c| address_book::save(c, &[demo])).await?;
        return Ok(saved);
    }
    if original.is_none() {
        // The form sends its own key; a person saved from mail has none.
        fields.creation_key.get_or_insert_with(|| port.new_key());
        if fields.address_book.is_none() {
            let books = port.books(account).await?;
            // A contact put back after a delete goes to the book that held it.
            let held = books
                .iter()
                .find(|(id, _)| !id.is_empty() && path_of(&demo.resource).starts_with(path_of(id)));
            fields.address_book = held.or(books.first()).map(|(id, _)| id.clone());
        }
    }
    let answer = match original {
        None => port.create(account, fields).await?,
        Some(old) => port.update(account, old.resource, fields).await?,
    };
    match answer {
        Permitted::Done(saved) => Ok(saved),
        Permitted::NeedsPermission => Err(anyhow!(gettext(
            "Grant contacts permission in Preferences, then try again."
        ))),
    }
}

/// Deletes `contact` from its account.
pub async fn delete(port: &impl Port, contact: Contact) -> Result<()> {
    if port.demo() {
        return port
            .write(move |c| address_book::forget(c, contact.account_id, &[contact.resource]))
            .await;
    }
    port.remove(contact).await
}

/// Deletes `contacts` one after another. When the account refuses some, the
/// answer says how many and why.
pub async fn delete_all(port: &impl Port, contacts: Vec<Contact>) -> Option<String> {
    let mut failed = 0;
    let mut why = String::new();
    for contact in contacts {
        if let Err(err) = delete(port, contact).await {
            failed += 1;
            why = err.to_string();
        }
    }
    (failed > 0).then(|| {
        fill_plural(
            "{count} contact could not be deleted: {reason}",
            "{count} contacts could not be deleted: {reason}",
            failed,
            &[("count", &failed.to_string()), ("reason", &why)],
        )
    })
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

/// Adds to `keep` whatever it lacks from `drop`, which the merge then
/// deletes. A field that holds one value keeps `keep`'s, and `drop`'s goes
/// on `left_out` to show.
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

/// Links two contacts, neither of which changes.
pub async fn link_pair(port: &impl Port, link: Link) -> Result<()> {
    port.write(move |c| address_book::link(c, &link)).await
}

/// Takes a link away again.
pub async fn unlink(port: &impl Port, link: Link) -> Result<()> {
    port.write(move |c| address_book::unlink(c, &link.a, &link.b))
        .await
}

/// Saves someone from mail as a contact of `account`.
pub async fn save_correspondent(
    port: &impl Port,
    account: AccountId,
    name: &str,
    email: &str,
) -> Result<Contact> {
    let fields = ContactFields {
        name: Some(name.to_string()),
        emails: Some(vec![email.to_string()]),
        ..Default::default()
    };
    let demo = Contact {
        account_id: account,
        resource: format!("demo/{}", port.new_key()),
        name: Some(name.to_string()),
        emails: vec![email.to_string()],
        ..Default::default()
    };
    save(port, account, None, fields, demo).await
}

/// Allows or blocks remote images for each of `emails`, and answers the
/// list as it stands.
pub async fn set_images(
    port: &impl Port,
    emails: Vec<String>,
    on: bool,
    now: EpochMillis,
) -> Result<Vec<ImageSender>> {
    port.write(move |c| {
        for e in &emails {
            if on {
                image_senders::allow(c, e, false, now)?;
            } else {
                image_senders::forget(c, e)?;
            }
        }
        image_senders::list(c)
    })
    .await
}

#[cfg(test)]
pub(crate) mod fake;

#[cfg(test)]
mod tests {
    use super::fake::Fake;
    use super::*;

    fn contact(account: AccountId, resource: &str, name: &str, email: &str) -> Contact {
        Contact {
            account_id: account,
            resource: resource.into(),
            name: Some(name.into()),
            emails: vec![email.into()],
            ..Contact::default()
        }
    }

    fn block<T>(future: impl std::future::Future<Output = T>) -> T {
        futures::executor::block_on(future)
    }

    #[test]
    fn a_new_uuid_has_the_shape_of_one() {
        let key = random_uuid();
        assert_eq!(key.len(), 36);
        assert_eq!(key.matches('-').count(), 4);
        assert_eq!(&key[14..15], "4");
        assert_ne!(key, random_uuid());
    }

    #[test]
    fn the_demo_saves_into_the_store_with_a_photo_file() {
        let port = Fake::new(true);
        let demo = contact(1, "demo/1", "Nina", "nina@x.example");
        let fields = ContactFields {
            photo: Some(vec![1, 2, 3]),
            ..Default::default()
        };
        let saved = block(save(&port, 1, None, fields, demo)).unwrap();
        assert_eq!(saved.photo_file.as_deref(), Some("demo-key-1.png"));
        assert_eq!(
            std::fs::read(port.dir.join("demo-key-1.png")).unwrap(),
            [1, 2, 3]
        );
        assert_eq!(port.stored().len(), 1);
        assert!(
            port.calls.borrow().is_empty(),
            "the provider was not called"
        );
    }

    #[test]
    fn a_new_contact_goes_to_the_book_that_held_the_old_one() {
        let mut port = Fake::new(false);
        port.books = vec![
            ("/card/other/".into(), "Other".into()),
            ("https://dav.example/card/work/".into(), "Work".into()),
        ];
        let held = contact(
            1,
            "https://dav.example/card/work/abc.vcf",
            "Mara",
            "m@x.example",
        );
        block(save(&port, 1, None, ContactFields::default(), held)).unwrap();
        let fields = port.created.borrow()[0].clone();
        assert_eq!(
            fields.address_book.as_deref(),
            Some("https://dav.example/card/work/")
        );
        assert_eq!(fields.creation_key.as_deref(), Some("key-1"));
        // Without a book that held it, the first one takes it.
        let fresh = contact(1, "local/x", "Nina", "n@x.example");
        block(save(&port, 1, None, ContactFields::default(), fresh)).unwrap();
        assert_eq!(
            port.created.borrow()[1].address_book.as_deref(),
            Some("/card/other/")
        );
    }

    #[test]
    fn a_refused_permission_says_to_grant_it() {
        let port = Fake::new(false);
        port.permitted.set(false);
        let err = block(save(
            &port,
            1,
            None,
            ContactFields::default(),
            contact(1, "x", "Mara", "m@x.example"),
        ))
        .unwrap_err();
        assert_eq!(
            err.to_string(),
            "Grant contacts permission in Preferences, then try again."
        );
    }

    #[test]
    fn deleting_several_goes_on_past_a_refusal_and_says_how_many_stayed() {
        let port = Fake::new(true);
        let a = contact(1, "demo/a", "A", "a@x.example");
        let b = contact(1, "demo/b", "B", "b@x.example");
        {
            let conn = port.conn.lock().unwrap();
            address_book::save(&conn, &[a.clone(), b.clone()]).unwrap();
        }
        assert_eq!(block(delete_all(&port, vec![a, b])), None);
        assert!(port.stored().is_empty());
    }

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
    fn linking_keeps_both_contacts() {
        let port = Fake::new(true);
        let a = contact(1, "demo/a", "Owen Mercer", "o@x.example");
        let b = contact(2, "demo/b", "Owen M.", "owen@m.example");
        {
            let conn = port.conn.lock().unwrap();
            address_book::save(&conn, &[a.clone(), b.clone()]).unwrap();
        }
        let link = Link {
            a: (1, "demo/a".into()),
            b: (2, "demo/b".into()),
            shown_a: true,
        };
        block(link_pair(&port, link.clone())).unwrap();
        assert_eq!(port.stored().len(), 2);
        assert_eq!(
            address_book::links(&port.conn.lock().unwrap()).unwrap(),
            std::slice::from_ref(&link)
        );
        block(unlink(&port, link)).unwrap();
        assert!(
            address_book::links(&port.conn.lock().unwrap())
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn saving_a_correspondent_makes_a_contact_and_undo_deletes_it() {
        let port = Fake::new(true);
        let made = block(save_correspondent(&port, 1, "Nina New", "nina@new.example")).unwrap();
        assert_eq!(made.resource, "demo/key-1");
        assert_eq!(port.stored().len(), 1);
        block(delete(&port, made)).unwrap();
        assert!(port.stored().is_empty());
    }

    #[test]
    fn images_allowed_for_every_address_of_the_person() {
        let port = Fake::new(true);
        let list = block(set_images(
            &port,
            vec!["A@x.example".into(), "b@x.example".into()],
            true,
            5,
        ))
        .unwrap();
        assert_eq!(list.len(), 2);
        let list = block(set_images(&port, vec!["a@x.example".into()], false, 6)).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].sender, "b@x.example");
    }

    #[test]
    fn an_href_and_a_path_compare_by_path() {
        assert_eq!(path_of("https://dav.example/card/a/"), "/card/a/");
        assert_eq!(path_of("/card/a/"), "/card/a/");
    }
}
