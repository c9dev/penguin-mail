//! Space on the Server through `PenguinMail`, against the demo core, whose
//! first look comes after a second.

use std::sync::Arc;

use crate::common::{BOTH, Running, demo_lock};
use mailrs_ffi::EngineEvent;

#[test]
fn the_demo_reports_its_space_after_the_first_look() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        let accounts = running.wait(30, mail.accounts()).unwrap();
        let events = running.events.clone();
        let heard = running.wait(10, async move {
            while let Ok(event) = events.recv().await {
                if matches!(event, EngineEvent::StorageChanged) {
                    return true;
                }
            }
            false
        });
        assert!(heard, "the first look publishes what it found");
        let mut gauges = Vec::new();
        for account in &accounts {
            let mail = Arc::clone(&running.mail);
            gauges.push(running.wait(30, mail.space(account.id)).unwrap());
        }
        assert!(
            gauges
                .iter()
                .any(|g| g.fraction.is_some() && g.end.is_some()),
            "an account has a gauge: {gauges:?}"
        );
        assert!(gauges.iter().all(|g| !g.line.is_empty()));
        running.mail.close();
    }
}

#[test]
fn an_account_that_is_not_there_has_no_space() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        assert!(running.wait(30, mail.space(9_999)).is_err());
        running.mail.close();
    }
}
