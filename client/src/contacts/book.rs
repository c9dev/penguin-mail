//! What Contacts holds after a read: the contacts, links, correspondents
//! and image senders from the store, the people worked out from them once
//! per load, and which accounts the person has contacts switched on for.
//! No widgets here.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use mailrs_domain::{Account, AccountId};
use mailrs_store::address_book::{self, Contact, Link};
use mailrs_store::contacts::Correspondent;
use mailrs_store::image_senders::ImageSender;

use super::people::{self, Merge, Pair, Person};
use crate::core::Core;
use crate::settings::Settings;

/// Everything read from the store.
#[derive(Default)]
pub struct Data {
    /// Shared, so each draw takes the book without copying it.
    pub contacts: Rc<[Contact]>,
    /// The people, merges and links worked out once per load, not per
    /// keystroke of a search.
    pub grouped: Vec<Person>,
    pub merges: Vec<Merge>,
    pub pairs: Vec<Pair>,
    pub links: Vec<Link>,
    pub correspondents: Vec<Correspondent>,
    pub seen: HashMap<String, i64>,
    pub images: Vec<ImageSender>,
    pub accounts: Vec<Account>,
    /// The accounts that hold a contact, which the demo counts as on.
    pub held: HashSet<AccountId>,
    /// The accounts whose book is kept on this computer alone, also one
    /// that is not running, such as an IMAP account waiting for its password.
    pub local: HashSet<AccountId>,
}

/// What one read of the store brings, before anything is worked out.
pub struct Stored {
    pub contacts: Vec<Contact>,
    pub links: Vec<Link>,
    pub correspondents: Vec<Correspondent>,
    pub images: Vec<ImageSender>,
    pub seen: HashMap<String, i64>,
}

/// Reads every table Contacts draws from.
pub fn read_stored(conn: &rusqlite::Connection) -> mailrs_store::Result<Stored> {
    let contacts = address_book::list(conn)?;
    let links = address_book::links(conn)?;
    let correspondents = mailrs_store::contacts::list_correspondents(conn)?;
    let images = mailrs_store::image_senders::list(conn)?;
    let emails: Vec<String> = correspondents.iter().map(|c| c.email.clone()).collect();
    let seen = address_book::message_counts(conn, &emails)?;
    Ok(Stored {
        contacts,
        links,
        correspondents,
        images,
        seen,
    })
}

/// Reads the store in one go.
pub async fn load(core: &Core) -> anyhow::Result<Stored> {
    core.read(read_stored).await
}

/// The accounts the demo turned contacts on or off for this session. The
/// demo keeps its contacts in the store, so there is no setting to carry
/// the choice.
#[derive(Default, Debug, Clone)]
pub struct Switches {
    pub turned_on: HashSet<AccountId>,
    pub turned_off: HashSet<AccountId>,
}

impl Switches {
    pub fn turn_on(&mut self, account: AccountId) {
        self.turned_on.insert(account);
        self.turned_off.remove(&account);
    }

    pub fn turn_off(&mut self, account: AccountId) {
        self.turned_off.insert(account);
        self.turned_on.remove(&account);
    }

    /// Takes back a turn on, as its Undo does.
    pub fn forget_on(&mut self, account: AccountId) {
        self.turned_on.remove(&account);
    }
}

/// Whether Contacts shows `account`. The demo keeps its contacts in the
/// store, so an account is on when it holds some, or once turned on; any
/// other account is on when its setting is.
pub fn reads(
    demo: bool,
    settings: &Settings,
    held: &HashSet<AccountId>,
    switches: &Switches,
    account: &Account,
) -> bool {
    match demo {
        true => {
            (held.contains(&account.id) || switches.turned_on.contains(&account.id))
                && !switches.turned_off.contains(&account.id)
        }
        false => settings.reads_contacts(&account.email),
    }
}

/// The accounts Contacts shows.
pub fn with_contacts<'a>(
    demo: bool,
    settings: &Settings,
    held: &HashSet<AccountId>,
    switches: &Switches,
    accounts: &'a [Account],
) -> Vec<&'a Account> {
    accounts
        .iter()
        .filter(|a| reads(demo, settings, held, switches, a))
        .collect()
}

