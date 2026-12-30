//! GTK checks that run a whole `CalendarView` on the demo's store. They
//! run inside the one GTK test (`richbuffer.rs`).

use std::rc::Rc;

use mailrs_client::core::Core;
use mailrs_domain::AccountId;
use mailrs_store::calendar::CalendarScope;

use super::*;

const DAY: i64 = 24 * 3_600_000;

pub async fn run() {
    ctrl_z_takes_back_the_delete_the_toast_offers().await;
    a_view_of_days_starts_today_and_moves_by_its_count().await;
    a_view_of_days_follows_midnight_only_if_it_starts_today().await;
    midnight_waits_for_an_open_menu_but_not_for_one_left_behind().await;
    the_arrows_move_a_view_of_days_by_its_count().await;
}

/// The view in a window, beside another space to switch to.
async fn in_a_window(view: &CalendarView) -> (gtk::Window, gtk::Stack) {
    let stack = gtk::Stack::new();
    stack.add_named(&view.page, Some("calendar"));
    stack.add_named(&gtk::Box::default(), Some("mail"));
    let window = gtk::Window::builder()
        .child(&stack)
        .default_width(1200)
        .default_height(800)
        .build();
    window.present();
    settle().await;
    (window, stack)
}

async fn settle() {
    glib::timeout_future(std::time::Duration::from_millis(600)).await;
}

async fn midnight_waits_for_an_open_menu_but_not_for_one_left_behind() {
    let (view, _) = demo_view().await;
    view.set_kind(ViewKind::Days(3));
    let (window, stack) = in_a_window(&view).await;
    let was = view.day.get();
    let next = was.succ_opt().expect("a next day");

    view.open_days_menu();
    assert!(view.days_choices.popover.is_visible(), "the menu opened");
    view.date_turned(next);
    assert_eq!(view.day.get(), was, "it waits while the menu is open");
    view.days_choices.popover.popdown();
    view.date_turned(next);
    assert_eq!(view.day.get(), next, "and moves once it closes");

    view.open_days_menu();
    stack.set_visible_child_name("mail");
    settle().await;
    view.date_turned(next.succ_opt().expect("a next day"));
    assert_eq!(
        view.day.get(),
        next.succ_opt().expect("a next day"),
        "a menu left behind in another space holds nothing up"
    );
    window.destroy();
}

async fn the_arrows_move_a_view_of_days_by_its_count() {
    let (view, _) = demo_view().await;
    view.set_kind(ViewKind::Days(3));
    let (window, _) = in_a_window(&view).await;
    let was = view.day.get();
    // One step is what the arrows ask for, and it slides the carousel.
    view.step(1);
    settle().await;
    settle().await;
    assert_eq!(view.day.get(), was + chrono::Days::new(3));
    view.step(-1);
    settle().await;
    settle().await;
    assert_eq!(view.day.get(), was);
    window.destroy();
}

