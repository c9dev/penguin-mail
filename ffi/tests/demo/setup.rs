//! Add Account's pages and sign-ins through `PenguinMail`, against the
//! demo core.

use std::sync::{Arc, Mutex};

use crate::common::{BOTH, Running, demo_lock};
use mailrs_ffi::{
    AddedElsewhere, AgainRoute, AppPasswordResult, BrowserKind, BrowserResult, BrowserRoute,
    CertificateReview, EnteredServers, LookedUp, OwnKeyResult, OwnStepKind, ProtocolKind,
    RouteKind, RouteNextKind, SecurityKind, ServerChange, ServerFields, SetupHandle, SetupHold,
    SetupSink, SignInForm, SignedIn, TileKind,
};

/// Remembers the certificate questions a sheet asked.
#[derive(Default)]
struct Asked(Mutex<Vec<u64>>);

impl SetupSink for Asked {
    fn certificate(&self, ask: u64, _: CertificateReview) {
        self.0.lock().unwrap().push(ask);
    }

    fn open_url(&self, _: String) {}
}

fn open(running: &Running) -> Arc<SetupHandle> {
    Arc::clone(&running.mail).open_setup(Arc::new(Asked::default()))
}

fn form(page: u64, secret: &str) -> SignInForm {
    SignInForm {
        page,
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
                better: "dana@gmail.com".into(),
                line: "Did you mean dana@gmail.com?".into()
            }
        );
        assert_eq!(
            running
                .wait(30, setup.lookup_title("dana@gmial.com".into()))
                .unwrap()
                .as_deref(),
            Some("Looking up gmial.com")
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
        assert!(!running.wait(30, setup.ready(form(page.page, ""))).unwrap());
        assert!(
            running
                .wait(30, setup.ready(form(page.page, "abcd-efgh")))
                .unwrap()
        );
        assert!(
            !running
                .wait(30, setup.ready(form(page.page + 1, "abcd-efgh")))
                .unwrap(),
            "a form from another page goes nowhere"
        );
        let signed = running
            .wait(60, setup.sign_in(form(page.page, "abcd-efgh")))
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

fn fields(host: &str, port: u16) -> ServerFields {
    ServerFields {
        host: host.into(),
        port,
        security: SecurityKind::Tls,
        user: String::new(),
    }
}

#[test]
fn server_settings_start_from_a_guess_for_the_address() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let setup = open(&running);
        assert_eq!(running.wait(30, setup.server_settings()).unwrap(), None);
        // A typing slip stops at its suggestion, but the address it was
        // typed for is what Server Settings guesses for.
        let _ = running.wait(60, setup.look("dana@nowhere-at-all.example".into()));
        let form = running
            .wait(30, setup.server_settings())
            .unwrap()
            .expect("an address was typed");
        assert_eq!(form.protocol, ProtocolKind::Imap);
        assert_eq!(form.incoming.host, "imap.nowhere-at-all.example");
        assert_eq!(form.incoming.port, 993);
        assert_eq!(form.outgoing.port, 465);
    }
}

#[test]
fn switching_to_pop3_moves_the_port() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let setup = open(&running);
        let _ = running.wait(60, setup.look("dana@nowhere-at-all.example".into()));
        let form = running.wait(30, setup.server_settings()).unwrap().unwrap();
        let pop3 = running
            .wait(
                30,
                setup.server_changed(
                    form.clone(),
                    ServerChange::Protocol {
                        now: ProtocolKind::Pop3,
                    },
                ),
            )
            .unwrap();
        assert_eq!(pop3.protocol, ProtocolKind::Pop3);
        assert_eq!(pop3.incoming.port, 995);
        // A port the person typed stays where it is.
        let mut custom = form;
        custom.incoming.port = 1234;
        let pop3 = running
            .wait(
                30,
                setup.server_changed(
                    custom,
                    ServerChange::Protocol {
                        now: ProtocolKind::Pop3,
                    },
                ),
            )
            .unwrap();
        assert_eq!(pop3.incoming.port, 1234);
    }
}

#[test]
fn switching_the_outgoing_security_moves_the_port() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let setup = open(&running);
        let _ = running.wait(60, setup.look("dana@nowhere-at-all.example".into()));
        let form = running.wait(30, setup.server_settings()).unwrap().unwrap();
        let moved = running
            .wait(
                30,
                setup.server_changed(
                    form,
                    ServerChange::Security {
                        outgoing: true,
                        now: SecurityKind::StartTls,
                    },
                ),
            )
            .unwrap();
        assert_eq!(moved.outgoing.security, SecurityKind::StartTls);
        assert_eq!(moved.outgoing.port, 587);
    }
}

