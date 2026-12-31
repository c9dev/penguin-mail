//! The two spaces beside the sidebar, mail and the calendar: switching
//! between them, the calendar's own keys, the Show Declined Events
//! entry, and what the window does when the calendar copy changes.

use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use mailrs_client::calendar::keeper::{Changed, turned_down_words};
use mailrs_domain::Account;
use mailrs_domain::translate::gettext;
use mailrs_store::calendar as store;
use mailrs_sync::calendar_copy::TurnedDown;

use super::shortcuts::{CalendarKey, Route, calendar_key};
use super::{MainWindow, toast_title};
use crate::ui::calendar::range::ViewKind;
use mailrs_client::settings::{Change, Space};

impl MainWindow {
    /// The space on screen.
    pub(super) fn space(&self) -> Space {
        match self.spaces.visible_child_name().as_deref() {
            Some("calendar") => Space::Calendar,
            Some("tasks") => Space::Tasks,
            Some("contacts") => Space::Contacts,
            _ => Space::Mail,
        }
    }

    /// Whether a main window action runs while the space on screen shows,
    /// for the actions installed outside [`super::shortcuts::MAIN_ACTIONS`].
    pub(super) fn runs_here(&self, name: &str) -> bool {
        self.route(name) == Route::Run
    }

    /// Shows `space` through the switch, which then shows it and
    /// remembers it, unless the accounts leave it nothing to show
    /// (`offered::may_show`).
    pub(in crate::ui) fn show_space(self: &Rc<Self>, space: Space) {
        if !mailrs_client::offered::may_show(
            space,
            self.sidebar.calendar_offered(),
            self.settings_with(|s| s.tasks_enabled),
            &self.accounts(),
        ) {
            return;
        }
        let name = match space {
            Space::Mail => "mail",
            Space::Calendar => "calendar",
            Space::Tasks => "tasks",
            Space::Contacts => "contacts",
        };
        self.sidebar.switch.set_active_name(Some(name));
    }

    /// Puts the mail space on screen for something that opens mail from
    /// outside, such as a notification, and keeps the first account read
    /// from switching back to the space remembered from last time.
    pub(in crate::ui) fn show_mail(self: &Rc<Self>) {
        self.space_restored.set(true);
        self.leave_files();
        self.show_space(Space::Mail);
    }

    /// Shows what the switch picked and remembers it for the next start.
    fn space_picked(self: &Rc<Self>) {
        let space = match self.sidebar.switch.active_name().as_deref() {
            Some("calendar") => Space::Calendar,
            Some("tasks") => Space::Tasks,
            Some("contacts") => Space::Contacts,
            _ => Space::Mail,
        };
        if space == self.space() {
            return;
        }
        if self.files_up() {
            self.files.forget();
        }
        // The page goes with the mail space, and its line with it.
        self.sidebar.set_files_up(false);
        self.sidebar.select(&self.shown());
        match space {
            Space::Mail => {
                self.spaces.set_visible_child_name("mail");
                self.sidebar.show_mail();
            }
            Space::Calendar => {
                self.spaces.set_visible_child_name("calendar");
                self.sidebar
                    .show_calendar(self.calendar.sidebar.upcast_ref());
                // The calendar's letters answer only inside its page, and
                // the list that had the focus is gone.
                self.calendar.take_focus();
            }
            Space::Tasks => {
                self.spaces.set_visible_child_name("tasks");
                self.sidebar.show_tasks(&self.tasks.sidebar);
                self.tasks.shown();
            }
            Space::Contacts => {
                self.spaces.set_visible_child_name("contacts");
                self.sidebar.show_contacts(&self.contacts.sidebar);
                self.contacts.reload();
                // Reading is where Google asks for a missing permission, or
                // says the People API is off in the person's project, so
                // opening Contacts names the step that fixes either.
                if let Some(app) = self.app.upgrade() {
                    app.refresh_contacts(true);
                }
            }
        }
        let mut scene = self.scene();
        scene.space = space;
        self.gate(&scene);
        if let Some(app) = self.app.upgrade() {
            app.contacts_visible.set(space == Space::Contacts);
            app.tasks_visible.set(space == Space::Tasks);
        }
        // What the space asks for changes the window's arrangement.
        if let Some(room) = self.split.parent().and_downcast::<super::room::Room>() {
            room.rearrange();
        }
        if let Some(app) = self.app.upgrade()
            && app.settings_with(|s| s.space) != space
        {
            app.change_settings(Change::Space(space));
        }
    }

    /// Connects the switch, the calendar's keys and the declined events
    /// entry.
    pub(super) fn install_spaces(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.sidebar.switch.connect_active_name_notify(move |_| {
            if let Some(win) = weak.upgrade() {
                win.space_picked();
            }
        });

        let keys = gtk::EventControllerKey::new();
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, modifiers| match weak.upgrade() {
            Some(win) => win.calendar_key_pressed(key, modifiers),
            None => glib::Propagation::Proceed,
        });
        self.calendar.page.add_controller(keys);

