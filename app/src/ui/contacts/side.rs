//! The sidebar of the Contacts mode: Lists, Groups and Accounts.

use std::rc::Rc;

use adw::prelude::*;
use mailrs_domain::translate::gettext;

use super::{Contacts, List, parts};
use mailrs_client::contacts::lists;

impl Contacts {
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
        let (current, side) = {
            let state = self.state.borrow();
            let settings = self.app.upgrade().map(|a| a.settings());
            let vip = |e: &str| settings.as_ref().is_some_and(|s| s.is_vip(e));
            (
                state.list.clone().unwrap_or(List::All),
                lists::sidebar(&state.data, &vip, &|a| self.reads(a)),
            )
        };
        let nav = |label: &str, count: Option<String>, tip: &str, list: List, current: &List| {
            let row = gtk::Box::builder().spacing(8).build();
            let name = gtk::Label::builder()
                .label(label)
                .xalign(0.0)
                .hexpand(true)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .build();
            row.append(&name);
            if let Some(count) = count {
                row.append(
                    &gtk::Label::builder()
                        .label(count)
                        .css_classes(["cts-n"])
                        .build(),
                );
            }
            self.nav_button(row, tip, label, list, current)
        };
        self.side_box
            .append(&parts::label(&gettext("Lists"), &["cts-kicker"]));
        for line in side.lists {
            self.side_box.append(&nav(
                &line.title,
                Some(line.count.to_string()),
                &line.tip,
                line.list,
                &current,
            ));
        }
        if !side.groups.is_empty() {
            self.side_box
                .append(&parts::label(&gettext("Groups"), &["cts-kicker"]));
            for group in side.groups {
                self.side_box.append(&nav(
                    &group.title,
                    Some(group.count.to_string()),
                    "",
                    group.list,
                    &current,
                ));
            }
        }
        self.side_box
            .append(&parts::label(&gettext("Accounts"), &["cts-kicker"]));
        for line in side.accounts {
            let account = line.id;
            let on = line.can_turn_off;
            let row = gtk::Box::builder().spacing(8).build();
            let dot = parts::dot(account);
            dot.set_valign(gtk::Align::Start);
            dot.set_margin_top(5);
            row.append(&dot);
            let text = gtk::Box::builder()
                .orientation(gtk::Orientation::Vertical)
                .hexpand(true)
                .build();
            text.append(&gtk::Label::builder().label(&line.short).xalign(0.0).build());
            text.append(
                &gtk::Label::builder()
                    .label(&line.email)
                    .xalign(0.0)
                    .ellipsize(gtk::pango::EllipsizeMode::End)
                    .css_classes(["cts-small"])
                    .build(),
            );
            row.append(&text);
            if let Some(word) = &line.word {
                row.append(
                    &gtk::Label::builder()
                        .label(word)
                        .valign(gtk::Align::Start)
                        .css_classes(["cts-n"])
                        .build(),
                );
            }
            let button = self.nav_button(row, "", &line.spoken, line.list.clone(), &current);
            button.add_css_class("stack");
            if on {
                // A right-click, or the menu key, offers Turn Off Contacts.
                let popover = gtk::Popover::new();
                let item = gtk::Button::builder()
                    .label(gettext("Turn Off Contacts"))
                    .css_classes(["flat"])
                    .build();
                popover.set_child(Some(&item));
                popover.set_parent(&button);
                let weak = Rc::downgrade(self);
                let shown = popover.clone();
                item.connect_clicked(move |_| {
                    shown.popdown();
                    if let Some(this) = weak.upgrade()
                        && let Some(owner) = this
                            .state
                            .borrow()
                            .data
                            .accounts
                            .iter()
                            .find(|a| a.id == account)
                            .cloned()
                    {
                        this.turn_off(owner);
                    }
                });
                let click = gtk::GestureClick::builder().button(3).build();
                let shown = popover.clone();
                click.connect_pressed(move |_, _, _, _| shown.popup());
                button.add_controller(click);
                button.connect_destroy(move |_| popover.unparent());
            }
            self.side_box.append(&button);
        }
    }

    fn nav_button(
        self: &Rc<Self>,
        child: gtk::Box,
        tip: &str,
        spoken: &str,
        list: List,
        current: &List,
    ) -> gtk::ToggleButton {
        let button = gtk::ToggleButton::builder()
            .child(&child)
            .active(&list == current)
            .css_classes(["cts-nav"])
            .build();
        if !tip.is_empty() {
            button.set_tooltip_text(Some(tip));
        }
        super::super::name(&button, spoken);
        let weak = Rc::downgrade(self);
        button.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                this.show_list(list.clone());
            }
        });
        button
    }
}
