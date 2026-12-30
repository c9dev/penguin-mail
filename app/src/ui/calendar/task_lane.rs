//! The Tasks row of Day and Week, above the all-day row: each day's open
//! tasks as a ring and a title, in the columns the headings and the grid
//! use. A day with more than four shows three and "N more".

use std::rc::Rc;

use adw::prelude::*;
use chrono::NaiveDate;
use mailrs_client::tasks::calendar::{self, Item};
use mailrs_domain::calendar::Occurrence;
use mailrs_domain::translate::{fill, fill_plural, gettext};

use mailrs_client::tasks::page::hue_of;

/// What the row asks of the window.
pub struct Doors {
    /// Opens a task on the Tasks page.
    pub open: Box<dyn Fn(i64)>,
    /// Ticks a task done.
    pub tick: Box<dyn Fn(i64)>,
}

pub struct TaskLane {
    /// The row: the columns, with "Tasks" in the gutter.
    pub root: gtk::Overlay,
    /// The rule under the row, shown with it.
    pub rule: gtk::Separator,
    columns: gtk::Grid,
}

impl TaskLane {
    pub fn new(gutter: i32) -> TaskLane {
        let columns = gtk::Grid::builder()
            .column_homogeneous(true)
            .margin_start(gutter)
            .css_classes(["task-lane"])
            .build();
        let label = gtk::Label::builder()
            .label(gettext("Tasks"))
            .css_classes(["all-day-label"])
            .halign(gtk::Align::Start)
            .valign(gtk::Align::Start)
            .xalign(1.0)
            .width_request(gutter - 10)
            .margin_top(10)
            .can_target(false)
            .build();
        let root = gtk::Overlay::builder()
            .child(&columns)
            .visible(false)
            .build();
        root.add_overlay(&label);
        let rule = gtk::Separator::builder().visible(false).build();
        TaskLane {
            root,
            rule,
            columns,
        }
    }

    /// Lists the tasks among `found`, one column to each of `days`. The
    /// row hides while no day on screen has one. In `compact` columns,
    /// too narrow for a title, a day shows how many it has and lists them
    /// on a press.
    pub fn show(&self, days: &[NaiveDate], found: &[Occurrence], doors: &Rc<Doors>, compact: bool) {
        while let Some(child) = self.columns.first_child() {
            self.columns.remove(&child);
        }
        let row = calendar::lane(days, found);
        let any = !row.is_empty();
        for (at, day) in row.iter().enumerate() {
            let cell = gtk::Box::builder()
                .orientation(gtk::Orientation::Vertical)
                .css_classes(["task-lane-day"])
                .build();
            if at > 0 {
                cell.add_css_class("after");
            }
            let count = day.shown.len() + day.rest.len();
            if compact {
                cell.add_css_class("compact");
                if count > 0 {
                    let all = day.shown.iter().chain(&day.rest);
                    cell.append(&counted(days[at], count, all, doors));
                }
            } else {
                for item in &day.shown {
                    cell.append(&chip(item, doors));
                }
                if !day.rest.is_empty() {
                    cell.append(&more(&day.rest, doors));
                }
            }
            self.columns.attach(&cell, at as i32, 0, 1, 1);
        }
        self.root.set_visible(any);
        self.rule.set_visible(any);
    }
}

/// A ring that ticks and a title that opens the task.
fn chip(item: &Item, doors: &Rc<Doors>) -> gtk::Box {
    let (id, hue) = (item.id, item.hue);
    let title = item.title.as_str();
    let ring = gtk::Image::builder()
        .icon_name("penguin-mail-ct-ok-symbolic")
        .pixel_size(14)
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .css_classes(["tk-ring".to_string(), format!("tk-hue-{hue}")])
        .build();
    let tick = gtk::Button::builder()
        .child(&ring)
        .css_classes(["flat", "task-lane-ck"])
        .valign(gtk::Align::Center)
        .tooltip_text(gettext("Mark done"))
        .build();
    crate::ui::name(
        &tick,
        &fill(&gettext("Mark done: {title}"), &[("title", title)]),
    );
    let weak = Rc::downgrade(doors);
    tick.connect_clicked(move |_| {
        if let Some(doors) = weak.upgrade() {
            (doors.tick)(id);
        }
    });
    let name = gtk::Button::builder()
        .child(
            &gtk::Label::builder()
                .label(title)
                .xalign(0.0)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .build(),
        )
        .css_classes(["flat", "task-lane-title"])
        .hexpand(true)
        .valign(gtk::Align::Center)
        .build();
    crate::ui::name(&name, title);
    let weak = Rc::downgrade(doors);
    name.connect_clicked(move |_| {
        if let Some(doors) = weak.upgrade() {
            (doors.open)(id);
        }
    });
    let row = gtk::Box::builder().css_classes(["task-lane-chip"]).build();
    row.append(&tick);
    row.append(&name);
    row
}

