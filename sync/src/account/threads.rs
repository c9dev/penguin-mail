//! What the UI needs when a thread opens: all of its messages and their bodies.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, PoisonError};

use mailrs_domain::booking::Receiver;
use mailrs_domain::security::assess;
use mailrs_domain::{MessageBody, MessageMeta};
use mailrs_store::messages::Change;
use mailrs_store::{accounts, bodies, messages};

use super::AccountSync;
use super::fetch::{Fetched, overtaken};
use super::outbox::raw_batches;
use crate::{BackendError, RAW_LIMIT, SyncError, Want, now_millis};

/// Fetches of one thread before an answer history keeps overtaking is
/// written anyway, adding only what the store lacks.
const FETCH_TRIES: u32 = 3;

/// What one fetch of a thread did.
enum Written {
    Stored {
        changed: bool,
    },
    /// A history replay moved the cursor while Gmail answered.
    Overtaken,
}

/// Whether writing the server's `meta` over the `stored` copy changes what
/// the store reads back. The store keeps each membership once and in
/// order, so a new order from the server is no change and the thread is
/// not announced for it. The roles come from the store's own mailboxes,
/// whatever the fetch said.
fn differs(stored: &MessageMeta, meta: &MessageMeta, local: bool) -> bool {
    let mut written = meta.clone();
    written.held.sort();
    written.roles = stored.roles.clone();
    if local && written.snippet.is_empty() {
        written.snippet = stored.snippet.clone();
    }
    *stored != written
}

impl AccountSync {
    /// Whether the store already holds all of this thread and history has
    /// spoken for the mailbox since. Gmail sends every change through
    /// history, so a recent replay means the stored copy matches, and
    /// opening the thread needs no round trip. A thread the window holds
    /// only in part does not count: history speaks for the messages the
    /// store has, not for older ones it never fetched.
    async fn stored_and_current(&self, thread_id: &str) -> Result<bool, SyncError> {
        // The store is the whole of an account whose mailboxes are local;
        // there is no server to ask.
        if self.mail.capabilities().local_mailboxes {
            return Ok(true);
        }
        let fresh = self
            .caught_up
            .lock()
            .expect("caught up")
            .is_some_and(|at| at.elapsed() < super::FRESH_FOR);
        if !fresh {
            return Ok(false);
        }
        let (account_id, thread) = (self.account_id, thread_id.to_string());
        Ok(self
            .db
            .read(move |c| messages::is_whole(c, account_id, &thread))
            .await?)
    }

    /// Fetches every message of a thread, including ones older than the
    /// window. Deletes the thread locally when Gmail no longer has it.
    /// Announces the thread only when its stored messages or labels changed,
    /// since each announcement makes the UI reload its lists and counts.
    ///
    /// A history replay can finish while Gmail's answer is on its way. The
    /// answer may then be older than what the replay stored, and the replay
    /// has moved the cursor past the change, so no later history would put
    /// it right. When the cursor moved, the thread is fetched again; after
    /// [`FETCH_TRIES`] the answer only adds messages the store lacks.
    pub async fn ensure_thread(&self, thread_id: &str) -> Result<(), SyncError> {
        if self.stored_and_current(thread_id).await? {
            return Ok(());
        }
        for attempt in 1..=FETCH_TRIES {
            let last = attempt == FETCH_TRIES;
            match self.fetch_thread(thread_id, last).await? {
                Written::Stored { changed } => {
                    if changed {
                        self.emit_threads(BTreeSet::from([thread_id.to_string()]));
                    }
                    return Ok(());
                }
                Written::Overtaken => {
                    tracing::debug!(
                        account = self.account_id,
                        attempt,
                        "history moved while a thread was fetched; fetching it again"
                    );
                }
            }
        }
        Ok(())
    }

