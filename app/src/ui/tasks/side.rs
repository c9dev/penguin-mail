//! The sidebar of the Tasks place: the task views, then the lists under one
//! heading, with New List at the end and a menu on each list.

use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;
use mailrs_client::tasks::change;
use mailrs_client::tasks::page::{Filter, Nav, hue_of};
use mailrs_domain::translate::gettext;
use mailrs_store::tasks as store;

use super::menus::{self, Item};
use super::Tasks;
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
        let (current, views, lists) = {
            let page = &self.state.borrow().page;
            (page.filter, page.views(), page.list_rows())
        };
        self.side_box
            .append(&gtk::Box::builder().height_request(2).build());
        for view in &views {
            let icon = match view.filter {
                Filter::Today => "penguin-mail-today-symbolic",
                Filter::Upcoming => "penguin-mail-calendar-symbolic",
                Filter::FromMail => "penguin-mail-ct-mail-symbolic",
                Filter::Done => "penguin-mail-task-symbolic",
                Filter::All | Filter::List(_) => "view-list-bullet-symbolic",
            };
            let lead = gtk::Image::builder().icon_name(icon).pixel_size(16).build();
            self.append_nav(lead.upcast(), view, current);
        }
        self.side_box
            .append(&parts::label(&gettext("Lists"), &["tk-kicker"]));
        for list in &lists {
            let dot = gtk::Box::builder()
                .valign(gtk::Align::Center)
                .halign(gtk::Align::Start)
                .margin_start(4)
                .css_classes(["tk-dot", &format!("tk-hue-{}", list.hue.unwrap_or(0))])
                .build();
            let lead = gtk::Box::builder().width_request(16).build();
            lead.append(&dot);
            self.append_nav(lead.upcast(), list, current);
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
        nav: &Nav,
        current: Filter,
    ) {
        let row = gtk::Box::builder().spacing(12).build();
        row.append(&lead);
        row.append(
            &gtk::Label::builder()
                .label(&nav.label)
                .xalign(0.0)
                .hexpand(true)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .build(),
        );
        if nav.count > 0 {
            row.append(
                &gtk::Label::builder()
                    .label(nav.count.to_string())
                    .css_classes(["tk-n"])
                    .build(),
            );
        }
        let button = gtk::ToggleButton::builder()
            .child(&row)
            .active(nav.filter == current)
            .css_classes(["tk-nav"])
            .build();
        crate::ui::name(&button, &nav.spoken);
        let filter = nav.filter;
        let weak = Rc::downgrade(self);
        button.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                this.show_filter(filter);
            }
        });
        if let Filter::List(id) = nav.filter {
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
            Rc::new(move || {
                if let (Some(this), Some(anchor)) = (weak.upgrade(), anchor.upgrade()) {
                    // The menu has closed by now; the next step opens on the same row.
                    glib::idle_add_local_once(move || action(&this, id, &anchor));
                }
            }) as Rc<dyn Fn()>
        };
        let delete = {
            let weak = weak.clone();
            Rc::new(move || {
                if let Some(this) = weak.upgrade() {
                    this.delete_list(id);
                }
            }) as Rc<dyn Fn()>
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
                this.run(
                    move |c| change::new_list(c, &name),
                    |this, id| {
                        this.reload_then(move |this| this.show_filter(Filter::List(id)));
                    },
                );
            },
        );
    }

    pub(super) fn rename_list(self: &Rc<Self>, id: i64, anchor: &gtk::Widget) {
        let Some(list) = self.state.borrow().page.list(id).cloned() else {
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
                let list = list.clone();
                this.run(
                    move |c| change::rename_list(c, &list, &name),
                    |this, said| {
                        this.reload();
                        this.tell_said(said);
                    },
                );
            },
        );
    }

    pub(super) fn color_list(self: &Rc<Self>, id: i64, anchor: &gtk::Widget) {
        let Some(list) = self.state.borrow().page.list(id).cloned() else {
            return;
        };
        let weak = Rc::downgrade(self);
        menus::pick_color(anchor, hue_of(&list.color), move |hue| {
            let Some(this) = weak.upgrade() else { return };
            let list = list.clone();
            this.run(
                move |c| change::color_list(c, &list, hue),
                |this, ()| this.reload(),
            );
        });
    }

    /// Deletes a list. A list that holds tasks asks first and says how many
    /// go; Undo brings the list and all its tasks back.
    pub(super) fn delete_list(self: &Rc<Self>, id: i64) {
        let (list, question) = {
            let page = &self.state.borrow().page;
            let Some(list) = page.list(id) else {
                return;
            };
            (list.clone(), page.delete_question(id))
        };
        let weak = Rc::downgrade(self);
        let go = move || {
            let Some(this) = weak.upgrade() else { return };
            this.run(
                move |c| change::delete_list(c, &list),
                |this, said| {
                    // The page moves off the list once it has read again.
                    this.reload();
                    this.tell_said(said);
                },
            );
        };
        let Some(asked) = question else {
            return go();
        };
        let question = confirm(&asked.heading, &asked.body, &asked.delete, Tone::Destructive);
        let parent = self.page.clone();
        glib::spawn_future_local(async move {
            if question.ask(&parent).await {
                go();
            }
        });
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
                    state.page.lists = lists;
                    state.page.tasks = tasks;
                }
                then(&this);
            }
        });
    }
}
