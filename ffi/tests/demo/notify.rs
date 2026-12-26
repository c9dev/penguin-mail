//! New-mail notifications through `PenguinMail`, against the demo core.

use std::sync::{Arc, Mutex};

use crate::common::list::{Shown, key};
use crate::common::{BOTH, Running, change_settings, demo_lock};
use crate::compose::on_owner;
use mailrs_domain::ChangeEvent;
use mailrs_ffi::{
    MailCommand, MailboxKey, NoticeButtonKind, NoticeData, NoticeOutcome, Notifier, StandardBox,
};

/// The notification center, as the test sees it.
#[derive(Default)]
pub(crate) struct Center {
    pub posted: Mutex<Vec<NoticeData>>,
    pub withdrawn: Mutex<Vec<String>>,
}

impl Notifier for Center {
    fn post(&self, notice: NoticeData) {
        self.posted.lock().unwrap().push(notice);
    }
    fn withdraw(&self, ids: Vec<String>) {
        self.withdrawn.lock().unwrap().extend(ids);
    }
}

pub(crate) fn new_mail(account: i64, id: &str) -> ChangeEvent {
    ChangeEvent::NewMail {
        account_id: account,
        message_ids: vec![id.to_string()],
    }
}

/// Waits until `done` holds of the center, a little at a time.
pub fn until(
    running: &mut Running,
    what: &str,
    center: &Arc<Center>,
    done: impl Fn(&Center) -> bool,
) {
    for _ in 0..300 {
        if done(center) {
            return;
        }
        let tick = async { futures::future::ready(()).await };
        running.wait(5, tick);
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    panic!("timed out waiting for {what}");
}

fn announce(running: &mut Running, center: &Arc<Center>, id: &str) -> NoticeData {
    let mail = Arc::clone(&running.mail);
    let notifier: Arc<dyn Notifier> = Arc::clone(center) as _;
    running
        .wait(30, async move { mail.set_notifier(notifier).await })
        .unwrap();
    let mail = Arc::clone(&running.mail);
    let event = new_mail(1, id);
    running
        .wait(30, async move { mail.hear_for_tests(event).await })
        .unwrap();
    until(running, "the notice", center, |c| {
        !c.posted.lock().unwrap().is_empty()
    });
    center.posted.lock().unwrap()[0].clone()
}

#[test]
fn new_demo_mail_posts_a_notice_with_buttons() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let center = Arc::new(Center::default());
        let notice = announce(&mut running, &center, "stay-1");
        assert!(!notice.id.is_empty(), "{mode:?}");
        assert!(
            notice.title.contains("Casa do Miradouro")
                || notice.body.contains("booking")
                || notice.subtitle.is_some(),
            "{mode:?}: {notice:?}"
        );
        let kinds: Vec<_> = notice.buttons.iter().map(|b| b.kind).collect();
        assert_eq!(
            kinds,
            [
                NoticeButtonKind::MarkRead,
                NoticeButtonKind::Delete,
                NoticeButtonKind::Reply
            ],
            "{mode:?}"
        );
        assert!(
            notice.buttons.iter().all(|b| !b.title.is_empty()),
            "{mode:?}"
        );
        running.mail.close();
    }
}

#[test]
fn choosing_open_gives_the_thread() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let center = Arc::new(Center::default());
        let notice = announce(&mut running, &center, "stay-1");
        let (mail, id) = (Arc::clone(&running.mail), notice.id.clone());
        let open = running
            .wait(30, async move { mail.notification_chosen(id, None).await })
            .unwrap();
        assert!(
            matches!(&open, NoticeOutcome::Open { key } if key.thread_id == "t-stay" && key.account == 1),
            "{mode:?}: {open:?}"
        );
        let (mail, id) = (Arc::clone(&running.mail), notice.id.clone());
        let reply = running
            .wait(30, async move {
                mail.notification_chosen(id, Some(NoticeButtonKind::Reply))
                    .await
            })
            .unwrap();
        assert!(
            matches!(&reply, NoticeOutcome::Reply { key } if key.thread_id == "t-stay"),
            "{mode:?}: {reply:?}"
        );
        // A token this run never issued asks for nothing.
        let mail = Arc::clone(&running.mail);
        let other = running
            .wait(30, async move {
                mail.notification_chosen("nope".into(), None).await
            })
            .unwrap();
        assert_eq!(other, NoticeOutcome::Done, "{mode:?}");
        // Nor does a button the notice did not offer.
        let (mail, id) = (Arc::clone(&running.mail), notice.id.clone());
        let unoffered = running
            .wait(30, async move {
                mail.notification_chosen(id, Some(NoticeButtonKind::Archive))
                    .await
            })
            .unwrap();
        assert_eq!(unoffered, NoticeOutcome::Done, "{mode:?}");
        running.mail.close();
    }
}

