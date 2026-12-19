//! What Contacts writes: saving, deleting and putting back a contact in its
//! account, linking two, saving someone from mail, and the remote images
//! switch. The demo keeps contacts in the store alone. Both apps write
//! through a [`Port`]; the core's is [`CoreWriter`].

use std::path::PathBuf;

use anyhow::{Result, anyhow};
use mailrs_domain::contact::Changes;
use mailrs_domain::translate::gettext;
use mailrs_domain::{AccountId, EpochMillis};
use mailrs_gmail::ContactFields;
use mailrs_store::address_book::{self, Contact, Link};
use mailrs_store::image_senders::{self, ImageSender};
use mailrs_sync::Permitted;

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

/// Every field of `contact`, to write it again after a delete.
pub fn fields_of(contact: &Contact) -> ContactFields {
    let d = &contact.details;
    let phones = if d.phones.is_empty() {
        contact.phone.iter().cloned().collect()
    } else {
        d.phones.clone()
    };
    ContactFields {
        name: contact.name.clone(),
        organization: contact.organization.clone(),
        emails: Some(contact.emails.clone()),
        phones: Some(phones),
        details: Changes {
            birthday: Some(d.birthday.clone()),
            notes: Some(d.notes.clone()),
            addresses: Some(d.addresses.clone()),
            urls: Some(d.urls.clone()),
            groups: Some(d.groups.clone()),
            dates: Some(d.dates.clone()),
            custom: Some(d.custom.clone()),
        },
        ..Default::default()
    }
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
        fields.creation_key = Some(port.new_key());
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

/// What Undo needs to put a deleted contact back: its photo, read before
/// the delete removes the file, and the links the delete takes with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gone {
    pub contact: Contact,
    pub photo: Option<Vec<u8>>,
    pub links: Vec<Link>,
}

/// Reads what [`restore`] needs, before `contact` is deleted.
pub fn gone(port: &impl Port, contact: Contact, links: &[Link]) -> Gone {
    let key = (contact.account_id, contact.resource.clone());
    Gone {
        photo: contact
            .photo_file
            .as_ref()
            .and_then(|file| std::fs::read(port.photo_dir().join(file)).ok()),
        links: links
            .iter()
            .filter(|l| l.a == key || l.b == key)
            .cloned()
            .collect(),
        contact,
    }
}

/// Puts a deleted contact back, and its links on the copy the server made.
pub async fn restore(port: &impl Port, gone: Gone) -> Result<()> {
    let Gone {
        contact,
        photo,
        links,
    } = gone;
    let old = (contact.account_id, contact.resource.clone());
    let saved = if port.demo() {
        let saved = contact.clone();
        port.write(move |c| address_book::save(c, &[contact]))
            .await?;
        saved
    } else {
        let mut fields = fields_of(&contact);
        fields.photo = photo;
        let account = contact.account_id;
        save(port, account, None, fields, contact).await?
    };
    let new = (saved.account_id, saved.resource);
    let links: Vec<Link> = links
        .into_iter()
        .map(|mut l| {
            for side in [&mut l.a, &mut l.b] {
                if *side == old {
                    *side = new.clone();
                }
            }
            l
        })
        .collect();
    if !links.is_empty() {
        port.write(move |c| links.iter().try_for_each(|l| address_book::link(c, l)))
            .await?;
    }
    Ok(())
}

/// Puts several deleted contacts back, stopping at the first failure.
pub async fn restore_all(port: &impl Port, gone: Vec<Gone>) -> Result<()> {
    for one in gone {
        restore(port, one).await?;
    }
    Ok(())
}

/// What deleting several contacts came to.
pub struct Deleted {
    /// The ones deleted, each with what Undo needs.
    pub gone: Vec<Gone>,
    /// Why it stopped, when it did.
    pub failure: Option<String>,
}

