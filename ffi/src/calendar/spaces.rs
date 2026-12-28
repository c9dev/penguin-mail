//! The spaces beside the sidebar for Swift: which the switch offers and
//! what its toggles count, the space on screen, the calendar's own keys and
//! the commands its menu items carry.

use std::rc::Rc;
use std::sync::atomic::{AtomicU8, Ordering};

use futures::future::LocalBoxFuture;
use mailrs_client::calendar::core_calendar::CoreCalendar;
use mailrs_client::calendar::drag::GridKey;
use mailrs_client::calendar::spaces::{CalendarKey, badge_text, space_badges, spaces, toggle_name};
use mailrs_client::offered;
use mailrs_client::settings::{Change, Space};
use mailrs_client::shortcuts::edit::{KEYMAP, Keymap};
use mailrs_client::shortcuts::mac::{self, Press};
use mailrs_client::shortcuts::{Place, lines_for, names};
use mailrs_domain::translate::gettext;
use mailrs_domain::{Account, AccountId};

use crate::commands::{KeyEquivalentData, MenuKind};
use crate::events::EngineEvent;
use crate::owner::Owned;
use crate::settings::KeyPressData;
use crate::{FfiError, PenguinMail};

/// The space on screen, for the key readers that must answer at once, as
/// the table of keys is process-wide too: one app has one window on one
/// space.
static ON_SCREEN: AtomicU8 = AtomicU8::new(0);

fn code(space: Space) -> u8 {
    match space {
        Space::Mail => 0,
        Space::Calendar => 1,
        Space::Contacts => 2,
        Space::Tasks => 3,
    }
}

/// The space the main window shows.
pub(crate) fn on_screen() -> Space {
    match ON_SCREEN.load(Ordering::SeqCst) {
        1 => Space::Calendar,
        2 => Space::Contacts,
        3 => Space::Tasks,
        _ => Space::Mail,
    }
}

/// Where the main window starts: on mail, until it says otherwise.
pub(crate) fn start_on_mail() {
    ON_SCREEN.store(code(Space::Mail), Ordering::SeqCst);
}

/// A space of the main window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SpaceKind {
    Mail,
    Calendar,
    Contacts,
    Tasks,
}

impl From<Space> for SpaceKind {
    fn from(space: Space) -> Self {
        match space {
            Space::Mail => SpaceKind::Mail,
            Space::Calendar => SpaceKind::Calendar,
            Space::Contacts => SpaceKind::Contacts,
            Space::Tasks => SpaceKind::Tasks,
        }
    }
}

impl From<SpaceKind> for Space {
    fn from(kind: SpaceKind) -> Self {
        match kind {
            SpaceKind::Mail => Space::Mail,
            SpaceKind::Calendar => Space::Calendar,
            SpaceKind::Contacts => Space::Contacts,
            SpaceKind::Tasks => Space::Tasks,
        }
    }
}

/// One toggle of the switch.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SpaceToggleData {
    pub kind: SpaceKind,
    pub title: String,
    /// What a screen reader says, with the count the badge shows.
    pub spoken: String,
    /// What the badge counts: unread mail, invitations waiting for an
    /// answer, or tasks due. It counts only while the other space shows.
    pub badge: u32,
    /// The badge as it reads, "99+" past 99; none at zero.
    pub badge_text: Option<String>,
    pub enabled: bool,
}

/// The switch between spaces.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SpaceSwitchData {
    /// The space on screen.
    pub shown: SpaceKind,
    /// The switch is there. With no account, or calendar accounts alone,
    /// there is nothing to switch between.
    pub visible: bool,
    pub toggles: Vec<SpaceToggleData>,
}

/// What a key on the calendar page asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum CalendarKeyKind {
    Today,
    Day,
    Week,
    Month,
    Agenda,
    Previous,
    Next,
    Search,
    Delete,
    NewEvent,
    GoToDate,
    Undo,
    Refresh,
}

impl From<CalendarKey> for CalendarKeyKind {
    fn from(key: CalendarKey) -> Self {
        match key {
            CalendarKey::Today => CalendarKeyKind::Today,
            CalendarKey::Day => CalendarKeyKind::Day,
            CalendarKey::Week => CalendarKeyKind::Week,
            CalendarKey::Month => CalendarKeyKind::Month,
            CalendarKey::Agenda => CalendarKeyKind::Agenda,
            CalendarKey::Previous => CalendarKeyKind::Previous,
            CalendarKey::Next => CalendarKeyKind::Next,
            CalendarKey::Search => CalendarKeyKind::Search,
            CalendarKey::Delete => CalendarKeyKind::Delete,
            CalendarKey::NewEvent => CalendarKeyKind::NewEvent,
            CalendarKey::GoToDate => CalendarKeyKind::GoToDate,
            CalendarKey::Undo => CalendarKeyKind::Undo,
            CalendarKey::Refresh => CalendarKeyKind::Refresh,
        }
    }
}

