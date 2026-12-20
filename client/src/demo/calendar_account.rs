//! The demo's calendar account: a Nextcloud server Dana signed in to for
//! its calendars alone, served by the in-memory CalDAV server. It has no
//! mail, so it shows in the calendar and nowhere in the mail window.
//!
//! The demo adds it only when `MAILRS_DEMO_CALENDAR_ACCOUNT` is set, so
//! the screenshots and the tour keep the accounts they were drawn with.
//! Set to `refused`, the server stops taking the password once the demo
//! is seeded, which puts Sign In Again under the account's heading.

use std::sync::Arc;

use mailrs_domain::{AccountId, EpochMillis};
use mailrs_store::services::{FoundService, ServiceKind};
use mailrs_store::{Db, StoreError, accounts};
use mailrs_sync::fake::{DavKind, FakeDav};
use mailrs_sync::{AccountServices, AccountSync, SyncError};

use super::{at_week, caldav_event, week_monday};

/// The variable that asks for the account.
const WANTED: &str = "MAILRS_DEMO_CALENDAR_ACCOUNT";
/// Its value for a server that refuses the password.
const REFUSED: &str = "refused";

/// The account's name: Dana's user on the server's host.
const NAME: &str = "dana@cloud.reyes.example";
const SERVER: &str = "https://cloud.reyes.example/remote.php/dav/";
const USER: &str = "dana";
/// The address invitations name her by on that server.
const ADDRESS: &str = "dana@reyes.example";
const HOUSEHOLD: &str = "/cal/household/";

/// How the demo was asked to show the account, if it was.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wanted {
    /// Signed in, with its calendar.
    SignedIn,
    /// Seeded and read once, then refused by its server.
    Refused,
}

/// What `MAILRS_DEMO_CALENDAR_ACCOUNT` asks for.
pub fn wanted() -> Option<Wanted> {
    let value = std::env::var_os(WANTED)?;
    Some(match value.to_str() {
        Some(REFUSED) => Wanted::Refused,
        _ => Wanted::SignedIn,
    })
}

/// The account's services: the calendar on its server, and no mail.
pub fn services(dav: &Arc<FakeDav>) -> AccountServices {
    AccountServices::calendar_only(Arc::clone(dav))
}

/// Adds the calendar account with a server holding one calendar and this
/// week's events on it. The caller reads them into the store with the
/// calendar copy, as it does every other account's.
pub async fn seed(
    db: &Db,
    now: EpochMillis,
) -> std::result::Result<(AccountId, Arc<FakeDav>, Arc<AccountSync>), SyncError> {
    let account_id = db
        .write(move |c| {
            // The store is new, so nothing else holds the name.
            let id = accounts::insert_caldav_account(c, NAME, now)?.ok_or(StoreError::Corrupt {
                column: "accounts.provider",
                value: NAME.to_string(),
            })?;
            mailrs_store::services::save(
                c,
                id,
                &FoundService {
                    kind: ServiceKind::CalDav,
                    url: SERVER.into(),
                    user_name: USER.into(),
                    confirmed: true,
                    source: "typed".into(),
                },
            )?;
            Ok(id)
        })
        .await?;
    let dav = Arc::new(FakeDav::new());
    dav.add_collection(HOUSEHOLD, DavKind::Calendar, "Household", Some("#26a269"));
    // Nextcloud mails a guest's answer itself.
    dav.set_auto_schedule(true);
    dav.with(|server| server.addresses = vec![ADDRESS.to_string()]);
    for (href, body) in household(now) {
        dav.put_resource(&href, &body);
    }
    // Nobody listens yet: the window reads the store once it opens.
    let (events, _) = async_channel::unbounded();
    let sync = Arc::new(AccountSync::new(
        account_id,
        services(&dav),
        db.clone(),
        events,
    ));
    Ok((account_id, dav, sync))
}

/// The variable that asks for a calendar subscribed to by link.
const SUBSCRIPTION: &str = "MAILRS_DEMO_SUBSCRIPTION";

