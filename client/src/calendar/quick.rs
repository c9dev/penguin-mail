//! Quick create: the slot N and a drag across empty time start from, the
//! draft they make, and what the small popover shows and does with it. A
//! window draws the popover; this decides the words, the types a calendar
//! takes and the draft each choice makes.

use chrono::NaiveDate;
use chrono_tz::Tz;
use mailrs_domain::calendar::Calendar;
use mailrs_domain::translate::{fill, gettext};
use mailrs_domain::{AccountId, EpochMillis};
use mailrs_sync::Offers;

use super::draft::{self, Draft, TypeChoice};
use super::drag;
use super::range::{Range, ViewKind};
use crate::calendar_layout as layout;
use crate::calendar_words as words;

/// A calendar a new event may go on: its account, the account's address
/// and the calendar itself.
pub type Choice = (AccountId, String, Calendar);

/// The type switch's words for `choice`, a button's, so in title case.
pub fn type_label(choice: TypeChoice) -> String {
    match choice {
        TypeChoice::Event => gettext("Event"),
        TypeChoice::Focus => gettext("Focus Time"),
        TypeChoice::OutOfOffice => gettext("Out of Office"),
    }
}

/// The title the field shows after the type changes from `from` to `to`:
/// the new type's own name when the field is empty or still holds the
/// old type's, else `None`, keeping what the person typed.
pub fn retitled(text: &str, from: TypeChoice, to: TypeChoice) -> Option<String> {
    (text.trim().is_empty() || text == draft::type_title(from)).then(|| draft::type_title(to))
}

/// The lines the calendar button and its list show for each choice: its
/// name, and under it the account's address once the choices span more
/// than one account, where two may share a name such as "Personal".
pub fn choice_lines(choices: &[Choice]) -> Vec<(String, Option<String>)> {
    let several = choices
        .iter()
        .any(|(a, _, _)| Some(a) != choices.first().map(|(a, _, _)| a));
    choices
        .iter()
        .map(|(_, address, calendar)| (calendar.name.clone(), several.then(|| address.clone())))
        .collect()
}

/// A choice as a screen reader says it: the name, then the account
/// where the list shows one.
pub fn spoken_choice(name: &str, account: Option<&str>) -> String {
    match account {
        Some(account) => fill(
            &gettext("{name}, {account}"),
            &[("name", name), ("account", account)],
        ),
        None => name.to_string(),
    }
}

/// The span N and the + button start from: after the focused event, else
/// at the time last clicked, else near now, else the range's first
/// morning.
pub fn slot<Z: chrono::TimeZone>(
    kind: ViewKind,
    day: NaiveDate,
    focused: Option<(EpochMillis, EpochMillis)>,
    cursor: Option<EpochMillis>,
    now: EpochMillis,
    zone: &Z,
) -> (EpochMillis, EpochMillis) {
    let range = Range::around(kind, day);
    let morning = layout::instant_at(range.first, 9.0, zone);
    drag::new_slot(focused, cursor, now, range.span(zone), morning)
}

/// The slot Month view's quick create starts at on `day`: nine o'clock,
/// an hour long.
pub fn nine_on<Z: chrono::TimeZone>(day: NaiveDate, zone: &Z) -> (EpochMillis, EpochMillis) {
    let nine = layout::instant_at(day, 9.0, zone);
    (nine, nine + 3_600_000)
}

/// The draft for a new event from `start` to `end` on the default
/// calendar, or `None` when no calendar takes new events.
pub fn fresh_draft(
    offered: &[Choice],
    preferred: Option<&str>,
    last: Option<&str>,
    start: EpochMillis,
    end: EpochMillis,
    zone: Tz,
) -> Option<Draft> {
    let (account, calendar) = draft::preferred_calendar(offered, preferred, last)?;
    Some(Draft::new(account, &calendar, start, end, zone))
}

