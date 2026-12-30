//! `EventBlock`, the tinted button that draws one occurrence on the time
//! grid: a coloured bar, its title and time, dashed while nobody has
//! answered it and struck through once the reader declined it. Named
//! `EventBlock` rather than `EventCard` because `EventCard` already
//! names the invitation card a message shows (`CONTEXT.md`).

use std::rc::Rc;

use chrono::{NaiveDate, TimeZone};
use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, glib, graphene, gsk, pango};
use mailrs_domain::calendar::Occurrence;

use crate::ui;
use crate::ui::calendar::drag;
use crate::ui::calendar::kinds;
use crate::ui::calendar::tint;

/// The dashed outline of an invitation not answered yet, as the mockup
/// strokes it: 1.5 px, dashes of 5 and gaps of 4, on the block's own
/// 8 px corners. CSS draws `dashed` borders with short dashes and 1 px
/// gaps, so the block strokes the outline itself.
const DASH_WIDTH: f32 = 1.5;
const DASH: [f32; 2] = [5.0, 4.0];
const CORNER: f32 = 8.0;

/// The pending clock's centre sits 14 px from the content's right edge
/// with a radius of 5.5 and a 1.4 px line, so its left edge is about
/// 20 px in. The text keeps 23 px clear of that edge.
const PENDING_ROOM: i32 = 23;

pub use mailrs_client::calendar::block::{AnswerState, accessible_name, answer_state, description};
pub use mailrs_client::calendar::{EventKey, key_of};

pub struct EventBlock {
    pub widget: gtk::Button,
    title: TitleRow,
}

