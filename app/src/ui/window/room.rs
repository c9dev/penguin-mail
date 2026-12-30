//! How the window shares its width between the mailboxes, the space on
//! screen (the mail's list and conversation, or the calendar) and the
//! assistant's panel.
//!
//! libadwaita's split views give each pane its own width and clip what
//! does not fit, so a panel beside a space that cannot shrink any further
//! runs off the window's right edge. [`arrange`] decides from the widths
//! each part needs, in pixels, so that whatever sits side by side fits:
//! the panel goes beside the space while both fit, the mailboxes fold
//! away first to make that room, and below that the panel slides over
//! the space instead of squeezing it. Last, the mail's list and
//! conversation stack and show one at a time. With the list above the
//! message, the two share the height instead, while the window is wide and
//! tall enough for both. [`Room`] holds the window's panes and arranges
//! them each time GTK hands it a size.

use std::cell::{Cell, RefCell};

use adw::prelude::*;
use gtk::glib;
use gtk::subclass::prelude::*;
use mailrs_client::settings::{LIST_HEIGHT_LEAST, MESSAGE_HEIGHT_LEAST};

/// The narrowest width each part can take, in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Needs {
    /// The mailboxes, or the calendar's own sidebar.
    pub mailboxes: i32,
    /// The mail's list beside its conversation, or the calendar,
    /// whichever is wider, without the window's buttons.
    pub space: i32,
    /// The mail's list beside its conversation alone. Below this and the
    /// window's buttons, the two stack and show one at a time.
    pub columns: i32,
    /// The conversation with every button in its bar, without the window's.
    pub bar: i32,
    /// The window's own buttons (minimize, maximize, close), which sit
    /// at the end of the space's header unless the panel beside it takes
    /// them into its own.
    pub controls: i32,
    /// The assistant's panel.
    pub panel: i32,
    /// The person chose the full-width list: the list and the open
    /// conversation stack at any width.
    pub list_alone: bool,
    /// The person chose the list above the message. `space` and `columns`
    /// then count the wider of the two rather than both.
    pub above: bool,
}

/// What the window folds away or lays over the rest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Arrangement {
    /// The mailboxes leave the side of the space and wait behind the
    /// list's sidebar button.
    pub mailboxes_fold: bool,
    /// The panel, open or not, slides over the space rather than sitting
    /// beside it.
    pub panel_overlays: bool,
    /// The panel's width.
    pub panel_width: i32,
    /// The mail's list and conversation stack and show one at a time,
    /// with a back button, rather than sitting side by side.
    pub columns_fold: bool,
    /// The conversation's bar moves its secondary buttons into its menu.
    pub bar_compact: bool,
    /// The list sits above the message.
    pub stacked: bool,
}

/// The narrowest and shortest the list above the message can be: below
/// either, the two show one at a time.
pub const ABOVE_LEAST_WIDTH: i32 = 600;
pub const ABOVE_LEAST_HEIGHT: i32 = 560;

/// The list's height above a message, in `room` pixels for both: `wanted`,
/// or half the room, leaving the message its least height and the
/// list its own.
pub fn list_height(wanted: Option<i32>, room: i32) -> i32 {
    wanted
        .unwrap_or(room / 2)
        .min(room - MESSAGE_HEIGHT_LEAST)
        .max(LIST_HEIGHT_LEAST)
}

/// The panel's narrowest width, where its suggestions still read well
/// and its entry and Send button fit.
pub const PANEL_LEAST: i32 = 320;

/// The share of the window the panel takes while that fits.
const PANEL_SHARE: f64 = 0.3;
/// The panel grows no wider than this, however wide the window.
const PANEL_WIDEST: i32 = 460;

/// Arranges a window `width` by `height` pixels. A closed panel lies over
/// the space, whatever the width: libadwaita gives even a closed panel a
/// pane of what the content leaves beside it, and a pane the content leaves
/// too little (the mailboxes still in view, or a mail or calendar that has
/// not measured its buttons yet) is squeezed below the panel's own minimum.
/// Over the space it keeps its width. Opening decides again at once.
pub fn arrange(width: i32, height: i32, panel_open: bool, needs: Needs) -> Arrangement {
    let arranged = fit(width, panel_open, needs);
    let mut space = width;
    if !arranged.mailboxes_fold {
        space -= needs.mailboxes;
    }
    if !arranged.panel_overlays {
        space -= arranged.panel_width;
    }
    let stacked = needs.above && space >= ABOVE_LEAST_WIDTH && height >= ABOVE_LEAST_HEIGHT;
    let columns_fold = !stacked && (arranged.columns_fold || needs.list_alone || needs.above);
    Arrangement {
        columns_fold,
        // Side by side, the bar was already counted in full. Under the
        // list, it has no window buttons beside it.
        bar_compact: (columns_fold && width < needs.bar + needs.controls)
            || (stacked && space < needs.bar),
        stacked,
        ..arranged
    }
}

