//! A POP3 account's mail service. A POP3 server holds one list of messages
//! and nothing else, so this adapter answers every mailbox and message
//! question from the store, which for this account is the mail and not a
//! cache of it: six role mailboxes and the folders a person makes, all
//! kept here. Its one look for new mail is the check (`check.rs`), the
//! only time it opens a POP3 session. Sending goes over SMTP, as an IMAP
//! account's does, and the copy, drafts and every write land in the store.

mod check;

use std::collections::{BTreeSet, VecDeque};
use std::io::Cursor;
use std::ops::RangeInclusive;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use mailrs_domain::mailbox::keyword;
use mailrs_domain::translate::gettext;
use mailrs_domain::{
    AccountId, EpochMillis, IMPORTED_PREFIX, MailSet, MailboxKind, Memberships, MessageMeta,
    RemoteMailbox, RemoveSetting, Role,
};
use mailrs_gmail::LabelColor;
use mailrs_mime::{Parts, Spans};
use mailrs_pop3::{Pop3Api, Pop3Error};
use mailrs_store::messages::{self, Change};
use mailrs_store::threading::Links;
use mailrs_store::threads::{self, ThreadFilter};
use mailrs_store::{Db, StoreError, accounts, local_messages, mailboxes};
use rusqlite::Connection;

use super::imap::submit_over;
use super::{
    Backfill, Changes, Found, IdentityService, KeywordsPage, Landing, Look, Looked, MailBackend,
    MailCapabilities, RawMessage, Relocated, RemoteRef, SearchQuery, SendAsAddress, Submit,
    SyncState, Unapplied, Want,
};
use crate::api::{DraftRef, SavedDraft};
use crate::{BackendError, MailOp, now_millis};

/// The mailboxes a POP3 account has from the start, by id, name and role
/// (spec section 2).
const ROLES: [(&str, &str, Role); 6] = [
    ("inbox", "Inbox", Role::Inbox),
    ("sent", "Sent", Role::Sent),
    ("drafts", "Drafts", Role::Drafts),
    ("trash", "Trash", Role::Trash),
    ("junk", "Junk", Role::Junk),
    ("archive", "Archive", Role::Archive),
];

/// The role mailboxes the place for imported mail has, as the store lists
/// them.
pub(crate) fn place_mailboxes() -> impl Iterator<Item = RemoteMailbox> {
    ROLES
        .iter()
        .filter(|(_, _, role)| in_place(*role))
        .map(|(id, name, role)| role_mailbox(id, name, *role))
}

/// Imported mail has no Inbox, so none of it reaches All Inboxes, and no
/// Sent or Drafts, since nothing is written there.
fn in_place(role: Role) -> bool {
    matches!(role, Role::Trash | Role::Junk | Role::Archive)
}

fn role_mailbox(id: &str, name: &str, role: Role) -> RemoteMailbox {
    RemoteMailbox {
        id: id.to_string(),
        name: name.to_string(),
        kind: MailboxKind::System,
        role: Some(role),
        color: None,
        hidden: false,
    }
}

/// The gap between checks while the window is open, and with only the
/// tray (spec section 3).
const POLL_OPEN: Duration = Duration::from_secs(60);
const POLL_TRAY: Duration = Duration::from_secs(5 * 60);

/// The most messages one change names; the store takes any number.
const BATCH_LIMIT: usize = 1000;

/// How many opened messages keep the spans of their parts.
const OUTLINES_KEPT: usize = 8;

/// What `Pop3::outlined` answers: the copy's length, its parts and their
/// spans, and the part asked for, decoded.
type Streamed = (u64, Parts, Spans, Option<Option<Vec<u8>>>);

/// Where the parts of a message opened lately lie in its stored copy, which
/// was `length` bytes long then.
struct Outlined {
    id: String,
    length: u64,
    spans: Arc<Spans>,
}

/// A new store id for a message made here: a sent copy or a draft.
fn made_here_id() -> String {
    format!("local/{:016x}", rand::random::<u64>())
}

