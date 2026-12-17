//! When the window shows the welcome in place of the mail, which an
//! environment variable the demo reads asks for.

use std::sync::Arc;

use crate::common::{BOTH, DemoVar, Running, demo_lock};

#[test]
fn the_demo_shows_the_welcome_only_when_asked_to() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        // Three sample accounts: there is mail to show.
        assert!(!running.wait(30, mail.shows_welcome()).unwrap());
        // The owner reads it only when asked.
        let first_run = DemoVar::set("MAILRS_DEMO_FIRST_RUN", "1");
        let mail = Arc::clone(&running.mail);
        let shown = running.wait(30, mail.shows_welcome()).unwrap();
        drop(first_run);
        assert!(shown);
    }
}
