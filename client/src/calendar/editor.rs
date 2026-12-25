//! The event editor's rules: which rows show for a draft and what each says,
//! how a pick changes the draft, and the words around them. A window draws
//! the rows; this keeps a [`Draft`] and answers a [`Form`] after every
//! change, so the GTK dialog and the Mac sheet read the same editor.
//!
//! The draft holds the rules of the event itself (`draft`); what lives here
//! is what the form around it adds: the Type row and what it hides, the
//! decline rows, the Repeats choices that follow the start day, the zone
//! tags beside the times, the calendars on offer, the video call row by
//! provider, and the reminders that fall back to the calendar's own.

use std::collections::{HashMap, HashSet};

use chrono::{Datelike, NaiveDate, NaiveTime, Offset, Timelike, Weekday};
use chrono_tz::{TZ_VARIANTS, Tz};
use mailrs_domain::calendar::repeat::{self, Custom, Ends, Frequency, Repeat};
use mailrs_domain::calendar::{self, Calendar, Declines, EVENT_COLORS, Reminder, ReminderMethod};
use mailrs_domain::translate::{fill, gettext, ngettext};
use mailrs_domain::{AccountId, EpochMillis};
use mailrs_sync::Offers;

use super::draft::{self, Draft, Part, TypeChoice};
use super::files::{self, FileRow, Finish, Uploaded, Uploads};
use crate::calendar_words::{self as words, REMINDER_CHOICES};
use crate::clock_format;

/// The Repeats row's custom units, in the order the Unit row lists them.
pub const FREQUENCIES: [Frequency; 4] = [
    Frequency::Daily,
    Frequency::Weekly,
    Frequency::Monthly,
    Frequency::Yearly,
];

/// The week as the Custom page lists it.
pub const WEEK: [Weekday; 7] = [
    Weekday::Mon,
    Weekday::Tue,
    Weekday::Wed,
    Weekday::Thu,
    Weekday::Fri,
    Weekday::Sat,
    Weekday::Sun,
];

/// The Decline row's choices, in the order it lists them.
pub const DECLINES: [Declines; 3] = [Declines::Nothing, Declines::New, Declines::All];

/// The Type row's name for `choice`.
pub fn type_words(choice: TypeChoice) -> String {
    match choice {
        TypeChoice::Event => gettext("Event"),
        TypeChoice::Focus => gettext("Focus time"),
        TypeChoice::OutOfOffice => gettext("Out of office"),
    }
}

/// The Repeats row's index for `repeat` among `presets`: its position, or
/// the row after them ("Custom…") for one none of them shows.
pub fn repeat_index(presets: &[Repeat], repeat: &Repeat) -> u32 {
    presets
        .iter()
        .position(|p| p == repeat)
        .map_or(presets.len() as u32, |i| i as u32)
}

pub fn frequency_index(frequency: Frequency) -> u32 {
    FREQUENCIES
        .iter()
        .position(|f| *f == frequency)
        .unwrap_or(1) as u32
}

/// The unit names for "every `every`": day, week, month, year.
pub fn unit_titles(every: u32) -> Vec<String> {
    vec![
        ngettext("day", "days", every),
        ngettext("week", "weeks", every),
        ngettext("month", "months", every),
        ngettext("year", "years", every),
    ]
}

/// A weekday's full name. The same words the invitation card's recurrence
/// line already uses (`domain/src/invitation/recurrence.rs`), read through
/// plain `gettext` rather than through a second function, so the template
/// gains no new msgid for them.
pub fn weekday_name(day: Weekday) -> String {
    match day {
        Weekday::Mon => gettext("Monday"),
        Weekday::Tue => gettext("Tuesday"),
        Weekday::Wed => gettext("Wednesday"),
        Weekday::Thu => gettext("Thursday"),
        Weekday::Fri => gettext("Friday"),
        Weekday::Sat => gettext("Saturday"),
        Weekday::Sun => gettext("Sunday"),
    }
}

pub fn first_letter(word: &str) -> String {
    word.chars().next().map(String::from).unwrap_or_default()
}

/// The eleven colour names, in [`EVENT_COLORS`] order.
pub fn colour_names() -> Vec<String> {
    vec![
        gettext("Lavender"),
        gettext("Sage"),
        gettext("Grape"),
        gettext("Flamingo"),
        gettext("Banana"),
        gettext("Tangerine"),
        gettext("Peacock"),
        gettext("Graphite"),
        gettext("Blueberry"),
        gettext("Basil"),
        gettext("Tomato"),
    ]
}

/// A reminder row's title and subtitle. The drop-down beside the title
/// shows the time, so the title names the row's role rather than saying the
/// time again.
pub fn reminder_row_words(method: ReminderMethod) -> (String, Option<String>) {
    let subtitle = (method == ReminderMethod::Email).then(|| gettext("By email"));
    (gettext("Reminder"), subtitle)
}

/// The Reminders group's description: a sentence while the event keeps its
/// calendar's reminders, and nothing once the person has changed them.
pub fn reminders_description(inherited: bool) -> Option<String> {
    inherited.then(|| gettext("Uses the calendar's default"))
}

/// `REMINDER_CHOICES` with `minutes` added when it is not already one of
/// them, sorted.
pub fn reminder_choice_values(minutes: u32) -> Vec<u32> {
    let mut values: Vec<u32> = REMINDER_CHOICES.to_vec();
    if !values.contains(&minutes) {
        values.push(minutes);
        values.sort_unstable();
    }
    values
}