impl EventBlock {
    /// `calendar_colour` and `calendar_name` come from the calendar
    /// `o.event.calendar` names; `compact` puts the time beside the
    /// title rather than under it, which [`is_compact`] decides from the
    /// occurrence's own length. `day` is the day a view of several days
    /// shows the block under, which its spoken name then says. `on_edit`
    /// runs on a double click or Enter, which opens the editor over the
    /// popover a single click or Space still opens. `fit` is how much room
    /// the block's column leaves its words.
    #[expect(clippy::too_many_arguments, reason = "one per fact the card states")]
    pub fn new(
        o: &Occurrence,
        calendar_colour: &str,
        calendar_name: &str,
        compact: bool,
        day: Option<NaiveDate>,
        fit: Fit,
        zone: &chrono::Local,
        on_edit: Rc<dyn Fn()>,
    ) -> EventBlock {
        let event = &o.event;
        let colour = event.color.as_deref().unwrap_or(calendar_colour);

        let block: BlockButton = glib::Object::new();
        let button = block.clone().upcast::<gtk::Button>();
        button.set_css_classes(&["event-block", &tint::css_class(colour)]);
        match answer_state(event) {
            AnswerState::Unanswered => {
                button.add_css_class("unanswered");
                block.imp().dashed.set(Some(outline_colour(colour)));
            }
            AnswerState::Declined => button.add_css_class("declined"),
            AnswerState::Cancelled => button.add_css_class("cancelled"),
            AnswerState::Tentative => button.add_css_class("tentative"),
            AnswerState::Answered => {}
        }
        let look = kinds::look(&event.kind);
        if let Some(class) = look.css_class() {
            button.add_css_class(class);
        }

        let bar = gtk::Box::builder().css_classes(["bar"]).build();

        let title = gtk::Label::builder()
            .label(&event.title)
            .css_classes(["title"])
            .xalign(0.0)
            .ellipsize(pango::EllipsizeMode::End)
            .wrap(true)
            .wrap_mode(pango::WrapMode::Word)
            .lines(1)
            .build();
        let narrow = fit != Fit::Full;
        if narrow {
            button.add_css_class("stacked");
            title.set_wrap_mode(pango::WrapMode::WordChar);
            // A hyphen takes room a letter could have.
            let attrs = pango::AttrList::new();
            attrs.insert(pango::AttrInt::new_insert_hyphens(false));
            title.set_attributes(Some(&attrs));
        }

        let text = gtk::Box::new(gtk::Orientation::Vertical, 0);
        // A whole-day out of office comes as midnight to midnight and
        // sits with the all-day entries, where "00:00" says nothing.
        let whole_days = event.all_day
            || mailrs_client::calendar_layout::whole_days(o.start, o.end, zone).is_some();
        let row = if whole_days {
            let row = TitleRow::new(&title, None);
            text.append(&row);
            row
        } else {
            if fit == Fit::Sliver || (narrow && compact) {
                // Room for neither a time nor an ellipsis: one line, cut
                // by the block's edge.
                if compact {
                    button.add_css_class("compact");
                    text.set_valign(gtk::Align::Center);
                } else {
                    title.set_yalign(0.0);
                }
                title.set_wrap(false);
                title.set_ellipsize(pango::EllipsizeMode::None);
                let row = TitleRow::new(&title, None);
                text.append(&row);
                row
            } else if compact {
                let clock = time_label(o, compact, zone);
                button.add_css_class("compact");
                // One line centred on a block that may be shorter than
                // the line, as the mockup's 15-minute Stand-up is.
                text.set_valign(gtk::Align::Center);
                let row = TitleRow::new(&title, Some(&clock));
                text.append(&row);
                row
            } else {
                let row = TitleRow::new(&title, None);
                text.append(&row);
                if narrow {
                    text.append(&clipped_time(o, fit != Fit::Narrow { end: false }, zone));
                } else {
                    text.append(&time_label(o, compact, zone));
                }
                row
            }
        };

        // The bar sits 1 px in and the text 11 px in, as the mockup has
        // them. Focus time and a birthday put their icon between the two,
        // level with the title's first line.
        let content = RowBox::new(if narrow { 2 } else { 6 });
        content.append(&bar);
        if let Some(icon) = look.icon().filter(|_| !narrow) {
            let image = gtk::Image::builder()
                .icon_name(icon)
                .pixel_size(12)
                .valign(if whole_days || compact {
                    gtk::Align::Center
                } else {
                    gtk::Align::Start
                })
                .css_classes(["kind-icon"])
                .accessible_role(gtk::AccessibleRole::Presentation)
                .build();
            content.append(&image);
            content.set_spacing(5);
        }
        content.append(&text);

        if event.pending {
            // The clock the block draws in its top right corner; the
            // title and a compact block's time stop 3 px short of it.
            block.imp().pending.set(true);
            text.set_margin_end(PENDING_ROOM);
        }

        button.set_child(Some(&content));
        // Whatever still does not fit, in a lane narrower than the bar
        // and the padding, stops at the block's rounded edge.
        button.set_overflow(gtk::Overflow::Hidden);

        let name = accessible_name(o, calendar_name, day, zone);
        ui::describe(&button, &name, &description(event));
        button.set_tooltip_text(Some(&name));

        // Capture phase, so this sees the second press before the
        // button's own click gesture does, and claims it. The release
        // still fires the button's own `clicked` a second time, so the
        // calendar view refuses to open the popover while the editor
        // this gesture opens is on its way or on screen.
        let double = gtk::GestureClick::builder()
            .button(gdk::BUTTON_PRIMARY)
            .propagation_phase(gtk::PropagationPhase::Capture)
            .build();
        let on_double = Rc::clone(&on_edit);
        double.connect_pressed(move |gesture, n_press, _, _| {
            if drag::opens_editor(n_press) {
                gesture.set_state(gtk::EventSequenceState::Claimed);
                on_double();
            }
        });
        button.add_controller(double);

        // GTK activates a button on Enter from its own key binding, in
        // the bubble phase, so a capture-phase controller is what sees
        // Enter first; Space still falls through to activate the button.
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        keys.connect_key_pressed(move |_, key, _, modifiers| match key {
            gdk::Key::Return | gdk::Key::KP_Enter if modifiers.is_empty() => {
                on_edit();
                glib::Propagation::Stop
            }
            _ => glib::Propagation::Proceed,
        });
        button.add_controller(keys);

        EventBlock {
            widget: button,
            title: row,
        }
    }

    /// Lets the title wrap onto up to `lines` lines, for a block tall
    /// enough to hold them above its time.
    pub fn set_title_lines(&self, lines: i32) {
        self.title.imp().lines.set(lines.max(1));
        if let Some((_, all)) = &*self.title.imp().probes.borrow() {
            all.set_lines(lines.max(1));
        }
        self.title.queue_resize();
    }
}

