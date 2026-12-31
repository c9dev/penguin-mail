//! The rows of Settings' general panes as plain data: Reading, Appearance,
//! Notifications, Calendar, Writing, Sync, Storage and Privacy. Each row carries its title
//! and the line under it in the GTK page's words, whether it can be
//! changed now, and an opaque key the pane hands back to change it, so
//! the Mac window draws any pane with one view and decides nothing.
//!
//! The GTK pages build their widgets themselves; a test here keeps every
//! key this file offers working.

use mailrs_domain::translate::{fill, gettext};
use mailrs_sync::config::SyncConfig;

use super::notifying;
use crate::language;
use crate::settings::{
    CalendarClock, Change, Choice, ListLayout, Settings, cache_choices, nearest, nearest_window,
    poll_choices, window_choices, window_note,
};
use mailrs_domain::calendar::week::WeekStart;

/// One row of a pane.
#[derive(Debug, Clone, PartialEq)]
pub enum Row {
    Switch {
        key: String,
        title: String,
        line: Option<String>,
        on: bool,
        enabled: bool,
    },
    Choice {
        key: String,
        title: String,
        line: Option<String>,
        labels: Vec<String>,
        selected: usize,
        enabled: bool,
    },
}

impl Row {
    pub fn key(&self) -> &str {
        match self {
            Row::Switch { key, .. } | Row::Choice { key, .. } => key,
        }
    }

    pub fn title(&self) -> &str {
        match self {
            Row::Switch { title, .. } | Row::Choice { title, .. } => title,
        }
    }

    pub fn line(&self) -> Option<&str> {
        match self {
            Row::Switch { line, .. } | Row::Choice { line, .. } => line.as_deref(),
        }
    }
}

/// A heading and the rows under it.
#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    pub title: Option<String>,
    pub description: Option<String>,
    pub rows: Vec<Row>,
}

fn group(title: Option<String>, rows: Vec<Row>) -> Group {
    Group {
        title,
        description: None,
        rows,
    }
}

fn switch(key: &str, title: String, line: Option<String>, on: bool) -> Row {
    Row::Switch {
        key: key.into(),
        title,
        line,
        on,
        enabled: true,
    }
}

fn gated(row: Row, allowed: bool) -> Row {
    match row {
        Row::Switch {
            key,
            title,
            line,
            on,
            ..
        } => Row::Switch {
            key,
            title,
            line,
            on,
            enabled: allowed,
        },
        Row::Choice {
            key,
            title,
            line,
            labels,
            selected,
            ..
        } => Row::Choice {
            key,
            title,
            line,
            labels,
            selected,
            enabled: allowed,
        },
    }
}

fn choice<T: Choice>(key: &str, title: String, line: Option<String>, current: T) -> Row {
    Row::Choice {
        key: key.into(),
        title,
        line,
        labels: T::ALL.iter().map(|c| c.label()).collect(),
        selected: current.index() as usize,
        enabled: true,
    }
}

/// The list layouts the Mac app draws. It has no list above the message,
/// so a saved one reads as beside it.
const PANE_LAYOUTS: [ListLayout; 2] = [ListLayout::Columns, ListLayout::FullWidth];

fn list_layout(current: ListLayout) -> Row {
    Row::Choice {
        key: "list-layout".into(),
        title: gettext("List Layout"),
        line: Some(gettext(
            "Full window width shows the list alone until you open a message",
        )),
        labels: PANE_LAYOUTS.iter().map(|l| l.label()).collect(),
        selected: PANE_LAYOUTS.iter().position(|&l| l == current).unwrap_or(0),
        enabled: true,
    }
}

