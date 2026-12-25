//! A calendar file opened from Files: the event card in a small window of
//! its own, with Add to Calendar.
//!
//! Nothing here reads a message. A file that is a saved invitation has no
//! mail to answer, so every request in it reads as an event to keep, and
//! the card offers what it offers for a ticket: pick a calendar, add.

use std::path::Path;
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;
use mailrs_client::calendar_file::{
    Calendars, CoreCalendars, Opened, needs_permission_line, no_calendar_note, offer, read, showing,
};
use mailrs_client::invitation::AddTo;
use mailrs_client::invitation::answers::{Imported, add_failed_line, import as import_events};
use mailrs_domain::invitation::Invitation;
use mailrs_domain::translate::gettext;

use crate::app::App;
use crate::ui::invitation::{Action, EventCard};

/// Opens `path` in a window of its own and hands the window back.
pub fn open(app: &Rc<App>, path: &Path) -> adw::Window {
    crate::ensure_gtk();
    let (window, toasts) = crate::ui::file_window::shell(&gettext("Calendar File"));

    match read(path) {
        Opened::Events(events) => show_events(app, &window, &toasts, events),
        Opened::Problem { title, why } => toasts.set_child(Some(&status(&title, &why))),
    }
    window.present();
    window
}

fn status(title: &str, description: &str) -> adw::StatusPage {
    crate::ui::file_window::status("penguin-mail-calendar-symbolic", title, description)
}

fn show_events(
    app: &Rc<App>,
    window: &adw::Window,
    toasts: &adw::ToastOverlay,
    events: Vec<Invitation>,
) {
    let all = app.accounts();
    let accounts = CoreCalendars {
        core: &app.core,
        accounts: &all,
    }
    .accounts();
    let (weak_app, weak_toasts) = (Rc::downgrade(app), toasts.downgrade());
    let card_slot: Rc<std::cell::RefCell<Option<Rc<EventCard>>>> = Rc::default();
    let card = EventCard::new({
        let card_slot = Rc::clone(&card_slot);
        let window = window.downgrade();
        move |action| {
            let (Some(app), Some(toasts), Some(card)) = (
                weak_app.upgrade(),
                weak_toasts.upgrade(),
                card_slot.borrow().clone(),
            ) else {
                return;
            };
            let toast = |text: &str| toasts.add_toast(crate::ui::toast(text));
            match action {
                Action::Import(events, target) => import(&app, &card, &toasts, events, target),
                Action::ShowInCalendar => {
                    if let Some(Some(spot)) =
                        card.with_showing(|showing| showing.on_calendar.clone())
                    {
                        app.show_window().show_spot(&spot);
                        if let Some(window) = window.upgrade() {
                            window.close();
                        }
                    }
                }
                // The file is open here; the desktop would only hand it back.
                Action::AddToCalendar => {}
                Action::Answer(..) | Action::Propose(_) | Action::GrantAccess => {
                    toast(&gettext("A file has nobody to answer to"));
                }
            }
        }
    });
    card.own_by_file();
    *card_slot.borrow_mut() = Some(Rc::clone(&card));

    let me = accounts.iter().map(|(_, email)| email.clone()).collect();
    let Some(showing) = showing(events, me) else {
        return;
    };
    let uid = showing.invitation.uid.clone();
    card.show(showing);
    // A press before the calendars are on the card has nowhere to put the events.
    card.hold_add();

    let page = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .margin_top(6)
        .margin_bottom(18)
        .margin_start(12)
        .margin_end(12)
        .build();
    page.append(&card.widget);
    if accounts.is_empty() {
        // The card would only hand the file to the desktop, which is not
        // what Add to Calendar means here.
        card.cannot_add();
        let note = gtk::Label::builder()
            .label(no_calendar_note())
            .wrap(true)
            .xalign(0.0)
            .css_classes(["invitation-meta"])
            .build();
        page.append(&note);
    }
    toasts.set_child(Some(&page));

    if !accounts.is_empty() {
        offer_calendars(app, &card, uid, all);
    }
}

/// Puts the writable calendars of every calendar account into the card's
/// picker, each account's own first.
fn offer_calendars(
    app: &Rc<App>,
    card: &Rc<EventCard>,
    uid: String,
    accounts: Vec<mailrs_domain::Account>,
) {
    let core = Rc::clone(&app.core);
    let card = Rc::downgrade(card);
    glib::spawn_future_local(async move {
        let targets = offer(&CoreCalendars {
            core: &core,
            accounts: &accounts,
        })
        .await;
        if let Some(card) = card.upgrade() {
            match targets.is_empty() {
                true => card.cannot_add(),
                false => {
                    card.set_targets(&uid, targets);
                    card.release_add();
                }
            }
        }
    });
}

fn import(
    app: &Rc<App>,
    card: &Rc<EventCard>,
    toasts: &adw::ToastOverlay,
    events: Vec<Invitation>,
    target: AddTo,
) {
    let Some(uid) = card.with_showing(|showing| showing.invitation.uid.clone()) else {
        return;
    };
    let (core, app) = (Rc::clone(&app.core), Rc::clone(app));
    let (card, toasts) = (Rc::downgrade(card), toasts.downgrade());
    glib::spawn_future_local(async move {
        let done = import_events(&core, target, events).await;
        let (Some(card), Some(toasts)) = (card.upgrade(), toasts.upgrade()) else {
            return;
        };
        let say = |text: &str| toasts.add_toast(crate::ui::toast(text));
        match done {
            Ok(Imported::Nothing(line)) => say(&line),
            Ok(Imported::Added {
                calendar,
                spots,
                toast,
            }) => {
                card.set_added(&uid, &calendar, &spots);
                if let Some(line) = toast {
                    say(&line);
                }
                // The main window reads its calendar from the copy the
                // import just wrote to.
                if let Some(window) = app.window() {
                    window.calendar_changed();
                }
            }
            Ok(Imported::NeedsPermission) => say(&needs_permission_line()),
            Err(reason) => say(&add_failed_line(&reason)),
        }
    });
}
