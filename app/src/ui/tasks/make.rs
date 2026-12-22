//! The New Task popover: a name, a day and a list, filled from a message.

use std::rc::Rc;

use adw::prelude::*;
use chrono::{Datelike, NaiveDate};
use gtk::glib;
use mailrs_client::tasks::suggest::Suggested;
use mailrs_client::tasks::words;
use mailrs_domain::translate::gettext;
use mailrs_store::tasks::{Link, Task};

use super::{Tasks, now_millis};
use crate::ui::contacts::parts;

impl Tasks {
    /// Opens the New Task popover on `anchor`, filled by `suggested`, for a
    /// task that will keep `link`.
    pub fn new_task_popover(
        self: &Rc<Self>,
        anchor: &gtk::Widget,
        link: Link,
        suggested: Suggested,
    ) {
        let anchor = anchor.clone();
        // The lists may not be read yet when the page was never opened.
        self.reload_then(move |this| {
            this.build_new_task(&anchor, link, suggested);
        });
    }

    fn build_new_task(self: &Rc<Self>, anchor: &gtk::Widget, link: Link, suggested: Suggested) {
        let today = self.state.borrow().today;
        let lists = self.state.borrow().lists.clone();
        let column = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .css_classes(["tk-make"])
            .build();
        column.append(&parts::label(&gettext("New Task"), &["tk-make-title"]));
        column.append(&parts::label(&gettext("Task"), &["tk-lbl"]));
        let name = gtk::Entry::builder()
            .text(&suggested.title)
            .max_length(300)
            .build();
        crate::ui::name(&name, &gettext("Task"));
        column.append(&name);

        column.append(&parts::label(&gettext("Due"), &["tk-lbl"]));
        let due = std::rc::Rc::new(std::cell::Cell::new(suggested.due));
        let pills = adw::WrapBox::builder()
            .child_spacing(6)
            .line_spacing(6)
            .build();
        // The day the message names comes first when it is not one of the
        // usual choices, so it shows as chosen.
        let monday = (2..=8)
            .map(|days| words::after(today, days))
            .find(|day| day.weekday() == chrono::Weekday::Mon)
            .unwrap_or(today);
        let mut choices: Vec<(String, Option<NaiveDate>)> = vec![
            (gettext("Today"), Some(today)),
            (gettext("Tomorrow"), Some(words::after(today, 1))),
            (words::due_words(Some(monday), today), Some(monday)),
            (gettext("No date"), None),
        ];
        if let Some(day) = suggested.due
            && !choices.iter().any(|(_, d)| *d == Some(day))
        {
            choices.insert(
                0,
                (mailrs_client::format::short_date(day, today), Some(day)),
            );
        }
        let buttons: Vec<gtk::ToggleButton> = choices
            .iter()
            .map(|(label, day)| {
                let on = due.get() == *day;
                let button = gtk::ToggleButton::builder()
                    .label(label)
                    .active(on)
                    .css_classes(["tk-pill"])
                    .build();
                pills.append(&button);
                button
            })
            .collect();
        for (at, button) in buttons.iter().enumerate() {
            let others: Vec<_> = buttons.iter().map(|b| b.downgrade()).collect();
            let (due, day) = (due.clone(), choices[at].1);
            button.connect_clicked(move |button| {
                if button.is_active() {
                    due.set(day);
                    for other in others.iter().filter_map(|b| b.upgrade()) {
                        if &other != button {
                            other.set_active(false);
                        }
                    }
                } else if due.get() == day {
                    button.set_active(true);
                }
            });
        }
        column.append(&pills);
        if let Some(why) = &suggested.why {
            column.append(&parts::label(why, &["tk-why"]));
        }

        column.append(&parts::label(&gettext("List"), &["tk-lbl"]));
        let names: Vec<&str> = lists.iter().map(|l| l.name.as_str()).collect();
        let first = gettext("Tasks");
        let model = gtk::StringList::new(&if names.is_empty() {
            vec![first.as_str()]
        } else {
            names
        });
        let list = gtk::DropDown::builder().model(&model).build();
        crate::ui::name(&list, &gettext("List"));
        column.append(&list);

        let foot = gtk::Box::builder()
            .spacing(8)
            .halign(gtk::Align::End)
            .css_classes(["tk-make-foot"])
            .build();
        let cancel = parts::button(&gettext("Cancel"), &[]);
        let add = parts::button(&gettext("Add Task"), &["yes"]);
        foot.append(&cancel);
        foot.append(&add);
        column.append(&foot);

        let popover = gtk::Popover::builder()
            .child(&column)
            .has_arrow(false)
            .css_classes(["tk-pop"])
            .build();
        popover.set_parent(anchor);
        popover.connect_closed(|p| {
            let p = p.clone();
            // Its buttons hold the popover, so taking them out lets it go.
            glib::idle_add_local_once(move || {
                p.unparent();
                p.set_child(gtk::Widget::NONE);
            });
        });
        let shown = popover.clone();
        cancel.connect_clicked(move |_| shown.popdown());
        let (shown, weak) = (popover.clone(), Rc::downgrade(self));
        let go = move |name: &gtk::Entry, list: &gtk::DropDown| {
            let title = name.text().trim().to_string();
            if title.is_empty() {
                return;
            }
            let Some(this) = weak.upgrade() else { return };
            let list_id = lists.get(list.selected() as usize).map_or(0, |l| l.id);
            let mut task = Task::new(list_id, &title, now_millis());
            task.due = due.get();
            task.link = Some(link.clone());
            task.done_on_reply = suggested.done_on_reply;
            shown.popdown();
            this.make_task(task);
        };
        let go = Rc::new(go);
        let (g, n, l) = (go.clone(), name.clone(), list.clone());
        add.connect_clicked(move |_| g(&n, &l));
        let l = list.clone();
        name.connect_activate(move |n| go(n, &l));
        popover.popup();
        name.grab_focus();
    }
}
