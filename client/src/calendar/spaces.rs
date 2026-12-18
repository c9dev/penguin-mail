//! The spaces beside the sidebar, mail and the calendar: which the switch
//! offers, what its toggles count and say, and the calendar's own keys.
//! The GTK window and the Mac app read the same rules.

use mailrs_domain::Account;
use mailrs_domain::translate::{fill_plural, gettext};
use mailrs_sync::Offers;

use crate::offered;
use crate::settings::Space;

/// What the switch shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Spaces {
    /// The switch is there: some account has mail, and it is not the only
    /// kind there is.
    pub switch_visible: bool,
    /// The Calendar toggle is there.
    pub calendar_offered: bool,
    /// The space to show now whatever was on screen: the calendar alone
    /// when no account has mail, mail when the calendar went away.
    pub forced: Option<Space>,
}

/// The switch for `accounts`. `started` holds what each running account
/// offers and `waiting` says some account has not started yet; `remembered`
/// is the space the window last showed and `current` the one on screen.
///
/// With calendar accounts alone there is no mail to switch to: the
/// calendar shows and the switch stays away. Contacts is always one of the
/// spaces, so the switch shows with any account that has mail; the Calendar
/// toggle waits for an account that offers one (ruling R9).
pub fn spaces(
    accounts: &[Account],
    started: &[Offers],
    waiting: bool,
    remembered: Space,
    current: Space,
) -> Spaces {
    let only_calendars = offered::only_calendars(accounts);
    let calendar_offered = offered::offers_calendar_toggle(started, waiting, remembered);
    let forced = if only_calendars {
        Some(Space::Calendar)
    } else if !calendar_offered && current == Space::Calendar {
        Some(Space::Mail)
    } else {
        None
    };
    Spaces {
        switch_visible: !only_calendars && !accounts.is_empty(),
        calendar_offered,
        forced,
    }
}

/// The counts the Mail and Calendar toggles carry. Each counts only
/// while the other space shows, since the space on screen already shows
/// its own numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpaceBadges {
    /// Unread mail in the unified inbox.
    pub mail: i64,
    /// Invitations waiting for the person's answer.
    pub calendar: i64,
}

pub fn space_badges(on_screen: Space, unread: i64, waiting: i64) -> SpaceBadges {
    SpaceBadges {
        mail: if on_screen != Space::Mail { unread } else { 0 },
        calendar: if on_screen != Space::Calendar {
            waiting
        } else {
            0
        },
    }
}

/// A toggle's badge: its count, "99+" past 99, and none at zero.
pub fn badge_text(count: i64) -> Option<String> {
    match count {
        ..=0 => None,
        1..=99 => Some(count.to_string()),
        _ => Some(gettext("99+")),
    }
}

/// What a toggle says out loud, with the count its badge shows.
pub fn toggle_name(space: Space, count: i64) -> String {
    let number = count.to_string();
    let values = [("count", number.as_str())];
    match (space, count > 0) {
        (Space::Mail, false) => gettext("Mail"),
        (Space::Calendar, false) => gettext("Calendar"),
        (Space::Contacts, _) => gettext("Contacts"),
        (Space::Mail, true) => fill_plural(
            "Mail, {count} unread",
            "Mail, {count} unread",
            count as usize,
            &values,
        ),
        (Space::Calendar, true) => fill_plural(
            "Calendar, {count} waiting for your answer",
            "Calendar, {count} waiting for your answer",
            count as usize,
            &values,
        ),
    }
}

/// What a key on the calendar page asks the calendar to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalendarKey {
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