/// Adds a subscription to a holiday calendar, already read, when the
/// demo is asked for one. Nothing goes to the network: the link is a
/// stand-in and the feed counts as just fetched.
pub async fn seed_subscription(db: &Db, now: EpochMillis) -> std::result::Result<(), SyncError> {
    use mailrs_domain::calendar::Event;
    if std::env::var_os(SUBSCRIPTION).is_none() {
        return Ok(());
    }
    let monday = week_monday(now);
    let day = move |offset: i64| {
        let date = monday.date_naive() + chrono::Duration::days(offset);
        date.and_hms_opt(0, 0, 0)
            .map_or(0, |at| at.and_utc().timestamp_millis())
    };
    db.write(move |c| {
        let holder = mailrs_store::feeds::holder(c, now)?;
        let id = mailrs_store::feeds::add(
            c,
            holder.id,
            "feed:holidays",
            "Feriados em Portugal",
            false,
            "webcal://calendar.example/holidays-pt.ics",
        )?;
        let events: Vec<Event> = [("liberty", "Freedom Day", 2), ("labour", "Labour Day", 5)]
            .into_iter()
            .map(|(uid, title, offset)| Event {
                calendar: id.clone(),
                id: uid.into(),
                uid: uid.into(),
                start: day(offset),
                end: day(offset + 1),
                zone: "UTC".into(),
                all_day: true,
                title: title.into(),
                busy: false,
                reminders: Some(Vec::new()),
                ..Event::default()
            })
            .collect();
        mailrs_store::calendar::save_events(c, holder.id, &events, now)?;
        mailrs_store::calendar::set_token(c, holder.id, &id, Some("feed"), now)?;
        mailrs_store::feeds::fetched(
            c,
            holder.id,
            &id,
            now,
            &mailrs_store::feeds::Fetched {
                etag: None,
                last_modified: None,
                interval: 6 * 3600,
                name: None,
                zone: None,
            },
        )
    })
    .await?;
    Ok(())
}

/// The household's week: a piano lesson every Tuesday, the recycling on
/// Thursday morning, and dinner on Friday, as a CalDAV server holds them.
fn household(now: EpochMillis) -> Vec<(String, String)> {
    let monday = week_monday(now);
    let event = |uid: &str, title: &str, start: EpochMillis, minutes: i64, rule: &str| {
        let body = caldav_event(
            "Nextcloud",
            now,
            uid,
            title,
            start..start + minutes * 60_000,
            rule,
        );
        (format!("{HOUSEHOLD}{uid}.ics"), body)
    };
    vec![
        event(
            "piano",
            "Piano lesson",
            at_week(monday, 1, 16, 30),
            45,
            "RRULE:FREQ=WEEKLY\r\n",
        ),
        event(
            "recycling",
            "Recycling goes out",
            at_week(monday, 3, 7, 30),
            15,
            "",
        ),
        event(
            "dinner-marta",
            "Dinner at Marta's",
            at_week(monday, 4, 19, 30),
            150,
            "",
        ),
    ]
}

#[cfg(test)]
mod tests {
    use std::collections::{HashMap, HashSet};

    use mailrs_domain::{AccountState, Provider};
    use mailrs_store::calendar as store;
    use mailrs_sync::calendar_copy::CalendarCopy;
    use mailrs_sync::now_millis;

    use super::super::Seeding;
    use super::*;

    const WEEK: i64 = 7 * 24 * 3_600_000;

    /// The seeded account, its server, and a copy that reads it.
    async fn seeded() -> (
        Db,
        AccountId,
        Arc<FakeDav>,
        CalendarCopy<Seeding>,
        tempfile::TempDir,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(&dir.path().join("demo.db")).unwrap();
        let (id, dav, sync) = seed(&db, now_millis()).await.unwrap();
        let alone = Seeding {
            syncing: HashMap::from([(id, sync)]),
            own_services: HashMap::new(),
        };
        let copy = CalendarCopy::new(Arc::new(alone), db.clone());
        (db, id, dav, copy, dir)
    }

    #[tokio::test]
    async fn the_calendar_account_has_a_calendar_with_this_weeks_events_and_no_mail() {
        let (db, id, dav, copy, _dir) = seeded().await;
        let account = db
            .read(move |c| accounts::account(c, id))
            .await
            .unwrap()
            .expect("the account");
        assert_eq!(
            (account.email.as_str(), account.provider),
            (NAME, Provider::CalDav)
        );
        assert!(!services(&dav).serves_mail());

        let now = now_millis();
        copy.refresh(id, now).await.unwrap();
        let calendars = db.read(move |c| store::calendars(c, id)).await.unwrap();
        assert_eq!(
            calendars
                .iter()
                .map(|c| c.name.as_str())
                .collect::<Vec<_>>(),
            ["Household"]
        );
        let titles: HashSet<String> = db
            .read(move |c| {
                store::occurrences(c, &[id], now - WEEK, now + WEEK, store::CalendarScope::All)
            })
            .await
            .unwrap()
            .into_iter()
            .map(|occurrence| occurrence.event.title.clone())
            .collect();
        for title in ["Piano lesson", "Recycling goes out", "Dinner at Marta's"] {
            assert!(
                titles.contains(title),
                "{title} is on the calendar: {titles:?}"
            );
        }
    }

    #[tokio::test]
    async fn a_refused_server_leaves_the_account_needing_to_sign_in() {
        let (db, id, dav, copy, _dir) = seeded().await;
        dav.refuse_login(true);
        // The read fails, and what it leaves behind is the point.
        let _ = copy.refresh(id, now_millis()).await;
        let state = db
            .read(move |c| accounts::account(c, id))
            .await
            .unwrap()
            .expect("the account")
            .state;
        assert_eq!(state, AccountState::NeedsReauth);
    }
}
