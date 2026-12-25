//! Calendars subscribed to by link, which belong to no account: the
//! group at the foot of the calendar list, Refresh on its rows, the reason
//! a read failed, Add Calendar's Subscribe to Calendar Link, and the empty
//! page that offers it when no account reaches a calendar.

use std::sync::Arc;

use futures::future::LocalBoxFuture;
use mailrs_ffi::{CalendarEditOutcome, CalendarRowItemKind};

use crate::calendar::{Heard, open, until, with_sidebar};
use crate::common::{BOTH, DemoVar, Running, demo_lock};

const SEEDED: &str = "Feriados em Portugal";

/// Records that the seeded subscription's last read failed, as the copy
/// does when a fetch goes wrong.
fn fail_the_read(running: &mut Running, why: &'static str) {
    let mail = Arc::clone(&running.mail);
    running
        .wait(
            30,
            mail.on_owner(move |core| -> LocalBoxFuture<'static, ()> {
                Box::pin(async move {
                    core.write(move |c| {
                        c.execute(
                            "UPDATE feeds SET error = ?1 WHERE calendar = 'feed:holidays'",
                            rusqlite::params![why],
                        )?;
                        Ok(())
                    })
                    .await
                    .unwrap();
                })
            }),
        )
        .unwrap();
}

fn seeded(heard: &Heard) -> bool {
    heard.last_sidebar().is_some_and(|s| {
        s.accounts
            .iter()
            .any(|a| a.rows.iter().any(|r| r.name == SEEDED))
    })
}

#[test]
fn a_subscription_by_link_closes_the_list_with_refresh_and_the_reason_its_read_failed() {
    let _demo = demo_lock();
    let _seed = DemoVar::set("MAILRS_DEMO_SUBSCRIPTION", "1");
    for mode in BOTH {
        let mut running = Running::open(mode);
        fail_the_read(&mut running, "The server said 404");
        let heard = Arc::new(Heard::default());
        let _calendar = open(&mut running, &heard);
        until("the subscription", &heard, seeded);
        let side = heard.last_sidebar().unwrap();
        let group = side.accounts.last().unwrap();
        assert_eq!(
            group.title, "Subscriptions",
            "{mode:?}: the group closes the list"
        );
        assert!(group.heading, "{mode:?}");
        assert!(
            !group.calendar_only,
            "{mode:?}: no account to sign in to or remove"
        );
        let row = group.rows.iter().find(|r| r.name == SEEDED).unwrap();
        assert_eq!(
            row.problem.as_deref(),
            Some("The server said 404"),
            "{mode:?}"
        );
        assert_eq!(
            row.detail, "Subscription. You can only read this calendar. The server said 404",
            "{mode:?}"
        );
        let refresh = row
            .menu
            .iter()
            .find(|i| i.kind == CalendarRowItemKind::Refresh)
            .expect("Refresh");
        assert_eq!(refresh.title, "Refresh");
        assert!(
            side.accounts
                .iter()
                .filter(|a| a.title != "Subscriptions")
                .all(|a| a.title == a.address),
            "{mode:?}: accounts keep their address"
        );
        running.mail.close();
    }
}

#[test]
fn add_calendar_offers_a_link_without_an_account_and_refuses_one_that_is_not() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let calendar = open(&mut running, &heard);
        until("the sidebar", &heard, with_sidebar);
        let side = heard.last_sidebar().unwrap();
        assert_eq!(side.link_title, "Subscribe to Calendar Link…", "{mode:?}");
        assert_eq!(
            side.link_heading.as_deref(),
            Some("Without an Account"),
            "{mode:?}: the demo's accounts have items of their own"
        );
        let sheet = running
            .wait(30, calendar.link_page())
            .unwrap()
            .expect("the sheet");
        assert_eq!(sheet.heading, "Subscribe to Calendar Link");
        assert!(sheet.body.unwrap().contains("No sign-in is needed"));
        assert!(
            running
                .mail
                .can_subscribe("webcal://example.com/team.ics".into())
        );
        assert!(!running.mail.can_subscribe("team calendar".into()));
        let done = running
            .wait(
                30,
                calendar.subscribe_to_link("team calendar".into(), String::new()),
            )
            .unwrap();
        assert!(
            matches!(&done, CalendarEditOutcome::Failed { line } if line.starts_with("Could not subscribe:")),
            "{mode:?}: {done:?}"
        );
        running.mail.close();
    }
}

fn empty_page(heard: &Heard) -> Option<mailrs_ffi::CalendarEmptyData> {
    heard.bars.lock().unwrap().last().and_then(|bar| bar.empty.clone())
}

#[test]
fn with_no_account_left_the_page_offers_a_link_and_a_calendar_account() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let _calendar = open(&mut running, &heard);
        until("the sidebar", &heard, with_sidebar);
        until("the bar", &heard, |h| !h.bars.lock().unwrap().is_empty());
        assert_eq!(empty_page(&heard), None, "{mode:?}: the demo reaches calendars");
        let accounts: Vec<i64> = heard
            .last_sidebar()
            .unwrap()
            .accounts
            .iter()
            .map(|a| a.account)
            .collect();
        for account in accounts {
            let mail = Arc::clone(&running.mail);
            running.wait(60, mail.remove_account(account, true)).unwrap();
        }
        until("the empty page", &heard, |h| empty_page(h).is_some());
        let page = empty_page(&heard).unwrap();
        assert_eq!(page.title, "No Calendars Yet", "{mode:?}");
        assert!(page.connect.is_empty() && page.link_suggested, "{mode:?}");
        assert_eq!(page.link, "Subscribe to Calendar Link…");
        assert_eq!(page.add, "Add Calendar");
        running.mail.close();
    }
}
