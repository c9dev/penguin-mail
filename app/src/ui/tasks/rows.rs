//! The list of tasks: the rows, their headings, the ticking and what the
//! list says when it is empty.

use std::rc::Rc;

use adw::prelude::*;
use chrono::NaiveDate;
use gtk::glib;
use mailrs_client::tasks::group::Group;
use mailrs_client::tasks::words;
use mailrs_domain::translate::{fill, fill_plural, gettext};
use mailrs_store::tasks::Task;

use super::{Filter, Tasks, group_words, hue_of, item_row, visible};
use crate::ui::contacts::parts;

/// The heading drawn above the first task of a group.
#[derive(Clone, PartialEq)]
pub(super) struct Heading {
    pub group: Group,
    pub label: String,
    pub sub: Option<String>,
}

/// One row of the list, ready to draw.
#[derive(Clone, PartialEq)]
pub(super) struct RowData {
    pub task: Task,
    pub heading: Option<Heading>,
    /// The list's name and its place in the palette.
    pub list: Option<(String, usize)>,
    /// The list shows in the row unless the view is that list.
    pub show_list: bool,
    /// Today's own tasks need no date: the heading says it.
    pub hide_today: bool,
    /// The first row of a group has no line above it.
    pub first: bool,
    pub today: NaiveDate,
}

impl Tasks {
    /// Builds the rows for the state and puts them in the model, touching
    /// only the rows that changed so a row fading out is left alone.
    pub(super) fn rebuild(self: &Rc<Self>) {
        let new = {
            let state = self.state.borrow();
            let mut previous = None;
            visible(&state)
                .into_iter()
                .enumerate()
                .map(|(at, (group, task))| {
                    let opens = group.is_some() && group != previous;
                    previous = group;
                    let list = state
                        .lists
                        .iter()
                        .find(|l| l.id == task.list_id)
                        .map(|l| (l.name.clone(), hue_of(&l.color)));
                    let heading = group.filter(|_| opens).map(|group| Heading {
                        group,
                        label: group_words(group),
                        sub: (group == Group::Tomorrow).then(|| {
                            mailrs_client::calendar_words::full_date_words(words::after(
                                state.today,
                                1,
                            ))
                        }),
                    });
                    RowData {
                        first: at == 0 || heading.is_some(),
                        heading,
                        list,
                        show_list: !matches!(state.filter, Filter::List(_)),
                        hide_today: state.filter == Filter::Today,
                        task,
                        today: state.today,
                    }
                })
                .collect::<Vec<_>>()
        };
        let old = std::mem::replace(&mut self.state.borrow_mut().rows, new.clone());
        let mut prefix = 0;
        while prefix < old.len() && prefix < new.len() && old[prefix] == new[prefix] {
            prefix += 1;
        }
        let mut suffix = 0;
        while suffix < old.len() - prefix
            && suffix < new.len() - prefix
            && old[old.len() - 1 - suffix] == new[new.len() - 1 - suffix]
        {
            suffix += 1;
        }
        let added: Vec<glib::BoxedAnyObject> = new[prefix..new.len() - suffix]
            .iter()
            .cloned()
            .map(glib::BoxedAnyObject::new)
            .collect();
        self.store.splice(
            (prefix) as u32,
            (old.len() - prefix - suffix) as u32,
            &added,
        );
        self.draw_status();
        self.draw_head();
    }

    /// Says why the list is empty, or shows it.
    fn draw_status(&self) {
        let (empty, filter, searching, coming, today) = {
            let state = self.state.borrow();
            let coming = state
                .tasks
                .iter()
                .filter(|t| !t.is_done() && t.due.is_some_and(|d| d > state.today))
                .count();
            (
                state.rows.is_empty(),
                state.filter,
                state.query.as_deref().is_some_and(|q| !q.is_empty()),
                coming,
                state.filter == Filter::Today,
            )
        };
        self.list_stack
            .set_visible_child_name(if empty { "status" } else { "rows" });
        if !empty {
            return;
        }
        let (title, body) = if searching {
            (
                gettext("No task matches"),
                gettext("Try a word from the task, or the name of the person who wrote to you."),
            )
        } else if today {
            (
                gettext("Nothing left for today"),
                match coming {
                    0 => gettext("Add a task above, or make one from a message."),
                    n => fill_plural(
                        "{count} task is coming up.",
                        "{count} tasks are coming up.",
                        n,
                        &[("count", &n.to_string())],
                    ),
                },
            )
        } else if filter == Filter::Done {
            (
                gettext("Nothing done yet"),
                gettext("Tasks you tick off stay here for 30 days."),
            )
        } else {
            (
                gettext("No tasks here"),
                gettext("Add one above, or press Add Task on a message."),
            )
        };
        self.status_title.set_label(&title);
        self.status_body.set_label(&body);
        self.status_button.set_label(&gettext("Show Upcoming"));
        self.status_button
            .set_visible(today && coming > 0 && !searching);
    }

