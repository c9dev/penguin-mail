//! A calendar file handed to the app: from Files, by the desktop entry's
//! `text/calendar`, or by a second launch that the running copy answers.

use std::path::Path;
use std::rc::Rc;

use gtk::gio::prelude::ApplicationExtManual;
use gtk::glib::object::ObjectExt;
use gtk::prelude::{GtkWindowExt, WidgetExt};

use super::App;
use mailrs_client::calendar_file::{Reopen, Stamp, reopen};

impl App {
    /// Opens `path` in a window of its own, counted among the windows that
    /// keep the process from shedding its memory in the background. A file
    /// already open and unchanged is brought forward; a changed one gets a
    /// fresh window, since the mail window's Add rewrites files by title.
    pub(super) fn open_calendar_file(self: &Rc<Self>, path: &Path) {
        if self.is_locked() {
            let path = path.to_path_buf();
            return self.when_unlocked(move |app| app.open_calendar_file(&path));
        }
        let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let stamp = Stamp::of(&path);
        let held = self
            .calendar_files
            .borrow()
            .iter()
            .find(|(shown, ..)| *shown == path)
            .and_then(|(_, loaded, window)| Some((*loaded, window.upgrade()?)));
        match (
            reopen(held.as_ref().map(|(loaded, _)| *loaded), stamp),
            held,
        ) {
            (Reopen::Raise, Some((_, window))) => {
                window.present();
                return;
            }
            (Reopen::Replace, Some((_, window))) => window.close(),
            _ => {}
        }
        let path = path.as_path();
        crate::ensure_gtk();
        self.apply_style();
        self.window_opened();
        // The application is a plain GApplication, which quits when nothing
        // holds it, and a window of ours holds nothing. The hold lasts as
        // long as the window does.
        let hold = std::cell::RefCell::new(Some(self.gio.hold()));
        let window = crate::ui::ics_file::open(self, path);
        self.calendar_files
            .borrow_mut()
            .push((path.to_path_buf(), stamp, window.downgrade()));
        let app = Rc::downgrade(self);
        window.connect_destroy(move |closing| {
            hold.borrow_mut().take();
            if let Some(app) = app.upgrade() {
                // Drops this window's entry and any whose window is gone,
                // but not the entry a fresh window for the same path added.
                app.calendar_files
                    .borrow_mut()
                    .retain(|(.., window)| window.upgrade().is_some_and(|open| &open != closing));
                app.window_closed();
            }
        });
    }
}