pub fn reading(settings: &Settings) -> Vec<Group> {
    let model = crate::booking_reader::offers(&settings.ai);
    let reads_line = if model {
        fill(
            &gettext(
                "Sends mail that looks like a booking and has no booking details built in to {connection}, to fill in a card.",
            ),
            &[(
                "connection",
                &settings
                    .ai
                    .resolved(crate::settings::Feature::Bookings)
                    .0
                    .label(),
            )],
        )
    } else {
        gettext("Choose a model on the AI page first")
    };
    vec![
        group(
            Some(gettext("Inbox")),
            vec![
                switch(
                    "threading",
                    gettext("Group Messages into Conversations"),
                    Some(gettext(
                        "Show a thread's replies together instead of one row per message",
                    )),
                    settings.threading,
                ),
                switch(
                    "inbox-categories",
                    gettext("Group Inbox into Categories"),
                    Some(gettext(
                        "Sort the inbox into Primary, Updates, Promotions, and Social, as Gmail does",
                    )),
                    settings.inbox_categories,
                ),
                switch(
                    "pull-to-refresh",
                    gettext("Pull to Check for Mail"),
                    Some(gettext(
                        "Slowly pull past the top of the message list with a touchpad",
                    )),
                    settings.pull_to_refresh,
                ),
                choice(
                    "default-category",
                    gettext("Open the Inbox On"),
                    Some(gettext("Which category the window starts on")),
                    settings.default_category,
                ),
                switch(
                    "suggest-follow-ups",
                    gettext("Suggest Follow-Ups"),
                    Some(gettext(
                        "List mail you sent that has had no reply for three days",
                    )),
                    settings.suggest_follow_ups,
                ),
                choice("mark-read", gettext("Mark as Read"), None, settings.mark_read),
                switch(
                    "follow-selection",
                    gettext("Follow Navigation After Removing Mail"),
                    Some(gettext(
                        "After deleting, archiving, or moving mail, select the neighbor in the direction you last moved",
                    )),
                    settings.follow_selection_direction,
                ),
            ],
        ),
        group(
            Some(gettext("Bookings and Orders")),
            vec![
                switch(
                    "show-booking-cards",
                    gettext("Show Booking Cards"),
                    Some(gettext(
                        "Show a card for a stay, a flight, an order, a bill or a code, and mark its mail in the list",
                    )),
                    settings.show_booking_cards,
                ),
                gated(
                    switch(
                        "read-bookings-with-assistant",
                        gettext("Read Bookings With the Assistant"),
                        Some(reads_line),
                        settings.read_bookings_with_assistant,
                    ),
                    model,
                ),
                switch(
                    "file-away-alerts",
                    gettext("File Away Sign-in Alerts and Old Codes"),
                    Some(gettext(
                        "Archive a new sign-in alert and a code that has stopped working as they are read",
                    )),
                    settings.file_away_alerts,
                ),
            ],
        ),
    ]
}

pub fn appearance(settings: &Settings) -> Vec<Group> {
    let languages = language::choices();
    let mut labels = vec![gettext("Follow System")];
    labels.extend(languages.iter().map(|l| l.name.clone()));
    let mut rows = vec![
        choice("style", gettext("Style"), None, settings.color_scheme),
        choice("text-size", gettext("Text Size"), None, settings.text_size),
        choice(
            "preview-lines",
            gettext("Message Preview"),
            Some(gettext("Lines of message text below the subject")),
            settings.preview_lines,
        ),
        choice(
            "list-density",
            gettext("List Density"),
            Some(gettext("Compact shows a message on one line")),
            settings.list_density,
        ),
        list_layout(settings.list_layout),
        switch(
            "tasks-enabled",
            gettext("Show Tasks"),
            Some(gettext("Your saved tasks are kept when this is off")),
            settings.tasks_enabled,
        ),
        switch(
            "bold-unread",
            gettext("Bold Unread Messages"),
            Some(gettext(
                "Use heavier text for unread senders, subjects, and dates",
            )),
            settings.bold_unread,
        ),
        switch(
            "bold-senders",
            gettext("Always Bold Senders"),
            Some(gettext(
                "Use heavier sender text for both read and unread messages",
            )),
            settings.bold_senders,
        ),
        switch(
            "show-avatars",
            gettext("Show Avatars"),
            Some(gettext("Show contact pictures or initials in the message list")),
            settings.show_avatars,
        ),
        switch(
            "show-protection",
            gettext("Show Security Marks"),
            Some(gettext(
                "Mark messages that arrived encrypted or signed, and show whether the sender passed the checks the mail server ran. A message shows its marks once it has been opened or downloaded",
            )),
            settings.show_protection,
        ),
    ];
    if super::rows().gpu_switch {
        rows.push(switch(
            "software-rendering",
            gettext("Draw Messages Without the GPU"),
            Some(gettext(
                "Turn on when messages show blank or garbled. Takes effect after a restart",
            )),
            settings.software_rendering,
        ));
    }
    rows.push(Row::Choice {
        key: "language".into(),
        title: gettext("Language"),
        line: Some(gettext("Penguin Mail shows a new language after a restart")),
        labels,
        selected: language::row_of(&languages, &settings.language) as usize,
        enabled: true,
    });
    vec![
        group(None, rows),
        crate::seasonal::look::switches(&settings.seasonal),
    ]
}

