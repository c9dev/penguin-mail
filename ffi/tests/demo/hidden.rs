//! Hide My Email through `PenguinMail`, against the demo core: its Gmail
//! account makes plus addresses, and no demo server makes masked ones.

use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::common::{BOTH, Running, demo_lock};
use mailrs_ffi::HiddenOutcome;

#[test]
fn the_demo_lists_and_makes_a_hidden_address() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        let first = running.wait(30, mail.hide_my_email()).unwrap();
        assert_eq!(first.about, mailrs_client::hidden::about());
        assert!(first.rows.is_empty(), "the demo starts with none");
        let gmail = first
            .accounts
            .first()
            .expect("an account takes addresses")
            .clone();
        assert!(!gmail.masked);

        let mail = Arc::clone(&running.mail);
        let made = running
            .wait(
                30,
                mail.create_hidden_address(gmail.id, "Rail pass".into(), String::new()),
            )
            .unwrap();
        let address = match made {
            HiddenOutcome::Done { address, line } => {
                assert!(line.starts_with("It is on your clipboard."), "{line}");
                address
            }
            other => panic!("the demo made no address: {other:?}"),
        };
        assert!(address.contains('+'), "a plus address: {address}");

        let mail = Arc::clone(&running.mail);
        let listed = running.wait(30, mail.hide_my_email()).unwrap();
        let row = listed.rows.first().expect("the new address is listed");
        assert_eq!(row.address, address);
        assert!(row.active);
        assert!(row.details.starts_with("Rail pass"), "{}", row.details);

        // Off sends its mail to the Trash; on brings it back.
        let mail = Arc::clone(&running.mail);
        let off = running
            .wait(30, mail.set_hidden_active(address.clone(), false))
            .unwrap();
        assert!(
            matches!(&off, HiddenOutcome::Done { line, .. } if line == "Mail to this address now goes to the Trash"),
            "{off:?}"
        );
        let mail = Arc::clone(&running.mail);
        let listed = running.wait(30, mail.hide_my_email()).unwrap();
        assert!(!listed.rows[0].active);
        assert!(
            listed.rows[0]
                .details
                .ends_with("Off: mail goes to the Trash")
        );

        let mail = Arc::clone(&running.mail);
        let gone = running
            .wait(30, mail.delete_hidden_address(address))
            .unwrap();
        assert!(matches!(gone, HiddenOutcome::Done { .. }), "{gone:?}");
        let mail = Arc::clone(&running.mail);
        assert!(
            running
                .wait(30, mail.hide_my_email())
                .unwrap()
                .rows
                .is_empty()
        );
    }
}

#[test]
fn an_address_asked_for_an_unknown_account_says_why_it_failed() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        let failed = running
            .wait(
                30,
                mail.create_hidden_address(9999, String::new(), String::new()),
            )
            .unwrap();
        match failed {
            HiddenOutcome::Failed { line } => {
                assert!(line.starts_with("Could not create the address: "), "{line}")
            }
            other => panic!("an unknown account made an address: {other:?}"),
        }
    }
}

/// An account that is still starting counts as offering everything, so
/// the two answers can differ until each account is up.
#[test]
fn only_accounts_that_hide_addresses_say_so() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let give_up = Instant::now() + Duration::from_secs(30);
        loop {
            let mail = Arc::clone(&running.mail);
            let accounts = running.wait(30, mail.accounts()).unwrap();
            let mail = Arc::clone(&running.mail);
            let listed = running.wait(30, mail.hide_my_email()).unwrap();
            let (hides, not): (Vec<_>, Vec<_>) = accounts.iter().partition(|a| a.hides_addresses);
            let listed: Vec<_> = listed.accounts.iter().map(|a| a.id).collect();
            let says: Vec<_> = hides.iter().map(|a| a.id).collect();
            if says == listed && !hides.is_empty() && !not.is_empty() {
                break;
            }
            assert!(
                Instant::now() < give_up,
                "{mode:?}: accounts {says:?} say so, and {listed:?} are listed"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}
