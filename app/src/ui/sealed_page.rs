//! The composer's Preview, its forwarded message and a signature's preview:
//! a page that runs no script, so it cannot be asked whether it answers.

use std::cell::Cell;
use std::rc::Rc;

use gtk::glib;
use gtk::prelude::*;
use mailrs_client::compose::preview_page;
use mailrs_client::sanitize::{sanitize_html, without_styles};

use super::conversation::watch::{Patience, TICK};
use crate::web::WebView;

/// One sealed page. Mail whose styles keep it busy is drawn without them.
#[derive(Clone)]
pub struct SealedPage {
    view: WebView,
    /// The number of the last load.
    loads: Rc<Cell<u64>>,
    /// The last load to come in whole.
    loaded: Rc<Cell<u64>>,
}

impl SealedPage {
    pub fn new() -> SealedPage {
        let page = SealedPage {
            view: WebView::sealed(),
            loads: Rc::default(),
            loaded: Rc::default(),
        };
        // The load under way, since a newer one may be asked for before an
        // older one says it is in.
        let under_way = Rc::new(Cell::new(0));
        let (loads, begun) = (Rc::clone(&page.loads), Rc::clone(&under_way));
        page.view.on_begun(move || begun.set(loads.get()));
        let loaded = Rc::clone(&page.loaded);
        page.view.on_loaded(move || loaded.set(under_way.get()));
        page
    }

    pub fn widget(&self) -> gtk::Widget {
        self.view.widget()
    }

    /// Draws `body` as [`preview_page`] does.
    pub fn show(&self, title: &str, body: &str, dark: bool) {
        if self.loaded.get() != self.loads.get() {
            // The page may be stuck on what it was given last, and this body
            // would wait behind it and take the blame.
            self.view.end();
        }
        let load = self.loads.get() + 1;
        self.loads.set(load);
        self.view.load_html(&preview_page(title, body, dark));
        let (title, body) = (title.to_string(), body.to_string());
        // Kept past its window, so that a stuck page is ended even then.
        let view = self.view.clone();
        let (loads, loaded) = (Rc::clone(&self.loads), Rc::clone(&self.loaded));
        glib::spawn_future_local(async move {
            for styled in [true, false] {
                let mut patience = Patience::with(false);
                loop {
                    let from = std::time::Instant::now();
                    glib::timeout_future(TICK).await;
                    if loads.get() != load || loaded.get() == load {
                        return;
                    }
                    if patience.is_over(from.elapsed()) {
                        break;
                    }
                }
                tracing::warn!(styled, "a message's preview stopped answering");
                view.end();
                if view.widget().root().is_none() {
                    return;
                }
                if styled {
                    let plain = without_styles(&sanitize_html(&body, None));
                    view.load_html(&preview_page(&title, &plain, dark));
                }
            }
        });
    }
}

#[cfg(test)]
pub(crate) mod checks {
    use super::SealedPage;
    use gtk::prelude::*;
    use std::time::{Duration, Instant};

    /// Waits for the last body shown to come in whole.
    async fn came(page: &SealedPage, seconds: u64) {
        let from = Instant::now();
        while page.loaded.get() != page.loads.get() {
            assert!(
                from.elapsed() < Duration::from_secs(seconds),
                "the preview never came"
            );
            gtk::glib::timeout_future(Duration::from_millis(50)).await;
        }
    }

    pub(crate) async fn a_preview_that_hangs_is_drawn_without_its_styles() {
        let page = SealedPage::new();
        let window = gtk::Window::builder().child(&page.widget()).build();
        window.present();
        let endless = crate::ui::conversation::checks::endless();
        page.show("Preview", "<p>Hello</p>", false);
        gtk::glib::timeout_future(Duration::from_millis(5)).await;
        page.show("Preview", &endless, false);
        let from = Instant::now();
        came(&page, 40).await;
        assert!(from.elapsed() > Duration::from_secs(5), "it never hung");

        // The next body neither waits for one that hangs nor takes its blame.
        page.show("Preview", &endless, false);
        gtk::glib::timeout_future(Duration::from_secs(1)).await;
        page.show("Preview", "<p>Hello</p>", false);
        came(&page, 5).await;
        window.destroy();
    }
}
