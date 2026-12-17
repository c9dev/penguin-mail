//! Add Account's pages and sign-ins through `PenguinMail`, against the
//! demo core.

mod common;

use std::sync::{Arc, Mutex};

use common::{BOTH, Running, demo_lock};
use mailrs_ffi::{
    CertificateReview, LookedUp, SetupHandle, SetupSink, SignInForm, SignedIn, TileKind,
};

/// Remembers the certificate questions a sheet asked.
#[derive(Default)]
struct Asked(Mutex<Vec<u64>>);

impl SetupSink for Asked {
    fn certificate(&self, ask: u64, _: CertificateReview) {
        self.0.lock().unwrap().push(ask);
    }
}

fn open(running: &Running) -> Arc<SetupHandle> {
    Arc::clone(&running.mail).open_setup(Arc::new(Asked::default()))
}

fn form(secret: &str) -> SignInForm {
    SignInForm {
        secret: secret.into(),
        smtp_secret: String::new(),
        dav_secret: String::new(),
        name: String::new(),
        token: false,
        confirmed: true,
    }
}

#[test]
fn the_welcome_lists_the_tiles_and_the_rows() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        let page = running.wait(30, mail.welcome()).expect("the welcome");
        assert_eq!(page.title, "Add your first account");
        assert!(page.tiles.iter().any(|tile| tile.kind == TileKind::Google));
        assert_eq!(page.by_hand.len(), 3);
        let mail = Arc::clone(&running.mail);
        let pick = running
            .wait(30, mail.pick_provider())
            .expect("the pick page");
        assert_eq!(pick.title, "Add an account");
        assert_eq!(pick.tiles, page.tiles);
    }
}

#[test]
fn a_typing_slip_is_offered_a_suggestion() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let setup = open(&running);
        let found = running
            .wait(30, setup.look("dana@gmial.com".into()))
            .expect("an answer");
        assert_eq!(
            found,
            LookedUp::Suggest {
                better: "dana@gmail.com".into()
            }
        );
        // An address that is not one says so.
        let found = running
            .wait(30, setup.look("dana".into()))
            .expect("an answer");
        assert!(matches!(found, LookedUp::Say { line } if !line.is_empty()));
    }
}

#[test]
fn the_demo_refuses_a_real_sign_in_with_a_failure_card() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let setup = open(&running);
        let found = running
            .wait(60, setup.look("dana@icloud.com".into()))
            .expect("an answer");
        let LookedUp::Password { page } = found else {
            panic!("iCloud's servers are in the list: {found:?}");
        };
        assert_eq!(page.title, "icloud.com uses iCloud");
        assert_eq!(page.field_title, "App Password");
        assert_eq!(page.servers.len(), 2);
        assert!(!running.wait(30, setup.ready(form(""))).unwrap());
        assert!(running.wait(30, setup.ready(form("abcd-efgh"))).unwrap());
        let signed = running
            .wait(60, setup.sign_in(form("abcd-efgh")))
            .expect("an answer");
        let SignedIn::Failed { card } = signed else {
            panic!("the demo adds no account: {signed:?}");
        };
        assert!(
            card.line.contains("Demo mode cannot add real accounts") || !card.title.is_empty(),
            "{card:?}"
        );
    }
}

#[test]
fn closing_the_setup_leaves_the_owner_answering() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let setup = open(&running);
        let late = running.call({
            let setup = Arc::clone(&setup);
            async move { setup.look("dana@icloud.com".into()).await }
        });
        drop(setup);
        // The sheet is gone; the answer, if any, goes nowhere, and the
        // owner still serves everyone else.
        let mail = Arc::clone(&running.mail);
        assert!(!running.wait(60, mail.accounts()).unwrap().is_empty());
        let _ = running.wait(60, async move { late.recv().await });
    }
}