pub fn notifications(settings: &Settings) -> Vec<Group> {
    let on = notifying(settings);
    let mut rows = vec![
        switch(
            "notifications",
            gettext("Notify About New Mail"),
            None,
            settings.notifications,
        ),
        gated(
            switch(
                "notify-vips-only",
                gettext("Only for VIPs"),
                Some(gettext("Stay quiet about mail from everyone else")),
                settings.notify_vips_only,
            ),
            on.vips_only,
        ),
        gated(
            switch(
                "notification-previews",
                gettext("Show Sender and Subject"),
                Some(gettext("Turn off to see only how much mail arrived")),
                settings.notification_previews,
            ),
            on.previews,
        ),
    ];
    if super::rows().bold_subject {
        rows.push(gated(
            switch(
                "notification-bold-subject",
                gettext("Bold Subject"),
                None,
                settings.notification_bold_subject,
            ),
            on.bold_subject,
        ));
    }
    rows.push(gated(
        switch(
            "notification-message-preview",
            gettext("Show Message Preview"),
            Some(gettext(
                "Include a short extract of the message below the subject",
            )),
            settings.notification_message_preview,
        ),
        on.message_preview,
    ));
    rows.push(gated(
        choice(
            "notification-preview-length",
            gettext("Message Preview Length"),
            Some(gettext(
                "The desktop may show fewer characters to fit the notification",
            )),
            settings.notification_preview_length,
        ),
        on.preview_length,
    ));
    let buttons = crate::notify::Button::ALL
        .iter()
        .map(|button| {
            gated(
                switch(
                    &format!("button.{}", button.key()),
                    button.label(),
                    None,
                    settings.notification_buttons.contains(button),
                ),
                on.buttons,
            )
        })
        .collect();
    vec![
        group(Some(gettext("Notifications")), rows),
        Group {
            title: Some(gettext("Buttons")),
            description: Some(gettext(
                "What a notification offers besides opening the conversation",
            )),
            rows: buttons,
        },
    ]
}

/// The calendar's own settings; the working hours and each account's
/// Connect or Grant Access row come separately.
pub fn calendar(settings: &Settings) -> Vec<Group> {
    vec![group(
        Some(gettext("Calendar")),
        vec![
            switch(
                "event-reminders",
                gettext("Event Reminders"),
                Some(gettext(
                    "A notification before each event, at the times the event or its calendar sets",
                )),
                settings.event_reminders,
            ),
            switch(
                "show-declined-events",
                gettext("Show Declined Events"),
                Some(gettext(
                    "Events you declined or that were canceled stay on the calendar, faded and struck through",
                )),
                settings.show_declined_events,
            ),
            choice(
                "week-start",
                gettext("Week Starts On"),
                Some(gettext(
                    "Automatic follows the locale's own first day of the week",
                )),
                settings.week_start,
            ),
            choice(
                "calendar-clock",
                gettext("Time Format"),
                Some(gettext("Automatic follows the system clock format")),
                settings.calendar_clock,
            ),
        ],
    )]
}

/// The two switches of Signing and Encryption, which the Writing pane shows
/// only on a computer that has gpg or gpgsm.
pub fn protection(settings: &Settings) -> Vec<Group> {
    vec![group(
        None,
        vec![
            switch(
                "sign-by-default",
                gettext("Sign My Messages by Default"),
                Some(gettext("New messages open with Sign turned on")),
                settings.sign_by_default,
            ),
            switch(
                "encrypt-when-possible",
                gettext("Encrypt When I Can"),
                Some(gettext(
                    "Turn Encrypt on as soon as every recipient has a key or a certificate",
                )),
                settings.encrypt_when_possible,
            ),
        ],
    )]
}