#[test]
fn typed_servers_open_the_password_page_and_a_blank_one_says_what_is_missing() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let setup = open(&running);
        let _ = running.wait(60, setup.look("dana@nowhere-at-all.example".into()));
        let mut form = running.wait(30, setup.server_settings()).unwrap().unwrap();
        form.incoming = fields("mail.nowhere-at-all.example", 993);
        let used = running.wait(30, setup.use_servers(form.clone())).unwrap();
        let LookedUp::Password { page } = used else {
            panic!("typed servers show the password page: {used:?}");
        };
        assert!(page.servers[0].line.contains("mail.nowhere-at-all.example"));
        form.incoming.host = String::new();
        let used = running.wait(30, setup.use_servers(form)).unwrap();
        assert_eq!(
            used,
            LookedUp::Say {
                line: "Type the incoming server's name.".into()
            }
        );
    }
}

#[test]
fn an_exchange_address_suggests_its_server() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let setup = open(&running);
        assert_eq!(
            running
                .wait(30, setup.exchange_server_for("dana@example.com".into()))
                .unwrap(),
            Some("https://mail.example.com/EWS/Exchange.asmx".into())
        );
        assert!(
            !running
                .wait(
                    30,
                    setup.exchange_ready("dana@example.com".into(), String::new(), "x".into())
                )
                .unwrap()
        );
    }
}

#[test]
fn the_demo_refuses_exchange_and_calendar_sign_ins_in_words() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let setup = open(&running);
        let exchange = running
            .wait(
                60,
                setup.add_exchange(
                    "dana@example.com".into(),
                    "https://mail.example.com/EWS/Exchange.asmx".into(),
                    String::new(),
                    "secret".into(),
                ),
            )
            .unwrap();
        assert!(
            matches!(&exchange, AddedElsewhere::Problem { line } if !line.is_empty()),
            "{exchange:?}"
        );
        let calendar = running
            .wait(
                60,
                setup.add_calendar(
                    "https://cal.example.com/".into(),
                    "dana".into(),
                    "secret".into(),
                ),
            )
            .unwrap();
        assert!(
            matches!(&calendar, AddedElsewhere::Problem { line } if !line.is_empty()),
            "{calendar:?}"
        );
    }
}

/// Holds the lookup's answer until the test lets it go.
struct HoldLookup {
    reached: async_channel::Sender<()>,
    release: async_channel::Receiver<()>,
}

impl SetupHold for HoldLookup {
    fn looked_up(&self) -> Option<futures::future::BoxFuture<'static, ()>> {
        let reached = self.reached.clone();
        let release = self.release.clone();
        Some(Box::pin(async move {
            let _ = reached.send(()).await;
            let _ = release.recv().await;
        }))
    }
}

#[test]
fn closing_the_setup_drops_the_lookup_answer() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let (reached, reaching) = async_channel::bounded(1);
        let (let_go, release) = async_channel::bounded(1);
        let setup = Arc::clone(&running.mail).open_setup_holding(
            Arc::new(Asked::default()),
            Arc::new(HoldLookup { reached, release }),
        );
        let late = running.call({
            let setup = Arc::clone(&setup);
            async move { setup.look("dana@icloud.com".into()).await }
        });
        running.wait(30, async { reaching.recv().await }).unwrap();
        // The person dismissed the sheet while the lookup was out.
        setup.close();
        // The owner takes its calls in order: once it answers this one,
        // the close before it has run.
        let mail = Arc::clone(&running.mail);
        assert!(!running.wait(30, mail.accounts()).unwrap().is_empty());
        running.wait(30, async { let_go.send(()).await }).unwrap();
        let answer = running.wait(30, async { late.recv().await }).unwrap();
        // The answer reaches nobody as a page: no password page opens on
        // a sheet that is gone.
        assert_eq!(
            answer.unwrap(),
            LookedUp::Say {
                line: String::new()
            }
        );
        // And the owner still serves the next caller.
        let mail = Arc::clone(&running.mail);
        assert!(!running.wait(30, mail.accounts()).unwrap().is_empty());
    }
}

// ---- B9: the browser, Google's routes, the own project --------------------

