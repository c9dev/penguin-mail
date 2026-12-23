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
    ApiOffData, CalendarCommandKind, ContactAccountState, ContactLaneData, ContactListData,
    ContactPageData, ContactRowData, ContactsHandle, ContactsHold, ContactsQuestionData,
    ContactsSidebarData, ContactsSink, SpaceKind, SpaceSwitchData,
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

/// Holds the read or write named `only` until the test lets it go.
struct Gate {
    only: &'static str,
    reached: async_channel::Sender<()>,
    release: async_channel::Receiver<()>,
}

impl ContactsHold for Gate {
    fn answering(&self, what: &str) -> Option<futures::future::BoxFuture<'static, ()>> {
        if what != self.only {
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
        let gate = Arc::new(Gate {
            only: "mail",
            reached,
            release,
        });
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

// The writes.

fn row_named(heard: &Heard, name: &str) -> ContactRowData {
    heard
        .last_list()
        .unwrap()
        .rows
        .iter()
        .find(|r| r.name.starts_with(name))
        .unwrap_or_else(|| panic!("{name} is not listed"))
        .clone()
}

fn rows(heard: &Heard) -> usize {
    heard.last_list().map_or(0, |l| l.rows.len())
}

fn lane_now(heard: &Heard) -> Option<ContactLaneData> {
    heard.lanes.lock().unwrap().last().cloned().flatten()
}

fn account_of(heard: &Heard, email: &str) -> i64 {
    heard
        .last_sidebar()
        .unwrap()
        .accounts
        .iter()
        .find(|a| a.email == email)
        .unwrap_or_else(|| panic!("{email} is not an account"))
        .account
}

/// Opens the space on the demo and waits for the whole list.
fn space(running: &mut Running) -> (Arc<Heard>, Arc<ContactsHandle>) {
    let heard = Arc::new(Heard::default());
    let space = open_contacts(running, &heard);
    until("the list", &heard, |h| rows(h) == 12);
    (heard, space)
}

#[test]
fn deleting_a_contact_takes_it_off_the_list_and_undo_brings_it_back() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let (heard, space) = space(&mut running);
        let rui = row_named(&heard, "Rui Pinto");
        running
            .wait(30, space.delete(vec![rui.id.clone()]))
            .unwrap();
        until("the list without Rui", &heard, |h| rows(h) == 11);
        let lane = lane_now(&heard).expect("the lane says so");
        assert!(lane.undo, "{mode:?}");
        assert!(
            lane.words.starts_with("Deleted Rui Pinto from "),
            "{}",
            lane.words
        );
        assert_eq!(lane.seconds, 10);
        running.wait(30, space.undo()).unwrap();
        until("Rui back", &heard, |h| rows(h) == 12);
        until("the lane gone", &heard, |h| lane_now(h).is_none());
        running.mail.close();
    }
}

#[test]
fn deleting_two_says_both_and_undo_restores_both() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let (heard, space) = space(&mut running);
        let ids = vec![
            row_named(&heard, "Rui Pinto").id,
            row_named(&heard, "Sam Iyer").id,
        ];
        running.wait(30, space.delete(ids)).unwrap();
        until("the list without both", &heard, |h| rows(h) == 10);
        let lane = lane_now(&heard).expect("the lane says so");
        assert!(
            lane.words.contains("Rui Pinto") && lane.words.contains("Sam Iyer"),
            "{}",
            lane.words
        );
        running.wait(30, space.undo()).unwrap();
        until("both back", &heard, |h| rows(h) == 12);
        running.mail.close();
    }
}

#[test]
fn the_lane_goes_after_ten_seconds() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let (heard, space) = space(&mut running);
        running
            .wait(30, space.delete(vec![row_named(&heard, "Rui Pinto").id]))
            .unwrap();
        until("the first lane", &heard, |h| lane_now(h).is_some());
        let first = lane_now(&heard).unwrap();
        running
            .wait(30, space.delete(vec![row_named(&heard, "Sam Iyer").id]))
            .unwrap();
        until("the second lane", &heard, |h| {
            lane_now(h).is_some_and(|l| l.token != first.token)
        });
        let second = lane_now(&heard).unwrap();
        // The older lane's timer leaves the newer lane alone.
        running.wait(30, space.lane_ended(first.token)).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert_eq!(
            lane_now(&heard).map(|l| l.token),
            Some(second.token),
            "{mode:?}"
        );
        running.wait(30, space.lane_ended(second.token)).unwrap();
        until("the lane gone", &heard, |h| lane_now(h).is_none());
        // With the lane gone Undo has nothing to take back.
        running.wait(30, space.undo()).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert_eq!(rows(&heard), 10, "{mode:?}");
        running.mail.close();
    }
}

#[test]
fn turning_off_asks_then_forgets_the_copy_and_undo_turns_it_on() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let (heard, space) = space(&mut running);
        let fastmail = account_of(&heard, "dana@fastmail.example");
        let ask = running
            .wait(30, space.turn_off_question(fastmail))
            .unwrap()
            .expect("Rust words the question");
        assert_eq!(ask.heading, "Turn Off Contacts?");
        assert!(!ask.ok.is_empty() && !ask.cancel.is_empty());
        running.wait(30, space.turn_off(fastmail)).unwrap();
        until("the account off", &heard, |h| {
            h.last_sidebar().is_some_and(|s| {
                s.accounts
                    .iter()
                    .any(|a| a.account == fastmail && a.state == ContactAccountState::Off)
            })
        });
        assert!(
            lane_now(&heard).is_some_and(|l| l.undo && l.words.contains("off")),
            "{mode:?}"
        );
        assert!(rows(&heard) < 12, "{mode:?}: its people left the list");
        running.wait(30, space.undo()).unwrap();
        until("the account on again", &heard, |h| {
            h.last_sidebar().is_some_and(|s| {
                s.accounts
                    .iter()
                    .any(|a| a.account == fastmail && a.state != ContactAccountState::Off)
            })
        });
        running.wait(30, space.show_list("all".into())).unwrap();
        until("its people back", &heard, |h| {
            h.last_list()
                .is_some_and(|l| l.list_id == "all" && l.rows.len() == 12)
        });
        running.mail.close();
    }
}

