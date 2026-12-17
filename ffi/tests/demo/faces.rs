//! The face Swift draws beside a row: a contact's photo first, then a
//! sender's logo, and a logo only for mail that passed DMARC while Show
//! Logos is on. It writes into the logo folder of the core it started,
//! which goes with that core's demo folder.

use std::path::PathBuf;
use std::sync::Arc;

use crate::common::{BOTH, Mode, Running, change_settings, demo_lock};
use futures::future::LocalBoxFuture;

const SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"><rect width="8" height="8" fill="#336"/></svg>"##;

/// Where the demo keeps its logos, which the test fills as a lookup would.
fn logo_dir(running: &mut Running) -> PathBuf {
    let mail = Arc::clone(&running.mail);
    running
        .wait(
            30,
            mail.on_owner(|core| -> LocalBoxFuture<'static, PathBuf> {
                let dir = mailrs_client::core::logo_dir(core.demo_folder());
                Box::pin(async move { dir })
            }),
        )
        .unwrap()
}

fn kept_logo(running: &mut Running, domain: &str) {
    let dir = logo_dir(running);
    mailrs_client::logos::Cache::new(dir)
        .put_svg(domain, Some(SVG.as_bytes()))
        .unwrap();
}

fn face(running: &mut Running, email: &str, dmarc_passed: bool) -> Option<mailrs_ffi::FaceData> {
    let mail = Arc::clone(&running.mail);
    let email = email.to_string();
    running
        .wait(30, async move { mail.face(email, dmarc_passed).await })
        .unwrap()
}

#[test]
fn faces() {
    let _demo = demo_lock();
    for mode in BOTH {
        a_contact_photo_comes_before_a_logo(mode);
        no_logo_for_a_sender_that_failed_dmarc(mode);
        logos_off_gives_no_logo(mode);
    }
}

fn a_contact_photo_comes_before_a_logo(mode: Mode) {
    let mut running = Running::open(mode);
    kept_logo(&mut running, "example.org");
    let found = face(&mut running, "Mara.Okafor@example.org", true).expect("a face");
    assert_eq!(
        found.mime, "image/png",
        "{mode:?}: the contact's photo, not the logo"
    );
    assert!(!found.bytes.is_empty());
}

fn no_logo_for_a_sender_that_failed_dmarc(mode: Mode) {
    let mut running = Running::open(mode);
    kept_logo(&mut running, "acme.example");
    assert!(
        face(&mut running, "news@acme.example", false).is_none(),
        "{mode:?}: a message that did not pass DMARC shows no logo"
    );
    let found = face(&mut running, "news@acme.example", true).expect("a logo");
    assert_eq!(found.mime, "image/svg+xml", "{mode:?}");
}

fn logos_off_gives_no_logo(mode: Mode) {
    let mut running = Running::open(mode);
    kept_logo(&mut running, "acme.example");
    change_settings(&mut running, |settings| settings.show_logos = false);
    running.mail.accounts_changed();
    assert!(
        face(&mut running, "news@acme.example", true).is_none(),
        "{mode:?}: Show Logos is off"
    );
    // A contact's photo is not a logo.
    assert!(face(&mut running, "mara.okafor@example.org", true).is_some());
}
