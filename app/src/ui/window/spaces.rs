//! The two spaces beside the sidebar, mail and the calendar: switching
//! between them, the calendar's own keys, the Show Declined Events
//! entry, and what the window does when the calendar copy changes.

use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use mailrs_domain::Account;
use mailrs_domain::translate::{fill, gettext};
use mailrs_store::calendar as store;
use mailrs_sync::calendar_copy::{Refreshed, TurnedDown};

use super::shortcuts::{CalendarKey, Route, calendar_key, route};
use super::{MainWindow, toast_title};
use crate::settings::{Change, Space};
use crate::ui::calendar::range::ViewKind;

/// What a toast says about a change the provider turned down.
fn turned_down_words(turned_down: &TurnedDown) -> String {
    if let Some(file) = &turned_down.left_out {
        return fill(
            &gettext(
                "“{title}” was saved without “{file}”, which moved or was deleted before it could upload",
            ),
            &[("title", &turned_down.title), ("file", file)],
        );
    }
    if turned_down.without_teams {
        return fill(
            &gettext(
                "“{title}” was saved without a Teams meeting, because Microsoft would not add one",
            ),
            &[("title", &turned_down.title)],
        );
    }
    if !turned_down.kept_theirs.is_empty() {
        let parts: Vec<&str> = turned_down.kept_theirs.iter().map(String::as_str).collect();
        return fill(
            &gettext(
                "Someone else changed {field} on “{title}” at the same time; their version was kept",
            ),
            &[
                ("field", &crate::protection::joined(&parts)),
                ("title", &turned_down.title),
            ],
        );
    }
    match &turned_down.reason {
        None => fill(
            &gettext("Your change to “{title}” was not saved because it changed elsewhere"),
            &[("title", &turned_down.title)],
        ),
        Some(reason) => fill(
            &gettext("Your change to “{title}” was not saved: {reason}"),
            &[("title", &turned_down.title), ("reason", reason)],
        ),
    }
}

impl MainWindow {
    /// The space on screen.
    pub(super) fn space(&self) -> Space {
        match self.spaces.visible_child_name().as_deref() {
            Some("calendar") => Space::Calendar,
            Some("contacts") => Space::Contacts,
            _ => Space::Mail,
        }
    }

    /// Whether a main window action runs while the space on screen shows,
    /// for the actions installed outside [`super::shortcuts::MAIN_ACTIONS`].
    pub(super) fn runs_here(&self, name: &str) -> bool {
        route(self.space(), name) == Route::Run
    }

    /// Shows `space` through the switch, which then shows it and
    /// remembers it, unless the accounts leave it nothing to show
    /// (`offered::may_show`).
    pub(super) fn show_space(self: &Rc<Self>, space: Space) {
        if !crate::offered::may_show(space, self.sidebar.calendar_offered(), &self.accounts()) {
            return;
        }
        let name = match space {
            Space::Mail => "mail",
            Space::Calendar => "calendar",
            Space::Contacts => "contacts",
        };
        self.sidebar.switch.set_active_name(Some(name));
    }