#[test]
fn merging_same_address_keeps_one_row() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let (heard, space) = space(&mut running);
        running
            .wait(30, space.show_list("same-address".into()))
            .unwrap();
        until("the pair", &heard, |h| {
            rows(h) == 1 && h.last_list().unwrap().list_id == "same-address"
        });
        let pair = heard.last_list().unwrap().rows[0].id.clone();
        // The page offers both contacts; the second is the one kept.
        running
            .wait(30, space.keep_contact(pair.clone(), 1))
            .unwrap();
        until("the merge page", &heard, |h| {
            matches!(
                h.pages.lock().unwrap().last(),
                Some(ContactPageData::Merge { .. })
            )
        });
        running.wait(30, space.merge(pair)).unwrap();
        until("the pair merged", &heard, |h| {
            lane_now(h).is_some_and(|l| l.words.starts_with("Deleted"))
        });
        // The two contacts were one person already (they share an
        // address): the person stays, and the pair is no longer offered.
        running.wait(30, space.show_list("all".into())).unwrap();
        until("the whole list", &heard, |h| {
            h.last_list()
                .is_some_and(|l| l.list_id == "all" && l.rows.len() == 12)
        });
        let list = heard.last_list().unwrap();
        let webers: Vec<_> = list
            .rows
            .iter()
            .filter(|r| r.name.contains("Weber"))
            .collect();
        assert_eq!(webers.len(), 1, "{mode:?}");
        assert_eq!(webers[0].accounts.len(), 1, "{mode:?}: one contact is left");
        running
            .wait(30, space.show_list("same-address".into()))
            .unwrap();
        until("no pair", &heard, |h| {
            h.last_list()
                .is_some_and(|l| l.list_id == "same-address" && l.rows.is_empty())
        });
        running.mail.close();
    }
}

#[test]
fn linking_same_person_makes_one_row_with_two_chips() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let (heard, space) = space(&mut running);
        running
            .wait(30, space.show_list("same-person".into()))
            .unwrap();
        until("the pair", &heard, |h| {
            rows(h) == 1 && h.last_list().unwrap().list_id == "same-person"
        });
        let pair = heard.last_list().unwrap().rows[0].id.clone();
        running
            .wait(30, space.show_name_of(pair.clone(), false))
            .unwrap();
        until("the link page", &heard, |h| {
            matches!(
                h.pages.lock().unwrap().last(),
                Some(ContactPageData::Link { .. })
            )
        });
        running.wait(30, space.link(pair)).unwrap();
        until("linked", &heard, |h| lane_now(h).is_some_and(|l| l.undo));
        running.wait(30, space.show_list("all".into())).unwrap();
        until("one Owen", &heard, |h| rows(h) == 11);
        let owen = row_named(&heard, "Owen");
        assert_eq!(owen.accounts.len(), 2, "{mode:?}: one person, two chips");
        // Undo takes the link away again.
        running.wait(30, space.undo()).unwrap();
        // Undo shows the pair again, as it stood before the link.
        until("the pair again", &heard, |h| {
            h.last_list()
                .is_some_and(|l| l.list_id == "same-person" && l.rows.len() == 1)
        });
        running.wait(30, space.show_list("all".into())).unwrap();
        until("two Owens", &heard, |h| rows(h) == 12);
        running.mail.close();
    }
}

#[test]
fn saving_from_mail_makes_a_contact() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let (heard, space) = space(&mut running);
        let work = account_of(&heard, "dana.reyes@example.com");
        running.wait(30, space.show_list("mail".into())).unwrap();
        until("the correspondents", &heard, |h| {
            h.last_list()
                .is_some_and(|l| l.list_id == "mail" && !l.rows.is_empty())
        });
        let from = heard.last_list().unwrap().rows[0].clone();
        running
            .wait(30, space.save_from_mail(from.id.clone(), work))
            .unwrap();
        until("saved", &heard, |h| {
            lane_now(h).is_some_and(|l| l.words.starts_with("Saved ") && l.undo)
        });
        running.wait(30, space.show_list("all".into())).unwrap();
        until("one more person", &heard, |h| rows(h) == 13);
        running.wait(30, space.undo()).unwrap();
        until("the contact gone again", &heard, |h| rows(h) == 12);
        running.mail.close();
    }
}

#[test]
fn the_vip_toggle_changes_the_vips_list() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let (heard, space) = space(&mut running);
        let count = |h: &Heard| {
            h.last_sidebar()
                .unwrap()
                .lists
                .iter()
                .find(|l| l.id == "vips")
                .map(|l| l.count)
                .unwrap()
        };
        assert_eq!(count(&heard), 0);
        let mara = row_named(&heard, "Mara");
        running.wait(30, space.toggle_vip(mara.id.clone())).unwrap();
        until("one VIP", &heard, |h| count(h) == 1);
        running.wait(30, space.toggle_vip(mara.id)).unwrap();
        until("no VIP", &heard, |h| count(h) == 0);
        running.mail.close();
    }
}

#[test]
fn the_images_switch_writes_the_sender() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let (heard, space) = space(&mut running);
        let mara = row_named(&heard, "Mara");
        running
            .wait(30, space.select(Some(mara.id.clone())))
            .unwrap();
        let on = |h: &Heard| h.people_pages().last().map(|p| p.local.images.on);
        until("her page", &heard, |h| on(h) == Some(false));
        running
            .wait(30, space.set_images(mara.id.clone(), true))
            .unwrap();
        until("images on", &heard, |h| on(h) == Some(true));
        running.wait(30, space.set_images(mara.id, false)).unwrap();
        until("images off", &heard, |h| on(h) == Some(false));
        running.mail.close();
    }
}

#[test]
fn a_delete_changes_the_composers_suggestions() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let ask = |running: &mut Running| {
            let mail = Arc::clone(&running.mail);
            running
                .wait(30, mail.suggest_recipients("mara".into(), Vec::new(), None))
                .unwrap()
        };
        let before = ask(&mut running);
        assert_eq!(before.len(), 1, "{mode:?}");
        assert!(
            !before[0].accounts.is_empty(),
            "{mode:?}: a contact holds her"
        );
        let (heard, space) = space(&mut running);
        running
            .wait(30, space.delete(vec![row_named(&heard, "Mara").id]))
            .unwrap();
        until("the delete", &heard, |h| rows(h) == 11);
        // The delete waits for the lane, and so does what composers offer.
        assert!(!ask(&mut running)[0].accounts.is_empty(), "{mode:?}");
        let lane = lane_now(&heard).unwrap();
        running.wait(30, space.lane_ended(lane.token)).unwrap();
        // She is still a correspondent, but no contact holds her: the
        // composers read the book again instead of offering the old copy.
        let after = ask(&mut running);
        assert_eq!(after.len(), 1, "{mode:?}: {after:?}");
        assert!(after[0].accounts.is_empty(), "{mode:?}: {after:?}");
        assert_eq!(after[0].cue, "from mail", "{mode:?}");
        running.mail.close();
    }
}

