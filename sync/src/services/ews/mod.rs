//! The Exchange adapter: mail over Exchange Web Services for an on-premises
//! server, signed in with NTLM, Negotiate or Basic. Each synced folder keeps
//! its EWS sync state in the account's sync state. An item's id is its EWS
//! `ItemId`, which changes when the item moves, so a move shows as a
//! deletion in one folder and a new message in the other. The server groups
//! no threads for us: each message is its own thread id and the store
//! threads by the headers `Found.links` carries.

mod cadence;
mod errors;
mod feed;
mod fetch;
mod folders;
mod outgoing;
mod search;
mod writes;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::RangeInclusive;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use mailrs_domain::mailbox::keyword::{FLAGGED, SEEN};
use mailrs_domain::{MailSet, RemoteMailbox, Role};
use mailrs_ews::EwsClient;
use mailrs_gmail::LabelColor;
use mailrs_mime::Parts;
use tokio::time::Instant;

pub(crate) use errors::backend;

use super::{
    Backfill, Changes, Found, IdentityService, KeywordsPage, MailBackend, MailCapabilities,
    RawMessage, Relocated, RemoteRef, SearchQuery, SendAsAddress, SyncState, Unapplied, Want,
};
use crate::api::{DraftRef, SavedDraft};
use crate::{BackendError, MailOp};

/// What an Exchange account's mail service can do.
const EXCHANGE: MailCapabilities = MailCapabilities {
    fetches_raw_together: true,
    labels: false,
    server_threads: false,
    files_sent_mail: true,
    categories: false,
    delete_forever: true,
    batch_limit: 100,
    keywords: &[SEEN, FLAGGED],
    native_search: false,
    paged_mailboxes: false,
    renames: false,
    restates: true,
    tags: false,
    focus: false,
    local_mailboxes: false,
    files_muted_replies: false,
};

/// What the adapter needs to know about its account.
#[derive(Debug, Clone)]
pub struct EwsSettings {
    pub address: String,
    pub window_days: i64,
}

/// What the adapter learned from its last listing and keeps between looks.
/// Its size follows the account's folders, never its mail.
#[derive(Debug, Default)]
pub(super) struct Known {
    /// A role to its folder's id.
    pub roles: BTreeMap<Role, String>,
    /// A folder's id to its path, `Parent/Child`.
    pub names: HashMap<String, String>,
    /// A folder's id to the messages it holds, and to its unread ones.
    pub totals: HashMap<String, u64>,
    pub unreads: HashMap<String, u64>,
    /// Folders whose counts changed since the last listing.
    pub moved: BTreeSet<String>,
    pub followed: BTreeSet<String>,
    pub listed: bool,
    pub window_open: bool,
    pub last_slow: Option<Instant>,
    pub last_listed: Option<Instant>,
    pub full_check_requested: u64,
    pub full_check_completed: u64,
}

/// A message id and its MIME.
type LastRaw = Option<(String, Arc<Vec<u8>>)>;

#[derive(Clone)]
pub struct Ews {
    client: Arc<EwsClient>,
    settings: Arc<EwsSettings>,
    known: Arc<Mutex<Known>>,
    /// The last message read whole, so a message's structure and then its
    /// files cost one fetch. One message keeps memory low.
    raw: Arc<Mutex<LastRaw>>,
}

