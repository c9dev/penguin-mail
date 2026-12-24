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

use chrono::{Offset, Weekday};
use chrono_tz::Tz;
use mailrs_domain::calendar::repeat::{Frequency, Repeat};
use mailrs_domain::calendar::{Calendar, Declines, ReminderMethod};
use mailrs_domain::translate::{gettext, ngettext};
use mailrs_domain::{AccountId, EpochMillis};

use super::draft::TypeChoice;
use crate::calendar_words::REMINDER_CHOICES;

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

#[cfg(test)]
mod tests {
    use super::*;
    use mailrs_domain::calendar::Access;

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
}
