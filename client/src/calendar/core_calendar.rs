//! The calendar's reads over the core: each answers from the local copy
//! the way the run's ports ask for it. The GTK view and the Mac app's
//! owner both hold one.

use std::collections::HashMap;
use std::rc::Rc;

use mailrs_domain::calendar::{Event, Notify, Occurrence};
use mailrs_domain::{Account, AccountId, EpochMillis};
use mailrs_store::calendar::CalendarScope;
use mailrs_sync::calendar_copy::event_change::{Changed, Choice, EventChange, Undo};
use mailrs_sync::{Permitted, SyncError, Waiting};

use super::run::{CardRead, SidebarRead, Unreached};
use super::{EventKey, scope};
use crate::core::Core;
use crate::settings::Settings;
use crate::wanted::Answer;

/// The most results a search shows.
pub const SEARCH_LIMIT: usize = 50;

/// The accounts whose contacts' birthdays the calendar shows: the switch
/// is on and Penguin Mail reads that account's contacts (the demo reads
/// everyone's).
pub fn birthday_accounts<'a>(
    settings: &Settings,
    accounts: impl IntoIterator<Item = &'a Account>,
    demo: bool,
) -> Vec<AccountId> {
    accounts
        .into_iter()
        .filter(|account| {
            settings.show_contact_birthdays && (demo || settings.reads_contacts(&account.email))
        })
        .map(|account| account.id)
        .collect()
}

/// Whether a failed read reached no provider because the computer is
/// offline, or failed for another reason, in words for the log.
pub fn unreached(err: &anyhow::Error) -> Unreached {
    let offline = err
        .downcast_ref::<SyncError>()
        .is_some_and(|e| matches!(e, SyncError::Backend(b) if b.is_transient()));
    match offline {
        true => Unreached::Offline,
        false => Unreached::Failed(err.to_string()),
    }
}

/// A search's results: what the copy found and the birthdays whose title
/// holds every word, earliest first, no more than [`SEARCH_LIMIT`].
pub fn search_results(
    mut found: Vec<Occurrence>,
    birthdays: Vec<Occurrence>,
    text: &str,
) -> Vec<Occurrence> {
    let words = text.to_lowercase();
    found.extend(birthdays.into_iter().filter(|o| {
        words
            .split_whitespace()
            .all(|word| o.event.title.to_lowercase().contains(word))
    }));
    found.sort_by_key(|o| o.start);
    found.truncate(SEARCH_LIMIT);
    found
}

/// The calendar's reads and writes over the core.
pub struct CoreCalendar(pub Rc<Core>);

/// The open tasks due on the local days from `from` to `to`, as the
/// occurrences the views draw. A task that cannot be read leaves the
/// calendar as it was.
async fn task_items(core: &Core, from: EpochMillis, to: EpochMillis) -> Vec<Occurrence> {
    let day = |at: EpochMillis| {
        chrono::DateTime::from_timestamp_millis(at)
            .map(|d| d.with_timezone(&chrono::Local).date_naive())
    };
    let (Some(first), Some(last)) = (day(from), day(to - 1)) else {
        return Vec::new();
    };
    let read = core
        .read(move |c| {
            Ok((
                mailrs_store::tasks::between(c, first, last)?,
                mailrs_store::tasks::lists(c)?,
            ))
        })
        .await;
    match read {
        Ok((tasks, lists)) => {
            crate::tasks::calendar::occurrences(&tasks, &lists, first, last)
        }
        Err(err) => {
            tracing::warn!(%err, "could not read the tasks for the calendar");
            Vec::new()
        }
    }
}

fn reason(err: anyhow::Error) -> String {
    err.to_string()
}

