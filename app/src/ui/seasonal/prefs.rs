//! The Seasonal Touches groups on Preferences' Appearance page: three
//! switches, and a tile for each holiday with its scene, this year's
//! dates and a switch.

use std::rc::Rc;

use adw::prelude::*;
use chrono::{Datelike, NaiveDate};
use gtk::glib;
use mailrs_client::seasonal::{Holiday, Seasonal, SeasonalChange};
use mailrs_client::settings::Change;
use mailrs_domain::translate::{fill, gettext};

use super::canvas::{Canvas, Part};
use crate::app::App;

/// The two groups: the switches, and the holidays.
pub fn groups(app: &Rc<App>, seasonal: &Seasonal) -> [adw::PreferencesGroup; 2] {
    let switches = adw::PreferencesGroup::builder()
        .title(gettext("Seasonal Touches"))
        .description(gettext(
            "The penguin dresses up for a few days around each holiday. Your mail and what you send never change.",
        ))
        .build();
    let row = |title: String, subtitle: String, on: bool, change: fn(bool) -> SeasonalChange| {
        let row = adw::SwitchRow::builder()
            .title(title)
            .subtitle(&subtitle)
            .active(on)
            .build();
        row.add_css_class("preference-explanation");
        row.set_tooltip_text(Some(&subtitle));
        let weak = Rc::downgrade(app);
        row.connect_active_notify(move |row| {
            if let Some(app) = weak.upgrade() {
                app.change_settings(Change::Seasonal(change(row.is_active())));
            }
        });
        row
    };
    let touches = row(
        gettext("Seasonal Touches"),
        gettext("The dressed-up penguin, the season's color and a greeting"),
        seasonal.touches,
        SeasonalChange::Touches,
    );
    let colour = row(
        gettext("Use the Season's Color"),
        gettext("Off keeps your own accent color all year"),
        seasonal.colour,
        SeasonalChange::Colour,
    );
    let motion = row(
        gettext("Moving Decorations"),
        gettext("Snow, confetti and lanterns. Always still when the system asks for less motion"),
        seasonal.motion,
        SeasonalChange::Motion,
    );
    switches.add(&touches);
    switches.add(&colour);
    switches.add(&motion);

    let holidays = adw::PreferencesGroup::builder()
        .title(gettext("Holidays"))
        .description(gettext(
            "Dates follow each year's calendar. Turn off the ones you don't celebrate.",
        ))
        .build();
    let tiles = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .homogeneous(true)
        .min_children_per_line(2)
        .max_children_per_line(3)
        .row_spacing(10)
        .column_spacing(10)
        .build();
    for holiday in Holiday::ALL {
        tiles.append(&tile(app, holiday, !seasonal.off.contains(&holiday)));
    }
    holidays.add(&tiles);
    // Nothing below the master switch matters while it is off.
    for part in [
        colour.upcast_ref::<gtk::Widget>(),
        motion.upcast_ref(),
        holidays.upcast_ref(),
    ] {
        touches
            .bind_property("active", part, "sensitive")
            .sync_create()
            .build();
    }
    [switches, holidays]
}

fn tile(app: &Rc<App>, holiday: Holiday, on: bool) -> gtk::FlowBoxChild {
    let preview = Canvas::new(Part::Scene { width: 160.0 }, true);
    preview.set_holiday(Some(holiday));
    preview.set_halign(gtk::Align::Fill);
    preview.add_css_class("holiday-preview");
    let name = gtk::Label::builder()
        .label(holiday.name())
        .xalign(0.0)
        .css_classes(["heading"])
        .build();
    let dates = gtk::Label::builder()
        .label(dates_text(holiday, super::today()))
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
    switch.update_property(&[gtk::accessible::Property::Label(&holiday.name())]);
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
        if let Some(app) = weak.upgrade() {
            app.change_settings(Change::Seasonal(SeasonalChange::Holiday(
                holiday,
                switch.is_active(),
            )));
        }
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

/// "1 to 26 Dec", or with the year for a holiday whose dates move.
pub fn dates_text(holiday: Holiday, today: NaiveDate) -> String {
    dates_with(holiday, today, shown)
}

fn dates_with(
    holiday: Holiday,
    today: NaiveDate,
    shown: impl Fn(NaiveDate, &str) -> String,
) -> String {
    let Some((from, to)) = holiday.next_window(today) else {
        return String::new();
    };
    let month = |date: NaiveDate| shown(date, "%b");
    let day = |date: NaiveDate| shown(date, "%-d");
    let first = if from.month() == to.month() {
        day(from)
    } else {
        format!("{} {}", day(from), month(from))
    };
    let last = format!("{} {}", day(to), month(to));
    let range = fill(
        &gettext("{from} to {to}"),
        &[("from", first.as_str()), ("to", last.as_str())],
    );
    if holiday.moves() {
        let year = to.year().to_string();
        fill(
            &gettext("{dates} {year}"),
            &[("dates", range.as_str()), ("year", year.as_str())],
        )
    } else {
        range
    }
}

/// A date's part in the desktop's language, by a `strftime` pattern.
fn shown(date: NaiveDate, pattern: &str) -> String {
    glib::DateTime::from_local(
        date.year(),
        date.month() as i32,
        date.day() as i32,
        0,
        0,
        0.0,
    )
    .ok()
    .and_then(|d| d.format(pattern).ok())
    .map_or_else(String::new, |s| s.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_read_as_a_range_with_the_year_only_for_moving_holidays() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 20).unwrap();
        let english = |date: NaiveDate, pattern: &str| date.format(pattern).to_string();
        let dates = |holiday| dates_with(holiday, today, english);
        assert_eq!(dates(Holiday::Christmas), "1 to 26 Dec");
        assert_eq!(dates(Holiday::NewYear), "27 Dec to 2 Jan");
        assert_eq!(dates(Holiday::Easter), "21 to 29 Mar 2027");
        assert_eq!(dates(Holiday::LunarNewYear), "3 to 13 Feb 2027");
    }
}