/// The zone's name beside a time read in it, when it is not the zone the
/// person lives in, so a clock read elsewhere is never mistaken for local
/// time.
pub fn zone_tag(zone: Tz, local: Tz, at: EpochMillis) -> Option<String> {
    let instant = chrono::DateTime::from_timestamp_millis(at)?;
    let there = instant.with_timezone(&zone);
    (there.offset().fix() != instant.with_timezone(&local).offset().fix())
        .then(|| there.format("%Z").to_string())
}

/// The clock time `minutes` into a day.
fn clock_of(minutes: u32) -> NaiveTime {
    NaiveTime::from_num_seconds_from_midnight_opt(minutes * 60, 0).unwrap_or(NaiveTime::MIN)
}

/// Whether the Calendar row is a choice: always for a new event, and for an
/// existing one only when the person may move it (`may_move`) and its
/// account moves events between calendars at all.
pub fn picks_calendar(is_new: bool, may_move: bool, account_moves: bool) -> bool {
    is_new || (may_move && account_moves)
}

/// The key the Calendar row's model holds for a calendar: its account and
/// id, which together name it, since two accounts can share a calendar id.
pub fn calendar_key(account: AccountId, id: &str) -> String {
    format!("{account}\u{1f}{id}")
}

/// The entry `key` names among the Calendar row's choices.
pub fn calendar_entry<'a>(
    entries: &'a [(AccountId, String, Calendar)],
    key: &str,
) -> Option<&'a (AccountId, String, Calendar)> {
    entries
        .iter()
        .find(|(account, _, c)| calendar_key(*account, &c.id) == key)
}

/// What the editor needs to know around the draft.
#[derive(Debug, Clone, Default)]
pub struct Choices {
    /// The calendars a new event may go on, with their account's address.
    pub writable: Vec<(AccountId, String, Calendar)>,
    /// The calendars the person took off the sidebar's list, which the
    /// Calendar row leaves out.
    pub hidden: HashSet<(AccountId, String)>,
    /// Every calendar by account and id.
    pub calendars: HashMap<(AccountId, String), Calendar>,
    /// The accounts whose events can move to another calendar
    /// (`Offers::moves_events`). An existing event of any other account
    /// shows its calendar as a label.
    pub moving: HashSet<AccountId>,
    /// What each writable account's provider keeps, for the Type row and
    /// the decline choice.
    pub offers: HashMap<AccountId, Offers>,
    /// The accounts whose Teams meetings are on by default.
    pub teams_defaults: HashSet<AccountId>,
}

