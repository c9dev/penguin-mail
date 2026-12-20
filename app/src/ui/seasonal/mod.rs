//! Seasonal touches: the garland along the top of a column, the scene in
//! the empty reading pane and in an empty inbox, the greeting toast, and
//! the hatted icon. `mailrs_client::seasonal` decides which holiday it
//! is; this draws it.
//!
//! The art is cut from the approved mockup by `scripts/seasonal-art.mjs`
//! into trees of moving groups and static pictures (`app/data/seasonal`).
//! [`canvas::Canvas`] draws one in `snapshot`, so no web view is involved,
//! and drops its textures when it has been off screen for a while.

pub mod anim;
pub mod art;
pub mod canvas;
pub mod prefs;

use std::sync::OnceLock;

use adw::prelude::*;
use chrono::{Local, NaiveDate};
use gtk::{gdk, glib};
use mailrs_client::seasonal::{Holiday, Seasonal};
use mailrs_domain::translate::gettext;

use canvas::{Canvas, Part};

/// A date to treat as today, for checking the art out of season. Read
/// only by debug builds and by the demo.
static FORCED: OnceLock<Option<NaiveDate>> = OnceLock::new();

/// Reads `PENGUIN_MAIL_TODAY` (`YYYY-MM-DD`) once, in a debug build or
/// the demo.
pub fn init(demo: bool) {
    FORCED.get_or_init(|| {
        (demo || cfg!(debug_assertions))
            .then(|| std::env::var("PENGUIN_MAIL_TODAY").ok())
            .flatten()
            .and_then(|text| NaiveDate::parse_from_str(&text, "%Y-%m-%d").ok())
    });
}

/// Today's local date.
pub fn today() -> NaiveDate {
    FORCED
        .get()
        .copied()
        .flatten()
        .unwrap_or_else(|| Local::now().date_naive())
}

/// The holiday dressing the window now.
pub fn current(seasonal: &Seasonal) -> Option<Holiday> {
    seasonal.today(today())
}

const CLASSES: [&str; 8] = [
    "seasonal",
    "season-colour",
    "season-christmas",
    "season-newyear",
    "season-lunar",
    "season-valentine",
    "season-easter",
    "season-halloween",
];

/// Puts the season on a window as style classes: `seasonal`, the
/// holiday's own, and `season-colour` when its accent applies. style.css
/// reads them.
pub fn mark(window: &impl IsA<gtk::Widget>, seasonal: &Seasonal) {
    for class in CLASSES {
        window.remove_css_class(class);
    }
    if let Some(holiday) = current(seasonal) {
        window.add_css_class("seasonal");
        window.add_css_class(&format!("season-{}", holiday.key()));
        if seasonal.colour {
            window.add_css_class("season-colour");
        }
    }
}

/// What a page above an empty list or pane says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Words {
    /// The reading pane with nothing open.
    Reading,
    /// An inbox with nothing in it.
    Zero,
}

/// The scene, a greeting and a line under it: the page that replaces an
/// empty pane's status page in season.
pub struct Page {
    pub widget: gtk::Box,
    canvas: Canvas,
    heading: gtk::Label,
    line: gtk::Label,
    words: Words,
}

impl Page {
    pub fn new(words: Words) -> Page {
        let width = match words {
            Words::Reading | Words::Zero => 300.0,
        };
        let canvas = Canvas::new(Part::Scene { width }, false);
        canvas.set_halign(gtk::Align::Center);
        canvas.set_hexpand(true);
        canvas.set_margin_bottom(2);
        let heading = gtk::Label::builder()
            .wrap(true)
            .justify(gtk::Justification::Center)
            .css_classes(match words {
                Words::Reading => ["season-heading"],
                Words::Zero => ["season-heading-small"],
            })
            .build();
        let line = gtk::Label::builder()
            .wrap(true)
            .justify(gtk::Justification::Center)
            .css_classes(["season-line"])
            .build();
        let widget = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .valign(gtk::Align::Center)
            .halign(gtk::Align::Center)
            .margin_start(20)
            .margin_end(20)
            .css_classes(["season-page"])
            .build();
        widget.append(&canvas);
        widget.append(&heading);
        widget.append(&line);
        Page {
            widget,
            canvas,
            heading,
            line,
            words,
        }
    }

    pub fn set(&self, holiday: Option<Holiday>, motion: bool) {
        self.canvas.set_holiday(holiday);
        self.canvas.set_motion(motion);
        let Some(holiday) = holiday else { return };
        match self.words {
            Words::Reading => {
                self.heading.set_label(&holiday.greeting());
                self.line
                    .set_label(&gettext("Pick a conversation to read it."));
            }
            Words::Zero => {
                self.heading.set_label(&holiday.all_caught_up());
                self.line
                    .set_label(&gettext("Nothing new in your inboxes."));
            }
        }
    }