        let on = self.settings().show_declined_events;
        let declined =
            gio::SimpleAction::new_stateful("show-declined-events", None, &on.to_variant());
        let weak = Rc::downgrade(self);
        declined.connect_change_state(move |action, value| {
            let (Some(win), Some(on)) = (weak.upgrade(), value.and_then(|v| v.get::<bool>()))
            else {
                return;
            };
            action.set_state(&on.to_variant());
            if let Some(app) = win.app.upgrade() {
                app.change_settings(Change::ShowDeclinedEvents(on));
            }
        });
        self.actions.add_action(&declined);
        self.gate(&self.scene());
    }

    /// A key on the calendar page. Letters give way while a field has the
    /// focus, as mail's do.
    fn calendar_key_pressed(
        self: &Rc<Self>,
        key: gdk::Key,
        modifiers: gdk::ModifierType,
    ) -> glib::Propagation {
        if self.typing() || self.space() != Space::Calendar {
            return glib::Propagation::Proceed;
        }
        let Some(command) = calendar_key(key, modifiers) else {
            return glib::Propagation::Proceed;
        };
        let calendar = &self.calendar;
        match command {
            CalendarKey::Today => calendar.today(),
            CalendarKey::Day => calendar.set_kind(ViewKind::Day),
            CalendarKey::Week => calendar.set_kind(ViewKind::Week),
            CalendarKey::Month => calendar.set_kind(ViewKind::Month),
            CalendarKey::Agenda => calendar.set_kind(ViewKind::Agenda),
            CalendarKey::Previous => calendar.step(-1),
            CalendarKey::Next => calendar.step(1),
            CalendarKey::Search => calendar.focus_search(),
            CalendarKey::Delete => calendar.delete_focused(),
            CalendarKey::NewEvent => calendar.quick_create(),
            CalendarKey::GoToDate => calendar.go_to_date(),
            CalendarKey::Undo => calendar.undo_last_held(),
            CalendarKey::Refresh => calendar.refresh_now(),
        }
        glib::Propagation::Stop
    }

    /// Hands the calendar the accounts just read, and shows or hides the
    /// switch: it shows with any account, since a calendar link needs no
    /// account that offers a calendar, and the calendar space says so when
    /// none does. The first read also goes back to the space shown last.
    pub(super) fn accounts_for_calendar(self: &Rc<Self>, accounts: &[Account]) {
        let remembered = self.settings().space;
        let shown = mailrs_client::calendar::spaces::spaces(accounts, self.space());
        self.sidebar.set_calendar_offered(shown.calendar_offered);
        self.sidebar.set_switch_visible(shown.switch_visible);
        if let Some(space) = shown.forced {
            self.show_space(space);
        }
        if shown.switch_visible && !self.space_restored.get() {
            self.space_restored.set(true);
            self.show_space(remembered);
        }
        // Imported mail has no calendar to list.
        let calendar_accounts = mailrs_domain::without_place(accounts)
            .iter()
            .map(|account| {
                (
                    account.clone(),
                    self.offers(account.id),
                    self.withheld(account.id),
                )
            })
            .collect();
        self.calendar.set_accounts(calendar_accounts);
    }

    /// What the window does after the calendar copy read the provider:
    /// the view reads the copy again when an event or the list of
    /// calendars changed, each change the provider turned down gets a
    /// toast, and an account that wants a permission redraws its row in
    /// the calendar's sidebar.
    pub fn calendar_copy_changed(self: &Rc<Self>, changed: &Changed) {
        if changed.reload {
            self.calendar.reload();
        }
        if changed.next_event {
            self.refresh_next_event();
        }
        for turned_down in &changed.turned_down {
            self.say_turned_down(turned_down.clone());
        }
    }

    /// Toasts a change the provider turned down, with Show Event while
    /// the copy still holds the event; the provider may have deleted it.
    fn say_turned_down(self: &Rc<Self>, turned_down: TurnedDown) {
        let this = Rc::clone(self);
        glib::spawn_future_local(async move {
            let (account_id, calendar, id) = (
                turned_down.account_id,
                turned_down.calendar.clone(),
                turned_down.event.clone(),
            );
            let event = this
                .core
                .read(move |c| store::event(c, account_id, &calendar, &id))
                .await
                .ok()
                .flatten();
            let toast = adw::Toast::builder()
                .title(toast_title(&turned_down_words(&turned_down)))
                .timeout(8)
                .build();
            if let Some(event) = event {
                let start = event.start;
                toast.set_button_label(Some(&gettext("Show Event")));
                let weak = Rc::downgrade(&this);
                toast.connect_button_clicked(move |_| {
                    let Some(win) = weak.upgrade() else { return };
                    win.show_space(Space::Calendar);
                    win.calendar.open(
                        turned_down.account_id,
                        &turned_down.calendar,
                        &turned_down.event,
                        start,
                    );
                });
            }
            this.toasts.add_toast(toast);
        });
    }
}