/// What a POP3 account's settings say.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pop3Settings {
    /// The address the account signs in with and sends as.
    pub address: String,
    /// Who runs the server, as people know them.
    pub provider_name: String,
}

/// The message `raw` as the store keeps it, filed in `mailbox` with
/// `keywords`. `received` is when it reached this computer, which stands
/// for the date a server would have given it; with `trust_date`, the
/// message's own Date header stands instead when it is no later.
pub(crate) fn local_meta(
    account_id: AccountId,
    id: &str,
    raw: &[u8],
    mailbox: &str,
    keywords: &[&str],
    received: EpochMillis,
    trust_date: bool,
) -> (MessageMeta, Links) {
    let summary = mailrs_mime::summary(raw);
    let date = match (trust_date, summary.date) {
        (true, Some(date)) if date <= received => date,
        _ => received,
    };
    let meta = MessageMeta {
        account_id,
        id: id.to_string(),
        thread_id: id.to_string(),
        rfc822_msgid: summary.message_id,
        from: summary.from,
        to: summary.to,
        cc: summary.cc,
        subject: summary.subject,
        date,
        snippet: summary.snippet,
        size: i64::try_from(raw.len()).unwrap_or(i64::MAX),
        has_attachments: summary.has_files,
        held: Memberships {
            mailboxes: vec![mailbox.to_string()],
            keywords: keywords.iter().map(|k| k.to_string()).collect(),
            categories: Vec::new(),
        },
        roles: Vec::new(),
        list_unsubscribe: summary.list_unsubscribe,
        one_click: summary
            .list_unsubscribe_post
            .as_deref()
            .is_some_and(|v| v.contains("One-Click")),
    };
    let links = Links {
        in_reply_to: summary.in_reply_to,
        references: summary.references,
    };
    (meta, links)
}

/// Keeps `raw` and its message row in one write, threaded by its links.
/// Answers the threads it touched.
pub(crate) fn keep_local(
    c: &Connection,
    account_id: AccountId,
    meta: MessageMeta,
    links: Links,
    raw: &[u8],
) -> mailrs_store::Result<BTreeSet<String>> {
    local_messages::put(c, account_id, &meta.id, raw)?;
    let generation = accounts::sync_cursor(c, account_id)?.sync_gen;
    let change = Change::UpsertLocal {
        meta: Box::new(meta),
        generation,
        links,
    };
    Ok(messages::apply(c, account_id, &[change])?.threads)
}

/// Asks the next check to remove the downloaded messages among `ids` from
/// the server, when the account removes mail there (spec section 5). A
/// message made here has no server copy.
fn ask_removal(c: &Connection, account_id: AccountId, ids: &[String]) -> mailrs_store::Result<()> {
    if accounts::pop3_remove(c, account_id)? == RemoveSetting::Never {
        return Ok(());
    }
    mailrs_store::pop3::want_removed_of(c, account_id, ids)
}

impl From<Pop3Error> for BackendError {
    fn from(err: Pop3Error) -> Self {
        match err {
            Pop3Error::Network(detail) => BackendError::Offline(detail),
            Pop3Error::Certificate(issue) => BackendError::Certificate(issue),
            Pop3Error::Auth { .. } => BackendError::NeedsReauth,
            Pop3Error::InUse(_) => BackendError::RateLimited(None),
            other @ (Pop3Error::Tls { .. }
            | Pop3Error::Refused(_)
            | Pop3Error::Protocol(_)
            | Pop3Error::Unsupported(_)
            | Pop3Error::TooLarge) => BackendError::Refused(other.to_string()),
        }
    }
}

fn stored(err: StoreError) -> BackendError {
    BackendError::Refused(err.to_string())
}

