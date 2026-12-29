//! What the calendar list's menus say and decide: the words of each sheet
//! and question, which accounts a change to the list needs to check, and
//! what follows once the copy has taken a change or refused it. The work
//! itself is `mailrs_sync::calendar_copy`'s; a window asks the person with
//! these words, runs it, and reloads.

use mailrs_domain::AccountId;
use mailrs_domain::translate::{fill, fill_plural, gettext, with_reason};
use mailrs_sync::Permitted;

use super::list::{AddKind, ListChange};

/// The colour a new calendar starts in: Blue, the fifth label colour.
pub const FIRST_COLOR: usize = 5;

/// The line under "Delete “Work”?", which says what goes with it.
pub fn delete_body(events: usize) -> String {
    match events {
        0 => gettext("The calendar is deleted on every device. This cannot be undone."),
        n => fill_plural(
            "The calendar and its {count} event are deleted on every device. This cannot be undone.",
            "The calendar and its {count} events are deleted on every device. This cannot be undone.",
            n,
            &[("count", &n.to_string())],
        ),
    }
}

/// What the view does once a change to the calendar list has run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Afterwards {
    /// The copy took it: reload, and say `Some` words.
    Done(Option<String>),
    /// The account withheld the permission it needs: ask for it.
    NeedsPermission,
    /// It failed: say why.
    Failed(String),
}

/// What follows `done`, a change to the calendar list: `said` once the
/// copy took it, the permission question, or `failed` with the reason.
pub fn afterwards<T, E: std::fmt::Display>(
    done: Result<Permitted<T>, E>,
    said: Option<String>,
    failed: &str,
) -> Afterwards {
    match done {
        Ok(Permitted::Done(_)) => Afterwards::Done(said),
        Ok(Permitted::NeedsPermission) => Afterwards::NeedsPermission,
        Err(err) => Afterwards::Failed(with_reason(failed, &err, &[])),
    }
}

/// The line under "New Calendar", for the account at `address`.
pub fn new_calendar_body(address: &str) -> String {
    fill(
        &gettext("A calendar of your own on {account}, on every device."),
        &[("account", address)],
    )
}

/// The account a change to the calendar list would write to, or `None`
/// for a change that stays on this computer (showing a calendar, folding
/// an account).
pub fn list_edit_of(change: &ListChange) -> Option<AccountId> {
    match change {
        ListChange::Color { account, .. }
        | ListChange::Rename { account, .. }
        | ListChange::Delete { account, .. }
        | ListChange::Unsubscribe { account, .. }
        | ListChange::Add { account, .. } => Some(*account),
        ListChange::Birthdays(_)
        | ListChange::Tasks(_)
        | ListChange::Link
        | ListChange::Refresh { .. }
        | ListChange::Listed { .. }
        | ListChange::Shown { .. }
        | ListChange::Muted { .. }
        | ListChange::Folded { .. } => None,
    }
}

/// The account a change subscribes or unsubscribes, which only a provider
/// with `Offers::subscriptions` takes.
pub fn subscription_of(change: &ListChange) -> Option<AccountId> {
    match change {
        ListChange::Unsubscribe { account, .. }
        | ListChange::Add {
            account,
            kind: AddKind::Subscribe | AddKind::Holidays,
        } => Some(*account),
        _ => None,
    }
}

/// A sheet that asks for a name, and maybe a color or an address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sheet {
    pub heading: String,
    pub body: Option<String>,
    /// What the field starts with: the calendar's name to rename, or empty.
    pub text: String,
    /// The label color the swatches start on.
    pub color: usize,
}

/// A question the person answers before something is removed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ask {
    pub heading: String,
    pub body: String,
    pub verb: String,
    pub destructive: bool,
}

/// New Calendar, for the account at `address`.
pub fn new_sheet(address: &str) -> Sheet {
    Sheet {
        heading: gettext("New Calendar"),
        body: Some(new_calendar_body(address)),
        text: String::new(),
        color: FIRST_COLOR,
    }
}

/// Rename Calendar, with the calendar's name in the field.
pub fn rename_sheet(name: &str) -> Sheet {
    Sheet {
        heading: gettext("Rename Calendar"),
        body: None,
        text: name.to_string(),
        color: FIRST_COLOR,
    }
}

/// Subscribe to Calendar, which takes an address.
pub fn subscribe_sheet() -> Sheet {
    Sheet {
        heading: gettext("Subscribe to Calendar"),
        body: Some(gettext(
            "Enter the address of a published calendar, starting with https or webcal. \
             Google Calendar fetches it from then on and shows it on every device. You \
             can read it but not change it.",
        )),
        text: String::new(),
        color: FIRST_COLOR,
    }
}