#[test]
fn the_google_routes_are_the_own_project_and_the_platforms_other_way() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let setup = open(&running);
        let page = running
            .wait(30, setup.routes(Some("dana@gmail.com".into())))
            .unwrap();
        let routes: Vec<RouteKind> = page.rows.iter().map(|row| row.route).collect();
        // A Mac has no Online Accounts, so it offers an app password; Linux
        // offers Online Accounts, which the demo fakes with one Google account.
        let other = if cfg!(target_os = "macos") {
            RouteKind::AppPassword
        } else {
            RouteKind::OnlineAccounts
        };
        assert_eq!(routes, [RouteKind::OwnProject, other], "{page:?}");
        assert!(!page.title.is_empty() && !page.footer.is_empty());
        // Choosing a route says where to go next.
        let next = running
            .wait(30, setup.choose_route(RouteKind::AppPassword, false))
            .unwrap();
        assert_eq!(next, RouteNextKind::AppPassword);
        let next = running
            .wait(30, setup.choose_route(RouteKind::OwnProject, false))
            .unwrap();
        assert_eq!(next, RouteNextKind::Setup);
    }
}

#[test]
fn the_demo_refuses_a_browser_sign_in_in_its_own_words() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let setup = open(&running);
        let route = running
            .wait(
                30,
                setup.browser_route(BrowserKind::Microsoft, Some("dana@outlook.com".into())),
            )
            .unwrap();
        let BrowserRoute::Go { page } = route else {
            panic!("the demo goes on to its own message: {route:?}");
        };
        assert_eq!(page.title, "Sign in with Microsoft in your browser");
        assert!(!page.steps.is_empty());
        let ended = running
            .wait(
                60,
                setup.sign_in_browser(BrowserKind::Microsoft, Some("dana@outlook.com".into())),
            )
            .unwrap();
        assert!(
            matches!(&ended, BrowserResult::Failed { card } if !card.line.is_empty()),
            "{ended:?}"
        );
    }
}

#[test]
fn an_app_password_sign_in_in_the_demo_fails_with_gmails_words() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let setup = open(&running);
        assert!(
            !running
                .wait(
                    30,
                    setup.app_password_ready("dana@gmail.com".into(), String::new())
                )
                .unwrap()
        );
        assert!(
            running
                .wait(
                    30,
                    setup.app_password_ready("dana@gmail.com".into(), "abcd efgh ijkl mnop".into())
                )
                .unwrap()
        );
        assert!(
            running
                .wait(
                    30,
                    setup.app_password_note("my real password, please".into())
                )
                .unwrap()
                .is_some()
        );
        let ended = running
            .wait(
                60,
                setup.sign_in_app_password("dana@gmail.com".into(), "abcdefghijklmnop".into()),
            )
            .unwrap();
        let AppPasswordResult::Failed { words, actions } = ended else {
            panic!("the demo adds no Gmail account: {ended:?}");
        };
        assert!(!words.is_empty());
        let _ = actions;
    }
}

#[test]
fn signing_in_again_opens_the_page_the_account_signs_in_with() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let accounts = running
            .wait(30, Arc::clone(&running.mail).accounts())
            .unwrap();
        // The demo's IMAP account (iCloud-like) signs in with a form.
        let imap = accounts
            .iter()
            .find(|row| row.email.ends_with("icloud.com") || row.email.contains("example"))
            .or(accounts.first())
            .expect("the demo has accounts");
        let mail = Arc::clone(&running.mail);
        let route = running.wait(30, mail.sign_in_again_route(imap.id)).unwrap();
        assert!(
            matches!(
                route,
                AgainRoute::Form | AgainRoute::Browser { .. } | AgainRoute::OwnProject { .. }
            ),
            "{route:?}"
        );
    }
}

#[test]
fn the_own_project_resumes_at_the_step_reached() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let setup = open(&running);
        assert_eq!(
            running.wait(30, setup.own_resume()).unwrap(),
            OwnStepKind::Intro
        );
        running
            .wait(30, setup.own_reached(Some(OwnStepKind::Apis)))
            .unwrap();
        assert_eq!(
            running.wait(30, setup.own_resume()).unwrap(),
            OwnStepKind::Apis
        );
        let page = running
            .wait(30, setup.own_page(OwnStepKind::Apis, false))
            .unwrap();
        assert_eq!(page.number, Some(2));
        assert_eq!(page.caption.as_deref(), Some("Step 2 of 6"));
        assert!(page.console_url.is_some() && page.help_url.contains("#step-2"));
        assert!(!page.checklist.is_empty());
        // Finishing the setup forgets the step.
        running.wait(30, setup.own_reached(None)).unwrap();
        assert_eq!(
            running.wait(30, setup.own_resume()).unwrap(),
            OwnStepKind::Intro
        );
    }
}