    /// One burst of confetti: the inbox has just emptied.
    pub fn burst(&self) {
        self.canvas.burst();
    }
}

/// A garland hung over the top of a column, and the room it takes: it
/// wraps the column's header, adding space above it while a holiday is on.
pub struct Garland {
    pub widget: gtk::Overlay,
    room: gtk::Revealer,
    canvas: Canvas,
    holiday: std::cell::Cell<Option<Holiday>>,
    allowed: std::cell::Cell<bool>,
}

/// The height the garland needs above a header, in pixels.
const ROOM: i32 = 34;

impl Garland {
    pub fn wrap(header: &impl IsA<gtk::Widget>) -> Garland {
        let room = gtk::Revealer::builder()
            .transition_type(gtk::RevealerTransitionType::SlideDown)
            .transition_duration(250)
            .child(&gtk::Box::builder().height_request(ROOM).build())
            .build();
        let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
        column.append(&room);
        column.append(header);
        let canvas = Canvas::new(Part::Garland, false);
        canvas.set_valign(gtk::Align::Start);
        canvas.set_halign(gtk::Align::Fill);
        canvas.set_visible(false);
        let widget = gtk::Overlay::builder().child(&column).build();
        widget.add_overlay(&canvas);
        Garland {
            widget,
            room,
            canvas,
            holiday: std::cell::Cell::new(None),
            allowed: std::cell::Cell::new(true),
        }
    }

    /// Dresses the column for `holiday`, or strips it.
    pub fn set(&self, holiday: Option<Holiday>, motion: bool) {
        self.holiday.set(holiday);
        self.canvas.set_motion(motion);
        self.show();
    }

    /// Whether the column is one the garland shows on right now: the
    /// list's only while the window is narrow.
    pub fn allow(&self, allowed: bool) {
        self.allowed.set(allowed);
        self.show();
    }

    fn show(&self) {
        let holiday = self.holiday.get().filter(|_| self.allowed.get());
        self.canvas.set_holiday(holiday);
        self.canvas.set_visible(holiday.is_some());
        self.room.set_reveal_child(holiday.is_some());
    }
}

/// The hatted mark for `holiday` as a texture `size` pixels wide, drawn
/// on a thread of its own, or none if it could not be drawn.
pub async fn icon_texture(holiday: Holiday, size: i32) -> Option<gdk::Texture> {
    crate::ui::texture::off_thread(crate::ui::texture::WAIT, move || {
        let path = format!(
            "/io/github/c9dev/PenguinMail/seasonal/icon-{}.svg",
            holiday.key()
        );
        let pixbuf =
            gtk::gdk_pixbuf::Pixbuf::from_resource_at_scale(&path, size, size * 326 / 316, true)
                .map_err(
                    |err| tracing::warn!(%path, error = %err, "could not draw the hatted icon"),
                )
                .ok()?;
        Some(art::texture_of(&pixbuf))
    })
    .await
    .flatten()
}

/// The hatted mark in an image `size` pixels wide, filled in once drawn.
pub fn icon_image(holiday: Holiday, size: i32) -> gtk::Image {
    let image = gtk::Image::builder()
        .pixel_size(size)
        .accessible_role(gtk::AccessibleRole::Presentation)
        .build();
    let weak = image.downgrade();
    glib::spawn_future_local(async move {
        let scale = weak.upgrade().map_or(1, |image| image.scale_factor());
        let texture = icon_texture(holiday, size * scale).await;
        if let (Some(image), Some(texture)) = (weak.upgrade(), texture) {
            image.set_paintable(Some(&texture));
            image.set_pixel_size(size);
        }
    });
    image
}

/// The greeting toast: the hatted mark, the words and a Turn Off button.
pub fn greeting(holiday: Holiday, turn_off: impl Fn() + 'static) -> adw::Toast {
    let row = gtk::Box::builder().spacing(10).build();
    row.append(&icon_image(holiday, 30));
    row.append(
        &gtk::Label::builder()
            .label(holiday.toast())
            .wrap(true)
            .max_width_chars(34)
            .build(),
    );
    let toast = adw::Toast::builder()
        .custom_title(&row)
        .button_label(gettext("Turn Off"))
        .timeout(8)
        .build();
    toast.connect_button_clicked(move |_| turn_off());
    toast
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_forced_date_must_read_as_a_calendar_day() {
        assert_eq!(
            NaiveDate::parse_from_str("2026-12-25", "%Y-%m-%d").ok(),
            NaiveDate::from_ymd_opt(2026, 12, 25)
        );
        assert!(NaiveDate::parse_from_str("tomorrow", "%Y-%m-%d").is_err());
    }
}