impl CoreCalendar {
    /// The occurrences on the shown calendars from `from` to `to`, with
    /// the birthdays of `birthdays`' accounts. Cancelled events come too
    /// when `cancelled` is set, under the declined switch, and the open
    /// tasks with a date when `tasks` is.
    pub fn occurrences(
        &self,
        accounts: Vec<AccountId>,
        birthdays: Vec<AccountId>,
        cancelled: bool,
        tasks: bool,
        from: EpochMillis,
        to: EpochMillis,
    ) -> Answer<'static, Result<Vec<Occurrence>, String>> {
        let (core, copy) = (Rc::clone(&self.0), self.0.calendar_copy());
        Box::pin(async move {
            let mut found = core
                .call(async move {
                    let shown = CalendarScope::Shown;
                    let mut found = match cancelled {
                        true => {
                            copy.occurrences_with_cancelled(&accounts, from, to, shown)
                                .await?
                        }
                        false => copy.occurrences(&accounts, from, to, shown).await?,
                    };
                    found.extend(copy.birthdays(&birthdays, from, to).await?);
                    Ok::<_, SyncError>(found)
                })
                .await
                .map_err(reason)?;
            if tasks {
                found.extend(task_items(&core, from, to).await);
            }
            found.sort_by_key(|o| o.start);
            Ok(found)
        })
    }

    /// Each account's calendars, and the occurrences on the shown ones
    /// from `from` to `to`, for the mini month's busy days.
    pub fn sidebar(
        &self,
        accounts: Vec<AccountId>,
        birthdays: Vec<AccountId>,
        from: EpochMillis,
        to: EpochMillis,
    ) -> Answer<'static, Result<SidebarRead, String>> {
        let (core, copy) = (Rc::clone(&self.0), self.0.calendar_copy());
        Box::pin(async move {
            core.call(async move {
                let listed = copy.listed(&accounts).await?;
                let mut busy = copy
                    .occurrences(&accounts, from, to, CalendarScope::Shown)
                    .await?;
                busy.extend(copy.birthdays(&birthdays, from, to).await?);
                Ok::<_, SyncError>((listed, busy))
            })
            .await
            .map_err(reason)
        })
    }

    /// The invitations waiting for an answer.
    pub fn waiting(
        &self,
        accounts: Vec<AccountId>,
        now: EpochMillis,
    ) -> Answer<'static, Result<Vec<Waiting>, String>> {
        let (core, invitations) = (Rc::clone(&self.0), self.0.invitations());
        Box::pin(async move {
            // `Db::read`'s `spawn_blocking` needs the tokio runtime, which
            // `call` gives it and a toolkit's loop does not.
            core.call(async move { invitations.waiting_for_answer(&accounts, now).await })
                .await
                .map_err(reason)
        })
    }

    /// The events on the shown calendars that mention `text`.
    pub fn search(
        &self,
        accounts: Vec<AccountId>,
        birthdays: Vec<AccountId>,
        text: String,
        now: EpochMillis,
    ) -> Answer<'static, Result<Vec<Occurrence>, String>> {
        let (core, copy) = (Rc::clone(&self.0), self.0.calendar_copy());
        Box::pin(async move {
            core.call(async move {
                let found = copy
                    .search(&accounts, &text, now, CalendarScope::Shown, SEARCH_LIMIT)
                    .await?;
                let year = copy
                    .birthdays(&birthdays, now, now.saturating_add(366 * 86_400_000))
                    .await?;
                Ok::<_, SyncError>(search_results(found, year, &text))
            })
            .await
            .map_err(reason)
        })
    }

    /// The event `key` names, `None` once the copy has lost it.
    pub fn event(
        &self,
        birthdays: Vec<AccountId>,
        key: EventKey,
    ) -> Answer<'static, Result<Option<Event>, String>> {
        let (core, copy) = (Rc::clone(&self.0), self.0.calendar_copy());
        let (account_id, calendar, id) = key;
        Box::pin(async move {
            core.call(async move {
                if calendar == mailrs_sync::calendar_copy::birthdays::ID {
                    if birthdays.contains(&account_id) {
                        copy.birthday(account_id, &id).await
                    } else {
                        Ok(None)
                    }
                } else {
                    copy.event(account_id, &calendar, &id).await
                }
            })
            .await
            .map_err(reason)
        })
    }

    /// Whether the copy lacks events back to `from`.
    pub fn older_missing(
        &self,
        accounts: Vec<AccountId>,
        from: EpochMillis,
    ) -> Answer<'static, Result<bool, String>> {
        let (core, copy) = (Rc::clone(&self.0), self.0.calendar_copy());
        Box::pin(async move {
            core.call(async move { copy.older_missing(&accounts, from).await })
                .await
                .map_err(reason)
        })
    }

    /// Fetches the events back to `from` into the copy.
    pub fn reach_back(
        &self,
        accounts: Vec<AccountId>,
        from: EpochMillis,
    ) -> Answer<'static, Result<(), Unreached>> {
        let (core, copy) = (Rc::clone(&self.0), self.0.calendar_copy());
        Box::pin(async move {
            match core
                .call(async move { copy.reach_back(&accounts, from).await })
                .await
            {
                Ok(_) => Ok(()),
                Err(err) => Err(unreached(&err)),
            }
        })
    }

    /// Writes `change` through the copy with what the person answered.
    pub fn write(
        &self,
        account_id: AccountId,
        change: EventChange,
        answer: scope::Answer,
        undo: Undo,
    ) -> Answer<'static, Result<Permitted<Changed>, String>> {
        let (core, copy) = (Rc::clone(&self.0), self.0.calendar_copy());
        Box::pin(async move {
            core.call(async move { copy.change(account_id, change, answer.choice(), undo).await })
                .await
                .map_err(reason)
        })
    }

    /// Takes `gone` off `account_id`'s calendar as one change, so one Undo
    /// brings them all back. The guests hear nothing.
    pub fn remove_all(
        &self,
        account_id: AccountId,
        gone: Vec<Occurrence>,
    ) -> Answer<'static, Result<Permitted<Changed>, String>> {
        let (core, copy) = (Rc::clone(&self.0), self.0.calendar_copy());
        let choice = Choice {
            scope: None,
            notify: Notify::Nobody,
        };
        Box::pin(async move {
            core.call(async move {
                copy.remove_all(account_id, &gone, choice, Undo::Offer)
                    .await
            })
            .await
            .map_err(reason)
        })
    }

    /// The rules of the series an occurrence belongs to: its own when it
    /// has no series, the series event's otherwise.
    pub async fn series_rules(&self, o: &Occurrence) -> Vec<String> {
        let Some(series_id) = o.event.series.clone() else {
            return o.event.rules.clone();
        };
        let (account, calendar) = (o.account_id, o.event.calendar.clone());
        let copy = self.0.calendar_copy();
        self.0
            .call(async move { copy.event(account, &calendar, &series_id).await })
            .await
            .ok()
            .flatten()
            .map(|e| e.rules)
            .unwrap_or_default()
    }

    /// What the next-event card reads: the occurrences on the shown
    /// calendars of every account, and each calendar's colour.
    pub fn next_read(
        &self,
        from: EpochMillis,
        to: EpochMillis,
    ) -> Answer<'static, Result<CardRead, String>> {
        let (core, copy) = (Rc::clone(&self.0), self.0.calendar_copy());
        Box::pin(async move {
            core.call(async move {
                let accounts = copy.every_account().await?;
                let found = copy
                    .occurrences(&accounts, from, to, CalendarScope::Shown)
                    .await?;
                let mut colours = HashMap::new();
                for listed in copy.listed(&accounts).await? {
                    for calendar in listed.calendars {
                        colours.insert((listed.account_id, calendar.id), calendar.color);
                    }
                }
                Ok::<_, SyncError>((found, colours))
            })
            .await
            .map_err(reason)
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use mailrs_domain::calendar::{Event, Occurrence};

    use super::*;

    fn birthday(title: &str, start: i64) -> Occurrence {
        Occurrence {
            account_id: 1,
            event: Arc::new(Event {
                title: title.into(),
                start,
                end: start + 86_400_000,
                all_day: true,
                ..Event::default()
            }),
            start,
            end: start + 86_400_000,
        }
    }

    #[test]
    fn a_search_also_finds_a_birthday_by_its_title() {
        let found = vec![birthday("Dentist", 5)];
        let birthdays = vec![
            birthday("Ann Lee's birthday", 3),
            birthday("Bo Ng's birthday", 4),
        ];
        let merged = search_results(found, birthdays, "ann birthday");
        let titles: Vec<&str> = merged.iter().map(|o| o.event.title.as_str()).collect();
        assert_eq!(titles, ["Ann Lee's birthday", "Dentist"]);
    }

    #[test]
    fn a_search_shows_no_more_than_the_limit_earliest_first() {
        let found: Vec<Occurrence> = (0..SEARCH_LIMIT as i64 + 5)
            .rev()
            .map(|i| birthday("Standup", i))
            .collect();
        let merged = search_results(found, Vec::new(), "standup");
        assert_eq!(merged.len(), SEARCH_LIMIT);
        assert_eq!(merged[0].start, 0);
    }

    #[test]
    fn a_read_the_network_failed_says_offline_and_another_failure_says_why() {
        let down = anyhow::Error::new(mailrs_sync::SyncError::Backend(
            mailrs_sync::BackendError::Offline("no route".into()),
        ));
        assert_eq!(unreached(&down), Unreached::Offline);
        let other = anyhow::anyhow!("quota exceeded");
        assert_eq!(
            unreached(&other),
            Unreached::Failed("quota exceeded".into())
        );
    }
}
