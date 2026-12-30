//! The new-mail notification flow: which new mail deserves one, the
//! previews and sign-in codes it waits for, the tokens its clicks come back
//! with, and what each click does. A host (the GTK app, the Mac app)
//! posts and withdraws through the `Desk` port and carries out what a click
//! asks, so both announce the same mail the same way.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::rc::Rc;

use mailrs_domain::{AccountId, MessageMeta, Target};

use super::{Button, Choice, Issued, Notice, Request, notices, settled_among, still_applies};
use crate::core::Core;
use crate::settings::Settings;
use mailrs_sync::MailAction;

/// Whether new mail still deserves its notification once the rules ran:
/// still in the Inbox and still unread.
pub fn still_news(in_inbox: bool, unread: bool) -> bool {
    in_inbox && unread
}

/// Whether `meta` is in a conversation on screen, one of `viewed`: a
/// notification about it would only repeat what the window shows. Only
/// the account and thread count, since the thread is on screen whether
/// the view shows all of it or one message.
pub fn in_view(meta: &MessageMeta, viewed: &[Target]) -> bool {
    viewed
        .iter()
        .any(|t| t.account_id == meta.account_id && t.thread_id == meta.thread_id)
}

/// The new messages a notification names, oldest first, read in one
/// query. Each used to load its whole thread to pick itself out of it.
pub fn announced(
    c: &rusqlite::Connection,
    account_id: mailrs_domain::AccountId,
    message_ids: &[String],
) -> mailrs_store::Result<Vec<mailrs_domain::MessageMeta>> {
    mailrs_store::messages::by_ids(c, account_id, message_ids)
}

pub fn eligible(
    message: &MessageMeta,
    settings: &crate::settings::Settings,
    viewed: &[Target],
) -> bool {
    still_news(
        message.in_role(mailrs_domain::Role::Inbox),
        message.is_unread(),
    ) && !settings.muted_inboxes.contains(&message.account_id)
        && (!settings.notify_vips_only
            || message
                .from
                .as_ref()
                .is_some_and(|a| settings.is_vip(&a.email)))
        && !in_view(message, viewed)
}

pub fn preview_targets(
    messages: &[MessageMeta],
    settings: &crate::settings::Settings,
) -> Vec<Target> {
    if !settings.notification_previews
        || !settings.notification_message_preview
        || messages.len() > 3
    {
        return Vec::new();
    }
    messages
        .iter()
        .filter(|m| {
            m.snippet.trim().is_empty()
                || settings.notification_preview_length.characters() > 140
                    && m.snippet.chars().count() < settings.notification_preview_length.characters()
        })
        .map(|m| Target {
            account_id: m.account_id,
            thread_id: m.thread_id.clone(),
            message_id: Some(m.id.clone()),
        })
        .collect()
}

/// A slow server must not hold up the notification beyond this batch's deadline.
pub async fn fill_previews<F, Fut>(
    targets: Vec<Target>,
    mut fetch: F,
) -> std::collections::HashMap<String, String>
where
    F: FnMut(Target) -> Fut,
    Fut: std::future::Future<Output = Result<Option<String>, mailrs_sync::SyncError>>,
{
    let mut previews = std::collections::HashMap::new();
    let _ = tokio::time::timeout(std::time::Duration::from_secs(3), async {
        for target in targets {
            let id = target.message_id.clone();
            match fetch(target).await {
                Ok(Some(text)) => {
                    if let Some(id) = id {
                        previews.insert(id, text);
                    }
                }
                Ok(None) => {}
                Err(err) => tracing::debug!(%err, "notification preview unavailable"),
            }
        }
    })
    .await;
    previews
}

