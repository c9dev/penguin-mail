//! A calendar file handed to the app, from Files or the command line:
//! reading it, the words for a file that gives no events, the card its
//! events make, the calendars they can go on, and whether a file already
//! open is raised or replaced. The window is the frontend's.
//!
//! Nothing here reads a message. A file that is a saved invitation has no
//! mail to answer, so every request in it reads as an event to keep, and
//! the card offers what it offers for a ticket: pick a calendar, add.

use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use futures::future::LocalBoxFuture;
use mailrs_domain::calendar::Calendar;
use mailrs_domain::invitation::Invitation;
use mailrs_domain::translate::{fill, gettext};
use mailrs_domain::{Account, AccountId};

use crate::core::Core;
use crate::invitation::card::targets_of;
use crate::invitation::{AddTo, Showing, events_of};

/// The largest file read. A calendar file is text, and a few hundred
/// kilobytes already holds years of events.
pub const MOST_BYTES: u64 = 4 * 1024 * 1024;

/// What a file gave: its events, or why the window has none to show.
#[derive(Debug, Clone, PartialEq)]
pub enum Opened {
    Events(Vec<Invitation>),
    /// The window's title and what it says under it.
    Problem {
        title: String,
        why: String,
    },
}

/// The parser's refusal in one line: it spells out a trace of every nested
/// block, which no window should show. The first line number in it is the
/// event the parser stopped in.
pub fn short_reason(parser: &str) -> String {
    let line = parser
        .split_once("at line ")
        .map(|(_, rest)| {
            rest.chars()
                .take_while(char::is_ascii_digit)
                .collect::<String>()
        })
        .filter(|digits| !digits.is_empty());
    match line {
        Some(line) => fill(
            &gettext("The event at line {line} is not written the way calendar files are."),
            &[("line", &line)],
        ),
        None => gettext("The text is not written the way calendar files are."),
    }
}

/// Why a file cannot be read at all, in words for the window, judged from
/// its size before any byte is read.
fn unreadable_within(path: &Path, most: u64) -> Option<String> {
    match std::fs::metadata(path).map(|m| m.len()) {
        Err(err) => Some(err.to_string()),
        Ok(size) if size > most => Some(gettext("This file is too large to be a calendar.")),
        Ok(_) => None,
    }
}

/// Reads the calendar file at `path`.
pub fn read(path: &Path) -> Opened {
    let could_not_open = |why: String| Opened::Problem {
        title: gettext("Could Not Open This File"),
        why,
    };
    if let Some(why) = unreadable_within(path, MOST_BYTES) {
        return could_not_open(why);
    }
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) => return could_not_open(err.to_string()),
    };
    match events_of(&String::from_utf8_lossy(&bytes)) {
        Ok(events) if events.is_empty() => Opened::Problem {
            title: gettext("No Events in This File"),
            why: gettext("Penguin Mail found no event to add in it."),
        },
        Ok(events) => Opened::Events(events),
        Err(why) => Opened::Problem {
            title: gettext("Could Not Read This Calendar File"),
            why: short_reason(&why),
        },
    }
}

/// The card's first event and the rest of the file's, with the addresses
/// of the accounts that can take them as "me". `None` for no events.
pub fn showing(events: Vec<Invitation>, me: Vec<String>) -> Option<Showing> {
    let mut rest = events.into_iter();
    let first = rest.next()?;
    Some(Showing {
        message_id: String::new(),
        invitation: first,
        also: rest.collect(),
        change: None,
        answer: None,
        me,
        on_calendar: None,
    })
}

/// What a file looked like when it was read: when it was written and how
/// long it was. A file the Mail window's Add rewrote by title has a new
/// stamp, so its old window is not the file's any more.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
    pub modified: Option<SystemTime>,
    pub len: u64,
}

impl Stamp {
    pub fn of(path: &Path) -> Option<Stamp> {
        let meta = std::fs::metadata(path).ok()?;
        // Whole milliseconds, which is all a frontend can hold in a number,
        // so a stamp that went out and came back is the one it was.
        let modified = meta
            .modified()
            .ok()
            .map(|at| match at.duration_since(UNIX_EPOCH) {
                Ok(since) => UNIX_EPOCH + Duration::from_millis(since.as_millis() as u64),
                Err(_) => at,
            });
        Some(Stamp {
            modified,
            len: meta.len(),
        })
    }
}

/// What opening a file again does to a window it already has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reopen {
    /// No window holds the file: open one.
    Fresh,
    /// A window holds the file as it is: bring it forward.
    Raise,
    /// A window holds an older read of it: close that one and open a
    /// fresh one.
    Replace,
}

/// How to open a file whose open window, if any, read it when it had the
/// stamp `held` (itself `None` when the file could not be statted then),
/// and which has the stamp `now`.
pub fn reopen(held: Option<Option<Stamp>>, now: Option<Stamp>) -> Reopen {
    match held {
        None => Reopen::Fresh,
        Some(held) if held == now => Reopen::Raise,
        Some(_) => Reopen::Replace,
    }
}

