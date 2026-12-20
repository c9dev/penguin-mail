//! The storage band over the mail list, against the demo core: its first
//! account is nearly full, the second has room, and the first look comes
//! after a second.

use std::sync::Arc;

use crate::common::{BOTH, Running, demo_lock};
use mailrs_ffi::{EngineEvent, MailboxKey, StandardBox, StorageBandData};

fn first_look(running: &mut Running) {
    let events = running.events.clone();
    let heard = running.wait(10, async move {
        while let Ok(event) = events.recv().await {
            if matches!(event, EngineEvent::StorageChanged) {
                return true;
            }
        }
        false
    });
    assert!(heard, "the first look publishes what it found");
    // Each account's answer is a look of its own.
    for _ in 0..100 {
        if !bands(running, inbox()).is_empty() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    panic!("the nearly full account never got its band");
}

/// The hourly look is far off; asking again after the settings were read
/// again is what a restart does, as far as the dismissal goes.
fn first_look_again(running: &mut Running) {
    running.wait(30, async {});
}

fn bands(running: &mut Running, shown: MailboxKey) -> Vec<StorageBandData> {
    let mail = Arc::clone(&running.mail);
    running.wait(30, async move { mail.storage_bands(shown).await.unwrap() })
}

fn inbox() -> MailboxKey {
    MailboxKey::Unified {
        standard: StandardBox::Inbox,
    }
}

#[test]
fn a_nearly_full_demo_account_shows_its_band_in_all_inboxes_only() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        first_look(&mut running);
        let all = bands(&mut running, inbox());
        assert_eq!(all.len(), 1, "{mode:?}: {all:?}");
        let band = &all[0];
        assert!(!band.full, "{mode:?}");
        assert!(
            band.line.starts_with(&band.address) && band.line.ends_with("% full"),
            "{mode:?}: {}",
            band.line
        );
        // Its own mailboxes show it; another account's, a search and the
        // Outbox do not.
        let own = MailboxKey::Standard {
            account: band.account,
            standard: StandardBox::Sent,
        };
        assert_eq!(bands(&mut running, own).len(), 1, "{mode:?}");
        let other = MailboxKey::Standard {
            account: band.account + 1,
            standard: StandardBox::Sent,
        };
        assert!(bands(&mut running, other).is_empty(), "{mode:?}");
        let search = MailboxKey::Search {
            query: "kites".into(),
            account: Some(band.account),
        };
        assert!(bands(&mut running, search).is_empty(), "{mode:?}");
        assert!(
            bands(&mut running, MailboxKey::Outbox).is_empty(),
            "{mode:?}"
        );
        running.mail.close();
    }
}

#[test]
fn reviewing_storage_takes_the_band_down_and_the_settings_keep_it_so() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        first_look(&mut running);
        let band = bands(&mut running, inbox()).remove(0);
        let mail = Arc::clone(&running.mail);
        running
            .wait(30, async move { mail.review_storage(band.account).await })
            .expect("the band was up");
        assert!(bands(&mut running, inbox()).is_empty(), "{mode:?}");
        // Rust reads the dismissal from the settings, not from a memory of
        // its own, so asking again after a new read still finds it.
        first_look_again(&mut running);
        assert!(
            bands(&mut running, inbox()).is_empty(),
            "{mode:?}: the dismissal holds at the same level"
        );
        let mail = Arc::clone(&running.mail);
        let again = running.wait(30, async move { mail.review_storage(band.account).await });
        assert!(again.is_err(), "{mode:?}: there is no band to review now");
        running.mail.close();
    }
}

#[test]
fn closing_a_band_hides_it_until_the_next_launch() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        first_look(&mut running);
        let band = bands(&mut running, inbox()).remove(0);
        running.mail.hide_storage_band(band.account);
        assert!(bands(&mut running, inbox()).is_empty(), "{mode:?}");
        assert!(
            bands(&mut running, inbox()).is_empty(),
            "{mode:?}: asking again does not bring it back"
        );
        running.mail.close();
    }
}
