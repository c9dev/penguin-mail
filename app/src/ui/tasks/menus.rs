//! The small popovers of Tasks: a menu of choices, a name to type, a colour,
//! a date and a time.

use std::rc::Rc;

use adw::prelude::*;
use chrono::{Datelike, NaiveDate, NaiveTime, Timelike};
use gtk::glib;
use mailrs_domain::translate::gettext;

use mailrs_client::calendar::editor::colour_names;

/// One line of a menu.
pub(super) struct Item {
    label: String,
    icon: Option<&'static str>,
    hint: Option<String>,
    checked: bool,
    danger: bool,
    run: Rc<dyn Fn()>,
}

impl Item {
    pub fn plain(label: &str, icon: &'static str, run: Rc<dyn Fn()>) -> Item {
        Item {
            label: label.to_string(),
            icon: Some(icon),
            hint: None,
            checked: false,
            danger: false,
            run,
        }
    }

    pub fn danger(label: &str, icon: &'static str, run: Rc<dyn Fn()>) -> Item {
        Item {
            danger: true,
            ..Item::plain(label, icon, run)
        }
    }

    /// A choice among several, ticked when it is the current one.
    pub fn choice(label: &str, hint: Option<String>, checked: bool, run: Rc<dyn Fn()>) -> Item {
        Item {
            label: label.to_string(),
            icon: None,
            hint,
            checked,
            danger: false,
            run,
        }
    }
}

/// A popover on `anchor` that goes when it closes.
fn on(anchor: &gtk::Widget, child: &impl IsA<gtk::Widget>, label: &str) -> gtk::Popover {
    let popover = gtk::Popover::builder()
        .child(child)
        .has_arrow(false)
        .css_classes(["tk-pop"])
        .build();
    popover.set_parent(anchor);
    popover.update_property(&[gtk::accessible::Property::Label(label)]);
    popover.connect_closed(|popover| {
        let popover = popover.clone();
        // Its buttons hold the popover, so taking them out lets it go.
        glib::idle_add_local_once(move || {
            popover.unparent();
            popover.set_child(gtk::Widget::NONE);
        });
    });
    popover
}

/// Shows `items` under `anchor`, aligned to its end.
pub(super) fn popup(anchor: &gtk::Widget, items: Vec<Item>) {
    let column = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .css_classes(["tk-menu"])
        .build();
    let popover = on(anchor, &column, "");
    popover.set_position(gtk::PositionType::Bottom);
    for item in items {
        let row = gtk::Box::builder().spacing(12).build();
        if let Some(icon) = item.icon {
            row.append(&gtk::Image::from_icon_name(icon));
        } else {
            row.append(
                &gtk::Image::builder()
                    .icon_name("penguin-mail-ct-ok-symbolic")
                    .opacity(if item.checked { 1.0 } else { 0.0 })
                    .build(),
            );
        }
        row.append(
            &gtk::Label::builder()
                .label(&item.label)
                .xalign(0.0)
                .hexpand(true)
                .build(),
        );
        if let Some(hint) = &item.hint {
            row.append(
                &gtk::Label::builder()
                    .label(hint)
                    .css_classes(["tk-hint"])
                    .build(),
            );
        }
        let button = gtk::Button::builder()
            .child(&row)
            .css_classes(["flat", "tk-mi"])
            .build();
        if item.checked {
            button.add_css_class("on");
        }
        if item.danger {
            button.add_css_class("danger");
        }
        crate::ui::name(&button, &item.label);
        let (run, shown) = (item.run, popover.clone());
        button.connect_clicked(move |_| {
            shown.popdown();
            run();
        });
        column.append(&button);
    }
    popover.popup();
}

/// Asks for a name, in a popover with one field and one button.
pub(super) fn ask_name(
    anchor: &gtk::Widget,
    heading: &str,
    current: &str,
    verb: &str,
    done: impl Fn(String) + 'static,
) {
    let column = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(10)
        .css_classes(["tk-ask"])
        .build();
    column.append(
        &gtk::Label::builder()
            .label(heading)
            .xalign(0.0)
            .css_classes(["tk-ask-title"])
            .build(),
    );
    let entry = gtk::Entry::builder()
        .text(current)
        .max_length(80)
        .activates_default(false)
        .build();
    crate::ui::name(&entry, &gettext("Name"));
    let go = gtk::Button::builder()
        .label(verb)
        .halign(gtk::Align::End)
        .css_classes(["cts-btn", "yes"])
        .sensitive(!current.trim().is_empty())
        .build();
    column.append(&entry);
    column.append(&go);
    let popover = on(anchor, &column, heading);
    let (sent, shown) = (entry.clone(), popover.clone());
    let done = std::rc::Rc::new(done);
    let submit = {
        let done = done.clone();
        move || {
            let name = sent.text().trim().to_string();
            if !name.is_empty() {
                shown.popdown();
                done(name);
            }
        }
    };
    let submit = std::rc::Rc::new(submit);
    let again = submit.clone();
    go.connect_clicked(move |_| again());
    let again = submit.clone();
    entry.connect_activate(move |_| again());
    let button = go.clone();
    entry.connect_changed(move |entry| button.set_sensitive(!entry.text().trim().is_empty()));
    popover.popup();
    entry.grab_focus();
    entry.select_region(0, -1);
}

