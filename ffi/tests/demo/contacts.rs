//! Contacts through `PenguinMail`, against the demo core.

use std::sync::Arc;

use crate::common::{BOTH, Running, change_settings, demo_lock, within};
use mailrs_ffi::EngineEvent;

/// Switches contacts on for every demo account, as the Accounts pane does.
fn contacts_on(running: &mut Running) {
    let mail = Arc::clone(&running.mail);
    let accounts = running.wait(30, mail.accounts()).unwrap();
    change_settings(running, move |settings| {
        for account in &accounts {
            settings.contact_accounts.push(account.email.to_lowercase());
        }
    });
    running.mail.accounts_changed();
}

/// Waits up to `secs` for the next `ContactsChanged`.
fn changed_within(running: &mut Running, secs: u64) -> bool {
    let events = running.events.clone();
    futures::executor::block_on(within(secs, async move {
        while let Ok(event) = events.recv().await {
            if matches!(event, EngineEvent::ContactsChanged) {
                return true;
            }
        }
        false
    }))
    .unwrap_or(false)
}

#[test]
fn an_owner_with_no_contacts_on_reads_nothing_at_start() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        running.wait(30, mail.accounts()).unwrap();
        assert!(
            !changed_within(&mut running, 3),
            "{mode:?}: nothing was read"
        );
        running.mail.close();
    }
}

#[test]
fn a_read_that_works_says_so() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        contacts_on(&mut running);
        let mail = Arc::clone(&running.mail);
        running.wait(60, mail.refresh_contacts(false));
        assert!(
            changed_within(&mut running, 10),
            "{mode:?}: a read says the books changed"
        );
        running.mail.close();
    }
}

#[test]
fn refresh_contacts_with_ask_reads_again() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        contacts_on(&mut running);
        let mail = Arc::clone(&running.mail);
        running.wait(60, mail.refresh_contacts(false));
        assert!(changed_within(&mut running, 10), "{mode:?}");
        let mail = Arc::clone(&running.mail);
        running.wait(60, mail.refresh_contacts(true));
        assert!(changed_within(&mut running, 10), "{mode:?}: asked again");
        running.mail.close();
    }
}

#[test]
fn the_old_single_switch_folds_into_each_account() {
    use mailrs_client::settings::Settings;
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        let accounts = running.wait(30, mail.accounts()).unwrap();
        change_settings(&mut running, |settings| settings.contacts = true);
        running.mail.accounts_changed();
        let mail = Arc::clone(&running.mail);
        running.wait(60, mail.refresh_contacts(false));
        let path = crate::common::settings_path(&mut running);
        // The owner saves on a thread of its own.
        let mut settings = Settings::load(&path);
        for _ in 0..50 {
            if !settings.contacts {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
            settings = Settings::load(&path);
        }
        assert!(!settings.contacts, "{mode:?}: the old switch is spent");
        for account in &accounts {
            assert!(
                settings.reads_contacts(&account.email),
                "{mode:?}: {} reads contacts",
                account.email
            );
        }
        running.mail.close();
    }
}

// The Contacts space.

use std::sync::Mutex;

use mailrs_ffi::{
    ApiOffData, CalendarCommandKind, ContactLaneData, ContactListData, ContactPageData,
    ContactsHandle, ContactsHold, ContactsQuestionData, ContactsSidebarData, ContactsSink,
    SpaceKind, SpaceSwitchData,
};

/// What the space said, in order.
#[derive(Default)]
struct Heard {
    sidebars: Mutex<Vec<ContactsSidebarData>>,
    lists: Mutex<Vec<ContactListData>>,
    pages: Mutex<Vec<ContactPageData>>,
    lanes: Mutex<Vec<Option<ContactLaneData>>>,
    questions: Mutex<Vec<ContactsQuestionData>>,
}

impl ContactsSink for Heard {
    fn sidebar(&self, sidebar: ContactsSidebarData) {
        self.sidebars.lock().unwrap().push(sidebar);
    }

    fn list(&self, list: ContactListData) {
        self.lists.lock().unwrap().push(list);
    }

    fn page(&self, page: ContactPageData) {
        self.pages.lock().unwrap().push(page);
    }

    fn banner(&self, _off: Option<ApiOffData>) {}

    fn lane(&self, lane: Option<ContactLaneData>) {
        self.lanes.lock().unwrap().push(lane);
    }

    fn question(&self, question: ContactsQuestionData) {
        self.questions.lock().unwrap().push(question);
    }

    fn changed(&self) {}
}

impl Heard {
    fn last_list(&self) -> Option<ContactListData> {
        self.lists.lock().unwrap().last().cloned()
    }

    fn last_sidebar(&self) -> Option<ContactsSidebarData> {
        self.sidebars.lock().unwrap().last().cloned()
    }

    fn people_pages(&self) -> Vec<mailrs_ffi::PersonPageData> {
        self.pages
            .lock()
            .unwrap()
            .iter()
            .filter_map(|p| match p {
                ContactPageData::Person { page } => Some(page.clone()),
                _ => None,
            })
            .collect()
    }
}