/// What the flow asks of its host: the settings, what is on screen, the
/// reads of the store, and the desktop's notifications.
pub trait Desk {
    /// Whether to announce at all: notifications are on, and this is no
    /// demo.
    fn on(&self) -> bool;
    /// Whether the app lock is on and shut, so a notice may say nothing
    /// of the mail.
    fn locked(&self) -> bool {
        false
    }
    fn settings(&self) -> Settings;
    /// The conversations on screen, which need no notification: the
    /// person is looking at them.
    fn viewed(&self) -> Vec<Target>;
    /// The new messages `ids` name, oldest first.
    fn announced(
        &self,
        account_id: AccountId,
        ids: Vec<String>,
    ) -> impl Future<Output = Result<Vec<MessageMeta>, String>>;
    /// The text of mail the store holds no preview of, as far as a
    /// server answers in time. Keyed by message id.
    fn previews(
        &self,
        targets: Vec<Target>,
        length: usize,
    ) -> impl Future<Output = HashMap<String, String>>;
    /// The code of `message_id` the booking scan accepted.
    fn code(
        &self,
        account_id: AccountId,
        message_id: String,
    ) -> impl Future<Output = Option<String>>;
    /// Which of `ids` are unread in the Inbox now.
    fn unread_among(
        &self,
        account_id: AccountId,
        ids: Vec<String>,
    ) -> impl Future<Output = Result<HashSet<String>, String>>;
    fn message(
        &self,
        account_id: AccountId,
        message_id: String,
    ) -> impl Future<Output = Option<MessageMeta>>;
    /// Shows `notice` under `token`.
    fn post(&self, token: &str, notice: &Notice);
    fn withdraw(&self, token: &str);
}

/// The store's answers for a `Desk`, over the core.
pub struct Reads(pub Rc<Core>);

impl Reads {
    pub async fn announced(
        &self,
        account_id: AccountId,
        ids: Vec<String>,
    ) -> Result<Vec<MessageMeta>, String> {
        self.0
            .read(move |c| announced(c, account_id, &ids))
            .await
            .map_err(|err| err.to_string())
    }

    pub async fn previews(&self, targets: Vec<Target>, length: usize) -> HashMap<String, String> {
        let lists = self.0.lists();
        self.0
            .call(async move {
                Ok::<_, anyhow::Error>(
                    fill_previews(targets, |target| lists.preview_up_to(target, length)).await,
                )
            })
            .await
            .unwrap_or_default()
    }

    pub async fn code(&self, account_id: AccountId, message_id: String) -> Option<String> {
        let sync = self.0.account(account_id)?;
        self.0
            .call(async move { Ok::<_, anyhow::Error>(sync.notice_code(&message_id).await) })
            .await
            .ok()
            .flatten()
    }

    pub async fn unread_among(
        &self,
        account_id: AccountId,
        ids: Vec<String>,
    ) -> Result<HashSet<String>, String> {
        self.0
            .read(move |c| mailrs_store::messages::unread_in_inbox(c, account_id, &ids))
            .await
            .map_err(|err| err.to_string())
    }

    pub async fn message(&self, account_id: AccountId, message_id: String) -> Option<MessageMeta> {
        self.0
            .read(move |c| Ok(mailrs_store::messages::by_ids(c, account_id, &[message_id])?.pop()))
            .await
            .ok()
            .flatten()
    }
}

/// What a click asks the host to do.
#[derive(Debug, Clone, PartialEq)]
pub enum Carry {
    /// Show the conversation, and read it.
    Open(Target),
    /// Show the conversation and start a reply.
    Reply(Target),
    /// Put this code on the clipboard.
    Copy(String),
    /// Run this action on the message, which still has work to do.
    Act(Target, MailAction),
    /// The mail moved on, or the click names nothing.
    Nothing,
}

/// The notifications posted, and what each one's clicks mean.
pub struct Announcer<D> {
    desk: D,
    issued: RefCell<Issued>,
}

impl<D: Desk> Announcer<D> {
    pub fn new(desk: D) -> Self {
        Announcer {
            desk,
            issued: RefCell::default(),
        }
    }

    pub fn desk(&self) -> &D {
        &self.desk
    }

    /// What a click with `parameter` asks for, or `None` for a token this
    /// run never issued.
    pub fn request(&self, parameter: &str) -> Option<Request> {
        self.issued.borrow().request(parameter)
    }

    /// Reads the mail behind `message_ids` and announces what deserves
    /// it.
    pub async fn announce(&self, account_id: AccountId, message_ids: Vec<String>) {
        if !self.desk.on() {
            return;
        }
        match self.desk.announced(account_id, message_ids).await {
            Ok(found) => self.announce_found(account_id, found).await,
            Err(err) => {
                tracing::warn!(account = account_id, %err, "could not read the mail behind a notification")
            }
        }
    }