/// A digest of who has which birthday, to tell when the calendar's
/// birthdays change.
pub fn birthdays_digest(contacts: &[Contact]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for c in contacts.iter().filter(|c| !c.details.birthday.is_empty()) {
        (c.account_id, &c.resource, &c.name, &c.details.birthday).hash(&mut hasher);
    }
    hasher.finish()
}

/// What a load makes of what the store held.
pub struct Loaded {
    pub data: Data,
    pub birthdays: u64,
}

/// Works the people out of `stored`: drops the contacts of an account
/// Contacts does not show, groups what is left, and finds the merges and
/// pairs. `is_local` says whether an account keeps its book on this
/// computer alone.
pub fn build(
    stored: Stored,
    accounts: &[Account],
    demo: bool,
    settings: &Settings,
    switches: &Switches,
    is_local: impl Fn(AccountId) -> bool,
) -> Loaded {
    let Stored {
        mut contacts,
        links,
        correspondents,
        images,
        seen,
    } = stored;
    let held: HashSet<AccountId> = contacts.iter().map(|c| c.account_id).collect();
    let local: HashSet<AccountId> = accounts
        .iter()
        .map(|a| a.id)
        .filter(|&id| {
            is_local(id)
                || contacts
                    .iter()
                    .any(|c| c.account_id == id && c.resource.starts_with("local/"))
        })
        .collect();
    let shown: Vec<AccountId> = with_contacts(demo, settings, &held, switches, accounts)
        .iter()
        .map(|a| a.id)
        .collect();
    contacts.retain(|c| shown.contains(&c.account_id));
    let birthdays = birthdays_digest(&contacts);
    let grouped = people::group(&contacts, &links);
    let merges = people::same_address(&contacts);
    let pairs = people::same_person(&contacts, &links);
    Loaded {
        data: Data {
            contacts: contacts.into(),
            grouped,
            merges,
            pairs,
            links,
            correspondents,
            seen,
            images,
            accounts: accounts.to_vec(),
            held,
            local,
        },
        birthdays,
    }
}

/// Whether any address of `person` is a VIP.
pub fn is_vip(settings: &Settings, person: &Person, contacts: &[Contact]) -> bool {
    person.emails(contacts).iter().any(|e| settings.is_vip(e))
}

/// The correspondents that are not contacts, and not automated senders.
pub fn from_mail(data: &Data) -> Vec<usize> {
    let known: HashSet<String> = data
        .contacts
        .iter()
        .flat_map(|c| c.emails.iter().map(|e| e.to_lowercase()))
        .collect();
    data.correspondents
        .iter()
        .enumerate()
        .filter(|(_, c)| {
            !known.contains(&c.email.to_lowercase())
                && !mailrs_store::contacts::is_automated(&c.email)
        })
        .map(|(i, _)| i)
        .collect()
}

#[cfg(test)]
mod tests {
    use mailrs_domain::AccountState;

    use super::*;

