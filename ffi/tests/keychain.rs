//! What the sidebar says when the keychain does not give a secret. One
//! test in this file, because it sets demo variables that every core in
//! this process would read.

mod common;

use std::sync::Arc;

use common::{BOTH, Running, demo_lock};
use mailrs_ffi::{AccountStateKind, EngineEvent, StatusKindData};

#[test]
fn a_keychain_that_never_answers_says_so_and_retries() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        let accounts = running.wait(30, mail.accounts()).expect("the accounts");
        let stuck = accounts.first().expect("a demo account").id;
        // The demo reads the variable when an account starts, so an
        // account restarted by a settings change would read it too. This
        // core already started everything; the next core reads it.
        running.mail.close();
        // SAFETY: the demo lock keeps every other test of this binary
        // off the environment.
        unsafe { std::env::set_var("MAILRS_DEMO_STUCK_KEYRING", stuck.to_string()) };
        let mut running = Running::open(mode);
        let events = running.events.clone();
        running.wait(30, async move {
            while let Ok(event) = events.recv().await {
                if matches!(
                    event,
                    EngineEvent::AccountState {
                        account,
                        state: AccountStateKind::WaitingForKeyring,
                    } if account == stuck
                ) {
                    return;
                }
            }
        });
        let mail = Arc::clone(&running.mail);
        let accounts = running.wait(30, mail.accounts()).expect("the accounts");
        let row = accounts.iter().find(|row| row.id == stuck).unwrap();
        let status = row.status.as_ref().expect("a line for a stuck keychain");
        assert_eq!(status.kind, StatusKindData::Keyring);
        assert_eq!(status.line, "The keyring is not responding; retrying");
        unsafe { std::env::remove_var("MAILRS_DEMO_STUCK_KEYRING") };
    }
}
