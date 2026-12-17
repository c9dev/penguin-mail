//! Settings changes through `PenguinMail`, against the demo core.

mod common;

use std::sync::Arc;

use common::{BOTH, Running, demo_lock};
use mailrs_ffi::{EffectKind, EngineEvent, SchemeKind, TestChange};

/// Reads events until `want` says one is it, or the wait ends.
fn heard(running: &mut Running, want: impl Fn(&EngineEvent) -> bool) -> Option<EngineEvent> {
    let events = running.events.clone();
    running.wait(30, async move {
        while let Ok(event) = events.recv().await {
            if want(&event) {
                return Some(event);
            }
        }
        None
    })
}

#[test]
fn a_change_says_its_effects_to_the_listener() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        running
            .wait(30, mail.change_for_test(TestChange::Style(SchemeKind::Dark)))
            .unwrap();
        let event = heard(&mut running, |e| matches!(e, EngineEvent::SettingsChanged { .. }))
            .expect("the style change was announced");
        assert_eq!(
            event,
            EngineEvent::SettingsChanged {
                effects: vec![EffectKind::Theme]
            }
        );
        running.mail.close();
    }
}

#[test]
fn the_appearance_follows_the_style() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        assert_eq!(running.wait(30, mail.appearance()).unwrap().scheme, SchemeKind::System);
        let mail = Arc::clone(&running.mail);
        running
            .wait(30, mail.change_for_test(TestChange::Style(SchemeKind::Dark)))
            .unwrap();
        let mail = Arc::clone(&running.mail);
        assert_eq!(running.wait(30, mail.appearance()).unwrap().scheme, SchemeKind::Dark);
        running.mail.close();
    }
}

#[test]
fn moving_an_account_says_accounts_changed_and_reorders_them() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        let before = running.wait(30, mail.accounts()).unwrap();
        let emails: Vec<String> = before.iter().map(|a| a.email.clone()).collect();
        assert!(emails.len() >= 2);
        let mail = Arc::clone(&running.mail);
        running
            .wait(
                30,
                mail.change_for_test(TestChange::MoveAccount {
                    emails: emails.clone(),
                    email: emails[0].clone(),
                    step: 1,
                }),
            )
            .unwrap();
        heard(&mut running, |e| matches!(e, EngineEvent::AccountsChanged))
            .expect("the move was announced");
        let mail = Arc::clone(&running.mail);
        let after = running.wait(30, mail.accounts()).unwrap();
        assert_eq!(after[1].email, emails[0]);
        assert_eq!(after[0].email, emails[1]);
        running.mail.close();
    }
}

#[test]
fn a_change_that_changes_nothing_is_not_announced() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        // System is what a fresh copy has.
        running
            .wait(30, mail.change_for_test(TestChange::Style(SchemeKind::System)))
            .unwrap();
        while let Ok(event) = running.events.try_recv() {
            assert!(
                !matches!(event, EngineEvent::SettingsChanged { .. }),
                "{event:?}"
            );
        }
        running.mail.close();
    }
}