fn until(what: &str, heard: &Arc<Heard>, done: impl Fn(&Heard) -> bool) {
    for _ in 0..300 {
        if done(heard) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    panic!("timed out waiting for {what}");
}

fn open_contacts(running: &mut Running, heard: &Arc<Heard>) -> Arc<ContactsHandle> {
    let mail = Arc::clone(&running.mail);
    running
        .wait(
            30,
            mail.open_contacts(Arc::clone(heard) as Arc<dyn ContactsSink>),
        )
        .unwrap()
}

fn switch(running: &mut Running) -> SpaceSwitchData {
    let mail = Arc::clone(&running.mail);
    running
        .wait(30, async move { mail.spaces().await })
        .unwrap()
}

fn started_switch(running: &mut Running) -> SpaceSwitchData {
    for _ in 0..300 {
        let now = switch(running);
        if now.toggles.iter().any(|t| t.kind == SpaceKind::Calendar) {
            return now;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    panic!("the switch never came");
}

fn show(running: &mut Running, space: SpaceKind) -> SpaceSwitchData {
    let mail = Arc::clone(&running.mail);
    running
        .wait(30, async move { mail.show_space(space).await })
        .unwrap()
}

fn all_listed(h: &Heard) -> bool {
    h.last_list().is_some_and(|l| !l.rows.is_empty())
}

#[test]
fn the_switch_offers_contacts_with_a_mail_account() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let now = started_switch(&mut running);
        let contacts = now
            .toggles
            .iter()
            .find(|t| t.kind == SpaceKind::Contacts)
            .expect("Contacts is a toggle");
        assert!(contacts.enabled);
        assert_eq!(contacts.title, "Contacts");
        assert_eq!(contacts.badge, 0);
        running.mail.close();
    }
}

#[test]
fn showing_contacts_remembers_it() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        started_switch(&mut running);
        assert_eq!(
            show(&mut running, SpaceKind::Contacts).shown,
            SpaceKind::Contacts
        );
        assert_eq!(switch(&mut running).shown, SpaceKind::Contacts);
        // Rust keeps the choice in the settings the demo cores share, and
        // every later test would start on Contacts.
        assert_eq!(show(&mut running, SpaceKind::Mail).shown, SpaceKind::Mail);
        running.mail.close();
    }
}

#[test]
fn option_3_shows_contacts() {
    let _demo = demo_lock();
    for mode in BOTH {
        let running = Running::open(mode);
        let commands = running.mail.calendar_commands();
        let contacts = commands
            .iter()
            .find(|c| c.kind == CalendarCommandKind::ShowContacts)
            .expect("a Contacts command");
        assert_eq!(contacts.title, "Contacts");
        let key = contacts.key.clone().expect("Option-3");
        assert_eq!(
            (key.key.as_str(), key.command, key.option),
            ("3", false, true)
        );
        running.mail.close();
    }
}

#[test]
fn the_demo_lists_its_contacts_as_twelve_people() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let _space = open_contacts(&mut running, &heard);
        until("the list", &heard, all_listed);
        let list = heard.last_list().unwrap();
        assert_eq!(list.title, "All contacts", "{mode:?}");
        assert_eq!(list.list_id, "all");
        assert_eq!(
            list.rows.len(),
            12,
            "{mode:?}: {:?}",
            list.rows.iter().map(|r| &r.name).collect::<Vec<_>>()
        );
        let sidebar = heard.last_sidebar().unwrap();
        let all = sidebar.lists.iter().find(|l| l.id == "all").unwrap();
        assert_eq!(all.count, 12);
        running.mail.close();
    }
}

#[test]
fn priya_shows_a_chip_for_each_account_that_holds_her() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let _space = open_contacts(&mut running, &heard);
        until("the list", &heard, all_listed);
        let list = heard.last_list().unwrap();
        let priya = list
            .rows
            .iter()
            .find(|r| r.name.starts_with("Priya"))
            .expect("Priya is listed");
        assert_eq!(priya.accounts.len(), 3, "{mode:?}");
        assert_ne!(priya.accounts[0].account, priya.accounts[1].account);
        assert!(!priya.accounts[0].short.is_empty());
        assert_eq!(priya.face.initials.len(), 2);
        running.mail.close();
    }
}

#[test]
fn same_address_lists_jonas_and_j_weber() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let space = open_contacts(&mut running, &heard);
        until("the list", &heard, all_listed);
        running
            .wait(30, space.show_list("same-address".into()))
            .unwrap();
        let list = heard.last_list().unwrap();
        assert_eq!(list.title, "Same address", "{mode:?}");
        assert_eq!(list.rows.len(), 1);
        assert!(
            list.rows[0].name.contains("Jonas") || list.rows[0].name.contains("Weber"),
            "{}",
            list.rows[0].name
        );
        assert!(list.rows[0].sub.contains("Weber"), "{}", list.rows[0].sub);
        running.mail.close();
    }
}

#[test]
fn same_person_lists_owen() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let space = open_contacts(&mut running, &heard);
        until("the list", &heard, all_listed);
        running
            .wait(30, space.show_list("same-person".into()))
            .unwrap();
        let list = heard.last_list().unwrap();
        assert_eq!(list.rows.len(), 1, "{mode:?}");
        assert!(list.rows[0].name.contains("Owen"), "{}", list.rows[0].name);
        assert_eq!(list.rows[0].sub, "Keeps both contacts. Nothing is deleted.");
        running.mail.close();
    }
}