    /// One fetch of a thread and its write to the store. With `last`, an
    /// answer overtaken by history still adds the messages the store does
    /// not hold, and leaves the stored ones as history left them.
    async fn fetch_thread(&self, thread_id: &str, last: bool) -> Result<Written, SyncError> {
        // An answer read while a write is on its way would put the mail
        // back where the write took it from.
        let account_id = self.account_id;
        let local = self.local_threads();
        let (_moves, answer) = self
            .mail
            .read_before_moves(|| async {
                if local {
                    self.fetch_stored_thread(thread_id).await
                } else {
                    self.fetch_whole(vec![thread_id.to_string()]).await
                }
            })
            .await;
        let mut answer = answer?;
        let found = answer.whole.pop();
        let thread = thread_id.to_string();
        let raw = Arc::clone(&self.raw);
        self.db
            .write(move |c| {
                let cursor = accounts::sync_cursor(c, account_id)?;
                let overtaken = overtaken(c, account_id, &answer)?;
                if overtaken && !last {
                    return Ok(Written::Overtaken);
                }
                let before = messages::thread_messages(c, account_id, &thread)?;
                match found {
                    Some(metas) => {
                        let mut changed = false;
                        let mut changes = Vec::new();
                        for meta in &metas {
                            let stored = before.iter().find(|m| m.id == meta.id);
                            if overtaken && stored.is_some() {
                                continue;
                            }
                            changed |= stored.is_none_or(|stored| differs(stored, meta, local));
                            if stored.is_some_and(MessageMeta::is_draft) && !meta.is_draft() {
                                raw.lock()
                                    .unwrap_or_else(PoisonError::into_inner)
                                    .drop_message(account_id, &meta.id);
                            }
                            changes.push(answer.placing.upsert(account_id, meta, cursor.sync_gen));
                        }
                        // A message of a local thread that the server no
                        // longer holds. An overtaken answer deletes nothing:
                        // history speaks for what went before the cursor.
                        if !overtaken {
                            for id in &answer.gone {
                                changed |= before.iter().any(|m| &m.id == id);
                                changes.push(Change::Gone {
                                    message_id: id.clone(),
                                });
                            }
                        }
                        changes.push(Change::MarkWhole {
                            thread_id: thread.clone(),
                        });
                        messages::apply(c, account_id, &changes)?;
                        answer.placing.write_refs(c, account_id)?;
                        Ok(Written::Stored { changed })
                    }
                    // History deletes what Gmail deleted before the cursor,
                    // so an overtaken "not found" leaves the store alone.
                    None if overtaken => Ok(Written::Stored { changed: false }),
                    None => {
                        let delete = Change::ThreadGone {
                            thread_id: thread.clone(),
                        };
                        messages::apply(c, account_id, &[delete])?;
                        Ok(Written::Stored {
                            changed: !before.is_empty(),
                        })
                    }
                }
            })
            .await
            .map_err(Into::into)
    }

    /// A thread local threading made, fetched again message by message:
    /// the server keeps no threads, so the store says which messages the
    /// thread holds. A thread the store lacks is one a search listed by
    /// its one message's location, and that message is fetched.
    async fn fetch_stored_thread(&self, thread_id: &str) -> Result<Fetched, SyncError> {
        let (account_id, thread) = (self.account_id, thread_id.to_string());
        let ids: Vec<String> = self
            .db
            .read(move |c| {
                Ok(messages::thread_messages(c, account_id, &thread)?
                    .into_iter()
                    .map(|m| m.id)
                    .collect())
            })
            .await?;
        if ids.is_empty() {
            return self.fetch_whole(vec![thread_id.to_string()]).await;
        }
        let wants = ids
            .into_iter()
            .map(|id| Want {
                id,
                thread_id: Some(thread_id.to_string()),
            })
            .collect();
        let mut fetched = self.fetch(wants).await?;
        // The server names no thread; these messages are in this one, and
        // the comparison with the stored copies reads it.
        for meta in &mut fetched.metas {
            meta.thread_id = thread_id.to_string();
        }
        // The caller reads the thread from `whole` alone, so the metas
        // move there rather than being copied.
        fetched.whole = vec![std::mem::take(&mut fetched.metas)];
        Ok(fetched)
    }