    pub(super) fn wire_rows(self: &Rc<Self>, factory: &gtk::SignalListItemFactory) {
        let weak = Rc::downgrade(self);
        factory.connect_setup(move |_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().expect("list items");
            let holder = gtk::Box::builder()
                .orientation(gtk::Orientation::Vertical)
                .css_classes(["tk-item"])
                .build();
            // GTK hands the same widget to another task as the list scrolls,
            // so the pointer asks the row which task it holds now.
            let motion = gtk::EventControllerMotion::new();
            let (this, held) = (weak.clone(), item.downgrade());
            motion.connect_enter(move |_, _, _| {
                let id = held
                    .upgrade()
                    .and_then(|item| item.item())
                    .and_then(|o| item_row(&o))
                    .map(|row| row.task.id);
                if let Some(this) = this.upgrade() {
                    this.state.borrow_mut().hover = id;
                    this.mark_rows();
                }
            });
            let this = weak.clone();
            motion.connect_leave(move |_| {
                if let Some(this) = this.upgrade() {
                    this.state.borrow_mut().hover = None;
                    this.mark_rows();
                }
            });
            holder.add_controller(motion);
            item.set_child(Some(&holder));
        });
        let weak = Rc::downgrade(self);
        factory.connect_bind(move |_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().expect("list items");
            let (Some(this), Some(holder), Some(row)) = (
                weak.upgrade(),
                item.child().and_downcast::<gtk::Box>(),
                item.item().as_ref().and_then(item_row),
            ) else {
                return;
            };
            this.fill_row(&holder, &row);
            item.set_accessible_label(&this.row_spoken(&row));
            this.state
                .borrow_mut()
                .shown
                .insert(row.task.id, holder.upcast_ref::<gtk::Widget>().downgrade());
        });
        let weak = Rc::downgrade(self);
        factory.connect_unbind(move |_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().expect("list items");
            let (Some(this), Some(row)) = (weak.upgrade(), item.item().as_ref().and_then(item_row))
            else {
                return;
            };
            let mut state = this.state.borrow_mut();
            // A row bound again elsewhere keeps its entry.
            let same = state
                .shown
                .get(&row.task.id)
                .and_then(|w| w.upgrade())
                .is_some_and(|w| item.child().is_some_and(|c| c == w));
            if same {
                state.shown.remove(&row.task.id);
            }
        });
        let weak = Rc::downgrade(self);
        self.view.connect_activate(move |_, at| {
            let Some(this) = weak.upgrade() else { return };
            let row = this.store.item(at).as_ref().and_then(item_row);
            if let Some(row) = row {
                this.open_task(row.task.id);
            }
        });
    }

    /// What a screen reader says for the row.
    fn row_spoken(&self, row: &RowData) -> String {
        let mut said = vec![row.task.title.clone()];
        if row.task.is_done() {
            said.push(gettext("Done"));
        } else if let Some(due) = row.task.due {
            said.push(words::due_words(Some(due), row.today));
        }
        if let Some((name, _)) = &row.list {
            said.push(name.clone());
        }
        if let Some(link) = &row.task.link {
            said.push(words::party_words(link));
        }
        said.join(", ")
    }

    fn fill_row(self: &Rc<Self>, holder: &gtk::Box, row: &RowData) {
        while let Some(child) = holder.first_child() {
            holder.remove(&child);
        }
        holder.remove_css_class("leaving");
        holder.remove_css_class("open");
        holder.remove_css_class("active");
        holder.remove_css_class("after-active");
        if self.state.borrow().open == Some(row.task.id) {
            holder.add_css_class("open");
        }
        let task = &row.task;
        if let Some(heading) = &row.heading {
            holder.append(&self.heading_widget(heading));
        }
        let line = gtk::Box::builder().css_classes(["tk-task"]).build();
        if task.is_done() {
            line.add_css_class("done");
        }
        let hue = row.list.as_ref().map_or(0, |(_, hue)| *hue);
        line.append(&self.circle(task, hue));
        let text = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .hexpand(true)
            .valign(gtk::Align::Start)
            .css_classes(["tk-text"])
            .build();
        text.append(
            &gtk::Label::builder()
                .label(&task.title)
                .xalign(0.0)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .single_line_mode(true)
                .css_classes(["tk-name"])
                .build(),
        );
        if let Some(meta) = self.meta_widget(row) {
            text.append(&meta);
        }
        line.append(&text);
        let late = !task.is_done() && task.due.is_some_and(|d| d < row.today);
        let when = if task.is_done() || (row.hide_today && task.due == Some(row.today)) {
            String::new()
        } else {
            words::due_words(task.due, row.today)
        };
        let when = gtk::Label::builder()
            .label(&when)
            .valign(gtk::Align::Start)
            .halign(gtk::Align::End)
            .css_classes(["tk-when"])
            .visible(!when.is_empty())
            .build();
        if late {
            when.add_css_class("late");
        }
        line.append(&when);

        let overlay = gtk::Overlay::builder().child(&line).build();
        if !task.is_done() {
            overlay.add_overlay(&self.quick_actions(task, row.today));
        }
        let column = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .build();
        if !row.first {
            column.append(&gtk::Box::builder().css_classes(["tk-sep"]).build());
        }
        column.append(&overlay);
        let revealer = gtk::Revealer::builder()
            .transition_type(gtk::RevealerTransitionType::SlideUp)
            .transition_duration(200)
            .reveal_child(true)
            .child(&column)
            .build();
        holder.append(&revealer);
    }

    fn heading_widget(self: &Rc<Self>, heading: &Heading) -> gtk::Box {
        let bar = gtk::Box::builder().css_classes(["tk-group"]).build();
        let title = parts::label(&heading.label, &["tk-group-title"]);
        title.set_wrap(false);
        if heading.group == Group::Overdue {
            title.add_css_class("late");
        }
        bar.append(&title);
        if let Some(sub) = &heading.sub {
            let sub = parts::label(sub, &["tk-group-sub"]);
            sub.set_wrap(false);
            sub.set_ellipsize(gtk::pango::EllipsizeMode::End);
            bar.append(&sub);
        }
        bar.append(&gtk::Box::builder().hexpand(true).build());
        if heading.group == Group::Overdue {
            let button = gtk::Button::builder()
                .label(gettext("Move to Today"))
                .css_classes(["flat", "tk-link"])
                .valign(gtk::Align::Center)
                .build();
            let weak = Rc::downgrade(self);
            button.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    this.overdue_to_today();
                }
            });
            bar.append(&button);
        }
        bar
    }

    /// The round tick. The button is 32 px for the pointer and the finger;
    /// the ring inside it is 20.
    pub(super) fn circle(self: &Rc<Self>, task: &Task, hue: usize) -> gtk::Button {
        let ring = gtk::Image::builder()
            .icon_name("penguin-mail-ct-ok-symbolic")
            .pixel_size(14)
            .halign(gtk::Align::Center)
            .valign(gtk::Align::Center)
            .css_classes(["tk-ring", &format!("tk-hue-{hue}")])
            .build();
        if task.is_done() {
            ring.add_css_class("on");
        }
        let button = gtk::Button::builder()
            .child(&ring)
            .valign(gtk::Align::Start)
            .css_classes(["flat", "tk-ck"])
            .tooltip_text(if task.is_done() {
                gettext("Mark not done")
            } else {
                gettext("Mark done")
            })
            .build();
        crate::ui::name(
            &button,
            &fill(
                &if task.is_done() {
                    gettext("Mark not done: {title}")
                } else {
                    gettext("Mark done: {title}")
                },
                &[("title", &task.title)],
            ),
        );
        let (weak, id) = (Rc::downgrade(self), task.id);
        button.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                this.tick(id);
            }
        });
        button
    }

    fn meta_widget(&self, row: &RowData) -> Option<gtk::Box> {
        let task = &row.task;
        let meta = gtk::Box::builder()
            .spacing(14)
            .overflow(gtk::Overflow::Hidden)
            .css_classes(["tk-meta"])
            .build();
        let item = |icon: Option<&str>, hue: Option<usize>, text: &str, shrink: bool| {
            let item = gtk::Box::builder().spacing(6).build();
            if let Some(icon) = icon {
                item.append(&gtk::Image::builder().icon_name(icon).pixel_size(13).build());
            }
            if let Some(hue) = hue {
                item.append(
                    &gtk::Box::builder()
                        .valign(gtk::Align::Center)
                        .css_classes(["tk-dot", &format!("tk-hue-{hue}")])
                        .build(),
                );
            }
            item.append(
                &gtk::Label::builder()
                    .label(text)
                    .ellipsize(if shrink {
                        gtk::pango::EllipsizeMode::End
                    } else {
                        gtk::pango::EllipsizeMode::None
                    })
                    .single_line_mode(true)
                    .build(),
            );
            item
        };
        let mut any = false;
        if let Some(link) = &task.link {
            meta.append(&item(
                Some("penguin-mail-ct-mail-symbolic"),
                None,
                &words::party_words(link),
                true,
            ));
            any = true;
        }
        if row.show_list
            && let Some((name, hue)) = &row.list
        {
            meta.append(&item(None, Some(*hue), name, true));
            any = true;
        }
        if let Some(at) = task.remind {
            meta.append(&item(
                Some("alarm-symbolic"),
                None,
                &mailrs_client::clock_format::time_text(at),
                false,
            ));
            any = true;
        }
        if let Some(repeat) = task.repeat {
            meta.append(&item(
                Some("penguin-mail-repeat-symbolic"),
                None,
                &words::repeat_words(repeat, task.due),
                false,
            ));
            any = true;
        }
        if !task.steps.is_empty() {
            let done = task.steps.iter().filter(|s| s.done).count();
            meta.append(&item(
                Some("view-list-bullet-symbolic"),
                None,
                &fill(
                    &gettext("{done} of {total}"),
                    &[
                        ("done", &done.to_string()),
                        ("total", &task.steps.len().to_string()),
                    ],
                ),
                false,
            ));
            any = true;
        }
        any.then_some(meta)
    }

    /// The buttons that show on hover and on the keyboard focus: Move to
    /// Tomorrow, and Change Date.
    fn quick_actions(self: &Rc<Self>, task: &Task, today: NaiveDate) -> gtk::Box {
        let bar = gtk::Box::builder()
            .halign(gtk::Align::End)
            .valign(gtk::Align::Start)
            .css_classes(["tk-hov"])
            .build();
        let id = task.id;
        if task.due != Some(words::after(today, 1)) {
            let button = gtk::Button::builder()
                .icon_name("go-next-symbolic")
                .tooltip_text(gettext("Move to Tomorrow"))
                .css_classes(["flat", "circular"])
                .build();
            crate::ui::name(
                &button,
                &fill(
                    &gettext("Move to tomorrow: {title}"),
                    &[("title", &task.title)],
                ),
            );
            let weak = Rc::downgrade(self);
            button.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    let tomorrow = words::after(this.state.borrow().today, 1);
                    this.move_to(id, Some(tomorrow));
                }
            });
            bar.append(&button);
        }
        let date = gtk::Button::builder()
            .icon_name("penguin-mail-calendar-symbolic")
            .tooltip_text(gettext("Change Date"))
            .css_classes(["flat", "circular"])
            .build();
        crate::ui::name(
            &date,
            &fill(&gettext("Change date: {title}"), &[("title", &task.title)]),
        );
        let (weak, current) = (Rc::downgrade(self), task.due);
        date.connect_clicked(move |button| {
            let Some(this) = weak.upgrade() else { return };
            let weak = Rc::downgrade(&this);
            super::menus::pick_date(button.upcast_ref(), current, move |day| {
                if let Some(this) = weak.upgrade() {
                    this.move_to(id, Some(day));
                }
            });
        });
        bar.append(&date);
        bar
    }

    /// Marks the open and the hovered rows, and the row after each, so no
    /// line shows above or below them.
    pub(super) fn mark_rows(&self) {
        let state = self.state.borrow();
        let active = |id: i64| state.open == Some(id) || state.hover == Some(id);
        let ids: Vec<i64> = state.rows.iter().map(|r| r.task.id).collect();
        for (at, id) in ids.iter().enumerate() {
            let Some(holder) = state.shown.get(id).and_then(|w| w.upgrade()) else {
                continue;
            };
            let set = |class: &str, on: bool| match on {
                true => holder.add_css_class(class),
                false => holder.remove_css_class(class),
            };
            set("open", state.open == Some(*id));
            set("active", active(*id));
            set("after-active", at > 0 && active(ids[at - 1]));
        }
    }

    /// Draws one row's tick now, before the store has answered.
    pub(super) fn mark_row(self: &Rc<Self>, id: i64) {
        let holder = self.state.borrow().shown.get(&id).and_then(|w| w.upgrade());
        let (Some(holder), Some(row)) = (
            holder.and_downcast::<gtk::Box>(),
            self.state
                .borrow()
                .rows
                .iter()
                .find(|r| r.task.id == id)
                .cloned(),
        ) else {
            return;
        };
        let mut row = row;
        if let Some(task) = self.task(id) {
            row.task = task;
        }
        // Redraw in place: the model still holds the open row, so the
        // widget is not rebuilt by GTK while it fades.
        self.fill_row(&holder, &row);
    }
}

/// Starts closing a row up, which slides the rows below it up.
pub(super) fn close_up(holder: &gtk::Widget) {
    let mut child = holder.first_child();
    while let Some(widget) = child {
        if let Some(revealer) = widget.downcast_ref::<gtk::Revealer>() {
            revealer.set_reveal_child(false);
        }
        child = widget.next_sibling();
    }
}
