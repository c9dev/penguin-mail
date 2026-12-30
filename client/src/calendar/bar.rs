//! What the calendar's header says: the range's title, the view switch,
//! the arrows and the New Event button. The GTK header and the Mac app's
//! toolbar both draw from it.

use std::collections::{HashMap, HashSet};

use chrono::NaiveDate;
use mailrs_domain::calendar::Calendar;
use mailrs_domain::translate::gettext;
use mailrs_domain::{Account, AccountId};
use mailrs_sync::{Offers, Withheld};

use super::draft::{self, TypeChoice};
use super::range::{Range, ViewKind};
use super::run::Older;
use super::shown::{self, Showing};

/// An account as the calendar reads it: who it is, what its provider
/// offers, and what its consent withheld.
pub type CalendarAccount = (Account, Offers, Withheld);

/// The calendars the view knows, by account and id.
pub type Calendars = HashMap<(AccountId, String), Calendar>;

/// The calendars a new event may go on, each with its account's address:
/// only for an account whose provider offers a calendar and has not
/// withheld it, so an IMAP account or one waiting on the calendar
/// permission offers neither.
pub fn writable(
    accounts: &[CalendarAccount],
    calendars: &Calendars,
) -> Vec<(AccountId, String, Calendar)> {
    let mut writable = calendars
        .iter()
        .filter(|(_, c)| c.access.can_write())
        .filter_map(|((account_id, _), c)| {
            accounts
                .iter()
                .find(|(a, offers, withheld)| {
                    a.id == *account_id && offers.calendar && !withheld.calendar
                })
                .map(|(a, _, _)| (*account_id, a.email.clone(), c.clone()))
        })
        .collect::<Vec<_>>();
    let order: Vec<AccountId> = accounts.iter().map(|(a, _, _)| a.id).collect();
    draft::sort_writable(&mut writable, &order);
    writable
}

/// [`writable`] without the calendars the person took off the list, for
/// quick create and the calendar a new event starts on.
pub fn offered(
    accounts: &[CalendarAccount],
    calendars: &Calendars,
    hidden: &HashSet<(AccountId, String)>,
) -> Vec<(AccountId, String, Calendar)> {
    draft::without_hidden(writable(accounts, calendars), hidden)
}

/// What an account's provider keeps, or what one still starting is
/// assumed to: everything.
pub fn offers_of(accounts: &[CalendarAccount], account_id: AccountId) -> Offers {
    accounts
        .iter()
        .find(|(a, _, _)| a.id == account_id)
        .map_or(Offers::EVERYTHING, |(_, offers, _)| *offers)
}

/// The New Event button: off, with why, while no calendar takes new
/// events (an IMAP-only setup, or every account still starting or waiting
/// on the calendar permission); where some calendar also takes focus time
/// or out of office, its menu lists the types the calendars take.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewEvent {
    pub enabled: bool,
    /// The button's accessible name.
    pub name: String,
    /// The types its menu lists, which is a menu only when there are
    /// several.
    pub types: Vec<TypeChoice>,
}

/// The New Event button over the calendars it may use.
pub fn new_event(
    offered: &[(AccountId, String, Calendar)],
    offers: impl Fn(AccountId) -> Offers,
) -> NewEvent {
    let enabled = !offered.is_empty();
    NewEvent {
        enabled,
        name: match enabled {
            true => gettext("New Event (N)"),
            false => gettext("None of your calendars take new events"),
        },
        types: draft::menu_types(offered, offers),
    }
}

/// The note over the list while older events load or cannot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OlderNote {
    /// Something is loading, so a spinner turns beside the line.
    pub busy: bool,
    pub line: String,
}

/// What an ask for older events came to, in words; `None` while the copy
/// already holds what the view shows.
pub fn older_note(saying: Option<Older>) -> Option<OlderNote> {
    let offline = saying? == Older::Offline;
    Some(OlderNote {
        busy: !offline,
        line: match offline {
            true => gettext("Older events can't load while offline"),
            false => gettext("Loading older events"),
        },
    })
}

/// One choice of the view switch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewChoice {
    pub view: ViewKind,
    pub title: String,
}

/// The header over the range `kind` around `day` shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bar {
    /// The view on screen.
    pub view: ViewKind,
    /// The title's bold part, "September" or "Monday 21".
    pub title: String,
    /// The year, or the month and year, beside it.
    pub title_rest: String,
    /// The week tag, "W39"; empty for a month.
    pub week: String,
    pub views: Vec<ViewChoice>,
    pub previous: String,
    pub next: String,
}

