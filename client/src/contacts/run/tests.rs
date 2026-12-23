use std::rc::Rc;

use mailrs_store::address_book::MailWith;

use super::fake::{Drawn, run_of, stored};
use super::*;

const PEOPLE: [(AccountId, &str, &str); 3] = [
    (1, "Ada Lovelace", "ada@x.example"),
    (1, "Priya Raman", "priya@x.example"),
    (2, "Zed Zimmer", "zed@x.example"),
];

fn name_of(page: &PageData) -> &str {
    match page {
        PageData::View(p) => &p.name,
        other => panic!("not a person: {other:?}"),
    }
}

fn row_named(list: &ListData, name: &str) -> String {
    list.rows
        .iter()
        .find(|r| r.name == name)
        .unwrap_or_else(|| panic!("no row named {name}"))
        .id
        .clone()
}

#[tokio::test]
async fn opening_loads_then_draws_the_sidebar_list_and_first_person() {
    let (run, port, desk) = run_of(vec![Ok(stored(&PEOPLE))]);
    run.reload().await;
    assert_eq!(port.count("load"), 1);
    let drawn = desk.drawn.borrow().clone();
    assert!(matches!(drawn[0], Drawn::Banner(None)));
    assert!(matches!(drawn[1], Drawn::Sidebar(_)));
    let list = desk.last_list();
    assert_eq!(list.list_id, "all");
    let names: Vec<&str> = list.rows.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names, ["Ada Lovelace", "Priya Raman", "Zed Zimmer"]);
    assert_eq!(list.selected.as_deref(), Some(list.rows[0].id.as_str()));
    assert_eq!(name_of(&desk.last_page()), "Ada Lovelace");
}

#[tokio::test]
async fn a_search_filters_without_reading_again() {
    let (run, port, desk) = run_of(vec![Ok(stored(&PEOPLE))]);
    run.reload().await;
    run.search("priya").await;
    assert_eq!(port.count("load"), 1);
    let list = desk.last_list();
    assert_eq!(list.rows.len(), 1);
    assert_eq!(list.query, "priya");
    assert_eq!(list.selected.as_deref(), Some(list.rows[0].id.as_str()));
    assert_eq!(name_of(&desk.last_page()), "Priya Raman");
}

#[tokio::test]
async fn choosing_a_list_clears_the_search_and_the_selection() {
    let (run, _port, desk) = run_of(vec![Ok(stored(&PEOPLE))]);
    run.reload().await;
    run.search("ada").await;
    let left = run.show_list(List::Account(2)).await;
    assert_eq!(left, Leave::Now);
    let list = desk.last_list();
    assert_eq!(list.query, "");
    assert_eq!(list.rows.len(), 1);
    assert_eq!(list.selected.as_deref(), Some(list.rows[0].id.as_str()));
    assert_eq!(name_of(&desk.last_page()), "Zed Zimmer");
}

#[tokio::test]
async fn a_late_load_for_another_generation_is_dropped() {
    let stale = stored(&[(1, "Stale Person", "stale@x.example")]);
    let (run, port, desk) = run_of(vec![Ok(stale), Ok(stored(&PEOPLE))]);
    let gate = port.hold_load();
    let first = run.reload();
    let second = async {
        run.reload().await;
        gate.notify_one();
    };
    tokio::join!(first, second);
    assert!(
        desk.lists()
            .iter()
            .all(|l| l.rows.iter().all(|r| r.name != "Stale Person"))
    );
    assert_eq!(run.with(|s| s.data.contacts.len()), 3);
    assert_eq!(desk.last_list().rows.len(), 3);
}

#[tokio::test]
async fn a_late_page_read_for_a_row_since_left_is_dropped() {
    let (run, port, desk) = run_of(vec![Ok(stored(&PEOPLE))]);
    run.reload().await;
    let list = desk.last_list();
    let (priya, zed) = (
        row_named(&list, "Priya Raman"),
        row_named(&list, "Zed Zimmer"),
    );
    let gate = port.hold_mail();
    let first = run.select(Some(priya.clone()));
    let second = async {
        run.select(Some(zed.clone())).await;
        gate.notify_one();
    };
    tokio::join!(first, second);
    assert_eq!(name_of(&desk.last_page()), "Zed Zimmer");
    assert!(!run.with(|s| s.mail.contains_key(&priya)));
    // Nothing was drawn for Priya with her mail in.
    assert!(desk.pages().iter().all(|p| match p {
        PageData::View(p) => p.name != "Priya Raman" || p.mail_pending,
        _ => true,
    }));
}