/// The colour an unanswered block's outline takes: its own, or the
/// accent for a colour [`tint::parse_hex`] cannot read, as `.cal-accent`
/// does in the stylesheet.
fn outline_colour(colour: &str) -> gdk::RGBA {
    match tint::parse_hex(colour) {
        Some((r, g, b)) => gdk::RGBA::new(
            f32::from(r) / 255.0,
            f32::from(g) / 255.0,
            f32::from(b) / 255.0,
            1.0,
        ),
        None => adw::StyleManager::default().accent_color_rgba(),
    }
}

mod imp {
    use std::cell::Cell;

    use super::*;

    /// A button that strokes the outlines CSS cannot draw as the mockup
    /// does.
    #[derive(Default)]
    pub struct BlockButton {
        /// The colour of the dashed outline of an invitation not
        /// answered yet.
        pub dashed: Cell<Option<gdk::RGBA>>,
        /// Whether a change to the event waits to be sent, which a clock
        /// in the top right corner says.
        pub pending: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for BlockButton {
        const NAME: &'static str = "MailrsEventBlock";
        type Type = super::BlockButton;
        type ParentType = gtk::Button;
    }

    impl ObjectImpl for BlockButton {}

    impl WidgetImpl for BlockButton {
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            self.parent_snapshot(snapshot);
            let widget = self.obj();
            let (width, height) = (widget.width() as f32, widget.height() as f32);
            if let Some(colour) = self.dashed.get() {
                // The stroke runs just inside the block's edge. The
                // snapshot starts at the content box, which a compact
                // block's 7 px of padding puts inside that edge, so the
                // outline follows the widget's own bounds; drawn on the
                // content box, it ran through the time at the end of the
                // line. It keeps half its width in from the bounds, since
                // the block clips what lies outside them.
                let half = DASH_WIDTH / 2.0;
                let bounds = widget
                    .compute_bounds(&*widget)
                    .unwrap_or_else(|| graphene::Rect::new(0.0, 0.0, width, height))
                    .inset_r(half, half);
                let path = gsk::PathBuilder::new();
                path.add_rounded_rect(&gsk::RoundedRect::from_rect(bounds, CORNER - half));
                let stroke = gsk::Stroke::new(DASH_WIDTH);
                stroke.set_dash(&DASH);
                snapshot.append_stroke(&path.to_path(), &stroke, &colour);
            }
            if self.pending.get() {
                // A clock of radius 5.5 and 1.4 px lines, 14 px in from
                // the top right corner, in the dimmed text colour; centred
                // on a block of one line, which is too short for that.
                let mut dim = widget.color();
                dim.set_alpha(dim.alpha() * 0.64);
                let (x, y) = (width - 14.0, 14.0_f32.min(height / 2.0));
                let path = gsk::PathBuilder::new();
                path.add_circle(&graphene::Point::new(x, y), 5.5);
                path.move_to(x, y);
                path.line_to(x, y - 3.0);
                path.move_to(x, y);
                path.line_to(x + 2.5, y);
                let stroke = gsk::Stroke::new(1.4);
                stroke.set_line_cap(gsk::LineCap::Round);
                snapshot.append_stroke(&path.to_path(), &stroke, &dim);
            }
        }
    }

    impl ButtonImpl for BlockButton {}
}

glib::wrapper! {
    pub struct BlockButton(ObjectSubclass<imp::BlockButton>)
        @extends gtk::Button, gtk::Widget,
        @implements gtk::Accessible, gtk::Actionable, gtk::Buildable, gtk::ConstraintTarget;
}

mod row_box {
    use std::cell::{Cell, RefCell};

    use super::*;

