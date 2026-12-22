//! The follow-up banner over All Inboxes, against the demo core, where
//! three sent conversations wait on a reply.

use std::sync::Arc;

use mailrs_ffi::{MailboxKey, StandardBox};

use crate::common::{BOTH, Running, change_settings, demo_lock};

fn banner(running: &mut Running, shown: MailboxKey) -> Option<String> {
    let mail = Arc::clone(&running.mail);
    running.wait(30, mail.follow_up_banner(shown)).unwrap()
}

fn inbox() -> MailboxKey {
    MailboxKey::Unified {
        standard: StandardBox::Inbox,
    }
}

/// The banner once the demo's sent mail is counted, which the first
/// listing may still be doing.
fn first_banner(running: &mut Running) -> String {
    for _ in 0..100 {
        if let Some(line) = banner(running, inbox()) {
            return line;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    panic!("All Inboxes never got its follow-up banner");
}

#[test]
fn the_banner_shows_over_all_inboxes_until_it_is_hidden() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        assert_eq!(
            first_banner(&mut running),
            "3 sent messages have had no reply",
            "{mode:?}"
        );
        let sent = MailboxKey::Unified {
            standard: StandardBox::Sent,
        };
        assert_eq!(
            banner(&mut running, sent),
            None,
            "{mode:?}: only over All Inboxes"
        );
        assert_eq!(
            banner(&mut running, MailboxKey::FollowUp),
            None,
            "{mode:?}: not over Follow Up itself"
        );
        running.mail.hide_follow_up_banner();
        assert_eq!(
            banner(&mut running, inbox()),
            None,
            "{mode:?}: hidden for this run"
        );
    }
}

#[test]
fn no_banner_while_follow_up_is_off() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        first_banner(&mut running);
        change_settings(&mut running, |s| s.suggest_follow_ups = false);
        running.mail.accounts_changed();
        assert_eq!(banner(&mut running, inbox()), None, "{mode:?}");
    }
}
