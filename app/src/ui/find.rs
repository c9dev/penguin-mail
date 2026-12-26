//! The find bar over an open conversation.
//!
//! The web engine does the finding, through the page's [`Finder`]. What
//! is kept here is the query, the place among the matches,
//! and the words the count reads: WebKit counts the matches but never
//! says which one it highlighted, so the bar counts the steps itself.

use std::cell::RefCell;
use std::rc::Rc;

use crate::ui::name;
use crate::web::{Finder, WebView};
use adw::prelude::*;
use mailrs_client::find::{Place, case_sensitive};
use mailrs_domain::translate::gettext;

/// The entry, the count, and the two arrows, over one WebView.
pub struct FindBar {
    pub widget: gtk::SearchBar,
    entry: gtk::SearchEntry,
    count: gtk::Label,
    previous: gtk::Button,
    next: gtk::Button,
    find: Finder,
    place: RefCell<Place>,
    running: RefCell<Rc<dyn Fn(bool)>>,
}

impl FindBar {
    pub fn new(webview: &WebView) -> Rc<FindBar> {
        let entry = gtk::SearchEntry::builder()
            .placeholder_text(gettext("Find in the conversation"))
            .hexpand(true)
            .build();
        let count = gtk::Label::builder()
            .css_classes(["dim-label", "numeric"])
            .build();
        let arrow = |icon: &str, tip: String| {
            gtk::Button::builder()
                .icon_name(icon)
                .tooltip_text(tip)
                .sensitive(false)
                .build()
        };
        let previous = arrow("go-up-symbolic", gettext("Previous Match"));
        let next = arrow("go-down-symbolic", gettext("Next Match"));
        name(&entry, &gettext("Find in the conversation"));
        name(&previous, &gettext("Previous Match"));
        name(&next, &gettext("Next Match"));
        // Nothing else moves between matches, so the arrows say which
        // keys do it as well.
        previous.update_property(&[gtk::accessible::Property::KeyShortcuts("Shift+Ctrl+G")]);
        next.update_property(&[gtk::accessible::Property::KeyShortcuts("Ctrl+G")]);
        let arrows = gtk::Box::builder().css_classes(["linked"]).build();
        arrows.append(&previous);
        arrows.append(&next);
        let row = gtk::Box::builder()
            .orientation(gtk::Orientation::Horizontal)
            .spacing(6)
            .build();
        row.append(&entry);
        row.append(&count);
        row.append(&arrows);
        let widget = gtk::SearchBar::builder()
            .child(&adw::Clamp::builder().maximum_size(520).child(&row).build())
            .show_close_button(false)
            .build();
        widget.connect_entry(&entry);

        let find = webview.finder();
        let this = Rc::new(FindBar {
            widget,
            entry,
            count,
            previous,
            next,
            find,
            place: RefCell::new(Place::default()),
            running: RefCell::new(Rc::new(|_| {})),
        });

        let weak = Rc::downgrade(&this);
        this.entry.connect_search_changed(move |_| {
            if let Some(bar) = weak.upgrade() {
                bar.search();
            }
        });
        for (button, forward) in [(&this.previous, false), (&this.next, true)] {
            let weak = Rc::downgrade(&this);
            button.connect_clicked(move |_| {
                if let Some(bar) = weak.upgrade() {
                    bar.step(forward);
                }
            });
        }
        // Enter, and the Ctrl+G that GTK binds inside a search entry.
        let weak = Rc::downgrade(&this);
        this.entry.connect_activate(move |_| {
            if let Some(bar) = weak.upgrade() {
                bar.step(true);
            }
        });
        let weak = Rc::downgrade(&this);
        this.entry.connect_next_match(move |_| {
            if let Some(bar) = weak.upgrade() {
                bar.step(true);
            }
        });
        let weak = Rc::downgrade(&this);
        this.entry.connect_previous_match(move |_| {
            if let Some(bar) = weak.upgrade() {
                bar.step(false);
            }
        });
        let weak = Rc::downgrade(&this);
        this.entry.connect_stop_search(move |_| {
            if let Some(bar) = weak.upgrade() {
                bar.close();
            }
        });
        let weak = Rc::downgrade(&this);
        this.find.on_found(move || {
            if let Some(bar) = weak.upgrade() {
                bar.place.borrow_mut().found();
                bar.update();
            }
        });
        let weak = Rc::downgrade(&this);
        this.find.on_counted(move |matches| {
            if let Some(bar) = weak.upgrade() {
                bar.place.borrow_mut().counted(matches);
                bar.update();
            }
        });
        let weak = Rc::downgrade(&this);
        this.find.on_failed(move || {
            if let Some(bar) = weak.upgrade() {
                bar.place.borrow_mut().missed();
                bar.update();
            }
        });
        this
    }

    /// What to do when a search starts and when it stops. The
    /// conversation opens every message while one runs, since WebKit
    /// finds nothing in a message the stylesheet has hidden.
    pub fn on_running(&self, run: impl Fn(bool) + 'static) {
        *self.running.borrow_mut() = Rc::new(run);
    }

    pub fn is_open(&self) -> bool {
        self.widget.is_search_mode()
    }

    /// Puts the bar up and takes the focus into it. A query left from
    /// last time stays, selected, so typing replaces it.
    pub fn open(&self) {
        let opening = !self.is_open();
        self.widget.set_search_mode(true);
        if opening {
            self.tell_running(true);
        }
        self.entry.grab_focus();
        self.entry.select_region(0, -1);
        if opening && !self.entry.text().is_empty() {
            self.search();
        }
    }

    /// Takes the bar down and the highlight off the page.
    pub fn close(&self) {
        if !self.is_open() {
            return;
        }
        self.widget.set_search_mode(false);
        self.find.finish();
        self.place.borrow_mut().start("");
        self.update();
        self.tell_running(false);
    }

    /// Searches again after the page was redrawn under a running search,
    /// which leaves WebKit with nothing highlighted.
    pub fn refresh(&self) {
        if self.is_open() && !self.entry.text().is_empty() {
            self.search();
        }
    }

    /// Counts the matches again after some of the page was replaced under
    /// a running search. Searching again would move the highlight to the
    /// first match and the page with it; counting leaves both alone.
    pub fn recount(&self) {
        let query = self.entry.text().to_string();
        if self.is_open() && !query.is_empty() {
            self.find.count(&query, case_sensitive(&query));
        }
    }

    fn search(&self) {
        let query = self.entry.text().to_string();
        self.place.borrow_mut().start(&query);
        match query.is_empty() {
            true => self.find.finish(),
            false => self.find.search(&query, case_sensitive(&query)),
        }
        self.update();
    }

    fn step(&self, forward: bool) {
        if self.entry.text().is_empty() {
            return;
        }
        self.place.borrow_mut().step(forward);
        match forward {
            true => self.find.next(),
            false => self.find.previous(),
        }
        self.update();
    }

    fn update(&self) {
        let place = self.place.borrow();
        let said = place.label();
        self.count.set_label(&said);
        // The count sits beside the entry as a label of its own, where a
        // reader stepping through matches never passes it. Hanging it off
        // the entry puts it where the focus already is.
        self.entry
            .update_property(&[gtk::accessible::Property::Description(&said)]);
        for arrow in [&self.previous, &self.next] {
            arrow.set_sensitive(place.matches > 0);
        }
    }

    /// The callback leaves the `RefCell` before it runs, since it reaches
    /// back into the conversation that owns this bar.
    fn tell_running(&self, running: bool) {
        let run = Rc::clone(&self.running.borrow());
        run(running);
    }
}
