//! The About page through `PenguinMail`, against the demo core.

use std::sync::Arc;

use mailrs_ffi::HolidayKind;

use crate::common::{BOTH, DemoVar, Running, demo_lock};

#[test]
fn the_about_page_names_the_mac_and_has_the_five_links() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        let about = running.wait(30, mail.about()).unwrap();
        assert!(about.version.starts_with("Version "), "{mode:?}");
        assert_eq!(about.developer, "Pivotd");
        assert!(
            about.summary.starts_with("Mail and calendar for macOS."),
            "{}",
            about.summary
        );
        let titles: Vec<&str> = about.links.iter().map(|l| l.title.as_str()).collect();
        assert_eq!(
            titles,
            [
                "What's New",
                "Website",
                "Donate",
                "Report a Problem",
                "License"
            ]
        );
        running.mail.close();
    }
}

#[test]
fn the_demos_pop3_account_makes_about_name_the_file_to_back_up() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        let about = running.wait(30, mail.about()).unwrap();
        let store = about.store.expect("a POP3 account keeps its mail here");
        assert!(store.ends_with("mailrs.db"), "{store}");
        assert!(
            about
                .kept_here
                .iter()
                .all(|l| l.contains("kept only on this computer")),
            "{:?}",
            about.kept_here
        );
        assert!(!about.kept_here.is_empty(), "{mode:?}");
        running.mail.close();
    }
}

#[test]
fn about_wears_the_hat_of_the_season_and_none_outside_it() {
    let _demo = demo_lock();
    for (day, hat) in [
        ("2027-02-14", Some(HolidayKind::Valentines)),
        ("2026-07-01", None),
    ] {
        let _today = DemoVar::set("PENGUIN_MAIL_TODAY", day);
        let mut running = Running::open(BOTH[0]);
        let mail = Arc::clone(&running.mail);
        let about = running.wait(30, mail.about()).unwrap();
        assert_eq!(about.season, hat, "{day}");
        running.mail.close();
    }
}