    /// A message body from the cache, or on a miss from the server: raw for
    /// a message under `RAW_LIMIT`, by its structure otherwise. Bodies of
    /// messages that are not stored, and bodies missing a part that failed
    /// to arrive, come back uncached.
    ///
    /// A cache hit reads on the reader pool, so it does not wait behind
    /// backfill writes. Its access time goes to the writer afterwards.
    pub async fn body(&self, message_id: &str) -> Result<MessageBody, SyncError> {
        let account_id = self.account_id;
        let now = now_millis();
        let key = message_id.to_string();
        let cached = self
            .db
            .read(move |c| bodies::peek_body(c, account_id, &key))
            .await?;
        if let Some(body) = cached {
            self.touch_body(message_id, now);
            return Ok(body);
        }
        let (body, complete) = self.download_body_waiting(message_id).await?;
        // A body that lacks a part the server failed to send, such as an
        // invitation's calendar refused by a rate limit, is shown but not
        // kept, so the next opening asks for the part again.
        if complete {
            self.store_body(message_id, &body, now, false).await?;
        }
        Ok(body)
    }

    /// Opening a message fills delivery headers missing from an older cache.
    /// Previews and rules keep using body(), which never refreshes a cache hit.
    pub async fn body_with_delivery(&self, message_id: &str) -> Result<MessageBody, SyncError> {
        let mut body = self.body(message_id).await?;
        if !body.provenance.outer_headers_read() {
            match self.download_body(message_id, true).await {
                Ok((fresh, true)) => {
                    body.provenance.take_outer_headers(&fresh.provenance);
                    self.store_body(message_id, &body, now_millis(), false)
                        .await?;
                }
                Ok((_, false)) => {}
                Err(error) => {
                    tracing::debug!(%error, "delivery headers are unavailable; keeping the cached body")
                }
            }
        }
        Ok(body)
    }

    /// [`AccountSync::body_with_delivery`] for each of `message_ids`, in the
    /// same order. Where one `fetch_raw` carries several messages for about
    /// the cost of one (`MailCapabilities::fetches_raw_together`), the small
    /// messages the store lacks come in a few calls instead of one call
    /// each. Opening a 33-message thread over IMAP took 33 round trips;
    /// it now takes two. A call that fails leaves its messages to be asked
    /// for one by one, so a message the server refuses does not hold back
    /// the others. Everything else goes one message at a time, `alongside`
    /// at once.
    pub async fn bodies_with_delivery(
        &self,
        message_ids: &[String],
        alongside: usize,
    ) -> Vec<(String, Result<MessageBody, SyncError>)> {
        use futures::StreamExt;

        let mut done: HashMap<String, Result<MessageBody, SyncError>> = HashMap::new();
        if self.mail.capabilities().fetches_raw_together {
            self.bodies_together(message_ids, &mut done).await;
        }
        let rest: Vec<String> = message_ids
            .iter()
            .filter(|id| !done.contains_key(id.as_str()))
            .cloned()
            .collect();
        let alone: Vec<(String, Result<MessageBody, SyncError>)> = futures::stream::iter(rest)
            .map(|id| async move {
                let body = self.body_with_delivery(&id).await;
                (id, body)
            })
            .buffered(alongside.max(1))
            .collect()
            .await;
        done.extend(alone);
        message_ids
            .iter()
            .map(|id| {
                let body = done
                    .remove(id)
                    .unwrap_or_else(|| Err(BackendError::NotFound.into()));
                (id.clone(), body)
            })
            .collect()
    }