#[test]
fn a_birthday_change_reloads_the_calendar() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let calendar = Arc::new(crate::calendar::Heard::default());
        let mail = Arc::clone(&running.mail);
        let _page = running
            .wait(
                30,
                mail.open_calendar(Arc::clone(&calendar) as Arc<dyn mailrs_ffi::CalendarSink>),
            )
            .unwrap();
        for _ in 0..300 {
            if calendar.last_page().is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        let before = calendar.pages.lock().unwrap().len();
        let (heard, space) = space(&mut running);
        // A contact one account holds and that has a birthday: deleting it
        // changes what the calendar shows.
        let mut found = None;
        for row in heard.last_list().unwrap().rows {
            if row.accounts.len() != 1 {
                continue;
            }
            running
                .wait(30, space.select(Some(row.id.clone())))
                .unwrap();
            let name = row.name.clone();
            until("the page", &heard, |h| {
                h.people_pages().last().is_some_and(|p| p.name == name)
            });
            let page = heard.people_pages().last().unwrap().clone();
            let cake = page
                .sections
                .iter()
                .flat_map(|s| s.lines.iter())
                .any(|l| l.icon == mailrs_ffi::ContactIconKind::Cake);
            if cake {
                found = Some(row);
                break;
            }
        }
        let row = found.expect("the demo has a birthday held once");
        running.wait(30, space.delete(vec![row.id])).unwrap();
        until("the delete", &heard, |h| lane_now(h).is_some());
        for _ in 0..100 {
            if calendar.pages.lock().unwrap().len() > before {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        assert!(
            calendar.pages.lock().unwrap().len() > before,
            "{mode:?}: the calendar drew again"
        );
        running.mail.close();
    }
}

#[test]
fn a_delete_answered_after_close_stays_deleted_and_says_nothing() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let (reached, reaching) = async_channel::unbounded();
        let (let_go, release) = async_channel::bounded::<()>(1);
        let gate = Arc::new(Gate {
            only: "write",
            reached,
            release,
        });
        let mail = Arc::clone(&running.mail);
        let space = running
            .wait(
                30,
                mail.open_contacts_holding(Arc::clone(&heard) as Arc<dyn ContactsSink>, gate),
            )
            .unwrap();
        until("the list", &heard, |h| rows(h) == 12);
        let rui = row_named(&heard, "Rui Pinto").id;
        // The delete is on its way when the space closes.
        running.wait(30, space.delete(vec![rui])).unwrap();
        until("the lane", &heard, |h| lane_now(h).is_some());
        let token = lane_now(&heard).unwrap().token;
        let deleting = Arc::clone(&space);
        std::thread::spawn(move || {
            let _ = futures::executor::block_on(deleting.lane_ended(token));
        });
        running.wait(30, async { reaching.recv().await }).unwrap();
        space.close();
        std::thread::sleep(std::time::Duration::from_millis(300));
        let (lists, lanes) = (
            heard.lists.lock().unwrap().len(),
            heard.lanes.lock().unwrap().len(),
        );
        let_go.close();
        std::thread::sleep(std::time::Duration::from_millis(1000));
        assert_eq!(
            heard.lists.lock().unwrap().len(),
            lists,
            "{mode:?}: no list after the close"
        );
        assert_eq!(
            heard.lanes.lock().unwrap().len(),
            lanes,
            "{mode:?}: no lane after the close"
        );
        // The contact is gone all the same.
        let again = Arc::new(Heard::default());
        let _second = open_contacts(&mut running, &again);
        until("the second space", &again, all_listed);
        assert_eq!(rows(&again), 11, "{mode:?}: the delete stayed");
        running.mail.close();
    }
}

#[test]
fn a_delete_the_lane_holds_goes_when_the_space_closes_or_the_app_quits() {
    let _demo = demo_lock();
    for quits in [false, true] {
        let mut running = Running::open(BOTH[0]);
        let (heard, space) = space(&mut running);
        running
            .wait(30, space.delete(vec![row_named(&heard, "Rui Pinto").id]))
            .unwrap();
        until("the lane", &heard, |h| lane_now(h).is_some());
        let mail = Arc::clone(&running.mail);
        if !quits {
            space.close();
        }
        // The quit waits for a delete on its way, whoever started it.
        running.wait(30, mail.prepare_to_quit()).unwrap();
        let held = running
            .wait(30, mail.suggest_recipients("rui".into(), Vec::new(), None))
            .unwrap();
        let kept = held
            .iter()
            .find(|one| one.name.as_deref() == Some("Rui Pinto"));
        assert!(
            kept.is_none_or(|one| one.accounts.is_empty()),
            "quits {quits}: {held:?}"
        );
        running.mail.close();
    }
}

#[test]
fn a_delete_answered_after_close_still_tells_the_composers() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let ask = |running: &mut Running| {
            let mail = Arc::clone(&running.mail);
            running
                .wait(30, mail.suggest_recipients("mara".into(), Vec::new(), None))
                .unwrap()
        };
        let before = ask(&mut running);
        assert!(
            !before[0].accounts.is_empty(),
            "{mode:?}: a contact holds her"
        );
        let heard = Arc::new(Heard::default());
        let (reached, reaching) = async_channel::unbounded();
        let (let_go, release) = async_channel::bounded::<()>(1);
        let gate = Arc::new(Gate {
            only: "write",
            reached,
            release,
        });
        let mail = Arc::clone(&running.mail);
        let space = running
            .wait(
                30,
                mail.open_contacts_holding(Arc::clone(&heard) as Arc<dyn ContactsSink>, gate),
            )
            .unwrap();
        until("the list", &heard, |h| rows(h) == 12);
        let mara = row_named(&heard, "Mara").id;
        running.wait(30, space.delete(vec![mara])).unwrap();
        until("the lane", &heard, |h| lane_now(h).is_some());
        let token = lane_now(&heard).unwrap().token;
        let deleting = Arc::clone(&space);
        std::thread::spawn(move || {
            let _ = futures::executor::block_on(deleting.lane_ended(token));
        });
        running.wait(30, async { reaching.recv().await }).unwrap();
        space.close();
        std::thread::sleep(std::time::Duration::from_millis(300));
        let_go.close();
        std::thread::sleep(std::time::Duration::from_millis(1000));
        // No window was there to say so, and the composers still read the
        // book again: no contact offers her any more.
        let after = ask(&mut running);
        assert!(after[0].accounts.is_empty(), "{mode:?}: {after:?}");
        running.mail.close();
    }
}

// The form and the photo.

use mailrs_ffi::{
    ContactFormData, ContactValuesData, FormSectionKind, PersonPageData, PhotoChangeData,
    SaveOutcome,
};