/// What a key does to the event the time grid has focused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum GridKeyKind {
    /// Move it by `steps` quarter hours.
    Move { steps: i32 },
    /// Move its start by `steps` quarter hours.
    Start { steps: i32 },
    /// Move its end by `steps` quarter hours.
    End { steps: i32 },
    /// Move it by `days` days.
    Days { days: i32 },
}

impl From<GridKey> for GridKeyKind {
    fn from(key: GridKey) -> Self {
        match key {
            GridKey::Move(steps) => GridKeyKind::Move {
                steps: steps as i32,
            },
            GridKey::Start(steps) => GridKeyKind::Start {
                steps: steps as i32,
            },
            GridKey::End(steps) => GridKeyKind::End {
                steps: steps as i32,
            },
            GridKey::Days(days) => GridKeyKind::Days { days: days as i32 },
        }
    }
}

/// A command the menu bar carries while the calendar is on screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum CalendarCommandKind {
    ShowMail,
    ShowCalendar,
    ShowContacts,
    ShowTasks,
    NewEvent,
    Delete,
    Day,
    Week,
    Month,
    Agenda,
    Today,
    GoToDate,
    Refresh,
    ShowDeclinedEvents,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CalendarCommandData {
    pub kind: CalendarCommandKind,
    pub menu: MenuKind,
    pub title: String,
    /// The chord a menu item shows. A letter answers through
    /// [`PenguinMail::calendar_letter`] and shows none.
    pub key: Option<KeyEquivalentData>,
}

fn press_of(press: KeyPressData) -> Press {
    Press {
        key_code: press.key_code,
        characters: press.characters,
        command: press.command,
        shift: press.shift,
        option: press.option,
        control: press.control,
    }
}

/// The chord a menu item for the key `wanted` shows: the first line of the
/// calendar's keys that answers it and has Command or Option in it.
fn calendar_chord(map: &Keymap, wanted: CalendarKey) -> Option<KeyEquivalentData> {
    let key = lines_for(map.preset())
        .flat_map(|line| line.keys)
        .find(|key| {
            key.place == Place::Calendar
                && mailrs_client::calendar::spaces::calendar_key(key.trigger) == Some(wanted)
                && {
                    let chord = map.chord_of(key);
                    chord.primary() || chord.alt()
                }
        })?;
    chord_data(map, key)
}

/// The chord a menu item for the main window's `action` shows.
pub(crate) fn action_chord(map: &Keymap, action: &str) -> Option<KeyEquivalentData> {
    let key = lines_for(map.preset())
        .flat_map(|line| line.keys)
        .find(|key| key.action == action && !key.letter && key.argument.is_none())?;
    chord_data(map, key)
}

fn chord_data(map: &Keymap, key: &mailrs_client::shortcuts::Key) -> Option<KeyEquivalentData> {
    let chord = map.chord_of(key);
    if !chord.primary() && !chord.alt() {
        return None;
    }
    let name = match names::char_of(chord.name()) {
        Some(c) if !c.is_control() => c.to_string(),
        _ => chord.name().to_string(),
    };
    Some(KeyEquivalentData {
        key: name,
        command: chord.primary(),
        shift: chord.shift(),
        option: chord.alt(),
    })
}

