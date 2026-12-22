//! Automatic Reply through `PenguinMail`, against the demo core.

use std::sync::Arc;

use crate::common::{BOTH, Running, demo_lock};
use mailrs_ffi::{AutoReplyHandle, AutoReplyHold, AutoReplyInput, AutoReplyLoad, AutoReplySaved};

fn gmail(running: &mut Running) -> i64 {
    let mail = Arc::clone(&running.mail);
    running
        .wait(30, mail.accounts())
        .unwrap()
        .iter()
        .find(|a| a.email.contains("example.com"))
        .expect("the demo's Gmail account")
        .id
}

fn typed(body: &str) -> AutoReplyInput {
    AutoReplyInput {
        enabled: true,
        dated: true,
        first: "2026-03-12".into(),
        last: "2026-03-10".into(),
        subject: " Away ".into(),
        body: body.into(),
        contacts_only: false,
    }
}

fn open(running: &mut Running, id: i64) -> Arc<AutoReplyHandle> {
    let mail = Arc::clone(&running.mail);
    running
        .wait(30, mail.open_auto_reply(id))
        .unwrap()
        .expect("a mail account opens its reply")
}

#[test]
fn the_demo_loads_and_saves_an_automatic_reply() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let id = gmail(&mut running);
        let reply = open(&mut running, id);
        let r = Arc::clone(&reply);
        let loaded = running.wait(30, async move { r.load().await }).unwrap();
        let fields = match loaded {
            AutoReplyLoad::Form { fields } => fields,
            other => panic!("{other:?}"),
        };
        assert!(fields.away_line.contains("answers new mail"));
        assert!(!fields.dated);
        let r = Arc::clone(&reply);
        let saved = running
            .wait(30, async move { r.save(typed("Back soon.\n")).await })
            .unwrap();
        assert!(
            matches!(saved, AutoReplySaved::Done { ref line } if line == "Automatic reply is on"),
            "{saved:?}"
        );
        let r = Arc::clone(&reply);
        let AutoReplyLoad::Form { fields } =
            running.wait(30, async move { r.load().await }).unwrap()
        else {
            panic!("the form came back");
        };
        assert!(fields.enabled && fields.dated);
        assert_eq!(fields.body, "Back soon.");
        assert_eq!(
            fields.first, fields.last,
            "the last day was moved up to the first"
        );
        running.mail.close();
    }
}

#[test]
fn a_bad_account_opens_nothing() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        assert!(
            running
                .wait(30, mail.open_auto_reply(9999))
                .unwrap()
                .is_none()
        );
        running.mail.close();
    }
}

struct Hold {
    reached: async_channel::Sender<()>,
    release: async_channel::Receiver<()>,
}

impl AutoReplyHold for Hold {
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
fn closing_the_reply_drops_its_answer_and_keeps_the_save() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let id = gmail(&mut running);
        let plain = open(&mut running, id);
        let r = Arc::clone(&plain);
        assert!(matches!(
            running.wait(30, async move { r.load().await }).unwrap(),
            AutoReplyLoad::Form { .. }
        ));
        let (reached, reaching) = async_channel::bounded(1);
        let (let_go, release) = async_channel::bounded(1);
        let mail = Arc::clone(&running.mail);
        let held = running
            .wait(
                30,
                mail.open_auto_reply_holding(id, Arc::new(Hold { reached, release })),
            )
            .unwrap()
            .unwrap();
        // The held sheet has loaded nothing, so it loads first.
        let late = running.call({
            let held = Arc::clone(&held);
            async move { held.load().await }
        });
        running.wait(30, async { reaching.recv().await }).unwrap();
        held.close();
        let mail = Arc::clone(&running.mail);
        assert!(!running.wait(30, mail.accounts()).unwrap().is_empty());
        let _ = let_go.try_send(());
        let answer = running
            .wait(30, async { late.recv().await })
            .unwrap()
            .unwrap();
        assert_eq!(answer, AutoReplyLoad::Nothing, "the answer was dropped");
        // A save posted before the close is kept: the other sheet saved, and
        // a new load sees it.
        let r = Arc::clone(&plain);
        running
            .wait(30, async move { r.save(typed("Kept")).await })
            .unwrap();
        plain.close();
        let again = open(&mut running, id);
        let AutoReplyLoad::Form { fields } =
            running.wait(30, async move { again.load().await }).unwrap()
        else {
            panic!("the form");
        };
        assert_eq!(fields.body, "Kept");
        running.mail.close();
    }
}

#[test]
fn an_account_row_says_whether_its_menu_has_rules_and_a_reply() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let mail = Arc::clone(&running.mail);
        let rows = running.wait(30, mail.accounts()).unwrap();
        let gmail = rows
            .iter()
            .find(|a| a.email.contains("example.com"))
            .unwrap();
        assert!(gmail.has_rules && gmail.has_auto_reply, "Gmail keeps both");
        assert!(
            rows.iter().any(|a| !a.has_rules || !a.has_auto_reply),
            "some demo account lacks one"
        );
        running.mail.close();
    }
}
