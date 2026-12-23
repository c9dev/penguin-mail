//! Add Account on a JMAP server and the POP3 offer, through
//! `SetupHandle`, against the demo core.

use std::sync::Arc;

use crate::common::{BOTH, Running, demo_lock};
use mailrs_ffi::{
    BrowserResult, CertificateReview, LookedUp, PasswordPageData, ProtocolKind, SetupHandle,
    SetupHold, SetupSink, SignInForm, SignedIn,
};

struct Deaf;

impl SetupSink for Deaf {
    fn certificate(&self, _: u64, _: CertificateReview) {}

    fn open_url(&self, _: String) {}
}

fn open(running: &Running) -> Arc<SetupHandle> {
    Arc::clone(&running.mail).open_setup(Arc::new(Deaf))
}

fn form(page: u64, name: &str) -> SignInForm {
    SignInForm {
        page,
        secret: String::new(),
        smtp_secret: String::new(),
        dav_secret: String::new(),
        name: name.into(),
        token: false,
        confirmed: false,
    }
}

/// The password page the demo finds for `address`.
fn page_for(running: &mut Running, setup: &SetupHandle, address: &str) -> PasswordPageData {
    let found = running
        .wait(60, setup.look(address.into()))
        .expect("an answer");
    let LookedUp::Password { page } = found else {
        panic!("{address} has servers in the list: {found:?}");
    };
    page
}

#[test]
fn fastmail_signs_in_with_a_token_and_offers_imap_instead() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let setup = open(&running);
        let page = page_for(&mut running, &setup, "dana@fastmail.com");
        assert_eq!(page.servers.len(), 1, "one session row: {page:?}");
        // Fastmail takes nothing but a token, so the page shows no
        // switch and its field is a token the sign-in sends as one.
        assert!(!page.offers_token);
        assert!(page.token);
        assert_eq!(page.field_title, "API Token");
        assert!(page.asks_dav_password, "a token does not reach the calendar");
        let imap = page.imap_instead.expect("discovery found IMAP too");
        assert_eq!(imap.title, "Use IMAP Instead");
        assert_eq!(imap.line, "Sign in with an app password over IMAP and SMTP");
        // The demo asks no server whether it takes the browser sign-in.
        assert_eq!(running.wait(30, setup.jmap_browser_offer()).unwrap(), None);
        assert!(running.wait(30, setup.jmap_browser_ready(false)).unwrap());
        assert_eq!(
            running.wait(30, setup.pop3_settings()).unwrap(),
            None,
            "a JMAP session offers no POP3"
        );
    }
}

#[test]
fn imap_instead_shows_the_imap_servers_and_their_pop3_offer() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let setup = open(&running);
        let _ = page_for(&mut running, &setup, "dana@fastmail.com");
        let imap = running
            .wait(30, setup.use_imap_instead())
            .unwrap()
            .expect("the IMAP servers");
        assert_eq!(imap.field_title, "App Password");
        assert!(!imap.token);
        assert_eq!(imap.servers.len(), 2);
        assert_eq!(imap.pop3_line.as_deref(), Some("Fastmail also offers POP3"));
        assert_eq!(imap.imap_instead, None);
        assert_eq!(
            running.wait(30, setup.jmap_page(true)).unwrap(),
            None,
            "the sheet holds IMAP now"
        );
        let pop3 = running
            .wait(30, setup.pop3_settings())
            .unwrap()
            .expect("Server Settings with POP3");
        assert_eq!(pop3.protocol, ProtocolKind::Pop3);
        assert_eq!((pop3.incoming.host.as_str(), pop3.incoming.port), ("pop.fastmail.com", 995));
        // Server Settings for the page itself still say IMAP.
        let held = running.wait(30, setup.server_settings()).unwrap().unwrap();
        assert_eq!(held.protocol, ProtocolKind::Imap);
    }
}