#[test]
fn a_key_pasted_in_halves_or_wrongly_says_what_is_wrong() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let setup = open(&running);
        let half = running
            .wait(30, setup.own_key("123".into(), String::new()))
            .unwrap();
        assert!(matches!(half, OwnKeyResult::Problem { .. }), "{half:?}");
        let wrong = running
            .wait(30, setup.own_key("123".into(), "GOCSPX-x".into()))
            .unwrap();
        assert!(
            matches!(wrong, OwnKeyResult::Problem { line } if line.contains("googleusercontent"))
        );
        let fine = running
            .wait(
                30,
                setup.own_key(
                    "123-abc.apps.googleusercontent.com".into(),
                    "GOCSPX-x".into(),
                ),
            )
            .unwrap();
        assert_eq!(fine, OwnKeyResult::Ready);
        // A file that is not Google's key.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("key.json");
        std::fs::write(&path, b"{}").unwrap();
        let bad = running
            .wait(30, setup.own_file(path.display().to_string()))
            .unwrap();
        assert!(matches!(bad, OwnKeyResult::Problem { .. }), "{bad:?}");
        std::fs::write(
            &path,
            br#"{"installed":{"client_id":"123-abc.apps.googleusercontent.com","client_secret":"GOCSPX-x","project_id":"my-proj"}}"#,
        )
        .unwrap();
        let good = running
            .wait(30, setup.own_file(path.display().to_string()))
            .unwrap();
        assert_eq!(good, OwnKeyResult::Ready);
    }
}

#[test]
fn a_waiting_account_with_no_certificate_noted_is_poked() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let accounts = running
            .wait(30, Arc::clone(&running.mail).accounts())
            .unwrap();
        let id = accounts[0].id;
        let mail = Arc::clone(&running.mail);
        // Nothing noted: Penguin Mail asks the account to connect again
        // and has nothing to show yet.
        assert_eq!(running.wait(30, mail.certificate_review(id)).unwrap(), None);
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
fn closing_the_setup_drops_a_browser_answer() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let (reached, reaching) = async_channel::bounded(1);
        let (let_go, release) = async_channel::bounded(1);
        let setup = Arc::clone(&running.mail).open_setup_holding(
            Arc::new(Asked::default()),
            Arc::new(HoldBrowser { reached, release }),
        );
        let late = running.call({
            let setup = Arc::clone(&setup);
            async move { setup.sign_in_browser(BrowserKind::Google, None).await }
        });
        running.wait(30, async { reaching.recv().await }).unwrap();
        setup.close();
        let mail = Arc::clone(&running.mail);
        assert!(!running.wait(30, mail.accounts()).unwrap().is_empty());
        running.wait(30, async { let_go.send(()).await }).unwrap();
        let answer = running.wait(30, async { late.recv().await }).unwrap();
        // The failure goes unsaid on a sheet that is gone.
        assert_eq!(answer.unwrap(), BrowserResult::Nothing);
    }
}

#[test]
fn grant_access_signs_an_account_on_googles_own_mail_in_again() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        let accounts = running.wait(30, Arc::clone(&mail).accounts()).unwrap();
        let first = running.wait(30, mail.grant_access_route(accounts[0].id));
        assert_eq!(first.unwrap(), Some(mailrs_ffi::GrantData::SignInAgain));
        assert_eq!(
            running.wait(30, mail.grant_access_route(9999)).unwrap(),
            None
        );
    }
}

#[test]
fn a_calendar_that_does_not_connect_says_why() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        let account = running.wait(30, mail.accounts()).unwrap()[0].id;
        let setup = open(&running);
        for own_project in [false, true] {
            let ended = running.wait(30, setup.consent_browser(account, own_project));
            let Ok(BrowserResult::Failed { card }) = ended else {
                panic!("own project {own_project}: {ended:?}");
            };
            assert_eq!(card.body, "The demo cannot connect a calendar.");
        }
    }
}