fn form_now(heard: &Heard) -> Option<ContactFormData> {
    match heard.pages.lock().unwrap().last() {
        Some(ContactPageData::Form { form }) => Some(form.clone()),
        _ => None,
    }
}

fn person_now(heard: &Heard) -> Option<PersonPageData> {
    match heard.pages.lock().unwrap().last() {
        Some(ContactPageData::Person { page }) => Some(page.clone()),
        _ => None,
    }
}

/// Selects the person named `name` and waits for their page.
fn show_person(
    running: &mut Running,
    heard: &Arc<Heard>,
    space: &Arc<ContactsHandle>,
    name: &str,
) -> PersonPageData {
    let row = row_named(heard, name);
    running.wait(30, space.select(Some(row.id))).unwrap();
    let wanted = row.name.clone();
    until("the page", heard, |h| {
        person_now(h).is_some_and(|p| p.name == wanted && !p.mail_pending && !p.key_pending)
    });
    person_now(heard).unwrap()
}

fn open_form_of(
    running: &mut Running,
    heard: &Arc<Heard>,
    space: &Arc<ContactsHandle>,
    name: &str,
) -> ContactFormData {
    let page = show_person(running, heard, space, name);
    running.wait(30, space.edit(page.actions.edit)).unwrap();
    until("the form", heard, |h| form_now(h).is_some());
    form_now(heard).unwrap()
}

/// The demo's smallest PNG: one pixel.
const PIXEL: [u8; 67] = [
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f, 0x15, 0xc4,
    0x89, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xcf, 0xc0, 0xf0,
    0x1f, 0x00, 0x05, 0x00, 0x01, 0xff, 0x89, 0x99, 0x3d, 0x1d, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4e, 0x44, 0xae,
];

#[test]
fn a_new_contact_form_names_the_accounts_it_can_save_to() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let (heard, space) = space(&mut running);
        running.wait(30, space.begin_new()).unwrap();
        until("the form", &heard, |h| form_now(h).is_some());
        let form = form_now(&heard).unwrap();
        assert!(form.new, "{mode:?}");
        assert!(form.editing.is_none());
        assert_eq!(
            form.targets.len(),
            5,
            "the five accounts that keep contacts"
        );
        assert!((form.chosen as usize) < form.targets.len());
        assert!(!form.title.is_empty() && !form.hint.is_empty());
        assert!(form.no_targets.is_none());
        let kinds: Vec<FormSectionKind> = form.sections.iter().map(|s| s.kind).collect();
        assert_eq!(kinds[0], FormSectionKind::Emails, "{kinds:?}");
        assert!(kinds.contains(&FormSectionKind::Addresses));
        running.mail.close();
    }
}

#[test]
fn an_edit_form_lists_only_the_fields_the_contact_has_and_a_new_one_opens_blank() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let (heard, space) = space(&mut running);
        let form = open_form_of(&mut running, &heard, &space, "Priya");
        assert!(!form.new, "{mode:?}");
        assert!(form.editing.is_some());
        assert_eq!(form.values.name, "Priya Raman");
        let emails = form
            .sections
            .iter()
            .find(|s| s.kind == FormSectionKind::Emails)
            .unwrap();
        assert!(
            emails
                .rows
                .iter()
                .any(|r| r.iter().any(|c| c == "priya@fernwood.example")),
            "{:?}",
            emails.rows
        );
        // What the contact does not have is not a row: the Add line makes it.
        for section in &form.sections {
            assert!(
                section.rows.iter().all(|r| r.iter().any(|c| !c.is_empty())),
                "{:?}: {:?}",
                section.kind,
                section.rows
            );
        }
        assert!(form.others.len() >= 2, "Priya is held by several accounts");
        // A new contact has no rows; each section says how many blank ones
        // the form opens with.
        running.wait(30, space.begin_new()).unwrap();
        until("the new form", &heard, |h| {
            form_now(h).is_some_and(|f| f.new)
        });
        let fresh = form_now(&heard).unwrap();
        for section in &fresh.sections {
            assert!(section.rows.is_empty(), "{:?}", section.kind);
        }
        let emails = fresh
            .sections
            .iter()
            .find(|s| s.kind == FormSectionKind::Emails)
            .unwrap();
        assert_eq!(emails.at_least, 1, "an address row is there to type in");
        running.mail.close();
    }
}

#[test]
fn save_with_nothing_changed_returns_to_the_page() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let (heard, space) = space(&mut running);
        let form = open_form_of(&mut running, &heard, &space, "Priya");
        let target = form.editing.as_ref().unwrap().account;
        let outcome = running
            .wait(
                30,
                space.save(form.values.clone(), target, PhotoChangeData::Keep),
            )
            .unwrap();
        assert_eq!(outcome, SaveOutcome::Saved, "{mode:?}");
        until("the page again", &heard, |h| person_now(h).is_some());
        assert_eq!(person_now(&heard).unwrap().name, "Priya Raman");
        assert!(lane_now(&heard).is_none(), "nothing was written");
        running.mail.close();
    }
}

#[test]
fn save_writes_only_what_changed_and_the_person_redraws() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let (heard, space) = space(&mut running);
        let form = open_form_of(&mut running, &heard, &space, "Priya");
        let target = form.editing.as_ref().unwrap().account;
        let mut values = form.values.clone();
        values.organization = "Penguin Mail".into();
        let outcome = running
            .wait(30, space.save(values, target, PhotoChangeData::Keep))
            .unwrap();
        assert_eq!(outcome, SaveOutcome::Saved, "{mode:?}");
        until("the page with the change", &heard, |h| {
            person_now(h).is_some_and(|p| {
                p.sections
                    .iter()
                    .flat_map(|s| s.lines.iter())
                    .any(|l| l.text == "Penguin Mail")
            })
        });
        let page = person_now(&heard).unwrap();
        assert_eq!(page.name, "Priya Raman", "the name was not touched");
        assert_eq!(rows(&heard), 12);
        running.mail.close();
    }
}

