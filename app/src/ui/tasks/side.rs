//! The sidebar of the Tasks place: the task views, then the lists under one
//! heading, with New List at the end and a menu on each list.

use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;
use mailrs_client::format::palette_name;
use mailrs_domain::translate::{fill, fill_plural, gettext};
use mailrs_store::tasks::{self as store, List};

use super::menus::{self, Item};
use super::{Filter, Tasks, hue_color, hue_of};
use crate::ui::confirm::{Tone, confirm};
use crate::ui::contacts::parts;

impl Tasks {
    /// Draws the sidebar again, keeping the keyboard where it was.
    pub(super) fn draw_side(self: &Rc<Self>) {
        let holder = self.side_box.upcast_ref::<gtk::Widget>();
        let at = parts::focus_path(holder);
        self.draw_side_now();
        parts::refocus(holder, at);
    }

    fn draw_side_now(self: &Rc<Self>) {
        while let Some(child) = self.side_box.first_child() {
            self.side_box.remove(&child);
        }
        let (current, lists, counts) = {
            let state = self.state.borrow();
            let open = |f: &dyn Fn(&mailrs_store::tasks::Task) -> bool| {
                state.tasks.iter().filter(|t| !t.is_done() && f(t)).count()
            };
            let today = state.today;
            (
                state.filter,
                state.lists.clone(),
                [
                    open(&|t| t.due.is_some_and(|d| d <= today)),
                    open(&|t| t.due.is_some_and(|d| d > today)),
                    open(&|_| true),
                    open(&|t| t.link.is_some()),
                ],
            )
        };
        self.side_box
            .append(&gtk::Box::builder().height_request(2).build());
        for (filter, icon, label, count) in [
            (
                Filter::Today,
                "penguin-mail-today-symbolic",
                gettext("Today"),
                Some(counts[0]),
            ),
            (
                Filter::Upcoming,
                "penguin-mail-calendar-symbolic",
                gettext("Upcoming"),
                Some(counts[1]),
            ),
            (
                Filter::All,
                "view-list-bullet-symbolic",
                gettext("All Tasks"),
                Some(counts[2]),
            ),
            (
                Filter::FromMail,
                "penguin-mail-ct-mail-symbolic",
                gettext("From Mail"),
                Some(counts[3]),
            ),
            (
                Filter::Done,
                "penguin-mail-task-symbolic",
                gettext("Done"),
                None,
            ),
        ] {
            let lead = gtk::Image::builder().icon_name(icon).pixel_size(16).build();
            self.append_nav(lead.upcast(), &label, count, filter, current, None);
        }
        self.side_box
            .append(&parts::label(&gettext("Lists"), &["tk-kicker"]));
        for list in &lists {
            let count = self
                .state
                .borrow()
                .tasks
                .iter()
                .filter(|t| !t.is_done() && t.list_id == list.id)
                .count();
            let dot = gtk::Box::builder()
                .valign(gtk::Align::Center)
                .halign(gtk::Align::Start)
                .margin_start(4)
                .css_classes(["tk-dot", &format!("tk-hue-{}", hue_of(&list.color))])
                .build();
            let lead = gtk::Box::builder().width_request(16).build();
            lead.append(&dot);
            self.append_nav(
                lead.upcast(),
                &list.name,
                Some(count),
                Filter::List(list.id),
                current,
                Some(list.id),
            );
        }
        let new = gtk::Button::builder()
            .css_classes(["flat", "tk-newlist"])
            .build();
        let content = gtk::Box::builder().spacing(12).build();
        content.append(&parts::icon("plus"));
        content.append(&gtk::Label::new(Some(&gettext("New List"))));
        new.set_child(Some(&content));
        crate::ui::name(&new, &gettext("New List"));
        let weak = Rc::downgrade(self);
        new.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                this.new_list();
            }
        });
        self.side_box.append(&new);
    }

    fn append_nav(
        self: &Rc<Self>,
        lead: gtk::Widget,
        label: &str,
        count: Option<usize>,
        filter: Filter,
        current: Filter,
        list: Option<i64>,
    ) {
        let row = gtk::Box::builder().spacing(12).build();
        row.append(&lead);
        row.append(
            &gtk::Label::builder()
                .label(label)
                .xalign(0.0)
                .hexpand(true)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .build(),
        );
        if let Some(count) = count.filter(|n| *n > 0) {
            row.append(
                &gtk::Label::builder()
                    .label(count.to_string())
                    .css_classes(["tk-n"])
                    .build(),
            );
        }
        let button = gtk::ToggleButton::builder()
            .child(&row)
            .active(filter == current)
            .css_classes(["tk-nav"])
            .build();
        let spoken = match count {
            Some(n) if n > 0 => fill_plural(
                "{name}, {count} task",
                "{name}, {count} tasks",
                n,
                &[("name", label), ("count", &n.to_string())],
            ),
            _ => label.to_string(),
        };
        crate::ui::name(&button, &spoken);
        let weak = Rc::downgrade(self);
        button.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                this.show_filter(filter);
            }
        });
        if let Some(id) = list {
            self.attach_list_menu(&button, id);
        }
        self.side_box.append(&button);
    }

    /// A right-click, the Menu key and Shift+F10 open the list's menu.
    fn attach_list_menu(self: &Rc<Self>, button: &gtk::ToggleButton, id: i64) {
        let click = gtk::GestureClick::builder().button(3).build();
        let (weak, anchor) = (Rc::downgrade(self), button.downgrade());
        click.connect_pressed(move |_, _, _, _| {
            if let (Some(this), Some(anchor)) = (weak.upgrade(), anchor.upgrade()) {
                this.list_menu(id, anchor.upcast_ref());
            }
        });
        button.add_controller(click);
        let keys = gtk::EventControllerKey::new();
        let (weak, anchor) = (Rc::downgrade(self), button.downgrade());
        keys.connect_key_pressed(move |_, key, _, modifiers| {
            use gtk::gdk::{Key, ModifierType};
            let asked = key == Key::Menu
                || (key == Key::F10 && modifiers.contains(ModifierType::SHIFT_MASK));
            if let (true, Some(this), Some(anchor)) = (asked, weak.upgrade(), anchor.upgrade()) {
                this.list_menu(id, anchor.upcast_ref());
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        button.add_controller(keys);
    }

    /// Rename, Color and Delete.
    pub(super) fn list_menu(self: &Rc<Self>, id: i64, anchor: &gtk::Widget) {
        let weak = Rc::downgrade(self);
        let at = |action: fn(&Rc<Tasks>, i64, &gtk::Widget)| {
            let (weak, anchor) = (weak.clone(), anchor.downgrade());
            Box::new(move || {
                if let (Some(this), Some(anchor)) = (weak.upgrade(), anchor.upgrade()) {
                    // The menu has closed by now; the next step opens on the same row.
                    glib::idle_add_local_once(move || action(&this, id, &anchor));
                }
            }) as Box<dyn Fn()>
        };
        let delete = {
            let weak = weak.clone();
            Box::new(move || {
                if let Some(this) = weak.upgrade() {
                    this.delete_list(id);
                }
            }) as Box<dyn Fn()>
        };
        menus::popup(
            anchor,
            vec![
                Item::plain(
                    &gettext("Rename"),
                    "document-edit-symbolic",
                    at(|t, id, a| t.rename_list(id, a)),
                ),
                Item::plain(
                    &gettext("Color"),
                    "penguin-mail-tag-symbolic",
                    at(|t, id, a| t.color_list(id, a)),
                ),
                Item::danger(&gettext("Delete"), "user-trash-symbolic", delete),
            ],
        );
    }

    /// A name for the new list, asked in a small popover on the New List row.
    pub(super) fn new_list(self: &Rc<Self>) {
        let anchor: gtk::Widget = self
            .side_box
            .last_child()
            .unwrap_or_else(|| self.side_box.clone().upcast());
        let anchor = if anchor.is_visible() && anchor.is_mapped() {
            anchor
        } else {
            self.more_button.clone().upcast()
        };
        let weak = Rc::downgrade(self);
        menus::ask_name(
            &anchor,
            &gettext("New List"),
            "",
            &gettext("Create"),
            move |name| {
                let Some(this) = weak.upgrade() else { return };
                let next = this.state.borrow().lists.len();
                let list = List {
                    id: 0,
                    name,
                    color: hue_color(next).to_string(),
                    position: 0,
                };
                this.run(
                    move |c| store::save_list(c, &list),
                    |this, id| {
                        this.reload_then(move |this| this.show_filter(Filter::List(id)));
                    },
                );
            },
        );
    }

    pub(super) fn rename_list(self: &Rc<Self>, id: i64, anchor: &gtk::Widget) {
        let Some(list) = self
            .state
            .borrow()
            .lists
            .iter()
            .find(|l| l.id == id)
            .cloned()
        else {
            return;
        };
        let weak = Rc::downgrade(self);
        let current = list.name.clone();
        menus::ask_name(
            anchor,
            &gettext("Rename List"),
            &current,
            &gettext("Rename"),
            move |name| {
                let Some(this) = weak.upgrade() else { return };
                let before = list.clone();
                let after = List {
                    name,
                    ..list.clone()
                };
                this.run(
                    move |c| store::save_list(c, &after).map(|_| ()),
                    move |this, ()| {
                        this.reload();
                        this.tell(
                            &fill(&gettext("Renamed to “{name}”"), &[("name", &before.name)]),
                            None,
                        );
                    },
                );
            },
        );
    }

    pub(super) fn color_list(self: &Rc<Self>, id: i64, anchor: &gtk::Widget) {
        let Some(list) = self
            .state
            .borrow()
            .lists
            .iter()
            .find(|l| l.id == id)
            .cloned()
        else {
            return;
        };
        let weak = Rc::downgrade(self);
        menus::pick_color(anchor, hue_of(&list.color), move |hue| {
            let Some(this) = weak.upgrade() else { return };
            let after = List {
                color: hue_color(hue).to_string(),
                ..list.clone()
            };
            this.run(
                move |c| store::save_list(c, &after).map(|_| ()),
                |this, ()| this.reload(),
            );
        });
    }

    /// Deletes a list. A list that holds tasks asks first and says how many
    /// go; Undo brings the list and all its tasks back.
    pub(super) fn delete_list(self: &Rc<Self>, id: i64) {
        let (name, count) = {
            let state = self.state.borrow();
            let Some(list) = state.lists.iter().find(|l| l.id == id) else {
                return;
            };
            let count = state.tasks.iter().filter(|t| t.list_id == id).count();
            (list.name.clone(), count)
        };
        let weak = Rc::downgrade(self);
        let go = move || {
            let Some(this) = weak.upgrade() else { return };
            this.run(
                move |c| store::delete_list(c, id),
                move |this, removed| {
                    if this.state.borrow().filter == Filter::List(id) {
                        this.state.borrow_mut().filter = Filter::Today;
                    }
                    this.reload();
                    this.tell(
                        &fill(&gettext("Deleted the list “{name}”"), &[("name", &name)]),
                        Some(Box::new(move |this| {
                            this.run(
                                move |c| store::restore(c, removed),
                                |this, ()| this.reload(),
                            )
                        })),
                    );
                },
            );
        };
        if count == 0 {
            return go();
        }
        let question = confirm(
            &fill(
                &gettext("Delete “{name}”?"),
                &[("name", &self.list_name(id))],
            ),
            &fill_plural(
                "The {count} task in this list is deleted with it. You can undo this right after.",
                "The {count} tasks in this list are deleted with it. You can undo this right after.",
                count,
                &[("count", &count.to_string())],
            ),
            &gettext("Delete"),
            Tone::Destructive,
        );
        let parent = self.page.clone();
        glib::spawn_future_local(async move {
            if question.ask(&parent).await {
                go();
            }
        });
    }

    fn list_name(&self, id: i64) -> String {
        self.state
            .borrow()
            .lists
            .iter()
            .find(|l| l.id == id)
            .map(|l| l.name.clone())
            .unwrap_or_default()
    }

    /// Reads the store again and then runs `then`, once the lists are in.
    pub(super) fn reload_then(self: &Rc<Self>, then: impl FnOnce(&Rc<Self>) + 'static) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let loaded = app
                .core
                .read(|c| Ok((store::lists(c)?, store::tasks(c)?)))
                .await;
            let Some(this) = weak.upgrade() else { return };
            if let Ok((lists, tasks)) = loaded {
                {
                    let mut state = this.state.borrow_mut();
                    state.lists = lists;
                    state.tasks = tasks;
                }
                then(&this);
            }
        });
    }
}

/// The names of the palette colours, for the picker.
pub(super) fn color_names() -> Vec<String> {
    (0..mailrs_domain::calendar::EVENT_COLORS.len())
        .map(palette_name_for)
        .collect()
}

fn palette_name_for(index: usize) -> String {
    // Google's own names for the eleven event colours, as the calendar's editor says them.
    [
        gettext("Lavender"),
        gettext("Sage"),
        gettext("Grape"),
        gettext("Flamingo"),
        gettext("Banana"),
        gettext("Tangerine"),
        gettext("Peacock"),
        gettext("Graphite"),
        gettext("Blueberry"),
        gettext("Basil"),
        gettext("Tomato"),
    ]
    .get(index)
    .cloned()
    .unwrap_or_else(|| palette_name(index))
}