/// A POP3 account's mail and identity, over SMTP client `S` and POP3
/// client `P`.
pub struct Pop3<S, P> {
    db: Db,
    account_id: AccountId,
    /// The server to send through and to check, both absent for the place
    /// that holds imported mail, which is this same store-only mailbox
    /// with no server behind it.
    smtp: Option<Arc<S>>,
    client: Option<Arc<P>>,
    settings: Arc<Pop3Settings>,
    tray_only: Arc<AtomicBool>,
    /// Held for a whole check. Most POP3 servers lock the maildrop for one
    /// session, so a second check started meanwhile, by the timer or by
    /// Check for Mail, waits here rather than meeting the lock and
    /// failing. It keeps what the last clean check found, so a check that
    /// finds the server as it was can stop at `STAT`.
    checking: Arc<tokio::sync::Mutex<Option<check::Quiet>>>,
    /// The spans of the messages opened last, newest at the back, so a
    /// file asked for after its message opened is read alone.
    outlines: Arc<Mutex<VecDeque<Outlined>>>,
}

impl<S, P> Clone for Pop3<S, P> {
    fn clone(&self) -> Self {
        Pop3 {
            db: self.db.clone(),
            account_id: self.account_id,
            smtp: self.smtp.clone(),
            client: self.client.clone(),
            settings: Arc::clone(&self.settings),
            tray_only: Arc::clone(&self.tray_only),
            checking: Arc::clone(&self.checking),
            outlines: Arc::clone(&self.outlines),
        }
    }
}

impl<S, P> Pop3<S, P> {
    pub fn new(
        db: Db,
        account_id: AccountId,
        smtp: Arc<S>,
        client: Arc<P>,
        settings: Pop3Settings,
    ) -> Self {
        Pop3 {
            smtp: Some(smtp),
            client: Some(client),
            settings: Arc::new(settings),
            ..Pop3::place(db, account_id)
        }
    }

    /// The mailbox of imported mail: Trash, Junk, Archive and folders, with
    /// nothing to check and nothing to send through.
    pub fn place(db: Db, account_id: AccountId) -> Self {
        Pop3 {
            db,
            account_id,
            smtp: None,
            client: None,
            settings: Arc::new(Pop3Settings {
                address: String::new(),
                provider_name: gettext("On This Computer"),
            }),
            tray_only: Arc::default(),
            checking: Arc::default(),
            outlines: Arc::default(),
        }
    }

    pub fn is_place(&self) -> bool {
        self.client.is_none()
    }