pub(super) fn window_since(days: i64) -> Option<String> {
    let days = crate::window_reach(days)?;
    let start = chrono::Utc::now() - chrono::Duration::days(days);
    Some(start.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
}

impl Ews {
    pub fn new(client: Arc<EwsClient>, settings: EwsSettings) -> Self {
        Ews {
            client,
            settings: Arc::new(settings),
            known: Arc::new(Mutex::new(Known::default())),
            raw: Arc::new(Mutex::new(None)),
        }
    }

    pub(super) fn client(&self) -> &EwsClient {
        &self.client
    }

    pub(super) fn known(&self) -> MutexGuard<'_, Known> {
        self.known.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether the server answers and takes the sign-in.
    pub async fn probe(&self) -> Result<(), BackendError> {
        self.client
            .distinguished("inbox")
            .await
            .map(|_| ())
            .map_err(backend)
    }
}

impl MailBackend for Ews {
    fn capabilities(&self) -> MailCapabilities {
        EXCHANGE
    }

    fn provider_name(&self) -> &str {
        "Exchange"
    }

    fn person_waiting(&self) -> bool {
        false
    }

    async fn stand_by(&self, wait: Duration) {
        tokio::time::sleep(wait).await;
    }

    fn made_by_person(&self, id: &str) -> bool {
        !self.known().roles.values().any(|r| r == id)
    }

    async fn mailboxes(&self) -> Result<Vec<RemoteMailbox>, BackendError> {
        self.list_mailboxes().await
    }

    async fn changes(&self, since: Option<&SyncState>) -> Result<Changes, BackendError> {
        self.feed(since).await
    }

    async fn create_mailbox(&self, _: &str) -> Result<RemoteMailbox, BackendError> {
        Err(BackendError::Unsupported)
    }

    async fn rename_mailbox(&self, _: &str, _: &str) -> Result<RemoteMailbox, BackendError> {
        Err(BackendError::Unsupported)
    }

    async fn delete_mailbox(&self, _: &str) -> Result<(), BackendError> {
        Err(BackendError::Unsupported)
    }

    async fn set_mailbox_color(
        &self,
        _: &str,
        _: &LabelColor,
    ) -> Result<RemoteMailbox, BackendError> {
        Err(BackendError::Unsupported)
    }

    async fn mailbox_threads(&self, id: &str) -> Result<u64, BackendError> {
        self.known()
            .totals
            .get(id)
            .copied()
            .ok_or(BackendError::NotFound)
    }

    fn follow(&self, mailbox: &str) -> bool {
        self.known().followed.insert(mailbox.to_string())
    }

    fn reset_follow(&self, mailbox: &str) {
        self.known().followed.remove(mailbox);
    }

    fn reset_connections(&self) {
        self.client.reset();
    }

    fn follows_mailboxes(&self) -> bool {
        true
    }

    fn set_window_open(&self, open: bool) {
        self.known().window_open = open;
    }

    fn check_now(&self) {
        self.check_every_folder();
    }

    fn poll_interval(&self) -> Option<Duration> {
        Some(self.poll_every())
    }

    async fn watch(&self) {
        // Polling only: a streaming subscription needs a listener the server
        // can reach.
        std::future::pending::<()>().await;
    }

    async fn keywords_in(
        &self,
        _: &str,
        _: u32,
        _: RangeInclusive<u32>,
    ) -> Result<KeywordsPage, BackendError> {
        Ok(KeywordsPage::default())
    }

    async fn uidvalidity(&self, _: &str) -> Result<Option<u32>, BackendError> {
        Ok(None)
    }

    async fn keywords_stored(&self, _: &str) -> Result<&'static [&'static str], BackendError> {
        Ok(EXCHANGE.keywords)
    }

    async fn backfill(&self, days: i64, cursor: Option<&str>) -> Result<Backfill, BackendError> {
        self.backfill_page(days, cursor).await
    }

    async fn window_ids(
        &self,
        days: i64,
        mailbox: Option<&str>,
    ) -> Result<Vec<RemoteRef>, BackendError> {
        self.ids_in(Some(days), mailbox.map(str::to_string)).await
    }

    async fn mailbox_page(
        &self,
        mailbox: &str,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<Backfill, BackendError> {
        self.folder_page(mailbox, cursor, limit, false).await
    }

    async fn unread_page(
        &self,
        mailbox: &str,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<Backfill, BackendError> {
        self.folder_page(mailbox, cursor, limit, true).await
    }

    async fn inbox_ids(&self) -> Result<Vec<RemoteRef>, BackendError> {
        let inbox = self.inbox().await?;
        self.ids_in(None, Some(inbox)).await
    }

    async fn search(
        &self,
        query: &SearchQuery,
        limit: usize,
    ) -> Result<Vec<RemoteRef>, BackendError> {
        self.find(query, limit).await
    }

    async fn find_sent(&self, message_id: &str) -> Result<Option<String>, BackendError> {
        self.sent_with(message_id).await
    }

    async fn fetch(&self, wants: Vec<Want>) -> Result<Found, BackendError> {
        self.fetch_metas(wants.into_iter().map(|w| w.id).collect())
            .await
    }

    async fn fetch_whole(&self, threads: Vec<String>) -> Result<Found, BackendError> {
        // A thread is the id of its one message; the store joins the rest.
        let found = self.fetch_metas(threads).await?;
        let whole = found.metas.iter().map(|m| vec![m.clone()]).collect();
        Ok(Found {
            gone_threads: found.gone,
            whole,
            metas: found.metas,
            links: found.links,
            ..Found::default()
        })
    }

    async fn fetch_raw(&self, ids: &[String]) -> Result<Vec<RawMessage>, BackendError> {
        self.raws(ids).await
    }

    async fn append(&self, _: &[u8], _: &str) -> Result<String, BackendError> {
        Err(BackendError::Unsupported)
    }

    async fn fetch_structure(&self, id: &str) -> Result<Parts, BackendError> {
        self.structure(id).await
    }

    async fn fetch_part(&self, id: &str, path: &str) -> Result<Vec<u8>, BackendError> {
        self.part(id, path).await
    }

    fn mailbox_for(&self, role: Role) -> Option<String> {
        self.known().roles.get(&role).cloned()
    }

    fn set_of(&self, id: &str) -> MailSet {
        let role = self
            .known()
            .roles
            .iter()
            .find(|(_, folder)| *folder == id)
            .map(|(r, _)| *r);
        match role {
            Some(role) => MailSet::Role(role),
            None => MailSet::Mailbox(id.to_string()),
        }
    }

    async fn apply(
        &self,
        messages: &[String],
        ops: &[MailOp],
    ) -> Result<Vec<Relocated>, Unapplied> {
        self.write(messages, ops).await
    }

    async fn send(&self, raw: &[u8], _thread_id: Option<&str>) -> Result<String, BackendError> {
        self.send_raw(raw).await
    }

    async fn save_draft(
        &self,
        draft_id: Option<&str>,
        raw: &[u8],
        _thread_id: Option<&str>,
    ) -> Result<SavedDraft, BackendError> {
        self.save(draft_id, raw).await
    }

    async fn send_draft(&self, draft_id: &str) -> Result<String, BackendError> {
        self.send_saved(draft_id).await
    }

    async fn delete_draft(&self, draft_id: &str) -> Result<(), BackendError> {
        self.drop_draft(draft_id).await
    }

    async fn list_drafts(&self) -> Result<Vec<DraftRef>, BackendError> {
        self.drafts().await
    }
}

impl IdentityService for Ews {
    async fn identities(&self) -> Result<Vec<SendAsAddress>, BackendError> {
        Ok(vec![SendAsAddress {
            email: self.settings.address.clone(),
            name: None,
            signature: String::new(),
            default: true,
        }])
    }
}