fn calendar_commands_in(map: &Keymap) -> Vec<CalendarCommandData> {
    let command = |kind, menu, title: String, key| CalendarCommandData {
        kind,
        menu,
        title,
        key,
    };
    vec![
        command(
            CalendarCommandKind::ShowMail,
            MenuKind::View,
            gettext("Mail"),
            action_chord(map, "win.show-mail"),
        ),
        command(
            CalendarCommandKind::ShowCalendar,
            MenuKind::View,
            gettext("Calendar"),
            action_chord(map, "win.show-calendar"),
        ),
        command(
            CalendarCommandKind::ShowContacts,
            MenuKind::View,
            gettext("Contacts"),
            action_chord(map, "win.show-contacts"),
        ),
        command(
            CalendarCommandKind::ShowTasks,
            MenuKind::View,
            gettext("Tasks"),
            action_chord(map, "win.show-tasks"),
        ),
        command(
            CalendarCommandKind::NewEvent,
            MenuKind::File,
            gettext("New Event"),
            calendar_chord(map, CalendarKey::NewEvent),
        ),
        command(
            CalendarCommandKind::Delete,
            MenuKind::Edit,
            gettext("Delete"),
            calendar_chord(map, CalendarKey::Delete),
        ),
        command(
            CalendarCommandKind::Day,
            MenuKind::View,
            gettext("Day"),
            calendar_chord(map, CalendarKey::Day),
        ),
        command(
            CalendarCommandKind::Week,
            MenuKind::View,
            gettext("Week"),
            calendar_chord(map, CalendarKey::Week),
        ),
        command(
            CalendarCommandKind::Month,
            MenuKind::View,
            gettext("Month"),
            calendar_chord(map, CalendarKey::Month),
        ),
        command(
            CalendarCommandKind::Agenda,
            MenuKind::View,
            gettext("Agenda"),
            calendar_chord(map, CalendarKey::Agenda),
        ),
        command(
            CalendarCommandKind::Today,
            MenuKind::View,
            gettext("Today"),
            calendar_chord(map, CalendarKey::Today),
        ),
        command(
            CalendarCommandKind::GoToDate,
            MenuKind::View,
            gettext("Go to Date…"),
            calendar_chord(map, CalendarKey::GoToDate),
        ),
        command(
            CalendarCommandKind::Refresh,
            MenuKind::View,
            gettext("Refresh"),
            calendar_chord(map, CalendarKey::Refresh),
        ),
        command(
            CalendarCommandKind::ShowDeclinedEvents,
            MenuKind::View,
            gettext("Show Declined Events"),
            None,
        ),
    ]
    .into_iter()
    .filter(|command| {
        command.kind != CalendarCommandKind::ShowTasks || map.offers("win.show-tasks")
    })
    .collect()
}

impl Owned {
    /// Puts `space` on screen and remembers it for the next start.
    fn put_on_screen(&self, space: Space) {
        ON_SCREEN.store(code(space), Ordering::SeqCst);
        self.space.set(space);
        if self.settings.settings().space != space {
            self.change_settings(Change::Space(space));
        }
    }

    /// Puts the Calendar on screen, unless the accounts leave it nothing to
    /// show, and opens the event `spot` names on the open calendar. The
    /// window reads the switch again to draw the move.
    pub(crate) async fn show_calendar_on(
        self: &Rc<Self>,
        spot: &super::records::EventSpotData,
    ) -> bool {
        let _turn = self.space_turn.lock().await;
        let now = self.space_switch().await;
        let offered_calendar = now
            .toggles
            .iter()
            .any(|t| t.kind == SpaceKind::Calendar && t.enabled);
        let accounts = self.accounts_for_spaces().await;
        if offered::may_show(
            Space::Calendar,
            offered_calendar,
            self.settings.settings().tasks_enabled,
            &accounts,
        ) {
            self.put_on_screen(Space::Calendar);
        }
        let open = self.calendars_open.borrow().values().next().cloned();
        if let Some(open) = open {
            open.show_event(spot);
        }
        true
    }

    /// The switch as the accounts leave it now: shown or hidden, with the
    /// Calendar toggle only where an account offers one, and the space on
    /// screen moved off one that went away.
    pub(crate) async fn space_switch(self: &Rc<Self>) -> SpaceSwitchData {
        let accounts = self.accounts_for_spaces().await;
        let mut asked = Vec::new();
        for account in &accounts {
            if let Some(running) = self.core.account(account.id) {
                let services = running.services();
                let offers = services.offers();
                if offers.calendar && !offered::withheld_for(Some(services)).calendar {
                    asked.push(account.id);
                }
            }
        }
        let settings = self.settings.settings();
        let tasks_enabled = settings.tasks_enabled;
        let remembered = settings.space;
        let shown = spaces(&accounts, self.space.get());
        if let Some(space) = shown.forced
            && space != self.space.get()
        {
            self.put_on_screen(space);
        }
        if shown.switch_visible && !self.space_restored.replace(true) {
            // The first read goes back to the space shown last.
            if offered::may_show(remembered, shown.calendar_offered, tasks_enabled, &accounts) {
                self.put_on_screen(remembered);
            }
        }
        if self.space.get() == Space::Tasks && !tasks_enabled {
            self.put_on_screen(offered::home_space(&accounts));
        }
        let on_screen = self.space.get();
        let unread = self.latest.all_inboxes.get();
        let waiting_count = self.waiting_count(asked).await;
        let today = chrono::Local::now().date_naive();
        let due = if tasks_enabled {
            self.core
                .read(move |c| mailrs_store::tasks::due_count(c, today))
                .await
                .unwrap_or(0)
        } else {
            0
        };
        let badges = space_badges(on_screen, unread, waiting_count, due);
        let toggle = |space: Space, count: i64, enabled: bool| SpaceToggleData {
            kind: space.into(),
            title: toggle_name(space, 0),
            spoken: toggle_name(space, count),
            badge: u32::try_from(count.max(0)).unwrap_or(u32::MAX),
            badge_text: badge_text(count),
            enabled,
        };
        let mut toggles = vec![toggle(Space::Mail, badges.mail, true)];
        if shown.calendar_offered {
            toggles.push(toggle(Space::Calendar, badges.calendar, true));
        }
        // Contacts is always one of the spaces once there is an account
        // with mail to switch from.
        if shown.switch_visible {
            toggles.push(toggle(Space::Contacts, 0, true));
            // Last, where its key, 4, puts it.
            if tasks_enabled {
                toggles.push(toggle(Space::Tasks, badges.tasks, true));
            }
        }
        SpaceSwitchData {
            shown: on_screen.into(),
            visible: shown.switch_visible,
            toggles,
        }
    }