/// What the file window asks of the calendars: which accounts can take an
/// event, and what each lists.
pub trait Calendars {
    /// The accounts that can take an event, with their addresses: one
    /// offers a calendar and has not withheld the permission. An account
    /// still starting is left out.
    fn accounts(&self) -> Vec<(AccountId, String)>;
    /// The account's calendars, or `None` when it will not list them.
    fn calendars(&self, account: AccountId) -> LocalBoxFuture<'_, Option<Vec<Calendar>>>;
}

/// The writable calendars of every calendar account, each account's own
/// first. The address follows a calendar's name only when there is more
/// than one account to tell apart.
pub async fn offer(calendars: &impl Calendars) -> Vec<AddTo> {
    let accounts = calendars.accounts();
    let several = accounts.len() > 1;
    let mut targets = Vec::new();
    for (account_id, email) in accounts {
        if let Some(list) = calendars.calendars(account_id).await {
            let label = several.then_some(email.as_str());
            targets.extend(targets_of(account_id, list, label));
        }
    }
    targets
}

/// What a window with nowhere to add says.
pub fn no_calendar_note() -> String {
    gettext(
        "No account here has a calendar Penguin Mail can add to. Add an account with \
         a calendar, or turn one on in Preferences, under Calendar, then \
         open the file again.",
    )
}

/// The words for an add the account's calendar permission refused.
pub fn needs_permission_line() -> String {
    gettext("Penguin Mail has no permission to use this calendar. Allow it in Preferences.")
}

/// [`Calendars`] over the running core: the accounts that offer a
/// calendar, and what each lists.
pub struct CoreCalendars<'a> {
    pub core: &'a Core,
    pub accounts: &'a [Account],
}