/// Deletes `contacts` one after another, and stops at the first failure.
pub async fn delete_many(port: &impl Port, contacts: Vec<Contact>, links: &[Link]) -> Deleted {
    let mut gone_all = Vec::new();
    let mut failure = None;
    for contact in contacts {
        let undo = gone(port, contact.clone(), links);
        match delete(port, contact).await {
            Ok(()) => gone_all.push(undo),
            Err(err) => {
                failure = Some(err.to_string());
                break;
            }
        }
    }
    Deleted {
        gone: gone_all,
        failure,
    }
}

/// Deletes `drop`, the contact a merge does not keep.
pub async fn merge(port: &impl Port, drop: Contact, links: &[Link]) -> Result<Gone> {
    let undo = gone(port, drop.clone(), links);
    delete(port, drop).await?;
    Ok(undo)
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
mod tests {
    use std::cell::RefCell;
    use std::sync::Mutex;

    use rusqlite::Connection;

    use super::*;

    /// A port over an in-memory store, with the provider's calls recorded.
    struct Fake {
        conn: Mutex<Connection>,
        demo: bool,
        dir: PathBuf,
        books: Vec<(String, String)>,
        permitted: bool,
        calls: RefCell<Vec<String>>,
        created: RefCell<Vec<ContactFields>>,
        keys: RefCell<u32>,
    }

    impl Fake {
        fn new(demo: bool) -> Fake {
            static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            let dir = std::env::temp_dir().join(format!(
                "contacts-ops-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            ));
            std::fs::create_dir_all(&dir).unwrap();
            let conn = mailrs_store::open_in_memory().unwrap();
            // Contacts belong to accounts the store holds: ids 1 and 2.
            for email in ["a@x.example", "b@x.example"] {
                mailrs_store::accounts::insert_account(&conn, email, 0).unwrap();
            }
            Fake {
                conn: Mutex::new(conn),
                demo,
                dir,
                books: Vec::new(),
                permitted: true,
                calls: RefCell::default(),
                created: RefCell::default(),
                keys: RefCell::new(0),
            }
        }

        fn stored(&self) -> Vec<Contact> {
            address_book::list(&self.conn.lock().unwrap()).unwrap()
        }
    }

    impl Port for Fake {
        fn demo(&self) -> bool {
            self.demo
        }

        fn photo_dir(&self) -> PathBuf {
            self.dir.clone()
        }

        fn new_key(&self) -> String {
            let mut n = self.keys.borrow_mut();
            *n += 1;
            format!("key-{n}")
        }

        async fn write<T, F>(&self, change: F) -> Result<T>
        where
            F: FnOnce(&rusqlite::Connection) -> mailrs_store::Result<T> + Send + 'static,
            T: Send + 'static,
        {
            Ok(change(&self.conn.lock().unwrap())?)
        }

        async fn put_photo(&self, path: PathBuf, bytes: Vec<u8>) -> Result<()> {
            Ok(std::fs::write(path, bytes)?)
        }

        async fn books(&self, _account: AccountId) -> Result<Vec<(String, String)>> {
            Ok(self.books.clone())
        }

        async fn create(
            &self,
            account: AccountId,
            fields: ContactFields,
        ) -> Result<Permitted<Contact>> {
            self.calls.borrow_mut().push("create".into());
            if !self.permitted {
                return Ok(Permitted::NeedsPermission);
            }
            let n = self.created.borrow().len() + 1;
            let made = Contact {
                account_id: account,
                resource: format!("new/{n}"),
                name: fields.name.clone(),
                emails: fields.emails.clone().unwrap_or_default(),
                ..Default::default()
            };
            self.created.borrow_mut().push(fields);
            // The service stores what it creates.
            address_book::save(&self.conn.lock().unwrap(), std::slice::from_ref(&made))?;
            Ok(Permitted::Done(made))
        }

        async fn update(
            &self,
            account: AccountId,
            resource: String,
            fields: ContactFields,
        ) -> Result<Permitted<Contact>> {
            self.calls.borrow_mut().push(format!("update {resource}"));
            Ok(Permitted::Done(Contact {
                account_id: account,
                resource,
                name: fields.name,
                ..Default::default()
            }))
        }

        async fn remove(&self, contact: Contact) -> Result<()> {
            self.calls
                .borrow_mut()
                .push(format!("remove {}", contact.resource));
            Ok(())
        }
    }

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
    fn fields_of_carries_every_field_and_the_phone_fallback() {
        let mut c = contact(1, "a", "Mara", "mara@x.example");
        c.phone = Some("+1 555 0100".into());
        c.details.notes = "Hello".into();
        let fields = fields_of(&c);
        assert_eq!(fields.phones, Some(vec!["+1 555 0100".to_string()]));
        assert_eq!(fields.details.notes.as_deref(), Some("Hello"));
        assert_eq!(fields.emails, Some(vec!["mara@x.example".to_string()]));
        c.details.phones = vec!["+1 555 0199".into()];
        assert_eq!(fields_of(&c).phones, Some(vec!["+1 555 0199".to_string()]));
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
        block(save(&port, 1, None, fields_of(&held), held)).unwrap();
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
        let mut port = Fake::new(false);
        port.permitted = false;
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
    fn a_deleted_contact_is_written_again_with_its_photo() {
        let port = Fake::new(false);
        std::fs::write(port.dir.join("p.png"), [9, 9]).unwrap();
        let mut c = contact(1, "old/1", "Mara", "m@x.example");
        c.photo_file = Some("p.png".into());
        let undo = gone(&port, c.clone(), &[]);
        assert_eq!(undo.photo.as_deref(), Some(&[9u8, 9][..]));
        block(delete(&port, c)).unwrap();
        block(restore(&port, undo)).unwrap();
        assert_eq!(*port.calls.borrow(), ["remove old/1", "create"]);
        assert_eq!(
            port.created.borrow()[0].photo.as_deref(),
            Some(&[9u8, 9][..])
        );
    }

    #[test]
    fn a_restored_contact_moves_its_links_to_the_new_resource() {
        let port = Fake::new(false);
        let a = contact(1, "old/1", "Owen Mercer", "o@x.example");
        let b = contact(2, "b", "Owen M.", "owen@m.example");
        {
            let conn = port.conn.lock().unwrap();
            address_book::save(&conn, std::slice::from_ref(&b)).unwrap();
        }
        let link = Link {
            a: (1, "old/1".into()),
            b: (2, "b".into()),
            shown_a: true,
        };
        let undo = gone(&port, a.clone(), std::slice::from_ref(&link));
        assert_eq!(undo.links, [link]);
        block(restore(&port, undo)).unwrap();
        let links = address_book::links(&port.conn.lock().unwrap()).unwrap();
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].a, (1, "new/1".to_string()));
        assert_eq!(links[0].b, (2, "b".to_string()));
    }

    #[test]
    fn delete_many_deletes_each_and_undo_restores_them() {
        let port = Fake::new(true);
        let a = contact(1, "demo/a", "A", "a@x.example");
        let b = contact(1, "demo/b", "B", "b@x.example");
        {
            let conn = port.conn.lock().unwrap();
            address_book::save(&conn, &[a.clone(), b.clone()]).unwrap();
        }
        let done = block(delete_many(&port, vec![a.clone(), b.clone()], &[]));
        assert!(done.failure.is_none());
        assert_eq!(done.gone.len(), 2);
        assert!(port.stored().is_empty());
        block(restore_all(&port, done.gone)).unwrap();
        assert_eq!(port.stored().len(), 2);
    }

    #[test]
    fn merge_deletes_the_dropped_contact_and_undo_restores_it() {
        let port = Fake::new(true);
        let keep = contact(1, "demo/a", "Jonas Weber", "j@x.example");
        let drop = contact(1, "demo/b", "J. Weber", "j@x.example");
        {
            let conn = port.conn.lock().unwrap();
            address_book::save(&conn, &[keep, drop.clone()]).unwrap();
        }
        let undo = block(merge(&port, drop, &[])).unwrap();
        assert_eq!(port.stored().len(), 1);
        block(restore(&port, undo)).unwrap();
        assert_eq!(port.stored().len(), 2);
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