    /// The role mailboxes it has.
    fn roles(&self) -> impl Iterator<Item = &'static (&'static str, &'static str, Role)> {
        let place = self.is_place();
        ROLES
            .iter()
            .filter(move |(_, _, role)| !place || in_place(*role))
    }

    fn server(&self) -> Result<&P, BackendError> {
        self.client.as_deref().ok_or(BackendError::Unsupported)
    }

    fn sender(&self) -> Result<&S, BackendError> {
        self.smtp.as_deref().ok_or(BackendError::Unsupported)
    }

    async fn read<T: Send + 'static>(
        &self,
        f: impl FnOnce(&Connection, AccountId) -> mailrs_store::Result<T> + Send + 'static,
    ) -> Result<T, BackendError> {
        let account_id = self.account_id;
        self.db
            .read(move |c| f(c, account_id))
            .await
            .map_err(stored)
    }

    async fn write<T: Send + 'static>(
        &self,
        f: impl FnOnce(&Connection, AccountId) -> mailrs_store::Result<T> + Send + 'static,
    ) -> Result<T, BackendError> {
        let account_id = self.account_id;
        self.db
            .write(move |c| f(c, account_id))
            .await
            .map_err(stored)
    }

    async fn raw(&self, id: &str) -> Result<Vec<u8>, BackendError> {
        let id = id.to_string();
        self.read(move |c, a| local_messages::get(c, a, &id))
            .await?
            .ok_or(BackendError::NotFound)
    }

    /// Keeps the spans of message `id`, whose stored copy is `length`
    /// bytes long.
    fn remember(&self, id: &str, length: u64, spans: Spans) {
        let mut outlines = self.outlines.lock().unwrap_or_else(PoisonError::into_inner);
        outlines.retain(|o| o.id != id);
        if outlines.len() == OUTLINES_KEPT {
            outlines.pop_front();
        }
        outlines.push_back(Outlined {
            id: id.to_string(),
            length,
            spans: Arc::new(spans),
        });
    }

    /// The spans kept for message `id`, with the length its copy had.
    fn remembered(&self, id: &str) -> Option<(u64, Arc<Spans>)> {
        let outlines = self.outlines.lock().unwrap_or_else(PoisonError::into_inner);
        outlines
            .iter()
            .find(|o| o.id == id)
            .map(|o| (o.length, Arc::clone(&o.spans)))
    }

    /// The outline of the stored copy of `id`, read from its blob a piece
    /// at a time, with its length. With `path`, also that part decoded
    /// from the blob when the outline puts it there. `None` when the copy
    /// is gone, cannot be read or cannot be outlined, for the caller to
    /// read it whole.
    async fn outlined(
        &self,
        id: &str,
        path: Option<&str>,
    ) -> Result<Option<Streamed>, BackendError> {
        let (id, path) = (id.to_string(), path.map(str::to_string));
        let read = self
            .read(move |c, a| {
                let Some(mut blob) = local_messages::open(c, a, &id)? else {
                    return Ok(None);
                };
                let length = blob.len() as u64;
                let streamed = (|| {
                    let Some((parts, spans)) = mailrs_mime::outline_from(&mut blob, length)? else {
                        return Ok(None);
                    };
                    let found = match path.as_deref().and_then(|p| spans.get(p)) {
                        Some(span) => Some(mailrs_mime::decode_span(&mut blob, span)?),
                        None => None,
                    };
                    Ok::<_, std::io::Error>(Some((length, parts, spans, found)))
                })();
                Ok(Some(streamed))
            })
            .await?;
        Ok(match read {
            Some(Ok(streamed)) => streamed,
            Some(Err(err)) => {
                tracing::info!(%err, "could not outline a stored copy from its blob");
                None
            }
            None => None,
        })
    }

    /// Part `path` of message `id`, decoded from its stored copy a piece at
    /// a time, when the message was opened lately and the part lies in the
    /// copy as it did then. `None` sends the caller to the whole copy.
    async fn part_alone(&self, id: &str, path: &str) -> Result<Option<Vec<u8>>, BackendError> {
        let Some((length, spans)) = self.remembered(id) else {
            return Ok(None);
        };
        let Some(span) = spans.get(path).cloned() else {
            return Ok(None);
        };
        let id = id.to_string();
        let decoded = self
            .read(move |c, a| {
                let Some(mut blob) = local_messages::open(c, a, &id)? else {
                    return Ok(None);
                };
                // A copy of another length is not the one the spans name.
                if blob.len() as u64 != length {
                    return Ok(None);
                }
                Ok(Some(mailrs_mime::decode_span(&mut blob, &span)))
            })
            .await?;
        match decoded {
            Some(Ok(Some(bytes))) => Ok(Some(bytes)),
            Some(Ok(None)) => Err(BackendError::NotFound),
            // A read that failed partway, as when the message went
            // meanwhile, tries the whole copy instead.
            Some(Err(err)) => {
                tracing::info!(%err, "could not read a part alone from the stored copy");
                Ok(None)
            }
            None => Ok(None),
        }
    }

    fn role_of(id: &str) -> Option<Role> {
        ROLES
            .iter()
            .find(|(role_id, _, _)| *role_id == id)
            .map(|(_, _, role)| *role)
    }

    /// The mailbox `id` as the store lists it.
    async fn listed(&self, id: &str) -> Result<RemoteMailbox, BackendError> {
        let id = id.to_string();
        self.read(move |c, a| Ok(mailboxes::listed(c, a)?.into_iter().find(|m| m.id == id)))
            .await?
            .ok_or(BackendError::NotFound)
    }
}

impl<S: Submit, P: Pop3Api> MailBackend for Pop3<S, P> {
    fn capabilities(&self) -> MailCapabilities {
        MailCapabilities {
            fetches_raw_together: false,
            labels: false,
            server_threads: false,
            files_sent_mail: false,
            categories: false,
            delete_forever: true,
            batch_limit: BATCH_LIMIT,
            // Every keyword stays on this computer, marked local.
            keywords: &[],
            native_search: false,
            paged_mailboxes: false,
            renames: false,
            restates: false,
            tags: false,
            focus: false,
            local_mailboxes: true,
            files_muted_replies: false,
        }
    }