#[test]
fn a_name_and_no_address_saves_and_neither_is_refused() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let (heard, space) = space(&mut running);
        running.wait(30, space.begin_new()).unwrap();
        until("the form", &heard, |h| form_now(h).is_some());
        let form = form_now(&heard).unwrap();
        let target = form.targets[form.chosen as usize].account;
        let mut values = form.values.clone();
        values.name = "Nina New".into();
        let outcome = running
            .wait(30, space.save(values, target, PhotoChangeData::Keep))
            .unwrap();
        assert_eq!(
            outcome,
            SaveOutcome::Saved,
            "a name alone is enough: {mode:?}"
        );
        until("the new person", &heard, |h| rows(h) == 13);
        // An address alone is enough too.
        running.wait(30, space.begin_new()).unwrap();
        until("the form again", &heard, |h| form_now(h).is_some());
        let mut values = form_now(&heard).unwrap().values;
        values.emails = vec!["alone@example.org".into()];
        let outcome = running
            .wait(30, space.save(values, target, PhotoChangeData::Keep))
            .unwrap();
        assert_eq!(outcome, SaveOutcome::Saved, "{mode:?}");
        until("both", &heard, |h| rows(h) == 14);
        // Neither is refused: nothing to save says so.
        running.wait(30, space.begin_new()).unwrap();
        until("a third form", &heard, |h| form_now(h).is_some());
        let blank = form_now(&heard).unwrap().values;
        let outcome = running
            .wait(30, space.save(blank, target, PhotoChangeData::Keep))
            .unwrap();
        assert_eq!(
            outcome,
            SaveOutcome::Said {
                words: "Enter a name or an email address.".into()
            },
            "{mode:?}"
        );
        running.mail.close();
    }
}

#[test]
fn a_bad_address_is_refused_in_gtks_words() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let (heard, space) = space(&mut running);
        running.wait(30, space.begin_new()).unwrap();
        until("the form", &heard, |h| form_now(h).is_some());
        let form = form_now(&heard).unwrap();
        let target = form.targets[0].account;
        let mut values = form.values.clone();
        values.name = "Bad Address".into();
        values.emails = vec!["not an address".into()];
        let outcome = running
            .wait(30, space.save(values, target, PhotoChangeData::Keep))
            .unwrap();
        assert_eq!(
            outcome,
            SaveOutcome::Said {
                words: "Enter a valid email address.".into()
            },
            "{mode:?}"
        );
        assert_eq!(rows(&heard), 12, "nothing was written");
        running.mail.close();
    }
}

#[test]
fn an_account_turned_off_refuses() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let (heard, space) = space(&mut running);
        running.wait(30, space.begin_new()).unwrap();
        until("the form", &heard, |h| form_now(h).is_some());
        let mut values = form_now(&heard).unwrap().values;
        values.name = "Nobody Home".into();
        // No account of this number keeps contacts.
        let outcome = running
            .wait(30, space.save(values, 9999, PhotoChangeData::Keep))
            .unwrap();
        assert_eq!(
            outcome,
            SaveOutcome::Said {
                words: "Turn contacts on for an account first.".into()
            },
            "{mode:?}"
        );
        running.mail.close();
    }
}

#[test]
fn a_photo_replaces_and_removes() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let (heard, space) = space(&mut running);
        let form = open_form_of(&mut running, &heard, &space, "Priya");
        assert!(!form.has_photo);
        let target = form.editing.as_ref().unwrap().account;
        let outcome = running
            .wait(
                30,
                space.save(
                    form.values.clone(),
                    target,
                    PhotoChangeData::Replace {
                        png: PIXEL.to_vec(),
                    },
                ),
            )
            .unwrap();
        assert_eq!(outcome, SaveOutcome::Saved, "{mode:?}");
        until("a face with a photo", &heard, |h| {
            person_now(h).is_some_and(|p| p.face.file.is_some())
        });
        let file = person_now(&heard).unwrap().face.file.unwrap();
        assert!(std::path::Path::new(&file).is_file(), "{file}");
        // The form now says it has a photo, and Remove takes it away.
        let page = person_now(&heard).unwrap();
        running.wait(30, space.edit(page.actions.edit)).unwrap();
        until("the form with a photo", &heard, |h| {
            form_now(h).is_some_and(|f| f.has_photo)
        });
        let outcome = running
            .wait(
                30,
                space.save(form.values.clone(), target, PhotoChangeData::Remove),
            )
            .unwrap();
        assert_eq!(outcome, SaveOutcome::Saved, "{mode:?}");
        until("the face without", &heard, |h| {
            person_now(h).is_some_and(|p| p.face.file.is_none())
        });
        running.mail.close();
    }
}

#[test]
fn a_photo_over_the_limit_is_refused() {
    let _demo = demo_lock();
    let running = Running::open(BOTH[0]);
    let mail = &running.mail;
    assert!(mail.photo_readable(1024, 768, 200_000));
    assert!(!mail.photo_readable(0, 768, 100), "an empty picture");
    assert!(!mail.photo_readable(8000, 8000, 100), "64 million pixels");
    assert!(
        !mail.photo_readable(100, 100, 17 * 1024 * 1024),
        "17 MiB of file"
    );
    running.mail.close();
}

#[test]
fn leaving_a_dirty_form_asks_and_discarding_leaves() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let (heard, space) = space(&mut running);
        open_form_of(&mut running, &heard, &space, "Priya");
        // A clean form leaves without asking.
        running.wait(30, space.show_list("vips".into())).unwrap();
        until("the VIPs", &heard, |h| {
            h.last_list().is_some_and(|l| l.list_id == "vips")
        });
        assert!(heard.questions.lock().unwrap().is_empty(), "{mode:?}");
        // A form that holds typing asks first.
        running.wait(30, space.show_list("all".into())).unwrap();
        until("all", &heard, all_listed);
        open_form_of(&mut running, &heard, &space, "Priya");
        running.wait(30, space.form_changed(true)).unwrap();
        running.wait(30, space.show_list("vips".into())).unwrap();
        until("the question", &heard, |h| {
            !h.questions.lock().unwrap().is_empty()
        });
        let question = heard.questions.lock().unwrap()[0].clone();
        assert_eq!(question.heading, "Discard Contact Changes?");
        assert_eq!(
            heard.last_list().unwrap().list_id,
            "all",
            "it has not moved"
        );
        // Keep editing stays.
        running.wait(30, space.left(false)).unwrap();
        assert!(form_now(&heard).is_some(), "{mode:?}");
        // Discard leaves.
        running.wait(30, space.show_list("vips".into())).unwrap();
        until("the question again", &heard, |h| {
            h.questions.lock().unwrap().len() == 2
        });
        running.wait(30, space.left(true)).unwrap();
        until("the VIPs list", &heard, |h| {
            h.last_list().is_some_and(|l| l.list_id == "vips")
        });
        running.mail.close();
    }
}

