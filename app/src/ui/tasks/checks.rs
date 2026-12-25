//! The plan's layout table, checked on the real page inside the one GTK
//! test: a wide window and a phone-width one, each measured with
//! `Tasks::layout_report`. A line passes when the widget sits within a
//! pixel of the table.

use std::rc::Rc;
use std::time::{Duration, Instant};

use adw::prelude::*;
use gtk::glib;
use mailrs_domain::Address;
use mailrs_store::tasks::{Link, List, Step, Task};

use super::{Hooks, Tasks};

/// Lets the main loop run for `millis`, so lists lay their rows out.
fn pump(millis: u64) {
    let context = glib::MainContext::default();
    let end = Instant::now() + Duration::from_millis(millis);
    while Instant::now() < end {
        while context.iteration(false) {}
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn hooks() -> Hooks {
    Hooks {
        open_thread: Box::new(|_, _, _| {}),
        due_changed: Box::new(|_| {}),
        changed: Box::new(|| {}),
    }
}

/// A page with an overdue task from a message and a task of today with
/// steps and notes, in a window `width` wide.
fn page(width: i32) -> (adw::Window, Rc<Tasks>, i64) {
    let tasks = Tasks::build(std::rc::Weak::new(), hooks());
    let list = List {
        id: 1,
        name: "Work".into(),
        color: mailrs_domain::calendar::EVENT_COLORS[6].1.to_string(),
        position: 0,
    };
    let today = chrono::Local::now().date_naive();
    let mut late = Task::new(1, "Answer Harbor Lane about the lease", 1);
    late.id = 1;
    late.due = today.pred_opt();
    late.link = Some(Link {
        account_id: Some(1),
        thread_id: "t1".into(),
        message_id: "m1".into(),
        from: Address {
            name: Some("Harbor Lane Lettings".into()),
            email: "office@harborlane.example".into(),
        },
        subject: "Question about the lease renewal".into(),
        snippet: "We need your answer on the new term.".into(),
        sent_at: Some(1_700_000_000_000),
        outgoing: false,
    });
    let mut now = Task::new(1, "Send Rita the offsite budget", 2);
    now.id = 2;
    now.due = Some(today);
    now.notes = "Needed for the board pack.".into();
    now.steps = vec![Step {
        id: 1,
        title: "Get the hotel quote".into(),
        done: false,
    }];
    now.link = late.link.clone();
    // A second task of today, for the rule between two rows of a group.
    let mut also = Task::new(1, "Book the boiler service", 3);
    also.id = 3;
    also.due = Some(today);
    tasks.fill_for_check(vec![list], vec![late, now, also]);
    let window = adw::Window::builder()
        .default_width(width)
        .default_height(850)
        .content(&tasks.page)
        .build();
    window.present();
    pump(600);
    (window, tasks, 2)
}

/// Every line of `report` whose name starts with `prefix` is within a pixel
/// of the table, with `wanted` replacing the table for the names it lists.
fn within(report: &str, prefix: &str, wanted: &[(&str, f32)], what: &str) {
    let mut seen = 0;
    for line in report.lines().filter(|l| l.starts_with(prefix)) {
        let parts: Vec<&str> = line.split('\t').collect();
        let (name, measured, table) = (parts[0], parts[1], parts[2]);
        let table: f32 = wanted
            .iter()
            .find(|(n, _)| *n == name)
            .map_or_else(|| table.parse().expect("a number"), |(_, w)| *w);
        let measured: f32 = measured
            .parse()
            .unwrap_or_else(|_| panic!("{what}: {name} is not on screen"));
        assert!(
            (measured - table).abs() <= 1.0,
            "{what}: {name} is at {measured}, the table says {table}"
        );
        seen += 1;
    }
    assert!(seen > 0, "{what}: no line starts with {prefix}");
}

/// The first widget under `from`, itself included, that `wanted` accepts.
fn find(from: &gtk::Widget, wanted: &dyn Fn(&gtk::Widget) -> bool) -> Option<gtk::Widget> {
    if wanted(from) {
        return Some(from.clone());
    }
    let mut child = from.first_child();
    while let Some(widget) = child {
        if let Some(found) = find(&widget, wanted) {
            return Some(found);
        }
        child = widget.next_sibling();
    }
    None
}

/// Space presses the button that has the focus, and ticks a task only from
/// its row.
fn space_presses_buttons() {
    use gtk::gdk::{Key, ModifierType};
    let (window, tasks, _) = page(1392);
    let link = find(tasks.view.upcast_ref(), &|w| w.has_css_class("tk-link"))
        .expect("Move to Today shows over an overdue task");
    assert!(link.grab_focus());
    assert!(
        !tasks.key(Key::space, ModifierType::empty()),
        "Space on Move to Today went to the row"
    );
    assert!(tasks.state.borrow().page.tasks.iter().all(|t| !t.is_done()));
    let row = tasks.state.borrow().shown[&3]
        .upgrade()
        .and_then(|h| h.parent());
    assert!(row.expect("a row").grab_focus());
    assert!(tasks.key(Key::space, ModifierType::empty()));
    assert!(tasks.task(3).is_some_and(|t| t.is_done()));
    window.close();
    pump(100);
}

/// A menu of the open task stays while the page reads the store again, and
/// a task on screen draws no frames while nothing changes.
fn the_open_task_rests_and_keeps_its_menu() {
    let (window, tasks, open) = page(1392);
    tasks.open_task(open);
    pump(800);
    // A text cursor blinks by drawing frames, and that is GTK's own.
    let focus = gtk::prelude::GtkWindowExt::focus(&window).map(|w| w.type_().to_string());
    gtk::prelude::GtkWindowExt::set_focus(&window, gtk::Widget::NONE);
    pump(100);
    let clock = window.frame_clock().expect("a frame clock");
    let before = clock.frame_counter();
    pump(500);
    let drawn = clock.frame_counter() - before;
    assert!(
        drawn < 10,
        "{drawn} frames in half a second with nothing to draw; the focus was on {focus:?}"
    );
    let due = find(&tasks.page, &|w| w.has_css_class("tk-r")).expect("the Due row");
    due.downcast_ref::<gtk::Button>()
        .expect("a button")
        .emit_clicked();
    pump(300);
    let shown = || find(&due, &|w| w.is::<gtk::Popover>() && w.is_mapped()).is_some();
    assert!(shown(), "the Due menu opens");
    tasks.after_load();
    pump(300);
    assert!(
        due.root().is_some() && shown(),
        "a reload closed the Due menu"
    );
    window.close();
    pump(100);
}

pub(crate) fn run() {
    let css = gtk::CssProvider::new();
    css.load_from_string(include_str!("../../../data/style.css"));
    let display = gtk::gdk::Display::default().expect("a display");
    gtk::style_context_add_provider_for_display(
        &display,
        &css,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
    for (width, title) in [(1392, 26.0), (400, 60.0)] {
        let (window, tasks, open) = page(width);
        // The main window shows the sidebar button when it folds the
        // sidebar away, which it does at phone width.
        tasks.sidebar_button.set_visible(width < 700);
        pump(300);
        // The phone-width header puts the title on the entry's line, beside
        // the sidebar button.
        within(
            &tasks.layout_report(),
            "list ",
            &[("list title start", title)],
            &format!("list at {width}"),
        );
        tasks.open_task(open);
        pump(600);
        within(
            &tasks.layout_report(),
            "pane ",
            &[],
            &format!("pane at {width}"),
        );
        window.close();
        pump(100);
    }
    space_presses_buttons();
    the_open_task_rests_and_keeps_its_menu();
    gtk::style_context_remove_provider_for_display(&display, &css);
}