#[tokio::test]
async fn the_mail_and_key_lines_arrive_after_the_page_and_redraw_it() {
    let (run, port, desk) = run_of(vec![Ok(stored(&PEOPLE))]);
    port.mail.borrow_mut().insert(
        "ada@x.example".into(),
        MailWith {
            last: Some((1, "t1".into(), "Lunch?".into(), 0)),
            conversations: 1,
            ..MailWith::default()
        },
    );
    run.reload().await;
    let pages: Vec<PersonPage> = desk
        .pages()
        .into_iter()
        .filter_map(|p| match p {
            PageData::View(p) => Some(*p),
            _ => None,
        })
        .collect();
    assert_eq!(pages.len(), 3);
    assert!(pages[0].mail_pending && pages[0].key_pending);
    assert!(!pages[1].mail_pending && pages[1].key_pending);
    assert!(!pages[2].mail_pending && !pages[2].key_pending);
    assert!(pages[2].sections.iter().any(|s| s.title == "Mail"));
    assert_eq!((port.count("mail"), port.count("key")), (1, 1));
}

#[tokio::test]
async fn leaving_a_dirty_form_asks_and_a_clean_one_does_not() {
    let (run, _port, desk) = run_of(vec![Ok(stored(&PEOPLE))]);
    run.reload().await;
    assert_eq!(run.begin_new().await, Leave::Now);
    assert!(matches!(desk.last_page(), PageData::Form(_)));
    // Nothing typed: moving on needs no question.
    assert_eq!(run.show_list(List::Vips).await, Leave::Now);
    assert_eq!(run.with(|s| s.list.clone()), List::Vips);

    run.begin_new().await;
    run.form_changed(true);
    let Leave::Ask(question) = run.show_list(List::All).await else {
        panic!("a dirty form asks");
    };
    assert_eq!(question.heading, "Discard Contact Changes?");
    assert_eq!(question.keep, "Keep Editing");
    assert_eq!(run.with(|s| s.list.clone()), List::Vips);
    run.left(true).await;
    assert_eq!(run.with(|s| s.list.clone()), List::All);
    assert_eq!(run.with(|s| s.pane.clone()), Pane::View);
    assert!(!run.with(|s| s.form_dirty));
}

#[tokio::test]
async fn keeping_the_form_puts_the_selection_back() {
    let (run, _port, desk) = run_of(vec![Ok(stored(&PEOPLE))]);
    run.reload().await;
    let list = desk.last_list();
    let (priya, zed) = (
        row_named(&list, "Priya Raman"),
        row_named(&list, "Zed Zimmer"),
    );
    run.select(Some(priya.clone())).await;
    assert_eq!(run.begin_edit(None).await, Leave::Now);
    let PageData::Form(open) = desk.last_page() else {
        panic!("the form opens");
    };
    assert_eq!(open.values.name, "Priya Raman");
    run.form_changed(true);
    assert!(matches!(run.select(Some(zed)).await, Leave::Ask(_)));
    run.left(false).await;
    assert_eq!(desk.last_list().selected.as_deref(), Some(priya.as_str()));
    assert!(matches!(run.with(|s| s.pane.clone()), Pane::Edit(_)));
}

#[tokio::test]
async fn a_reload_under_an_open_form_leaves_the_form_alone() {
    let (run, _port, desk) = run_of(vec![Ok(stored(&PEOPLE)), Ok(stored(&PEOPLE))]);
    run.reload().await;
    run.begin_new().await;
    let pages = desk.pages().len();
    run.reload().await;
    assert_eq!(desk.pages().len(), pages);
    assert_eq!(run.with(|s| s.pane.clone()), Pane::New);
}

#[tokio::test]
async fn a_load_that_fails_says_could_not_load_contacts() {
    let (run, _port, desk) = run_of(vec![Err("disk full".into())]);
    run.reload().await;
    assert_eq!(
        *desk.drawn.borrow(),
        [Drawn::Lane(Some(Lane {
            words: "Could not load contacts: disk full".into(),
            undo: false,
            token: 1,
            seconds: 10,
        }))]
    );
}

#[tokio::test]
async fn a_closed_run_draws_nothing_more() {
    let (run, port, desk) = run_of(vec![Ok(stored(&PEOPLE))]);
    let gate = port.hold_load();
    let first = run.reload();
    let closing = async {
        run.close();
        gate.notify_one();
    };
    tokio::join!(first, closing);
    assert!(desk.drawn.borrow().is_empty());
}

