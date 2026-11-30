//! The buttons of the booking and account cards that stay in the app:
//! copy a code, hide a card, hand the events to the calendar, remind
//! before a date, and open a map.

use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};
use mailrs_client::calendar_words::maps_url;
use mailrs_client::render::cards::Act;
use mailrs_domain::booking::{Booking, calendar};
use mailrs_domain::translate::gettext;

use super::MainWindow;
use crate::ui::conversation::ConversationView;

impl MainWindow {
    /// What a card's button does. Booking buttons look the booking up in
    /// the store by its id, so a link in a page never carries the facts.
    pub(super) fn card_action(self: &Rc<Self>, view: &Rc<ConversationView>, act: Act) {
        let Some(account_id) = view.find(|open| Some(open.account_id)) else {
            return;
        };
        match act {
            Act::Copy(text) => {
                self.window.clipboard().set_text(&text);
                self.toast_overlay()
                    .add_toast(adw::Toast::new(&gettext("Copied")));
            }
            Act::Hide(id) => {
                view.hide_card(id);
                let this = Rc::clone(self);
                glib::spawn_future_local(async move {
                    if let Some(sync) = this.core.account(account_id) {
                        let _ = this
                            .core
                            .call_for(account_id, async move { sync.hide_booking(id).await })
                            .await;
                    }
                });
            }
            Act::Calendar(id) => self.with_booking(account_id, id, |this, booking| {
                let now = chrono::Utc::now().timestamp_millis();
                let Some(text) = calendar::ics(&booking, now) else {
                    return;
                };
                let path = std::env::temp_dir().join(format!("penguin-mail-booking-{id}.ics"));
                if std::fs::write(&path, text).is_ok() {
                    gtk::FileLauncher::new(Some(&gio::File::for_path(&path))).launch(
                        Some(&this.window),
                        gio::Cancellable::NONE,
                        |_| {},
                    );
                }
            }),
            Act::Remind(id) => self.with_booking(account_id, id, |this, booking| {
                let now = chrono::Utc::now().timestamp_millis();
                if let Some(at) = calendar::remind_at(&booking, now) {
                    this.remind(at);
                }
            }),
            Act::Directions(id) => self.with_booking(account_id, id, |this, booking| {
                let Some((text, geo)) = calendar::place_of(&booking) else {
                    return;
                };
                let map = maps_url(&text);
                let window = this.window.clone();
                match geo {
                    Some((lat, lon)) => {
                        let geo = format!("geo:{lat:.6},{lon:.6}?q={lat:.6},{lon:.6}");
                        gtk::UriLauncher::new(&geo).launch(
                            Some(&window.clone()),
                            gio::Cancellable::NONE,
                            move |done| {
                                // No handler for `geo:` falls back to the map page.
                                if done.is_err() {
                                    gtk::UriLauncher::new(&map).launch(
                                        Some(&window),
                                        gio::Cancellable::NONE,
                                        |_| {},
                                    );
                                }
                            },
                        );
                    }
                    None => gtk::UriLauncher::new(&map).launch(
                        Some(&window),
                        gio::Cancellable::NONE,
                        |_| {},
                    ),
                }
            }),
        }
    }

    fn with_booking(
        self: &Rc<Self>,
        account_id: mailrs_domain::AccountId,
        id: i64,
        then: impl FnOnce(&Rc<Self>, Booking) + 'static,
    ) {
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            let Some(sync) = this.core.account(account_id) else {
                return;
            };
            let found = this
                .core
                .call_for(account_id, async move { sync.booking(id).await })
                .await;
            if let Ok(Some(booking)) = found {
                then(&this, booking);
            }
        });
    }
}
