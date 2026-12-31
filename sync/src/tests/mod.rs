mod actions;
mod auto_reply_offers;
mod basics;
mod bookings;
mod bootstrap;
mod caldav;
mod calendar;
mod calendar_account;
mod calendar_attach;
mod calendar_copy;
mod calendar_create_race;
mod calendar_dropped_told;
mod calendar_edits;
mod calendar_list;
mod calendar_read;
mod calendar_series;
mod calendar_switch;
mod carddav;
mod carry;
mod connect;
mod connector;
mod contacts;
mod engine;
mod event_change;
mod event_types;
mod ews;
mod export;
mod files;
mod feeds;
mod finding;
mod goa_connect;
pub(crate) mod heap;
mod imap;
mod imap_services;
mod import;
mod incremental;
mod invitations;
mod jmap;
mod labels;
mod local_rules;
mod log_lines;
mod mailbox;
mod microsoft;
mod mixed_providers;
mod muted_replies;
mod newsletters;
mod outbox;
mod outgoing_heap;
mod parity;
mod pop3;
mod pop3_check;
mod pop3_look;
mod priority;
mod quota;
mod read_inbox;
mod reader;
mod rsvp;
mod rule_queue;
mod run_rules_now;
mod search;
mod security;
mod senders;
mod settings;
mod sieve;
mod store_mail;
mod stored_listing;
mod structure;
mod switch;
mod thread_open;
mod triage;
mod undo;
mod window;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use mailrs_domain::{
    AccountId, ChangeEvent, MailSet, MailboxKind, MessageMeta, RemoteMailbox, ThreadSummary,
};
use mailrs_store::threads::{self, ThreadFilter};
use mailrs_store::{Db, accounts, mailboxes, messages, remote_refs};

use crate::fake::{FakeGmail, FakeImap, FakeOneClick, FakeSmtp};
use crate::{AccountServices, AccountSync, Accounts, AnyMail, ImapSettings};

/// A stored message's memberships as Gmail labels, sorted.
pub(crate) fn labels_of(
    conn: &rusqlite::Connection,
    account_id: AccountId,
    message_id: &str,
) -> mailrs_store::Result<Vec<String>> {
    let held = messages::memberships_of(conn, account_id, &[message_id.to_string()])?;
    Ok(held
        .get(message_id)
        .map(mailrs_gmail::labels::labels)
        .unwrap_or_default())
}

/// An empty message of account 1, for tests of the rules' matching that
/// need no store.
pub(crate) fn meta_for_rules() -> MessageMeta {
    MessageMeta {
        account_id: 1,
        id: String::new(),
        thread_id: String::new(),
        rfc822_msgid: None,
        from: None,
        to: Vec::new(),
        cc: Vec::new(),
        subject: String::new(),
        date: 0,
        snippet: String::new(),
        size: 0,
        has_attachments: false,
        held: Default::default(),
        roles: Vec::new(),
        list_unsubscribe: None,
        one_click: false,
    }
}

/// The accounts a test connects, by id.
pub(crate) struct Connected(pub HashMap<AccountId, Arc<AccountSync>>);

impl Accounts for Connected {
    fn account(&self, account_id: AccountId) -> Option<Arc<AccountSync>> {
        self.0.get(&account_id).cloned()
    }
}

