//! The calendar copy kept fresh by the owner, through `PenguinMail`,
//! against the demo core.

use std::sync::Arc;

use crate::common::{BOTH, DemoVar, Running, demo_lock};

#[test]
fn a_tick_with_a_network_reads_the_copy() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        let read = running.wait(30, mail.calendar_tick_for_tests());
        assert!(read, "{mode:?}: the demo's calendars were read");
    }
}

#[test]
fn a_tick_without_a_network_reads_nothing() {
    let _demo = demo_lock();
    let _offline = DemoVar::set("MAILRS_DEMO_NETWORK", "off");
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        let read = running.wait(30, mail.calendar_tick_for_tests());
        assert!(!read, "{mode:?}: nothing is read offline");
    }
}