    /// Announces `found`, rows read already: fetches the previews the
    /// settings ask for first, then reads the rows again, as mail may
    /// have been read, moved or deleted meanwhile.
    pub async fn announce_found(&self, account_id: AccountId, mut found: Vec<MessageMeta>) {
        let settings = self.desk.settings();
        if !self.desk.on() {
            return;
        }
        let viewed = self.desk.viewed();
        found.retain(|m| eligible(m, &settings, &viewed));
        // Locked, nothing of the mail is fetched for the notice.
        if self.desk.locked() {
            return self.announce_ready(account_id, found).await;
        }
        let targets = preview_targets(&found, &settings);
        if targets.is_empty() {
            return self.announce_ready(account_id, found).await;
        }
        let length = settings.notification_preview_length.characters();
        let mut previews = self.desk.previews(targets, length).await;
        let ids: Vec<_> = found.into_iter().map(|m| m.id).collect();
        match self.desk.announced(account_id, ids).await {
            Ok(mut found) => {
                for message in &mut found {
                    if let Some(preview) = previews.remove(&message.id) {
                        message.snippet = preview;
                    }
                }
                self.announce_ready(account_id, found).await;
            }
            Err(err) => {
                tracing::warn!(account = account_id, %err, "could not refresh mail for notification")
            }
        }
    }

    /// Announces the new mail among `found`, then asks the store again for
    /// the threads announced. Mail read elsewhere between the read and the
    /// notifications registering had its change event arrive with nothing
    /// to settle, and this second look is what withdraws its notification.
    pub async fn announce_ready(&self, account_id: AccountId, mut found: Vec<MessageMeta>) {
        let settings = self.desk.settings();
        if !self.desk.on() {
            return;
        }
        // Mail read or filed between the engine's word and the read would
        // get a notification nothing withdraws, so it gets none. Nor does
        // mail in a conversation on screen, which the person is looking
        // at; the rest is announced even while the window has focus, as
        // the mail that came while the app was closed arrives right after
        // it opens.
        let viewed = self.desk.viewed();
        found.retain(|m| eligible(m, &settings, &viewed));
        if found.is_empty() {
            return;
        }
        let threads: Vec<String> = found
            .iter()
            .map(|m| m.thread_id.clone())
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        // A code is offered only when the booking scan accepted it, which
        // needs the body, so those messages are looked at first.
        let coded: Vec<String> = found
            .iter()
            .filter(|m| mailrs_domain::booking::account::find_code(&m.snippet).is_some())
            .map(|m| m.id.clone())
            .collect();
        let coded = if self.desk.locked() {
            Vec::new()
        } else {
            coded
        };
        let mut accepted = HashSet::new();
        for id in coded {
            if self.desk.code(account_id, id.clone()).await.is_some() {
                accepted.insert(id);
            }
        }
        self.post(found, &settings, &accepted);
        self.settle(account_id, &threads).await;
    }

    /// Posts the new-mail notifications for `messages`. Each gets a fresh
    /// token: clicks carry it back, and the flow withdraws by it once the
    /// mail is read.
    pub fn post(
        &self,
        messages: Vec<MessageMeta>,
        settings: &Settings,
        with_code: &HashSet<String>,
    ) {
        use rand::distr::{Alphanumeric, SampleString};
        let mut posting = notices(
            messages,
            settings.notification_previews,
            settings.notification_message_preview,
            settings.notification_bold_subject,
            settings.notification_preview_length,
            settings.notification_buttons.clone(),
        );
        // Asked here, with nothing awaited before the post, so a lock that
        // shut while the previews were read still counts. One notice stands
        // for the batch and leads where the newest mail's would have.
        let locked = self.desk.locked();
        if locked {
            posting = posting.pop().map(crate::lock::locked_mail).into_iter().collect();
        }
        for mut notice in posting {
            if !locked
                && notice
                    .target
                    .as_ref()
                    .and_then(|t| t.message_id.as_ref())
                .is_some_and(|id| with_code.contains(id))
            {
                notice.offer_code();
            }
            let token = Alphanumeric.sample_string(&mut rand::rng(), 24);
            let evicted = if let Some(target) = &notice.target {
                self.issued.borrow_mut().issue(
                    token.clone(),
                    target.clone(),
                    notice.buttons.clone(),
                )
            } else {
                self.issued
                    .borrow_mut()
                    .issue_summary(token.clone(), notice.counted.clone())
            };
            // One pushed out of the list would stay on screen with clicks
            // that do nothing, so it goes now.
            if let Some(evicted) = evicted {
                self.desk.withdraw(&evicted);
            }
            self.desk.post(&token, &notice);
        }
    }