/// The header for `kind` around `day`, in a window wide enough for every
/// view.
pub fn bar(kind: ViewKind, day: NaiveDate) -> Bar {
    let showing = shown::showing(kind, false);
    let titled = match showing {
        Showing::Day => ViewKind::Day,
        Showing::Week => ViewKind::Week,
        Showing::Days(count) => ViewKind::Days(count),
        Showing::Month | Showing::Agenda => ViewKind::Month,
    };
    let (title, title_rest, week) = Range::around(titled, day).title();
    let (previous, next) = shown::arrow_names(showing);
    Bar {
        view: kind,
        title,
        title_rest,
        week,
        views: [
            ViewKind::Day,
            ViewKind::Week,
            ViewKind::Month,
            ViewKind::Agenda,
        ]
        .into_iter()
        .map(|view| ViewChoice {
            view,
            title: shown::toggle_label(match view {
                ViewKind::Day => "day",
                ViewKind::Week | ViewKind::Days(_) => "week",
                ViewKind::Month => "month",
                ViewKind::Agenda => "agenda",
            }),
        })
        .collect(),
        previous,
        next,
    }
}

#[cfg(test)]
mod tests {
    use mailrs_domain::calendar::Access;
    use mailrs_domain::{AccountState, Provider};

    use super::*;

    fn day() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 9, 24).unwrap()
    }

    fn calendar(id: &str) -> Calendar {
        Calendar {
            id: id.into(),
            name: id.into(),
            access: Access::Owner,
            primary: true,
            ..Calendar::default()
        }
    }

    #[test]
    fn the_title_names_the_month_bold_and_the_year_beside_it() {
        mailrs_domain::translate::set_date_locale("en_US");
        let header = bar(ViewKind::Month, day());
        assert_eq!(header.title, "September");
        assert_eq!(header.title_rest, "2026");
        assert_eq!(header.week, "");
        assert_eq!(header.previous, "Previous Month");
        let week = bar(ViewKind::Week, day());
        assert!(week.week.starts_with('W'));
        assert_eq!(week.next, "Next Week");
        let titles: Vec<&str> = header.views.iter().map(|v| v.title.as_str()).collect();
        assert_eq!(titles, ["Day", "Week", "Month", "Agenda"]);
    }

    #[test]
    fn new_event_is_off_with_why_while_no_calendar_takes_events() {
        let none = new_event(&[], |_| Offers::EVERYTHING);
        assert!(!none.enabled);
        assert_eq!(none.name, "None of your calendars take new events");
        let some = new_event(&[(1, "me@example.com".into(), calendar("me"))], |_| {
            Offers::EVERYTHING
        });
        assert!(some.enabled);
        assert_eq!(some.name, "New Event (N)");
    }

    #[test]
    fn the_new_event_menu_lists_the_types_some_calendar_takes() {
        let one = [(1, "me@example.com".into(), calendar("me"))];
        let plain = Offers {
            focus_time: false,
            out_of_office: false,
            ..Offers::EVERYTHING
        };
        assert_eq!(new_event(&one, |_| plain).types, [TypeChoice::Event]);
        let more = Offers {
            focus_time: true,
            out_of_office: true,
            ..Offers::EVERYTHING
        };
        assert_eq!(
            new_event(&one, |_| more).types,
            [
                TypeChoice::Event,
                TypeChoice::Focus,
                TypeChoice::OutOfOffice
            ]
        );
    }

    #[test]
    fn going_far_back_says_older_events_are_loading_or_cannot() {
        assert_eq!(older_note(None), None);
        assert_eq!(
            older_note(Some(Older::Held)).unwrap().line,
            "Loading older events"
        );
        let loading = older_note(Some(Older::Loaded)).unwrap();
        assert!(loading.busy);
        let offline = older_note(Some(Older::Offline)).unwrap();
        assert!(!offline.busy);
        assert_eq!(offline.line, "Older events can't load while offline");
    }

    #[test]
    fn a_calendar_the_person_took_off_the_list_takes_no_new_events() {
        let accounts = [(
            Account {
                mail_off: false,
                id: 1,
                email: "me@example.com".into(),
                state: AccountState::Ok,
                provider: Provider::Gmail,
                provider_name: None,
            },
            Offers::EVERYTHING,
            Withheld::default(),
        )];
        let mut calendars = Calendars::new();
        calendars.insert((1, "me".into()), calendar("me"));
        assert_eq!(offered(&accounts, &calendars, &HashSet::new()).len(), 1);
        let hidden = HashSet::from([(1, "me".to_string())]);
        assert!(offered(&accounts, &calendars, &hidden).is_empty());
    }
}
