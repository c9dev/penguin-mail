//! The list above the message, a second place for the mail's two pages.
//! They move out of the split view into a `gtk::Paned` while the window
//! stacks them, and back when it does not. Moving the widgets keeps the
//! open message, its web view and the list as they were.
//!
//! The paned's own handle cannot take the focus or carry a value, so it is
//! left without its gestures and a separator of ours sits over the message,
//! like the column dividers.

use std::cell::Cell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, glib};
use mailrs_client::settings::{LIST_HEIGHT_LEAST, MESSAGE_HEIGHT_LEAST};
use mailrs_domain::translate::gettext;

use super::room::list_height;

pub(super) struct Above {
    /// The split view or the paned, whichever holds the pages.
    pub(super) stack: gtk::Stack,
    nav: adw::NavigationSplitView,
    list: adw::NavigationPage,
    conversation: adw::NavigationPage,
    /// The list's header, which keeps the window's buttons while stacked.
    list_header: adw::HeaderBar,
    /// Whether the assistant's panel is beside the space and holds them.
    docked: Cell<bool>,
    /// The list column's own divider, which has no job while stacked.
    list_divider: gtk::Separator,
    paned: gtk::Paned,
    /// The lower half: the divider and the message.
    lower: gtk::Box,
    pub(super) divider: gtk::Separator,
    stacked: Cell<bool>,
    /// The height the person chose. A window too short for it shows less of
    /// the list and keeps this for when it grows again.
    wanted: Cell<Option<i32>>,
    /// The list has just moved above the message, so the selected row may
    /// be out of sight.
    reveal: Cell<bool>,
    reveal_selected: Box<dyn Fn()>,
}

/// What the layout asks of the window.
pub(super) struct Hooks {
    /// Saves the list's height after a drag or a key.
    pub(super) save: Box<dyn Fn(i32)>,
    /// Puts the focus on the list, for the gestures that mean "back".
    pub(super) back: Box<dyn Fn()>,
    /// Scrolls the list to its selected row.
    pub(super) reveal: Box<dyn Fn()>,
}

impl Above {
    pub(super) fn new(
        nav: &adw::NavigationSplitView,
        list: &adw::NavigationPage,
        conversation: &adw::NavigationPage,
        list_divider: &gtk::Separator,
        list_header: &adw::HeaderBar,
        saved: Option<i32>,
        hooks: Hooks,
    ) -> Rc<Above> {
        let paned = gtk::Paned::builder()
            .orientation(gtk::Orientation::Vertical)
            .shrink_start_child(false)
            .shrink_end_child(false)
            .resize_start_child(false)
            .resize_end_child(true)
            .css_classes(["mail-above"])
            .build();
        // The handle's gestures would move the line without saving it.
        let own: Vec<gtk::EventController> = paned
            .observe_controllers()
            .into_iter()
            .filter_map(|c| c.ok().and_downcast::<gtk::EventController>())
            .filter(|c| c.is::<gtk::GestureDrag>() || c.is::<gtk::GesturePan>())
            .collect();
        for controller in own {
            paned.remove_controller(&controller);
        }
        let divider = gtk::Separator::builder()
            .orientation(gtk::Orientation::Horizontal)
            .focusable(true)
            .css_classes(["message-divider"])
            .build();
        divider.set_cursor_from_name(Some("row-resize"));
        crate::ui::describe(
            &divider,
            &gettext("Message list height"),
            &gettext(
                "Drag to resize, or use Up and Down. Home and End choose the smallest and largest heights.",
            ),
        );
        let lower = gtk::Box::new(gtk::Orientation::Vertical, 0);
        lower.append(&divider);
        paned.set_end_child(Some(&lower));
        // A stack that sizes itself to the hidden page would hold a narrow
        // or short window to the other layout's least size.
        let stack = gtk::Stack::builder()
            .hhomogeneous(false)
            .vhomogeneous(false)
            .build();
        stack.add_named(nav, Some("columns"));
        stack.add_named(&paned, Some("above"));
        list.add_css_class("mail-list-page");
        let this = Rc::new(Above {
            stack,
            nav: nav.clone(),
            list: list.clone(),
            conversation: conversation.clone(),
            list_divider: list_divider.clone(),
            list_header: list_header.clone(),
            docked: Cell::new(false),
            paned,
            lower,
            divider,
            stacked: Cell::new(false),
            wanted: Cell::new(saved),
            reveal: Cell::new(false),
            reveal_selected: hooks.reveal,
        });
        this.wire(hooks.save.into(), hooks.back.into());
        this
    }