#[tokio::test]
async fn a_banner_shows_while_the_service_is_off() {
    let (run, port, desk) = run_of(vec![Ok(stored(&PEOPLE))]);
    *port.off.borrow_mut() = Some(ApiOff {
        service: "People API".into(),
        enable_url: "https://example.test/enable".into(),
    });
    run.reload().await;
    assert!(
        desk.drawn
            .borrow()
            .iter()
            .any(|d| matches!(d, Drawn::Banner(Some(b)) if b.service == "People API"))
    );
}

#[tokio::test]
async fn picking_rows_counts_them_and_forgets_rows_that_went() {
    let (run, _port, desk) = run_of(vec![Ok(stored(&PEOPLE))]);
    run.reload().await;
    let list = desk.last_list();
    let (ada, zed) = (
        row_named(&list, "Ada Lovelace"),
        row_named(&list, "Zed Zimmer"),
    );
    run.pick(Some(vec![ada.clone(), zed, "gone".into()]));
    let picked = desk.last_list();
    assert_eq!(picked.picked, Some(2));
    assert!(picked.rows.iter().find(|r| r.id == ada).unwrap().checked);
    run.pick(None);
    assert_eq!(desk.last_list().picked, None);
}

#[tokio::test]
async fn a_search_that_matches_nobody_leaves_only_the_list() {
    let (run, _port, desk) = run_of(vec![Ok(stored(&PEOPLE))]);
    run.reload().await;
    run.search("zzz").await;
    assert!(desk.last_list().rows.is_empty());
    // With words typed the page column stays, so the field keeps its place.
    assert_eq!(desk.last_page(), PageData::Empty { list_only: false });
    run.search("").await;
    assert_eq!(name_of(&desk.last_page()), "Ada Lovelace");
}

// The writing side.

use super::fake::{FakeDesk, FakePort, FakeRun};
use crate::contacts::form::{PhotoChange, Values};
use mailrs_store::address_book::{self, Contact};
use mailrs_store::contacts::Correspondent;

fn over(people: &[(AccountId, &str, &str)]) -> (FakeRun, Rc<FakePort>, Rc<FakeDesk>) {
    let port = FakePort::over_store(people);
    let desk = FakeDesk::new();
    (ContactsRun::new(port.clone(), desk.clone()), port, desk)
}

fn key_of(run: &FakeRun, name: &str) -> ContactKey {
    run.with(|s| {
        let c = s
            .data
            .contacts
            .iter()
            .find(|c| c.name.as_deref() == Some(name))
            .unwrap_or_else(|| panic!("no contact {name}"));
        (c.account_id, c.resource.clone())
    })
}

fn stored_names(port: &FakePort) -> Vec<String> {
    let mut names: Vec<String> = port
        .store
        .stored()
        .into_iter()
        .filter_map(|c| c.name)
        .collect();
    names.sort();
    names
}

fn count(desk: &FakeDesk, what: fn(&Drawn) -> bool) -> usize {
    desk.count(what)
}

fn changed(d: &Drawn) -> bool {
    matches!(d, Drawn::ContactsChanged)
}

fn birthdays(d: &Drawn) -> bool {
    matches!(d, Drawn::Birthdays)
}

#[tokio::test]
async fn deleting_says_what_went_and_undo_puts_it_back() {
    let (run, port, desk) = over(&PEOPLE);
    run.reload().await;
    let priya = key_of(&run, "Priya Raman");
    run.delete(vec![priya]).await;
    assert_eq!(
        stored_names(&port).len(),
        3,
        "the account keeps it until Undo has had its time"
    );
    let lane = desk.lane_now().expect("the lane says it");
    assert_eq!(lane.words, "Deleted Priya Raman from Work.");
    assert!(lane.undo);
    assert_eq!(desk.last_list().rows.len(), 2);
    run.undo().await;
    assert_eq!(
        stored_names(&port),
        ["Ada Lovelace", "Priya Raman", "Zed Zimmer"]
    );
    assert_eq!(desk.last_list().rows.len(), 3);
    assert_eq!(desk.lane_now(), None);
}

