//! Starting with no network. One test in this file, because it sets a demo
//! variable that every core in this process would read.

mod common;

use std::sync::Arc;

use common::list::Shown;
use common::{BOTH, Running, demo_lock};
use mailrs_ffi::{AccountStateKind, EngineEvent, MailboxKey, StandardBox};

#[test]
fn an_offline_start_lists_stored_mail_then_syncs_when_the_network_returns() {
    let _demo = demo_lock();
    // SAFETY: the demo lock keeps every other test of this binary off the
    // environment.
    unsafe { std::env::set_var("MAILRS_DEMO_NETWORK", "off") };
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        let accounts = running.wait(30, mail.accounts()).expect("the accounts");
        let mut waiting: std::collections::HashSet<i64> = accounts.iter().map(|a| a.id).collect();
        let events = running.events.clone();
        let mut offline = waiting.clone();
        running.wait(30, async move {
            while !offline.is_empty() {
                let Ok(event) = events.recv().await else {
                    return;
                };
                if let EngineEvent::AccountState {
                    account,
                    state: AccountStateKind::Offline,
                } = event
                {
                    offline.remove(&account);
                }
            }
        });
        // The stored mail lists without a network.
        let mut shown = Shown::open(&running);
        shown.list.show(MailboxKey::Unified {
            standard: StandardBox::Inbox,
        });
        shown.until(&mut running, "stored mail", |s| !s.rows.is_empty());
        // The network comes back, and every account syncs at once.
        running.mail.network_changed(true);
        let events = running.events.clone();
        running.wait(10, async move {
            while !waiting.is_empty() {
                let Ok(event) = events.recv().await else {
                    return;
                };
                if let EngineEvent::AccountState {
                    account,
                    state: AccountStateKind::Ok,
                } = event
                {
                    waiting.remove(&account);
                }
            }
        });
    }
    unsafe { std::env::remove_var("MAILRS_DEMO_NETWORK") };
}
