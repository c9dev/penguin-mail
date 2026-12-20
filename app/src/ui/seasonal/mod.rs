//! Seasonal touches: the penguin in the sidebar's corner, the scene in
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

use std::cell::{Cell, RefCell};
use std::rc::Rc;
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

/// The dressed-up penguin that peeks over the top edge of the sidebar's
/// Next event card. It is a row of its own above the card, so it never
/// covers a mailbox, and it comes and goes with the card. It hops in from
/// behind the card's edge when it appears or the season changes, then stays
/// still: nothing ticks once it has landed.
pub struct Corner {
    pub widget: gtk::Overlay,
    state: Rc<CornerState>,
}

struct CornerState {
    overlay: glib::WeakRef<gtk::Overlay>,
    /// What gives the row its height.
    spacer: gtk::Box,
    holiday: Cell<Option<Holiday>>,
    motion: Cell<bool>,
    allowed: Cell<bool>,
    /// Whether the sidebar is tall enough to spare the row.
    fits: Cell<bool>,
    /// How far below its place the penguin stands, in pixels.
    sunk: Cell<f64>,
    image: RefCell<Option<gtk::Image>>,
    animation: RefCell<Option<adw::TimedAnimation>>,
}

/// The mark's width in pixels, the room between it and the row's end
/// edge, and the row's height: the mark's, which is a little taller than
/// wide.
const PENGUIN: i32 = 54;
const EDGE: i32 = 16;
const ROW: i32 = PENGUIN * 326 / 316;
/// The mark's own picture leaves a little clear room under its feet; this
/// lowers it so they rest on the card's edge.
const LOWER: i32 = 6;
/// The shortest sidebar that has room for the row beside the card.
const TALL_ENOUGH: i32 = 520;
/// How far it starts below its place, how long it takes to land, and how
/// long it waits first.
const SINK: f64 = 26.0;
const HOP_MS: f64 = 1100.0;
const WAIT_MS: f64 = 300.0;

impl CornerState {
    fn shown(&self) -> bool {
        self.holiday.get().is_some() && self.allowed.get() && self.fits.get()
    }

    /// Shows the penguin and gives its row room, or takes both away.
    fn apply(self: &Rc<Self>) {
        let shown = self.shown();
        self.spacer.set_height_request(if shown { ROW } else { 0 });
        if let Some(image) = self.image.borrow().as_ref() {
            image.set_visible(shown);
        }
        self.hop();
    }

    /// Plays the hop from the start, or leaves the penguin in place when
    /// motion is off or nothing shows.
    fn hop(self: &Rc<Self>) {
        if let Some(old) = self.animation.take() {
            old.skip();
        }
        let Some(overlay) = self.overlay.upgrade() else {
            return;
        };
        if !self.motion.get() || !self.shown() {
            self.sunk.set(0.0);
            overlay.queue_allocate();
            return;
        }
        self.sunk.set(SINK);
        overlay.queue_allocate();
        let state = Rc::downgrade(self);
        let target = adw::CallbackAnimationTarget::new(move |progress| {
            let Some(state) = state.upgrade() else { return };
            let t = ((progress * (WAIT_MS + HOP_MS) - WAIT_MS) / HOP_MS).clamp(0.0, 1.0);
            state
                .sunk
                .set(SINK * (1.0 - anim::Ease::Bezier(0.34, 1.56, 0.64, 1.0).at(t)));
            if let Some(overlay) = state.overlay.upgrade() {
                overlay.queue_allocate();
            }
        });
        let animation = adw::TimedAnimation::builder()
            .widget(&overlay)
            .value_from(0.0)
            .value_to(1.0)
            .duration((WAIT_MS + HOP_MS) as u32)
            .easing(adw::Easing::Linear)
            .target(&target)
            .build();
        animation.play();
        self.animation.replace(Some(animation));
    }
}

impl Corner {
    pub fn row() -> Corner {
        let spacer = gtk::Box::builder().can_target(false).build();
        let widget = gtk::Overlay::builder()
            .child(&spacer)
            .overflow(gtk::Overflow::Hidden)
            .can_target(false)
            .build();
        let state = Rc::new(CornerState {
            overlay: widget.downgrade(),
            spacer,
            holiday: Cell::new(None),
            motion: Cell::new(true),
            allowed: Cell::new(true),
            fits: Cell::new(true),
            sunk: Cell::new(0.0),
            image: RefCell::new(None),
            animation: RefCell::new(None),
        });
        // Placed by hand, so it can start below the row's edge, where the
        // row clips it, and land on the card.
        let placing = Rc::clone(&state);
        widget.connect_get_child_position(move |overlay, child| {
            let fits = overlay
                .ancestor(adw::ToolbarView::static_type())
                .is_none_or(|page| page.height() >= TALL_ENOUGH);
            if fits != placing.fits.get() {
                placing.fits.set(fits);
                // Not inside an allocation: showing or hiding the row
                // resizes it.
                let later = Rc::clone(&placing);
                glib::idle_add_local_once(move || later.apply());
            }
            let (_, height, _, _) = child.measure(gtk::Orientation::Vertical, PENGUIN);
            Some(gdk::Rectangle::new(
                overlay.width() - PENGUIN - EDGE,
                overlay.height() - height + LOWER + placing.sunk.get().round() as i32,
                PENGUIN,
                height,
            ))
        });
        let mapped = Rc::clone(&state);
        widget.connect_map(move |_| mapped.hop());
        Corner { widget, state }
    }

    /// Dresses the corner for `holiday`, or strips it.
    pub fn set(&self, holiday: Option<Holiday>, motion: bool) {
        let state = &self.state;
        let changed = state.holiday.replace(holiday) != holiday;
        state.motion.set(motion);
        if !changed {
            return;
        }
        if let Some(old) = state.image.take() {
            self.widget.remove_overlay(&old);
        }
        if let Some(holiday) = holiday {
            let image = icon_image(holiday, PENGUIN);
            image.set_can_target(false);
            image.set_focusable(false);
            self.widget.add_overlay(&image);
            state.image.replace(Some(image));
        }
        state.apply();
    }

    /// Whether the column is one the penguin shows in right now: not in a
    /// narrow window, where the column is a sheet over the list.
    pub fn allow(&self, allowed: bool) {
        if self.state.allowed.replace(allowed) != allowed {
            self.state.apply();
        }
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