#[test]
fn choosing_another_account_asks_when_dirty() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let (heard, space) = space(&mut running);
        let form = open_form_of(&mut running, &heard, &space, "Priya");
        let here = form.editing.clone().unwrap();
        let other = form
            .others
            .iter()
            .find(|k| **k != here)
            .cloned()
            .expect("another account holds Priya");
        // Clean: the form moves at once.
        running.wait(30, space.edit(Some(other.clone()))).unwrap();
        until("the other form", &heard, |h| {
            form_now(h).is_some_and(|f| f.editing.as_ref() == Some(&other))
        });
        assert!(heard.questions.lock().unwrap().is_empty());
        // Dirty: it asks, and Discard moves.
        running.wait(30, space.form_changed(true)).unwrap();
        running.wait(30, space.edit(Some(here.clone()))).unwrap();
        until("the question", &heard, |h| {
            !h.questions.lock().unwrap().is_empty()
        });
        assert_eq!(form_now(&heard).unwrap().editing.as_ref(), Some(&other));
        running.wait(30, space.left(true)).unwrap();
        until("back to the first", &heard, |h| {
            form_now(h).is_some_and(|f| f.editing.as_ref() == Some(&here))
        });
        running.mail.close();
    }
}

#[test]
fn the_square_is_rusts_not_swifts() {
    let _demo = demo_lock();
    let running = Running::open(BOTH[0]);
    // A 1000 by 500 picture at zoom 2 keeps a 250 pixel square, centered.
    let square = running.mail.photo_square(1000, 500, 2.0, 0.5, 0.5);
    assert_eq!(square.side, 250.0);
    assert_eq!((square.left, square.top), (375.0, 125.0));
    assert_eq!(square.face, 256);
    let corner = running.mail.photo_square(1000, 500, 1.0, 0.0, 1.0);
    assert_eq!((corner.left, corner.top, corner.side), (0.0, 0.0, 500.0));
    running.mail.close();
}

#[test]
fn closing_the_contacts_drops_a_save_answer_and_keeps_what_was_written() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let (reached, reaching) = async_channel::unbounded();
        let (let_go, release) = async_channel::bounded::<()>(1);
        let gate = Arc::new(Gate {
            only: "write",
            reached,
            release,
        });
        let mail = Arc::clone(&running.mail);
        let space = running
            .wait(
                30,
                mail.open_contacts_holding(Arc::clone(&heard) as Arc<dyn ContactsSink>, gate),
            )
            .unwrap();
        until("the list", &heard, |h| rows(h) == 12);
        running.wait(30, space.begin_new()).unwrap();
        until("the form", &heard, |h| form_now(h).is_some());
        let form = form_now(&heard).unwrap();
        let target = form.targets[0].account;
        let mut values = form.values.clone();
        values.name = "Late Save".into();
        let saving = Arc::clone(&space);
        std::thread::spawn(move || {
            let _ = futures::executor::block_on(saving.save(values, target, PhotoChangeData::Keep));
        });
        running.wait(30, async { reaching.recv().await }).unwrap();
        space.close();
        std::thread::sleep(std::time::Duration::from_millis(300));
        let (lists, pages, lanes) = (
            heard.lists.lock().unwrap().len(),
            heard.pages.lock().unwrap().len(),
            heard.lanes.lock().unwrap().len(),
        );
        let_go.close();
        std::thread::sleep(std::time::Duration::from_millis(1000));
        assert_eq!(
            heard.lists.lock().unwrap().len(),
            lists,
            "{mode:?}: no list"
        );
        assert_eq!(
            heard.pages.lock().unwrap().len(),
            pages,
            "{mode:?}: no page"
        );
        assert_eq!(
            heard.lanes.lock().unwrap().len(),
            lanes,
            "{mode:?}: no lane"
        );
        let again = Arc::new(Heard::default());
        let _second = open_contacts(&mut running, &again);
        until("the second space", &again, all_listed);
        assert_eq!(rows(&again), 13, "{mode:?}: the contact was written");
        running.mail.close();
    }
}

#[test]
fn the_form_offers_to_delete_the_contact_it_edits_and_only_that_one() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let (heard, space) = space(&mut running);
        running.wait(30, space.begin_new()).unwrap();
        until("the new form", &heard, |h| form_now(h).is_some());
        assert_eq!(
            form_now(&heard).unwrap().delete,
            None,
            "{mode:?}: nothing to delete"
        );
        let form = open_form_of(&mut running, &heard, &space, "Priya");
        let line = form.delete.clone().expect("a saved contact can be deleted");
        assert!(line.starts_with("Delete Priya Raman from "), "{line}");
        // The form deletes the contact it edits, not the one the row shows.
        let other = form
            .others
            .iter()
            .find(|k| Some(*k) != form.editing.as_ref())
            .cloned()
            .expect("another account holds Priya");
        running.wait(30, space.edit(Some(other.clone()))).unwrap();
        until("the other form", &heard, |h| {
            form_now(h).is_some_and(|f| f.editing.as_ref() == Some(&other))
        });
        running.wait(30, space.delete_contact(other)).unwrap();
        until("the lane", &heard, |h| {
            lane_now(h).is_some_and(|l| l.words.contains("still has this person"))
        });
        assert_eq!(
            rows(&heard),
            12,
            "{mode:?}: the person stays in the other accounts"
        );
        running.mail.close();
    }
}

#[test]
fn saving_a_new_contact_needs_a_name_or_an_address_and_an_account() {
    let _demo = demo_lock();
    let running = Running::open(BOTH[0]);
    let mail = &running.mail;
    let mut values = ContactValuesData {
        name: String::new(),
        organization: String::new(),
        emails: vec![String::new()],
        phones: Vec::new(),
        birthday: String::new(),
        notes: String::new(),
        addresses: Vec::new(),
        urls: Vec::new(),
        groups: Vec::new(),
        dates: Vec::new(),
        custom: Vec::new(),
    };
    assert!(!mail.contact_can_save_new(values.clone(), true));
    values.name = "  Nina ".into();
    assert!(mail.contact_can_save_new(values.clone(), true));
    assert!(
        !mail.contact_can_save_new(values.clone(), false),
        "no account keeps contacts"
    );
    values.name.clear();
    values.emails = vec!["nina@example.org".into()];
    assert!(mail.contact_can_save_new(values, true));
    running.mail.close();
}

// The card behind a sender's name.

fn sender_card(
    running: &mut Running,
    email: &str,
    name: Option<&str>,
) -> mailrs_ffi::SenderCardData {
    let mail = Arc::clone(&running.mail);
    let (email, name) = (email.to_string(), name.map(str::to_string));
    running
        .wait(30, async move { mail.sender_card(email, name).await })
        .unwrap()
}