/// Subscribe to Calendar Link: a public calendar's link, which needs no
/// account. The name is a second, optional field.
pub fn link_sheet() -> Sheet {
    Sheet {
        heading: gettext("Subscribe to Calendar Link"),
        body: Some(gettext(
            "Paste the link of a public calendar, starting with https or webcal. No sign-in is needed. You can read it but not change it.",
        )),
        text: String::new(),
        color: FIRST_COLOR,
    }
}

/// What the list says once a calendar link went in: Penguin Mail reads it
/// itself, so the events arrive at once.
pub fn link_said() -> String {
    gettext("Subscribed. The events arrive in a moment.")
}

/// Why subscribing to a link or to an address failed.
pub fn subscribe_failed(err: &impl std::fmt::Display) -> String {
    with_reason(&gettext("Could not subscribe: {reason}"), err, &[])
}

/// What to copy instead, when `link` opens a Google calendar's web page:
/// Google shows that link beside the one a program can read.
pub fn not_a_feed(link: &str) -> Option<String> {
    let link = url::Url::parse(link.trim()).ok()?;
    let page = link.host_str() == Some("calendar.google.com") && !link.path().ends_with(".ics");
    page.then(|| {
        // Translators: follows "Could not subscribe:". "Integrate calendar"
        // is a heading in Google Calendar's settings, and the address there
        // is called "Secret address in iCal format".
        gettext("This link opens the calendar's web page. In Google Calendar's settings, under Integrate calendar, copy the secret address in iCal format.")
    })
}

/// Why reading a subscription by link again failed.
pub fn refresh_failed(err: &impl std::fmt::Display) -> String {
    with_reason(
        &gettext("Could not refresh the calendar: {reason}"),
        err,
        &[],
    )
}

/// "Delete “Work”?", with what goes with it.
pub fn delete_ask(name: &str, events: usize) -> Ask {
    Ask {
        heading: fill(&gettext("Delete “{calendar}”?"), &[("calendar", name)]),
        body: delete_body(events),
        verb: gettext("Delete"),
        destructive: true,
    }
}

/// "Unsubscribe from “Fixtures”?".
pub fn unsubscribe_ask(name: &str) -> Ask {
    Ask {
        heading: fill(
            &gettext("Unsubscribe from “{calendar}”?"),
            &[("calendar", name)],
        ),
        body: gettext(
            "It leaves your calendar list in Google Calendar on every device. You can \
             subscribe to it again later.",
        ),
        verb: gettext("Unsubscribe"),
        destructive: true,
    }
}

/// What the list says once a calendar is deleted.
pub fn deleted_said(name: &str) -> String {
    fill(&gettext("Deleted “{calendar}”"), &[("calendar", name)])
}

/// What the list says once a subscription went in.
pub fn subscribed_said() -> String {
    gettext("Subscribed. The events arrive once Google Calendar reads the address.")
}

/// The line over the holiday regions.
pub fn holidays_body(address: &str) -> String {
    fill(
        &gettext("Public holidays from Google Calendar, added to {account}."),
        &[("account", address)],
    )
}

/// The label colors a calendar can take, as the swatches name them.
pub fn colors() -> Vec<(String, String)> {
    crate::format::LABEL_COLORS
        .iter()
        .enumerate()
        .map(|(index, (hex, _))| ((*hex).to_string(), crate::format::label_color_name(index)))
        .collect()
}

#[cfg(test)]
mod tests {
    use mailrs_sync::SyncError;

    use super::*;

    #[test]
    fn deleting_an_empty_calendar_names_no_events() {
        assert!(!delete_body(0).contains('{'));
        assert!(delete_body(0).starts_with("The calendar is deleted"));
    }

    #[test]
    fn deleting_a_calendar_names_no_provider_since_outlook_deletes_too() {
        for events in [0, 1, 12] {
            assert!(
                !delete_body(events).contains("Google"),
                "{}",
                delete_body(events)
            );
        }
        assert!(!new_calendar_body("ana@outlook.example").contains("Google"));
    }

