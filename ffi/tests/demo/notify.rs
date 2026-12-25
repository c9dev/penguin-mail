//! New-mail notifications through `PenguinMail`, against the demo core.

use std::sync::{Arc, Mutex};

use crate::common::{BOTH, Running, demo_lock};
use mailrs_domain::ChangeEvent;
use mailrs_ffi::{NoticeButtonKind, NoticeData, NoticeOutcome, Notifier};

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