#[test]
fn the_card_of_a_demo_contact_has_organization_and_phone() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let card = sender_card(&mut running, "priya.shah@gmail.example", None).contact;
        assert_eq!(card.name, "Priya Raman", "{mode:?}");
        assert_eq!(
            card.email, "priya@fernwood.example",
            "the first address is the one to write to"
        );
        assert_eq!(card.organization.as_deref(), Some("Fernwood"));
        assert_eq!(card.phone.as_deref(), Some("+351 910 000 000"));
        let subs: Vec<(&str, &str)> = card
            .addresses
            .iter()
            .map(|a| (a.address.as_str(), a.sub.as_str()))
            .collect();
        assert_eq!(
            subs,
            [
                ("priya@fernwood.example", "Email"),
                ("priya.shah@gmail.example", "Other email")
            ]
        );
        assert!(card.found.is_some(), "{mode:?}: a contact holds her");
        assert_eq!(card.vip.title, "Add to VIPs");
        assert_eq!(card.all_mail, "from:priya.shah@gmail.example");
        running.mail.close();
    }
}

#[test]
fn the_card_of_a_stranger_has_only_the_address() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let card = sender_card(&mut running, "zoe@nowhere.example", Some("Zoe Lin")).contact;
        assert_eq!(card.name, "Zoe Lin", "{mode:?}: the header's name");
        assert_eq!(card.addresses.len(), 1);
        assert_eq!(card.addresses[0].sub, "Email");
        assert!(card.organization.is_none() && card.phone.is_none() && card.found.is_none());
        assert_eq!(card.face.initials, "ZL");
        // Without a name the address stands in.
        let bare = sender_card(&mut running, "zoe@nowhere.example", None).contact;
        assert_eq!(bare.name, "zoe@nowhere.example", "{mode:?}");
        running.mail.close();
    }
}

#[test]
fn show_in_contacts_opens_the_person() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let (heard, space) = space(&mut running);
        running.wait(30, space.show_list("vips".into())).unwrap();
        until("the VIPs", &heard, |h| {
            h.last_list().is_some_and(|l| l.list_id == "vips")
        });
        let shown = running
            .wait(30, space.show_contact("PRIYA.SHAH@gmail.example".into()))
            .unwrap();
        assert!(shown, "{mode:?}: someone holds that address");
        until("the whole list with Priya", &heard, |h| {
            h.last_list()
                .is_some_and(|l| l.list_id == "all" && l.selected.is_some())
        });
        let wanted = row_named(&heard, "Priya").id;
        assert_eq!(heard.last_list().unwrap().selected, Some(wanted));
        until("her page", &heard, |h| {
            person_now(h).is_some_and(|p| p.name == "Priya Raman")
        });
        running.mail.close();
    }
}

#[test]
fn show_in_contacts_for_a_stranger_does_nothing() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let (heard, space) = space(&mut running);
        running.wait(30, space.show_list("vips".into())).unwrap();
        until("the VIPs", &heard, |h| {
            h.last_list().is_some_and(|l| l.list_id == "vips")
        });
        let lists = heard.lists.lock().unwrap().len();
        let shown = running
            .wait(30, space.show_contact("zoe@nowhere.example".into()))
            .unwrap();
        assert!(!shown, "{mode:?}");
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert_eq!(
            heard.lists.lock().unwrap().len(),
            lists,
            "nothing was drawn"
        );
        assert_eq!(heard.last_list().unwrap().list_id, "vips");
        running.mail.close();
    }
}

// The menu items and keys.

fn commands(running: &mut Running, marked: u32) -> Vec<mailrs_ffi::ContactsCommandData> {
    running.mail.contacts_commands(marked)
}

fn command_of(
    all: &[mailrs_ffi::ContactsCommandData],
    kind: mailrs_ffi::ContactsCommandKind,
) -> mailrs_ffi::ContactsCommandData {
    all.iter().find(|c| c.kind == kind).unwrap().clone()
}

fn press(characters: &str, command: bool) -> mailrs_ffi::KeyPressData {
    mailrs_ffi::KeyPressData {
        key_code: 0,
        characters: characters.into(),
        command,
        shift: false,
        option: false,
        control: false,
    }
}

/// Puts Contacts on screen and opens its space on the demo.
fn contacts_showing(running: &mut Running) -> (Arc<Heard>, Arc<ContactsHandle>) {
    started_switch(running);
    assert_eq!(
        show(running, SpaceKind::Contacts).shown,
        SpaceKind::Contacts
    );
    space(running)
}

fn back_to_mail(running: &mut Running) {
    show(running, SpaceKind::Mail);
}

#[test]
fn contacts_commands_are_off_while_mail_shows() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        started_switch(&mut running);
        assert_eq!(show(&mut running, SpaceKind::Mail).shown, SpaceKind::Mail);
        let all = commands(&mut running, 2);
        assert_eq!(all.len(), 7, "{mode:?}");
        assert!(all.iter().all(|c| !c.enabled), "{mode:?}: {all:?}");
        assert!(
            running
                .mail
                .contacts_key(press("/", false), false, 0)
                .is_none(),
            "{mode:?}: the slash is the mail's"
        );
        running.mail.close();
    }
}

#[test]
fn new_contact_is_on_while_contacts_shows() {
    use mailrs_ffi::ContactsCommandKind as K;
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let (_heard, space) = contacts_showing(&mut running);
        let all = commands(&mut running, 0);
        let new = command_of(&all, K::NewContact);
        assert!(new.enabled, "{mode:?}");
        assert_eq!(new.title, "New Contact");
        let chord = new.key.expect("a chord");
        assert!(chord.command && chord.key == "n");
        assert!(command_of(&all, K::Find).enabled);
        drop(space);
        back_to_mail(&mut running);
        running.mail.close();
    }
}

#[test]
fn edit_card_is_off_with_no_selection_or_a_read_only_person() {
    use mailrs_ffi::ContactsCommandKind as K;
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let (heard, space) = contacts_showing(&mut running);
        // Nothing is selected yet, or a person is: wait for the first draw.
        running.wait(30, space.select(None)).unwrap();
        until("no page", &heard, |h| {
            matches!(
                h.pages.lock().unwrap().last(),
                Some(ContactPageData::Empty { .. })
            )
        });
        let all = commands(&mut running, 0);
        assert!(
            !command_of(&all, K::EditCard).enabled,
            "{mode:?}: nobody is selected"
        );
        assert!(!command_of(&all, K::Delete).enabled);
        // A person whose card can be edited turns it on.
        let page = show_person(&mut running, &heard, &space, "Priya");
        assert!(page.actions.edit.is_some());
        let all = commands(&mut running, 0);
        assert!(command_of(&all, K::EditCard).enabled, "{mode:?}");
        assert!(command_of(&all, K::NewMessage).enabled);
        assert!(command_of(&all, K::Delete).enabled);
        // Rows picked together can be deleted even with nobody on screen.
        running.wait(30, space.select(None)).unwrap();
        until("no page again", &heard, |h| {
            matches!(
                h.pages.lock().unwrap().last(),
                Some(ContactPageData::Empty { .. })
            )
        });
        assert!(command_of(&commands(&mut running, 2), K::Delete).enabled);
        // The form takes the person commands away.
        let page = show_person(&mut running, &heard, &space, "Priya");
        running.wait(30, space.edit(page.actions.edit)).unwrap();
        until("the form", &heard, |h| form_now(h).is_some());
        let all = commands(&mut running, 0);
        assert!(!command_of(&all, K::EditCard).enabled, "{mode:?}");
        assert!(command_of(&all, K::NewContact).enabled);
        drop(space);
        back_to_mail(&mut running);
        running.mail.close();
    }
}

