//! The Tasks row of Day and Week, above the all-day row: each day's open
//! tasks as a ring and a title, in the columns the headings and the grid
//! use. A day with more than four shows three and "N more".

use std::rc::Rc;

use adw::prelude::*;
use chrono::NaiveDate;
use mailrs_client::tasks::calendar::task_of;
use mailrs_domain::calendar::Occurrence;
use mailrs_domain::translate::{fill, fill_plural, gettext};

use crate::ui::tasks::hue_of;

/// The most tasks a day lists before "N more" takes the rest.
const MOST: usize = 4;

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
    /// row hides while no day on screen has one.
    pub fn show(&self, days: &[NaiveDate], found: &[Occurrence], doors: &Rc<Doors>) {
        while let Some(child) = self.columns.first_child() {
            self.columns.remove(&child);
        }
        let mut any = false;
        for (at, day) in days.iter().enumerate() {
            let tasks: Vec<(&Occurrence, i64)> = found
                .iter()
                .filter_map(|o| task_of(o).map(|id| (o, id)))
                .filter(|(o, _)| on_day(o, *day))
                .collect();
            any |= !tasks.is_empty();
            let cell = gtk::Box::builder()
                .orientation(gtk::Orientation::Vertical)
                .css_classes(["task-lane-day"])
                .build();
            if at > 0 {
                cell.add_css_class("after");
            }
            // Four fit; a fifth turns the last two into "N more".
            let shown = if tasks.len() > MOST {
                MOST - 1
            } else {
                tasks.len()
            };
            for (o, id) in &tasks[..shown] {
                cell.append(&chip(o, *id, doors));
            }
            if tasks.len() > shown {
                cell.append(&more(&tasks[shown..], doors));
            }
            self.columns.attach(&cell, at as i32, 0, 1, 1);
        }
        self.root.set_visible(any);
        self.rule.set_visible(any);
    }
}

/// Whether the all-day occurrence `o` falls on `day`: its UTC date.
fn on_day(o: &Occurrence, day: NaiveDate) -> bool {
    chrono::DateTime::from_timestamp_millis(o.start).is_some_and(|d| d.date_naive() == day)
}

/// A ring that ticks and a title that opens the task.
fn chip(o: &Occurrence, id: i64, doors: &Rc<Doors>) -> gtk::Box {
    let hue = hue_of(o.event.color.as_deref().unwrap_or(""));
    let title = o.event.title.as_str();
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
fn more(rest: &[(&Occurrence, i64)], doors: &Rc<Doors>) -> gtk::MenuButton {
    let list = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .css_classes(["task-lane-more-list"])
        .build();
    for (o, id) in rest {
        list.append(&chip(o, *id, doors));
    }
    let count = rest.len();
    let words = fill_plural(
        "{count} more",
        "{count} more",
        count,
        &[("count", &count.to_string())],
    );
    let button = gtk::MenuButton::builder()
        .label(&words)
        .css_classes(["flat", "task-lane-more"])
        .halign(gtk::Align::Start)
        .popover(&gtk::Popover::builder().child(&list).build())
        .build();
    crate::ui::name(&button, &words);
    button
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
