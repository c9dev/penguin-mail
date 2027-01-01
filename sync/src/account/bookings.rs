//! Reading mail for bookings as it arrives: schema.org markup, `.pkpass`
//! files and the account-mail rules, on this computer, with no model.
//!
//! After a tick, the newest likely messages of the last 60 days that no
//! read has finished are fetched in the background, at most 20 a tick, and
//! filed. Filing is one transaction per booking: it finds the booking by
//! its key, lets a newer mail change it, and links the message to it.

use mailrs_domain::Provider;
use mailrs_domain::booking::{
    self, Booking, Kind, Mail, Meta, account, from_pass, from_things, likely, registrable,
};
use mailrs_domain::{AccountId, EpochMillis, MessageBody};
use mailrs_store::{accounts, bodies, bookings, jmap, messages, servers};

use super::AccountSync;
use crate::{BackendError, SyncError, now_millis};

/// Whether arriving mail is read for bookings at all, and whether sign-in
/// alerts and expired codes are filed away as they are read. The window
/// sets them from the preferences.
static READING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
static FILE_AWAY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_reading(on: bool) {
    READING.store(on, std::sync::atomic::Ordering::Relaxed);
}

pub fn set_file_away(on: bool) {
    FILE_AWAY.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// What the preferences last said about reading arriving mail for bookings.
pub fn reading() -> bool {
    READING.load(std::sync::atomic::Ordering::Relaxed)
}

/// What the preferences last said about filing sign-in alerts away.
pub fn file_away() -> bool {
    FILE_AWAY.load(std::sync::atomic::Ordering::Relaxed)
}

/// How far back arrival reading looks.
const REACH: i64 = 60 * 24 * 60 * 60 * 1000;
/// The newest messages one tick looks over.
const SCAN: usize = 300;
/// Bodies one tick fetches for reading.
const FETCHES: usize = 20;
/// Failed fetches before a message is given up on.
const TRIES: i64 = 3;

/// The host the account connects to for mail, which tells whose
/// `Authentication-Results` is the account's own server's.
pub(super) fn receiving_host(
    conn: &rusqlite::Connection,
    account: &mailrs_domain::Account,
) -> mailrs_store::Result<Option<String>> {
    Ok(match account.provider {
        Provider::Imap => servers::load(conn, account.id)?.map(|s| s.imap.host),
        Provider::Pop3 => servers::load_pop3(conn, account.id)?.map(|s| s.pop3.host),
        Provider::Jmap => jmap::load(conn, account.id)?.and_then(|j| host_of(&j.session_url)),
        Provider::Ews => mailrs_store::ews::load(conn, account.id)?.and_then(|e| host_of(&e.url)),
        _ => None,
    })
}

/// The host of a URL, without its scheme, user, port and path.
fn host_of(url: &str) -> Option<String> {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next()?;
    let host = authority.rsplit('@').next()?.split(':').next()?;
    (!host.is_empty()).then(|| host.to_ascii_lowercase())
}

/// Files `found` from one message, and returns the id of each booking the
/// message now carries.
pub(super) fn file(
    conn: &rusqlite::Connection,
    account_id: AccountId,
    message_id: &str,
    found: Vec<Booking>,
) -> mailrs_store::Result<Vec<i64>> {
    let mut filed = Vec::new();
    for (position, mut booking) in found.into_iter().enumerate() {
        let mut existing = bookings::find(conn, account_id, &booking.key)?;
        // A model's answer joins a booking by its exact key only: a trip
        // another sender's mail made is not found by its legs, which would
        // let a stranger's mail change it.
        if existing.is_none()
            && booking.verified
            && booking.source != mailrs_domain::booking::Source::Assistant
            && let (Kind::Flight(trip), Some(code)) = (&booking.kind, booking.key.given())
        {
            let legs: Vec<String> = trip.legs.iter().map(|leg| leg.key()).collect();
            existing = bookings::find_trip(conn, account_id, code, &legs)?;
            if let Some(row) = &existing {
                // The airline writes about a trip a booking site sold: it
                // is that booking, under the key it first had.
                booking.key = row.booking.key.clone();
            }
        }
        let merged = booking::merge(existing.as_ref().map(|r| &r.booking), booking.clone());
        let id = match (&merged, &existing) {
            (Some(next), row) => {
                bookings::save(conn, account_id, row.as_ref().map(|r| r.id), next)?
            }
            (None, Some(row)) => Some(row.id),
            (None, None) => None,
        };
        // Mail about a flight the store already knew says how it is going.
        // A newer mail is read against the booking; an older one, read
        // after a newer, is the schedule the booking now differs from.
        if let (Some(id), Some(row)) = (id, &existing) {
            let known = bookings::statuses(conn, id)?;
            let said = match &merged {
                Some(next) => booking::status::update(&row.booking, next, &booking, &known),
                None if booking.version_at < row.booking.version_at => {
                    booking::status::update(&booking, &row.booking, &row.booking, &known)
                }
                None => Vec::new(),
            };
            for (leg, state) in said {
                bookings::set_status(conn, id, &leg, &state, now_millis())?;
            }
        }
        if let Some(id) = id {
            bookings::link(conn, account_id, message_id, id, position)?;
            filed.push(id);
        }
    }
    Ok(filed)
}

impl AccountSync {
    /// The message's store record, its account and what its markup cannot
    /// vouch for, which is whose domain signed it. `None` for a message
    /// that is gone; the mail is `None` when no registrable domain sent it.
    pub(super) async fn read_context(
        &self,
        message_id: &str,
        body: &MessageBody,
    ) -> Result<
        Option<(
            mailrs_domain::MessageMeta,
            mailrs_domain::Account,
            Option<Mail>,
        )>,
        SyncError,
    > {
        let (account_id, id) = (self.account_id, message_id.to_string());
        let (meta, account, host) = self
            .db
            .read(move |c| {
                let account = accounts::account(c, account_id)?;
                let host = match &account {
                    Some(account) => receiving_host(c, account)?,
                    None => None,
                };
                Ok((
                    messages::by_ids(c, account_id, std::slice::from_ref(&id))?
                        .into_iter()
                        .next(),
                    account,
                    host,
                ))
            })
            .await?;
        let (Some(meta), Some(account)) = (meta, account) else {
            return Ok(None);
        };
        let from = meta
            .from
            .as_ref()
            .map(|a| a.email.as_str())
            .unwrap_or_default();
        let mail = registrable(from).map(|from_domain| Mail {
            verified: booking::verified(
                &booking::Receiver {
                    provider: account.provider,
                    host: host.as_deref(),
                },
                body.provenance.authentication.as_ref(),
                &from_domain,
            ),
            from_domain,
            date: meta.date,
        });
        Ok(Some((meta, account, mail)))
    }

    /// Reads `body` of `message_id` for bookings and files what it finds.
    /// Records the read, so nobody reads the message twice. Returns how
    /// many bookings it filed: none when the message was settled meanwhile.
    pub async fn file_bookings(
        &self,
        message_id: &str,
        body: &MessageBody,
    ) -> Result<usize, SyncError> {
        let account_id = self.account_id;
        let Some((meta, account, mail)) = self.read_context(message_id, body).await? else {
            return Ok(0);
        };
        let from = meta
            .from
            .as_ref()
            .map(|a| a.email.as_str())
            .unwrap_or_default();
        let Some(mail) = mail else {
            return self.record_read(message_id, "none", 0).await.map(|()| 0);
        };
        let mut found = Vec::new();
        if let Some(html) = &body.html {
            found.extend(from_things(&mailrs_mime::markup::things(html), &mail));
        }
        for file in body.attachments.iter().filter(|a| {
            a.filename.to_lowercase().ends_with(".pkpass")
                && a.size <= mailrs_mime::pkpass::MAX_ZIP as i64
        }) {
            match self.attachment(message_id, &file.part_id).await {
                Ok(bytes) => found.extend(
                    mailrs_mime::pkpass::read(&bytes)
                        .iter()
                        .flat_map(|pass| from_pass(pass, &mail)),
                ),
                Err(SyncError::Backend(err)) if err.is_transient() => return Err(err.into()),
                Err(err) => tracing::debug!(account = account_id, %err, "could not read a pass"),
            }
        }
        let links = body
            .html
            .as_deref()
            .map(mailrs_mime::markup::links)
            .unwrap_or_default();
        let text = body
            .text
            .clone()
            .or_else(|| body.html.as_deref().map(mailrs_mime::html::html_to_text))
            .unwrap_or_default();
        found.extend(account::read(
            &mail,
            &account::Text {
                subject: &meta.subject,
                body: &text,
                sender_name: meta
                    .from
                    .as_ref()
                    .and_then(|a| a.name.as_deref())
                    .unwrap_or_default(),
                bulk: body.list_unsubscribe.is_some(),
                links: &links,
            },
            message_id,
        ));
        // The same booking read from the markup and from a pass is one.
        let mut found = booking::group(found);
        found.truncate(16);
        // A sign-in alert, and a code that has already stopped working, are
        // mail nobody needs to keep in the Inbox.
        let file_away = FILE_AWAY.load(std::sync::atomic::Ordering::Relaxed)
            && found.iter().any(|b| match &b.kind {
                Kind::SignIn(_) => true,
                Kind::Code(code) => code.expires.is_some_and(|at| at < now_millis()),
                _ => false,
            });
        let names: Vec<&str> = body
            .attachments
            .iter()
            .map(|a| a.filename.as_str())
            .collect();
        let own = [account.email.clone()];
        // Mail in Junk, Trash, Sent or Drafts is never sent to a model.
        let kept_out = [
            mailrs_domain::Role::Junk,
            mailrs_domain::Role::Trash,
            mailrs_domain::Role::Sent,
            mailrs_domain::Role::Drafts,
        ]
        .into_iter()
        .any(|role| meta.in_role(role));
        let asks = !kept_out
            && likely(
                &Meta {
                    from,
                    subject: &meta.subject,
                    own: &own,
                    roles: &[],
                },
                &names,
            );
        let (key, text_id) = (self.account_id, message_id.to_string());
        let written = self
            .db
            .write(move |c| {
                // Another read, or a report, may have settled the message
                // while this one waited for its body.
                let seen = bookings::outcome(c, key, &text_id)?;
                if seen.is_some_and(|(outcome, _)| outcome != "skip" && outcome != "retry") {
                    return Ok(None);
                }
                let filed = file(c, key, &text_id, found)?;
                let outcome = match (filed.len(), asks) {
                    (0, true) => "ask",
                    (0, false) => "none",
                    _ => "markup",
                };
                bookings::record(c, key, &text_id, outcome, 0, now_millis())?;
                // The rows that show these bookings, in this thread and in
                // any other that an earlier mail about them sits in.
                Ok(Some((filed.len(), bookings::threads_of(c, key, &filed)?)))
            })
            .await?;
        let Some((filed, threads)) = written else {
            return Ok(0);
        };
        if filed > 0 {
            tracing::debug!(account = account_id, filed, "filed bookings from a message");
            self.emit_threads(threads);
        }
        if file_away && meta.in_role(mailrs_domain::Role::Inbox) {
            self.triage_thread(&meta.thread_id, &crate::TriageAction::Archive)
                .await?;
        }
        Ok(filed)
    }

    pub(super) async fn record_read(
        &self,
        message_id: &str,
        outcome: &'static str,
        tries: i64,
    ) -> Result<(), SyncError> {
        let (account_id, id) = (self.account_id, message_id.to_string());
        self.db
            .write(move |c| bookings::record(c, account_id, &id, outcome, tries, now_millis()))
            .await?;
        Ok(())
    }

    /// A body to read: the stored one when it carries what the provider
    /// said about the signature, else a fresh one, which is stored too.
    pub(super) async fn body_to_read(&self, message_id: &str) -> Result<MessageBody, SyncError> {
        let (account_id, key) = (self.account_id, message_id.to_string());
        let cached = self
            .db
            .read(move |c| bodies::peek_body(c, account_id, &key))
            .await?;
        if let Some(body) = cached.filter(|b| b.provenance.authentication.is_some()) {
            return Ok(body);
        }
        // An account whose mail lives in the store has no server to ask:
        // read the message it holds, and leave the store's body alone.
        if self.mail.capabilities().local_mailboxes {
            return Ok(mailrs_mime::read(&self.raw(message_id).await?));
        }
        let (body, complete) = self.download_body(message_id, false).await?;
        if !complete {
            return Err(BackendError::IncompleteBody.into());
        }
        self.store_body(message_id, &body, now_millis(), true)
            .await?;
        Ok(body)
    }

    /// Reads the newest likely messages nobody has read for bookings yet.
    /// Returns whether more wait. A transient or sign-in failure leaves the
    /// message untried so the engine's backoff can retry it.
    pub(crate) async fn bookings_step(&self) -> Result<bool, SyncError> {
        if !READING.load(std::sync::atomic::Ordering::Relaxed) {
            return Ok(false);
        }
        let local = self.mail.capabilities().local_mailboxes;
        // Offline fetches fail for no fault of the message, so they are not
        // counted: wait for the network.
        if !local && !self.network_available() {
            return Ok(false);
        }
        let account_id = self.account_id;
        let since = now_millis() - REACH;
        let (account, candidates) = self
            .db
            .read(move |c| {
                Ok((
                    accounts::account(c, account_id)?,
                    bookings::candidates(c, account_id, since, SCAN)?,
                ))
            })
            .await?;
        let Some(account) = account else {
            return Ok(false);
        };
        let own = [account.email.clone()];
        let mut todo = Vec::new();
        let mut skipped = Vec::new();
        let mut more = false;
        for candidate in candidates {
            let meta = Meta {
                from: &candidate.from,
                subject: &candidate.subject,
                own: &own,
                roles: &[],
            };
            let names: Vec<&str> = candidate.attachments.iter().map(String::as_str).collect();
            if !likely(&meta, &names) {
                // The names of its files are not known until its body is
                // stored, so a message with files stays unmarked until then.
                if !(candidate.has_attachments && candidate.attachments.is_empty()) {
                    skipped.push(candidate.id);
                }
            } else if todo.len() < FETCHES {
                todo.push(candidate);
            } else {
                more = true;
            }
        }
        if !skipped.is_empty() {
            self.db
                .write(move |c| {
                    bookings::record_many(c, account_id, &skipped, "skip", now_millis())
                })
                .await?;
        }
        // Oldest first, so a later mail finds the booking an earlier one
        // filed and marks what it changed.
        todo.sort_by_key(|candidate| candidate.date);
        for candidate in todo {
            match self.body_to_read(&candidate.id).await {
                Ok(body) => {
                    self.file_bookings(&candidate.id, &body).await?;
                }
                Err(SyncError::Store(err)) => return Err(err.into()),
                Err(SyncError::Backend(
                    err @ (BackendError::NeedsReauth | BackendError::NeedsPermission),
                )) => return Err(err.into()),
                Err(err) => {
                    // A failure counts as a try, transient or not, so a body
                    // that will not come cannot hold the step up for ever.
                    let tries = candidate.tries + 1;
                    tracing::warn!(account = account_id, %err, tries, "could not fetch a body to read for bookings");
                    let outcome = if tries >= TRIES { "failed" } else { "retry" };
                    self.record_read(&candidate.id, outcome, tries).await?;
                    // The server is struggling: leave the rest for the next tick.
                    if matches!(&err, SyncError::Backend(e) if e.is_transient()) {
                        break;
                    }
                }
            }
        }
        // The assistant reads what the markup and the rules left, when the
        // reader has turned it on.
        let asking = match super::reader::reader() {
            Some(reader) => self.assistant_step(reader.as_ref()).await?,
            None => false,
        };
        Ok(more || asking)
    }

    /// The booking cards of an open thread: files what its bodies hold when
    /// no read has looked at their messages yet, so mail opened before the
    /// arrival step reached it still gets its cards, then answers the
    /// newest message of the thread that carries bookings, with them.
    pub async fn open_bookings(
        &self,
        thread_id: &str,
        bodies: Vec<(String, std::sync::Arc<MessageBody>)>,
    ) -> Result<Option<(String, Vec<bookings::Row>)>, SyncError> {
        let reader = super::reader::reader();
        self.open_bookings_with(thread_id, bodies, reader.as_deref())
            .await
    }

    pub(crate) async fn open_bookings_with(
        &self,
        thread_id: &str,
        bodies: Vec<(String, std::sync::Arc<MessageBody>)>,
        reader: Option<&dyn super::reader::BookingReader>,
    ) -> Result<Option<(String, Vec<bookings::Row>)>, SyncError> {
        let account_id = self.account_id;
        for (message_id, body) in bodies {
            let id = message_id.clone();
            let seen = self
                .db
                .read(move |c| bookings::outcome(c, account_id, &id))
                .await?;
            // The arrival step skips mail that does not look like a booking,
            // but an opened body is here already, so it is read after all.
            if seen.is_none_or(|(outcome, _)| outcome == "skip") {
                self.file_bookings(&message_id, &body).await?;
            }
            // A likely message the markup could not read goes to the
            // assistant now, however old it is: its reader has opened it.
            if let Some(reader) = reader {
                self.read_by_assistant(reader, &message_id, &body).await?;
            }
        }
        let thread = thread_id.to_string();
        Ok(self
            .db
            .read(move |c| {
                let Some(message) = bookings::carrier_in(c, account_id, &thread)? else {
                    return Ok(None);
                };
                let mut rows: Vec<_> = bookings::for_message(c, account_id, &message)?
                    .into_iter()
                    .filter(|row| !row.hidden)
                    .collect();
                bookings::with_synced(c, &mut rows)?;
                bookings::with_status(c, &mut rows)?;
                Ok(Some((message, rows)))
            })
            .await?)
    }

    /// The code a notification may offer to copy: the one the booking scan
    /// accepted for `message_id`, which means its sender signed the mail,
    /// and which has not run out. A message nobody has scanned yet is
    /// scanned first, since the notification comes before the arrival
    /// step. `None` when cards are off, the mail has no accepted code, or
    /// the body cannot be fetched now.
    pub async fn notice_code(&self, message_id: &str) -> Option<String> {
        if !READING.load(std::sync::atomic::Ordering::Relaxed) {
            return None;
        }
        let (account_id, id) = (self.account_id, message_id.to_string());
        let seen = self
            .db
            .read(move |c| bookings::outcome(c, account_id, &id))
            .await
            .ok()?;
        if seen.is_none_or(|(outcome, _)| outcome == "skip") {
            let body = self.body(message_id).await.ok()?;
            self.file_bookings(message_id, &body).await.ok()?;
        }
        let id = message_id.to_string();
        let rows = self
            .db
            .read(move |c| bookings::for_message(c, account_id, &id))
            .await
            .ok()?;
        let now = now_millis();
        rows.into_iter()
            .filter(|row| !row.hidden)
            .find_map(|row| match row.booking {
                Booking {
                    verified: true,
                    kind: Kind::Code(code),
                    ..
                } if code.expires.is_none_or(|at| at > now) => Some(code.code),
                _ => None,
            })
    }

    /// Hides booking `id`: its cards and its list mark go, and the store
    /// keeps what it knows.
    pub async fn hide_booking(&self, id: i64) -> Result<(), SyncError> {
        let account_id = self.account_id;
        let threads = self
            .db
            .write(move |c| {
                bookings::set_hidden(c, id, true)?;
                bookings::threads_of(c, account_id, &[id])
            })
            .await?;
        self.emit_threads(threads);
        Ok(())
    }

    /// The booking `id` as the store holds it.
    pub async fn booking(&self, id: i64) -> Result<Option<Booking>, SyncError> {
        Ok(self
            .db
            .read(move |c| bookings::get(c, id))
            .await?
            .map(|row| row.booking))
    }

    /// The events filed for booking `id`.
    pub async fn booking_events(&self, id: i64) -> Result<Vec<bookings::Filed>, SyncError> {
        Ok(self.db.read(move |c| bookings::events_of(c, id)).await?)
    }

    /// Records that `filed` are the calendar events of booking `id` as of
    /// its version `synced_at`.
    pub async fn booking_filed(
        &self,
        id: i64,
        synced_at: i64,
        filed: Vec<bookings::Filed>,
    ) -> Result<(), SyncError> {
        let account_id = self.account_id;
        self.db
            .write(move |c| bookings::link_events(c, account_id, id, synced_at, &filed))
            .await?;
        Ok(())
    }

    /// Forgets the calendar events of booking `id`.
    pub async fn booking_unfiled(&self, id: i64) -> Result<(), SyncError> {
        self.db
            .write(move |c| bookings::unlink_events(c, id))
            .await?;
        Ok(())
    }

    /// Drops what the store keeps for bookings past their time.
    pub(crate) async fn prune_bookings(&self, now: EpochMillis) -> Result<(), SyncError> {
        self.db.write(move |c| bookings::prune(c, now)).await?;
        Ok(())
    }
}