#[test]
fn the_vip_command_reads_add_or_remove() {
    use mailrs_ffi::ContactsCommandKind as K;
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let (heard, space) = contacts_showing(&mut running);
        let page = show_person(&mut running, &heard, &space, "Priya");
        let was = page.actions.vip.on;
        let title = command_of(&commands(&mut running, 0), K::ToggleVip).title;
        assert_eq!(
            title,
            if was {
                "Remove from VIPs"
            } else {
                "Add to VIPs"
            },
            "{mode:?}"
        );
        // Rust carries the command out, and the title turns over.
        assert!(running.wait(30, space.command(K::ToggleVip)).unwrap());
        until("the page again", &heard, |h| {
            person_now(h).is_some_and(|p| p.actions.vip.on != was)
        });
        let title = command_of(&commands(&mut running, 0), K::ToggleVip).title;
        assert_eq!(
            title,
            if was {
                "Add to VIPs"
            } else {
                "Remove from VIPs"
            },
            "{mode:?}"
        );
        drop(space);
        back_to_mail(&mut running);
        running.mail.close();
    }
}

#[test]
fn a_setting_turned_in_preferences_redraws_an_open_contacts() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        contacts_on(&mut running);
        let (heard, _space) = contacts_showing(&mut running);
        let account = account_of(&heard, "dana@fastmail.example");
        let before = (
            heard.sidebars.lock().unwrap().len(),
            heard.lists.lock().unwrap().len(),
        );
        let mail = Arc::clone(&running.mail);
        let settings = running.wait(30, mail.open_settings()).unwrap();
        let s = Arc::clone(&settings);
        running
            .wait(30, async move { s.set_contacts(account, false).await })
            .unwrap();
        // The open Contacts read the book again and drew itself again.
        until("the sidebar and the list again", &heard, |h| {
            h.sidebars.lock().unwrap().len() > before.0 && h.lists.lock().unwrap().len() > before.1
        });
        settings.close();
        back_to_mail(&mut running);
        running.mail.close();
    }
}

#[test]
fn the_slash_key_and_command_f_focus_the_search() {
    use mailrs_ffi::ContactsKeyKind as K;
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let (_heard, space) = contacts_showing(&mut running);
        let key = |chars: &str, command: bool, typing: bool| {
            running.mail.contacts_key(press(chars, command), typing, 0)
        };
        assert_eq!(key("/", false, false), Some(K::FocusSearch), "{mode:?}");
        assert_eq!(
            key("/", false, true),
            None,
            "a slash typed in a field is text"
        );
        assert_eq!(
            key("f", true, true),
            Some(K::FocusSearch),
            "Command-F works from the field"
        );
        assert_eq!(key("x", false, false), None);
        drop(space);
        back_to_mail(&mut running);
        running.mail.close();
    }
}

#[test]
fn c_asks_for_a_new_message_only_on_a_person() {
    use mailrs_ffi::ContactsKeyKind as K;
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let (heard, space) = contacts_showing(&mut running);
        running.wait(30, space.select(None)).unwrap();
        until("no page", &heard, |h| {
            matches!(
                h.pages.lock().unwrap().last(),
                Some(ContactPageData::Empty { .. })
            )
        });
        assert_eq!(
            running.mail.contacts_key(press("c", false), false, 0),
            None,
            "{mode:?}"
        );
        show_person(&mut running, &heard, &space, "Priya");
        assert_eq!(
            running.mail.contacts_key(press("c", false), false, 0),
            Some(K::NewMessage),
            "{mode:?}"
        );
        assert_eq!(
            running.mail.contacts_key(press("c", false), true, 0),
            None,
            "typing is typing"
        );
        drop(space);
        back_to_mail(&mut running);
        running.mail.close();
    }
}

#[test]
fn a_contacts_command_pressed_with_the_form_open_asks_first() {
    use mailrs_ffi::ContactsCommandKind as K;
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let (heard, space) = contacts_showing(&mut running);
        open_form_of(&mut running, &heard, &space, "Priya");
        // A form with nothing typed gives way at once.
        assert!(running.wait(30, space.command(K::NewContact)).unwrap());
        until("a blank form", &heard, |h| {
            form_now(h).is_some_and(|f| f.new)
        });
        assert!(heard.questions.lock().unwrap().is_empty(), "{mode:?}");
        // Typing in it makes the next command ask first, and nothing moves.
        running.wait(30, space.form_changed(true)).unwrap();
        assert!(running.wait(30, space.command(K::NewContact)).unwrap());
        until("the question", &heard, |h| {
            !h.questions.lock().unwrap().is_empty()
        });
        assert_eq!(
            heard.questions.lock().unwrap()[0].heading,
            "Discard Contact Changes?",
            "{mode:?}"
        );
        // A command the page does not allow is not taken.
        assert!(!running.wait(30, space.command(K::EditCard)).unwrap());
        drop(space);
        back_to_mail(&mut running);
        running.mail.close();
    }
}

// The banner and the permission question.

#[test]
fn the_api_off_banner_has_rusts_words_and_a_google_account_gets_the_permission_question() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let words = running.mail.contacts_banner_words();
        assert_eq!(
            words.title, "Turn on Contacts for your Google project",
            "{mode:?}"
        );
        assert_eq!(words.open, "Open Google Cloud");
        assert_eq!(words.again, "Try Again");
        let mail = Arc::clone(&running.mail);
        let gmail = running.wait(30, mail.accounts()).unwrap()[0].id;
        let mail = Arc::clone(&running.mail);
        let ask = running
            .wait(30, async move { mail.contacts_permission_ask(gmail).await })
            .unwrap()
            .expect("the demo's Gmail account is known");
        assert_eq!(ask.account, gmail);
        assert!(
            ask.heading.to_lowercase().contains("contacts"),
            "{mode:?}: {}",
            ask.heading
        );
        let mail = Arc::clone(&running.mail);
        assert!(
            running
                .wait(30, async move { mail.contacts_permission_ask(9999).await })
                .unwrap()
                .is_none()
        );
        running.mail.close();
    }
}
