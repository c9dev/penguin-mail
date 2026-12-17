//! When the window shows the welcome in place of the mail. This file has
//! a binary of its own because it sets an environment variable the demo
//! reads.

mod common;

use std::sync::Arc;

use common::{BOTH, Running, demo_lock};

#[test]
fn the_demo_shows_the_welcome_only_when_asked_to() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        // Three sample accounts: there is mail to show.
        assert!(!running.wait(30, mail.shows_welcome()).unwrap());
        // SAFETY: this binary's one test, under the demo lock, and no
        // other thread reads the environment meanwhile but the owner,
        // which reads it only when asked.
        unsafe { std::env::set_var("MAILRS_DEMO_FIRST_RUN", "1") };
        let mail = Arc::clone(&running.mail);
        let shown = running.wait(30, mail.shows_welcome()).unwrap();
        unsafe { std::env::remove_var("MAILRS_DEMO_FIRST_RUN") };
        assert!(shown);
    }
}