fn fit(width: i32, panel_open: bool, needs: Needs) -> Arrangement {
    let share = (f64::from(width) * PANEL_SHARE) as i32;
    let panel_natural = share.clamp(needs.panel, PANEL_WIDEST.max(needs.panel));
    let with_mailboxes = needs.mailboxes + needs.space;
    // Without the panel beside it, the space's own header holds the
    // window's buttons.
    let mailboxes_fit_alone = width >= with_mailboxes + needs.controls;
    if width - needs.panel >= with_mailboxes {
        Arrangement {
            mailboxes_fold: !panel_open && !mailboxes_fit_alone,
            panel_overlays: !panel_open,
            panel_width: panel_natural.min(width - with_mailboxes),
            columns_fold: false,
            bar_compact: false,
            stacked: false,
        }
    } else if width - needs.panel >= needs.space {
        // The mailboxes stay while the panel is closed and fold only
        // when it opens and needs their room.
        Arrangement {
            mailboxes_fold: panel_open || !mailboxes_fit_alone,
            panel_overlays: !panel_open,
            panel_width: panel_natural.min(width - needs.space),
            columns_fold: false,
            bar_compact: false,
            stacked: false,
        }
    } else {
        // With the mailboxes gone, a window still too narrow for the list
        // beside the conversation and its header shows one at a time.
        Arrangement {
            mailboxes_fold: !mailboxes_fit_alone,
            panel_overlays: true,
            panel_width: panel_natural.min(width),
            columns_fold: width < needs.columns + needs.controls,
            bar_compact: false,
            stacked: false,
        }
    }
}

