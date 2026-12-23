//! One task, beside the list: its name, date, reminder, repeat and list, the
//! message it came from, its steps and its notes.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use chrono::NaiveTime;
use gtk::glib;
use mailrs_client::tasks::words;
use mailrs_domain::translate::{fill, gettext};
use mailrs_store::tasks::{self as store, Repeat, Step, Task};

use super::menus::{self, Item};
use super::{Tasks, hue_of};
use crate::ui::contacts::parts;

/// The widgets whose text is saved when the pane closes or loses focus.
struct Editing {
    id: i64,
    title: gtk::TextView,
    notes: gtk::TextView,
}

pub(super) struct Pane {
    pub root: gtk::Box,
    pub back: gtk::Button,
    pub close: gtk::Button,
    pub delete: gtk::Button,
    pub controls: gtk::WindowControls,
    body: gtk::Box,
    editing: RefCell<Option<Editing>>,
    /// Counts the changes to the text, so a save waits for a pause.
    typed: Cell<u64>,
}

/// How long the typing pauses before the name and the notes are saved.
const SAVE_AFTER: Duration = Duration::from_millis(800);

impl Pane {
    pub fn new() -> Pane {
        let back = parts::icon_button("back", &gettext("Back to the list"), &["tk-headbtn"]);
        let delete = gtk::Button::builder()
            .icon_name("user-trash-symbolic")
            .tooltip_text(gettext("Delete Task"))
            .valign(gtk::Align::Start)
            .css_classes(["cts-iconbtn", "tk-headbtn", "flat"])
            .build();
        crate::ui::name(&delete, &gettext("Delete task"));
        let close = parts::icon_button("x", &gettext("Close task"), &["tk-headbtn"]);
        let controls = gtk::WindowControls::builder()
            .side(gtk::PackType::End)
            .valign(gtk::Align::Start)
            .halign(gtk::Align::End)
            .build();
        let bar = gtk::Box::builder().css_classes(["tk-pbar"]).build();
        bar.append(&back);
        bar.append(&gtk::Box::builder().hexpand(true).build());
        bar.append(&delete);
        bar.append(&close);
        bar.append(&controls);
        let body = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .css_classes(["tk-pbody"])
            .build();
        let scroll = gtk::ScrolledWindow::builder()
            .vexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&body)
            .build();
        let root = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .css_classes(["tk-pane"])
            .visible(false)
            .build();
        root.append(&bar);
        root.append(&scroll);
        root.update_property(&[gtk::accessible::Property::Label(&gettext("Task"))]);
        Pane {
            root,
            back,
            close,
            delete,
            controls,
            body,
            editing: RefCell::new(None),
            typed: Cell::new(0),
        }
    }
}

/// Sizes `view` to its wrapped text, between `least` and `most` pixels. Left
/// to ask for its own height inside the pane's scrolled box, a text view
/// wrapped its text at its narrowest and grew to hundreds of pixels, so the
/// height is measured at the width it has and set: when the text changes and
/// when the width does, which its own adjustment tells.
fn fit_height(view: &gtk::TextView, least: i32, most: i32) {
    let queued = Rc::new(Cell::new(false));
    let weak = view.downgrade();
    // Idle runs after GTK has wrapped the text again.
    let fit = Rc::new(move || {
        if queued.replace(true) {
            return;
        }
        let (weak, queued) = (weak.clone(), Rc::clone(&queued));
        glib::idle_add_local_once(move || {
            queued.set(false);
            let Some(view) = weak.upgrade() else { return };
            let width = view.width();
            if width > 0 {
                // Text that got shorter must be able to shrink the view.
                view.set_height_request(-1);
                let (_, natural, _, _) = view.measure(gtk::Orientation::Vertical, width);
                view.set_height_request(natural.clamp(least, most));
            }
        });
    });
    let again = Rc::clone(&fit);
    view.buffer().connect_changed(move |_| again());
    if let Some(across) = view.hadjustment() {
        // GTK reports the width at every layout, and setting a height is one,
        // so only a width that differs asks for another measure.
        let last = Cell::new(0.0);
        across.connect_page_size_notify(move |across| {
            if last.replace(across.page_size()) != across.page_size() {
                fit();
            }
        });
    }
}