/// What the table's calendar key `trigger` asks for. Enter and Space are
/// listed in the dialog but answer nothing here: a focused event block is
/// a button, and it takes both itself.
pub fn calendar_key(trigger: &str) -> Option<CalendarKey> {
    Some(match trigger {
        "t" => CalendarKey::Today,
        "d" => CalendarKey::Day,
        "w" => CalendarKey::Week,
        "m" => CalendarKey::Month,
        "a" => CalendarKey::Agenda,
        "Left" => CalendarKey::Previous,
        "Right" => CalendarKey::Next,
        "<Primary>f" => CalendarKey::Search,
        "Delete" | "KP_Delete" => CalendarKey::Delete,
        "n" => CalendarKey::NewEvent,
        "g" => CalendarKey::GoToDate,
        "<Primary>z" => CalendarKey::Undo,
        "F5" | "<Primary>r" => CalendarKey::Refresh,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use mailrs_domain::{AccountState, Provider};

    use super::*;

    fn account(id: i64, provider: Provider) -> Account {
        Account {
            id,
            email: format!("person{id}@example.com"),
            state: AccountState::Ok,
            provider,
            provider_name: None,
        }
    }

    fn calendar_offers() -> Offers {
        Offers::EVERYTHING
    }

    fn none_offered() -> Offers {
        Offers {
            calendar: false,
            ..Offers::EVERYTHING
        }
    }

    #[test]
    fn with_calendars_alone_the_calendar_shows_and_the_switch_stays_away() {
        let accounts = [account(1, Provider::CalDav)];
        let shown = spaces(
            &accounts,
            &[calendar_offers()],
            false,
            Space::Mail,
            Space::Mail,
        );
        assert!(!shown.switch_visible);
        assert_eq!(shown.forced, Some(Space::Calendar));
    }

    #[test]
    fn the_calendar_toggle_waits_for_an_account_that_offers_one() {
        let accounts = [account(1, Provider::Gmail)];
        let none = spaces(
            &accounts,
            &[none_offered()],
            false,
            Space::Mail,
            Space::Mail,
        );
        assert!(none.switch_visible && !none.calendar_offered);
        let some = spaces(
            &accounts,
            &[calendar_offers()],
            false,
            Space::Mail,
            Space::Mail,
        );
        assert!(some.calendar_offered);
        // Until the accounts have started, the space shown last decides.
        let starting = spaces(&accounts, &[], true, Space::Calendar, Space::Calendar);
        assert!(starting.calendar_offered);
        let starting = spaces(&accounts, &[], true, Space::Mail, Space::Mail);
        assert!(!starting.calendar_offered);
    }

    #[test]
    fn a_calendar_that_went_away_sends_the_window_back_to_mail() {
        let accounts = [account(1, Provider::Gmail)];
        let gone = spaces(
            &accounts,
            &[none_offered()],
            false,
            Space::Calendar,
            Space::Calendar,
        );
        assert_eq!(gone.forced, Some(Space::Mail));
        let here = spaces(
            &accounts,
            &[none_offered()],
            false,
            Space::Calendar,
            Space::Mail,
        );
        assert_eq!(here.forced, None);
    }

    #[test]
    fn with_no_accounts_the_switch_is_hidden() {
        let shown = spaces(&[], &[], false, Space::Mail, Space::Mail);
        assert!(!shown.switch_visible);
        assert_eq!(shown.forced, None);
    }

    #[test]
    fn no_badge_shows_at_zero() {
        assert_eq!(badge_text(0), None);
    }

    #[test]
    fn a_count_shows_as_its_number() {
        assert_eq!(badge_text(12).as_deref(), Some("12"));
    }

    #[test]
    fn a_count_past_ninety_nine_shows_as_99_plus() {
        assert_eq!(badge_text(99).as_deref(), Some("99"));
        assert_eq!(badge_text(100).as_deref(), Some("99+"));
    }

    #[test]
    fn mail_shows_its_unread_only_while_the_calendar_shows() {
        let badges = space_badges(Space::Calendar, 12, 3);
        assert_eq!(badges.mail, 12);
        assert_eq!(badges.calendar, 0);
    }

    #[test]
    fn the_calendar_shows_what_waits_only_while_mail_shows() {
        let badges = space_badges(Space::Mail, 12, 3);
        assert_eq!(badges.mail, 0);
        assert_eq!(badges.calendar, 3);
    }

    #[test]
    fn a_toggle_says_its_count_out_loud() {
        assert_eq!(toggle_name(Space::Mail, 12), "Mail, 12 unread");
        assert_eq!(
            toggle_name(Space::Calendar, 1),
            "Calendar, 1 waiting for your answer"
        );
        assert_eq!(toggle_name(Space::Mail, 0), "Mail");
    }

    #[test]
    fn every_calendar_key_the_table_lists_answers_something() {
        assert_eq!(calendar_key("t"), Some(CalendarKey::Today));
        assert_eq!(calendar_key("F5"), Some(CalendarKey::Refresh));
        assert_eq!(calendar_key("<Primary>r"), Some(CalendarKey::Refresh));
        assert_eq!(calendar_key("Return"), None);
        assert_eq!(calendar_key("space"), None);
    }
}