type Decide = Box<dyn Fn(i32, i32) -> Arrangement>;
type Apply = Box<dyn Fn(Arrangement)>;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Room {
        pub(super) child: RefCell<Option<gtk::Widget>>,
        pub(super) decide: RefCell<Option<Decide>>,
        pub(super) apply: RefCell<Option<Apply>>,
        /// The width and height GTK last handed over.
        pub(super) width: Cell<i32>,
        pub(super) height: Cell<i32>,
        /// What the last decision was, applied or waiting to be.
        pub(super) arranged: Cell<Option<Arrangement>>,
        /// What the panes show now.
        pub(super) applied: Cell<Option<Arrangement>>,
        pub(super) queued: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Room {
        const NAME: &'static str = "MailrsWindowRoom";
        type Type = super::Room;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Room {
        fn constructed(&self) {
            self.parent_constructed();
            // A new arrangement lands on the next idle, so for one frame
            // the panes can be wider than the window.
            self.obj().set_overflow(gtk::Overflow::Hidden);
        }

        fn dispose(&self) {
            if let Some(child) = self.child.take() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for Room {
        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let Some(child) = self.child.borrow().clone() else {
                return (0, 0, -1, -1);
            };
            let measured = child.measure(orientation, for_size);
            match orientation {
                // The width the panes ask for follows the arrangement,
                // which follows the width: asking for it would let the
                // window grow each time the panel widens. The room takes
                // any width and arranges the panes to fit.
                gtk::Orientation::Horizontal => (0, measured.1, -1, -1),
                _ => measured,
            }
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            let Some(child) = self.child.borrow().clone() else {
                return;
            };
            self.width.set(width);
            self.height.set(height);
            self.decide(true);
            // What was just applied can change what the panes need, such as
            // a bar whose label grew while it was short.
            self.decide(false);
            let (min, _, _, _) = child.measure(gtk::Orientation::Horizontal, height);
            child.allocate(width.max(min), height, baseline, None);
        }
    }

    impl Room {
        /// Decides again for the last size. A change goes on screen now
        /// when `now`, which only a pass about to hand out space may ask
        /// for: libadwaita gives a pane what the content leaves it, so a
        /// pass that runs on the old state squeezes a pane below its
        /// minimum, and GTK warns each time. Otherwise, and when applying
        /// is already under way, it lands on the next idle.
        pub(super) fn decide(&self, now: bool) {
            let (width, height) = (self.width.get(), self.height.get());
            if width <= 0 {
                return;
            }
            let decided = self.decide.borrow().as_ref().map(|d| d(width, height));
            let Some(arranged) = decided else {
                return;
            };
            self.arranged.set(Some(arranged));
            if self.applied.get() == Some(arranged) {
                return;
            }
            if now && self.apply_arranged() {
                return;
            }
            if self.queued.replace(true) {
                return;
            }
            let room = self.obj().downgrade();
            glib::idle_add_local_once(move || {
                let Some(room) = room.upgrade() else { return };
                room.imp().queued.set(false);
                room.imp().apply_arranged();
            });
        }

        /// Puts the last decision on screen, unless an application is
        /// already running; that one's changes ask for a decision of
        /// their own, which waits for the next idle.
        fn apply_arranged(&self) -> bool {
            let Some(arranged) = self.arranged.get() else {
                return true;
            };
            // No borrow may be held across `apply`: it can close the
            // panel, which asks for a decision.
            if self.applied.get() == Some(arranged) {
                return true;
            }
            let Some(apply) = self.apply.take() else {
                return false;
            };
            self.applied.set(Some(arranged));
            apply(arranged);
            self.apply.replace(Some(apply));
            true
        }
    }
}

glib::wrapper! {
    /// Holds the window's panes and arranges them for the size it gets.
    pub struct Room(ObjectSubclass<imp::Room>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Room {
    /// Holds `child`. Each time the size or what the panes need changes,
    /// `decide` works out an arrangement for the width and height, and
    /// `apply` puts a new one on screen.
    pub fn new(
        child: &impl IsA<gtk::Widget>,
        decide: impl Fn(i32, i32) -> Arrangement + 'static,
        apply: impl Fn(Arrangement) + 'static,
    ) -> Room {
        let room: Room = glib::Object::new();
        child.set_parent(&room);
        let imp = room.imp();
        imp.child.replace(Some(child.clone().upcast()));
        imp.decide.replace(Some(Box::new(decide)));
        imp.apply.replace(Some(Box::new(apply)));
        room
    }

    /// Decides again, for a change GTK does not hand a new width for,
    /// such as the panel opening or closing.
    pub fn rearrange(&self) {
        self.imp().decide(true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the demo's mail measures at the default text size, with a
    /// conversation open.
    const MAIL: Needs = Needs {
        mailboxes: 257,
        space: 767,
        columns: 767,
        bar: 452,
        controls: 108,
        panel: 320,
        list_alone: false,
        above: false,
    };

    #[test]
    fn the_full_width_list_stacks_at_any_width() {
        let alone = Needs {
            list_alone: true,
            ..MAIL
        };
        for width in [500, 1000, 1600] {
            assert!(arrange(width, 900, false, alone).columns_fold, "at {width}");
        }
        assert!(!arrange(1600, 900, false, MAIL).columns_fold);
    }

    #[test]
    fn a_wide_window_keeps_everything_side_by_side() {
        let arranged = arrange(1600, 900, true, MAIL);
        assert_eq!(
            arranged,
            Arrangement {
                mailboxes_fold: false,
                panel_overlays: false,
                panel_width: 460,
                columns_fold: false,
                bar_compact: false,
                stacked: false,
            }
        );
    }

    #[test]
    fn the_owners_window_folds_the_mailboxes_for_the_open_panel() {
        let arranged = arrange(1330, 900, true, MAIL);
        assert_eq!(
            arranged,
            Arrangement {
                mailboxes_fold: true,
                panel_overlays: false,
                panel_width: 399,
                columns_fold: false,
                bar_compact: false,
                stacked: false,
            }
        );
    }

    #[test]
    fn the_space_needs_room_for_the_window_buttons_while_the_panel_is_closed() {
        assert!(arrange(1100, 900, false, MAIL).mailboxes_fold);
    }

    #[test]
    fn the_mailboxes_stay_while_the_panel_is_closed() {
        assert!(!arrange(1330, 900, false, MAIL).mailboxes_fold);
    }

    #[test]
    fn a_closed_panel_lies_over_the_space_at_every_width() {
        for width in (360..2400).step_by(3) {
            assert!(
                arrange(width, 900, false, MAIL).panel_overlays,
                "at {width}"
            );
        }
    }

    #[test]
    fn an_open_panel_sits_beside_the_space_while_both_fit() {
        assert!(!arrange(1330, 900, true, MAIL).panel_overlays);
        assert!(!arrange(1600, 900, true, MAIL).panel_overlays);
        assert!(arrange(1000, 900, true, MAIL).panel_overlays);
    }

    #[test]
    fn the_panel_shrinks_to_its_minimum_before_it_overlays() {
        let arranged = arrange(1100, 900, true, MAIL);
        assert_eq!(
            (arranged.panel_overlays, arranged.panel_width),
            (false, 330)
        );
    }

    #[test]
    fn the_panel_overlays_once_the_space_and_panel_do_not_fit() {
        assert!(arrange(1000, 900, true, MAIL).panel_overlays);
    }

    #[test]
    fn the_mailboxes_fold_when_the_space_alone_does_not_fit_beside_them() {
        assert!(arrange(1000, 900, false, MAIL).mailboxes_fold);
    }

    #[test]
    fn a_window_too_narrow_for_the_list_beside_the_conversation_stacks_them() {
        for width in [874, 800, 700, 620] {
            assert!(arrange(width, 900, false, MAIL).columns_fold, "at {width}");
        }
    }

    #[test]
    fn the_list_stays_beside_the_conversation_while_both_fit() {
        for width in [875, 900, 1100, 1440] {
            assert!(!arrange(width, 900, false, MAIL).columns_fold, "at {width}");
        }
    }

    #[test]
    fn the_bar_drops_buttons_only_where_all_of_them_do_not_fit() {
        for width in [360, 500, 559] {
            assert!(arrange(width, 900, false, MAIL).bar_compact, "at {width}");
        }
        for width in [560, 700, 1000, 1600] {
            assert!(!arrange(width, 900, false, MAIL).bar_compact, "at {width}");
        }
    }

    #[test]
    fn the_calendar_does_not_stack_the_mail() {
        let wide_calendar = Needs {
            space: 1000,
            ..MAIL
        };
        assert!(!arrange(900, 900, false, wide_calendar).columns_fold);
    }

    #[test]
    fn whatever_sits_side_by_side_fits_the_window() {
        // The list over the conversation, once they stack.
        const STACKED: i32 = 467;
        for width in (360..2400).step_by(7) {
            for open in [false, true] {
                let arranged = arrange(width, 900, open, MAIL);
                let mut used = if arranged.columns_fold {
                    STACKED
                } else {
                    MAIL.space
                };
                if !arranged.mailboxes_fold {
                    used += MAIL.mailboxes;
                }
                if open && !arranged.panel_overlays {
                    assert!(arranged.panel_width >= MAIL.panel, "at {width}");
                    used += arranged.panel_width;
                } else {
                    used += MAIL.controls;
                }
                // A space too wide for the window on its own has nothing
                // left to fold; every other arrangement fits.
                let least = STACKED + MAIL.controls;
                assert!(used <= width.max(least), "at {width}, open {open}");
            }
        }
    }

    /// The mail with the list above the message: the wider of the two.
    const ABOVE: Needs = Needs {
        space: ABOVE_LEAST_WIDTH,
        columns: ABOVE_LEAST_WIDTH,
        above: true,
        ..MAIL
    };

    #[test]
    fn a_wide_tall_window_stacks_the_list_above() {
        let arranged = arrange(1440, 900, false, ABOVE);
        assert!(arranged.stacked && !arranged.columns_fold);
        assert!(!arranged.mailboxes_fold);
    }

    #[test]
    fn the_mailboxes_fold_later_than_with_columns() {
        assert!(arrange(1000, 900, false, MAIL).mailboxes_fold);
        assert!(!arrange(1000, 900, false, ABOVE).mailboxes_fold);
    }

    #[test]
    fn a_narrow_window_shows_one_at_a_time() {
        for width in [360, 599] {
            let arranged = arrange(width, 900, false, ABOVE);
            assert!(!arranged.stacked && arranged.columns_fold, "at {width}");
        }
        assert!(arrange(600, 900, false, ABOVE).stacked);
    }

    #[test]
    fn a_wider_window_never_goes_back_to_one_at_a_time() {
        for panel_open in [false, true] {
            for width in ABOVE_LEAST_WIDTH..=2000 {
                let arranged = arrange(width, 900, panel_open, ABOVE);
                assert!(arranged.stacked, "at {width}, panel open {panel_open}");
            }
        }
    }

    #[test]
    fn a_short_window_shows_one_at_a_time() {
        let arranged = arrange(1440, ABOVE_LEAST_HEIGHT - 1, false, ABOVE);
        assert!(!arranged.stacked && arranged.columns_fold);
        assert!(arrange(1440, ABOVE_LEAST_HEIGHT, false, ABOVE).stacked);
    }

    #[test]
    fn the_panel_beside_the_space_leaves_it_stacked() {
        let arranged = arrange(1600, 900, true, ABOVE);
        assert!(!arranged.panel_overlays && arranged.stacked);
    }

    #[test]
    fn the_other_layouts_ignore_the_height() {
        for height in [300, 900, 2000] {
            assert_eq!(
                arrange(1440, height, false, MAIL),
                arrange(1440, 900, false, MAIL)
            );
        }
    }

    #[test]
    fn a_saved_height_never_squeezes_the_message() {
        assert_eq!(list_height(Some(900), 700), 460);
        assert_eq!(list_height(None, 1000), 500);
        assert_eq!(list_height(Some(20), 700), LIST_HEIGHT_LEAST);
    }
}