/// One account whose services a test chose, over its own sync, so a
/// module can be handed an account with other services without building
/// a second `AccountSync`.
/// Waits up to two seconds of real time for `done`, for a test of work
/// the code under test spawned and did not await, which reads the store
/// through blocking calls a yield alone does not move past.
pub(crate) async fn eventually(done: impl Fn() -> bool) -> bool {
    for _ in 0..200 {
        if done() {
            return true;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    done()
}

pub(crate) struct ServedBy {
    account_id: AccountId,
    sync: Arc<AccountSync>,
    services: AccountServices,
}

impl ServedBy {
    pub(crate) fn new(
        account_id: AccountId,
        sync: Arc<AccountSync>,
        services: AccountServices,
    ) -> ServedBy {
        ServedBy {
            account_id,
            sync,
            services,
        }
    }
}

impl Accounts for ServedBy {
    fn account(&self, account_id: AccountId) -> Option<Arc<AccountSync>> {
        (account_id == self.account_id).then(|| Arc::clone(&self.sync))
    }

    fn services(&self, account_id: AccountId) -> Option<AccountServices> {
        (account_id == self.account_id).then(|| self.services.clone())
    }
}

pub(crate) struct Harness {
    pub fake: Arc<FakeGmail>,
    pub one_click: Arc<FakeOneClick>,
    pub sync: Arc<AccountSync>,
    pub db: Db,
    pub events: async_channel::Receiver<ChangeEvent>,
    pub account_id: AccountId,
    /// The other end of `events`, for a second sync over the same account.
    sender: async_channel::Sender<ChangeEvent>,
    _dir: tempfile::TempDir,
}

pub(crate) async fn harness() -> Harness {
    harness_with(AccountServices::google).await
}

/// `harness`, with services `services` builds over the fake: a Gmail
/// whose mail service claims other capabilities, for a test of how the
/// engine meets a server unlike Gmail.
pub(crate) async fn harness_with(
    services: impl FnOnce(Arc<FakeGmail>) -> AccountServices,
) -> Harness {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(&dir.path().join("mail.db")).unwrap();
    let account_id = db
        .write(|c| accounts::insert_account(c, "me@example.com", 0))
        .await
        .unwrap();
    assert_eq!(account_id, 1, "fake messages belong to account 1");
    // The first listing has named Gmail's role mailboxes, as it has on any
    // account with mail in the store.
    db.write(move |c| {
        for (id, role) in mailrs_gmail::labels::ROLES {
            let mailbox = RemoteMailbox {
                id: id.into(),
                name: id.into(),
                kind: MailboxKind::System,
                role: Some(role),
                color: None,
                hidden: false,
            };
            mailboxes::upsert(c, account_id, &mailbox)?;
        }
        Ok(())
    })
    .await
    .unwrap();
    let fake = Arc::new(FakeGmail::new());
    let (sender, events) = async_channel::unbounded();
    let sync = Arc::new(
        AccountSync::new(
            account_id,
            services(Arc::clone(&fake)),
            db.clone(),
            sender.clone(),
        )
        .with_retry_max(Duration::from_millis(10)),
    );
    Harness {
        fake,
        one_click: Arc::new(FakeOneClick::default()),
        sync,
        db,
        events,
        account_id,
        sender,
        _dir: dir,
    }
}

impl Harness {
    /// Another sync over the same account and the same Gmail, which gives
    /// up on a busy Gmail after `ceiling` rather than after a minute.
    pub fn sync_with(&self, ceiling: Duration) -> AccountSync {
        AccountSync::new(
            self.account_id,
            AccountServices::google(Arc::clone(&self.fake)),
            self.db.clone(),
            self.sender.clone(),
        )
        .with_retry_max(Duration::from_millis(10))
        .with_wait_ceiling(ceiling)
    }

    pub fn drain(&self) -> Vec<ChangeEvent> {
        let mut events = Vec::new();
        while let Ok(event) = self.events.try_recv() {
            events.push(event);
        }
        events
    }

    /// Thread ids `filter` lists, newest first. Trash and Spam are left
    /// out, as they are for every mail set `ThreadFilter::everything`
    /// starts from.
    async fn thread_ids(&self, filter: ThreadFilter) -> Vec<String> {
        self.db
            .read(move |c| threads::list_threads(c, &filter, 0, 1000))
            .await
            .unwrap()
            .into_iter()
            .map(|t| t.id)
            .collect()
    }

    /// Thread ids in `set`, newest first.
    pub async fn threads(&self, set: MailSet) -> Vec<String> {
        self.thread_ids(ThreadFilter::account(self.account_id, set))
            .await
    }

    /// Every thread in the account, inbox or archived, newest first.
    pub async fn all_threads(&self) -> Vec<String> {
        self.thread_ids(ThreadFilter::everything().in_account(self.account_id))
            .await
    }

    pub async fn thread(&self, thread_id: &str) -> Option<ThreadSummary> {
        let (account_id, thread_id) = (self.account_id, thread_id.to_string());
        self.db
            .read(move |c| threads::get_thread(c, account_id, &thread_id))
            .await
            .unwrap()
    }

    pub async fn labels_of(&self, message_id: &str) -> Vec<String> {
        let (account_id, message_id) = (self.account_id, message_id.to_string());
        self.db
            .read(move |c| labels_of(c, account_id, &message_id))
            .await
            .unwrap()
    }

    pub async fn cursor(&self) -> accounts::SyncCursor {
        let account_id = self.account_id;
        self.db
            .read(move |c| accounts::sync_cursor(c, account_id))
            .await
            .unwrap()
    }

    /// The history id the Google adapter keeps in the account's sync state.
    pub async fn history_id(&self) -> Option<u64> {
        let state = self.cursor().await.state?;
        serde_json::from_str::<serde_json::Value>(&state)
            .ok()?
            .get("history_id")?
            .as_u64()
    }

    /// When a cached body was last read.
    pub async fn accessed_at(&self, message_id: &str) -> i64 {
        let (account_id, message_id) = (self.account_id, message_id.to_string());
        self.db
            .read(move |c| {
                Ok(c.query_row(
                    "SELECT accessed_at FROM bodies WHERE account_id = ?1 AND message_id = ?2",
                    (account_id, message_id),
                    |row| row.get(0),
                )?)
            })
            .await
            .unwrap()
    }

    /// Bootstraps with one page big enough for the whole fake mailbox, then
    /// drops the events that produced.
    pub async fn bootstrap_all(&self) {
        let page_size = self
            .fake
            .with(|s| std::mem::replace(&mut s.page_size, 1000));
        self.sync.bootstrap().await.unwrap();
        self.fake.with(|s| s.page_size = page_size);
        self.drain();
    }
}

pub(crate) struct ImapHarness {
    pub imap: Arc<FakeImap>,
    pub smtp: Arc<FakeSmtp>,
    pub sync: Arc<AccountSync>,
    pub db: Db,
    pub events: async_channel::Receiver<ChangeEvent>,
    pub account_id: AccountId,
    _dir: tempfile::TempDir,
}

/// Settings for a Fastmail account that files no copy of what it sends.
pub(crate) fn fake_settings() -> ImapSettings {
    ImapSettings {
        address: "me@example.com".into(),
        provider_name: "Fastmail".into(),
        files_sent_mail: false,
        window_days: crate::DEFAULT_WINDOW_DAYS,
        all_folders: false,
    }
}

/// A store on disk with one IMAP account and no sync, for tests of what
/// is kept about the account. The directory goes with the tuple.
pub(crate) async fn store_with_imap_account() -> (Db, AccountId, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(&dir.path().join("mail.db")).unwrap();
    let account_id = db
        .write(|c| accounts::insert_account(c, "me@example.com", 0))
        .await
        .unwrap();
    (db, account_id, dir)
}

/// An IMAP account on a fresh fake server.
pub(crate) async fn imap_harness() -> ImapHarness {
    imap_harness_on(FakeImap::new(), fake_settings()).await
}

/// An IMAP account on `imap`, with `settings`. Every look at the feed
/// covers every synced mailbox, so a test sees a change in Sent or Archive
/// at the next `incremental` rather than after the slow poll.
pub(crate) async fn imap_harness_on(imap: FakeImap, settings: ImapSettings) -> ImapHarness {
    let (imap, smtp) = (Arc::new(imap), Arc::new(FakeSmtp::default()));
    let services = AccountServices::imap(Arc::clone(&imap), Arc::clone(&smtp), settings);
    if let AnyMail::Imap(adapter) = &services.mail {
        adapter.look_at_every_mailbox();
    }
    harness_of(imap, smtp, services).await
}

/// [`imap_harness_on`] for a Gmail account whose mail comes over Gmail's
/// IMAP, as `me@example.com`.
pub(crate) async fn gmail_imap_harness_on(imap: FakeImap) -> ImapHarness {
    let (imap, smtp) = (Arc::new(imap), Arc::new(FakeSmtp::default()));
    let (mail, identities) = crate::services::gmail_over_imap(
        Arc::clone(&imap),
        Arc::clone(&smtp),
        "me@example.com",
        crate::DEFAULT_WINDOW_DAYS,
    );
    if let AnyMail::GmailImap(adapter) = &mail {
        adapter.look_at_every_mailbox();
    }
    let services = AccountServices {
        mail,
        calendar: None,
        contacts: None,
        rules: None,
        auto_reply: None,
        identities,
    };
    harness_of(imap, smtp, services).await
}

/// A harness for `services`, served by `imap` and `smtp`, on a new store
/// with one account.
async fn harness_of(
    imap: Arc<FakeImap>,
    smtp: Arc<FakeSmtp>,
    services: AccountServices,
) -> ImapHarness {
    let dir = tempfile::tempdir().unwrap();
    let db = Db::open(&dir.path().join("mail.db")).unwrap();
    let account_id = db
        .write(|c| accounts::insert_account(c, "me@example.com", 0))
        .await
        .unwrap();
    let (sender, events) = async_channel::unbounded();
    let sync = Arc::new(
        AccountSync::new(account_id, services, db.clone(), sender)
            .with_retry_max(Duration::from_millis(10)),
    );
    ImapHarness {
        imap,
        smtp,
        sync,
        db,
        events,
        account_id,
        _dir: dir,
    }
}

impl ImapHarness {
    /// The store's database file.
    pub fn db_path(&self) -> std::path::PathBuf {
        self._dir.path().join("mail.db")
    }

    pub fn drain(&self) -> Vec<ChangeEvent> {
        let mut events = Vec::new();
        while let Ok(event) = self.events.try_recv() {
            events.push(event);
        }
        events
    }

    /// Loads the whole window, as a new account does, and drops the events
    /// that made.
    pub async fn bootstrap(&self) {
        self.sync.bootstrap().await.unwrap();
        while self.sync.backfill_step().await.unwrap() {}
        self.drain();
    }

    /// Every stored message id, sorted.
    pub async fn ids(&self) -> Vec<String> {
        let account_id = self.account_id;
        self.db
            .read(move |c| {
                let mut stmt =
                    c.prepare("SELECT id FROM messages WHERE account_id = ?1 ORDER BY id")?;
                let ids = stmt
                    .query_map([account_id], |row| row.get(0))?
                    .collect::<rusqlite::Result<Vec<String>>>()?;
                Ok(ids)
            })
            .await
            .unwrap()
    }

    /// The stored copy of message `id`.
    pub async fn stored(&self, id: &str) -> Option<MessageMeta> {
        let (account_id, id) = (self.account_id, id.to_string());
        self.db
            .read(move |c| messages::by_ids(c, account_id, &[id]))
            .await
            .unwrap()
            .pop()
    }

    /// The thread the store keeps message `id` in.
    pub async fn thread_of(&self, id: &str) -> Option<String> {
        let (account_id, id) = (self.account_id, id.to_string());
        self.db
            .read(move |c| messages::thread_id_of(c, account_id, &id))
            .await
            .unwrap()
    }

    /// Where the store says message `id` sits on the server now.
    pub async fn location(&self, id: &str) -> Option<String> {
        let (account_id, id) = (self.account_id, id.to_string());
        self.db
            .read(move |c| remote_refs::remotes_of(c, account_id, &[id]))
            .await
            .unwrap()
            .into_values()
            .next()
    }

    /// The account as the app finds it after a restart: the same store
    /// and server, and an adapter that has asked the server nothing yet.
    pub fn restarted(&self) -> AccountSync {
        let services = AccountServices::imap(
            Arc::clone(&self.imap),
            Arc::clone(&self.smtp),
            fake_settings(),
        );
        if let AnyMail::Imap(adapter) = &services.mail {
            adapter.look_at_every_mailbox();
        }
        AccountSync::new(
            self.account_id,
            services,
            self.db.clone(),
            async_channel::unbounded().0,
        )
        .with_retry_max(Duration::from_millis(10))
    }

    /// Whether the adapter still follows `mailbox`.
    pub fn is_followed(&self, mailbox: &str) -> bool {
        match &self.sync.services().mail {
            AnyMail::Imap(adapter) => adapter.is_followed(mailbox),
            _ => false,
        }
    }
}

mod smart_counts;