    /// The accounts the switch counts. The demo has none when it is asked
    /// to show the first run, as `shows_welcome` says.
    async fn accounts_for_spaces(&self) -> Vec<Account> {
        if self.core.demo && std::env::var_os("MAILRS_DEMO_FIRST_RUN").is_some() {
            return Vec::new();
        }
        self.core
            .read(mailrs_store::accounts::list_accounts)
            .await
            .unwrap_or_default()
    }

    /// How many invitations wait for an answer on `accounts`.
    async fn waiting_count(&self, accounts: Vec<AccountId>) -> i64 {
        if accounts.is_empty() {
            return 0;
        }
        match CoreCalendar(Rc::clone(&self.core))
            .waiting(accounts, mailrs_sync::now_millis())
            .await
        {
            Ok(waiting) => waiting.len() as i64,
            Err(_) => 0,
        }
    }

    /// Tells Swift the switch may read differently now.
    pub(crate) fn spaces_changed(&self) {
        self.listener.changed(EngineEvent::SpacesChanged);
    }
}

#[uniffi::export]
impl PenguinMail {
    /// The switch between spaces, as the accounts leave it.
    pub async fn spaces(&self) -> Result<SpaceSwitchData, FfiError> {
        self.run(move |owned| -> LocalBoxFuture<'static, SpaceSwitchData> {
            Box::pin(async move {
                let _turn = owned.space_turn.lock().await;
                owned.space_switch().await
            })
        })
        .await
    }

    /// Shows `space` and remembers it, unless the accounts leave it nothing
    /// to show. Answers the switch as it stands after.
    pub async fn show_space(&self, space: SpaceKind) -> Result<SpaceSwitchData, FfiError> {
        let space: Space = space.into();
        self.run(move |owned| -> LocalBoxFuture<'static, SpaceSwitchData> {
            Box::pin(async move {
                let _turn = owned.space_turn.lock().await;
                let now = owned.space_switch().await;
                let offered_calendar = now
                    .toggles
                    .iter()
                    .any(|t| t.kind == SpaceKind::Calendar && t.enabled);
                let accounts = owned.accounts_for_spaces().await;
                if offered::may_show(
                    space,
                    offered_calendar,
                    owned.settings.settings().tasks_enabled,
                    &accounts,
                ) {
                    owned.put_on_screen(space);
                }
                owned.space_switch().await
            })
        })
        .await
    }

    /// The calendar's own key a press stands for, while the calendar shows.
    /// Letters give way while `typing`. It answers at once from the keys the
    /// owner applied, because a key monitor must say whether it took the
    /// press before the press goes on.
    pub fn calendar_letter(&self, press: KeyPressData, typing: bool) -> Option<CalendarKeyKind> {
        if on_screen() != Space::Calendar {
            return None;
        }
        let map = KEYMAP.read().unwrap_or_else(|e| e.into_inner());
        mac::calendar_press(&map, &press_of(press), typing).map(Into::into)
    }

    /// What a press does to the event the time grid has focused, if it is
    /// one of the grid's own keys.
    pub fn grid_letter(&self, press: KeyPressData) -> Option<GridKeyKind> {
        if on_screen() != Space::Calendar {
            return None;
        }
        let map = KEYMAP.read().unwrap_or_else(|e| e.into_inner());
        mac::grid_press(&map, &press_of(press)).map(Into::into)
    }

    /// The commands the menu bar carries for the calendar, with the chord
    /// each shows.
    pub fn calendar_commands(&self) -> Vec<CalendarCommandData> {
        calendar_commands_in(&KEYMAP.read().unwrap_or_else(|e| e.into_inner()))
    }

    /// Shows or hides the events the person declined, and redraws what is
    /// open.
    pub async fn set_show_declined(&self, on: bool) -> Result<(), FfiError> {
        self.run(move |owned| -> LocalBoxFuture<'static, ()> {
            Box::pin(async move {
                owned.change_settings(Change::ShowDeclinedEvents(on));
                owned.reload_calendars();
            })
        })
        .await
    }
}
