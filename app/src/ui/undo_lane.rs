//! The dark pill that slides up under a page to say what just happened,
//! with Undo while there is something to take back. Contacts and Tasks use
//! it the same way.

use std::cell::RefCell;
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
    timer: RefCell<Option<glib::SourceId>>,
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
            timer: RefCell::new(None),
        }
    }

    /// Shows `words`, with Undo when `undoable`. `expired` runs when the pill
    /// goes by itself, so the owner drops what Undo would have run.
    pub fn say(&self, words: &str, undoable: bool, expired: impl FnOnce() + 'static) {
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
        let id = glib::timeout_add_local_once(STAYS, move || {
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