#[tokio::test]
async fn showing_a_contact_opens_the_person_in_all_and_a_stranger_does_nothing() {
    let (run, _port, desk) = over(&PEOPLE);
    run.reload().await;
    run.show_list(List::Vips).await;
    assert_eq!(desk.last_list().list_id, "vips");
    assert!(
        run.show_contact("PRIYA@x.example").await.found,
        "any case matches"
    );
    let list = desk.last_list();
    assert_eq!(list.list_id, "all");
    assert_eq!(name_of(&desk.last_page()), "Priya Raman");
    let selected = list.selected.clone();
    assert!(selected.is_some());
    let none = run.show_contact("nobody@x.example").await;
    assert!(!none.found);
    assert_eq!(desk.last_list().selected, selected, "nothing moved");
}

#[tokio::test]
async fn showing_a_contact_reads_the_book_when_the_space_has_just_opened() {
    let (run, _port, desk) = over(&PEOPLE);
    // No reload yet: the first read is still on its way.
    assert!(run.show_contact("zed@x.example").await.found);
    assert_eq!(name_of(&desk.last_page()), "Zed Zimmer");
}

#[tokio::test]
async fn showing_a_contact_asks_again_when_a_newer_read_overtook_its_own() {
    let (run, port, _desk) = over(&PEOPLE);
    // Its own read waits at gate A; another read starts and waits at gate B,
    // so when A lets go the first read finds a newer one running and is
    // dropped, with the book still empty.
    let gate_a = port.hold_load();
    let showing = run.show_contact("zed@x.example");
    tokio::pin!(showing);
    tokio::select! {
        biased;
        _ = &mut showing => panic!("it finished with nothing read"),
        _ = tokio::task::yield_now() => {}
    }
    let gate_b = port.hold_load();
    let racing = run.reload();
    tokio::pin!(racing);
    tokio::select! {
        biased;
        _ = &mut racing => panic!("the held read finished"),
        _ = tokio::task::yield_now() => {}
    }
    gate_a.notify_one();
    let shown = showing.await;
    gate_b.notify_one();
    racing.await;
    assert!(shown.found, "a read that was dropped is asked for again");
}

#[tokio::test]
async fn deleting_rows_by_id_takes_the_contact_each_row_shows() {
    let (run, port, desk) = over(&PEOPLE);
    run.reload().await;
    let rows: Vec<String> = desk
        .last_list()
        .rows
        .iter()
        .filter(|r| r.name != "Priya Raman")
        .map(|r| r.id.clone())
        .collect();
    assert_eq!(rows.len(), 2);
    run.delete_rows(rows).await;
    assert_eq!(desk.last_list().rows.len(), 1);
    let lane = desk.lane_now().expect("the lane says it");
    assert!(
        lane.words.starts_with("Deleted Ada Lovelace from Work"),
        "{}",
        lane.words
    );
    assert!(lane.undo);
    // Select was never on: no row shows a check.
    assert!(desk.last_list().rows.iter().all(|r| !r.checked));
    run.undo().await;
    assert_eq!(stored_names(&port).len(), 3);
}

#[tokio::test]
async fn a_refused_delete_comes_back_and_the_lane_says_why() {
    let (run, port, desk) = over(&PEOPLE);
    run.reload().await;
    let (ada, priya, zed) = (
        key_of(&run, "Ada Lovelace"),
        key_of(&run, "Priya Raman"),
        key_of(&run, "Zed Zimmer"),
    );
    port.store.refuse.borrow_mut().insert(priya.1.clone());
    run.delete(vec![ada, priya, zed]).await;
    assert!(desk.last_list().rows.is_empty());
    let token = desk.lane_now().unwrap().token;
    run.lane_ended(token).await;
    assert_eq!(stored_names(&port), ["Priya Raman"]);
    let rows = desk.last_list().rows;
    assert_eq!(rows.len(), 1, "the one that stayed is on screen again");
    let lane = desk.lane_now().unwrap();
    assert_eq!(
        lane.words,
        "1 contact could not be deleted: the server said no"
    );
    assert!(!lane.undo);
}

#[tokio::test]
async fn a_new_lane_sends_the_delete_the_old_one_held() {
    let (run, port, desk) = over(&PEOPLE);
    run.reload().await;
    run.delete(vec![key_of(&run, "Ada Lovelace")]).await;
    let first = desk.lane_now().unwrap();
    run.delete(vec![key_of(&run, "Priya Raman")]).await;
    let second = desk.lane_now().unwrap();
    assert_ne!(first.token, second.token);
    assert_eq!(stored_names(&port), ["Priya Raman", "Zed Zimmer"]);
    // The first lane's timer fires late: the second lane stays.
    run.lane_ended(first.token).await;
    assert_eq!(desk.lane_now(), Some(second));
    // Undo takes back the second delete only.
    run.undo().await;
    assert_eq!(stored_names(&port), ["Priya Raman", "Zed Zimmer"]);
    assert_eq!(desk.last_list().rows.len(), 2);
}