#[test]
fn a_google_sign_in_for_a_known_address_that_fails_says_why() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        let address = running.wait(30, mail.accounts()).unwrap()[0].email.clone();
        let setup = open(&running);
        let ended = running.wait(
            30,
            setup.sign_in_browser(BrowserKind::Google, Some(address)),
        );
        assert!(
            matches!(ended, Ok(BrowserResult::Failed { .. })),
            "{ended:?}"
        );
    }
}

#[test]
fn the_removal_choices_name_their_days() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let setup = open(&running);
        assert_eq!(
            running.wait(30, setup.removal_titles(1)).unwrap(),
            [
                "Leave on Server",
                "Remove After Downloading",
                "Remove After 1 Day"
            ]
        );
        assert_eq!(
            running.wait(30, setup.removal_titles(14)).unwrap()[2],
            "Remove After 14 Days"
        );
    }
}

#[test]
fn entering_server_settings_guesses_for_the_address_typed() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let setup = open(&running);
        let entered = running
            .wait(
                30,
                setup.enter_server_settings("dana@nowhere-at-all.example".into()),
            )
            .unwrap();
        let EnteredServers::Form { form } = entered else {
            panic!("an address takes Server Settings: {entered:?}");
        };
        assert_eq!(form.incoming.host, "imap.nowhere-at-all.example");
        // Typing another address moves the guess with it.
        let entered = running
            .wait(30, setup.enter_server_settings("dana@other.example".into()))
            .unwrap();
        let EnteredServers::Form { form } = entered else {
            panic!("{entered:?}");
        };
        assert_eq!(form.incoming.host, "imap.other.example");
        // Something that is not an address says so.
        let entered = running
            .wait(30, setup.enter_server_settings("dana".into()))
            .unwrap();
        assert!(matches!(entered, EnteredServers::Say { line } if !line.is_empty()));
    }
}

#[test]
fn only_the_certificate_that_was_reviewed_is_accepted() {
    use mailrs_sync::certificate::Part;
    use mailrs_tls::{CertIssue, Reason};
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let accounts = running
            .wait(30, Arc::clone(&running.mail).accounts())
            .unwrap();
        let id = accounts[0].id;
        let shown = Arc::new(CertIssue {
            host: "imap.example.com".into(),
            port: 993,
            der: vec![1, 2, 3],
            reason: Reason::UnknownIssuer,
            pinned: None,
        });
        mailrs_sync::certificate::note(id, Part::Mail, Arc::clone(&shown));
        let mail = Arc::clone(&running.mail);
        let review = running
            .wait(30, mail.certificate_review(id))
            .unwrap()
            .expect("a certificate waits");
        assert!(!review.pin.is_empty(), "the review names the certificate");
        // The server shows another certificate before the person answers.
        mailrs_sync::certificate::note(
            id,
            Part::Mail,
            Arc::new(CertIssue {
                der: vec![9, 9, 9],
                ..(*shown).clone()
            }),
        );
        let mail = Arc::clone(&running.mail);
        let refused = running.wait(30, mail.accept_certificate(id, review.pin.clone()));
        assert!(
            refused.is_err(),
            "another certificate is not the one reviewed"
        );
        assert!(
            mailrs_sync::certificate::pending(id).is_some(),
            "the new certificate still waits for its own review"
        );
        mailrs_sync::certificate::clear(id);

        // The account's mail works and its contacts server shows one.
        let waits = |running: &mut Running| {
            let banners = running
                .wait(30, Arc::clone(&running.mail).banners())
                .unwrap();
            banners
                .iter()
                .any(|b| b.account == id && b.fix == mailrs_ffi::FixKind::ReviewCertificate)
        };
        // The demo's own read of its contacts, as it starts, ends the wait.
        let mut seen = false;
        for _ in 0..20 {
            mailrs_sync::certificate::note(id, Part::Contacts, Arc::clone(&shown));
            seen = waits(&mut running);
            if seen {
                break;
            }
        }
        assert!(seen, "a refused contacts server shows the notice");
        let mail = Arc::clone(&running.mail);
        running
            .wait(30, mail.accept_certificate(id, review.pin))
            .unwrap();
        assert!(!waits(&mut running), "the notice goes once it is accepted");
    }
}

/// Writes to the demo store on its owner, as a sign-in once did.
macro_rules! add_to_store {
    ($running:expr, |$c:ident| $body:expr) => {{
        let mail = Arc::clone(&$running.mail);
        $running
            .wait(
                30,
                mail.on_owner(|core| -> futures::future::LocalBoxFuture<'static, i64> {
                    Box::pin(async move {
                        core.db
                            .write(move |$c| $body)
                            .await
                            .expect("the store takes it")
                    })
                }),
            )
            .unwrap()
    }};
}

