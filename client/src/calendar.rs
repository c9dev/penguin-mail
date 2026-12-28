//! The calendar's rules that no widget needs: the range a view shows, what
//! it offers and when, how an event is told apart and tinted. The GTK
//! calendar and the Mac app's calendar both read them from here.

pub mod agenda;
pub mod bar;
pub mod changes;
pub mod block;
pub mod core_calendar;
pub mod holding;
pub mod keeper;
pub mod list;
pub mod manage;
pub mod details;
pub mod draft;
pub mod editor;
pub mod drag;
pub mod files;
pub mod grid;
pub mod holidays;
pub mod kinds;
pub mod month;
pub mod next;
pub mod print;
pub mod quick;
pub mod range;
pub mod run;
pub mod scope;
pub mod shown;
pub mod spaces;
pub mod tint;

use mailrs_domain::AccountId;
use mailrs_domain::calendar::Occurrence;

/// Which event a block draws: its account, calendar and id. The view
/// finds a block by it to point a popover at an event it opens by name.
pub type EventKey = (AccountId, String, String);

/// The key of the event `o` is an occurrence of.
pub fn key_of(o: &Occurrence) -> EventKey {
    (o.account_id, o.event.calendar.clone(), o.event.id.clone())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use mailrs_domain::calendar::{Event, Occurrence};

    use super::*;

    #[test]
    fn the_key_of_an_occurrence_names_its_account_calendar_and_event() {
        let event = Event {
            calendar: "work".into(),
            id: "e1".into(),
            ..Event::default()
        };
        let o = Occurrence {
            account_id: 7,
            event: Arc::new(event),
            start: 0,
            end: 0,
        };
        assert_eq!(key_of(&o), (7, "work".to_string(), "e1".to_string()));
    }
}