impl Calendars for CoreCalendars<'_> {
    fn accounts(&self) -> Vec<(AccountId, String)> {
        self.accounts
            .iter()
            .filter(|account| {
                self.core.account(account.id).is_some_and(|running| {
                    running.services().offers().calendar && !running.services().withheld().calendar
                })
            })
            .map(|account| (account.id, account.email.clone()))
            .collect()
    }

    fn calendars(&self, account_id: AccountId) -> LocalBoxFuture<'_, Option<Vec<Calendar>>> {
        let calendar = self.core.calendar();
        Box::pin(async move {
            let listed = self
                .core
                .call(async move { calendar.calendars(account_id).await })
                .await;
            match listed {
                Ok(mailrs_sync::Permitted::Done(list)) => Some(list),
                _ => None,
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::future::{LocalBoxFuture, ready};
    use mailrs_domain::calendar::{Access, Calendar};

    const BAD_CONTINUATION: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\n\
        PRODID:-//Example//Calendar Test//EN\r\nBEGIN:VEVENT\r\nUID:calendar-test@example.invalid\r\n\
        DTSTAMP:20270101T120000Z\r\nDTSTART:20270102T120000Z\r\nDTEND:20270102T130000Z\r\n\
        SUMMARY:Example event\r\nDESCRIPTION:First paragraph\r\n\
        \\nWir wünschen Ihnen eine gute Fahrt.\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

    const TWO: &str = "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:a@x\r\n\
        DTSTART:20261105T083000Z\r\nSUMMARY:Review\r\nEND:VEVENT\r\n\
        BEGIN:VEVENT\r\nUID:b@x\r\nDTSTART:20261106T083000Z\r\nSUMMARY:Retro\r\nEND:VEVENT\r\n\
        END:VCALENDAR\r\n";

    fn file(text: &str) -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("invite.ics");
        std::fs::write(&path, text).unwrap();
        (dir, path)
    }

    #[test]
    fn the_parsers_trace_shrinks_to_the_line_it_stopped_at() {
        let why = crate::invitation::events_of(BAD_CONTINUATION).unwrap_err();
        assert_eq!(
            short_reason(&why),
            "The event at line 4 is not written the way calendar files are."
        );
        assert_eq!(
            short_reason("no position"),
            "The text is not written the way calendar files are."
        );
    }

    #[test]
    fn a_file_with_events_gives_them_all() {
        let (_dir, path) = file(TWO);
        match read(&path) {
            Opened::Events(events) => assert_eq!(events.len(), 2),
            Opened::Problem { title, why } => panic!("{title}: {why}"),
        }
    }

    #[test]
    fn a_calendar_with_no_events_says_so() {
        let (_dir, path) = file("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nEND:VCALENDAR\r\n");
        assert_eq!(
            read(&path),
            Opened::Problem {
                title: "No Events in This File".into(),
                why: "Penguin Mail found no event to add in it.".into()
            }
        );
    }

    #[test]
    fn a_file_the_parser_refuses_says_where() {
        let (_dir, path) = file(BAD_CONTINUATION);
        assert_eq!(
            read(&path),
            Opened::Problem {
                title: "Could Not Read This Calendar File".into(),
                why: "The event at line 4 is not written the way calendar files are.".into()
            }
        );
    }

    #[test]
    fn a_missing_file_is_one_that_could_not_open() {
        let dir = tempfile::tempdir().unwrap();
        let Opened::Problem { title, .. } = read(&dir.path().join("gone.ics")) else {
            panic!("a missing file gave events");
        };
        assert_eq!(title, "Could Not Open This File");
    }

    #[test]
    fn a_file_over_the_ceiling_is_refused_before_it_is_read() {
        let (_dir, path) = file(TWO);
        assert_eq!(
            unreadable_within(&path, 10).as_deref(),
            Some("This file is too large to be a calendar.")
        );
        assert_eq!(unreadable_within(&path, MOST_BYTES), None);
    }

    #[test]
    fn a_request_reads_as_an_event_to_keep_and_the_card_holds_every_event() {
        let (_dir, path) = file(TWO);
        let Opened::Events(events) = read(&path) else {
            panic!("no events");
        };
        let showing = showing(events, vec!["me@x.example".into()]).unwrap();
        assert_eq!(showing.invitation.summary, "Review");
        assert_eq!(showing.also.len(), 1);
        assert_eq!(showing.message_id, "");
        assert_eq!(showing.me, vec!["me@x.example".to_string()]);
        assert!(showing.answer.is_none() && showing.on_calendar.is_none());
        assert!(super::showing(Vec::new(), Vec::new()).is_none());
    }

    #[test]
    fn an_unchanged_open_file_is_raised_and_a_changed_one_replaced() {
        let now = Stamp {
            modified: Some(std::time::UNIX_EPOCH),
            len: 12,
        };
        let longer = Stamp { len: 13, ..now };
        assert_eq!(reopen(None, Some(now)), Reopen::Fresh);
        assert_eq!(reopen(Some(Some(now)), Some(now)), Reopen::Raise);
        assert_eq!(reopen(Some(Some(now)), Some(longer)), Reopen::Replace);
        assert_eq!(reopen(Some(Some(now)), None), Reopen::Replace);
        // A file that could not be read either time is the same file.
        assert_eq!(reopen(Some(None), None), Reopen::Raise);
        assert_eq!(reopen(Some(None), Some(now)), Reopen::Replace);
    }

    #[test]
    fn a_stamp_reads_the_size_and_the_time() {
        let (_dir, path) = file(TWO);
        let stamp = Stamp::of(&path).unwrap();
        assert_eq!(stamp.len, TWO.len() as u64);
        let modified = stamp.modified.unwrap();
        let since = modified.duration_since(std::time::UNIX_EPOCH).unwrap();
        assert_eq!(since.subsec_nanos() % 1_000_000, 0, "whole milliseconds");
        assert!(Stamp::of(&path.with_file_name("nope.ics")).is_none());
    }

    struct Fake {
        accounts: Vec<(i64, String)>,
        lists: Vec<(i64, Vec<Calendar>)>,
    }

    impl Calendars for Fake {
        fn accounts(&self) -> Vec<(i64, String)> {
            self.accounts.clone()
        }

        fn calendars(&self, account: i64) -> LocalBoxFuture<'_, Option<Vec<Calendar>>> {
            let list = self
                .lists
                .iter()
                .find(|(id, _)| *id == account)
                .map(|(_, list)| list.clone());
            Box::pin(ready(list))
        }
    }

    fn calendar(id: &str, name: &str, primary: bool, access: Access) -> Calendar {
        Calendar {
            id: id.into(),
            name: name.into(),
            primary,
            access,
            ..Calendar::default()
        }
    }

    #[test]
    fn the_picker_names_the_account_only_when_there_are_several() {
        let one = Fake {
            accounts: vec![(1, "a@x.example".into())],
            lists: vec![(1, vec![calendar("p", "Home", true, Access::Owner)])],
        };
        let offered = futures::executor::block_on(offer(&one));
        assert_eq!(offered.len(), 1);
        assert_eq!(offered[0].label, "Home");

        let two = Fake {
            accounts: vec![(1, "a@x.example".into()), (2, "b@x.example".into())],
            lists: vec![
                (
                    1,
                    vec![
                        calendar("w", "Work", false, Access::Writer),
                        calendar("p", "Home", true, Access::Owner),
                        calendar("r", "Holidays", false, Access::Reader),
                    ],
                ),
                (2, vec![calendar("q", "Club", true, Access::Owner)]),
            ],
        };
        let labels: Vec<String> = futures::executor::block_on(offer(&two))
            .into_iter()
            .map(|t| t.label)
            .collect();
        assert_eq!(
            labels,
            vec![
                "Home (a@x.example)",
                "Work (a@x.example)",
                "Club (b@x.example)"
            ],
            "each account's own first; a calendar that cannot be written is not offered"
        );
    }

    #[test]
    fn an_account_that_will_not_list_its_calendars_is_left_out() {
        let fake = Fake {
            accounts: vec![(1, "a@x.example".into()), (2, "b@x.example".into())],
            lists: vec![(2, vec![calendar("q", "Club", true, Access::Owner)])],
        };
        let offered = futures::executor::block_on(offer(&fake));
        assert_eq!(offered.len(), 1);
        assert_eq!(offered[0].account_id, 2);
    }

    #[test]
    fn the_note_says_what_to_do_when_no_account_has_a_calendar() {
        assert!(no_calendar_note().starts_with("No account here has a calendar"));
    }
}