#[test]
fn an_exchange_account_signs_in_again_on_its_own_page() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let id = add_to_store!(running, |c| {
            let id = mailrs_store::accounts::insert_ews_account(c, "dana@contoso.example", 1)?
                .expect("a new Exchange account");
            mailrs_store::ews::save(
                c,
                id,
                &mailrs_store::ews::EwsSaved {
                    url: "https://mail.contoso.example/EWS/Exchange.asmx".into(),
                    user_name: "CONTOSO\\dana".into(),
                },
            )?;
            Ok(id)
        });
        let setup = open(&running);
        let found = running.wait(30, setup.again(id)).unwrap();
        assert_eq!(
            found,
            Some(LookedUp::Exchange {
                email: "dana@contoso.example".into(),
                server: "https://mail.contoso.example/EWS/Exchange.asmx".into(),
                user: "CONTOSO\\dana".into(),
            })
        );
        assert_eq!(running.wait(30, setup.signing_again()).unwrap(), Some(id));
    }
}

#[test]
fn a_calendar_account_signs_in_again_on_its_own_page() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let id = add_to_store!(running, |c| {
            let id = mailrs_store::accounts::insert_caldav_account(c, "Work calendar", 1)?
                .expect("a new calendar account");
            mailrs_store::services::save(
                c,
                id,
                &mailrs_store::services::FoundService {
                    kind: mailrs_store::services::ServiceKind::CalDav,
                    url: "https://cal.contoso.example/dav/".into(),
                    user_name: "dana".into(),
                    confirmed: true,
                    source: "typed".into(),
                },
            )?;
            Ok(id)
        });
        let setup = open(&running);
        let found = running.wait(30, setup.again(id)).unwrap();
        assert_eq!(
            found,
            Some(LookedUp::Calendar {
                server: "https://cal.contoso.example/dav/".into(),
                user: "dana".into(),
            })
        );
    }
}

#[test]
fn a_gmail_account_on_an_app_password_signs_in_again_on_that_page() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let accounts = running
            .wait(30, Arc::clone(&running.mail).accounts())
            .unwrap();
        let gmail = accounts.first().expect("the demo's first account is Gmail");
        let setup = open(&running);
        let found = running.wait(30, setup.again(gmail.id)).unwrap();
        assert_eq!(
            found,
            Some(LookedUp::AppPassword {
                email: gmail.email.clone()
            })
        );
    }
}

#[test]
fn going_back_from_signing_again_makes_the_next_address_a_new_account() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let accounts = running
            .wait(30, Arc::clone(&running.mail).accounts())
            .unwrap();
        let imap = accounts
            .iter()
            .find(|a| a.email.contains("fernwood") || a.email.contains("uni.example"))
            .expect("a demo account that signs in with a form");
        let setup = open(&running);
        running.wait(30, setup.again(imap.id)).unwrap();
        assert_eq!(
            running.wait(30, setup.signing_again()).unwrap(),
            Some(imap.id)
        );
        // Another address on the same sheet is a new account.
        running
            .wait(30, setup.look("someone@icloud.com".into()))
            .unwrap();
        assert_eq!(running.wait(30, setup.signing_again()).unwrap(), None);
    }
}

#[test]
fn a_browser_sign_in_again_keeps_its_mark_only_for_its_own_address() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let accounts = running
            .wait(30, Arc::clone(&running.mail).accounts())
            .unwrap();
        let account = accounts.first().unwrap();
        let setup = open(&running);
        running
            .wait(30, setup.sign_in_again_in_browser(account.id))
            .unwrap();
        assert_eq!(
            running.wait(30, setup.signing_again()).unwrap(),
            Some(account.id)
        );
        running
            .wait(
                30,
                setup.browser_route(BrowserKind::Google, Some(account.email.clone())),
            )
            .unwrap();
        assert_eq!(
            running.wait(30, setup.signing_again()).unwrap(),
            Some(account.id),
            "its own address keeps the mark"
        );
        running
            .wait(
                30,
                setup.browser_route(BrowserKind::Google, Some("other@gmail.com".into())),
            )
            .unwrap();
        assert_eq!(running.wait(30, setup.signing_again()).unwrap(), None);
    }
}