pub fn writing(settings: &Settings) -> Vec<Group> {
    vec![
        group(
            Some(gettext("New Messages")),
            vec![
                choice(
                    "compose-format",
                    gettext("New Messages Start As"),
                    Some(gettext(
                        "Rich text styles the words themselves; Markdown shows its marks",
                    )),
                    settings.compose_format,
                ),
                choice(
                    "undo-send",
                    gettext("Undo Send"),
                    Some(gettext(
                        "How long you can take a message back after sending it",
                    )),
                    settings.undo_send,
                ),
                switch(
                    "check-attachments",
                    gettext("Check for Missing Attachments"),
                    Some(gettext(
                        "Ask before sending a message that promises a file and carries none",
                    )),
                    settings.check_attachments,
                ),
                switch(
                    "autosave-drafts",
                    gettext("Save Drafts While Writing"),
                    Some(gettext(
                        "Keep an open message in Drafts as you write, so closing early loses nothing",
                    )),
                    settings.autosave_drafts,
                ),
                switch(
                    "signature-separator",
                    gettext("Signature Separator"),
                    Some(gettext(
                        "Put a \"-- \" line above your signature, as mail programs have long done",
                    )),
                    settings.signature_separator,
                ),
            ],
        ),
        text_style(settings),
    ]
}

/// The font, size and color new text is written in. They go out as inline
/// styles on what the writer types, so Markdown and plain text ignore them,
/// and quoted text keeps the look it arrived with.
fn text_style(settings: &Settings) -> Group {
    use crate::richtext::choices;
    let (title, description) = choices::default_style_heading();
    Group {
        title: Some(title),
        description: Some(description),
        rows: choices::default_style_rows(&settings.compose_defaults)
            .into_iter()
            .map(|row| Row::Choice {
                key: row.key.into(),
                title: row.title,
                line: None,
                labels: row.labels,
                selected: row.selected,
                enabled: true,
            })
            .collect(),
    }
}

fn sync_choice(key: &str, title: String, line: Option<String>, choices: &[(i64, String)], at: u32) -> Row {
    Row::Choice {
        key: key.into(),
        title,
        line,
        labels: choices.iter().map(|(_, label)| label.clone()).collect(),
        selected: at as usize,
        enabled: true,
    }
}

pub fn sync(config: &SyncConfig) -> Vec<Group> {
    let polls = poll_choices();
    let poll = config.poll_seconds.map_or(30, |s| s as i64);
    vec![group(
        Some(gettext("Checking")),
        vec![sync_choice(
            "poll",
            gettext("Check for New Mail"),
            None,
            &polls,
            nearest(&polls, poll),
        )],
    )]
}

/// The Storage page's three choices about keeping mail. What takes up
/// space is read from the disk and drawn apart.
pub fn storage(config: &SyncConfig) -> Vec<Group> {
    let windows = window_choices();
    let caches = cache_choices();
    let downloads = super::prefetch_choices();
    let days = config
        .window_days
        .unwrap_or(mailrs_sync::DEFAULT_WINDOW_DAYS);
    vec![Group {
        title: Some(gettext("Keep on this computer")),
        description: Some(gettext(
            "Attachments are not kept here. They download when you open them.",
        )),
        rows: vec![
            sync_choice(
                "window",
                gettext("Mail for"),
                Some(window_note(days)),
                &windows,
                nearest_window(&windows, days),
            ),
            sync_choice(
                "cache",
                gettext("Message text up to"),
                Some(gettext("For opening mail offline")),
                &caches,
                nearest(&caches, config.body_cache_mb.unwrap_or(1024)),
            ),
            sync_choice(
                "prefetch",
                gettext("Recent inbox messages"),
                Some(gettext("Downloaded ahead for each account")),
                &downloads,
                nearest(
                    &downloads,
                    i64::try_from(config.body_prefetch_count.unwrap_or(0)).unwrap_or(i64::MAX),
                ),
            ),
        ],
    }]
}

/// The Privacy page's settings. Its counts are read from the store and
/// drawn apart, from [`super::privacy`].
pub fn privacy(settings: &Settings) -> Vec<Group> {
    vec![group(
        Some(gettext("What senders can learn")),
        vec![
            choice(
                "remote-images",
                gettext("Pictures from the web"),
                None,
                settings.remote_images,
            ),
            choice(
                "read-receipts",
                gettext("Read receipts"),
                None,
                settings.read_receipts,
            ),
            switch(
                "remove-trackers",
                gettext("Remove tracking codes from links"),
                Some(gettext("The link still opens the same page")),
                settings.remove_trackers,
            ),
            switch(
                "show-logos",
                gettext("Show sender logos"),
                Some(gettext(
                    "Asks the sender's website for its logo, once the mail has passed its checks",
                )),
                settings.show_logos,
            ),
        ],
    )]
}