/// The demo's calendar view, and the events of its first account that the
/// person may delete, as the window would draw them.
async fn demo_view() -> (Rc<CalendarView>, Vec<Occurrence>) {
    let core = Core::open(true).expect("the demo opens");
    let accounts = core
        .read(mailrs_store::accounts::list_accounts)
        .await
        .expect("the demo's accounts");
    let now = mailrs_sync::now_millis();
    let mut shown = Vec::new();
    for account in &accounts {
        // A refresh of an account without a calendar answers quietly.
        let copy = core.calendar_copy();
        let id = account.id;
        let _ = core.call(async move { copy.refresh(id, now).await }).await;
        let running = core.account(account.id);
        let services = running.as_ref().map(|sync| sync.services());
        shown.push((
            account.clone(),
            mailrs_client::offered::offers_for(services),
            mailrs_client::offered::withheld_for(services),
        ));
    }
    let hooks = Hooks {
        toast: Box::new(|_| {}),
        change: Box::new(|_| {}),
        grant: Box::new(|_| {}),
        add_calendar: Box::new(|| {}),
        ask_permission: Box::new(|_, _| {}),
        contacts: Box::new(Default::default),
        push: Box::new(|_| {}),
        open_mail: Box::new(|_, _| {}),
        refresh: Box::new(|| {}),
        propose: Box::new(|_, _| {}),
        next_event: Box::new(|| {}),
        waiting: Box::new(|_| {}),
        open_task: Box::new(|_| {}),
        tick_task: Box::new(|_| {}),
    };
    let view = CalendarView::new(Rc::clone(&core), |read| read(&Settings::default()), hooks);
    view.set_accounts(shown);
    let ids: Vec<AccountId> = accounts.iter().map(|a| a.id).collect();
    for id in ids.clone() {
        let lists = core
            .read(move |c| mailrs_store::calendar::calendars(c, id))
            .await
            .expect("the demo's calendars");
        for calendar in lists {
            view.calendars
                .borrow_mut()
                .insert((id, calendar.id.clone()), calendar);
        }
    }
    let found = core
        .read(move |c| {
            mailrs_store::calendar::occurrences(
                c,
                &ids,
                now - 30 * DAY,
                now + 30 * DAY,
                CalendarScope::All,
            )
        })
        .await
        .expect("the demo's events");
    let seen = found.len();
    let own = found
        .into_iter()
        .filter(|o| {
            // A series or a guest list makes the copy ask a question first.
            o.event.rules.is_empty()
                && o.event.series.is_none()
                && o.event.guests.is_empty()
                && matches!(view.editing(o), draft::Editing::Whole)
        })
        .collect::<Vec<_>>();
    assert!(
        own.len() >= 2,
        "the demo holds events the person may delete: {seen} seen"
    );
    (view, own)
}

/// Ctrl+Z while the Undo toast is up took the `holding` borrow for the
/// whole of `undo_held`, which borrows it again: the app aborted, and the
/// delete went through.
async fn ctrl_z_takes_back_the_delete_the_toast_offers() {
    let (view, events) = demo_view().await;
    let o = &events[0];
    assert_eq!(view.remove(o).await, Outcome::Done);
    assert!(
        view.holding.borrow().last_id().is_some(),
        "the delete waits"
    );
    view.undo_last_held();
    assert!(view.holding.borrow().last_id().is_none(), "Undo took it");
}

async fn a_view_of_days_starts_today_and_moves_by_its_count() {
    let (view, _) = demo_view().await;
    let date = |month, day| NaiveDate::from_ymd_opt(2027, month, day).expect("a date");
    let today = chrono::Local::now().date_naive();
    view.set_kind(ViewKind::Week);
    view.go_to(date(1, 28));
    view.set_kind(ViewKind::Days(3));
    assert_eq!(view.day.get(), today, "picked from Week, it starts today");
    view.go_to(date(1, 28));
    view.set_kind(ViewKind::Days(5));
    assert_eq!(view.day.get(), date(1, 28), "a new count keeps the day");
    view.set_kind(ViewKind::Days(3));
    view.step(2);
    assert_eq!(view.day.get(), date(2, 3));
    view.set_kind(ViewKind::Month);
    view.open_day(date(2, 10));
    assert_eq!(view.kind.get(), ViewKind::Day);
    assert_eq!(view.day.get(), date(2, 10));
}

async fn a_view_of_days_follows_midnight_only_if_it_starts_today() {
    let (view, _) = demo_view().await;
    view.set_kind(ViewKind::Days(3));
    let was = view.day.get();
    let next = was.succ_opt().expect("a next day");
    view.date_turned(next);
    assert_eq!(view.day.get(), next, "it starts on the new today");
    let moved = next + chrono::Days::new(40);
    view.go_to(moved);
    view.date_turned(next.succ_opt().expect("a next day"));
    assert_eq!(view.day.get(), moved, "a view moved elsewhere stays");
}
