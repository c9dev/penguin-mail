//! The buttons of the booking and account cards that stay in the app:
//! copy a code, hide a card, hand the events to the calendar, remind
//! before a date, and open a map.

use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};
use mailrs_client::cards::run;
use mailrs_client::render::cards::Act;
use mailrs_domain::AccountId;
use mailrs_domain::booking::{Booking, calendar};
use mailrs_domain::invitation::Invitation;
use mailrs_domain::translate::gettext;
use mailrs_sync::Permitted;

use super::MainWindow;
use crate::ui::conversation::ConversationView;
use crate::ui::invitation::targets_of;
use mailrs_client::invitation::AddTo;
use mailrs_client::permission::{Occasion, Permission};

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
                    .add_toast(adw::Toast::new(&run::copied_line()));
            }
            Act::Hide(id) => {
                view.hide_card(id);
                let this = Rc::clone(self);
                glib::spawn_future_local(async move {
                    run::hide(&this.core, account_id, id).await;
                });
            }
            Act::Report(id) => self.report_card(view, account_id, id),
            Act::Calendar(id) => {
                let view = Rc::clone(view);
                self.with_booking(account_id, id, move |this, booking| {
                    this.add_booking(&view, account_id, id, booking);
                })
            }
            Act::Show(id) => {
                let view = Rc::clone(view);
                self.with_booking(account_id, id, move |this, booking| {
                    this.show_booking(&view, account_id, id, booking);
                })
            }
            Act::Remove(id) => {
                let view = Rc::clone(view);
                self.with_booking(account_id, id, move |this, booking| {
                    this.remove_booking(&view, account_id, id, booking);
                })
            }
            Act::Pass(id) => {
                let view = Rc::clone(view);
                self.with_booking(account_id, id, move |this, booking| {
                    this.show_pass(&view, &booking);
                })
            }
            Act::File(message_id, index) => self.preview_attachment_from(view, message_id, index),
            Act::Remind(id) => {
                // The card belongs to this view and this thread, which the
                // store read below must still find on screen.
                let (view, asked) = (Rc::clone(view), view.read(|open| open.target()));
                self.with_booking(account_id, id, move |this, booking| {
                    let now = chrono::Utc::now().timestamp_millis();
                    let there = asked.is_some_and(|target| view.is_showing(&target));
                    if let (true, Some(at)) = (there, calendar::remind_at(&booking, now)) {
                        this.remind(&view, at);
                    }
                })
            }
            Act::Directions(id) => self.with_booking(account_id, id, |this, booking| {
                let Some(run::Directions { geo, map }) = run::directions(&booking) else {
                    return;
                };
                let window = this.window.clone();
                match geo {
                    Some(geo) => {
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

    /// The card says the assistant got it wrong: it goes off the page, the
    /// store keeps the assistant from reading the mail again, and a toast
    /// offers Undo. Nothing is sent anywhere.
    fn report_card(self: &Rc<Self>, view: &Rc<ConversationView>, account_id: AccountId, id: i64) {
        let Some(target) = view.read(|open| open.target()) else {
            return;
        };
        let Some((message, card)) = view.take_card(id) else {
            return;
        };
        let (this, view) = (Rc::clone(self), Rc::clone(view));
        glib::spawn_future_local(async move {
            let Some(hid) = run::report(&this.core, account_id, &message, id).await else {
                view.restore_card(&target, message, card);
                this.toast(&run::report_failed_line());
                return;
            };
            let toast = adw::Toast::builder()
                .title(run::reported_line())
                .button_label(gettext("Undo"))
                .timeout(10)
                .build();
            let again = Rc::clone(&this);
            toast.connect_button_clicked(move |_| {
                let (again, view) = (Rc::clone(&again), Rc::clone(&view));
                let (message, card, target) = (message.clone(), card.clone(), target.clone());
                glib::spawn_future_local(async move {
                    if run::unreport(&again.core, account_id, &message, id, hid).await {
                        view.restore_card(&target, message, card);
                    }
                });
            });
            this.toast_overlay().add_toast(toast);
        });
    }

    /// Adds the events of a booking to a calendar the person picks, the way
    /// a calendar file does: the account's own calendar first. Events
    /// already filed go back to the calendar they went to, under the same
    /// UIDs, which is Update Calendar. An account that has no calendar to
    /// add to gets the events as an `.ics` file for the desktop, which is
    /// all an IMAP account can offer.
    fn add_booking(
        self: &Rc<Self>,
        view: &Rc<ConversationView>,
        account_id: AccountId,
        id: i64,
        booking: Booking,
    ) {
        let now = chrono::Utc::now().timestamp_millis();
        let Some(text) = calendar::ics(&booking, now) else {
            return;
        };
        let events = mailrs_client::invitation::events_of(&text).unwrap_or_default();
        let (this, view, calendars) = (Rc::clone(self), Rc::clone(view), self.core.calendar());
        glib::spawn_future_local(async move {
            let filed = this.filed_events(account_id, id).await;
            if let Some(first) = filed.first() {
                if this.says_turned_off(account_id).await {
                    return;
                }
                let target = AddTo {
                    account_id,
                    calendar: first.calendar.clone(),
                    label: String::new(),
                    primary: false,
                };
                return this
                    .import_booking(&view, id, &booking, events, target, true)
                    .await;
            }
            let listed = this
                .core
                .call(async move { calendars.calendars(account_id).await })
                .await;
            let targets = match listed {
                Ok(Permitted::Done(list)) => targets_of(account_id, list, None),
                Ok(Permitted::NeedsPermission) => {
                    return this.ask_permission(account_id, Permission::Calendar, Occasion::Offer);
                }
                Err(_) => Vec::new(),
            };
            let target = match targets.len() {
                0 => return this.hand_to_desktop(&text),
                1 => targets.into_iter().next(),
                _ => this.pick_calendar(&view, targets).await,
            };
            if let Some(target) = target {
                this.import_booking(&view, id, &booking, events, target, false)
                    .await;
            }
        });
    }

    async fn filed_events(
        &self,
        account_id: AccountId,
        id: i64,
    ) -> Vec<mailrs_store::bookings::Filed> {
        run::filed_events(&self.core, account_id, id).await
    }

    /// Opens the first filed event of a booking in the calendar. An event
    /// the copy no longer holds, since the person deleted it there, takes
    /// the link with it and the card offers Add to Calendar again.
    fn show_booking(
        self: &Rc<Self>,
        view: &Rc<ConversationView>,
        account_id: AccountId,
        id: i64,
        _booking: Booking,
    ) {
        let (this, view) = (Rc::clone(self), Rc::clone(view));
        glib::spawn_future_local(async move {
            let filed = this.filed_events(account_id, id).await;
            let spots = this.spots_of(account_id, &filed).await;
            let Some(spot) = spots.first() else {
                return this.unfile(&view, account_id, id).await;
            };
            if !this.says_turned_off(account_id).await {
                this.show_spot(spot);
            }
        });
    }

    /// Takes the filed events of a cancelled booking off the calendar,
    /// each with the calendar's own Undo toast, and forgets the link.
    fn remove_booking(
        self: &Rc<Self>,
        view: &Rc<ConversationView>,
        account_id: AccountId,
        id: i64,
        booking: Booking,
    ) {
        let (this, view) = (Rc::clone(self), Rc::clone(view));
        glib::spawn_future_local(async move {
            let filed = this.filed_events(account_id, id).await;
            let spots = this.spots_of(account_id, &filed).await;
            // The person already deleted the events there.
            if spots.is_empty() {
                return this.unfile(&view, account_id, id).await;
            }
            if this.says_turned_off(account_id).await {
                return;
            }
            let ids: Vec<String> = spots.into_iter().map(|spot| spot.id).collect();
            // Undo brings every event back and files the link again.
            let (back, window, shown) = (filed.clone(), Rc::clone(&this), Rc::clone(&view));
            let at = booking.version_at;
            let undone = move || {
                let (back, window, shown) = (back.clone(), Rc::clone(&window), Rc::clone(&shown));
                glib::spawn_future_local(async move {
                    if run::refile(&window.core, account_id, id, at, back).await {
                        shown.card_synced(id, Some(at));
                    }
                });
            };
            // The booking is unfiled only when events went off the
            // calendar: a withheld permission removes nothing.
            if this.calendar.delete_events(account_id, &ids, undone).await {
                this.unfile(&view, account_id, id).await;
            }
        });
    }

    /// Says that the account's calendar was turned off, and answers whether
    /// it was.
    async fn says_turned_off(&self, account_id: AccountId) -> bool {
        let line = run::turned_off_line(&self.core, account_id).await;
        if let Some(line) = &line {
            self.toast_overlay()
                .add_toast(crate::ui::wrapping_toast(line));
        }
        line.is_some()
    }

    async fn unfile(&self, view: &Rc<ConversationView>, account_id: AccountId, id: i64) {
        run::unfile(&self.core, account_id, id).await;
        view.card_synced(id, None);
    }

    async fn spots_of(
        &self,
        account_id: AccountId,
        filed: &[mailrs_store::bookings::Filed],
    ) -> Vec<mailrs_sync::Spot> {
        run::spots_of(&self.core, account_id, filed).await
    }

    /// The calendar the person names in a dialog, starting on the
    /// account's own. `None` when they cancel.
    async fn pick_calendar(&self, view: &ConversationView, targets: Vec<AddTo>) -> Option<AddTo> {
        let labels: Vec<&str> = targets.iter().map(|t| t.label.as_str()).collect();
        let picker = gtk::DropDown::builder()
            .model(&gtk::StringList::new(&labels))
            .selected(targets.iter().position(|t| t.primary).unwrap_or(0) as u32)
            .css_classes(["invitation-picker"])
            .build();
        let dialog = adw::AlertDialog::builder()
            .heading(gettext("Add to Calendar"))
            .extra_child(&picker)
            .build();
        dialog.add_response("cancel", &gettext("Cancel"));
        dialog.add_response("add", &gettext("Add"));
        dialog.set_response_appearance("add", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("add"));
        dialog.set_close_response("cancel");
        if dialog.choose_future(Some(&self.parent_of(view))).await != "add" {
            return None;
        }
        targets.into_iter().nth(picker.selected() as usize)
    }

    async fn import_booking(
        self: &Rc<Self>,
        view: &Rc<ConversationView>,
        id: i64,
        booking: &Booking,
        events: Vec<Invitation>,
        target: AddTo,
        update: bool,
    ) {
        let account_id = target.account_id;
        match run::file(&self.core, id, booking, events, target, update).await {
            Ok(run::Filing::Nothing(line)) => self.toast(&line),
            Ok(run::Filing::Done { line, at }) => {
                if at.is_some() {
                    view.card_synced(id, at);
                }
                self.toast(&line);
                self.calendar.reload();
            }
            Ok(run::Filing::NeedsPermission) => {
                self.ask_permission(account_id, Permission::Calendar, Occasion::Offer)
            }
            Err(err) => self.failed(&gettext("Could not add to your calendar: {reason}"), &err),
        }
    }

    fn hand_to_desktop(self: &Rc<Self>, text: &str) {
        let dir = glib::user_cache_dir()
            .join("penguin-mail")
            .join("invitations");
        let path = dir.join("booking.ics");
        if let Err(err) = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&path, text)) {
            return self.failed(&gettext("Could not save the invitation: {reason}"), &err);
        }
        let this = Rc::clone(self);
        gtk::FileLauncher::new(Some(&gio::File::for_path(&path))).launch(
            Some(&self.window),
            gio::Cancellable::NONE,
            move |result| {
                if let Err(err) = result {
                    this.failed(
                        &gettext("No app on this desktop opens invitations: {reason}"),
                        &err,
                    );
                }
            },
        );
    }

    /// The QR code of a flight's boarding pass, in a dialog the person can
    /// hold up to a scanner.
    fn show_pass(self: &Rc<Self>, view: &ConversationView, booking: &Booking) {
        let column = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(18)
            .build();
        for leg in run::pass(booking) {
            column.append(&qr_area(&leg));
            column.append(
                &gtk::Label::builder()
                    .label(&leg.name)
                    .css_classes(["heading"])
                    .build(),
            );
        }
        if column.first_child().is_none() {
            return self.toast(&run::pass_missing_line());
        }
        let dialog = adw::AlertDialog::builder()
            .heading(gettext("Boarding Pass"))
            .extra_child(&column)
            .build();
        dialog.add_response("close", &gettext("Close"));
        dialog.set_close_response("close");
        dialog.present(Some(&self.parent_of(view)));
    }

    fn with_booking(
        self: &Rc<Self>,
        account_id: AccountId,
        id: i64,
        then: impl FnOnce(&Rc<Self>, Booking) + 'static,
    ) {
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            if let Some(booking) = run::booking(&this.core, account_id, id).await {
                then(&this, booking);
            }
        });
    }
}

