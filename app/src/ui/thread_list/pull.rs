//! A deliberate overscroll at the top runs the same action as Check for Mail.
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use adw::prelude::*;
use gtk::{gdk, glib};
use mailrs_client::pull::Pull as Gesture;

pub(super) struct Pull {
    pub widget: gtk::Overlay,
    gesture: RefCell<Gesture>,
    scroll: gtk::EventControllerScroll,
    indicator: gtk::Box,
    progress: gtk::ProgressBar,
    label: gtk::Label,
}

impl Pull {
    pub fn new(stack: &gtk::Stack, scroller: &gtk::ScrolledWindow) -> Rc<Self> {
        let indicator = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .halign(gtk::Align::Center)
            .valign(gtk::Align::Start)
            .margin_top(8)
            .can_target(false)
            .css_classes(["osd", "toolbar"])
            .visible(false)
            .build();
        let label = gtk::Label::builder()
            .margin_start(12)
            .margin_end(12)
            .margin_top(8)
            .build();
        let progress = gtk::ProgressBar::builder()
            .margin_start(12)
            .margin_end(12)
            .margin_bottom(8)
            .build();
        super::super::name(&progress, &Gesture::default().words());
        indicator.append(&label);
        indicator.append(&progress);
        let widget = gtk::Overlay::builder().child(stack).build();
        widget.add_overlay(&indicator);
        let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::BOTH_AXES);
        scroll.set_propagation_phase(gtk::PropagationPhase::None);
        let this = Rc::new(Self {
            widget,
            indicator,
            progress,
            label,
            gesture: RefCell::new(Gesture::default()),
            scroll: scroll.clone(),
        });
        let weak = Rc::downgrade(&this);
        scroll.connect_scroll_begin(move |controller| {
            if controller.propagation_phase() == gtk::PropagationPhase::Capture
                && let Some(this) = weak.upgrade()
            {
                this.reset();
                this.gesture.borrow_mut().begin();
            }
        });
        let weak = Rc::downgrade(&this);
        let (stack, scroller) = (stack.downgrade(), scroller.downgrade());
        scroll.connect_scroll(move |controller, dx, dy| {
            let (Some(this), Some(stack), Some(scroller)) =
                (weak.upgrade(), stack.upgrade(), scroller.upgrade())
            else {
                return glib::Propagation::Proceed;
            };
            let empty = stack.visible_child_name().as_deref() == Some("empty");
            let at_top = empty
                || (stack.visible_child_name().as_deref() == Some("list")
                    && scroller.vadjustment().value() <= scroller.vadjustment().lower() + 0.5);
            // Wheel units on Linux touchpads describe lines, surface units pixels.
            let scale = if controller.unit() == gdk::ScrollUnit::Wheel {
                40.0
            } else {
                1.0
            };
            let fire =
                this.gesture
                    .borrow_mut()
                    .scroll(at_top, dx * scale, dy * scale, Instant::now());
            let fraction = this.gesture.borrow().fraction();
            this.indicator.set_visible(fraction > 0.0);
            this.progress.set_fraction(fraction);
            this.label.set_label(&this.gesture.borrow().words());
            if fire {
                let _ = this.widget.activate_action("win.check", None);
            }
            glib::Propagation::Proceed
        });
        let weak = Rc::downgrade(&this);
        scroll.connect_scroll_end(move |_| {
            if let Some(this) = weak.upgrade() {
                this.reset();
            }
        });
        this.widget.add_controller(scroll);
        let weak = Rc::downgrade(&this);
        this.widget.connect_unmap(move |_| {
            if let Some(this) = weak.upgrade() {
                this.reset();
            }
        });
        this
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.reset();
        self.scroll.set_propagation_phase(if enabled {
            gtk::PropagationPhase::Capture
        } else {
            gtk::PropagationPhase::None
        });
    }

    pub fn reset(&self) {
        self.gesture.borrow_mut().end();
        self.indicator.set_visible(false);
    }
}

#[cfg(test)]
pub(super) mod checks {
    use super::*;
    use gtk::gio;
    use std::cell::Cell;

    pub fn run() {
        let stack = gtk::Stack::new();
        let scroller = gtk::ScrolledWindow::new();
        stack.add_named(&scroller, Some("list"));
        let pull = Pull::new(&stack, &scroller);
        let calls = Rc::new(Cell::new(0));
        let fired = calls.clone();
        let action = gio::SimpleAction::new("check", None);
        action.connect_activate(move |_, _| fired.set(fired.get() + 1));
        let actions = gio::SimpleActionGroup::new();
        actions.add_action(&action);
        pull.widget.insert_action_group("win", Some(&actions));
        let controller = pull
            .widget
            .observe_controllers()
            .item(0)
            .unwrap()
            .downcast::<gtk::EventControllerScroll>()
            .unwrap();
        assert!(
            controller
                .flags()
                .contains(gtk::EventControllerScrollFlags::BOTH_AXES),
            "GTK must preserve both deltas for the direction check"
        );
        assert_eq!(controller.propagation_phase(), gtk::PropagationPhase::None);
        controller.emit_by_name::<()>("scroll-begin", &[]);
        controller.emit_by_name::<bool>("scroll", &[&0.0f64, &-500.0f64]);
        assert_eq!(calls.get(), 0);
        assert!(!pull.indicator.is_visible());
        pull.set_enabled(true);
        controller.emit_by_name::<()>("scroll-begin", &[]);
        for _ in 0..4 {
            controller.emit_by_name::<bool>("scroll", &[&100.0f64, &-20.0f64]);
        }
        assert!(!pull.indicator.is_visible());
        assert_eq!(calls.get(), 0);
        controller.emit_by_name::<()>("scroll-end", &[]);
        controller.emit_by_name::<()>("scroll-begin", &[]);
        controller.emit_by_name::<bool>("scroll", &[&0.0f64, &-0.25f64]);
        assert!(pull.indicator.is_visible());
        assert_eq!(calls.get(), 0);
        controller.emit_by_name::<bool>("scroll", &[&0.0f64, &-500.0f64]);
        assert_eq!(calls.get(), 0, "a fast flick does not check");
        std::thread::sleep(std::time::Duration::from_millis(400));
        controller.emit_by_name::<bool>("scroll", &[&0.0f64, &-1.0f64]);
        assert_eq!(calls.get(), 1);
        pull.set_enabled(false);
        assert!(!pull.indicator.is_visible());
        controller.emit_by_name::<()>("scroll-begin", &[]);
        controller.emit_by_name::<bool>("scroll", &[&0.0f64, &-500.0f64]);
        assert_eq!(calls.get(), 1);
        pull.set_enabled(true);
        controller.emit_by_name::<bool>("scroll", &[&0.0f64, &-500.0f64]);
        assert_eq!(calls.get(), 1, "enabling needs a fresh gesture");
        controller.emit_by_name::<()>("scroll-end", &[]);
        assert!(!pull.indicator.is_visible());
    }
}