/// The draft for a new entry of type `choice` at `start` to `end`, with
/// the type's defaults: on the default calendar when it takes the type,
/// else on the first calendar that does. `None` when no calendar takes it.
#[expect(
    clippy::too_many_arguments,
    reason = "each is a separate part of what the New Event menu knows"
)]
pub fn typed_draft(
    choice: TypeChoice,
    offered: &[Choice],
    offers: impl Fn(AccountId) -> Offers,
    preferred: Option<&str>,
    last: Option<&str>,
    start: EpochMillis,
    end: EpochMillis,
    today: NaiveDate,
    zone: Tz,
) -> Option<Draft> {
    let default = draft::preferred_calendar(offered, preferred, last)?;
    let (account, calendar) = draft::calendar_for(choice, offered, &offers, &default)?;
    let mut draft = Draft::new(account, &calendar, start, end, zone);
    draft.new_as(choice, today, offers(account).declines);
    Some(draft)
}

/// What quick create's popover shows and does: the draft it starts from,
/// the calendars it offers with the types each takes, and the answers to
/// the questions the popover asks as the person changes the type or the
/// calendar.
#[derive(Debug, Clone)]
pub struct Quick {
    pub draft: Draft,
    pub choices: Vec<Choice>,
    /// The types each calendar's switch offers, or `None` for a calendar
    /// that takes events alone.
    pub types: Vec<Option<Vec<TypeChoice>>>,
    /// Whether each calendar's provider keeps a decline choice.
    pub declines: Vec<bool>,
    /// The calendar the draft starts on.
    pub current: usize,
}

impl Quick {
    pub fn new(draft: Draft, choices: Vec<Choice>, offers: impl Fn(AccountId) -> Offers) -> Quick {
        let current = choices
            .iter()
            .position(|(a, _, c)| *a == draft.account_id && c.id == draft.calendar)
            .unwrap_or(0);
        let types = choices
            .iter()
            .map(|(account, _, calendar)| draft::type_switch(&offers(*account), calendar))
            .collect();
        let declines = choices
            .iter()
            .map(|(account, _, _)| offers(*account).declines)
            .collect();
        Quick {
            draft,
            choices,
            types,
            declines,
            current,
        }
    }

    /// The time line for an entry of type `choice`, and the span a ghost
    /// card marks on the grid: focus time runs two hours, and out of
    /// office covers whole days, which the all-day row shows rather than
    /// the grid, so it has no ghost.
    pub fn when(
        &self,
        choice: TypeChoice,
        today: NaiveDate,
        zone: Tz,
    ) -> (String, Option<(EpochMillis, EpochMillis)>) {
        let mut shaped = self.draft.clone();
        shaped.new_as(choice, today, true);
        (
            words::span_words(shaped.start, shaped.end, shaped.all_day, &zone),
            (choice != TypeChoice::OutOfOffice).then_some((shaped.start, shaped.end)),
        )
    }

