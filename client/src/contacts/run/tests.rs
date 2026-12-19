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
            undo: false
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
