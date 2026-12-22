//! The dark pill that slides up under a page to say what just happened,
//! with Undo while there is something to take back. Contacts and Tasks use
//! it the same way.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gtk::glib;
use mailrs_domain::translate::gettext;

/// How long the pill stays.
const STAYS: Duration = Duration::from_secs(10);

pub struct Lane {
    pub revealer: gtk::Revealer,
    text: gtk::Label,
    pub undo: gtk::Button,
    timer: Rc<RefCell<Option<glib::SourceId>>>,
}

impl Lane {
    pub fn new() -> Lane {
        let text = gtk::Label::builder()
            .wrap(true)
            .xalign(0.0)
            .max_width_chars(60)
            .build();
        let undo = gtk::Button::builder()
            .label(gettext("Undo"))
            .css_classes(["flat"])
            .build();
        let pill = gtk::Box::builder()
            .spacing(12)
            .halign(gtk::Align::Center)
            .css_classes(["cts-toast"])
            .build();
        pill.append(&text);
        pill.append(&undo);
        let revealer = gtk::Revealer::builder()
            .transition_type(gtk::RevealerTransitionType::SlideUp)
            .transition_duration(200)
            .child(&pill)
            .build();
        Lane {
            revealer,
            text,
            undo,
            timer: Rc::default(),
        }
    }

    /// Shows `words`, with Undo when `undoable`. `expired` runs when the pill
    /// goes by itself, so the owner drops what Undo would have run.
    pub fn say(&self, words: &str, undoable: bool, expired: impl FnOnce() + 'static) {
        self.say_for(STAYS, words, undoable, expired);
    }

    fn say_for(
        &self,
        stays: Duration,
        words: &str,
        undoable: bool,
        expired: impl FnOnce() + 'static,
    ) {
        self.text.set_label(words);
        self.undo.set_visible(undoable);
        crate::ui::name(&self.undo, &gettext("Undo"));
        let old = self.timer.borrow_mut().take();
        if let Some(old) = old {
            old.remove();
        }
        self.revealer.set_reveal_child(true);
        self.text
            .announce(words, gtk::AccessibleAnnouncementPriority::Medium);
        let revealer = self.revealer.downgrade();
        let timer = Rc::clone(&self.timer);
        let id = glib::timeout_add_local_once(stays, move || {
            // This source has run. Removing it at the next `say` would panic.
            timer.borrow_mut().take();
            expired();
            if let Some(revealer) = revealer.upgrade() {
                revealer.set_reveal_child(false);
            }
        });
        *self.timer.borrow_mut() = Some(id);
    }

    /// Takes the pill away and stops its clock.
    pub fn hide(&self) {
        let old = self.timer.borrow_mut().take();
        if let Some(old) = old {
            old.remove();
        }
        self.revealer.set_reveal_child(false);
    }
}

#[cfg(test)]
pub(crate) mod checks {
    use super::*;

    /// A second message after the first pill went by itself, which used to
    /// abort the app.
    pub(crate) fn run() {
        let lane = Lane::new();
        let gone = Rc::new(std::cell::Cell::new(0));
        for _ in 0..2 {
            let count = Rc::clone(&gone);
            lane.say_for(Duration::from_millis(20), "Done", true, move || {
                count.set(count.get() + 1)
            });
            let context = glib::MainContext::default();
            let before = gone.get();
            while gone.get() == before {
                context.iteration(true);
            }
        }
        assert_eq!(gone.get(), 2);
        lane.hide();
    }
}