#[tokio::test]
async fn the_delete_goes_when_the_lane_ends_after_ten_seconds() {
    let (run, port, desk) = over(&PEOPLE);
    run.reload().await;
    run.delete(vec![key_of(&run, "Ada Lovelace")]).await;
    let lane = desk.lane_now().unwrap();
    assert_eq!(lane.seconds, 10);
    run.lane_ended(lane.token).await;
    assert_eq!(desk.lane_now(), None);
    // Undo is gone with the lane.
    run.undo().await;
    assert_eq!(stored_names(&port), ["Priya Raman", "Zed Zimmer"]);
}

#[tokio::test]
async fn turning_contacts_off_asks_first_and_undo_turns_them_on() {
    let (run, port, desk) = over(&PEOPLE);
    run.reload().await;
    let asking = run.turn_off_question(2);
    assert_eq!(asking.heading, "Turn Off Contacts?");
    assert_eq!(asking.ok, "Turn Off");
    // Asking changes nothing.
    assert!(port.changes.borrow().is_empty());
    run.turn_off(2).await;
    assert_eq!(
        port.changes.borrow()[0],
        Change::AccountContacts {
            email: "b@x.example".into(),
            on: false
        }
    );
    assert_eq!(run.with(|s| s.list.clone()), List::Account(2));
    assert_eq!(
        desk.lane_now().unwrap().words,
        "Contacts are off for Fernwood."
    );
    run.undo().await;
    assert_eq!(
        port.changes.borrow()[1],
        Change::AccountContacts {
            email: "b@x.example".into(),
            on: true
        }
    );
    assert!(
        desk.lane_now()
            .unwrap()
            .words
            .starts_with("Contacts are on for Fernwood.")
    );
}

#[tokio::test]
async fn turning_on_reads_the_book_and_says_it_is_empty_when_it_is() {
    let (run, port, desk) = over(&[(1, "Ada Lovelace", "ada@x.example")]);
    port.settings.borrow_mut().contact_accounts = vec!["a@x.example".into()];
    run.reload().await;
    let loads = port.count("load");
    run.turn_on(2).await;
    assert_eq!(port.count("load"), loads + 1);
    assert_eq!(
        desk.lane_now().unwrap().words,
        "Contacts are on for Fernwood. The book on this computer is empty."
    );
    run.undo().await;
    assert_eq!(
        port.changes.borrow().last().cloned(),
        Some(Change::AccountContacts {
            email: "b@x.example".into(),
            on: false
        })
    );
    assert!(!run.targets().contains(&2));
}

fn same_address() -> [(AccountId, &'static str, &'static str); 2] {
    [
        (1, "Jonas Weber", "jonas@x.example"),
        (1, "J. Weber", "JONAS@x.example"),
    ]
}

#[tokio::test]
async fn merging_deletes_one_and_undo_restores_it() {
    let (run, port, desk) = over(&same_address());
    run.reload().await;
    run.show_list(List::SameAddress).await;
    let id = desk.last_list().rows[0].id.clone();
    run.merge(&id).await;
    assert_eq!(stored_names(&port).len(), 2, "the delete waits for the lane");
    assert_eq!(
        desk.lane_now().unwrap().words,
        "Deleted Jonas Weber from Work. J. Weber is the contact Work keeps."
    );
    run.undo().await;
    assert_eq!(stored_names(&port).len(), 2);
}

#[tokio::test]
async fn a_merge_gives_the_kept_contact_what_only_the_other_holds() {
    let (run, port, desk) = over(&same_address());
    {
        let conn = port.store.conn.lock().unwrap();
        let mut all = address_book::list(&conn).unwrap();
        for c in &mut all {
            match c.name.as_deref() {
                Some("Jonas Weber") => {
                    c.details.birthday = "1990-04-12".into();
                    c.details.notes = "Plays the cello".into();
                }
                _ => c.organization = Some("Fernwood".into()),
            }
        }
        address_book::save(&conn, &all).unwrap();
    }
    run.reload().await;
    run.show_list(List::SameAddress).await;
    let id = desk.last_list().rows[0].id.clone();
    let PageData::Merge(page) = desk.last_page() else {
        panic!("the merge page shows");
    };
    let added = page.added.expect("the page says what moves");
    assert_eq!(added.title, "Added from J. Weber");
    assert_eq!(added.lines, [("Fernwood".into(), "Organization".into())]);
    assert_eq!(page.left_out, None);
    run.merge(&id).await;
    run.lane_ended(desk.lane_now().unwrap().token).await;
    let left = port.store.stored();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].name.as_deref(), Some("Jonas Weber"));
    assert_eq!(left[0].organization.as_deref(), Some("Fernwood"));
    assert_eq!(left[0].details.birthday, "1990-04-12", "its own stays");
}