    pub(super) fn nav(&self) -> &adw::NavigationSplitView {
        &self.nav
    }

    /// The assistant's panel takes the window's buttons while it is beside
    /// the space. Side by side the split view sees to that itself; stacked,
    /// the list's header is told.
    pub(super) fn set_assistant_docked(&self, docked: bool) {
        self.docked.set(docked);
        self.list_header
            .set_show_end_title_buttons(!(self.stacked.get() && docked));
    }

    pub(super) fn stacked(&self) -> bool {
        self.stacked.get()
    }

    /// Moves the pages to where `on` wants them. `open` says whether a
    /// message is open, which a narrow window then shows.
    pub(super) fn set_stacked(self: &Rc<Self>, on: bool, open: bool) {
        if self.stacked.replace(on) == on {
            return;
        }
        // Taking a page out drops the focus inside it.
        let focus = self
            .stack
            .root()
            .and_then(|root| root.focus())
            .filter(|w| w.is_ancestor(&self.list) || w.is_ancestor(&self.conversation));
        if on {
            self.nav.set_sidebar(None::<&adw::NavigationPage>);
            self.nav.set_content(None::<&adw::NavigationPage>);
            self.list.set_height_request(LIST_HEIGHT_LEAST);
            self.conversation.set_height_request(MESSAGE_HEIGHT_LEAST);
            self.conversation.set_vexpand(true);
            self.paned.set_start_child(Some(&self.list));
            self.lower.append(&self.conversation);
            self.stack.set_visible_child_name("above");
            self.reveal.set(true);
        } else {
            self.paned.set_start_child(None::<&gtk::Widget>);
            self.lower.remove(&self.conversation);
            self.list.set_height_request(-1);
            self.conversation.set_height_request(-1);
            self.conversation.set_vexpand(false);
            self.nav.set_sidebar(Some(&self.list));
            self.nav.set_content(Some(&self.conversation));
            self.nav.set_show_content(open);
            self.stack.set_visible_child_name("columns");
        }
        self.list_divider
            .set_visible(!on && !self.nav.is_collapsed());
        self.set_assistant_docked(self.docked.get());
        if let Some(focus) = focus {
            focus.grab_focus();
        }
        if on {
            // The paned says nothing when its room is what it was the last
            // time, so place the line here as well.
            let weak = Rc::downgrade(self);
            glib::idle_add_local_once(move || {
                if let Some(above) = weak.upgrade() {
                    above.place();
                }
            });
        }
    }

    /// The height the list and the message share.
    fn room(&self) -> i32 {
        self.paned.height() - self.divider.height()
    }

    /// Puts the line where the chosen height and the window allow.
    fn place(&self) {
        let room = self.room();
        if self.stacked.get() && room > 0 {
            self.paned
                .set_position(list_height(self.wanted.get(), room));
            self.divider.update_property(&[
                gtk::accessible::Property::ValueMin(f64::from(LIST_HEIGHT_LEAST)),
                gtk::accessible::Property::ValueMax(f64::from(list_height(Some(i32::MAX), room))),
                gtk::accessible::Property::ValueNow(f64::from(self.paned.position())),
            ]);
            if self.reveal.replace(false) {
                (self.reveal_selected)();
            }
        }
    }

    /// Moves the line to `height` for the person. `None` when it cannot
    /// move, which leaves the height they chose before.
    fn choose(&self, height: i32) -> Option<i32> {
        // The paned's own limits too: its handle takes a pixel, so the
        // largest height worked out here is one more than it gives.
        let height = list_height(Some(height), self.room())
            .min(self.paned.max_position())
            .max(self.paned.min_position());
        if height == self.paned.position() {
            return None;
        }
        self.wanted.set(Some(height));
        self.place();
        Some(height)
    }