    fn provider_name(&self) -> &str {
        &self.settings.provider_name
    }

    fn person_waiting(&self) -> bool {
        false
    }

    async fn stand_by(&self, wait: Duration) {
        tokio::time::sleep(wait).await;
    }

    fn made_by_person(&self, id: &str) -> bool {
        Self::role_of(id).is_none()
    }

    /// The six role mailboxes, then the folders a person made.
    async fn mailboxes(&self) -> Result<Vec<RemoteMailbox>, BackendError> {
        let mut all: Vec<RemoteMailbox> = self
            .roles()
            .map(|(id, name, role)| role_mailbox(id, name, *role))
            .collect();
        let made = self.read(mailboxes::listed).await?;
        all.extend(
            made.into_iter()
                .filter(|m| Self::role_of(&m.id).is_none() && m.role.is_none()),
        );
        Ok(all)
    }

    /// Nothing changes on a server the account keeps no mailboxes on; the
    /// engine never asks.
    async fn changes(&self, _since: Option<&SyncState>) -> Result<Changes, BackendError> {
        Ok(Changes {
            changes: Vec::new(),
            state: SyncState::new("local"),
        })
    }

    async fn create_mailbox(&self, name: &str) -> Result<RemoteMailbox, BackendError> {
        Ok(RemoteMailbox {
            id: format!("folder/{:016x}", rand::random::<u64>()),
            name: name.to_string(),
            kind: MailboxKind::Folder,
            role: None,
            color: None,
            hidden: false,
        })
    }

    /// The caller stores the answer, and renames the folders nested under
    /// this one itself, since the capabilities say no rename moves them.
    async fn rename_mailbox(&self, id: &str, name: &str) -> Result<RemoteMailbox, BackendError> {
        if Self::role_of(id).is_some() {
            return Err(BackendError::Refused(gettext(
                "Penguin Mail keeps the names of Inbox, Sent, Drafts, Trash, Junk and Archive.",
            )));
        }
        let old = self.listed(id).await?;
        Ok(RemoteMailbox {
            name: name.to_string(),
            ..old
        })
    }

    /// Deletes the mail in the folder with it, as the confirmation says of
    /// any folder; the caller then drops the folder. Mail left in no
    /// mailbox would show nowhere and still fill the disk.
    async fn delete_mailbox(&self, id: &str) -> Result<(), BackendError> {
        if Self::role_of(id).is_some() {
            return Err(BackendError::Refused(gettext(
                "Penguin Mail keeps Inbox, Sent, Drafts, Trash, Junk and Archive.",
            )));
        }
        let set = MailSet::Mailbox(id.to_string());
        self.write(move |c, a| {
            let ids: Vec<String> = messages::held_by(c, a, &set)?.into_iter().collect();
            ask_removal(c, a, &ids)?;
            let deletions: Vec<Change> = ids
                .into_iter()
                .map(|message_id| Change::Erase { message_id })
                .collect();
            messages::apply(c, a, &deletions)?;
            Ok(())
        })
        .await
    }

    /// The colour lives with the mailbox in the store, where the caller
    /// keeps what this answers.
    async fn set_mailbox_color(
        &self,
        id: &str,
        color: &LabelColor,
    ) -> Result<RemoteMailbox, BackendError> {
        let mailbox = self.listed(id).await?;
        Ok(RemoteMailbox {
            color: Some(color.background_color.clone()),
            ..mailbox
        })
    }

    /// The conversations the store holds there, which is all of them.
    async fn mailbox_threads(&self, id: &str) -> Result<u64, BackendError> {
        let set = self.set_of(id);
        let count = self
            .read(move |c, a| threads::count_threads(c, &ThreadFilter::account(a, set)))
            .await?;
        Ok(u64::try_from(count).unwrap_or(0))
    }

    fn follow(&self, _mailbox: &str) -> bool {
        false
    }

    fn set_window_open(&self, open: bool) {
        self.tray_only.store(!open, Ordering::Relaxed);
    }

