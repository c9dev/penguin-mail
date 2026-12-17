//! Add Shared Mailbox through `PenguinMail`, against the demo core, which
//! cannot sign anyone in and says so. Its Outlook account is the
//! Microsoft one.

mod common;

use std::sync::{Arc, Mutex};

use common::{BOTH, Running, demo_lock};
use mailrs_ffi::{SharedHandle, SharedHold, SharedResult, SharedSink};

#[derive(Default)]
struct Heard {
    lines: Mutex<Vec<String>>,
    pages: Mutex<Vec<String>>,
}

impl SharedSink for Heard {
    fn open_url(&self, url: String) {
        self.pages.lock().unwrap().push(url);
    }

    fn status(&self, line: String) {
        self.lines.lock().unwrap().push(line);
    }
}

fn open(running: &mut Running, heard: &Arc<Heard>) -> Arc<SharedHandle> {
    let mail = Arc::clone(&running.mail);
    let accounts = running.wait(30, Arc::clone(&mail).accounts()).unwrap();
    let outlook = accounts
        .iter()
        .find(|a| {
            a.email.contains("outlook") || a.email.contains("hotmail") || a.email.contains("live")
        })
        .unwrap_or_else(|| panic!("the demo has a Microsoft account: {accounts:?}"))
        .id;
    running
        .wait(
            30,
            mail.open_shared_mailbox(outlook, Arc::clone(heard) as Arc<dyn SharedSink>),
        )
        .unwrap()
        .expect("a Microsoft account opens the sheet")
}

#[test]
fn the_demo_refuses_a_shared_mailbox_in_its_words() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let shared = open(&mut running, &heard);
        let answer = running
            .wait(30, shared.add("shared@contoso.com".into()))
            .unwrap();
        assert_eq!(
            answer,
            SharedResult::Failed {
                line: "Demo mode cannot add real accounts.".into()
            }
        );
        assert_eq!(
            heard.lines.lock().unwrap().as_slice(),
            ["Finish signing in with Microsoft, then return here."],
            "the wait was said before the demo refused"
        );
    }
}

#[test]
fn a_typed_address_that_is_not_one_is_refused_in_rusts_words() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let shared = open(&mut running, &heard);
        let answer = running.wait(30, shared.add("shared".into())).unwrap();
        assert_eq!(
            answer,
            SharedResult::Failed {
                line: "Type the whole address, such as dana@example.com.".into()
            }
        );
        assert!(
            heard.lines.lock().unwrap().is_empty(),
            "no browser, no wait"
        );
    }
}

#[test]
fn the_sheet_describes_itself_for_its_owner() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let shared = open(&mut running, &heard);
        let description = running.wait(30, shared.description()).unwrap();
        assert!(description.contains("Full Access"), "{description}");
        assert!(!description.contains("{account}"), "{description}");
    }
}

/// Holds the answer until the test lets it go.
struct Hold {
    reached: async_channel::Sender<()>,
    release: async_channel::Receiver<()>,
}

impl SharedHold for Hold {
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
fn closing_the_sheet_drops_its_answer() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let heard = Arc::new(Heard::default());
        let (reached, reaching) = async_channel::bounded(1);
        let (let_go, release) = async_channel::bounded(1);
        let mail = Arc::clone(&running.mail);
        let accounts = running.wait(30, Arc::clone(&mail).accounts()).unwrap();
        let microsoft = accounts
            .iter()
            .find(|a| {
                a.email.contains("outlook")
                    || a.email.contains("hotmail")
                    || a.email.contains("live")
            })
            .unwrap()
            .id;
        let shared = running
            .wait(
                30,
                mail.open_shared_mailbox_holding(
                    microsoft,
                    Arc::clone(&heard) as Arc<dyn SharedSink>,
                    Arc::new(Hold { reached, release }),
                ),
            )
            .unwrap()
            .expect("a Microsoft account opens the sheet");
        let late = running.call({
            let shared = Arc::clone(&shared);
            async move { shared.add("shared@contoso.com".into()).await }
        });
        running.wait(30, async { reaching.recv().await }).unwrap();
        shared.close();
        let mail = Arc::clone(&running.mail);
        assert!(!running.wait(30, mail.accounts()).unwrap().is_empty());
        running.wait(30, async { let_go.send(()).await }).unwrap();
        let answer = running.wait(30, async { late.recv().await }).unwrap();
        assert_eq!(answer.unwrap(), SharedResult::Nothing);
    }
}

#[test]
fn only_a_microsoft_365_account_offers_shared_mailboxes() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        let accounts = running.wait(30, mail.accounts()).unwrap();
        assert!(
            accounts.iter().all(|a| !a.takes_shared_mailboxes),
            "the demo's Microsoft account is Outlook.com, which has none"
        );
    }
}

#[test]
fn an_account_that_is_not_microsoft_opens_nothing() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        let accounts = running.wait(30, Arc::clone(&mail).accounts()).unwrap();
        let other = accounts
            .iter()
            .find(|a| {
                !(a.email.contains("outlook")
                    || a.email.contains("hotmail")
                    || a.email.contains("live"))
            })
            .unwrap()
            .id;
        assert!(
            running
                .wait(
                    30,
                    mail.open_shared_mailbox(other, Arc::new(Heard::default()))
                )
                .unwrap()
                .is_none()
        );
    }
}