#[test]
fn mark_as_read_from_a_notice_reads_it_and_withdraws_the_notice() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let center = Arc::new(Center::default());
        let notice = announce(&mut running, &center, "stay-1");
        let (mail, id) = (Arc::clone(&running.mail), notice.id.clone());
        let done = running
            .wait(30, async move {
                mail.notification_chosen(id, Some(NoticeButtonKind::MarkRead))
                    .await
            })
            .unwrap();
        assert_eq!(done, NoticeOutcome::Done, "{mode:?}");
        // The engine says the thread changed, and the notice has nothing left to wait on.
        until(&mut running, "the notice to be withdrawn", &center, |c| {
            c.withdrawn.lock().unwrap().contains(&notice.id)
        });
        // The message is read now, so a second click has no work.
        let (mail, id) = (Arc::clone(&running.mail), notice.id.clone());
        let again = running
            .wait(30, async move {
                mail.notification_chosen(id, Some(NoticeButtonKind::MarkRead))
                    .await
            })
            .unwrap();
        assert_eq!(again, NoticeOutcome::Done, "{mode:?}");
        running.mail.close();
    }
}

/// The keyboard's Undo after a notification's Delete brings that mail back,
/// and leaves the action before it alone.
#[test]
fn undo_after_a_delete_from_a_notice_takes_the_delete_back() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let inbox = MailboxKey::Unified {
            standard: StandardBox::Inbox,
        };
        let mut shown = Shown::open(&running);
        shown.list.show(inbox.clone());
        let holds = |s: &Shown, thread: &str| s.rows.iter().any(|r| key(r).thread_id == thread);
        shown.until(&mut running, "the inbox", |s| holds(s, "t-stay"));
        let first = shown
            .rows
            .iter()
            .map(key)
            .find(|k| k.thread_id != "t-stay")
            .expect("another conversation");
        let (mail, keys) = (Arc::clone(&running.mail), vec![first.clone()]);
        let archived = running
            .wait(30, async move { mail.act(MailCommand::Archive, keys, inbox).await })
            .unwrap();
        assert!(archived.undo.is_some(), "{mode:?}");
        shown.until(&mut running, "the archived row to go", |s| {
            !holds(s, &first.thread_id)
        });

        let center = Arc::new(Center::default());
        let notice = announce(&mut running, &center, "stay-1");
        let mail = Arc::clone(&running.mail);
        running
            .wait(30, async move {
                mail.notification_chosen(notice.id, Some(NoticeButtonKind::Delete))
                    .await
            })
            .unwrap();
        shown.until(&mut running, "the deleted row to go", |s| !holds(s, "t-stay"));

        let mail = Arc::clone(&running.mail);
        running
            .wait(30, async move { mail.undo_newest().await })
            .expect("something to undo");
        shown.until(&mut running, "the deleted row to come back", |s| {
            holds(s, "t-stay")
        });
        assert!(
            !holds(&shown, &first.thread_id),
            "{mode:?}: the archive before it stands"
        );
    }
}

/// Sets a Remind Me on t-stay that is due already, and has the owner look
/// for due ones now: the network coming back does, where the scheduler
/// would take half a minute.
fn bring_a_reminder_due(running: &mut Running) {
    on_owner(running, |core| {
        Box::pin(async move {
            core.write(|c| {
                mailrs_store::reminders::set(
                    c,
                    &mailrs_store::reminders::Reminder {
                        account_id: 1,
                        thread_id: "t-stay".into(),
                        subject: "Your booking".into(),
                        remind_at: 1,
                    },
                )
            })
            .await
            .unwrap();
        })
    });
    running.mail.network_changed(false);
    running.mail.network_changed(true);
}

#[test]
fn a_reminder_that_comes_due_posts_a_notice() {
    let _demo = demo_lock();
    for mode in BOTH {
        let mut running = Running::open(mode);
        let center = Arc::new(Center::default());
        let notifier: Arc<dyn Notifier> = Arc::clone(&center) as _;
        let mail = Arc::clone(&running.mail);
        running
            .wait(30, async move { mail.set_notifier(notifier).await })
            .unwrap();
        bring_a_reminder_due(&mut running);
        until(&mut running, "the reminder's notice", &center, |c| {
            !c.posted.lock().unwrap().is_empty()
        });
        let id = center.posted.lock().unwrap()[0].id.clone();
        let mail = Arc::clone(&running.mail);
        let open = running
            .wait(30, async move { mail.notification_chosen(id, None).await })
            .unwrap();
        assert!(
            matches!(&open, NoticeOutcome::Open { key } if key.thread_id == "t-stay"),
            "{mode:?}: {open:?}"
        );
    }
}

#[test]
fn a_reminder_posts_nothing_with_notifications_off() {
    let _demo = demo_lock();
    let mut running = Running::open(crate::common::Mode::Thread);
    change_settings(&mut running, |s| s.notifications = false);
    running.mail.accounts_changed();
    let center = Arc::new(Center::default());
    let notifier: Arc<dyn Notifier> = Arc::clone(&center) as _;
    let mail = Arc::clone(&running.mail);
    running
        .wait(30, async move { mail.set_notifier(notifier).await })
        .unwrap();
    bring_a_reminder_due(&mut running);
    // The reminder is gone from the store once it was brought back.
    for _ in 0..300 {
        let left = on_owner(&mut running, |core| {
            Box::pin(async move {
                core.read(|c| mailrs_store::reminders::due(c, 2))
                    .await
                    .unwrap()
                    .len()
            })
        });
        if left == 0 {
            running.wait(5, async {});
            assert!(center.posted.lock().unwrap().is_empty());
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    panic!("the reminder never came back");
}
