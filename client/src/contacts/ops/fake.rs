//! A port over an in-memory store, with the provider's calls recorded.
//! The ops tests and the Contacts run's fake port share it.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Mutex;

use rusqlite::Connection;
use tokio::sync::Notify;

use super::*;

pub(crate) struct Fake {
    pub conn: Mutex<Connection>,
    pub demo: bool,
    pub dir: PathBuf,
    pub books: Vec<(String, String)>,
    pub permitted: Cell<bool>,
    pub calls: RefCell<Vec<String>>,
    pub created: RefCell<Vec<ContactFields>>,
    pub keys: RefCell<u32>,
    /// Resources whose delete the provider refuses.
    pub refuse: RefCell<HashSet<String>>,
    /// The next delete waits for the test to let it go.
    pub hold: RefCell<Option<Rc<Notify>>>,
}

impl Fake {
    pub fn new(demo: bool) -> Fake {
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
            permitted: Cell::new(true),
            calls: RefCell::default(),
            created: RefCell::default(),
            keys: RefCell::new(0),
            refuse: RefCell::default(),
            hold: RefCell::default(),
        }
    }

    pub fn stored(&self) -> Vec<Contact> {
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
        if !self.permitted.get() {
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
        let gate = self.hold.borrow_mut().take();
        if let Some(gate) = gate {
            gate.notified().await;
        }
        // The service stores what it changed.
        let mut contact = address_book::list(&self.conn.lock().unwrap())?
            .into_iter()
            .find(|c| c.account_id == account && c.resource == resource)
            .unwrap_or_else(|| Contact {
                account_id: account,
                resource: resource.clone(),
                ..Default::default()
            });
        if let Some(name) = fields.name {
            contact.name = Some(name);
        }
        if let Some(organization) = fields.organization {
            contact.organization = Some(organization);
        }
        if let Some(emails) = fields.emails {
            contact.emails = emails;
        }
        if let Some(birthday) = fields.details.birthday {
            contact.details.birthday = birthday;
        }
        address_book::save(&self.conn.lock().unwrap(), std::slice::from_ref(&contact))?;
        Ok(Permitted::Done(contact))
    }

    async fn remove(&self, contact: Contact) -> Result<()> {
        self.calls
            .borrow_mut()
            .push(format!("remove {}", contact.resource));
        let gate = self.hold.borrow_mut().take();
        if let Some(gate) = gate {
            gate.notified().await;
        }
        if self.refuse.borrow().contains(&contact.resource) {
            return Err(anyhow!("the server said no"));
        }
        // The service forgets what it deleted.
        address_book::forget(
            &self.conn.lock().unwrap(),
            contact.account_id,
            &[contact.resource],
        )?;
        Ok(())
    }
}