/// "N more": a button whose popover lists the rest.
fn more(rest: &[Item], doors: &Rc<Doors>) -> gtk::MenuButton {
    let words = calendar::more_words(rest.len());
    let button = listing(&words, rest.iter(), doors);
    button.add_css_class("task-lane-more");
    button.set_halign(gtk::Align::Start);
    crate::ui::name(&button, &words);
    button
}

/// A day's number of tasks, for a column with no room for their titles.
/// A screen reader hears the day too.
fn counted<'a>(
    day: NaiveDate,
    count: usize,
    all: impl Iterator<Item = &'a Item>,
    doors: &Rc<Doors>,
) -> gtk::MenuButton {
    let number = count.to_string();
    let button = listing(&number, all, doors);
    button.add_css_class("task-lane-count");
    button.set_halign(gtk::Align::Center);
    let tasks = fill_plural(
        "{count} task",
        "{count} tasks",
        count,
        &[("count", &number)],
    );
    let date = mailrs_client::calendar_words::full_date_words(day);
    crate::ui::name(
        &button,
        &fill(
            &gettext("{title}, {day}"),
            &[("title", &tasks), ("day", &date)],
        ),
    );
    button
}

/// A button reading `words` whose popover lists `items`.
fn listing<'a>(
    words: &str,
    items: impl Iterator<Item = &'a Item>,
    doors: &Rc<Doors>,
) -> gtk::MenuButton {
    let list = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .css_classes(["task-lane-more-list"])
        .build();
    for item in items {
        list.append(&chip(item, doors));
    }
    gtk::MenuButton::builder()
        .label(words)
        .css_classes(["flat"])
        .popover(&gtk::Popover::builder().child(&list).build())
        .build()
}

type Ticker = Rc<dyn Fn(i64)>;

thread_local! {
    /// What a press on a task's ring in Month or Agenda calls. Set once by
    /// the calendar view; those lists are built far from its hooks.
    // shortcut: one view per process, so a thread-local stands in for a handle; give each list its own when a second calendar view exists.
    static TICK: std::cell::RefCell<Option<Ticker>> = const { std::cell::RefCell::new(None) };
}

pub fn set_tick(f: Ticker) {
    TICK.with_borrow_mut(|t| *t = Some(f));
}

fn tick(id: i64) {
    if let Some(f) = TICK.with_borrow(Clone::clone) {
        f(id);
    }
}

/// The list color class a task occurrence takes, for its ring.
pub fn hue_class(o: &Occurrence) -> String {
    format!("tk-hue-{}", hue_of(o.event.color.as_deref().unwrap_or("")))
}

/// Draws a Month block as a task: the ring replaces the bar, and a press
/// on the ring ticks the task while one on the name opens it.
pub fn ring_block(block: &gtk::Widget, o: &Occurrence, id: i64) {
    // The event's tint would paint a fill behind the ring, and its provider
    // outranks this stylesheet, so the task takes none.
    for class in block.css_classes() {
        if class.starts_with("cal-") {
            block.remove_css_class(&class);
        }
    }
    block.add_css_class("task-item");
    block.add_css_class(&hue_class(o));
    let mut child = block.first_child();
    let mut stack = Vec::new();
    while let Some(w) = child.take().or_else(|| stack.pop()) {
        if w.has_css_class("bar") {
            w.set_valign(gtk::Align::Center);
            w.set_vexpand(false);
            break;
        }
        stack.extend(w.next_sibling());
        child = w.first_child();
    }
    press_ring(block, move || Some(id));
}

/// A press in the first 28 px of `widget` ticks the task `which` names.
pub fn press_ring(widget: &impl IsA<gtk::Widget>, which: impl Fn() -> Option<i64> + 'static) {
    let press = gtk::GestureClick::new();
    press.set_propagation_phase(gtk::PropagationPhase::Capture);
    press.connect_pressed(move |gesture, _, x, _| {
        if x < 28.0
            && let Some(id) = which()
        {
            gesture.set_state(gtk::EventSequenceState::Claimed);
            tick(id);
        }
    });
    widget.add_controller(press);
}