#[test]
fn the_sidebar_counts_its_lists_and_names_its_accounts() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let space = open_contacts(&mut running, &heard);
        until("the list", &heard, all_listed);
        let sidebar = running
            .wait(30, space.sidebar())
            .unwrap()
            .expect("the space is open");
        let ids: Vec<&str> = sidebar.lists.iter().map(|l| l.id.as_str()).collect();
        assert_eq!(ids[0], "all", "{mode:?}");
        assert!(ids.contains(&"vips") && ids.contains(&"mail"));
        assert!(sidebar.lists.iter().all(|l| !l.title.is_empty()));
        assert_eq!(sidebar.accounts.len(), 6, "the demo's accounts");
        let off: Vec<&str> = sidebar
            .accounts
            .iter()
            .filter(|a| a.state == mailrs_ffi::ContactAccountState::Off)
            .map(|a| a.email.as_str())
            .collect();
        assert_eq!(
            off,
            ["dana@reyes-home.example"],
            "{mode:?}: one account has contacts off"
        );
        assert!(sidebar.accounts.iter().all(|a| !a.chip.short.is_empty()));
        running.mail.close();
    }
}

#[test]
fn a_search_marks_the_matching_words() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let space = open_contacts(&mut running, &heard);
        until("the list", &heard, all_listed);
        running.wait(30, space.search("priya".into())).unwrap();
        let list = heard.last_list().unwrap();
        assert_eq!(list.query, "priya");
        assert_eq!(list.rows.len(), 1, "{mode:?}");
        assert_eq!(list.rows[0].spans.len(), 1);
        assert_eq!(list.rows[0].spans[0].start, 0);
        assert_eq!(list.rows[0].spans[0].len, 5);
        running.mail.close();
    }
}

#[test]
fn selecting_a_person_draws_the_page() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let space = open_contacts(&mut running, &heard);
        until("the list", &heard, all_listed);
        let list = heard.last_list().unwrap();
        let second = list.rows[1].clone();
        running
            .wait(30, space.select(Some(second.id.clone())))
            .unwrap();
        until("the page", &heard, |h| {
            h.people_pages()
                .last()
                .is_some_and(|p| p.name == second.name)
        });
        assert_eq!(heard.last_list().unwrap().selected, Some(second.id));
        running.mail.close();
    }
}

#[test]
fn the_page_comes_with_the_mail_and_key_lines_later() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let _space = open_contacts(&mut running, &heard);
        until("the mail and key lines", &heard, |h| {
            h.people_pages()
                .last()
                .is_some_and(|p| !p.mail_pending && !p.key_pending)
        });
        let pages = heard.people_pages();
        assert!(
            pages.iter().any(|p| p.mail_pending && p.key_pending),
            "{mode:?}: the page was drawn before its reads came"
        );
        running.mail.close();
    }
}

#[test]
fn opening_contacts_reads_the_books_with_ask() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        contacts_on(&mut running);
        let mail = Arc::clone(&running.mail);
        running.wait(60, mail.refresh_contacts(false));
        assert!(changed_within(&mut running, 10), "{mode:?}");
        let heard = Arc::new(Heard::default());
        let _space = open_contacts(&mut running, &heard);
        assert!(
            changed_within(&mut running, 15),
            "{mode:?}: opening read the books again"
        );
        running.mail.close();
    }
}

/// Holds the mail read until the test lets it go.
struct Gate {
    reached: async_channel::Sender<()>,
    release: async_channel::Receiver<()>,
}

impl ContactsHold for Gate {
    fn answering(&self, what: &str) -> Option<futures::future::BoxFuture<'static, ()>> {
        if what != "mail" {
            return None;
        }
        let (reached, release) = (self.reached.clone(), self.release.clone());
        Some(Box::pin(async move {
            let _ = reached.send(()).await;
            // The sender closing lets every held answer go.
            let _ = release.recv().await;
        }))
    }
}

#[test]
fn closing_the_contacts_drops_a_page_read() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let (reached, reaching) = async_channel::unbounded();
        let (let_go, release) = async_channel::bounded::<()>(1);
        let gate = Arc::new(Gate { reached, release });
        let mail = Arc::clone(&running.mail);
        let space = running
            .wait(
                30,
                mail.open_contacts_holding(Arc::clone(&heard) as Arc<dyn ContactsSink>, gate),
            )
            .unwrap();
        // The first person was drawn, and her mail read is out.
        running.wait(30, async { reaching.recv().await }).unwrap();
        let before = heard.pages.lock().unwrap().len();
        space.close();
        std::thread::sleep(std::time::Duration::from_millis(300));
        let_go.close();
        std::thread::sleep(std::time::Duration::from_millis(700));
        assert_eq!(
            heard.pages.lock().unwrap().len(),
            before,
            "{mode:?}: nothing was drawn after the close"
        );
        running.mail.close();
    }
}