    /// How often the engine runs a check (spec section 3).
    fn poll_interval(&self) -> Option<Duration> {
        if self.is_place() {
            return None;
        }
        Some(match self.tray_only.load(Ordering::Relaxed) {
            true => POLL_TRAY,
            false => POLL_OPEN,
        })
    }

    /// POP3 cannot say when mail arrives.
    async fn watch(&self) {
        std::future::pending::<()>().await
    }

    /// The check: what is new on the server comes down into the store.
    async fn look_for_mail(&self) -> Look {
        match self.is_place() {
            true => Look::Done(Looked::default()),
            false => Look::Done(self.check().await),
        }
    }

    async fn keywords_in(
        &self,
        _mailbox: &str,
        _uidvalidity: u32,
        _uids: RangeInclusive<u32>,
    ) -> Result<KeywordsPage, BackendError> {
        Ok(KeywordsPage::default())
    }

    async fn uidvalidity(&self, _mailbox: &str) -> Result<Option<u32>, BackendError> {
        Ok(None)
    }

    async fn keywords_stored(
        &self,
        _mailbox: &str,
    ) -> Result<&'static [&'static str], BackendError> {
        Ok(&[])
    }

    /// The store holds everything already, so there is no window to page.
    async fn backfill(&self, _days: i64, _cursor: Option<&str>) -> Result<Backfill, BackendError> {
        Ok(Backfill {
            refs: Vec::new(),
            next: None,
        })
    }

    async fn window_ids(
        &self,
        _days: i64,
        _mailbox: Option<&str>,
    ) -> Result<Vec<RemoteRef>, BackendError> {
        Ok(Vec::new())
    }

    async fn inbox_ids(&self) -> Result<Vec<RemoteRef>, BackendError> {
        Ok(Vec::new())
    }

    /// The caller searches the store itself, which holds every message.
    async fn search(
        &self,
        _query: &SearchQuery,
        _limit: usize,
    ) -> Result<Vec<RemoteRef>, BackendError> {
        Ok(Vec::new())
    }

    /// The store keeps the header with its angle brackets, whichever form
    /// the caller hands in.
    async fn find_sent(&self, message_id: &str) -> Result<Option<String>, BackendError> {
        let message_id = format!("<{}>", message_id.trim().trim_matches(['<', '>']));
        self.read(move |c, a| mailrs_store::pop3::sent_with(c, a, &message_id))
            .await
    }

    /// The stored rows. `append` and `save_draft` write a message's row in
    /// the same write as its bytes, so a raw copy never stands without one;
    /// an id the store lacks is gone.
    async fn fetch(&self, wants: Vec<Want>) -> Result<Found, BackendError> {
        let ids: Vec<String> = wants.into_iter().map(|w| w.id).collect();
        let asked = ids.clone();
        let metas = self
            .read(move |c, a| messages::by_ids(c, a, &asked))
            .await?;
        let gone = ids
            .into_iter()
            .filter(|id| metas.iter().all(|m| &m.id != id))
            .collect();
        Ok(Found {
            metas,
            gone,
            ..Found::default()
        })
    }

    async fn fetch_whole(&self, threads: Vec<String>) -> Result<Found, BackendError> {
        let held = self
            .read(move |c, a| {
                threads
                    .into_iter()
                    .map(|t| Ok((messages::thread_messages(c, a, &t)?, t)))
                    .collect::<mailrs_store::Result<Vec<_>>>()
            })
            .await?;
        let mut found = Found::default();
        for (metas, thread) in held {
            match metas.is_empty() {
                true => found.gone_threads.push(thread),
                false => found.whole.push(metas),
            }
        }
        Ok(found)
    }

    async fn fetch_raw(&self, ids: &[String]) -> Result<Vec<RawMessage>, BackendError> {
        let mut raws = Vec::with_capacity(ids.len());
        for id in ids {
            raws.push(RawMessage {
                id: id.clone(),
                bytes: self.raw(id).await?,
            });
        }
        Ok(raws)
    }

    /// Files a read copy of what the account sent, here.
    async fn append(&self, raw: &[u8], mailbox: &str) -> Result<String, BackendError> {
        let id = made_here_id();
        let (meta, links) = local_meta(
            self.account_id,
            &id,
            raw,
            mailbox,
            &[keyword::SEEN],
            now_millis(),
            true,
        );
        let raw = raw.to_vec();
        self.write(move |c, a| keep_local(c, a, meta, links, &raw))
            .await?;
        Ok(id)
    }

    /// Read from the stored copy without decoding a file, as a server's
    /// structure gives it, and the spans of its parts kept for
    /// `fetch_part`. A full read would decode every file in the message,
    /// three and a half times its size in memory for one large file.
    async fn fetch_structure(&self, id: &str) -> Result<Parts, BackendError> {
        if let Some((length, parts, spans, _)) = self.outlined(id, None).await? {
            self.remember(id, length, spans);
            return Ok(parts);
        }
        let raw = self.raw(id).await?;
        let (parts, spans) = mailrs_mime::outline(&raw).ok_or(BackendError::NotFound)?;
        self.remember(id, raw.len() as u64, spans);
        Ok(parts)
    }

    /// Decodes this part alone. After the message opened, only the part's
    /// own bytes are read from the store; otherwise the copy is read whole
    /// once, to find the part.
    async fn fetch_part(&self, id: &str, path: &str) -> Result<Vec<u8>, BackendError> {
        if let Some(bytes) = self.part_alone(id, path).await? {
            return Ok(bytes);
        }
        if let Some((length, _, spans, Some(found))) = self.outlined(id, Some(path)).await? {
            self.remember(id, length, spans);
            return found.ok_or(BackendError::NotFound);
        }
        let raw = self.raw(id).await?;
        let (_, spans) = mailrs_mime::outline(&raw).ok_or(BackendError::NotFound)?;
        let found = match spans.get(path) {
            Some(span) => mailrs_mime::decode_span(&mut Cursor::new(raw.as_slice()), span)
                .map_err(|err| BackendError::Refused(err.to_string()))?,
            // Inside a forwarded message sent with a transfer encoding,
            // whose parts lie only in its decoded copy.
            None => mailrs_mime::part(&raw, path),
        };
        self.remember(id, raw.len() as u64, spans);
        found.ok_or(BackendError::NotFound)
    }

    fn mailbox_for(&self, role: Role) -> Option<String> {
        self.roles()
            .find(|(_, _, r)| *r == role)
            .map(|(id, _, _)| id.to_string())
    }

    fn set_of(&self, id: &str) -> MailSet {
        match Self::role_of(id) {
            Some(role) => MailSet::Role(role),
            None => MailSet::Mailbox(id.to_string()),
        }
    }

    /// Takes back a message moved out of the place to another account, so
    /// that move can be undone. Nothing else is ever filed here this way.
    async fn land_copy(&self, raw: &[u8], at: &Landing<'_>) -> Result<String, BackendError> {
        if !self.is_place() {
            return Err(BackendError::Unsupported);
        }
        let Some(mailbox) = at.mailboxes.first() else {
            return Err(BackendError::Unsupported);
        };
        let id = match at.was {
            Some(id) => id.to_string(),
            None => format!("{IMPORTED_PREFIX}back/{:016x}", rand::random::<u64>()),
        };
        let keywords: Vec<&str> = at.keywords.iter().map(String::as_str).collect();
        let now = now_millis();
        let (mut meta, links) =
            local_meta(self.account_id, &id, raw, mailbox, &keywords, now, true);
        meta.date = at.at.unwrap_or(meta.date);
        let (raw, kept) = (raw.to_vec(), id.clone());
        self.write(move |c, a| {
            // The folder it left may be gone, and it would be listed nowhere.
            let listed = mailboxes::listed(c, a)?;
            meta.held
                .mailboxes
                .retain(|held| listed.iter().any(|m| m.id == *held));
            if meta.held.mailboxes.is_empty() {
                meta.held.mailboxes.push("archive".to_string());
            }
            // A second import may have brought it back meanwhile.
            if messages::thread_id_of(c, a, &kept)?.is_none() {
                keep_local(c, a, meta, links, &raw)?;
            }
            Ok(())
        })
        .await?;
        Ok(id)
    }

    /// The engine sends this account nothing but Delete Forever, after the
    /// store has every other change. Delete Forever asks the next check to
    /// remove a downloaded message from the server when the account
    /// removes mail there (spec section 5); the caller then deletes the
    /// rows, and the raw copy goes with them.
    async fn apply(
        &self,
        messages: &[String],
        ops: &[MailOp],
    ) -> Result<Vec<Relocated>, Unapplied> {
        if !matches!(ops, [MailOp::Destroy]) {
            return Ok(Vec::new());
        }
        let ids = messages.to_vec();
        self.write(move |c, a| ask_removal(c, a, &ids))
            .await
            .map_err(|error| Unapplied {
                taken: 0,
                error,
                relocated: Vec::new(),
            })?;
        Ok(Vec::new())
    }

    async fn send(&self, raw: &[u8], _thread_id: Option<&str>) -> Result<String, BackendError> {
        submit_over(self.sender()?, &self.settings.address, raw).await
    }

    /// A draft is a message in Drafts, read and marked `$draft`. Saving
    /// again keeps the new copy and drops the old in one write.
    async fn save_draft(
        &self,
        draft_id: Option<&str>,
        raw: &[u8],
        _thread_id: Option<&str>,
    ) -> Result<SavedDraft, BackendError> {
        self.sender()?;
        let id = made_here_id();
        let (meta, links) = local_meta(
            self.account_id,
            &id,
            raw,
            "drafts",
            &[keyword::DRAFT, keyword::SEEN],
            now_millis(),
            true,
        );
        let (old, raw, new) = (draft_id.map(str::to_string), raw.to_vec(), id.clone());
        let thread_id = self
            .write(move |c, a| {
                keep_local(c, a, meta, links, &raw)?;
                if let Some(old) = old {
                    messages::apply(c, a, &[Change::Erase { message_id: old }])?;
                }
                Ok(messages::thread_id_of(c, a, &new)?.unwrap_or_else(|| new.clone()))
            })
            .await?;
        Ok(SavedDraft {
            draft_id: id.clone(),
            message_id: id,
            thread_id,
        })
    }

    async fn send_draft(&self, draft_id: &str) -> Result<String, BackendError> {
        let raw = self.raw(draft_id).await?;
        let sent = submit_over(self.sender()?, &self.settings.address, &raw).await?;
        // The message has gone out, so nothing after this may fail the send:
        // the outbox would send it again.
        if let Err(err) = self.delete_draft(draft_id).await {
            tracing::warn!(%err, "sent the draft, but could not remove it from Drafts");
        }
        Ok(sent)
    }

    async fn delete_draft(&self, draft_id: &str) -> Result<(), BackendError> {
        let id = draft_id.to_string();
        let held = self
            .write(move |c, a| {
                let held = messages::thread_id_of(c, a, &id)?.is_some();
                messages::apply(c, a, &[Change::Erase { message_id: id }])?;
                Ok(held)
            })
            .await?;
        match held {
            true => Ok(()),
            false => Err(BackendError::NotFound),
        }
    }

    async fn list_drafts(&self) -> Result<Vec<DraftRef>, BackendError> {
        let ids = self
            .read(|c, a| messages::held_by(c, a, &MailSet::Role(Role::Drafts)))
            .await?;
        Ok(ids
            .into_iter()
            .map(|id| DraftRef {
                draft_id: id.clone(),
                message_id: id,
            })
            .collect())
    }
}

impl<S: Submit, P: Pop3Api> IdentityService for Pop3<S, P> {
    /// The account's own address; POP3 keeps no list of others.
    async fn identities(&self) -> Result<Vec<SendAsAddress>, BackendError> {
        if self.is_place() {
            return Ok(Vec::new());
        }
        Ok(vec![SendAsAddress {
            email: self.settings.address.clone(),
            name: None,
            signature: String::new(),
            default: true,
        }])
    }
}