#[test]
fn back_to_a_page_holds_its_servers_again() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let setup = open(&running);
        let session = page_for(&mut running, &setup, "dana@fastmail.com");
        let imap = running.wait(30, setup.use_imap_instead()).unwrap().unwrap();
        assert_ne!(session.page, imap.page);
        let token = SignInForm {
            secret: "fmu1-token".into(),
            token: true,
            confirmed: true,
            ..form(session.page, "")
        };
        // A token typed on the session's page goes nowhere while the IMAP
        // servers are held: it would reach them as a password.
        assert!(!running.wait(30, setup.ready(token.clone())).unwrap());
        assert_eq!(
            running.wait(60, setup.sign_in(token.clone())).unwrap(),
            SignedIn::Nothing
        );
        assert!(running.wait(30, setup.hold_page(session.page)).unwrap());
        let held = running.wait(30, setup.server_settings()).unwrap().unwrap();
        assert_eq!(held.protocol, ProtocolKind::Jmap);
        assert!(running.wait(30, setup.ready(token)).unwrap());
        assert!(!running.wait(30, setup.hold_page(999)).unwrap());
    }
}

#[test]
fn the_jmap_browser_wait_is_ten_minutes_and_the_demo_refuses_it() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let setup = open(&running);
        assert_eq!(running.wait(30, setup.jmap_browser_page()).unwrap(), None);
        let session = page_for(&mut running, &setup, "dana@fastmail.com");
        let page = running
            .wait(30, setup.jmap_browser_page())
            .unwrap()
            .expect("the waiting page");
        assert_eq!(page.title, "Sign in with Fastmail in your browser");
        assert_eq!(page.note, "Penguin Mail stops waiting after ten minutes.");
        assert_eq!(page.wait_seconds, 600);
        assert_eq!(page.steps.len(), 2);
        assert_eq!(page.stamp.letter, "F");
        let ended = running
            .wait(60, setup.sign_in_jmap_browser(form(session.page, "Dana Reyes")))
            .unwrap();
        let BrowserResult::Failed { card } = ended else {
            panic!("the demo adds no account: {ended:?}");
        };
        assert!(card.body.contains("Demo mode cannot add real accounts"), "{card:?}");
    }
}

/// Holds a browser run's end until the test lets it go.
struct HoldBrowser {
    reached: async_channel::Sender<()>,
    release: async_channel::Receiver<()>,
}

impl SetupHold for HoldBrowser {
    fn looked_up(&self) -> Option<futures::future::BoxFuture<'static, ()>> {
        None
    }

    fn browser_ended(&self) -> Option<futures::future::BoxFuture<'static, ()>> {
        let reached = self.reached.clone();
        let release = self.release.clone();
        Some(Box::pin(async move {
            let _ = reached.send(()).await;
            let _ = release.recv().await;
        }))
    }
}

#[test]
fn closing_the_setup_drops_a_jmap_browser_answer() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let (reached, reaching) = async_channel::bounded(1);
        let (let_go, release) = async_channel::bounded(1);
        let setup = Arc::clone(&running.mail)
            .open_setup_holding(Arc::new(Deaf), Arc::new(HoldBrowser { reached, release }));
        let session = page_for(&mut running, &setup, "dana@fastmail.com");
        let late = running.call({
            let setup = Arc::clone(&setup);
            async move { setup.sign_in_jmap_browser(form(session.page, "")).await }
        });
        running.wait(30, async { reaching.recv().await }).unwrap();
        setup.close();
        // A call to the owner's thread after the close lands behind it.
        let mail = Arc::clone(&running.mail);
        let _ = running.wait(30, mail.accounts()).unwrap();
        running.wait(30, async { let_go.send(()).await }).unwrap();
        let answer = running.wait(30, async { late.recv().await }).unwrap();
        // The failure goes unsaid on a sheet that is gone.
        assert_eq!(answer.unwrap(), BrowserResult::Nothing);
    }
}
