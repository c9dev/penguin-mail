//! The thread run's store and server calls over the core, which the GTK
//! window and `ffi` share: the half of [`Effects`](super::run::Effects)
//! that reads and fetches the thread, with nothing of either window in
//! it. Each frontend answers the rest of the port, the changes to what it
//! shows, itself.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use mailrs_domain::{AccountId, FlagColor, MessageBody, MessageMeta};
use mailrs_store::outbox::Queued;
use mailrs_store::{messages, threads, unsubscribes};

use super::loose::{self, Parsed};
use super::run::Stored;
use super::{Cleaned, ToClean};
use crate::core::{Core, Sync};
use crate::wanted::Answer;

/// Bodies fetched at once when a thread opens. Each one is a 5-unit Gmail
/// call and an account may spend 250 units a second.
pub const BODY_FETCHES: usize = 10;

/// The core, as the thread run reads and fetches through it.
pub struct CoreThread(Rc<Core>);

impl CoreThread {
    pub fn new(core: Rc<Core>) -> CoreThread {
        CoreThread(core)
    }

    fn sync(&self, account_id: AccountId) -> Result<Arc<Sync>, String> {
        self.0
            .account(account_id)
            .ok_or_else(|| "the account has stopped syncing".to_string())
    }

    /// The thread's messages and cached bodies, from the store.
    pub fn stored(
        &self,
        account_id: AccountId,
        thread_id: String,
    ) -> Answer<'_, Result<Stored, String>> {
        Box::pin(async move {
            self.0
                .read(move |c| {
                    let messages = messages::thread_messages(c, account_id, &thread_id)?;
                    let mut bodies = HashMap::new();
                    for meta in &messages {
                        if let Some(body) = read_cached_body(c, account_id, &meta.id)? {
                            bodies.insert(meta.id.clone(), body);
                        }
                    }
                    // The banner offers to leave the newest message's
                    // list, so that sender is the one to look up.
                    let sender = messages.iter().rev().find_map(|m| m.from.as_ref());
                    let left = match sender {
                        Some(from) => unsubscribes::left(c, account_id, &from.email)?.is_some(),
                        None => false,
                    };
                    Ok(Stored {
                        messages,
                        bodies,
                        left,
                    })
                })
                .await
                .map_err(|err| err.to_string())
        })
    }

    /// Stores the whole thread, from the server.
    pub fn ensure_thread(
        &self,
        account_id: AccountId,
        thread_id: String,
    ) -> Answer<'_, Result<(), String>> {
        Box::pin(async move {
            let sync = self.sync(account_id)?;
            self.0
                .call_for(
                    account_id,
                    async move { sync.open_thread(&thread_id).await },
                )
                .await
                .map(|_| ())
                .map_err(|err| err.to_string())
        })
    }

    /// The thread's messages as the store has them now.
    pub fn thread_messages(
        &self,
        account_id: AccountId,
        thread_id: String,
    ) -> Answer<'_, Result<Vec<MessageMeta>, String>> {
        Box::pin(async move {
            self.0
                .read(move |c| messages::thread_messages(c, account_id, &thread_id))
                .await
                .map_err(|err| err.to_string())
        })
    }

    /// Fetches these bodies.
    pub fn bodies(
        &self,
        account_id: AccountId,
        message_ids: Vec<String>,
    ) -> Answer<'_, Vec<(String, Result<MessageBody, String>)>> {
        Box::pin(async move {
            let Ok(sync) = self.sync(account_id) else {
                return Vec::new();
            };
            // A long thread would otherwise fire one Gmail call per message
            // at once, and 30 of them at 5 units each is most of a second's
            // budget. An IMAP account fetches the small bodies together.
            let asked = message_ids.clone();
            let fetched = self
                .0
                .call_for(account_id, async move {
                    Ok::<_, mailrs_sync::SyncError>(
                        sync.bodies_with_delivery(&asked, BODY_FETCHES).await,
                    )
                })
                .await;
            match fetched {
                Ok(bodies) => bodies
                    .into_iter()
                    .map(|(id, body)| (id, body.map_err(|err| err.to_string())))
                    .collect(),
                Err(err) => {
                    let reason = err.to_string();
                    message_ids
                        .into_iter()
                        .map(|id| (id, Err(reason.clone())))
                        .collect()
                }
            }
        })
    }

    /// Cleans on a worker thread. Forty newsletters take the window's
    /// thread tens of milliseconds, during which the window would not
    /// draw. A body this fails to clean comes back as a failed copy,
    /// which the page draws as its text, so it does not stay loading.
    pub fn clean(&self, html: ToClean) -> Answer<'_, HashMap<String, Cleaned>> {
        Box::pin(async move {
            if html.is_empty() {
                return HashMap::new();
            }
            let failed = html.stand_ins();
            self.0
                .call(async move { tokio::task::spawn_blocking(move || html.clean()).await })
                .await
                .unwrap_or_else(|err| {
                    tracing::warn!(error = %err, "could not clean the bodies away from the window");
                    failed.failures()
                })
        })
    }

    /// Reads a loose message's bytes away from the window.
    pub fn parse_loose(&self, raw: Arc<Vec<u8>>) -> Answer<'_, Parsed> {
        Box::pin(async move {
            let shared = Arc::clone(&raw);
            self.0
                .call(
                    async move { tokio::task::spawn_blocking(move || loose::parse(&shared)).await },
                )
                .await
                .unwrap_or_else(|err| {
                    tracing::warn!(error = %err, "could not read the message away from the window");
                    loose::parse(&raw)
                })
        })
    }

    /// The flag colour the store holds for the thread.
    pub fn flag_color(
        &self,
        account_id: AccountId,
        thread_id: String,
    ) -> Answer<'_, Result<Option<FlagColor>, String>> {
        Box::pin(async move {
            self.0
                .read(move |c| threads::get_thread(c, account_id, &thread_id))
                .await
                .map(|summary| summary.and_then(|s| s.flag_color))
                .map_err(|err| err.to_string())
        })
    }

    /// The queued message the outbox holds under this row id.
    pub fn queued(&self, id: i64) -> Answer<'_, Result<Option<Queued>, String>> {
        let outbox = self.0.outbox();
        Box::pin(async move {
            self.0
                .call(async move { outbox.find(id).await })
                .await
                .map_err(|err| err.to_string())
        })
    }
}

fn read_cached_body(
    c: &rusqlite::Connection,
    account_id: AccountId,
    message_id: &str,
) -> mailrs_store::Result<Option<MessageBody>> {
    // Readers cannot write, so this leaves the access time alone; the body
    // fetch that follows records the access.
    // Keep old cached text visible while the thread run fills delivery headers.
    mailrs_store::bodies::peek_body(c, account_id, message_id)
}