fn dim_label(text: &str, classes: &[&str]) -> gtk::Label {
    let label = parts::label(text, classes);
    label.set_wrap(true);
    label
}

impl Tasks {
    pub(super) fn wire_pane(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.pane.close.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                let open = this.state.borrow().open;
                this.close_pane(open);
            }
        });
        let weak = Rc::downgrade(self);
        self.pane.back.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                let open = this.state.borrow().open;
                this.close_pane(open);
            }
        });
        let weak = Rc::downgrade(self);
        self.pane.delete.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                let open = this.state.borrow().open;
                if let Some(id) = open {
                    this.delete_task(id);
                }
            }
        });
    }

    /// Opens a task beside the list. A keyboard open moves the focus in.
    pub(super) fn open_task(self: &Rc<Self>, id: i64) {
        self.commit_pane();
        if self.state.borrow().open != Some(id) {
            self.commit_step();
        }
        self.state.borrow_mut().open = Some(id);
        self.mark_rows();
        self.arrange();
        self.fill_pane();
        let by_keyboard = self
            .page
            .root()
            .and_downcast::<gtk::Window>()
            .is_some_and(|w| w.gets_focus_visible());
        if by_keyboard && let Some(editing) = self.pane.editing.borrow().as_ref() {
            editing.title.grab_focus();
        }
    }

    /// Closes the pane. With a task to go back to, the focus returns to its row.
    pub(super) fn close_pane(self: &Rc<Self>, back_to: Option<i64>) {
        if self.state.borrow().open.is_none() {
            return;
        }
        self.commit_pane();
        self.commit_step();
        self.pane.editing.borrow_mut().take();
        self.state.borrow_mut().open = None;
        self.mark_rows();
        self.arrange();
        if let Some(id) = back_to {
            let at = self
                .state
                .borrow()
                .rows
                .iter()
                .position(|r| r.task.id == id);
            if let Some(at) = at {
                // After the layout that follows the pane closing: the focus
                // the hidden pane held is gone by then, and the row takes it.
                let (view, weak) = (self.view.clone(), Rc::downgrade(self));
                glib::idle_add_local_once(move || {
                    view.scroll_to(at as u32, gtk::ListScrollFlags::NONE, None);
                    let item = weak.upgrade().and_then(|this| {
                        let holder = this.state.borrow().shown.get(&id)?.upgrade()?;
                        holder.parent()
                    });
                    if let Some(item) = item {
                        item.grab_focus();
                    }
                });
            }
        }
    }

    /// Redraws the pane for the open task, unless the person is typing in it
    /// or has one of its menus open, which would go with the row it hangs on.
    pub(super) fn sync_pane(self: &Rc<Self>) {
        let typing = self.pane.root.focus_child().is_some()
            && self
                .pane
                .root
                .root()
                .and_then(|r| r.focus())
                .is_some_and(|w| {
                    w.is::<gtk::Text>()
                        || w.is::<gtk::TextView>()
                        || w.ancestor(gtk::Popover::static_type()).is_some()
                });
        if self.state.borrow().open.is_none() {
            self.arrange();
        } else if !typing {
            self.sync_pane_force();
        }
    }

    pub(super) fn sync_pane_force(self: &Rc<Self>) {
        self.arrange();
        self.fill_pane();
    }

    /// Saves the text once the typing pauses, so closing the app or a crash
    /// loses no more than the last words.
    fn save_soon(self: &Rc<Self>) {
        let typed = self.pane.typed.get() + 1;
        self.pane.typed.set(typed);
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(SAVE_AFTER, move || {
            if let Some(this) = weak.upgrade()
                && this.pane.typed.get() == typed
            {
                this.commit_pane();
            }
        });
    }

    /// Whether a task's title or notes are open in the pane.
    pub(crate) fn text_open(&self) -> bool {
        self.pane.editing.borrow().is_some()
    }

    /// Saves the name and the notes as typed.
    pub(crate) fn commit_pane(self: &Rc<Self>) {
        let (id, title, notes) = {
            let editing = self.pane.editing.borrow();
            let Some(e) = editing.as_ref() else { return };
            let text = |view: &gtk::TextView| {
                let buffer = view.buffer();
                buffer
                    .text(&buffer.start_iter(), &buffer.end_iter(), false)
                    .to_string()
            };
            (e.id, text(&e.title), text(&e.notes))
        };
        let Some(before) = self.task(id) else { return };
        let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
        let mut after = before.clone();
        if !title.is_empty() {
            after.title = title;
        }
        after.notes = notes;
        if after != before {
            self.change_task(before, after, None);
        }
    }

    /// Fills the pane for the open task.
    fn fill_pane(self: &Rc<Self>) {
        let Some(task) = self.state.borrow().open.and_then(|id| self.task(id)) else {
            return;
        };
        // A step typed but not entered yet stays in its line.
        let same = self.pane.editing.borrow().as_ref().map(|e| e.id) == Some(task.id);
        let step = self.step_entry().filter(|_| same).map(|entry| entry.text());
        let body = &self.pane.body;
        while let Some(child) = body.first_child() {
            body.remove(&child);
        }
        let hue = {
            let state = self.state.borrow();
            state
                .lists
                .iter()
                .find(|l| l.id == task.list_id)
                .map_or(0, |l| hue_of(&l.color))
        };
        let (title_row, title) = self.title_row(&task, hue);
        body.append(&title_row);
        body.append(&self.property_rows(&task));
        if task.link.is_some() {
            body.append(&self.message_card(&task));
        }
        body.append(&self.steps_block(&task));
        if let (Some(entry), Some(step)) = (self.step_entry(), step) {
            entry.set_text(&step);
        }
        let (notes_block, notes) = self.notes_block(&task);
        body.append(&notes_block);
        for view in [&title, &notes] {
            let weak = Rc::downgrade(self);
            view.buffer().connect_changed(move |_| {
                if let Some(this) = weak.upgrade() {
                    this.save_soon();
                }
            });
        }
        *self.pane.editing.borrow_mut() = Some(Editing {
            id: task.id,
            title,
            notes,
        });
    }

    fn title_row(self: &Rc<Self>, task: &Task, hue: usize) -> (gtk::Box, gtk::TextView) {
        let row = gtk::Box::builder().css_classes(["tk-ptitle"]).build();
        let circle = self.circle(task, hue);
        circle.add_css_class("tk-pck");
        row.append(&circle);
        let view = gtk::TextView::builder()
            .wrap_mode(gtk::WrapMode::WordChar)
            .hexpand(true)
            .vexpand(false)
            .valign(gtk::Align::Start)
            .accepts_tab(false)
            .css_classes(["tk-ptext"])
            .build();
        view.buffer().set_text(&task.title);
        if task.is_done() {
            view.add_css_class("done");
        }
        crate::ui::name(&view, &gettext("Task name"));
        // Enter ends the name; a new line has no use in a title.
        let keys = gtk::EventControllerKey::new();
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, modifiers| {
            use gtk::gdk::Key;
            if matches!(key, Key::Return | Key::KP_Enter)
                && !modifiers.contains(gtk::gdk::ModifierType::SHIFT_MASK)
            {
                if let Some(this) = weak.upgrade() {
                    this.commit_pane();
                    this.pane.body.grab_focus();
                }
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        view.add_controller(keys);
        let focus = gtk::EventControllerFocus::new();
        let weak = Rc::downgrade(self);
        focus.connect_leave(move |_| {
            if let Some(this) = weak.upgrade() {
                this.commit_pane();
            }
        });
        view.add_controller(focus);
        fit_height(&view, 28, 160);
        row.append(&view);
        (row, view)
    }

    /// Due, Remind me, Repeat and List: each a row that opens a menu.
    fn property_rows(self: &Rc<Self>, task: &Task) -> gtk::Box {
        let card = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .css_classes(["tk-card"])
            .build();
        let today = self.state.borrow().today;
        let late = !task.is_done() && task.due.is_some_and(|d| d < today);
        let list = {
            let state = self.state.borrow();
            state.lists.iter().find(|l| l.id == task.list_id).cloned()
        };
        let row = |icon: &str, label: &str, value: &str, dot: Option<usize>, late: bool| {
            let button = gtk::Button::builder().css_classes(["flat", "tk-r"]).build();
            let line = gtk::Box::builder().spacing(13).build();
            line.append(
                &gtk::Image::builder()
                    .icon_name(icon)
                    .pixel_size(16)
                    .css_classes(["tk-ric"])
                    .build(),
            );
            line.append(
                &gtk::Label::builder()
                    .label(label)
                    .xalign(0.0)
                    .hexpand(true)
                    .css_classes(["tk-rl"])
                    .build(),
            );
            let tail = gtk::Box::builder()
                .spacing(7)
                .valign(gtk::Align::Center)
                .build();
            if let Some(hue) = dot {
                tail.append(
                    &gtk::Box::builder()
                        .valign(gtk::Align::Center)
                        .css_classes(["tk-dot", &format!("tk-hue-{hue}")])
                        .build(),
                );
            }
            let value = gtk::Label::builder()
                .label(value)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .css_classes(["tk-rv"])
                .build();
            if late {
                value.add_css_class("late");
            }
            tail.append(&value);
            tail.append(
                &gtk::Image::builder()
                    .icon_name("penguin-mail-chevron-down-symbolic")
                    .pixel_size(12)
                    .css_classes(["tk-ric"])
                    .build(),
            );
            line.append(&tail);
            button.set_child(Some(&line));
            crate::ui::name(&button, &format!("{label}, {}", value.label()));
            button
        };
        let due = row(
            "penguin-mail-calendar-symbolic",
            &gettext("Due"),
            &words::due_words(task.due, today),
            None,
            late,
        );
        let remind = row(
            "alarm-symbolic",
            &gettext("Remind me"),
            &task
                .remind
                .map_or_else(|| gettext("Off"), mailrs_client::clock_format::time_text),
            None,
            false,
        );
        let repeat = row(
            "penguin-mail-repeat-symbolic",
            &gettext("Repeat"),
            &task
                .repeat
                .map_or_else(|| gettext("Never"), |r| words::repeat_words(r, task.due)),
            None,
            false,
        );
        let in_list = row(
            "view-list-bullet-symbolic",
            &gettext("List"),
            list.as_ref().map_or("", |l| l.name.as_str()),
            list.as_ref().map(|l| hue_of(&l.color)),
            false,
        );
        for (at, button) in [&due, &remind, &repeat, &in_list].into_iter().enumerate() {
            if at > 0 {
                card.append(&gtk::Box::builder().css_classes(["tk-rsep"]).build());
            }
            card.append(button);
        }
        let id = task.id;
        let weak = Rc::downgrade(self);
        due.connect_clicked(move |b| {
            if let Some(this) = weak.upgrade() {
                this.due_menu(id, b.upcast_ref());
            }
        });
        let weak = Rc::downgrade(self);
        remind.connect_clicked(move |b| {
            if let Some(this) = weak.upgrade() {
                this.remind_menu(id, b.upcast_ref());
            }
        });
        let weak = Rc::downgrade(self);
        repeat.connect_clicked(move |b| {
            if let Some(this) = weak.upgrade() {
                this.repeat_menu(id, b.upcast_ref());
            }
        });
        let weak = Rc::downgrade(self);
        in_list.connect_clicked(move |b| {
            if let Some(this) = weak.upgrade() {
                this.list_menu_for_task(id, b.upcast_ref());
            }
        });
        card
    }

    /// Applies an edit to the open task: save it, say so, and draw the pane again.
    fn edit(self: &Rc<Self>, id: i64, words: Option<String>, change: impl FnOnce(&mut Task)) {
        self.commit_pane();
        let Some(before) = self.task(id) else { return };
        let mut after = before.clone();
        change(&mut after);
        if after == before {
            return;
        }
        self.change_task(before, after, words);
        glib::idle_add_local_once({
            let weak = Rc::downgrade(self);
            move || {
                if let Some(this) = weak.upgrade() {
                    this.sync_pane_force();
                }
            }
        });
    }

    fn due_menu(self: &Rc<Self>, id: i64, anchor: &gtk::Widget) {
        let Some(task) = self.task(id) else { return };
        let today = self.state.borrow().today;
        let weak = Rc::downgrade(self);
        let set = |due: Option<chrono::NaiveDate>| {
            let weak = weak.clone();
            Box::new(move || {
                if let Some(this) = weak.upgrade() {
                    this.move_to(id, due);
                    let weak = weak.clone();
                    glib::idle_add_local_once(move || {
                        if let Some(this) = weak.upgrade() {
                            this.sync_pane_force();
                        }
                    });
                }
            }) as Box<dyn Fn()>
        };
        let next_week = words::after(today, 7);
        let weekday = next_week
            .format_localized("%A", mailrs_domain::translate::date_locale())
            .to_string();
        let pick = {
            let (weak, anchor) = (weak.clone(), anchor.downgrade());
            Box::new(move || {
                let (Some(this), Some(anchor)) = (weak.upgrade(), anchor.upgrade()) else {
                    return;
                };
                glib::idle_add_local_once(move || {
                    let weak = Rc::downgrade(&this);
                    menus::pick_date(&anchor, task_due(&this, id), move |day| {
                        if let Some(this) = weak.upgrade() {
                            this.move_to(id, Some(day));
                            this.sync_pane_force();
                        }
                    });
                });
            }) as Box<dyn Fn()>
        };
        menus::popup(
            anchor,
            vec![
                Item::choice(
                    &gettext("Today"),
                    None,
                    task.due == Some(today),
                    set(Some(today)),
                ),
                Item::choice(
                    &gettext("Tomorrow"),
                    None,
                    task.due == Some(words::after(today, 1)),
                    set(Some(words::after(today, 1))),
                ),
                Item::choice(
                    &gettext("Next week"),
                    Some(weekday),
                    task.due == Some(next_week),
                    set(Some(next_week)),
                ),
                Item::choice(&gettext("Pick a date\u{2026}"), None, false, pick),
                Item::choice(&gettext("No date"), None, task.due.is_none(), set(None)),
            ],
        );
    }

    fn remind_menu(self: &Rc<Self>, id: i64, anchor: &gtk::Widget) {
        let Some(task) = self.task(id) else { return };
        let weak = Rc::downgrade(self);
        let set = |at: Option<NaiveTime>| {
            let weak = weak.clone();
            Box::new(move || {
                if let Some(this) = weak.upgrade() {
                    this.edit(id, None, |t| {
                        t.remind = at;
                        t.reminded = None;
                    });
                }
            }) as Box<dyn Fn()>
        };
        let time = |h| NaiveTime::from_hms_opt(h, 0, 0);
        let mut items = vec![Item::choice(
            &gettext("Off"),
            None,
            task.remind.is_none(),
            set(None),
        )];
        let presets = [9u32, 12, 14, 18];
        // A time picked by hand is listed, so the menu shows what is set.
        let mut times: Vec<NaiveTime> = presets.iter().filter_map(|h| time(*h)).collect();
        if let Some(at) = task.remind
            && !times.contains(&at)
        {
            times.push(at);
            times.sort();
        }
        for at in times {
            items.push(Item::choice(
                &mailrs_client::clock_format::time_text(at),
                None,
                task.remind == Some(at),
                set(Some(at)),
            ));
        }
        let pick = {
            let (weak, anchor) = (weak.clone(), anchor.downgrade());
            Box::new(move || {
                let (Some(this), Some(anchor)) = (weak.upgrade(), anchor.upgrade()) else {
                    return;
                };
                let current = task.remind;
                glib::idle_add_local_once(move || {
                    let weak = Rc::downgrade(&this);
                    menus::pick_time(&anchor, current, move |at| {
                        if let Some(this) = weak.upgrade() {
                            this.edit(id, None, |t| {
                                t.remind = Some(at);
                                t.reminded = None;
                            });
                        }
                    });
                });
            }) as Box<dyn Fn()>
        };
        items.push(Item::choice(
            &gettext("Pick a time\u{2026}"),
            None,
            false,
            pick,
        ));
        menus::popup(anchor, items);
    }

    /// Opens the Repeat menu of the open task, for the demo's screenshots.
    pub(super) fn demo_repeat(self: &Rc<Self>, id: i64) {
        let mut rows = Vec::new();
        let mut stack = vec![self.pane.body.clone().upcast::<gtk::Widget>()];
        while let Some(widget) = stack.pop() {
            if widget.has_css_class("tk-r") && widget.is::<gtk::Button>() {
                rows.push(widget.clone());
            }
            let mut child = widget.last_child();
            while let Some(c) = child {
                stack.push(c.clone());
                child = c.prev_sibling();
            }
        }
        if let Some(row) = rows.get(2) {
            self.repeat_menu(id, row);
        }
    }

    fn repeat_menu(self: &Rc<Self>, id: i64, anchor: &gtk::Widget) {
        let Some(task) = self.task(id) else { return };
        let weak = Rc::downgrade(self);
        let set = |repeat: Option<Repeat>| {
            let weak = weak.clone();
            Box::new(move || {
                if let Some(this) = weak.upgrade() {
                    this.edit(id, None, |t| t.repeat = repeat);
                }
            }) as Box<dyn Fn()>
        };
        let mut items = Vec::new();
        for repeat in [
            Repeat::Daily,
            Repeat::Weekly,
            Repeat::Monthly,
            Repeat::Yearly,
        ] {
            items.push(Item::choice(
                &words::repeat_words(repeat, task.due),
                None,
                task.repeat == Some(repeat),
                set(Some(repeat)),
            ));
        }
        items.push(Item::choice(
            &gettext("Never"),
            None,
            task.repeat.is_none(),
            set(None),
        ));
        menus::popup(anchor, items);
    }

    fn list_menu_for_task(self: &Rc<Self>, id: i64, anchor: &gtk::Widget) {
        let Some(task) = self.task(id) else { return };
        let lists = self.state.borrow().lists.clone();
        let weak = Rc::downgrade(self);
        let items = lists
            .into_iter()
            .map(|list| {
                let weak = weak.clone();
                let target = list.id;
                let name = list.name.clone();
                Item::choice(
                    &list.name,
                    None,
                    list.id == task.list_id,
                    Box::new(move || {
                        if let Some(this) = weak.upgrade() {
                            let words =
                                fill(&gettext("Moved to the list “{name}”"), &[("name", &name)]);
                            this.edit(id, Some(words), |t| t.list_id = target);
                        }
                    }),
                )
            })
            .collect();
        menus::popup(anchor, items);
    }

    /// The message a task came from, with Reply, Open Message and the
    /// switch that ticks the task when a reply goes out.
    fn message_card(self: &Rc<Self>, task: &Task) -> gtk::Box {
        let block = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .css_classes(["tk-block"])
            .build();
        block.append(&parts::label(&gettext("From this message"), &["tk-lbl"]));
        let card = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .css_classes(["tk-card", "tk-mail"])
            .overflow(gtk::Overflow::Hidden)
            .build();
        let Some(link) = &task.link else { return block };
        let head = gtk::Box::builder().spacing(7).css_classes(["tk-m"]).build();
        let avatar = parts::avatar(link.from.display(), 28, None);
        avatar.set_valign(gtk::Align::Start);
        head.append(&avatar);
        let text = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .hexpand(true)
            .build();
        let head_line = gtk::Box::builder().spacing(8).build();
        let from = dim_label(&words::party_words(link), &["tk-from"]);
        from.set_hexpand(true);
        head_line.append(&from);
        if let Some(at) = link.sent_at {
            head_line.append(&dim_label(
                &mailrs_client::format::relative_date(at, chrono::Local::now()),
                &["tk-when-small"],
            ));
        }
        text.append(&head_line);
        text.append(&dim_label(&link.subject, &["tk-subject"]));
        if !link.snippet.is_empty() {
            let snippet = dim_label(&link.snippet, &["tk-snippet"]);
            snippet.set_lines(2);
            snippet.set_ellipsize(gtk::pango::EllipsizeMode::End);
            text.append(&snippet);
        }
        head.append(&text);
        card.append(&head);
        let actions = gtk::Box::builder()
            .spacing(8)
            .css_classes(["tk-acts"])
            .build();
        let reply = gtk::Button::builder()
            .css_classes(["cts-btn", "tk-small"])
            .build();
        let reply_line = gtk::Box::builder().spacing(8).build();
        reply_line.append(&gtk::Image::from_icon_name("mail-reply-sender-symbolic"));
        reply_line.append(&gtk::Label::new(Some(&gettext("Reply"))));
        reply.set_child(Some(&reply_line));
        let open = gtk::Button::builder()
            .label(gettext("Open Message"))
            .css_classes(["cts-btn", "tk-small"])
            .build();
        actions.append(&reply);
        actions.append(&open);
        card.append(&actions);
        let (weak, id) = (Rc::downgrade(self), task.id);
        open.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                this.open_message(id, false);
            }
        });
        let (weak, id) = (Rc::downgrade(self), task.id);
        reply.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                this.open_message(id, true);
            }
        });
        // Mark done when I reply.
        let line = gtk::Box::builder()
            .spacing(13)
            .css_classes(["tk-r", "tk-switchrow"])
            .build();
        line.append(
            &gtk::Image::builder()
                .icon_name("penguin-mail-ct-ok-symbolic")
                .pixel_size(16)
                .css_classes(["tk-ric"])
                .build(),
        );
        line.append(
            &gtk::Label::builder()
                .label(gettext("Mark done when I reply"))
                .xalign(0.0)
                .hexpand(true)
                .css_classes(["tk-rl"])
                .build(),
        );
        let switch = gtk::Switch::builder()
            .active(task.done_on_reply)
            .valign(gtk::Align::Center)
            .css_classes(["cts-switch"])
            .build();
        crate::ui::name(&switch, &gettext("Mark done when I reply"));
        line.append(&switch);
        let sep = gtk::Box::builder().css_classes(["tk-rsep"]).build();
        card.append(&sep);
        card.append(&line);
        let (weak, id) = (Rc::downgrade(self), task.id);
        switch.connect_active_notify(move |switch| {
            let Some(this) = weak.upgrade() else { return };
            let on = switch.is_active();
            let changed = this.task(id).is_some_and(|t| t.done_on_reply != on);
            if changed {
                this.edit(id, None, |t| t.done_on_reply = on);
            }
        });
        block.append(&card);
        block
    }

    /// Opens the message a task came from in Mail, or says it is gone.
    fn open_message(self: &Rc<Self>, id: i64, reply: bool) {
        let Some(link) = self.task(id).and_then(|t| t.link) else {
            return;
        };
        let Some(account) = link.account_id else {
            return self.say_message_gone();
        };
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let thread = link.thread_id.clone();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let asked = thread.clone();
            let found = app
                .core
                .read(move |c| store::thread_exists(c, account, &asked))
                .await;
            let Some(this) = weak.upgrade() else { return };
            match found {
                Ok(true) => (this.hooks.open_thread)(account, thread, reply),
                _ => this.say_message_gone(),
            }
        });
    }

    fn say_message_gone(self: &Rc<Self>) {
        self.tell(
            &gettext("This message is gone. The task keeps the sender and the subject."),
            None,
        );
    }

    fn steps_block(self: &Rc<Self>, task: &Task) -> gtk::Box {
        let block = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .css_classes(["tk-block"])
            .build();
        block.append(&parts::label(&gettext("Steps"), &["tk-lbl"]));
        let id = task.id;
        for (at, step) in task.steps.iter().enumerate() {
            let line = gtk::Box::builder().css_classes(["tk-step"]).build();
            let ring = gtk::Image::builder()
                .icon_name("penguin-mail-ct-ok-symbolic")
                .pixel_size(12)
                .halign(gtk::Align::Center)
                .valign(gtk::Align::Center)
                .css_classes(["tk-ring", "step"])
                .build();
            if step.done {
                ring.add_css_class("on");
                line.add_css_class("on");
            }
            let tick = gtk::Button::builder()
                .child(&ring)
                .css_classes(["flat", "tk-ck", "tk-sck"])
                .build();
            crate::ui::name(&tick, &step.title);
            tick.update_state(&[gtk::accessible::State::Checked(if step.done {
                gtk::AccessibleTristate::True
            } else {
                gtk::AccessibleTristate::False
            })]);
            let weak = Rc::downgrade(self);
            tick.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    this.edit(id, None, |t| {
                        if let Some(step) = t.steps.get_mut(at) {
                            step.done = !step.done;
                        }
                    });
                }
            });
            line.append(&tick);
            line.append(
                &gtk::Label::builder()
                    .label(&step.title)
                    .xalign(0.0)
                    .hexpand(true)
                    .wrap(true)
                    .wrap_mode(gtk::pango::WrapMode::WordChar)
                    .css_classes(["tk-stitle"])
                    .build(),
            );
            let remove = gtk::Button::builder()
                .icon_name("penguin-mail-ct-x-symbolic")
                .tooltip_text(gettext("Remove step"))
                .valign(gtk::Align::Center)
                .css_classes(["flat", "circular", "tk-sx"])
                .build();
            crate::ui::name(
                &remove,
                &fill(&gettext("Remove step: {title}"), &[("title", &step.title)]),
            );
            let weak = Rc::downgrade(self);
            remove.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    this.edit(id, None, |t| {
                        if at < t.steps.len() {
                            t.steps.remove(at);
                        }
                    });
                }
            });
            line.append(&remove);
            block.append(&line);
        }
        let add = gtk::Box::builder()
            .css_classes(["tk-step", "tk-stepadd"])
            .build();
        add.append(&parts::icon("plus"));
        let entry = gtk::Entry::builder()
            .hexpand(true)
            .placeholder_text(gettext("Add a step"))
            .css_classes(["tk-stepentry"])
            .build();
        crate::ui::name(&entry, &gettext("Add a step"));
        add.append(&entry);
        let weak = Rc::downgrade(self);
        entry.connect_activate(move |entry| {
            let title = entry.text().trim().to_string();
            if title.is_empty() {
                return;
            }
            entry.set_text("");
            if let Some(this) = weak.upgrade() {
                this.edit(id, None, move |t| {
                    t.steps.push(Step {
                        id: 0,
                        title,
                        done: false,
                    });
                });
                // The new line takes the focus again, for the next step.
                glib::idle_add_local_once({
                    let weak = Rc::downgrade(&this);
                    move || {
                        if let Some(this) = weak.upgrade() {
                            this.focus_step_entry();
                        }
                    }
                });
            }
        });
        block.append(&add);
        block
    }

    fn focus_step_entry(&self) {
        if let Some(entry) = self.step_entry() {
            entry.grab_focus();
        }
    }

    /// The line new steps are typed in.
    fn step_entry(&self) -> Option<gtk::Entry> {
        let mut child = self.pane.body.first_child();
        while let Some(widget) = child {
            if let Some(entry) = find_entry(&widget) {
                return Some(entry);
            }
            child = widget.next_sibling();
        }
        None
    }

    /// Adds a step left typed but not entered, as the pane goes.
    pub(crate) fn commit_step(self: &Rc<Self>) {
        let Some(id) = self.pane.editing.borrow().as_ref().map(|e| e.id) else {
            return;
        };
        let Some(entry) = self.step_entry() else {
            return;
        };
        let title = entry.text().trim().to_string();
        let Some(before) = self.task(id).filter(|_| !title.is_empty()) else {
            return;
        };
        entry.set_text("");
        let mut after = before.clone();
        after.steps.push(Step {
            id: 0,
            title,
            done: false,
        });
        self.change_task(before, after, None);
    }

    fn notes_block(self: &Rc<Self>, task: &Task) -> (gtk::Box, gtk::TextView) {
        let block = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .css_classes(["tk-block"])
            .build();
        block.append(&parts::label(&gettext("Notes"), &["tk-lbl"]));
        let view = gtk::TextView::builder()
            .wrap_mode(gtk::WrapMode::WordChar)
            .vexpand(false)
            .valign(gtk::Align::Start)
            .css_classes(["tk-notes"])
            .build();
        view.buffer().set_text(&task.notes);
        crate::ui::name(&view, &gettext("Notes"));
        let focus = gtk::EventControllerFocus::new();
        let weak = Rc::downgrade(self);
        focus.connect_leave(move |_| {
            if let Some(this) = weak.upgrade() {
                this.commit_pane();
            }
        });
        view.add_controller(focus);
        fit_height(&view, 74, 320);
        block.append(&view);
        (block, view)
    }
}

fn task_due(this: &Rc<Tasks>, id: i64) -> Option<chrono::NaiveDate> {
    this.task(id).and_then(|t| t.due)
}

fn find_entry(widget: &gtk::Widget) -> Option<gtk::Entry> {
    if let Some(entry) = widget.downcast_ref::<gtk::Entry>()
        && entry.has_css_class("tk-stepentry")
    {
        return Some(entry.clone());
    }
    let mut child = widget.first_child();
    while let Some(c) = child {
        if let Some(found) = find_entry(&c) {
            return Some(found);
        }
        child = c.next_sibling();
    }
    None
}
