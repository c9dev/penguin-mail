//! The row under the pointer, which shows Move to Trash and Flag.
//!
//! The list follows the pointer rather than each row. An update puts a new
//! widget in a row's place and scrolling moves the rows, and GTK tells
//! neither widget about a pointer that rests. The buttons would go after
//! each click until the pointer moved, so the list looks again at what is
//! under it.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gdk, glib};
use mailrs_domain::{Target, ThreadSummary};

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
    /// The row that shows its buttons, and the mail it showed then.
    over: glib::WeakRef<ThreadRow>,
    mail: RefCell<Option<Target>>,
    place: Cell<Option<u32>>,
    offered: Cell<RowButtons>,
    /// The button the pointer went down on.
    down: glib::WeakRef<gtk::Button>,
    /// The first click of this run was on a button.
    on_button: Cell<bool>,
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
            mail: RefCell::default(),
            place: Cell::new(None),
            offered: Cell::default(),
            down: glib::WeakRef::new(),
            on_button: Cell::new(false),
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
        view.add_controller(self.clicks());
        if let Some(adjustment) = view.vadjustment() {
            let this = Rc::clone(self);
            adjustment.connect_value_changed(move |_| this.look_again());
        }
    }

    /// Clicks on the buttons, found by where the pointer is. An update
    /// puts a new row under a pointer that rests, and GTK sends the next
    /// click to where the old one was, so the buttons would miss it.
    fn clicks(self: &Rc<Self>) -> gtk::GestureClick {
        let click = gtk::GestureClick::builder()
            .button(gdk::BUTTON_PRIMARY)
            .propagation_phase(gtk::PropagationPhase::Capture)
            .build();
        let this = Rc::clone(self);
        click.connect_pressed(move |click, count, x, y| {
            if this.pressed(count, x, y) {
                click.set_state(gtk::EventSequenceState::Claimed);
            }
        });
        let this = Rc::clone(self);
        click.connect_released(move |_, _, x, y| this.released(x, y));
        click
    }

    /// Takes a press at a place in the list, and says whether it was on a
    /// button. The first click of a double-click can take its row out of
    /// the list, and the second would reach the mail that moved up, so only
    /// the first counts.
    fn pressed(&self, count: i32, x: f64, y: f64) -> bool {
        let button = self.button_at(x, y);
        self.down.set(button.as_ref().filter(|_| count == 1));
        if count == 1 {
            self.on_button.set(button.is_some());
        }
        // The next row may have no buttons yet, and must not be opened.
        button.is_some() || self.on_button.get()
    }

    fn released(&self, x: f64, y: f64) {
        let down = self.down.upgrade();
        self.down.set(None);
        if let Some(button) = down.filter(|down| self.button_at(x, y).as_ref() == Some(down)) {
            button.emit_clicked();
        }
    }

    /// The row button at a place in the list, if one shows there.
    fn button_at(&self, x: f64, y: f64) -> Option<gtk::Button> {
        self.view
            .upgrade()?
            .pick(x, y, gtk::PickFlags::DEFAULT)?
            .ancestor(gtk::Button::static_type())
            .and_downcast::<gtk::Button>()
            .filter(|button| button.has_css_class("row-button"))
    }

    fn moved(&self, to: Option<(f64, f64)>) {
        self.at.set(to);
        self.look();
    }

    /// `widget` now shows `row`. The buttons are on it from its first frame
    /// when the pointer rests on that mail, and gone when the widget went to
    /// other mail. The list may be in the middle of a change, so the window
    /// is not asked here.
    pub(super) fn drawn(self: &Rc<Self>, widget: &ThreadRow, row: &ThreadSummary) {
        if self.at.get().is_some() {
            let rests = widget.position() == self.place.get()
                && self.mail.borrow().as_ref() == Some(&Target::from_row(row));
            if rests {
                widget.show_buttons(self.offered.get(), false);
                self.over.set(Some(widget));
            } else if self.over.upgrade().as_ref() == Some(widget) {
                widget.show_buttons(RowButtons::default(), false);
            }
        }
        self.look_again();
    }

    /// Looks again once the list has laid out what just changed. Costs
    /// nothing while the pointer is elsewhere.
    pub(super) fn look_again(self: &Rc<Self>) {
        if self.at.get().is_none() || self.looking.replace(true) {
            return;
        }
        let Some(clock) = self.view.upgrade().and_then(|view| view.frame_clock()) else {
            self.looking.set(false);
            return;
        };
        // An idle can run before the layout while something else moves, and
        // would find no row there.
        let handler: Rc<Cell<Option<glib::SignalHandlerId>>> = Rc::default();
        let (this, own) = (Rc::clone(self), Rc::clone(&handler));
        handler.set(Some(clock.connect_after_paint(move |clock| {
            if let Some(handler) = own.take() {
                clock.disconnect(handler);
                this.looking.set(false);
                this.look();
            }
        })));
        clock.request_phase(gdk::FrameClockPhase::AFTER_PAINT);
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
            before.show_buttons(RowButtons::default(), true);
        }
        self.over.set(now.as_ref());
        let row = now.as_ref().and_then(|widget| shown(widget, &self.rows));
        let mail = row.as_deref().map(Target::from_row);
        // The same mail in a new row was only redrawn, as after a click, so
        // its buttons stay up rather than fade in again.
        let fade = self.mail.replace(mail.clone()) != mail;
        self.place.set(now.as_ref().and_then(ThreadRow::position));
        let acts = self.acts.borrow().clone();
        if let (Some(widget), Some(row), Some(acts)) = (now, row, acts) {
            let offered = (acts.offers)(&row);
            self.offered.set(offered);
            widget.show_buttons(offered, fade);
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

#[cfg(test)]
pub(super) mod checks {
    use super::*;
    use crate::ui::thread_list::ThreadList;

    fn spin() {
        let context = glib::MainContext::default();
        let end = std::time::Instant::now() + std::time::Duration::from_millis(400);
        while std::time::Instant::now() < end {
            while context.iteration(false) {}
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    fn mail(id: &str) -> Row {
        Rc::new(ThreadSummary {
            account_id: 1,
            id: id.into(),
            subject: id.into(),
            ..ThreadSummary::default()
        })
    }

    /// With the pointer at rest on Trash, a double-click takes one row out,
    /// and the row that moves up offers its own buttons.
    pub(in crate::ui::thread_list) fn a_double_click_trashes_one_row() {
        let list = ThreadList::new(|_| {}, |_| {});
        let window = gtk::Window::builder()
            .default_width(400)
            .default_height(500)
            .child(&list.page)
            .build();
        window.present();
        let set = |rows| list.set_rows(rows, "No Mail", "mail-unread-symbolic");
        set(vec![mail("a"), mail("b"), mail("c")]);
        let trashed: Rc<RefCell<Vec<String>>> = Rc::default();
        let gone = Rc::clone(&trashed);
        let both = RowButtons {
            trash: true,
            flag: true,
        };
        list.connect_row_buttons(
            move |_| both,
            move |row, _| gone.borrow_mut().push(row.id.clone()),
        );
        spin();
        let pointed = &list.pointed;
        let view = pointed.view.upgrade().expect("the list has a view");
        let over = |x, y| {
            view.pick(x, y, gtk::PickFlags::DEFAULT)
                .and_then(|under| under.ancestor(ThreadRow::static_type()))
                .and_downcast::<ThreadRow>()
        };
        let row = over(60.0, 20.0).expect("a row at the top of the list");
        pointed.moved(Some((60.0, 20.0)));
        spin();
        let trash = row.buttons().0;
        let middle =
            gtk::graphene::Point::new(trash.width() as f32 / 2.0, trash.height() as f32 / 2.0);
        let at = trash
            .compute_point(&view, &middle)
            .expect("the button is in the list");
        let (x, y) = (f64::from(at.x()), f64::from(at.y()));
        pointed.moved(Some((x, y)));

        assert!(pointed.pressed(1, x, y), "the press missed the button");
        pointed.released(x, y);
        assert_eq!(*trashed.borrow(), ["a"]);
        set(vec![mail("b"), mail("c")]);
        spin();
        let next = pointed.button_at(x, y);
        assert!(next.is_some(), "the row that moved up shows no buttons");
        assert!(pointed.pressed(2, x, y));
        pointed.released(x, y);
        assert_eq!(*trashed.borrow(), ["a"], "a double-click took two rows");
        assert!(pointed.pressed(1, x, y));
        pointed.released(x, y);
        assert_eq!(*trashed.borrow(), ["a", "b"]);
        window.close();
    }
}