    /// Shows what the switch picked and remembers it for the next start.
    fn space_picked(self: &Rc<Self>) {
        let space = match self.sidebar.switch.active_name().as_deref() {
            Some("calendar") => Space::Calendar,
            Some("contacts") => Space::Contacts,
            _ => Space::Mail,
        };
        if space == self.space() {
            return;
        }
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
        self.set_calendar_only_actions_enabled(space == Space::Calendar);
        if let Some(app) = self.app.upgrade() {
            app.contacts_visible.set(space == Space::Contacts);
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
            win.calendar.reload();
        });
        self.actions.add_action(&declined);
        self.set_calendar_only_actions_enabled(false);
    }

    /// Enables or disables the actions that make sense only while the
    /// calendar shows: "Refresh" in its menu, and "Show Declined
    /// Events".
    fn set_calendar_only_actions_enabled(&self, enabled: bool) {
        for name in ["show-declined-events", "refresh-calendar"] {
            if let Some(action) = self
                .actions
                .lookup_action(name)
                .and_downcast::<gio::SimpleAction>()
            {
                action.set_enabled(enabled);
            }
        }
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
    /// switch: it shows once a running account offers a calendar (ruling
    /// R9), unless no account has mail. The first read also goes back to
    /// the space shown last.
    pub(super) fn accounts_for_calendar(self: &Rc<Self>, accounts: &[Account]) {
        let mut started = Vec::new();
        let mut waiting = false;
        for account in accounts {
            match self.core.account(account.id) {
                Some(running) => started.push(running.services().offers()),
                None => waiting = true,
            }
        }
        let remembered = self.settings().space;
        // With calendar accounts alone there is no mail to switch to: the
        // calendar shows, and the switch stays away.
        let only_calendars = crate::offered::only_calendars(accounts);
        // Contacts is always one of the spaces, so the switch shows with
        // any account that has mail; the Calendar toggle waits for an
        // account that offers one.
        let calendar = crate::offered::offers_calendar_toggle(&started, waiting, remembered);
        self.sidebar.set_calendar_offered(calendar);
        let visible = !only_calendars && !accounts.is_empty();
        self.sidebar.set_switch_visible(visible);
        if only_calendars {
            self.show_space(Space::Calendar);
        } else if !calendar && self.space() == Space::Calendar {
            self.show_space(Space::Mail);
        }
        if visible && !self.space_restored.get() {
            self.space_restored.set(true);
            self.show_space(remembered);
        }
        let calendar_accounts = accounts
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
    pub fn calendar_refreshed(self: &Rc<Self>, refreshed: &Refreshed) {
        if refreshed.events > 0
            || refreshed.calendars_changed
            || !refreshed.turned_down.is_empty()
            || !refreshed.needs_permission.is_empty()
        {
            self.calendar.reload();
        }
        if refreshed.events > 0 {
            self.refresh_next_event();
        }
        for turned_down in &refreshed.turned_down {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn turned_down(reason: Option<&str>) -> TurnedDown {
        TurnedDown {
            account_id: 1,
            calendar: "primary".into(),
            event: "e1".into(),
            title: "Dentist".into(),
            reason: reason.map(str::to_string),
            left_out: None,
            kept_theirs: Vec::new(),
            without_teams: false,
        }
    }

    #[test]
    fn a_refused_teams_meeting_is_named_with_the_event() {
        let refused = TurnedDown {
            without_teams: true,
            ..turned_down(None)
        };
        assert_eq!(
            turned_down_words(&refused),
            "“Dentist” was saved without a Teams meeting, because Microsoft would not add one"
        );
    }

    #[test]
    fn a_save_that_kept_another_app_s_part_names_it() {
        let one = TurnedDown {
            kept_theirs: vec!["the time".into()],
            ..turned_down(None)
        };
        assert_eq!(
            turned_down_words(&one),
            "Someone else changed the time on “Dentist” at the same time; their version was kept"
        );
        let two = TurnedDown {
            kept_theirs: vec!["the title".into(), "the time".into()],
            ..turned_down(None)
        };
        assert_eq!(
            turned_down_words(&two),
            "Someone else changed the title and the time on “Dentist” at the same time; their version was kept"
        );
    }

    #[test]
    fn a_file_that_moved_before_its_upload_is_named_with_the_event() {
        let left = TurnedDown {
            left_out: Some("Notes.txt".into()),
            ..turned_down(None)
        };
        assert_eq!(
            turned_down_words(&left),
            "“Dentist” was saved without “Notes.txt”, which moved or was deleted before it could upload"
        );
    }

    #[test]
    fn a_change_made_elsewhere_names_the_event() {
        assert_eq!(
            turned_down_words(&turned_down(None)),
            "Your change to “Dentist” was not saved because it changed elsewhere"
        );
    }

    #[test]
    fn a_refused_change_names_the_reason() {
        assert_eq!(
            turned_down_words(&turned_down(Some("the calendar is read-only"))),
            "Your change to “Dentist” was not saved: the calendar is read-only"
        );
    }
}
