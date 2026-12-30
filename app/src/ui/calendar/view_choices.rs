//! The popover that lists calendar views with a check on the current one:
//! the view of days' own, under its toggle, and the header's drop-down.
//! A popover of its own rather than a menu model, which would draw a
//! radio dot before each entry where the design has a check after it.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use mailrs_client::calendar::shown;

struct Row {
    name: &'static str,
    button: gtk::Button,
    check: gtk::Image,
}

pub struct ViewChoices {
    pub popover: gtk::Popover,
    list: gtk::Box,
    rows: Rc<RefCell<Vec<Row>>>,
    picked: Rc<dyn Fn(&'static str)>,
}

impl ViewChoices {
    /// A popover that calls `picked` with the name of the entry pressed.
    pub fn new(picked: impl Fn(&'static str) + 'static) -> ViewChoices {
        let list = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .accessible_role(gtk::AccessibleRole::Menu)
            .build();
        let popover = gtk::Popover::builder()
            .child(&list)
            .has_arrow(false)
            .css_classes(["view-choices"])
            .build();
        let rows: Rc<RefCell<Vec<Row>>> = Rc::default();
        // The keyboard starts on the entry that is checked.
        let marked = Rc::downgrade(&rows);
        popover.connect_map(move |_| {
            let Some(rows) = marked.upgrade() else { return };
            let checked = rows
                .borrow()
                .iter()
                .find(|row| row.check.opacity() > 0.0)
                .map(|row| row.button.clone());
            if let Some(button) = checked {
                button.grab_focus();
            }
        });
        ViewChoices {
            popover,
            list,
            rows,
            picked: Rc::new(picked),
        }
    }

    /// Lists `names`, the entries [`shown::offered`] and
    /// [`shown::DAY_NAMES`] hold.
    pub fn set_names(&self, names: &[&'static str]) {
        for row in self.rows.take() {
            self.list.remove(&row.button);
        }
        let rows = names
            .iter()
            .map(|&name| {
                let label = gtk::Label::builder()
                    .label(shown::toggle_label(name))
                    .xalign(0.0)
                    .hexpand(true)
                    .build();
                let check = gtk::Image::builder()
                    .icon_name("object-select-symbolic")
                    .accessible_role(gtk::AccessibleRole::Presentation)
                    .opacity(0.0)
                    .build();
                let line = gtk::Box::new(gtk::Orientation::Horizontal, 12);
                line.append(&label);
                line.append(&check);
                let button = gtk::Button::builder()
                    .child(&line)
                    .css_classes(["flat"])
                    .accessible_role(gtk::AccessibleRole::MenuItemRadio)
                    .build();
                crate::ui::name(&button, &shown::toggle_label(name));
                let (popover, picked) = (self.popover.downgrade(), Rc::clone(&self.picked));
                button.connect_clicked(move |_| {
                    if let Some(popover) = popover.upgrade() {
                        popover.popdown();
                    }
                    picked(name);
                });
                self.list.append(&button);
                Row {
                    name,
                    button,
                    check,
                }
            })
            .collect();
        self.rows.replace(rows);
    }

    /// Checks the entry named `name`.
    pub fn mark(&self, name: &str) {
        for row in self.rows.borrow().iter() {
            let on = row.name == name;
            row.check.set_opacity(if on { 1.0 } else { 0.0 });
            row.button
                .update_state(&[gtk::accessible::State::Checked(match on {
                    true => gtk::AccessibleTristate::True,
                    false => gtk::AccessibleTristate::False,
                })]);
        }
    }
}