    /// A row of children side by side that gives the last one the width
    /// the rest leave, and measures a height for any width from that one
    /// division. A `gtk::Box` measures its children's height at one width
    /// for its minimum and another for its natural size, and a title that
    /// wraps taller when narrower then makes a minimum above the natural
    /// height, which GTK warns about on every measure.
    #[derive(Default)]
    pub struct RowBox {
        pub children: RefCell<Vec<gtk::Widget>>,
        pub spacing: Cell<i32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for RowBox {
        const NAME: &'static str = "MailrsRowBox";
        type Type = super::RowBox;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for RowBox {
        fn dispose(&self) {
            self.children.take();
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl RowBox {
        fn shown(&self) -> Vec<gtk::Widget> {
            self.children
                .borrow()
                .iter()
                .filter(|child| child.is_visible())
                .cloned()
                .collect()
        }

        /// The width each shown child gets in `width`: every child but
        /// the last its natural width, the last what is left, between its
        /// own minimum and natural width.
        fn widths(&self, children: &[gtk::Widget], width: i32) -> Vec<i32> {
            let Some((last, rest)) = children.split_last() else {
                return Vec::new();
            };
            let mut widths: Vec<i32> = rest
                .iter()
                .map(|child| child.measure(gtk::Orientation::Horizontal, -1).1)
                .collect();
            let used: i32 = widths.iter().sum::<i32>() + self.spacing.get() * rest.len() as i32;
            let (least, wanted, _, _) = last.measure(gtk::Orientation::Horizontal, -1);
            widths.push((width - used).clamp(least, wanted.max(least)));
            widths
        }
    }

    impl WidgetImpl for RowBox {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let children = self.shown();
            let gaps = self.spacing.get() * children.len().saturating_sub(1) as i32;
            if orientation == gtk::Orientation::Horizontal {
                let (mut least, mut wanted) = (gaps, gaps);
                for child in &children {
                    let (min, nat, _, _) = child.measure(orientation, -1);
                    least += min;
                    wanted += nat;
                }
                return (least, wanted, -1, -1);
            }
            let widths = if for_size < 0 {
                vec![-1; children.len()]
            } else {
                self.widths(&children, for_size)
            };
            let (mut least, mut wanted) = (0, 0);
            for (child, width) in children.iter().zip(widths) {
                let (min, nat, _, _) = child.measure(orientation, width);
                least = least.max(min);
                wanted = wanted.max(nat);
            }
            (least, wanted, -1, -1)
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            let children = self.shown();
            let widths = self.widths(&children, width);
            let mut x = 0;
            for (child, w) in children.iter().zip(widths) {
                child.size_allocate(&gdk::Rectangle::new(x, 0, w, height), baseline);
                x += w + self.spacing.get();
            }
        }
    }
}

glib::wrapper! {
    pub struct RowBox(ObjectSubclass<row_box::RowBox>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl RowBox {
    fn new(spacing: i32) -> RowBox {
        let row: RowBox = glib::Object::new();
        row.imp().spacing.set(spacing);
        row
    }

    fn append(&self, child: &impl IsA<gtk::Widget>) {
        child.set_parent(self);
        self.imp()
            .children
            .borrow_mut()
            .push(child.clone().upcast());
    }

    fn set_spacing(&self, spacing: i32) {
        self.imp().spacing.set(spacing);
        self.queue_resize();
    }
}

mod title_row {
    use std::cell::{Cell, RefCell};

    use super::*;

    /// A block's title, and for a short block its start time on the same
    /// line against the right edge. It picks what shows at the width it
    /// is given, through [`super::title_lines`] and
    /// [`super::beside_title`], and asks for no width of its own: a
    /// `gtk::Box` hands each label at least its minimum and runs past a
    /// lane narrower than that.
    pub struct TitleRow {
        pub title: RefCell<Option<gtk::Label>>,
        pub clock: RefCell<Option<gtk::Widget>>,
        /// Copies of the title that are never drawn, at one line and at
        /// all the lines the block has: measuring one asks what the title
        /// would need without changing the title, so a measure gives the
        /// same answer each time and asks GTK for no new layout.
        pub probes: RefCell<Option<(gtk::Label, gtk::Label)>>,
        /// The lines the block is tall enough for.
        pub lines: Cell<i32>,
    }

    impl Default for TitleRow {
        fn default() -> Self {
            TitleRow {
                title: RefCell::default(),
                clock: RefCell::default(),
                probes: RefCell::default(),
                lines: Cell::new(1),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for TitleRow {
        const NAME: &'static str = "MailrsTitleRow";
        type Type = super::TitleRow;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for TitleRow {
        fn dispose(&self) {
            self.title.take();
            self.clock.take();
            self.probes.take();
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for TitleRow {
        /// A wrapping title is taller the narrower it is.
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let title = self.title.borrow().clone();
            let clock = self.clock.borrow().clone();
            let Some(title) = title else {
                return (0, 0, -1, -1);
            };
            let clock_nat = clock
                .as_ref()
                .map_or(0, |c| c.measure(gtk::Orientation::Horizontal, -1).1);
            match orientation {
                gtk::Orientation::Horizontal => {
                    let (_, title_nat, _, _) = title.measure(orientation, for_size);
                    let beside = if clock_nat > 0 {
                        BESIDE_GAP + clock_nat
                    } else {
                        0
                    };
                    (0, title_nat + beside, -1, -1)
                }
                _ => {
                    // The height depends on how many lines the title
                    // keeps at this width, so that is chosen here, from
                    // a copy of the title rather than the title itself.
                    let title_nat = title.measure(gtk::Orientation::Horizontal, -1).1;
                    let room = if for_size >= 0 {
                        self.room(for_size, clock_nat, title_nat)
                    } else {
                        -1
                    };
                    // A title that never wraps is its own measure.
                    let probes = self.probes.borrow().clone().filter(|_| title.wraps());
                    let (one, all) = probes.unzip();
                    let probe = if room >= 0
                        && super::title_lines(self.lines.get(), widest_word(&title), room) == 1
                    {
                        one
                    } else {
                        all
                    }
                    .unwrap_or_else(|| title.clone());
                    // A label cannot be measured narrower than its ellipsis.
                    let room = room.max(probe.measure(gtk::Orientation::Horizontal, -1).0);
                    let (title_min, title_nat, _, _) = probe.measure(orientation, room);
                    let clock_height = clock.map_or(0, |c| c.measure(orientation, -1).1);
                    (
                        title_min.max(clock_height),
                        title_nat.max(clock_height),
                        -1,
                        -1,
                    )
                }
            }
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            let title = self.title.borrow().clone();
            let clock = self.clock.borrow().clone();
            let Some(title) = title else { return };
            let clock_width = clock
                .as_ref()
                .map_or(0, |c| c.measure(gtk::Orientation::Horizontal, -1).1);
            let title_width = title.measure(gtk::Orientation::Horizontal, -1).1;
            let beside = clock.is_some()
                && super::beside_title(width, clock_width, title_width) == TimeShown::Start;
            let room = self.room(width, clock_width, title_width);
            self.fit_lines(&title, room);
            // A lane narrower than the ellipsis lets the label overhang.
            let least = title.measure(gtk::Orientation::Horizontal, -1).0;
            title.allocate(room.max(least), height, baseline, None);
            if let Some(clock) = clock {
                clock.set_child_visible(beside);
                if beside {
                    let at = gsk::Transform::new()
                        .translate(&graphene::Point::new((width - clock_width) as f32, 0.0));
                    clock.allocate(clock_width, height, baseline, Some(at));
                }
            }
        }
    }

    impl TitleRow {
        /// The title's own width in a row `width` wide, beside a clock
        /// `clock` wide when the row has one and it fits a title whose
        /// natural width is `title`.
        fn room(&self, width: i32, clock: i32, title: i32) -> i32 {
            let beside = self.clock.borrow().is_some()
                && super::beside_title(width, clock, title) == TimeShown::Start;
            if beside {
                width - clock - BESIDE_GAP
            } else {
                width
            }
        }

        fn fit_lines(&self, title: &gtk::Label, room: i32) {
            let lines = super::title_lines(self.lines.get(), widest_word(title), room);
            if title.lines() != lines {
                title.set_lines(lines);
            }
        }
    }

    /// The width of the widest word of `title`'s text, in its own font:
    /// nothing for a title that may break inside a word.
    fn widest_word(title: &gtk::Label) -> i32 {
        if title.wrap_mode() == pango::WrapMode::WordChar {
            return 0;
        }
        let text = title.text();
        text.split_whitespace()
            .map(|word| title.create_pango_layout(Some(word)).pixel_size().0)
            .max()
            .unwrap_or(0)
    }
}

glib::wrapper! {
    pub struct TitleRow(ObjectSubclass<title_row::TitleRow>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl TitleRow {
    fn new(title: &gtk::Label, clock: Option<&gtk::Widget>) -> TitleRow {
        let row: TitleRow = glib::Object::new();
        title.set_parent(&row);
        if let Some(clock) = clock {
            clock.set_parent(&row);
        }
        row.imp().title.replace(Some(title.clone()));
        row.imp().clock.replace(clock.cloned());
        let probe = |lines| {
            let probe = gtk::Label::builder()
                .label(title.label())
                .css_classes(["title"])
                .xalign(0.0)
                .ellipsize(pango::EllipsizeMode::End)
                .wrap(true)
                .wrap_mode(title.wrap_mode())
                // Or a probe hyphenates, counts a line more than the
                // title draws, and the title centres in the spare room.
                .attributes(&title.attributes().unwrap_or_default())
                .lines(lines)
                .accessible_role(gtk::AccessibleRole::Presentation)
                .build();
            probe.set_child_visible(false);
            probe.set_parent(&row);
            probe
        };
        row.imp().probes.replace(Some((probe(1), probe(1))));
        row
    }
}

/// How much room a block's column leaves its words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fit {
    /// A desktop's columns, or a phone's up to three days.
    Full,
    /// A phone's past three days: smaller text that breaks inside a word,
    /// and no kind icon.
    /// `end` says the block is tall enough for the end time too.
    Narrow { end: bool },
    /// A share of such a column too thin for two letters a line.
    Sliver,
}

/// How much of its time a block shows, from the room its lane leaves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimeShown {
    /// "10:00–11:30".
    Full,
    /// "10:00".
    Start,
    /// No time: the block keeps its room for the title, and the
    /// accessible name and the tooltip still carry the time.
    Nothing,
}

/// The gap between a short block's title and its time.
const BESIDE_GAP: i32 = 4;
/// The least room a short block keeps for its title before it gives the
/// time any: about two letters and the ellipsis.
const TITLE_FLOOR: i32 = 32;

/// The time line under a block's title, `width` pixels wide: the whole
/// span when `full` pixels fit, the start alone when `start` pixels do,
/// and nothing when neither does, rather than a time cut off mid-digit.
pub fn time_shown(width: i32, full: i32, start: i32) -> TimeShown {
    if full <= width {
        TimeShown::Full
    } else if start <= width {
        TimeShown::Start
    } else {
        TimeShown::Nothing
    }
}

/// A short block's time, beside its title on one line `width` pixels
/// wide, is the start (`clock` pixels) only when the title keeps
/// [`TITLE_FLOOR`] pixels of its own, or all of itself when its natural
/// width `title` is less; otherwise the title takes the line. A title
/// such as "Gym" is narrower than the floor, and the row that holds it
/// gets only its natural width, so asking for the whole floor would drop
/// its time with room to spare.
pub fn beside_title(width: i32, clock: i32, title: i32) -> TimeShown {
    match time_shown(width - TITLE_FLOOR.min(title) - BESIDE_GAP, clock, clock) {
        TimeShown::Nothing => TimeShown::Nothing,
        _ => TimeShown::Start,
    }
}

/// How many lines a title wraps onto, out of the `lines` its block is
/// tall enough for. A word `widest` pixels wide on a line `room` pixels
/// wide cannot wrap, and Pango lets it run past the edge on any line but
/// the last, which alone ends in "…". So such a title keeps one line.
pub fn title_lines(lines: i32, widest: i32, room: i32) -> i32 {
    if widest > room { 1 } else { lines.max(1) }
}

/// The lines a title gets in a narrow column's block `height` pixels
/// tall, and whether the end time shows under the start. The end goes
/// first: it takes a block that keeps two lines of title beside it.
pub fn narrow_lines(height: f32) -> (i32, bool) {
    // As they measure: the padding and the title's margin, a line of
    // the title and a line of the time.
    const ABOVE_AND_BELOW: f32 = 7.0;
    const TITLE_LINE: f32 = 16.0;
    const TIME_LINE: f32 = 13.0;
    let end = height >= ABOVE_AND_BELOW + 2.0 * TITLE_LINE + 2.0 * TIME_LINE;
    let times = if end { 2.0 } else { 1.0 };
    let title = (height - ABOVE_AND_BELOW - times * TIME_LINE) / TITLE_LINE;
    ((title.floor() as i32).max(1), end)
}

/// The time of a block in a narrow column: the start, over the `end`
/// when the block has room, each cut by the block's side. A label asks for the width of its longest
/// line, which would widen the title past the block, so it sits in a
/// viewport that asks for none.
fn clipped_time<Z: TimeZone>(o: &Occurrence, end: bool, zone: &Z) -> gtk::Widget
where
    Z::Offset: std::fmt::Display,
{
    let (words, start) = mailrs_client::calendar::block::time_words(o, zone);
    let words = if end {
        words.replacen('–', "–\n", 1)
    } else {
        start
    };
    let label = gtk::Label::builder()
        .label(words)
        .css_classes(["time"])
        .xalign(0.0)
        .build();
    gtk::ScrolledWindow::builder()
        .child(&label)
        .hscrollbar_policy(gtk::PolicyType::External)
        .vscrollbar_policy(gtk::PolicyType::Never)
        .can_target(false)
        .can_focus(false)
        // The block's own name says the time.
        .accessible_role(gtk::AccessibleRole::Presentation)
        .build()
        .upcast()
}

/// The card's own time line: "10:00–11:30", or just the start when
/// `compact` puts it beside the title or the lane has no room for both.
fn time_label<Z: TimeZone>(o: &Occurrence, compact: bool, zone: &Z) -> gtk::Widget
where
    Z::Offset: std::fmt::Display,
{
    let (full_text, start) = mailrs_client::calendar::block::time_words(o, zone);
    let label = |text: &str| {
        gtk::Label::builder()
            .label(text)
            .css_classes(["time"])
            .xalign(if compact { 1.0 } else { 0.0 })
            .halign(if compact {
                gtk::Align::End
            } else {
                gtk::Align::Start
            })
            .ellipsize(pango::EllipsizeMode::End)
            .single_line_mode(true)
            .build()
    };
    if compact {
        return label(&start).upcast();
    }
    let full = label(&full_text);
    // A block in a lane too narrow for "10:00–11:30" shows "10:00", as
    // a compact block does, and one too narrow for that shows no time,
    // rather than cutting a time short. The overlay learns its width as
    // it lays out, which is when it chooses.
    let short = label(&start);
    let time = gtk::Overlay::builder().child(&full).build();
    time.add_overlay(&short);
    let chosen = full.clone();
    time.connect_get_child_position(move |time, short| {
        let natural = |label: &gtk::Widget| label.measure(gtk::Orientation::Horizontal, -1).1;
        let shown = time_shown(time.width(), natural(chosen.upcast_ref()), natural(short));
        chosen.set_child_visible(shown == TimeShown::Full);
        short.set_child_visible(shown == TimeShown::Start);
        Some(gdk::Rectangle::new(0, 0, time.width(), time.height()))
    });
    time.upcast()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lane_wide_enough_shows_the_whole_time() {
        assert_eq!(time_shown(80, 70, 30), TimeShown::Full);
    }

    #[test]
    fn a_lane_too_narrow_for_the_end_shows_the_start() {
        assert_eq!(time_shown(50, 70, 30), TimeShown::Start);
    }

    #[test]
    fn a_lane_too_narrow_for_the_start_drops_the_time() {
        assert_eq!(time_shown(20, 70, 30), TimeShown::Nothing);
    }

    #[test]
    fn a_short_block_keeps_room_for_its_title_before_the_time() {
        // 30 px of clock, the gap and the title's floor need 30 + 4 + 32.
        assert_eq!(beside_title(66, 30, 100), TimeShown::Start);
        assert_eq!(beside_title(65, 30, 100), TimeShown::Nothing);
    }

    #[test]
    fn a_title_shorter_than_the_floor_keeps_its_time_at_its_own_width() {
        // "Gym" is 25 px: its row is 25 + 4 + 26 wide and shows 16:00.
        assert_eq!(beside_title(55, 26, 25), TimeShown::Start);
        assert_eq!(beside_title(54, 26, 25), TimeShown::Nothing);
    }

    #[test]
    fn a_narrow_block_of_an_hour_gives_up_the_end_time_for_its_title() {
        // 59 px is an hour, 43.5 is 45 minutes and 90 is an hour and a half.
        assert_eq!(narrow_lines(59.0), (2, false));
        assert_eq!(narrow_lines(43.5), (1, false));
        assert_eq!(narrow_lines(90.0), (3, true));
    }

    #[test]
    fn a_title_whose_words_fit_wraps_onto_the_lines_it_has() {
        assert_eq!(title_lines(3, 40, 50), 3);
    }

    #[test]
    fn a_word_wider_than_the_lane_puts_the_title_on_one_ellipsized_line() {
        assert_eq!(title_lines(3, 60, 50), 1);
    }
}