/// The eleven palette colours as round swatches; `chosen` runs with the
/// place of the one picked.
pub(super) fn pick_color(anchor: &gtk::Widget, current: usize, chosen: impl Fn(usize) + 'static) {
    let grid = gtk::FlowBox::builder()
        .max_children_per_line(6)
        .min_children_per_line(6)
        .selection_mode(gtk::SelectionMode::None)
        .row_spacing(6)
        .column_spacing(6)
        .css_classes(["tk-swatches"])
        .build();
    let popover = on(anchor, &grid, &gettext("Color"));
    let chosen = std::rc::Rc::new(chosen);
    for (index, name) in colour_names().into_iter().enumerate() {
        let swatch = gtk::Button::builder()
            .css_classes(["flat", "tk-swatch", &format!("tk-hue-{index}")])
            .tooltip_text(&name)
            .build();
        swatch.set_child(Some(
            &gtk::Image::builder()
                .icon_name("penguin-mail-ct-ok-symbolic")
                .pixel_size(14)
                .opacity(if index == current { 1.0 } else { 0.0 })
                .build(),
        ));
        crate::ui::name(&swatch, &name);
        let (shown, chosen) = (popover.clone(), chosen.clone());
        swatch.connect_clicked(move |_| {
            shown.popdown();
            chosen(index);
        });
        grid.append(&swatch);
    }
    popover.popup();
}

/// A month to pick a day from.
pub(super) fn pick_date(
    anchor: &gtk::Widget,
    current: Option<NaiveDate>,
    chosen: impl Fn(NaiveDate) + 'static,
) {
    let calendar = gtk::Calendar::builder()
        .css_classes(["tk-calendar"])
        .build();
    if let Some(day) = current {
        crate::ui::set_calendar_date(
            &calendar,
            &glib::DateTime::from_local(
                day.year(),
                day.month() as i32,
                day.day() as i32,
                0,
                0,
                0.0,
            )
            .unwrap_or_else(|_| glib::DateTime::now_local().expect("a clock")),
        );
    }
    let popover = on(anchor, &calendar, &gettext("Pick a date"));
    let shown = popover.clone();
    calendar.connect_day_selected(move |calendar| {
        let date = calendar.date();
        if let Some(day) =
            NaiveDate::from_ymd_opt(date.year(), date.month() as u32, date.day_of_month() as u32)
        {
            shown.popdown();
            chosen(day);
        }
    });
    popover.popup();
}

/// An hour and a minute to pick a time from.
pub(super) fn pick_time(
    anchor: &gtk::Widget,
    current: Option<NaiveTime>,
    chosen: impl Fn(NaiveTime) + 'static,
) {
    let now = current.unwrap_or_else(|| NaiveTime::from_hms_opt(9, 0, 0).unwrap_or_default());
    let hours = gtk::SpinButton::with_range(0.0, 23.0, 1.0);
    let minutes = gtk::SpinButton::with_range(0.0, 59.0, 5.0);
    for (spin, value) in [(&hours, now.hour()), (&minutes, now.minute())] {
        spin.set_value(f64::from(value));
        spin.set_wrap(true);
        spin.set_width_chars(2);
        spin.set_orientation(gtk::Orientation::Vertical);
        spin.connect_output(|spin| {
            spin.set_text(&format!("{:02}", spin.value() as u32));
            glib::Propagation::Stop
        });
    }
    crate::ui::name(&hours, &gettext("Hour"));
    crate::ui::name(&minutes, &gettext("Minute"));
    let row = gtk::Box::builder()
        .spacing(8)
        .halign(gtk::Align::Center)
        .build();
    row.append(&hours);
    row.append(&gtk::Label::new(Some(":")));
    row.append(&minutes);
    let set = gtk::Button::builder()
        .label(gettext("Set"))
        .halign(gtk::Align::End)
        .css_classes(["cts-btn", "yes"])
        .build();
    let column = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .css_classes(["tk-ask"])
        .build();
    column.append(&row);
    column.append(&set);
    let popover = on(anchor, &column, &gettext("Pick a time"));
    let shown = popover.clone();
    set.connect_clicked(move |_| {
        if let Some(at) = NaiveTime::from_hms_opt(hours.value() as u32, minutes.value() as u32, 0) {
            shown.popdown();
            chosen(at);
        }
    });
    popover.popup();
}
