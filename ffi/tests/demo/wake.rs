//! Resetting the accounts' connections after a network change or a wake:
//! a burst of signals makes one reset.

use std::sync::Arc;
use std::time::Duration;

use crate::common::{BOTH, Running, demo_lock};

fn resets(running: &mut Running) -> u32 {
    let mail = Arc::clone(&running.mail);
    running.wait(30, async move {
        mail.connection_resets_for_tests().await.unwrap()
    })
}

/// Lets `ms` go by on the owner and on the test.
fn pass(running: &mut Running, ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
    running.wait(30, async {});
}

#[test]
fn a_burst_of_network_changes_and_wakes_resets_once() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        running.mail.settle_for_tests(150);
        // The first answer is where things stand; the rest are changes.
        for _ in 0..4 {
            running.mail.network_changed(true);
        }
        running.mail.connections_stirred();
        running.mail.connections_stirred();
        assert_eq!(
            resets(&mut running),
            0,
            "{mode:?}: nothing before it settles"
        );
        pass(&mut running, 600);
        assert_eq!(resets(&mut running), 1, "{mode:?}: one reset for the burst");
    }
}

#[test]
fn the_first_network_answer_resets_nothing() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        running.mail.settle_for_tests(100);
        // The system's first answer says where things stand at launch; it is
        // not a change.
        running.mail.network_changed(true);
        pass(&mut running, 500);
        assert_eq!(resets(&mut running), 0, "{mode:?}");
    }
}

#[test]
fn the_next_burst_resets_again() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        running.mail.settle_for_tests(100);
        running.mail.network_changed(true);
        running.mail.connections_stirred();
        pass(&mut running, 500);
        assert_eq!(resets(&mut running), 1, "{mode:?}");
        running.mail.network_changed(false);
        pass(&mut running, 500);
        assert_eq!(
            resets(&mut running),
            2,
            "{mode:?}: going offline is a change too"
        );
    }
}
