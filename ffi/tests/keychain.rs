//! What the sidebar says when the keychain does not give a secret. One
//! test in this file, because it sets demo variables that every core in
//! this process would read.

mod common;

use std::sync::Arc;

use common::{BOTH, Running, demo_lock};
use mailrs_ffi::{AccountStateKind, EngineEvent, FixKind, StatusKindData};

#[test]
fn a_keychain_that_never_answers_or_says_no_is_said_so() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut first = Running::open(mode);
        let mail = Arc::clone(&first.mail);
        let accounts = first.wait(30, mail.accounts()).expect("the accounts");
        let (stuck, refused) = (accounts[0].id, accounts[1].id);
        first.mail.close();
        // The demo reads these when an account starts, so the next core
        // reads them.
        // SAFETY: the demo lock keeps every other test of this binary
        // off the environment.
        unsafe {
            std::env::set_var("MAILRS_DEMO_STUCK_KEYRING", stuck.to_string());
            std::env::set_var("MAILRS_DEMO_REFUSED_KEYRING", refused.to_string());
        }
        let mut running = Running::open(mode);
        let events = running.events.clone();
        running.wait(30, async move {
            let (mut waiting, mut asked) = (false, false);
            while let Ok(event) = events.recv().await {
                match event {
                    EngineEvent::AccountState {
                        account,
                        state: AccountStateKind::WaitingForKeyring,
                    } if account == stuck => waiting = true,
                    EngineEvent::AccountState {
                        account,
                        state: AccountStateKind::NeedsReauth,
                    } if account == refused => asked = true,
                    _ => {}
                }
                if waiting && asked {
                    return;
                }
            }
        });
        let mail = Arc::clone(&running.mail);
        let accounts = running.wait(30, mail.accounts()).expect("the accounts");
        let line = |id| {
            let row = accounts.iter().find(|row| row.id == id).unwrap();
            row.status
                .clone()
                .expect("a line for an account in trouble")
        };
        assert_eq!(line(stuck).kind, StatusKindData::Keyring);
        assert_eq!(line(stuck).line, "The keyring is not responding; retrying");
        assert_eq!(line(refused).kind, StatusKindData::Warning);
        assert_eq!(line(refused).line, "Sign in again to keep syncing");
        let mail = Arc::clone(&running.mail);
        let banners = running.wait(30, mail.banners()).expect("the banners");
        let banner = banners
            .iter()
            .find(|banner| banner.account == refused)
            .expect("a banner for the refused account");
        assert_eq!(banner.fix, FixKind::SignInAgain);
        assert!(
            !banners.iter().any(|banner| banner.account == stuck),
            "an account waiting on the keyring is not asked to sign in"
        );
        unsafe {
            std::env::remove_var("MAILRS_DEMO_STUCK_KEYRING");
            std::env::remove_var("MAILRS_DEMO_REFUSED_KEYRING");
        }
    }
}
