//! The Seasonal Touches groups on Preferences' Appearance page: three
//! switches, and a tile for each holiday with its scene, this year's
//! dates and a switch.

use std::rc::Rc;

use adw::prelude::*;
use mailrs_client::preferences::pane::Row;
use mailrs_client::settings::Change;
use mailrs_client::seasonal::{Seasonal, look};

use super::canvas::{Canvas, Part};
use crate::app::App;

/// The two groups: the switches, and the holidays.
pub fn groups(app: &Rc<App>, seasonal: &Seasonal) -> [adw::PreferencesGroup; 2] {
    let words = look::switches(seasonal);
    let switches = adw::PreferencesGroup::builder()
        .title(words.title.unwrap_or_default())
        .description(words.description.unwrap_or_default())
        .build();
    let mut rows = Vec::new();
    for row in words.rows {
        let Row::Switch {
            key,
            title,
            line,
            on,
            ..
        } = row
        else {
            continue;
        };
        let subtitle = line.unwrap_or_default();
        let row = adw::SwitchRow::builder()
            .title(title)
            .subtitle(&subtitle)
            .active(on)
            .build();
        row.add_css_class("preference-explanation");
        row.set_tooltip_text(Some(&subtitle));
        let weak = Rc::downgrade(app);
        row.connect_active_notify(move |row| change(&weak, &key, row.is_active()));
        switches.add(&row);
        rows.push(row);
    }

    let words = look::holidays(seasonal, look::today());
    let holidays = adw::PreferencesGroup::builder()
        .title(words.title)
        .description(words.description)
        .build();
    let tiles = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .homogeneous(true)
        .min_children_per_line(2)
        .max_children_per_line(3)
        .row_spacing(10)
        .column_spacing(10)
        .build();
    for holiday in words.tiles {
        tiles.append(&tile(app, holiday));
    }
    holidays.add(&tiles);
    // Nothing below the master switch matters while it is off. The page is
    // not built again when a switch turns, so the widgets follow it.
    if let Some((touches, below)) = rows.split_first() {
        let below = below
            .iter()
            .map(|row| row.upcast_ref::<gtk::Widget>())
            .chain([holidays.upcast_ref()]);
        for part in below {
            touches
                .bind_property("active", part, "sensitive")
                .sync_create()
                .build();
        }
    }
    [switches, holidays]
}

/// Applies what a switch's key says it changes.
fn change(app: &std::rc::Weak<App>, key: &str, on: bool) {
    if let (Some(app), Some(change)) = (app.upgrade(), look::switched(key, on)) {
        app.change_settings(Change::Seasonal(change));
    }
}

fn tile(app: &Rc<App>, tile: look::Tile) -> gtk::FlowBoxChild {
    let look::Tile {
        holiday,
        key,
        name: title,
        dates,
        on,
    } = tile;
    let preview = Canvas::new(Part::Scene { width: 160.0 }, true);
    preview.set_holiday(Some(holiday));
    preview.set_halign(gtk::Align::Fill);
    preview.add_css_class("holiday-preview");
    let name = gtk::Label::builder()
        .label(&title)
        .xalign(0.0)
        .css_classes(["heading"])
        .build();
    let dates = gtk::Label::builder()
        .label(dates)
        .xalign(0.0)
        .wrap(true)
        .css_classes(["caption", "season-line"])
        .build();
    let words = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .hexpand(true)
        .valign(gtk::Align::Center)
        .build();
    words.append(&name);
    words.append(&dates);
    let switch = gtk::Switch::builder()
        .active(on)
        .valign(gtk::Align::Center)
        .build();
    switch.update_property(&[gtk::accessible::Property::Label(&title)]);
    let caption = gtk::Box::builder()
        .spacing(8)
        .margin_start(10)
        .margin_end(8)
        .margin_top(8)
        .margin_bottom(10)
        .build();
    caption.append(&words);
    caption.append(&switch);
    let card = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .css_classes(["holiday-tile", "card"])
        .overflow(gtk::Overflow::Hidden)
        .build();
    card.append(&preview);
    card.append(&caption);
    grey(&card, !on);
    let weak = Rc::downgrade(app);
    let tile = card.downgrade();
    switch.connect_active_notify(move |switch| {
        if let Some(card) = tile.upgrade() {
            grey(&card, !switch.is_active());
        }
        change(&weak, &key, switch.is_active());
    });
    gtk::FlowBoxChild::builder()
        .child(&card)
        .focusable(false)
        .build()
}

/// Greys a tile while its holiday is off.
fn grey(card: &gtk::Box, off: bool) {
    if off {
        card.add_css_class("off");
    } else {
        card.remove_css_class("off");
    }
}