    #[test]
    fn a_list_edit_says_it_is_done_only_once_the_copy_took_it() {
        let said = Some("Deleted “Work”".to_string());
        let failed = "Could not delete the calendar: {reason}";
        assert_eq!(
            afterwards(
                Ok::<_, SyncError>(Permitted::Done(())),
                said.clone(),
                failed
            ),
            Afterwards::Done(said.clone())
        );
        assert_eq!(
            afterwards(
                Ok::<_, SyncError>(Permitted::<()>::NeedsPermission),
                said.clone(),
                failed
            ),
            Afterwards::NeedsPermission
        );
        let err = SyncError::NoCalendar("work".into());
        assert_eq!(
            afterwards(Err::<Permitted<()>, _>(err), said, failed),
            Afterwards::Failed(
                "Could not delete the calendar: there is no calendar work to put the event on"
                    .into()
            )
        );
    }

    #[test]
    fn deleting_a_calendar_says_how_many_events_go() {
        assert!(
            delete_body(1).contains("its 1 event are"),
            "{}",
            delete_body(1)
        );
        assert!(delete_body(12).contains("its 12 events"));
    }

    #[test]
    fn only_changes_that_write_the_list_name_an_account_to_check() {
        let on = |c: &str| (7, c.to_string());
        let (account, calendar) = on("work");
        assert_eq!(
            list_edit_of(&ListChange::Rename {
                account,
                calendar: calendar.clone()
            }),
            Some(7)
        );
        assert_eq!(
            list_edit_of(&ListChange::Color {
                account,
                calendar: calendar.clone(),
                color: None
            }),
            Some(7)
        );
        assert_eq!(
            list_edit_of(&ListChange::Add {
                account,
                kind: AddKind::Subscribe
            }),
            Some(7)
        );
        assert_eq!(
            list_edit_of(&ListChange::Shown {
                account,
                calendar,
                shown: true
            }),
            None
        );
    }

    #[test]
    fn subscribing_unsubscribing_and_holidays_need_an_account_that_takes_subscriptions() {
        let (account, calendar) = (7, "fixtures".to_string());
        assert_eq!(
            subscription_of(&ListChange::Add {
                account,
                kind: AddKind::Subscribe
            }),
            Some(7)
        );
        assert_eq!(
            subscription_of(&ListChange::Add {
                account,
                kind: AddKind::Holidays
            }),
            Some(7)
        );
        assert_eq!(
            subscription_of(&ListChange::Unsubscribe {
                account,
                calendar: calendar.clone()
            }),
            Some(7)
        );
        assert_eq!(
            subscription_of(&ListChange::Add {
                account,
                kind: AddKind::New
            }),
            None
        );
        assert_eq!(
            subscription_of(&ListChange::Delete { account, calendar }),
            None
        );
    }

    #[test]
    fn the_sheets_say_what_they_ask_and_start_on_blue() {
        let new = new_sheet("ana@example.com");
        assert_eq!(new.heading, "New Calendar");
        assert!(new.body.unwrap().contains("ana@example.com"));
        assert_eq!(new.color, FIRST_COLOR);
        assert_eq!(
            crate::format::LABEL_COLORS[FIRST_COLOR].0,
            colors()[FIRST_COLOR].0
        );
        let rename = rename_sheet("Work");
        assert_eq!(
            (rename.heading.as_str(), rename.text.as_str()),
            ("Rename Calendar", "Work")
        );
        assert!(rename.body.is_none());
        assert!(subscribe_sheet().body.unwrap().contains("webcal"));
    }

    #[test]
    fn deleting_and_unsubscribing_ask_in_the_calendars_name() {
        let ask = delete_ask("Work", 3);
        assert_eq!(ask.heading, "Delete “Work”?");
        assert!(ask.body.contains("its 3 events"));
        assert!(ask.destructive && ask.verb == "Delete");
        let ask = unsubscribe_ask("Fixtures");
        assert_eq!(ask.heading, "Unsubscribe from “Fixtures”?");
        assert_eq!(ask.verb, "Unsubscribe");
        assert_eq!(deleted_said("Work"), "Deleted “Work”");
        assert!(holidays_body("a@b.example").contains("a@b.example"));
    }

    #[test]
    fn a_google_calendars_web_page_is_no_link_to_subscribe_to() {
        for page in [
            "https://calendar.google.com/calendar/embed?src=ann%40example.com&ctz=Europe%2FLisbon",
            " https://calendar.google.com/calendar/u/0/r ",
        ] {
            assert!(not_a_feed(page).unwrap().contains("iCal"), "{page}");
        }
        for feed in [
            "https://calendar.google.com/calendar/ical/ann%40example.com/private-1/basic.ics",
            "webcal://calendar.google.com/calendar/ical/ann%40example.com/public/basic.ics",
            "https://example.com/calendar/embed",
        ] {
            assert_eq!(not_a_feed(feed), None, "{feed}");
        }
    }
}