    fn account(id: AccountId, email: &str) -> Account {
        Account {
            mail_off: false,
            id,
            email: email.into(),
            state: AccountState::Ok,
            provider: Default::default(),
            provider_name: None,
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

    fn stored(contacts: Vec<Contact>) -> Stored {
        Stored {
            contacts,
            links: Vec::new(),
            correspondents: Vec::new(),
            images: Vec::new(),
            seen: HashMap::new(),
        }
    }

    fn settings_with(emails: &[&str]) -> Settings {
        Settings {
            contact_accounts: emails.iter().map(|e| e.to_string()).collect(),
            ..Settings::default()
        }
    }

    #[test]
    fn an_account_reads_contacts_when_its_setting_is_on() {
        let settings = settings_with(&["me@example.com"]);
        let held = HashSet::new();
        let mine = account(1, "Me@Example.com");
        let other = account(2, "other@example.com");
        assert!(reads(false, &settings, &held, &Switches::default(), &mine));
        assert!(!reads(
            false,
            &settings,
            &held,
            &Switches::default(),
            &other
        ));
    }

    #[test]
    fn the_demo_reads_an_account_that_holds_contacts_until_turned_off() {
        let settings = Settings::default();
        let held: HashSet<AccountId> = [1].into();
        let acct = account(1, "a@example.com");
        let mut switches = Switches::default();
        assert!(reads(true, &settings, &held, &switches, &acct));
        switches.turn_off(1);
        assert!(!reads(true, &settings, &held, &switches, &acct));
    }

    #[test]
    fn the_demo_reads_an_account_turned_on_though_it_holds_none() {
        let settings = Settings::default();
        let acct = account(3, "c@example.com");
        let mut switches = Switches::default();
        assert!(!reads(true, &settings, &HashSet::new(), &switches, &acct));
        switches.turn_on(3);
        assert!(reads(true, &settings, &HashSet::new(), &switches, &acct));
        switches.forget_on(3);
        assert!(!reads(true, &settings, &HashSet::new(), &switches, &acct));
    }

    #[test]
    fn an_account_whose_book_is_kept_here_is_local() {
        let accounts = [account(1, "a@x.example"), account(2, "b@x.example")];
        let loaded = build(
            stored(Vec::new()),
            &accounts,
            false,
            &settings_with(&["a@x.example"]),
            &Switches::default(),
            |id| id == 2,
        );
        assert_eq!(loaded.data.local, [2].into());
    }

    #[test]
    fn a_resource_under_local_marks_the_account_local() {
        let accounts = [account(1, "a@x.example")];
        let loaded = build(
            stored(vec![contact(1, "local/abc", "Mara", "mara@x.example")]),
            &accounts,
            false,
            &settings_with(&["a@x.example"]),
            &Switches::default(),
            |_| false,
        );
        assert_eq!(loaded.data.local, [1].into());
    }

    #[test]
    fn loading_drops_contacts_of_accounts_that_are_off() {
        let accounts = [account(1, "a@x.example"), account(2, "b@x.example")];
        let loaded = build(
            stored(vec![
                contact(1, "a", "Mara", "mara@x.example"),
                contact(2, "b", "Priya", "priya@x.example"),
            ]),
            &accounts,
            false,
            &settings_with(&["a@x.example"]),
            &Switches::default(),
            |_| false,
        );
        assert_eq!(loaded.data.contacts.len(), 1);
        assert_eq!(loaded.data.grouped.len(), 1);
        // Both accounts held contacts before the drop, which the demo
        // counts as on.
        assert_eq!(loaded.data.held, [1, 2].into());
    }

    #[test]
    fn from_mail_leaves_out_contacts_and_automated_senders() {
        let correspondent = |email: &str| Correspondent {
            name: None,
            email: email.into(),
            score: 1,
            last_seen: 0,
        };
        let accounts = [account(1, "a@x.example")];
        let mut stored = stored(vec![contact(1, "a", "Mara", "mara@x.example")]);
        stored.correspondents = vec![
            correspondent("MARA@x.example"),
            correspondent("noreply@shop.example"),
            correspondent("owen@y.example"),
        ];
        let loaded = build(
            stored,
            &accounts,
            false,
            &settings_with(&["a@x.example"]),
            &Switches::default(),
            |_| false,
        );
        assert_eq!(from_mail(&loaded.data), [2]);
    }

    #[test]
    fn the_digest_changes_only_with_a_birthday() {
        let mut one = contact(1, "a", "Mara", "mara@x.example");
        let before = birthdays_digest(std::slice::from_ref(&one));
        one.organization = Some("Fernwood".into());
        assert_eq!(birthdays_digest(std::slice::from_ref(&one)), before);
        one.details.birthday = "1990-04-02".into();
        assert_ne!(birthdays_digest(std::slice::from_ref(&one)), before);
    }

    #[test]
    fn a_person_is_a_vip_when_any_address_is() {
        let mut settings = Settings::default();
        settings.toggle_vip("second@x.example", "Mara");
        let mut one = contact(1, "a", "Mara", "mara@x.example");
        one.emails.push("Second@x.example".into());
        let all = [one];
        let people = people::group(&all, &[]);
        assert!(is_vip(&settings, &people[0], &all));
        assert!(!is_vip(&Settings::default(), &people[0], &all));
    }

    #[test]
    fn reading_the_store_brings_the_counts_of_correspondents() {
        let conn = mailrs_store::open_in_memory().unwrap();
        let read = read_stored(&conn).unwrap();
        assert!(read.contacts.is_empty() && read.seen.is_empty());
    }
}