    /// The draft the popover makes for the calendar at `index`, the title
    /// typed and the type picked. A calendar other than the one the draft
    /// started on starts it again, so its zone and reminders follow, as
    /// the editor's choice does.
    pub fn drafted(
        &self,
        index: usize,
        title: String,
        choice: TypeChoice,
        today: NaiveDate,
        zone: Tz,
    ) -> Draft {
        let mut draft = match self.choices.get(index) {
            Some((account, _, calendar)) if index != self.current => {
                Draft::new(*account, calendar, self.draft.start, self.draft.end, zone)
            }
            _ => self.draft.clone(),
        };
        draft.new_as(
            choice,
            today,
            self.declines.get(index).copied().unwrap_or(false),
        );
        draft.title = title;
        draft
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mailrs_domain::calendar::Access;

    const H: EpochMillis = 3_600_000;

    fn entry(account: AccountId, address: &str, id: &str, name: &str) -> Choice {
        (
            account,
            address.into(),
            Calendar {
                id: id.into(),
                name: name.into(),
                access: Access::Owner,
                primary: true,
                ..Calendar::default()
            },
        )
    }

    fn day() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 9, 24).unwrap()
    }

    #[test]
    fn an_empty_title_takes_the_new_types_name() {
        assert_eq!(
            retitled("", TypeChoice::Event, TypeChoice::Focus).as_deref(),
            Some("Focus time")
        );
        assert_eq!(
            retitled("Focus time", TypeChoice::Focus, TypeChoice::OutOfOffice).as_deref(),
            Some("Out of office")
        );
        assert_eq!(
            retitled("Out of office", TypeChoice::OutOfOffice, TypeChoice::Event).as_deref(),
            Some("")
        );
    }

    #[test]
    fn a_typed_title_stays_when_the_type_changes() {
        assert_eq!(
            retitled("Deep work", TypeChoice::Focus, TypeChoice::OutOfOffice),
            None
        );
    }

    #[test]
    fn one_accounts_calendars_go_by_their_names() {
        let choices = [
            entry(1, "me@example.com", "me@example.com", "Personal"),
            entry(1, "me@example.com", "team", "Team"),
        ];
        assert_eq!(
            choice_lines(&choices),
            [("Personal".to_string(), None), ("Team".to_string(), None)]
        );
    }

    #[test]
    fn calendars_of_several_accounts_carry_their_address_under_the_name() {
        let choices = [
            entry(1, "me@example.com", "me@example.com", "Personal"),
            entry(2, "me@work.pt", "me@work.pt", "Personal"),
        ];
        assert_eq!(
            choice_lines(&choices),
            [
                ("Personal".to_string(), Some("me@example.com".to_string())),
                ("Personal".to_string(), Some("me@work.pt".to_string()))
            ]
        );
    }

    #[test]
    fn a_calendar_with_an_account_says_both_out_loud() {
        assert_eq!(
            spoken_choice("Personal", Some("me@work.pt")),
            "Personal, me@work.pt"
        );
        assert_eq!(spoken_choice("Personal", None), "Personal");
    }

    #[test]
    fn quick_create_starts_after_the_focused_event() {
        let zone = chrono::Utc;
        let nine = layout::instant_at(day(), 9.0, &zone);
        let (start, end) = slot(
            ViewKind::Week,
            day(),
            Some((nine, nine + H)),
            Some(nine - 5 * H),
            nine - 3 * H,
            &zone,
        );
        assert_eq!((start, end), (nine + H, nine + 2 * H));
        // With nothing focused, the click comes next.
        let (start, _) = slot(
            ViewKind::Week,
            day(),
            None,
            Some(nine - 5 * H),
            nine - 3 * H,
            &zone,
        );
        assert_eq!(start, nine - 5 * H);
    }

    #[test]
    fn a_month_day_opens_at_nine() {
        let zone = chrono::Utc;
        let (start, end) = nine_on(day(), &zone);
        assert_eq!(start, layout::instant_at(day(), 9.0, &zone));
        assert_eq!(end - start, H);
    }

    fn quick() -> Quick {
        let offers = Offers::EVERYTHING;
        let choices = vec![
            entry(1, "me@example.com", "me@example.com", "Personal"),
            entry(2, "me@work.pt", "work", "Work"),
        ];
        let draft = fresh_draft(&choices, None, None, 9 * H, 10 * H, Tz::UTC).unwrap();
        Quick::new(draft, choices, |_| offers)
    }

    #[test]
    fn the_time_line_follows_the_type() {
        let quick = quick();
        let (event, ghost) = quick.when(TypeChoice::Event, day(), Tz::UTC);
        assert_eq!(ghost, Some((9 * H, 10 * H)));
        let (focus, ghost) = quick.when(TypeChoice::Focus, day(), Tz::UTC);
        assert_eq!(ghost, Some((9 * H, 11 * H)), "focus time runs two hours");
        assert_ne!(event, focus);
        let (_, ghost) = quick.when(TypeChoice::OutOfOffice, day(), Tz::UTC);
        assert_eq!(ghost, None, "whole days show in the all-day row");
    }

    #[test]
    fn a_calendar_picked_in_quick_create_restarts_the_draft_on_it() {
        let quick = quick();
        let first = quick.drafted(
            quick.current,
            "Lunch".into(),
            TypeChoice::Event,
            day(),
            Tz::UTC,
        );
        assert_eq!(first.calendar, quick.choices[quick.current].2.id);
        assert_eq!(first.title, "Lunch");
        let other = 1 - quick.current;
        let picked = quick.drafted(other, "Lunch".into(), TypeChoice::Event, day(), Tz::UTC);
        assert_eq!(picked.account_id, quick.choices[other].0);
        assert_eq!(picked.calendar, quick.choices[other].2.id);
        assert_eq!((picked.start, picked.end), (9 * H, 10 * H));
    }

    #[test]
    fn with_no_calendar_there_is_no_draft() {
        assert!(fresh_draft(&[], None, None, 0, H, Tz::UTC).is_none());
    }
}