    /// Fetches together the bodies [`AccountSync::bodies_with_delivery`] can:
    /// messages with no stored body, or one stored before delivery headers
    /// were kept, that are small by their stored size and not in the raw
    /// cache. Each body that arrives and is stored lands in `done`, as
    /// `body_with_delivery` would have made it.
    async fn bodies_together(
        &self,
        message_ids: &[String],
        done: &mut HashMap<String, Result<MessageBody, SyncError>>,
    ) {
        let (account_id, ids) = (self.account_id, message_ids.to_vec());
        let Ok(stored) = self
            .db
            .read(move |c| {
                ids.into_iter()
                    .map(|id| {
                        let cached = bodies::peek_body(c, account_id, &id)?;
                        let size = messages::size_of(c, account_id, &id)?;
                        Ok((id, cached, size))
                    })
                    .collect::<Result<Vec<_>, _>>()
            })
            .await
        else {
            return;
        };
        let wanted: Vec<(String, Option<MessageBody>, i64)> = stored
            .into_iter()
            .filter_map(|(id, cached, size)| {
                let size = size.filter(|s| *s > 0 && *s < RAW_LIMIT)?;
                let usable = cached
                    .as_ref()
                    .is_some_and(|body| body.provenance.outer_headers_read());
                (!usable && self.cached_raw(&id).is_none()).then_some((id, cached, size))
            })
            .collect();
        let sizes: Vec<Option<i64>> = wanted.iter().map(|(_, _, size)| Some(*size)).collect();
        for batch in raw_batches(&sizes) {
            let batch = &wanted[batch];
            // One message alone costs the same either way.
            if batch.len() < 2 {
                continue;
            }
            let ids: Vec<String> = batch.iter().map(|(id, _, _)| id.clone()).collect();
            let Ok(raws) = self.mail.fetch_raw(&ids).await else {
                continue;
            };
            let now = now_millis();
            for ((id, cached, _), raw) in batch.iter().zip(raws) {
                if raw.id != *id {
                    continue;
                }
                let bytes = Arc::new(raw.bytes);
                self.raw.lock().unwrap_or_else(PoisonError::into_inner).put(
                    self.account_id,
                    id.clone(),
                    Arc::clone(&bytes),
                );
                let mut fresh = mailrs_mime::read(&bytes);
                self.doubt(&mut fresh);
                // A body kept from before keeps everything but the delivery
                // headers, as `body_with_delivery` keeps it.
                let body = match cached.clone() {
                    Some(mut kept) => {
                        kept.provenance.take_outer_headers(&fresh.provenance);
                        kept
                    }
                    None => fresh,
                };
                let stored = self.store_body(id, &body, now, false).await;
                done.insert(id.clone(), stored.map(|_| body));
            }
        }
    }

    /// Fetches one body ahead of a read. A cache race counts as success, and
    /// the stored body does not count as read until a person opens it.
    pub(super) async fn prefetch_body(&self, message_id: &str) -> Result<bool, SyncError> {
        let (account_id, key) = (self.account_id, message_id.to_string());
        if self
            .db
            .read(move |c| bodies::peek_body(c, account_id, &key))
            .await?
            .is_some()
        {
            return Ok(true);
        }
        let (body, complete) = self.download_body(message_id, false).await?;
        if !complete {
            return Err(crate::BackendError::IncompleteBody.into());
        }
        self.store_body(message_id, &body, now_millis(), true).await
    }

    /// [`AccountSync::download_body`] for a reader who is waiting on it. A
    /// server that says to slow down, as Gmail does when a long thread asks
    /// for thirty bodies at once, usually means a second or two; the reader
    /// would rather see the message a moment late than an error. A wait the
    /// server names beyond [`crate::error::INLINE_WAIT`] is left to the
    /// caller, and so is the third refusal in a row.
    async fn download_body_waiting(
        &self,
        message_id: &str,
    ) -> Result<(MessageBody, bool), SyncError> {
        let mut refusals = 0;
        loop {
            let error = match self.download_body(message_id, true).await {
                Err(SyncError::Backend(BackendError::RateLimited(wait))) => wait,
                other => return other,
            };
            let wait = error.unwrap_or(crate::error::UNNAMED_WAIT);
            refusals += 1;
            if refusals > crate::error::INLINE_RETRIES || wait > crate::error::INLINE_WAIT {
                return Err(BackendError::RateLimited(error).into());
            }
            tokio::time::sleep(wait).await;
        }
    }

    pub(super) async fn download_body(
        &self,
        message_id: &str,
        read_small_whole: bool,
    ) -> Result<(MessageBody, bool), SyncError> {
        let (mut body, complete) = if read_small_whole && self.small(message_id).await? {
            (mailrs_mime::read(&self.raw(message_id).await?), true)
        } else {
            let parts = self.mail.fetch_structure(message_id).await?;
            (mailrs_mime::body(&parts), !parts.incomplete)
        };
        self.doubt(&mut body);
        Ok((body, complete))
    }

