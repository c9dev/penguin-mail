//! Switch to JMAP through `PenguinMail`, against the demo core, which
//! cannot switch an account and says so.

mod common;

use std::sync::{Arc, Mutex};

use common::{BOTH, Running, demo_lock};
use mailrs_ffi::{AccountRow, EngineEvent, SwitchHandle, SwitchHold, SwitchResult, SwitchSink};

#[derive(Default)]
struct Opened(Mutex<Vec<String>>);

impl SwitchSink for Opened {
    fn open_url(&self, url: String) {
        self.0.lock().unwrap().push(url);
    }
}

/// The demo's Fastmail account, the one the provider table can switch.
fn fastmail(running: &mut Running) -> AccountRow {
    // The owner looks at its IMAP accounts once they are read and says
    // `AccountsChanged` when one turned up an offer, so ask again then.
    let mail = Arc::clone(&running.mail);
    let first = running.wait(30, mail.accounts()).unwrap();
    if let Some(found) = first.iter().find(|a| a.can_switch_to_jmap) {
        return found.clone();
    }
    loop {
        let heard = running.events.clone();
        let event = running.wait_for(30, "the look for a JMAP session", async move {
            heard.recv().await
        });
        if matches!(event, Ok(EngineEvent::AccountsChanged)) {
            let mail = Arc::clone(&running.mail);
            let again = running.wait(30, mail.accounts()).unwrap();
            if let Some(found) = again.iter().find(|a| a.can_switch_to_jmap) {
                return found.clone();
            }
        }
    }
}

fn open(running: &mut Running, account: i64) -> Arc<SwitchHandle> {
    let mail = Arc::clone(&running.mail);
    running
        .wait(30, mail.open_switch(account, Arc::new(Opened::default())))
        .unwrap()
        .expect("the account has a JMAP session to switch to")
}

#[test]
fn only_the_fastmail_account_offers_a_switch() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let offered = fastmail(&mut running);
        assert_eq!(offered.email, "dana@fastmail.example");
        let mail = Arc::clone(&running.mail);
        let all = running.wait(30, mail.accounts()).unwrap();
        assert_eq!(
            all.iter().filter(|a| a.can_switch_to_jmap).count(),
            1,
            "the other demo accounts have no JMAP server"
        );
    }
}

#[test]
fn the_offer_says_what_changes_and_what_stays() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let account = fastmail(&mut running).id;
        let switch = open(&mut running, account);
        let offer = running.wait(30, switch.offer()).unwrap();
        assert!(offer.token, "Fastmail signs in with an API token");
        assert_eq!(offer.secret_title, "API Token");
        assert_eq!(offer.sent_to, "Sent to api.fastmail.com and nowhere else.");
        assert!(
            offer
                .changes
                .iter()
                .any(|row| row.title == "New mail arrives as it is sent")
        );
        assert!(offer.stays.iter().any(|row| row.title == "Your own data"));
        let help = offer.help.expect("a token gets the provider's advice");
        assert!(help.link.is_some(), "and the page that makes one");
        assert!(!offer.browser_line.is_empty());
        assert!(
            !running.wait(30, switch.browser_available()).unwrap(),
            "the demo asks nobody whether the browser sign-in exists"
        );
    }
}

#[test]
fn the_demo_refuses_a_switch_in_its_words() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let account = fastmail(&mut running).id;
        let switch = open(&mut running, account);
        let answer = running
            .wait(30, switch.switch_with("fmu1-token".into()))
            .unwrap();
        match answer {
            SwitchResult::Failed { line, again } => {
                assert_eq!(
                    line,
                    "Could not switch to JMAP: Something unexpected stopped it. Your IMAP account is unchanged."
                );
                assert!(!again, "a refusal of this kind is not worth another try");
            }
            other => panic!("the demo switched: {other:?}"),
        }
        let browser = running.wait(30, switch.sign_in_with_browser()).unwrap();
        assert!(
            matches!(browser, SwitchResult::Failed { .. }),
            "the browser sign-in says why too: {browser:?}"
        );
    }
}

/// Holds the answer of a switch until the test lets it go.
struct Hold {
    reached: async_channel::Sender<()>,
    release: async_channel::Receiver<()>,
}

impl SwitchHold for Hold {
    fn answering(&self) -> Option<futures::future::BoxFuture<'static, ()>> {
        let reached = self.reached.clone();
        let release = self.release.clone();
        Some(Box::pin(async move {
            let _ = reached.send(()).await;
            let _ = release.recv().await;
        }))
    }
}

#[test]
fn closing_the_switch_drops_its_answer() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let account = fastmail(&mut running).id;
        let (reached, reaching) = async_channel::bounded(1);
        let (let_go, release) = async_channel::bounded(1);
        let mail = Arc::clone(&running.mail);
        let switch = running
            .wait(
                30,
                mail.open_switch_holding(
                    account,
                    Arc::new(Opened::default()),
                    Arc::new(Hold { reached, release }),
                ),
            )
            .unwrap()
            .expect("the account has a JMAP session");
        let late = running.call({
            let switch = Arc::clone(&switch);
            async move { switch.switch_with("fmu1-token".into()).await }
        });
        running.wait(30, async { reaching.recv().await }).unwrap();
        switch.close();
        let mail = Arc::clone(&running.mail);
        assert!(!running.wait(30, mail.accounts()).unwrap().is_empty());
        running.wait(30, async { let_go.send(()).await }).unwrap();
        let answer = running.wait(30, async { late.recv().await }).unwrap();
        // The failure goes unsaid in a sheet that is gone.
        assert_eq!(answer.unwrap(), SwitchResult::Nothing);
    }
}

#[test]
fn an_account_that_cannot_switch_opens_nothing() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        let accounts = running.wait(30, mail.accounts()).unwrap();
        let other = accounts
            .iter()
            .find(|a| a.email != "dana@fastmail.example")
            .unwrap()
            .id;
        let mail = Arc::clone(&running.mail);
        assert!(
            running
                .wait(30, mail.open_switch(other, Arc::new(Opened::default())))
                .unwrap()
                .is_none()
        );
    }
}