    fn wire(self: &Rc<Self>, save: Rc<dyn Fn(i32)>, back: Rc<dyn Fn()>) {
        // The paned's room changes with the window. It says so while it is
        // still being allocated, so the line moves on the next idle.
        let weak = Rc::downgrade(self);
        self.paned.connect_max_position_notify(move |_| {
            let weak = weak.clone();
            glib::idle_add_local_once(move || {
                if let Some(this) = weak.upgrade() {
                    this.place();
                }
            });
        });

        // The paned measures the drag, since the line moves under the
        // pointer.
        let drag = gtk::GestureDrag::builder()
            .button(1)
            .propagation_phase(gtk::PropagationPhase::Capture)
            .build();
        let began = Rc::new(Cell::new(None));
        let moved = Rc::new(Cell::new(false));
        let before = Rc::new(Cell::new(None));
        let (weak, start, changed) = (Rc::downgrade(self), began.clone(), moved.clone());
        let wanted = before.clone();
        drag.connect_drag_begin(move |gesture, x, y| {
            start.set(None);
            changed.set(false);
            let on_divider = weak.upgrade().filter(|this| {
                this.paned
                    .compute_point(
                        &this.divider,
                        &gtk::graphene::Point::new(x as f32, y as f32),
                    )
                    .is_some_and(|p| this.divider.contains(f64::from(p.x()), f64::from(p.y())))
            });
            let Some(this) = on_divider else {
                gesture.set_state(gtk::EventSequenceState::Denied);
                return;
            };
            this.divider.grab_focus();
            start.set(Some(this.paned.position()));
            wanted.set(this.wanted.get());
            gesture.set_state(gtk::EventSequenceState::Claimed);
        });
        let (weak, start, changed) = (Rc::downgrade(self), began.clone(), moved.clone());
        drag.connect_drag_update(move |_, _, dy| {
            let (Some(this), Some(start)) = (weak.upgrade(), start.get()) else {
                return;
            };
            let dy = dy.round() as i32;
            if (dy != 0 || changed.get()) && this.choose(start.saturating_add(dy)).is_some() {
                changed.set(true);
            }
        });
        let (weak, on_release) = (Rc::downgrade(self), save.clone());
        drag.connect_drag_end(move |_, _, _| {
            let (Some(this), Some(start)) = (weak.upgrade(), began.take()) else {
                return;
            };
            // A line that ends where it began keeps the saved height, which
            // may be taller than a short window shows.
            if this.paned.position() != start {
                on_release(this.paned.position());
            } else if moved.get() {
                this.wanted.set(before.get());
            }
        });
        self.paned.add_controller(drag);

        let keys = gtk::EventControllerKey::new();
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, modifiers| {
            let Some(this) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            if modifiers.intersects(
                gdk::ModifierType::CONTROL_MASK
                    | gdk::ModifierType::ALT_MASK
                    | gdk::ModifierType::META_MASK,
            ) {
                return glib::Propagation::Proceed;
            }
            let Some(height) = key_height(this.paned.position(), key) else {
                return glib::Propagation::Proceed;
            };
            if let Some(height) = this.choose(height) {
                save(height);
            }
            glib::Propagation::Stop
        });
        self.divider.add_controller(keys);

        // What a collapsed split view takes as "back to the list". Both are
        // on the paned, so they act only while the two are stacked.
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let (weak, go) = (self.paned.downgrade(), back.clone());
        keys.connect_key_pressed(move |_, key, _, modifiers| {
            let Some(paned) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            let rtl = paned.direction() == gtk::TextDirection::Rtl;
            let arrow = if rtl { gdk::Key::Right } else { gdk::Key::Left };
            // In a text field, Alt and an arrow stay with the text.
            if key != arrow
                || !modifiers.contains(gdk::ModifierType::ALT_MASK)
                || !crate::ui::letters_free(paned.root())
            {
                return glib::Propagation::Proceed;
            }
            go();
            glib::Propagation::Stop
        });
        self.paned.add_controller(keys);
        // Capture, or the web view under it takes the button for itself.
        let button = gtk::GestureClick::builder()
            .button(8)
            .propagation_phase(gtk::PropagationPhase::Capture)
            .build();
        button.connect_pressed(move |gesture, _, _, _| {
            gesture.set_state(gtk::EventSequenceState::Claimed);
            back();
        });
        self.paned.add_controller(button);
    }
}

/// Where a key moves a line that sits `height` pixels down. The caller
/// keeps the result within the window.
fn key_height(height: i32, key: gdk::Key) -> Option<i32> {
    Some(match key {
        gdk::Key::Up => height.saturating_sub(12),
        gdk::Key::Down => height.saturating_add(12),
        gdk::Key::Home => LIST_HEIGHT_LEAST,
        gdk::Key::End => i32::MAX,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_move_the_line_up_and_down() {
        assert_eq!(key_height(300, gdk::Key::Up), Some(288));
        assert_eq!(key_height(300, gdk::Key::Down), Some(312));
        assert_eq!(key_height(300, gdk::Key::Home), Some(LIST_HEIGHT_LEAST));
        assert_eq!(list_height(key_height(300, gdk::Key::End), 800), 560);
        assert_eq!(key_height(300, gdk::Key::Tab), None);
    }
}
