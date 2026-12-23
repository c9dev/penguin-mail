//! The row under the pointer, which shows Move to Trash and Flag.
//!
//! The list follows the pointer rather than each row. An update puts a new
//! widget in a row's place and scrolling moves the rows, and GTK tells
//! neither widget about a pointer that rests. The buttons would go after
//! each click until the pointer moved, so the list looks again at what is
//! under it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::glib;
use gtk::prelude::*;
use mailrs_domain::ThreadSummary;

use super::Row;
use crate::ui::thread_row::{RowButton, RowButtons, ThreadRow};

/// Runs a click on a row's button.
type Press = dyn Fn(&ThreadSummary, RowButton);

/// What the window does for a row's buttons.
pub(super) struct Acts {
    /// Which buttons a row shows under the pointer.
    offers: Box<dyn Fn(&ThreadSummary) -> RowButtons>,
    /// Carries out a click on one.
    press: Box<Press>,
}

/// Empty until the window connects, and rows show no buttons before that.
type Shared = Rc<RefCell<Option<Rc<Acts>>>>;

pub(super) struct Pointed {
    rows: Rc<RefCell<Vec<Row>>>,
    acts: Shared,
    view: glib::WeakRef<gtk::ListView>,
    /// Where the pointer is in the list, while it is over it.
    at: Cell<Option<(f64, f64)>>,
    /// The row that shows its buttons.
    over: glib::WeakRef<ThreadRow>,
    /// A look is on its way.
    looking: Cell<bool>,
}

impl Pointed {
    pub(super) fn new(rows: Rc<RefCell<Vec<Row>>>) -> Pointed {
        Pointed {
            rows,
            acts: Shared::default(),
            view: glib::WeakRef::new(),
            at: Cell::new(None),
            over: glib::WeakRef::new(),
            looking: Cell::new(false),
        }
    }

    pub(super) fn acts(&self) -> Shared {
        Rc::clone(&self.acts)
    }

    pub(super) fn connect(
        &self,
        offers: impl Fn(&ThreadSummary) -> RowButtons + 'static,
        press: impl Fn(&ThreadSummary, RowButton) + 'static,
    ) {
        self.acts.replace(Some(Rc::new(Acts {
            offers: Box::new(offers),
            press: Box::new(press),
        })));
    }

    /// Follows the pointer over `view`.
    pub(super) fn follow(self: &Rc<Self>, view: &gtk::ListView) {
        self.view.set(Some(view));
        let motion = gtk::EventControllerMotion::new();
        let this = Rc::clone(self);
        motion.connect_enter(move |_, x, y| this.moved(Some((x, y))));
        let this = Rc::clone(self);
        motion.connect_motion(move |_, x, y| this.moved(Some((x, y))));
        let this = Rc::clone(self);
        motion.connect_leave(move |_| this.moved(None));
        view.add_controller(motion);
        if let Some(adjustment) = view.vadjustment() {
            let this = Rc::clone(self);
            adjustment.connect_value_changed(move |_| this.look_again());
        }
    }

    fn moved(&self, to: Option<(f64, f64)>) {
        self.at.set(to);
        self.look();
    }

    /// Looks again once the list has laid out what just changed. Costs
    /// nothing while the pointer is elsewhere.
    pub(super) fn look_again(self: &Rc<Self>) {
        if self.at.get().is_none() || self.looking.replace(true) {
            return;
        }
        let this = Rc::clone(self);
        // Idle work runs after the frame's layout.
        glib::idle_add_local_once(move || {
            this.looking.set(false);
            this.look();
        });
    }

    /// Shows the buttons of the row under the pointer, and puts away those
    /// of the row it left.
    fn look(&self) {
        let now = self
            .at
            .get()
            .zip(self.view.upgrade())
            .and_then(|((x, y), view)| view.pick(x, y, gtk::PickFlags::DEFAULT))
            .and_then(|under| under.ancestor(ThreadRow::static_type()))
            .and_downcast::<ThreadRow>();
        if let Some(before) = self.over.upgrade()
            && Some(&before) != now.as_ref()
        {
            before.show_buttons(RowButtons::default());
        }
        self.over.set(now.as_ref());
        if let Some(widget) = now
            && let Some(row) = shown(&widget, &self.rows)
            && let Some(acts) = self.acts.borrow().as_ref()
        {
            widget.show_buttons((acts.offers)(&row));
        }
    }
}

/// The mail `widget` shows.
fn shown(widget: &ThreadRow, rows: &Rc<RefCell<Vec<Row>>>) -> Option<Row> {
    let position = widget.position()?;
    rows.borrow().get(position as usize).map(Rc::clone)
}

/// Hands a click on one of the buttons of `row` to the window, with the
/// mail the row shows. The selection stays as it is, so nothing opens and
/// nothing is marked read.
pub(super) fn wire(row: &ThreadRow, rows: &Rc<RefCell<Vec<Row>>>, acts: &Shared) {
    let (trash, flag) = row.buttons();
    for (button, which) in [(trash, RowButton::Trash), (flag, RowButton::Flag)] {
        let (weak, rows, acts) = (row.downgrade(), Rc::clone(rows), Rc::clone(acts));
        button.connect_clicked(move |_| {
            let mail = weak.upgrade().and_then(|row| shown(&row, &rows));
            // Out of the cell first: the press can redraw the list.
            let acts = acts.borrow().clone();
            if let (Some(mail), Some(acts)) = (mail, acts) {
                (acts.press)(&mail, which);
            }
        });
    }
}