    /// Takes back the notifications for mail in `thread_ids` that was read,
    /// archived or trashed since it arrived, here or on another device.
    /// The desktop keeps a notification until the app withdraws it. Only
    /// the messages still waited on in those threads are asked about, as
    /// ids alone: a summary after days away waits on thousands, and the
    /// store answers from its membership tables without building a row.
    /// Each that settled drops out, and a notification goes once none is
    /// left.
    pub async fn settle(&self, account_id: AccountId, thread_ids: &[String]) {
        let asked = self.issued.borrow().in_threads(account_id, thread_ids);
        if asked.is_empty() {
            return;
        }
        let ids: Vec<String> = asked.iter().flat_map(|(_, ids)| ids.clone()).collect();
        let still = match self.desk.unread_among(account_id, ids).await {
            Ok(still) => still,
            Err(err) => {
                tracing::warn!(error = %err, "could not read the mail behind a notification");
                return;
            }
        };
        for (token, ids) in asked {
            let settled = settled_among(&ids, &still);
            if self.issued.borrow_mut().settle(&token, &settled) {
                self.desk.withdraw(&token);
            }
        }
    }

    /// What somebody's pick on a notification asks the host to do. The
    /// mail may have been read, archived or trashed since it arrived, so
    /// the store decides whether the button still has work to do; one that
    /// does not is dropped rather than put through.
    pub async fn carry(&self, request: Request) -> Carry {
        let Request { target, choice } = request;
        let (account_id, thread_id) = (target.account_id, target.thread_id.clone());
        let button = match choice {
            Choice::Open => return Carry::Open(target),
            Choice::Button(button) => button,
        };
        let Some(message_id) = target.message_id.clone() else {
            return Carry::Nothing;
        };
        // Mail the store no longer holds leaves nothing to act on.
        let Some(message) = self.desk.message(account_id, message_id).await else {
            return Carry::Nothing;
        };
        if !still_applies(button, &message) {
            return Carry::Nothing;
        }
        if button == Button::CopyCode {
            return match self.desk.code(account_id, message.id.clone()).await {
                Some(code) => Carry::Copy(code),
                None => Carry::Nothing,
            };
        }
        match button.action() {
            Some(action) => Carry::Act(target, action),
            None => Carry::Reply(Target {
                message_id: None,
                thread_id,
                account_id,
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_individual_notifications_with_consent_fetch_missing_previews() {
        use mailrs_sync::fake::meta;
        let mut settings = crate::settings::Settings::default();
        let mut messages = vec![meta("first", "t", 0, &["INBOX", "UNREAD"])];
        messages[0].snippet.clear();
        assert!(preview_targets(&messages, &settings).is_empty());
        settings.notification_message_preview = true;
        let targets = preview_targets(&messages, &settings);
        assert_eq!(targets.len(), 1);
        assert_eq!(targets[0].message_id.as_deref(), Some("first"));
        settings.notification_previews = false;
        assert!(preview_targets(&messages, &settings).is_empty());
        settings.notification_previews = true;
        messages[0].snippet = "Cached text".into();
        assert!(preview_targets(&messages, &settings).is_empty());
        settings.notification_preview_length = crate::settings::NotificationPreviewLength::Long;
        assert_eq!(preview_targets(&messages, &settings).len(), 1);
        messages[0].snippet = "x".repeat(280);
        assert!(preview_targets(&messages, &settings).is_empty());
        messages[0].snippet.clear();
        messages = (0..4).map(|_| messages[0].clone()).collect();
        assert!(preview_targets(&messages, &settings).is_empty());
    }

    #[test]
    fn mail_in_a_muted_inbox_is_not_announced() {
        use mailrs_sync::fake::meta;
        let message = meta("m", "t", 0, &["INBOX", "UNREAD"]);
        let mut settings = crate::settings::Settings::default();
        assert!(eligible(&message, &settings, &[]));
        settings.muted_inboxes.push(message.account_id);
        assert!(!eligible(&message, &settings, &[]));
        settings.muted_inboxes = vec![message.account_id + 1];
        assert!(eligible(&message, &settings, &[]));
    }

    #[tokio::test(start_paused = true)]
    async fn preview_failures_continue_but_the_whole_batch_has_one_deadline() {
        use std::time::Duration;
        let start = tokio::time::Instant::now();
        let mut called = Vec::new();
        fill_previews(
            (0..3).map(|n| Target::thread(1, n.to_string())).collect(),
            |target| {
                called.push(target.thread_id.clone());
                async move {
                    if target.thread_id == "0" {
                        return Err(mailrs_sync::SyncError::UnknownAccount(1));
                    }
                    tokio::time::sleep(Duration::from_secs(2)).await;
                    Ok(Some("Preview".into()))
                }
            },
        )
        .await;
        assert_eq!(called, ["0", "1", "2"]);
        assert_eq!(start.elapsed(), Duration::from_secs(3));
    }

    #[tokio::test(start_paused = true)]
    async fn previews_ready_before_the_deadline_survive_a_later_timeout() {
        let targets = ["first", "slow"]
            .into_iter()
            .map(|id| Target {
                account_id: 1,
                thread_id: id.into(),
                message_id: Some(id.into()),
            })
            .collect();
        let ready = fill_previews(targets, |target| async move {
            if target.thread_id == "slow" {
                tokio::time::sleep(std::time::Duration::from_secs(4)).await;
            }
            Ok(Some("Ready text".into()))
        })
        .await;
        assert_eq!(ready.len(), 1);
        assert_eq!(ready["first"], "Ready text");
    }

    #[tokio::test]
    async fn the_announced_mail_is_the_new_messages_and_not_their_threads() {
        use mailrs_store::messages::{Change, apply};
        use mailrs_sync::fake::meta;

        let dir = tempfile::tempdir().unwrap();
        let db = mailrs_store::Db::open(&dir.path().join("mail.db")).unwrap();
        let found = db
            .write(|c| {
                let account_id = mailrs_store::accounts::insert_account(c, "me@example.com", 0)?;
                let changes: Vec<Change> = [("a", 1), ("b", 2), ("c", 3)]
                    .into_iter()
                    .map(|(id, at)| {
                        let mut message = meta(id, "t", at, &[]);
                        message.held = mailrs_domain::Memberships::read();
                        Change::Upsert {
                            meta: Box::new(message),
                            generation: 1,
                        }
                    })
                    .collect();
                apply(c, account_id, &changes)?;
                announced(
                    c,
                    account_id,
                    &["c".to_string(), "a".to_string(), "gone".to_string()],
                )
            })
            .await
            .unwrap();
        let ids: Vec<&str> = found.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["a", "c"], "oldest first, and nothing the store lost");
    }

    /// The announcement reads its snapshot, then the mail is read on
    /// another device and the change event arrives before the
    /// notification registers, so it finds nothing to settle. The
    /// notification then goes out from the stale snapshot. The second
    /// look `announce_found` takes after registering is what withdraws
    /// it. Each step here is the production piece the app runs.
    #[tokio::test]
    async fn a_read_landing_while_the_announcement_is_pending_settles_at_the_second_look() {
        use crate::notify::{self, Issued};
        use mailrs_domain::mailbox::keyword;
        use mailrs_domain::{MailboxKind, Membership, RemoteMailbox, Role};
        use mailrs_store::messages::{Change, apply, unread_in_inbox};
        use mailrs_sync::fake::meta;

        let dir = tempfile::tempdir().unwrap();
        let db = mailrs_store::Db::open(&dir.path().join("mail.db")).unwrap();
        let account_id = db
            .write(|c| {
                let account_id = mailrs_store::accounts::insert_account(c, "me@example.com", 0)?;
                mailrs_store::mailboxes::upsert(
                    c,
                    account_id,
                    &RemoteMailbox {
                        id: "INBOX".into(),
                        name: "INBOX".into(),
                        kind: MailboxKind::System,
                        role: Some(Role::Inbox),
                        color: None,
                        hidden: false,
                    },
                )?;
                let mut m = meta("m", "t", 1, &["INBOX", "UNREAD"]);
                m.account_id = account_id;
                apply(
                    c,
                    account_id,
                    &[Change::Upsert {
                        meta: Box::new(m),
                        generation: 1,
                    }],
                )?;
                Ok(account_id)
            })
            .await
            .unwrap();
        let asked = vec!["m".to_string()];
        let snapshot = db
            .read(move |c| announced(c, account_id, &asked))
            .await
            .unwrap();
        assert!(
            snapshot[0].is_unread(),
            "the snapshot the announcement works from"
        );

        db.write(move |c| {
            apply(
                c,
                account_id,
                &[Change::of(
                    "m",
                    Membership::Keyword(keyword::SEEN.into()),
                    true,
                )],
            )
        })
        .await
        .unwrap();
        let mut issued = Issued::default();
        assert!(
            issued.in_threads(account_id, &["t".to_string()]).is_empty(),
            "the change event arrives before the notification registers"
        );

        for notice in notify::notices(
            snapshot,
            true,
            false,
            false,
            crate::settings::NotificationPreviewLength::Medium,
            vec![],
        ) {
            issued.issue("token".into(), notice.target.unwrap(), notice.buttons);
        }
        let asked = issued.in_threads(account_id, &["t".to_string()]);
        let (token, ids) = asked
            .into_iter()
            .next()
            .expect("the notification waits on the message");
        let still = db
            .read(move |c| unread_in_inbox(c, account_id, &ids))
            .await
            .unwrap();
        let asked = issued.in_threads(account_id, &["t".to_string()]);
        assert!(
            issued.settle(&token, &notify::settled_among(&asked[0].1, &still)),
            "the second look withdraws it"
        );
    }

    #[test]
    fn mail_in_the_conversation_on_screen_is_not_announced() {
        use mailrs_sync::fake::meta;

        let m = meta("a", "t1", 1, &[]);
        assert!(in_view(&m, &[Target::thread(1, "t1")]));
        assert!(!in_view(&m, &[]), "no conversation is open");
        assert!(
            !in_view(&m, &[Target::thread(1, "t2")]),
            "another thread is open"
        );
        assert!(
            !in_view(&m, &[Target::thread(2, "t1")]),
            "the same thread id on another account"
        );
        let one = Target {
            account_id: 1,
            thread_id: "t1".into(),
            message_id: Some("b".into()),
        };
        assert!(
            in_view(&m, &[one]),
            "the thread is on screen when one message of it is"
        );
    }

    #[test]
    fn mail_a_rule_moved_or_read_is_not_announced() {
        assert!(still_news(true, true));
        assert!(!still_news(false, true), "a rule moved it out of the Inbox");
        assert!(!still_news(true, false), "a rule marked it read");
    }

    use std::cell::RefCell;

    /// A desk with the store's answers set by the test, and the posts it
    /// was asked for.
    #[derive(Default)]
    struct Fake {
        settings: RefCell<Settings>,
        viewed: RefCell<Vec<Target>>,
        /// What the store holds, by message id.
        rows: RefCell<Vec<MessageMeta>>,
        /// The codes the booking scan accepts, by message id.
        codes: RefCell<HashMap<String, String>>,
        posted: RefCell<Vec<(String, Notice)>>,
        withdrawn: RefCell<Vec<String>>,
        locked: std::cell::Cell<bool>,
        /// Previews and codes asked for.
        fetched: std::cell::Cell<usize>,
    }

    impl Fake {
        fn with(rows: Vec<MessageMeta>) -> Fake {
            let fake = Fake::default();
            fake.settings.borrow_mut().notifications = true;
            *fake.rows.borrow_mut() = rows;
            fake
        }

        /// The mail was read on another device.
        fn read(&self, id: &str) {
            for row in self.rows.borrow_mut().iter_mut().filter(|m| m.id == id) {
                row.held = mailrs_domain::Memberships::read();
            }
        }
    }

    impl Desk for Rc<Fake> {
        fn on(&self) -> bool {
            self.settings.borrow().notifications
        }
        fn settings(&self) -> Settings {
            self.settings.borrow().clone()
        }
        fn viewed(&self) -> Vec<Target> {
            self.viewed.borrow().clone()
        }
        async fn announced(
            &self,
            _: AccountId,
            ids: Vec<String>,
        ) -> Result<Vec<MessageMeta>, String> {
            Ok(self
                .rows
                .borrow()
                .iter()
                .filter(|m| ids.contains(&m.id))
                .cloned()
                .collect())
        }
        fn locked(&self) -> bool {
            self.locked.get()
        }
        async fn previews(&self, _: Vec<Target>, _: usize) -> HashMap<String, String> {
            self.fetched.set(self.fetched.get() + 1);
            HashMap::new()
        }
        async fn code(&self, _: AccountId, id: String) -> Option<String> {
            self.fetched.set(self.fetched.get() + 1);
            self.codes.borrow().get(&id).cloned()
        }
        async fn unread_among(
            &self,
            _: AccountId,
            ids: Vec<String>,
        ) -> Result<HashSet<String>, String> {
            Ok(self
                .rows
                .borrow()
                .iter()
                .filter(|m| {
                    ids.contains(&m.id) && m.is_unread() && m.in_role(mailrs_domain::Role::Inbox)
                })
                .map(|m| m.id.clone())
                .collect())
        }
        async fn message(&self, _: AccountId, id: String) -> Option<MessageMeta> {
            self.rows.borrow().iter().find(|m| m.id == id).cloned()
        }
        fn post(&self, token: &str, notice: &Notice) {
            self.posted
                .borrow_mut()
                .push((token.into(), notice.clone()));
        }
        fn withdraw(&self, token: &str) {
            self.withdrawn.borrow_mut().push(token.into());
        }
    }

    fn unread(id: &str, thread: &str) -> MessageMeta {
        mailrs_sync::fake::meta(id, thread, 1, &["INBOX", "UNREAD"])
    }

    fn run<T>(future: impl Future<Output = T>) -> T {
        futures::executor::block_on(future)
    }

    #[test]
    fn a_muted_inbox_posts_nothing() {
        let mail = unread("a", "t");
        let fake = Rc::new(Fake::with(vec![mail.clone()]));
        fake.settings
            .borrow_mut()
            .muted_inboxes
            .push(mail.account_id);
        let flow = Announcer::new(Rc::clone(&fake));
        run(flow.announce(mail.account_id, vec!["a".into()]));
        assert!(fake.posted.borrow().is_empty());
        fake.settings.borrow_mut().muted_inboxes.clear();
        run(flow.announce(mail.account_id, vec!["a".into()]));
        assert_eq!(fake.posted.borrow().len(), 1);
    }

    #[test]
    fn a_locked_app_posts_one_notice_and_reads_nothing_of_the_mail() {
        let mail = unread("a", "t1");
        let fake = Rc::new(Fake::with(vec![mail.clone(), unread("b", "t2")]));
        fake.locked.set(true);
        let flow = Announcer::new(Rc::clone(&fake));
        run(flow.announce(mail.account_id, vec!["a".into(), "b".into()]));

        let posted = fake.posted.borrow();
        assert_eq!(posted.len(), 1);
        let notice = &posted[0].1;
        assert_eq!(notice.title, "New mail");
        assert_eq!(notice.subtitle, "");
        assert_eq!(notice.body, "Unlock Penguin Mail to see it");
        assert!(notice.buttons.is_empty());
        assert_eq!(fake.fetched.get(), 0, "no preview or code was fetched");
    }

    #[test]
    fn notifications_off_post_nothing() {
        let fake = Rc::new(Fake::with(vec![unread("a", "t")]));
        fake.settings.borrow_mut().notifications = false;
        let flow = Announcer::new(Rc::clone(&fake));
        run(flow.announce(1, vec!["a".into()]));
        assert!(fake.posted.borrow().is_empty());
    }

    #[test]
    fn vips_only_posts_only_vips() {
        let mut friend = unread("friend", "t1");
        friend.from = Some(mailrs_domain::Address {
            name: None,
            email: "friend@example.com".into(),
        });
        let mut other = unread("other", "t2");
        other.from = Some(mailrs_domain::Address {
            name: None,
            email: "other@example.com".into(),
        });
        let fake = Rc::new(Fake::with(vec![friend.clone(), other]));
        {
            let mut settings = fake.settings.borrow_mut();
            settings.notify_vips_only = true;
            settings.toggle_vip("friend@example.com", "Friend");
        }
        let flow = Announcer::new(Rc::clone(&fake));
        run(flow.announce(friend.account_id, vec!["friend".into(), "other".into()]));
        let posted = fake.posted.borrow();
        assert_eq!(posted.len(), 1);
        assert_eq!(
            posted[0]
                .1
                .target
                .as_ref()
                .and_then(|t| t.message_id.as_deref()),
            Some("friend")
        );
    }

    #[test]
    fn four_messages_make_one_summary() {
        let rows: Vec<MessageMeta> = (0..4)
            .map(|n| unread(&format!("m{n}"), &format!("t{n}")))
            .collect();
        let ids: Vec<String> = rows.iter().map(|m| m.id.clone()).collect();
        let fake = Rc::new(Fake::with(rows));
        let flow = Announcer::new(Rc::clone(&fake));
        run(flow.announce(1, ids));
        let posted = fake.posted.borrow();
        assert_eq!(posted.len(), 1, "one summary and not four notices");
        assert!(posted[0].1.target.is_none());
        assert_eq!(posted[0].1.counted.len(), 4);
    }

    #[test]
    fn a_conversation_on_screen_posts_nothing() {
        let mail = unread("a", "t");
        let fake = Rc::new(Fake::with(vec![mail.clone()]));
        *fake.viewed.borrow_mut() = vec![Target::thread(mail.account_id, "t")];
        let flow = Announcer::new(Rc::clone(&fake));
        run(flow.announce(mail.account_id, vec!["a".into()]));
        assert!(fake.posted.borrow().is_empty());
    }

    #[test]
    fn mark_as_read_from_a_notice_reads_the_message() {
        let mail = unread("a", "t");
        let fake = Rc::new(Fake::with(vec![mail.clone()]));
        fake.settings.borrow_mut().notification_buttons = vec![Button::MarkRead, Button::Reply];
        let flow = Announcer::new(Rc::clone(&fake));
        run(flow.announce(mail.account_id, vec!["a".into()]));
        let token = fake.posted.borrow()[0].0.clone();
        let request = flow
            .request(&format!("{token}/mark-read"))
            .expect("the notice offered Mark as Read");
        let carried = run(flow.carry(request.clone()));
        assert!(matches!(
            carried,
            Carry::Act(_, MailAction::Triage(mailrs_sync::TriageAction::MarkRead))
        ));
        // Read elsewhere in the meantime: nothing is left to do.
        fake.read("a");
        assert_eq!(run(flow.carry(request)), Carry::Nothing);
    }

    #[test]
    fn a_click_on_the_body_opens_and_reply_names_the_thread() {
        let mail = unread("a", "t");
        let fake = Rc::new(Fake::with(vec![mail.clone()]));
        fake.settings.borrow_mut().notification_buttons = vec![Button::Reply];
        let flow = Announcer::new(Rc::clone(&fake));
        run(flow.announce(mail.account_id, vec!["a".into()]));
        let token = fake.posted.borrow()[0].0.clone();
        let open = flow.request(&format!("{token}/default")).unwrap();
        assert!(matches!(run(flow.carry(open)), Carry::Open(t) if t.thread_id == "t"));
        let reply = flow.request(&format!("{token}/reply")).unwrap();
        assert!(matches!(
            run(flow.carry(reply)),
            Carry::Reply(t) if t.thread_id == "t" && t.message_id.is_none()
        ));
        assert!(flow.request("not-a-token/default").is_none());
    }

    #[test]
    fn reading_it_elsewhere_withdraws_the_notice() {
        let mail = unread("a", "t");
        let fake = Rc::new(Fake::with(vec![mail.clone()]));
        let flow = Announcer::new(Rc::clone(&fake));
        run(flow.announce(mail.account_id, vec!["a".into()]));
        let token = fake.posted.borrow()[0].0.clone();
        // Still unread: the engine's word about the thread changes nothing.
        run(flow.settle(mail.account_id, &["t".to_string()]));
        assert!(fake.withdrawn.borrow().is_empty());
        fake.read("a");
        run(flow.settle(mail.account_id, &["t".to_string()]));
        assert_eq!(*fake.withdrawn.borrow(), [token]);
    }

    #[test]
    fn a_code_the_scan_accepts_is_copied() {
        let mut mail = unread("a", "t");
        mail.snippet = "Your code is 123456".into();
        let fake = Rc::new(Fake::with(vec![mail.clone()]));
        fake.codes.borrow_mut().insert("a".into(), "123456".into());
        let flow = Announcer::new(Rc::clone(&fake));
        run(flow.announce(mail.account_id, vec!["a".into()]));
        let (token, notice) = fake.posted.borrow()[0].clone();
        assert_eq!(notice.buttons.first(), Some(&Button::CopyCode));
        let request = flow.request(&format!("{token}/copy-code")).unwrap();
        assert_eq!(run(flow.carry(request)), Carry::Copy("123456".into()));
    }
}