#[tokio::test]
async fn linking_joins_two_rows_into_one() {
    let (run, port, desk) = over(&[
        (1, "Owen Mercer", "owen.mercer@x.example"),
        (2, "Owen M.", "owen@m.example"),
    ]);
    run.reload().await;
    run.show_list(List::SamePerson).await;
    let id = desk.last_list().rows[0].id.clone();
    run.link(&id).await;
    assert_eq!(run.with(|s| s.list.clone()), List::All);
    let list = desk.last_list();
    assert_eq!(list.rows.len(), 1);
    assert_eq!(list.rows[0].name, "Owen Mercer");
    assert_eq!(
        desk.lane_now().unwrap().words,
        "All contacts now shows one row for Owen Mercer. Nothing was deleted."
    );
    run.undo().await;
    assert_eq!(run.with(|s| s.list.clone()), List::SamePerson);
    assert!(
        address_book::links(&port.store.conn.lock().unwrap())
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn saving_from_mail_adds_the_contact_and_undo_deletes_it() {
    let mut book = stored(&[]);
    book.correspondents = vec![Correspondent {
        name: Some("Nina New".into()),
        email: "nina@new.example".into(),
        score: 1,
        last_seen: 0,
    }];
    let (run, port, desk) = run_of(vec![Ok(book)]);
    run.reload().await;
    run.show_list(List::FromMail).await;
    let id = desk.last_list().rows[0].id.clone();
    run.save_from_mail(&id, 1).await;
    assert_eq!(stored_names(&port), ["Nina New"]);
    assert_eq!(desk.lane_now().unwrap().words, "Saved Nina New to Work.");
    run.undo().await;
    assert!(stored_names(&port).is_empty());
}

#[tokio::test]
async fn the_vip_button_flips_the_person() {
    let (run, port, desk) = over(&PEOPLE);
    run.reload().await;
    let id = desk.last_list().rows[0].id.clone();
    run.toggle_vip(&id).await;
    assert_eq!(
        port.changes.borrow()[0],
        Change::ToggleVip {
            email: "ada@x.example".into(),
            name: "Ada Lovelace".into()
        }
    );
    let PageData::View(page) = desk.last_page() else {
        panic!("the page is drawn again");
    };
    assert!(page.actions.vip.on);
    run.toggle_vip(&id).await;
    let PageData::View(page) = desk.last_page() else {
        panic!("the page is drawn again");
    };
    assert!(!page.actions.vip.on);
}

#[tokio::test]
async fn remote_images_switch_for_the_person_and_tell_mail() {
    let (run, _port, desk) = over(&PEOPLE);
    run.reload().await;
    let id = desk.last_list().rows[0].id.clone();
    run.set_images(&id, true).await;
    assert_eq!(count(&desk, |d| matches!(d, Drawn::ImagesChanged)), 1);
    let PageData::View(page) = desk.last_page() else {
        panic!("the page is drawn again");
    };
    assert!(page.local.images.on);
}

fn named(name: &str) -> Values {
    Values {
        name: name.into(),
        ..Values::default()
    }
}

#[tokio::test]
async fn a_save_that_fails_says_could_not_save_the_contact_and_stays_in_the_form() {
    let (run, port, _desk) = over(&PEOPLE);
    run.reload().await;
    port.store.permitted.set(false);
    run.begin_new().await;
    let saved = run.save_form(named("Nina New"), PhotoChange::Keep, 1).await;
    assert_eq!(
        saved,
        Saved::Fail(
            "Could not save the contact: Grant contacts permission in Preferences, then try again."
                .into()
        )
    );
    assert_eq!(run.with(|s| s.pane.clone()), Pane::New);
    // The form checks first, in its own words.
    let empty = run.save_form(Values::default(), PhotoChange::Keep, 1).await;
    assert_eq!(
        empty,
        Saved::Fail("Enter a name or an email address.".into())
    );
}

#[tokio::test]
async fn a_save_that_works_returns_to_the_page_and_draws_the_new_person() {
    let (run, port, desk) = over(&PEOPLE);
    run.reload().await;
    run.begin_new().await;
    run.form_changed(true);
    let saved = run.save_form(named("Nina New"), PhotoChange::Keep, 1).await;
    assert_eq!(saved, Saved::Done);
    assert_eq!(run.with(|s| s.pane.clone()), Pane::View);
    assert!(!run.with(|s| s.form_dirty));
    assert!(stored_names(&port).contains(&"Nina New".to_string()));
    assert!(desk.last_list().rows.iter().any(|r| r.name == "Nina New"));
    assert!(matches!(desk.last_page(), PageData::View(_)));
}

fn with_birthday(day: &str) -> Vec<Contact> {
    vec![Contact {
        account_id: 1,
        resource: "r/1/ada".into(),
        name: Some("Ada Lovelace".into()),
        emails: vec!["ada@x.example".into()],
        details: mailrs_domain::contact::Details {
            birthday: day.into(),
            ..Default::default()
        },
        ..Contact::default()
    }]
}

async fn edit_ada(day: &str, edit: impl FnOnce(&mut Values)) -> (FakeRun, Rc<FakeDesk>) {
    let (run, port, desk) = over(&[]);
    address_book::save(&port.store.conn.lock().unwrap(), &with_birthday(day)).unwrap();
    run.reload().await;
    let key = key_of(&run, "Ada Lovelace");
    run.begin_edit(Some(key)).await;
    let PageData::Form(open) = desk.last_page() else {
        panic!("the form opens");
    };
    let mut values = open.values;
    edit(&mut values);
    assert_eq!(
        run.save_form(values, PhotoChange::Keep, 1).await,
        Saved::Done
    );
    (run, desk)
}

#[tokio::test]
async fn a_save_compares_against_the_contact_as_the_form_opened() {
    let (run, port, desk) = over(&[]);
    address_book::save(
        &port.store.conn.lock().unwrap(),
        &with_birthday("1990-01-01"),
    )
    .unwrap();
    run.reload().await;
    let key = key_of(&run, "Ada Lovelace");
    run.begin_edit(Some(key)).await;
    let PageData::Form(open) = desk.last_page() else {
        panic!("the form opens");
    };
    // Another device sets her organization while the form is open.
    let mut remote = with_birthday("1990-01-01");
    remote[0].organization = Some("Remote Org".into());
    address_book::save(&port.store.conn.lock().unwrap(), &remote).unwrap();
    run.reload().await;
    let mut values = open.values;
    values.name = "Ada L".into();
    assert_eq!(
        run.save_form(values, PhotoChange::Keep, 1).await,
        Saved::Done
    );
    let ada = port
        .store
        .stored()
        .into_iter()
        .find(|c| c.resource == "r/1/ada")
        .unwrap();
    assert_eq!(ada.name.as_deref(), Some("Ada L"));
    assert_eq!(
        ada.organization.as_deref(),
        Some("Remote Org"),
        "the name was the only change this save made"
    );
}

#[tokio::test]
async fn deleting_another_row_leaves_an_open_form_and_its_typing_alone() {
    let (run, _port, desk) = over(&PEOPLE);
    run.reload().await;
    let ada = key_of(&run, "Ada Lovelace");
    let zed = key_of(&run, "Zed Zimmer");
    run.begin_edit(Some(ada.clone())).await;
    run.form_changed(true);
    let before = run.with(|s| s.selected.clone());
    run.delete(vec![zed]).await;
    assert_eq!(
        run.with(|s| s.pane.clone()),
        Pane::Edit(ada),
        "the form stays"
    );
    assert!(run.with(|s| s.form_dirty), "its typing is still unsaved");
    assert_eq!(run.with(|s| s.selected.clone()), before);
    assert!(matches!(desk.last_page(), PageData::Form(_)));
}

#[tokio::test]
async fn deleting_the_person_on_the_page_still_clears_the_page() {
    let (run, _port, _desk) = over(&PEOPLE);
    run.reload().await;
    let zed = key_of(&run, "Zed Zimmer");
    let row = run.with(|s| {
        s.rows
            .iter()
            .find(|r| r.name == "Zed Zimmer")
            .unwrap()
            .id
            .clone()
    });
    run.select(Some(row)).await;
    run.delete(vec![zed]).await;
    assert_eq!(run.with(|s| s.pane.clone()), Pane::View);
    assert!(run.with(|s| s.rows.iter().all(|r| r.name != "Zed Zimmer")));
}

#[tokio::test]
async fn an_edit_of_a_birthday_tells_the_calendar() {
    let (_run, desk) = edit_ada("1990-01-01", |v| v.birthday = "1990-02-02".into()).await;
    assert_eq!(count(&desk, birthdays), 1);
}

#[tokio::test]
async fn an_edit_that_changes_no_birthday_does_not() {
    let (_run, desk) = edit_ada("1990-01-01", |v| v.organization = "Fernwood".into()).await;
    assert_eq!(count(&desk, birthdays), 0);
}

#[tokio::test]
async fn a_delete_that_went_takes_its_birthday_off_the_calendar() {
    let (run, port, desk) = over(&[]);
    address_book::save(
        &port.store.conn.lock().unwrap(),
        &with_birthday("1990-01-01"),
    )
    .unwrap();
    run.reload().await;
    run.delete(vec![key_of(&run, "Ada Lovelace")]).await;
    let held = count(&desk, birthdays);
    run.lane_ended(desk.lane_now().unwrap().token).await;
    assert!(
        count(&desk, birthdays) > held,
        "the calendar reads again once the contact is gone"
    );
}

#[tokio::test]
async fn every_write_tells_the_composers() {
    let (run, _port, desk) = over(&PEOPLE);
    run.reload().await;
    assert_eq!(count(&desk, changed), 0);
    run.delete(vec![key_of(&run, "Zed Zimmer")]).await;
    run.lane_ended(desk.lane_now().unwrap().token).await;
    assert_eq!(count(&desk, changed), 1);
    run.begin_new().await;
    run.save_form(named("Nina New"), PhotoChange::Keep, 1).await;
    assert_eq!(count(&desk, changed), 2);
}

#[tokio::test]
async fn a_delete_the_lane_holds_goes_when_the_window_closes_and_says_nothing() {
    let (run, port, desk) = over(&PEOPLE);
    run.reload().await;
    run.delete(vec![key_of(&run, "Ada Lovelace")]).await;
    assert!(run.holds_deletes());
    let before = desk.drawn.borrow().len();
    run.close();
    run.send_held_deletes().await;
    assert!(!run.holds_deletes());
    assert_eq!(stored_names(&port), ["Priya Raman", "Zed Zimmer"]);
    assert_eq!(desk.drawn.borrow().len(), before);
}

#[tokio::test]
async fn a_save_that_ends_after_another_form_opened_leaves_that_form_alone() {
    let (run, port, desk) = over(&PEOPLE);
    run.reload().await;
    let (ada, zed) = (key_of(&run, "Ada Lovelace"), key_of(&run, "Zed Zimmer"));
    run.begin_edit(Some(ada)).await;
    let PageData::Form(open) = desk.last_page() else {
        panic!("the form opens");
    };
    let mut values = open.values;
    values.name = "Ada L".into();
    let gate = port
        .store
        .hold
        .borrow_mut()
        .insert(Rc::new(tokio::sync::Notify::new()))
        .clone();
    let saving = run.save_form(values, PhotoChange::Keep, 1);
    let moving = async {
        run.begin_edit(Some(zed.clone())).await;
        run.form_changed(true);
        gate.notify_one();
    };
    tokio::join!(saving, moving);
    assert!(stored_names(&port).contains(&"Ada L".to_string()));
    assert_eq!(run.with(|s| s.pane.clone()), Pane::Edit(zed));
    assert!(run.with(|s| s.form_dirty), "its typing is still unsaved");
}

#[tokio::test]
async fn a_write_answered_after_the_run_closed_stays_written_and_says_nothing() {
    let (run, port, desk) = over(&PEOPLE);
    run.reload().await;
    run.delete(vec![key_of(&run, "Ada Lovelace")]).await;
    let gate = port
        .store
        .hold
        .borrow_mut()
        .insert(Rc::new(tokio::sync::Notify::new()))
        .clone();
    let deleting = run.send_held_deletes();
    let before = desk.drawn.borrow().len();
    let closing = async {
        run.close();
        gate.notify_one();
    };
    tokio::join!(deleting, closing);
    assert_eq!(stored_names(&port), ["Priya Raman", "Zed Zimmer"]);
    assert_eq!(desk.drawn.borrow().len(), before);
}