/// The rows about the app when no window is open. Start at Login is the
/// system's to answer for, so the window draws it above these.
///
/// `updates` says whether this copy looks for releases itself.
pub fn startup(settings: &Settings, updates: bool) -> Vec<Group> {
    let mut rows = vec![switch(
        "menu-bar-icon",
        gettext("Menu Bar Icon"),
        Some(gettext("Shows unread mail and the next event")),
        settings.menu_bar_icon,
    )];
    if updates {
        rows.push(switch(
            "check-for-updates",
            gettext("Check for Updates"),
            Some(gettext("Look for a new release once a day")),
            settings.check_for_updates,
        ));
    }
    vec![group(Some(gettext("Startup")), rows)]
}

/// `config` with the sync row `key` set to its choice `index`, or `None`
/// for a key or index that names nothing.
pub fn set_sync(config: &SyncConfig, key: &str, index: usize) -> Option<SyncConfig> {
    let mut next = config.clone();
    match key {
        "poll" => next.poll_seconds = Some(u64::try_from(poll_choices().get(index)?.0).ok()?),
        "window" => next.window_days = Some(window_choices().get(index)?.0),
        "cache" => next.body_cache_mb = Some(cache_choices().get(index)?.0),
        "prefetch" => {
            next.body_prefetch_count =
                Some(usize::try_from(super::prefetch_choices().get(index)?.0).ok()?)
        }
        _ => return None,
    }
    Some(next)
}

fn pick<T: Choice>(index: usize, make: impl Fn(T) -> Change) -> Option<Change> {
    T::ALL.get(index).map(|c| make(*c))
}

/// The change a switch makes, or `None` for a key that is no switch.
pub fn switch_change(key: &str, on: bool) -> Option<Change> {
    if let Some(name) = key.strip_prefix("button.") {
        let button = crate::notify::Button::ALL.into_iter().find(|b| b.key() == name)?;
        return Some(Change::NotificationButton { button, show: on });
    }
    if let Some(change) = crate::seasonal::look::switched(key, on) {
        return Some(Change::Seasonal(change));
    }
    Some(match key {
        "tasks-enabled" => Change::TasksEnabled(on),
        "threading" => Change::Threading(on),
        "inbox-categories" => Change::InboxCategories(on),
        "pull-to-refresh" => Change::PullToRefresh(on),
        "suggest-follow-ups" => Change::SuggestFollowUps(on),
        "follow-selection" => Change::FollowSelectionDirection(on),
        "show-booking-cards" => Change::ShowBookingCards(on),
        "read-bookings-with-assistant" => Change::ReadBookingsWithAssistant(on),
        "file-away-alerts" => Change::FileAwayAlerts(on),
        "show-logos" => Change::ShowLogos(on),
        "remove-trackers" => Change::RemoveTrackers(on),
        "bold-unread" => Change::BoldUnread(on),
        "bold-senders" => Change::BoldSenders(on),
        "show-avatars" => Change::ShowAvatars(on),
        "show-protection" => Change::ShowProtection(on),
        "software-rendering" => Change::SoftwareRendering(on),
        "notifications" => Change::Notifications(on),
        "notify-vips-only" => Change::NotifyVipsOnly(on),
        "notification-previews" => Change::NotificationPreviews(on),
        "notification-bold-subject" => Change::NotificationBoldSubject(on),
        "notification-message-preview" => Change::NotificationMessagePreview(on),
        "menu-bar-icon" => Change::MenuBarIcon(on),
        "check-for-updates" => Change::CheckForUpdates(on),
        "event-reminders" => Change::EventReminders(on),
        "show-declined-events" => Change::ShowDeclinedEvents(on),
        "check-attachments" => Change::CheckAttachments(on),
        "autosave-drafts" => Change::AutosaveDrafts(on),
        "signature-separator" => Change::SignatureSeparator(on),
        "sign-by-default" => Change::SignByDefault(on),
        "encrypt-when-possible" => Change::EncryptWhenPossible(on),
        _ => return None,
    })
}

