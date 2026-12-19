//! Contacts through `PenguinMail`, against the demo core.

use std::sync::Arc;

use crate::common::{BOTH, Running, change_settings, demo_lock, within};
use mailrs_ffi::EngineEvent;

/// Switches contacts on for every demo account, as the Accounts pane does.
fn contacts_on(running: &mut Running) {
    let mail = Arc::clone(&running.mail);
    let accounts = running.wait(30, mail.accounts()).unwrap();
    change_settings(running, move |settings| {
        for account in &accounts {
            settings.contact_accounts.push(account.email.to_lowercase());
        }
    });
    running.mail.accounts_changed();
}

/// Waits up to `secs` for the next `ContactsChanged`.
fn changed_within(running: &mut Running, secs: u64) -> bool {
    let events = running.events.clone();
    futures::executor::block_on(within(secs, async move {
        while let Ok(event) = events.recv().await {
            if matches!(event, EngineEvent::ContactsChanged) {
                return true;
            }
        }
        false
    }))
    .unwrap_or(false)
}

#[test]
fn an_owner_with_no_contacts_on_reads_nothing_at_start() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        running.wait(30, mail.accounts()).unwrap();
        assert!(
            !changed_within(&mut running, 3),
            "{mode:?}: nothing was read"
        );
        running.mail.close();
    }
}

#[test]
fn a_read_that_works_says_so() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        contacts_on(&mut running);
        let mail = Arc::clone(&running.mail);
        running.wait(60, mail.refresh_contacts(false));
        assert!(
            changed_within(&mut running, 10),
            "{mode:?}: a read says the books changed"
        );
        running.mail.close();
    }
}

#[test]
fn refresh_contacts_with_ask_reads_again() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        contacts_on(&mut running);
        let mail = Arc::clone(&running.mail);
        running.wait(60, mail.refresh_contacts(false));
        assert!(changed_within(&mut running, 10), "{mode:?}");
        let mail = Arc::clone(&running.mail);
        running.wait(60, mail.refresh_contacts(true));
        assert!(changed_within(&mut running, 10), "{mode:?}: asked again");
        running.mail.close();
    }
}

#[test]
fn the_old_single_switch_folds_into_each_account() {
    use mailrs_client::settings::Settings;
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        let accounts = running.wait(30, mail.accounts()).unwrap();
        change_settings(&mut running, |settings| settings.contacts = true);
        running.mail.accounts_changed();
        let mail = Arc::clone(&running.mail);
        running.wait(60, mail.refresh_contacts(false));
        let path = crate::common::settings_path(&mut running);
        // The owner saves on a thread of its own.
        let mut settings = Settings::load(&path);
        for _ in 0..50 {
            if !settings.contacts {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
            settings = Settings::load(&path);
        }
        assert!(!settings.contacts, "{mode:?}: the old switch is spent");
        for account in &accounts {
            assert!(
                settings.reads_contacts(&account.email),
                "{mode:?}: {} reads contacts",
                account.email
            );
        }
        running.mail.close();
    }
}