/// One time on a menu: minutes into the day, or minutes before for a
/// reminder, and its words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormTime {
    pub minutes: u32,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormZone {
    pub id: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormCalendar {
    pub name: String,
    /// The account's address, to tell two calendars of one name apart.
    pub detail: String,
    pub color: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormGuest {
    pub name: String,
    pub email: String,
    pub detail: String,
    pub spoken: String,
    pub removable: bool,
    /// What a screen reader says of the Remove button, none for the
    /// organizer, who stays.
    pub remove_title: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormVideo {
    /// "Add Google Meet", "Add Microsoft Teams Meeting", or the name of the
    /// link the event already has.
    pub title: String,
    pub on: bool,
    /// Whether the switch can be pressed.
    pub enabled: bool,
    /// The link, once the event has one: then the row only shows it.
    pub link: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormReminder {
    pub minutes: u32,
    pub choices: Vec<FormTime>,
    pub by_email: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormColor {
    pub name: String,
    /// `#rrggbb`, empty for the calendar's own.
    pub hex: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormDeclines {
    pub titles: Vec<String>,
    pub picked: u32,
    pub message: String,
}

/// Everything a window draws of the editor, in the order the sheet reads.
#[derive(Debug, Clone, PartialEq)]
pub struct Form {
    pub heading: String,
    pub can_save: bool,
    /// Who organizes a limited event, in the sentence that explains why the
    /// rest is read-only.
    pub organizer: Option<String>,
    pub title: String,
    pub title_placeholder: String,
    pub kinds: Vec<(TypeChoice, String)>,
    /// The Type row's pick, or none while it does not show.
    pub kind: Option<u32>,
    pub kind_enabled: bool,
    pub kind_note: Option<String>,
    /// Out of office and focus time hide the rows Google refuses on them.
    pub typed: bool,
    pub declines: Option<FormDeclines>,
    pub all_day: bool,
    pub start_day: String,
    pub start_minutes: u32,
    pub end_day: String,
    pub end_minutes: u32,
    pub times: Vec<FormTime>,
    pub zone: Option<FormZone>,
    pub start_tag: Option<String>,
    pub end_tag: Option<String>,
    pub repeats: Vec<String>,
    pub repeat: u32,
    /// What a repeat none of the choices shows reads in full.
    pub repeat_note: Option<String>,
    pub calendars: Vec<FormCalendar>,
    pub calendar: u32,
    pub calendar_locked: bool,
    /// The calendar's name, for the label that stands in for the choice.
    pub calendar_name: String,
    pub place: String,
    pub guests: Vec<FormGuest>,
    pub video: Option<FormVideo>,
    pub reminders: Vec<FormReminder>,
    pub reminders_note: Option<String>,
    pub notes: String,
    pub colors: Vec<FormColor>,
    pub color: Option<u32>,
    pub busy: bool,
    pub private: bool,
    /// The parts the person may not change.
    pub locked: Vec<Part>,
    /// The event's files, then the uploads still going.
    pub files: Vec<FileRow>,
    /// "Attach File…", absent where the event takes no files.
    pub attach: Option<String>,
    /// What went wrong with the last file, under the Attachments heading.
    pub files_note: Option<String>,
}

/// The Custom repeat page as the sheet reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomForm {
    pub every: u32,
    pub unit: u32,
    pub unit_titles: Vec<String>,
    pub days: Vec<(String, String, bool)>,
    pub ends: u32,
    pub until: String,
    pub times: u32,
    pub words: String,
}

impl CustomForm {
    /// The page for `custom`, whose "on a date" starts at `start_day` when
    /// the rule names none.
    pub fn of(custom: &Custom, start_day: NaiveDate) -> CustomForm {
        let until = match custom.ends {
            Ends::On(day) => day,
            _ => start_day,
        };
        CustomForm {
            every: custom.every,
            unit: frequency_index(custom.frequency),
            unit_titles: unit_titles(custom.every),
            days: WEEK
                .iter()
                .map(|day| {
                    let name = weekday_name(*day);
                    (name.clone(), first_letter(&name), custom.days.contains(day))
                })
                .collect(),
            ends: match custom.ends {
                Ends::Never => 0,
                Ends::On(_) => 1,
                Ends::After(_) => 2,
            },
            until: until.format("%Y-%m-%d").to_string(),
            times: if let Ends::After(n) = custom.ends {
                n
            } else {
                1
            },
            words: words::repeat_words(&Repeat::Custom(custom.clone())),
        }
    }

    /// The rule the page says, with `start_day` for an end date it names none of.
    pub fn custom(&self, start_day: NaiveDate) -> Custom {
        Custom {
            every: self.every.clamp(1, 99),
            frequency: FREQUENCIES
                .get(self.unit as usize)
                .copied()
                .unwrap_or(Frequency::Weekly),
            days: self
                .days
                .iter()
                .zip(WEEK)
                .filter(|((_, _, on), _)| *on)
                .map(|(_, day)| day)
                .collect(),
            ends: match self.ends {
                1 => Ends::On(
                    NaiveDate::parse_from_str(&self.until, "%Y-%m-%d").unwrap_or(start_day),
                ),
                2 => Ends::After(self.times.clamp(1, 999)),
                _ => Ends::Never,
            },
        }
    }
}

/// An editor open on a draft: the draft, what surrounds it, and the few
/// things a pick remembers.
pub struct Editor {
    draft: Draft,
    view_zone: Tz,
    choices: Choices,
    /// Once the person has picked a time zone of their own, a calendar
    /// change stops moving it for them.
    zone_touched: bool,
    teams_override: Option<bool>,
    uploads: Uploads,
    files_note: Option<String>,
}

impl Editor {
    pub fn new(draft: Draft, choices: Choices, view_zone: Tz) -> Editor {
        let mut editor = Editor {
            draft,
            view_zone,
            choices,
            zone_touched: false,
            teams_override: None,
            uploads: Uploads::default(),
            files_note: None,
        };
        editor.refresh_type();
        // The rule the event came with stays as it is until the person
        // moves the start.
        editor.sync_video();
        editor
    }

    pub fn draft(&self) -> &Draft {
        &self.draft
    }

    pub fn draft_mut(&mut self) -> &mut Draft {
        &mut self.draft
    }

    pub fn into_draft(self) -> Draft {
        self.draft
    }

    fn may(&self, part: Part) -> bool {
        draft::may_change(self.draft.base.as_ref(), part)
    }

    fn zone(&self) -> Tz {
        self.draft.shown_zone()
    }

    fn calendar(&self) -> Option<&Calendar> {
        self.choices
            .calendars
            .get(&(self.draft.account_id, self.draft.calendar.clone()))
    }

    fn account_offers(&self) -> Offers {
        self.choices
            .offers
            .get(&self.draft.account_id)
            .copied()
            .unwrap_or(Offers::EVERYTHING)
    }

    fn primary(&self) -> bool {
        self.calendar().is_some_and(|c| c.primary)
    }

    /// The calendars the Calendar row offers.
    fn offered(&self) -> Vec<(AccountId, String, Calendar)> {
        draft::calendar_choices(&self.draft, &self.choices.writable, &self.choices.hidden)
            .into_iter()
            .cloned()
            .collect()
    }

    /// The Type row's list: the account's own types, and the draft's own
    /// when it is one the account does not make.
    fn kinds(&self) -> Vec<TypeChoice> {
        let mut list = draft::account_types(&self.account_offers());
        let choice = self.draft.type_choice();
        if !list.contains(&choice) {
            list.push(choice);
        }
        list.sort_by_key(|t| draft::TYPE_ORDER.iter().position(|o| o == t));
        list
    }

    /// Puts a new event on another calendar back to Event where its type
    /// does not go, as the Type row does after every pick.
    fn refresh_type(&mut self) {
        let creatable = draft::account_types(&self.account_offers());
        let primary = self.primary();
        if self.draft.is_new() && (!primary || !creatable.contains(&self.draft.type_choice())) {
            self.draft.set_type(TypeChoice::Event);
        }
        self.sync_video();
    }

    /// Rebuilds the Repeats choices for the start day, carrying the draft's
    /// own choice to it so one that named a date still means the same thing.
    fn refresh_repeat(&mut self) {
        self.draft.repeat_choices(true);
    }

    pub fn start_day(&self) -> NaiveDate {
        self.draft.start_day()
    }

    /// The video call row's switches follow the guests, the calendar and
    /// the event's own kind.
    fn sync_video(&mut self) {
        let calendar = self.calendar().cloned();
        let event = matches!(self.draft.kind, calendar::Kind::Event);
        let teams =
            event && self.draft.is_new() && calendar.as_ref().is_some_and(|c| c.supports_teams);
        let meet = event
            && calendar.as_ref().is_some_and(|c| c.supports_meet)
            && !self
                .draft
                .occurrence
                .as_ref()
                .is_some_and(|o| calendar::series::in_series(&o.event));
        let active = self
            .teams_override
            .unwrap_or_else(|| self.choices.teams_defaults.contains(&self.draft.account_id));
        let guests = !self.draft.guests.is_empty();
        self.draft.teams_request = teams && active && guests;
        self.draft.add_meet &= meet;
    }

    // ---- What a pick does -------------------------------------------------

    pub fn set_title(&mut self, text: &str) {
        self.draft.title = text.to_string();
    }

    pub fn set_place(&mut self, text: &str) {
        self.draft.place = text.to_string();
    }

    pub fn set_notes(&mut self, text: &str) {
        self.draft.notes = text.to_string();
    }

    pub fn set_decline_message(&mut self, text: &str) {
        self.draft.set_decline_message(text);
    }

    pub fn set_declines(&mut self, index: usize) {
        let meetings = DECLINES.get(index).copied().unwrap_or(Declines::Nothing);
        self.draft.set_declines(meetings);
    }

    /// The Type row's pick, by its position in the list the form gave.
    pub fn set_kind(&mut self, index: usize) {
        let choice = self
            .kinds()
            .get(index)
            .copied()
            .unwrap_or(TypeChoice::Event);
        self.draft.set_type(choice);
        if !self.account_offers().declines {
            self.draft.clear_declines();
        }
        self.refresh_type();
    }

    pub fn set_all_day(&mut self, on: bool) {
        self.draft.set_all_day(on);
        self.refresh_repeat();
    }

    /// Moves the start to `minutes` into `day`, in the zone the times are
    /// read in; the end follows, as the draft says.
    pub fn set_start(&mut self, day: NaiveDate, minutes: u32) {
        self.draft.pick_start_day(day);
        if !self.draft.all_day {
            self.draft.pick_start_clock(clock_of(minutes));
        }
        // A moved start date can change which monthly ordinal the Repeats
        // row means, or take "the last <day>" off the table.
        self.refresh_repeat();
    }

    /// Moves the end to `minutes` into `day`. An end time before the start
    /// means the next day.
    pub fn set_end(&mut self, day: NaiveDate, minutes: u32) {
        if day != self.draft.end_day() {
            self.draft.pick_end_day(day);
        }
        if !self.draft.all_day {
            self.draft.pick_end_clock(clock_of(minutes));
        }
    }

    /// Reads the times in `zone`, which the person picked, so the next
    /// calendar change leaves it be. The clock times on screen stay.
    pub fn set_zone(&mut self, id: &str) {
        if let Ok(tz) = id.parse::<Tz>() {
            self.draft.set_zone(tz);
            self.zone_touched = true;
        }
    }

    /// The zones whose names hold `search`, for the zone list.
    pub fn zones(search: &str) -> Vec<FormZone> {
        let needle = search.trim().to_lowercase().replace(' ', "_");
        TZ_VARIANTS
            .iter()
            .filter(|tz| needle.is_empty() || tz.name().to_lowercase().contains(&needle))
            .map(|tz| FormZone {
                id: tz.name().to_string(),
                title: tz.name().replace('_', " "),
            })
            .collect()
    }

    /// The Repeats row's pick: one of the presets, or Custom… for the index
    /// past them, which leaves the draft as it is for the Custom page.
    pub fn set_repeat(&mut self, index: usize) {
        let presets = repeat::presets(self.start_day());
        if let Some(preset) = presets.get(index) {
            self.draft.repeat = preset.clone();
        }
    }

    /// The Custom page's seed: the draft's own custom rule, or a weekly one
    /// on the start's weekday.
    pub fn custom_repeat(&self) -> Custom {
        match &self.draft.repeat {
            Repeat::Custom(custom) => custom.clone(),
            _ => Custom {
                every: 1,
                frequency: Frequency::Weekly,
                days: vec![self.start_day().weekday()],
                ends: Ends::Never,
            },
        }
    }

    pub fn set_custom_repeat(&mut self, custom: Custom) {
        self.draft.repeat = Repeat::Custom(custom);
    }

    pub fn set_calendar(&mut self, index: usize) {
        let offered = self.offered();
        let Some((account_id, _, calendar)) = offered.get(index).cloned() else {
            return;
        };
        // The other account has its own Teams default.
        if self.draft.account_id != account_id {
            self.teams_override = None;
        }
        self.draft.account_id = account_id;
        self.draft.calendar = calendar.id.clone();
        // An existing event keeps its own zone wherever it moves; only a
        // new one takes its calendar's.
        if self.draft.is_new()
            && !self.zone_touched
            && let Ok(zone) = calendar.zone.parse::<Tz>()
        {
            self.draft.set_zone(zone);
        }
        self.refresh_type();
    }

    /// Adds the guests `text` names; what is no address stays in the field.
    pub fn take_guests(&mut self, text: &str) -> String {
        let left = self.draft.take_guests(text);
        self.sync_video();
        left
    }

    pub fn remove_guest(&mut self, index: usize) {
        if let Some(guest) = self.draft.guests.get(index)
            && !guest.organizer
        {
            self.draft.guests.remove(index);
        }
        self.sync_video();
    }

    pub fn set_video_call(&mut self, on: bool) {
        let calendar = self.calendar().cloned();
        if calendar.as_ref().is_some_and(|c| c.supports_meet) && !self.teams_row() {
            self.draft.add_meet = on;
        } else {
            self.teams_override = Some(on);
        }
        self.sync_video();
    }

    fn teams_row(&self) -> bool {
        self.calendar().is_some_and(|c| c.supports_teams)
            && self.draft.is_new()
            && matches!(self.draft.kind, calendar::Kind::Event)
    }

    fn reminders_now(&self) -> Vec<Reminder> {
        self.draft.reminders.clone().unwrap_or_else(|| {
            self.calendar()
                .map(|c| c.default_reminders(self.draft.all_day).to_vec())
                .unwrap_or_default()
        })
    }

    pub fn add_reminder(&mut self) {
        let mut list = self.reminders_now();
        list.push(Reminder {
            minutes: 10,
            method: ReminderMethod::Notification,
        });
        self.draft.reminders = Some(list);
    }

    pub fn set_reminder(&mut self, index: usize, minutes: u32, by_email: bool) {
        let mut list = self.reminders_now();
        if let Some(entry) = list.get_mut(index) {
            entry.minutes = minutes;
            entry.method = if by_email {
                ReminderMethod::Email
            } else {
                ReminderMethod::Notification
            };
        }
        self.draft.reminders = Some(list);
    }

    pub fn remove_reminder(&mut self, index: usize) {
        let mut list = self.reminders_now();
        if index < list.len() {
            list.remove(index);
        }
        self.draft.reminders = Some(list);
    }

    /// The colour at `index` of the form's list, or the calendar's own.
    pub fn set_color(&mut self, index: Option<usize>) {
        self.draft.color = index
            .and_then(|i| EVENT_COLORS.get(i))
            .map(|(_, hex)| (*hex).to_string());
    }

    pub fn set_busy(&mut self, on: bool) {
        self.draft.busy = on;
    }

    pub fn set_private(&mut self, on: bool) {
        self.draft.private = on;
    }

    // ---- Files ------------------------------------------------------------

    /// Whether "Attach File…" may add to the list: the event takes files
    /// at all, the account's provider keeps them, and the person
    /// organizes it.
    pub fn can_attach(&self) -> bool {
        self.draft.can_attach() && self.account_offers().event_files
    }

    pub fn account(&self) -> AccountId {
        self.draft.account_id
    }

    /// Lists `file` as uploading and answers its number and the counter the
    /// upload adds to. A new file clears what the last one said.
    pub fn begin_upload(
        &mut self,
        file: calendar::Attachment,
        size: u64,
    ) -> (u64, std::sync::Arc<std::sync::atomic::AtomicU64>) {
        self.files_note = None;
        self.uploads.start(file, size)
    }

    /// Puts what became of upload `id` in the draft.
    pub fn upload_finished(&mut self, id: u64, answer: Uploaded) -> Finish {
        let done = self.uploads.finish(id, answer, &mut self.draft);
        if let Finish::Said(words) = &done {
            self.files_note = Some(words.clone());
        }
        done
    }

    pub fn say_file_problem(&mut self, words: String) {
        self.files_note = Some(words);
    }

    pub fn cancel_upload(&mut self, id: u64) -> bool {
        self.uploads.cancel(id)
    }

    /// Lists every running upload's file in the draft as waiting, for the
    /// queue to upload with the event, and answers the numbers to stop.
    pub fn hand_uploads_to_queue(&mut self) -> Vec<u64> {
        self.uploads.hand_to_queue(&mut self.draft)
    }

    pub fn detach(&mut self, index: usize) {
        self.draft.detach(index);
    }

    pub fn set_share(&mut self, index: usize, share: bool) {
        self.draft.set_share(index, share);
    }

    // ---- What the window draws --------------------------------------------

    pub fn form(&self) -> Form {
        let d = &self.draft;
        let zone = self.zone();
        let offers = self.account_offers();
        let primary = self.primary();
        let typed = d.kind.decline().is_some();
        let creatable = draft::account_types(&offers);
        let kinds = self.kinds();
        let offers_type = d.offers_type(primary);
        let kind_note = match (offers_type, typed) {
            (false, false) if creatable.contains(&TypeChoice::Focus) => Some(gettext(
                "Out of office and focus time go on a primary calendar",
            )),
            (false, false) => Some(gettext("Out of office goes on a primary calendar")),
            _ => None,
        };
        let declines = d
            .kind
            .decline()
            .filter(|_| typed && offers.declines)
            .map(|decline| FormDeclines {
                titles: vec![
                    gettext("None"),
                    gettext("New only"),
                    gettext("New and existing"),
                ],
                picked: DECLINES
                    .iter()
                    .position(|x| *x == decline.meetings)
                    .unwrap_or(0) as u32,
                message: decline.message.clone(),
            });
        let (start_time, end_time) = (d.start_clock(), d.end_clock());
        let mut times = draft::time_choices(start_time);
        if !times.contains(&end_time) {
            times.push(end_time);
            times.sort();
        }
        let presets = repeat::presets(self.start_day());
        let repeat_at = repeat_index(&presets, &d.repeat);
        let off_menu = !presets.contains(&d.repeat);
        let offered = self.offered();
        let current = offered
            .iter()
            .position(|(a, _, c)| *a == d.account_id && c.id == d.calendar);
        let picks = picks_calendar(
            d.is_new(),
            self.may(Part::Calendar) && current.is_some(),
            self.choices.moving.contains(&d.account_id),
        );
        let inherited = d.reminders.is_none();
        let shows_kind = (d.is_new() || typed) && (creatable.len() > 1 || typed);
        let video = self.video_row();
        Form {
            heading: if d.is_new() {
                gettext("New Event")
            } else {
                gettext("Edit Event")
            },
            can_save: d.can_save(),
            organizer: (!self.may(Part::When)).then(|| {
                fill(
                    &gettext("{organizer} organizes this event, so its time, place and guests stay as they set them."),
                    &[("organizer", &self.organizer_words())],
                )
            }),
            title: d.title.clone(),
            title_placeholder: gettext("Title"),
            kinds: kinds.iter().map(|k| (*k, type_words(*k))).collect(),
            kind: shows_kind
                .then(|| kinds.iter().position(|k| *k == d.type_choice()).map(|i| i as u32))
                .flatten(),
            kind_enabled: offers_type,
            kind_note,
            typed,
            declines,
            all_day: d.all_day,
            start_day: d.start_day().format("%Y-%m-%d").to_string(),
            start_minutes: start_time.hour() * 60 + start_time.minute(),
            end_day: d.end_day().format("%Y-%m-%d").to_string(),
            end_minutes: end_time.hour() * 60 + end_time.minute(),
            times: times
                .iter()
                .map(|t| FormTime {
                    minutes: t.hour() * 60 + t.minute(),
                    title: clock_format::time_text(*t),
                })
                .collect(),
            zone: (!d.all_day).then(|| FormZone {
                id: zone.name().to_string(),
                title: zone.name().replace('_', " "),
            }),
            start_tag: zone_tag(zone, self.view_zone, d.start).filter(|_| !d.all_day),
            end_tag: zone_tag(zone, self.view_zone, d.end).filter(|_| !d.all_day),
            repeats: presets
                .iter()
                .map(words::repeat_words)
                .chain([gettext("Custom…")])
                .collect(),
            repeat: repeat_at,
            repeat_note: off_menu.then(|| words::repeat_words(&d.repeat)),
            calendars: offered
                .iter()
                .map(|(_, address, calendar)| FormCalendar {
                    name: calendar.name.clone(),
                    detail: address.clone(),
                    color: calendar.color.clone(),
                })
                .collect(),
            calendar: current.unwrap_or(0) as u32,
            calendar_locked: !picks,
            calendar_name: self.calendar().map(|c| c.name.clone()).unwrap_or_default(),
            place: d.place.clone(),
            guests: d
                .guests
                .iter()
                .map(|guest| {
                    let shown = guest.name.clone().unwrap_or_else(|| guest.email.clone());
                    let detail = fill(
                        &gettext("{address} · {answer}"),
                        &[
                            ("address", &guest.email),
                            ("answer", &words::answer_words(guest)),
                        ],
                    );
                    FormGuest {
                        spoken: format!("{shown}, {detail}"),
                        email: guest.email.clone(),
                        remove_title: (!guest.organizer)
                            .then(|| fill(&gettext("Remove {guest}"), &[("guest", &shown)])),
                        name: shown,
                        detail,
                        removable: !guest.organizer,
                    }
                })
                .collect(),
            video,
            reminders: self
                .reminders_now()
                .iter()
                .map(|r| FormReminder {
                    minutes: r.minutes,
                    choices: reminder_choice_values(r.minutes)
                        .into_iter()
                        .map(|minutes| FormTime {
                            minutes,
                            title: words::reminder_words(minutes),
                        })
                        .collect(),
                    by_email: r.method == ReminderMethod::Email,
                })
                .collect(),
            reminders_note: reminders_description(inherited),
            notes: d.notes.clone(),
            colors: std::iter::once(FormColor {
                name: gettext("Calendar color"),
                hex: String::new(),
            })
            .chain(
                colour_names()
                    .into_iter()
                    .zip(EVENT_COLORS.iter())
                    .map(|(name, (_, hex))| FormColor {
                        name,
                        hex: (*hex).to_string(),
                    }),
            )
            .collect(),
            color: d
                .color
                .as_deref()
                .and_then(calendar::color_id)
                .and_then(|id| EVENT_COLORS.iter().position(|(i, _)| *i == id))
                .map(|i| i as u32 + 1),
            busy: d.busy,
            private: d.private,
            locked: [
                Part::Title,
                Part::When,
                Part::Repeat,
                Part::Calendar,
                Part::Place,
                Part::Guests,
                Part::Reminders,
                Part::Notes,
                Part::Zone,
                Part::Busy,
                Part::Private,
                Part::Color,
                Part::Meet,
            ]
            .into_iter()
            .filter(|part| !self.may(*part))
            .collect(),
            files: {
                let can = self.can_attach();
                files::rows(&d.attachments, &self.uploads, d.has_other_guests(), can)
            },
            attach: self.can_attach().then(|| gettext("Attach File…")),
            files_note: self.files_note.clone(),
        }
    }

    /// The name or address of whoever organizes a limited event.
    fn organizer_words(&self) -> String {
        let Some(base) = &self.draft.base else {
            return String::new();
        };
        base.guests
            .iter()
            .find(|g| g.organizer)
            .map(|g| g.name.clone().unwrap_or_else(|| g.email.clone()))
            .or_else(|| base.organizer.clone())
            .unwrap_or_default()
    }

    /// The video call row: the event's own link, or the switch its calendar
    /// offers, which follows the guests (Teams) or the series (Meet).
    fn video_row(&self) -> Option<FormVideo> {
        let d = &self.draft;
        if let Some(link) = d.base.as_ref().and_then(|e| e.conference.as_deref()) {
            return Some(FormVideo {
                title: words::conference_name(link),
                on: true,
                enabled: false,
                link: Some(link.to_string()),
            });
        }
        let calendar = self.calendar()?;
        let event = matches!(d.kind, calendar::Kind::Event);
        let guests = !d.guests.is_empty();
        let teams = event && d.is_new() && calendar.supports_teams;
        let meet = event
            && calendar.supports_meet
            && !d
                .occurrence
                .as_ref()
                .is_some_and(|o| calendar::series::in_series(&o.event));
        if meet {
            return Some(FormVideo {
                title: gettext("Add Google Meet"),
                on: d.add_meet,
                enabled: self.may(Part::Meet),
                link: None,
            });
        }
        let active = self
            .teams_override
            .unwrap_or_else(|| self.choices.teams_defaults.contains(&d.account_id));
        teams.then(|| FormVideo {
            title: gettext("Add Microsoft Teams Meeting"),
            on: active && guests,
            enabled: guests,
            link: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mailrs_domain::calendar::{Access, Event, Guest, Occurrence};

    fn calendar(id: &str, name: &str) -> Calendar {
        Calendar {
            id: id.into(),
            name: name.into(),
            access: Access::Owner,
            ..Calendar::default()
        }
    }

    fn entries() -> Vec<(AccountId, String, Calendar)> {
        vec![
            (
                1,
                "me@example.com".into(),
                calendar("me@example.com", "Personal"),
            ),
            (2, "me@work.pt".into(), calendar("team", "Design team")),
            (1, "me@example.com".into(), calendar("family", "Family")),
        ]
    }

    #[test]
    fn a_zone_other_than_the_systems_is_named_beside_the_time() {
        let at = 1_791_214_200_000; // 2026-10-05 15:30 UTC
        let (utc, berlin) = (chrono_tz::UTC, chrono_tz::Europe::Berlin);
        assert_eq!(zone_tag(utc, berlin, at).as_deref(), Some("UTC"));
        assert_eq!(zone_tag(berlin, utc, at).as_deref(), Some("CEST"));
        assert_eq!(zone_tag(berlin, berlin, at), None);
    }

    #[test]
    fn a_reminder_row_leaves_the_time_to_its_drop_down() {
        assert_eq!(
            reminder_row_words(ReminderMethod::Notification),
            (gettext("Reminder"), None)
        );
        assert_eq!(
            reminder_row_words(ReminderMethod::Email),
            (gettext("Reminder"), Some(gettext("By email")))
        );
    }

    #[test]
    fn reminders_left_to_the_calendar_say_so_in_a_sentence() {
        assert_eq!(
            reminders_description(true).as_deref(),
            Some("Uses the calendar's default")
        );
        assert_eq!(reminders_description(false), None);
    }

    #[test]
    fn an_existing_event_picks_its_calendar_only_where_events_move() {
        assert!(
            picks_calendar(true, false, false),
            "a new event always picks"
        );
        assert!(picks_calendar(false, true, true));
        assert!(
            !picks_calendar(false, true, false),
            "an account that cannot move events shows a label"
        );
        assert!(
            !picks_calendar(false, false, true),
            "a guest's event stays put"
        );
    }

    #[test]
    fn a_calendar_row_item_finds_its_entry_by_key_not_by_position() {
        let entries = entries();
        let key = calendar_key(1, "family");
        let (account, _, found) = calendar_entry(&entries, &key).expect("the key names an entry");
        assert_eq!((*account, found.name.as_str()), (1, "Family"));
    }

    #[test]
    fn the_same_calendar_id_on_two_accounts_keeps_two_keys() {
        assert_ne!(calendar_key(1, "team"), calendar_key(2, "team"));
        assert!(calendar_entry(&entries(), &calendar_key(1, "team")).is_none());
    }

    const H: i64 = 3_600_000;

    fn choices() -> Choices {
        let personal = Calendar {
            primary: true,
            reminders: vec![Reminder {
                minutes: 30,
                method: ReminderMethod::Notification,
            }],
            supports_meet: true,
            ..calendar("me", "Personal")
        };
        Choices {
            writable: vec![(1, "me@example.com".into(), personal.clone())],
            calendars: HashMap::from([((1, "me".to_string()), personal)]),
            offers: HashMap::from([(
                1,
                Offers {
                    out_of_office: true,
                    focus_time: true,
                    declines: true,
                    ..Offers::EVERYTHING
                },
            )]),
            ..Choices::default()
        }
    }

    fn fresh() -> Editor {
        let calendar = choices().calendars[&(1, "me".to_string())].clone();
        let draft = Draft::new(1, &calendar, 9 * H, 10 * H, Tz::UTC);
        Editor::new(draft, choices(), Tz::UTC)
    }

    fn lunch(organizer: bool) -> Occurrence {
        let guests = vec![
            Guest {
                email: "ana@example.com".into(),
                organizer: !organizer,
                ..Guest::default()
            },
            Guest {
                email: "me@example.com".into(),
                organizer,
                me: true,
                ..Guest::default()
            },
        ];
        Occurrence {
            account_id: 1,
            start: 12 * H,
            end: 13 * H,
            event: std::sync::Arc::new(Event {
                id: "lunch".into(),
                calendar: "me".into(),
                title: "Lunch".into(),
                start: 12 * H,
                end: 13 * H,
                zone: "UTC".into(),
                guests,
                organizer: Some("ana@example.com".into()),
                ..Event::default()
            }),
        }
    }

    #[test]
    fn a_guests_form_locks_everything_but_reminders_color_and_busy() {
        let calendar = choices().calendars[&(1, "me".to_string())].clone();
        let _ = calendar;
        let draft = Draft::open(&lunch(false), &[], Tz::UTC);
        let form = Editor::new(draft, choices(), Tz::UTC).form();
        assert_eq!(form.heading, "Edit Event");
        for part in [
            Part::Title,
            Part::When,
            Part::Repeat,
            Part::Calendar,
            Part::Place,
            Part::Guests,
        ] {
            assert!(form.locked.contains(&part), "{part:?} is the organizer's");
        }
        for part in [Part::Reminders, Part::Color, Part::Busy] {
            assert!(!form.locked.contains(&part), "{part:?} is the guest's own");
        }
        assert!(
            form.organizer
                .is_some_and(|line| line.contains("ana@example.com"))
        );
        assert!(form.calendar_locked);
    }

    #[test]
    fn out_of_office_shows_its_decline_rows_and_no_guests() {
        let mut editor = fresh();
        let before = editor.form();
        assert!(before.declines.is_none(), "an event declines nothing");
        assert!(!before.typed);
        let index = before
            .kinds
            .iter()
            .position(|(k, _)| *k == TypeChoice::OutOfOffice)
            .expect("the account makes out of office");
        editor.set_kind(index);
        let form = editor.form();
        assert!(form.typed, "the rows Google refuses on it hide");
        assert!(!form.all_day);
        let declines = form.declines.expect("the decline rows show");
        assert_eq!(declines.titles.len(), 3);
        assert!(!declines.message.is_empty());
        assert_eq!(form.title, "Out of office", "the type names the entry");
    }

    #[test]
    fn reminders_left_to_the_calendar_list_the_calendars_own() {
        let mut editor = fresh();
        let form = editor.form();
        assert_eq!(form.reminders.len(), 1);
        assert_eq!(form.reminders[0].minutes, 30);
        assert!(
            form.reminders_note.is_some(),
            "it says they are the calendar's"
        );
        editor.add_reminder();
        let form = editor.form();
        assert_eq!(form.reminders.len(), 2, "the calendar's stay and one joins");
        assert!(form.reminders_note.is_none(), "the person's own now");
        editor.remove_reminder(0);
        assert_eq!(editor.form().reminders.len(), 1);
    }

    #[test]
    fn moving_the_start_moves_the_end_and_a_custom_repeat_reads_in_words() {
        let mut editor = fresh();
        let day = NaiveDate::from_ymd_opt(1970, 1, 2).unwrap();
        editor.set_start(day, 14 * 60);
        let form = editor.form();
        assert_eq!(form.start_day, "1970-01-02");
        assert_eq!(form.start_minutes, 14 * 60);
        assert_eq!(form.end_minutes, 15 * 60, "an hour long still");
        let custom = Custom {
            every: 2,
            frequency: Frequency::Weekly,
            days: vec![Weekday::Mon, Weekday::Wed],
            ends: Ends::After(5),
        };
        let page = CustomForm::of(&custom, day);
        assert!(!page.words.is_empty());
        assert_eq!(page.custom(day), custom, "the page reads back as it was");
        editor.set_custom_repeat(custom);
        let form = editor.form();
        assert_eq!(
            form.repeat as usize,
            form.repeats.len() - 1,
            "Custom… is picked"
        );
        assert!(form.repeat_note.is_some_and(|note| !note.is_empty()));
    }

    #[test]
    fn an_end_time_before_the_start_ends_the_next_day() {
        let mut editor = fresh();
        let day = NaiveDate::from_ymd_opt(1970, 1, 2).unwrap();
        editor.set_start(day, 23 * 60);
        editor.set_end(day, 60);
        let form = editor.form();
        assert_eq!(form.start_day, "1970-01-02");
        assert_eq!((form.end_day.as_str(), form.end_minutes), ("1970-01-03", 60));
    }

    #[test]
    fn another_zone_keeps_the_clock_times_on_screen() {
        let mut editor = fresh();
        let day = NaiveDate::from_ymd_opt(1970, 1, 2).unwrap();
        editor.set_start(day, 10 * 60);
        editor.set_zone("America/New_York");
        let form = editor.form();
        assert_eq!((form.start_minutes, form.end_minutes), (10 * 60, 11 * 60));
    }

    #[test]
    fn an_all_day_event_shows_its_last_day_not_the_midnight_after() {
        let mut editor = fresh();
        let day = NaiveDate::from_ymd_opt(1970, 1, 2).unwrap();
        editor.set_start(day, 10 * 60);
        editor.set_all_day(true);
        let form = editor.form();
        assert_eq!((form.start_day, form.end_day), ("1970-01-02".into(), "1970-01-02".into()));
        editor.set_end(NaiveDate::from_ymd_opt(1970, 1, 4).unwrap(), 0);
        assert_eq!(editor.form().end_day, "1970-01-04");
    }

    #[test]
    fn all_day_hides_the_times_and_the_zone() {
        let mut editor = fresh();
        assert!(editor.form().zone.is_some());
        editor.set_all_day(true);
        let form = editor.form();
        assert!(form.all_day);
        assert!(form.zone.is_none());
        assert!(form.start_tag.is_none() && form.end_tag.is_none());
    }

    #[test]
    fn a_guest_typed_wrong_comes_back() {
        let mut editor = fresh();
        let left = editor.take_guests("ana@example.com, not-an-address");
        assert_eq!(left, "not-an-address");
        let form = editor.form();
        assert_eq!(form.guests.len(), 1);
        assert!(form.guests[0].removable);
        editor.remove_guest(0);
        assert!(editor.form().guests.is_empty());
    }
}