/// The change a choice makes over `settings`, or `None` for a key or
/// index that names nothing.
pub fn choice_change(settings: &Settings, key: &str, index: usize) -> Option<Change> {
    if matches!(key, "default-font" | "default-size" | "default-color") {
        let defaults = crate::richtext::choices::default_style_changed(
            settings.compose_defaults,
            key,
            index,
        )?;
        return Some(Change::ComposeDefaults(defaults));
    }
    match key {
        "default-category" => pick(index, Change::DefaultCategory),
        "mark-read" => pick(index, Change::MarkRead),
        "remote-images" => pick(index, Change::RemoteImages),
        "read-receipts" => pick(index, Change::ReadReceipts),
        "style" => pick(index, Change::ColorScheme),
        "text-size" => pick(index, Change::TextSize),
        "preview-lines" => pick(index, Change::PreviewLines),
        "list-density" => pick(index, Change::ListDensity),
        "list-layout" => PANE_LAYOUTS.get(index).map(|&l| Change::ListLayout(l)),
        "notification-preview-length" => pick(index, Change::NotificationPreviewLength),
        "week-start" => pick::<WeekStart>(index, Change::WeekStart),
        "calendar-clock" => pick::<CalendarClock>(index, Change::CalendarClock),
        "compose-format" => pick(index, Change::ComposeFormat),
        "undo-send" => pick(index, Change::UndoSend),
        "shortcut-preset" => pick(index, Change::ShortcutPreset),
        "language" => {
            let languages = language::choices();
            if index > languages.len() {
                return None;
            }
            let code = language::code_at(&languages, u32::try_from(index).ok()?);
            Some(Change::Language(code))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(settings: &Settings) -> Vec<Row> {
        reading(settings)
            .into_iter()
            .chain(appearance(settings))
            .chain(notifications(settings))
            .chain(calendar(settings))
            .chain(writing(settings))
            .chain(privacy(settings))
            .flat_map(|g| g.rows)
            .collect()
    }

    #[test]
    fn the_mac_pane_offers_no_layout_the_mac_lacks() {
        let settings = Settings {
            list_layout: ListLayout::Above,
            ..Settings::default()
        };
        let row = list_layout(settings.list_layout);
        assert!(matches!(row, Row::Choice { selected: 0, ref labels, .. } if labels.len() == 2));
        assert!(matches!(
            choice_change(&settings, "list-layout", 1),
            Some(Change::ListLayout(ListLayout::FullWidth))
        ));
    }

    #[test]
    fn no_two_rows_share_a_key() {
        let mut keys: Vec<String> = all(&Settings::default())
            .iter()
            .map(|row| row.key().to_string())
            .collect();
        let count = keys.len();
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), count, "a key names two rows, so one changes the other");
    }

    #[test]
    fn the_reading_pane_says_what_the_settings_hold() {
        let settings = Settings {
            threading: false,
            ..Settings::default()
        };
        let rows = reading(&settings);
        let threading = rows[0].rows.iter().find(|r| r.key() == "threading").unwrap();
        assert!(matches!(threading, Row::Switch { on: false, .. }));
        assert_eq!(rows[0].title.as_deref(), Some("Inbox"));
    }

    #[test]
    fn every_switch_and_choice_makes_a_change() {
        let settings = Settings::default();
        for row in all(&settings) {
            match &row {
                Row::Switch { key, .. } => {
                    assert!(switch_change(key, true).is_some(), "switch {key}");
                    assert!(switch_change(key, false).is_some(), "switch {key}");
                }
                Row::Choice { key, labels, .. } => {
                    for index in 0..labels.len() {
                        assert!(choice_change(&settings, key, index).is_some(), "choice {key} {index}");
                    }
                    assert!(choice_change(&settings, key, labels.len() + 10).is_none(), "{key}");
                }
            }
        }
    }

    #[test]
    fn the_signature_separator_is_a_sending_switch() {
        let on = Settings {
            signature_separator: true,
            ..Settings::default()
        };
        let row = all(&on)
            .into_iter()
            .find(|row| matches!(row, Row::Switch { key, .. } if key == "signature-separator"))
            .expect("the switch is listed");
        assert!(matches!(row, Row::Switch { on: true, .. }), "{row:?}");
        let mut settings = Settings::default();
        switch_change("signature-separator", true)
            .unwrap()
            .apply_to(&mut settings);
        assert!(settings.signature_separator);
    }

    #[test]
    fn a_switch_saves_and_reads_back() {
        let mut settings = Settings::default();
        let before = settings.threading;
        switch_change("threading", !before).unwrap().apply_to(&mut settings);
        assert_eq!(settings.threading, !before);
        let rows = reading(&settings);
        assert!(matches!(
            rows[0].rows.iter().find(|r| r.key() == "threading"),
            Some(Row::Switch { on, .. }) if *on == !before
        ));
    }

    #[test]
    fn a_choice_saves_and_reads_back() {
        let mut settings = Settings::default();
        choice_change(&Settings::default(), "style", 2).unwrap().apply_to(&mut settings);
        let rows = appearance(&settings);
        let style = rows[0].rows.iter().find(|r| r.key() == "style").unwrap();
        assert!(matches!(style, Row::Choice { selected: 2, .. }));
    }

    #[test]
    fn notification_rows_follow_the_main_switch() {
        let off = Settings {
            notifications: false,
            ..Settings::default()
        };
        let rows = notifications(&off);
        assert!(matches!(rows[0].rows[0], Row::Switch { enabled: true, .. }));
        for row in rows.iter().flat_map(|g| &g.rows).skip(1) {
            let enabled = match row {
                Row::Switch { enabled, .. } | Row::Choice { enabled, .. } => *enabled,
            };
            assert!(!enabled, "{} follows the main switch", row.key());
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_mac_notifications_pane_has_bold_subject() {
        let rows = notifications(&Settings::default());
        assert!(rows[0].rows.iter().any(|r| r.key() == "notification-bold-subject"));
        let appearance = appearance(&Settings::default());
        assert!(!appearance[0].rows.iter().any(|r| r.key() == "software-rendering"));
    }

    #[test]
    fn the_sync_pane_has_no_startup_rows_on_a_mac() {
        let groups = sync(&SyncConfig::default());
        let keys: Vec<&str> = groups.iter().flat_map(|g| &g.rows).map(Row::key).collect();
        assert_eq!(keys, ["poll"]);
    }

    #[test]
    fn a_moved_setting_keeps_its_key() {
        let keys = |groups: Vec<Group>| -> Vec<String> {
            groups
                .iter()
                .flat_map(|g| &g.rows)
                .map(|row| row.key().to_string())
                .collect()
        };
        assert_eq!(
            keys(storage(&SyncConfig::default())),
            ["window", "cache", "prefetch"]
        );
        assert_eq!(
            keys(privacy(&Settings::default())),
            [
                "remote-images",
                "read-receipts",
                "remove-trackers",
                "show-logos"
            ]
        );
        let config = set_sync(&SyncConfig::default(), "window", 3).unwrap();
        assert_eq!(config.window_days, Some(180));
    }

    #[test]
    fn the_update_switch_is_only_for_a_copy_that_looks_for_releases() {
        let keys = |updates| -> Vec<String> {
            startup(&Settings::default(), updates)[0]
                .rows
                .iter()
                .map(|row| row.key().to_string())
                .collect()
        };
        assert_eq!(keys(false), ["menu-bar-icon"]);
        assert_eq!(keys(true), ["menu-bar-icon", "check-for-updates"]);
        assert_eq!(
            switch_change("check-for-updates", false),
            Some(Change::CheckForUpdates(false))
        );
    }

    #[test]
    fn a_sync_choice_changes_one_field_and_a_bad_index_none() {
        let config = SyncConfig::default();
        let next = set_sync(&config, "window", 1).unwrap();
        assert_eq!(next.window_days, Some(window_choices()[1].0));
        assert_eq!(next.poll_seconds, config.poll_seconds);
        assert!(set_sync(&config, "window", 99).is_none());
        assert!(set_sync(&config, "nope", 0).is_none());
    }

    #[test]
    fn the_language_choice_follows_the_system_first() {
        let rows = appearance(&Settings::default());
        let language = rows[0].rows.iter().find(|r| r.key() == "language").unwrap();
        let Row::Choice { labels, selected, .. } = language else {
            panic!()
        };
        assert_eq!(labels[0], "Follow System");
        assert_eq!(*selected, 0);
    }
}