/// The code on a white square with its quiet zone, as a scanner needs it
/// in the dark theme too.
fn qr_area(leg: &run::PassLeg) -> gtk::DrawingArea {
    let quiet = run::QUIET_ZONE as usize;
    let width = leg.width as usize;
    let dark = leg.modules.clone();
    let side = width + 2 * quiet;
    let cell = (260 / side).max(3);
    let area = gtk::DrawingArea::builder()
        .content_width((cell * side) as i32)
        .content_height((cell * side) as i32)
        .halign(gtk::Align::Center)
        .build();
    area.update_property(&[gtk::accessible::Property::Label(&run::pass_label(
        &leg.name,
    ))]);
    area.set_draw_func(move |_, cr, _, _| {
        cr.set_source_rgb(1.0, 1.0, 1.0);
        cr.rectangle(0.0, 0.0, (cell * side) as f64, (cell * side) as f64);
        let _ = cr.fill();
        cr.set_source_rgb(0.0, 0.0, 0.0);
        for (at, _) in dark.iter().enumerate().filter(|(_, on)| **on) {
            let (x, y) = ((at % width + quiet) * cell, (at / width + quiet) * cell);
            cr.rectangle(x as f64, y as f64, cell as f64, cell as f64);
        }
        let _ = cr.fill();
    });
    area
}