    /// Drops what a message says about its own delivery when it was
    /// imported: no server of this person's wrote any of it.
    fn doubt(&self, body: &mut MessageBody) {
        if self.services.is_place() {
            body.provenance.mailed_by = None;
            body.provenance.signed_by = None;
            body.provenance.encrypted = None;
            body.provenance.authentication = None;
            body.provenance.hops = Vec::new();
        }
    }

    pub(super) async fn store_body(
        &self,
        message_id: &str,
        body: &MessageBody,
        now: i64,
        prefetched: bool,
    ) -> Result<bool, SyncError> {
        let size =
            body.html.as_ref().map_or(0, String::len) + body.text.as_ref().map_or(0, String::len);
        let sweep = self.due_for_eviction(size as i64);
        let (account_id, key, stored, cap) = (
            self.account_id,
            message_id.to_string(),
            body.clone(),
            self.body_cache_bytes,
        );
        self.db
            .write(move |c| {
                if messages::thread_id_of(c, account_id, &key)?.is_none() {
                    return Ok(false);
                }
                match prefetched {
                    true => bodies::put_prefetched_body(c, account_id, &key, &stored, now)?,
                    false => bodies::put_body(c, account_id, &key, &stored, now)?,
                }
                // Judged here, where the account's own server is known.
                if let (Some(account), Some(meta)) = (
                    accounts::account(c, account_id)?,
                    messages::by_ids(c, account_id, std::slice::from_ref(&key))?
                        .into_iter()
                        .next(),
                ) {
                    let host = super::bookings::receiving_host(c, &account)?;
                    let from = meta.from.as_ref().map_or("", |a| a.email.as_str());
                    let receiver = Receiver {
                        provider: account.provider,
                        host: host.as_deref(),
                    };
                    let security = assess(&receiver, from, &stored.provenance);
                    bodies::set_security(c, account_id, &key, security)?;
                }
                if sweep {
                    bodies::evict_bodies(c, cap)?;
                }
                match prefetched {
                    true => Ok(bodies::peek_body(c, account_id, &key)?.is_some()),
                    false => Ok(true),
                }
            })
            .await
            .map_err(Into::into)
    }

    /// Whether storing `size` more bytes of body calls for an eviction
    /// pass. Each pass sums every stored body, so it runs on the first
    /// body stored and then once every sixty-fourth of the cache written
    /// since, which lets the cache run over its cap by that much per
    /// account at most.
    fn due_for_eviction(&self, size: i64) -> bool {
        let mut unswept = self.unswept.lock().expect("unswept bytes poisoned");
        let written = unswept.map_or(i64::MAX, |bytes| bytes.saturating_add(size));
        if written >= (self.body_cache_bytes / 64).max(1) {
            *unswept = Some(0);
            true
        } else {
            *unswept = Some(written);
            false
        }
    }

    /// Records a cache hit. Hits that arrive before the writer gets to the
    /// first one share its transaction. A lost access time only makes that
    /// body look older to eviction, so failures are logged and dropped.
    fn touch_body(&self, message_id: &str, now: i64) {
        let mut touched = self.touched.lock().expect("touched bodies poisoned");
        touched.push((message_id.to_string(), now));
        if touched.len() > 1 {
            return;
        }
        let (db, account_id) = (self.db.clone(), self.account_id);
        let (pending, unsent) = (Arc::clone(&self.touched), Arc::clone(&self.touched));
        tokio::spawn(async move {
            let written = db
                .write(move |c| {
                    let reads =
                        std::mem::take(&mut *pending.lock().expect("touched bodies poisoned"));
                    bodies::touch_bodies(c, account_id, &reads)
                })
                .await;
            if let Err(err) = written {
                // Empty the list so the next hit schedules a new write.
                unsent.lock().expect("touched bodies poisoned").clear();
                tracing::debug!(error = %err, "could not record body reads");
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::differs;

    #[test]
    fn a_cached_preview_is_not_a_change_in_local_headers() {
        let mut stored = crate::fake::meta("m", "t", 1, &["INBOX"]);
        stored.snippet = "A saved preview".into();
        let mut fetched = stored.clone();
        fetched.snippet.clear();
        assert!(!differs(&stored, &fetched, true));
        assert!(differs(&stored, &fetched, false));
        fetched.subject = "Changed".into();
        assert!(differs(&stored, &fetched, true));
    }
}
