//! Metadata, the window and the inbox check, raw messages, and the
//! structure and files of one message.

use std::collections::HashMap;
use std::sync::{Arc, PoisonError};

use mailrs_domain::mailbox::keyword::{DRAFT, FLAGGED, SEEN};
use mailrs_domain::{Address, Memberships, MessageMeta, Role};
use mailrs_ews::{Listing, Message};
use mailrs_mime::Parts;
use mailrs_store::threading::Links;

use super::feed::is_flagged;
use super::{Ews, backend, window_since};
use crate::BackendError;
use crate::services::{Backfill, Found, LIST_PAGE_SIZE, RawMessage, RemoteRef};

/// Messages one metadata or MIME call names.
const BATCH: usize = 50;
const RAW_BATCH: usize = 10;
const MOST_IDS: usize = 20_000;

fn remote_ref(id: String) -> RemoteRef {
    // The server groups no threads here; a message is its own thread id.
    RemoteRef {
        thread_id: id.clone(),
        id,
    }
}

fn address(recipient: &mailrs_ews::Recipient) -> Option<Address> {
    let mailbox = &recipient.mailbox;
    let email = mailbox.email_address.clone().filter(|e| e.contains('@'))?;
    Some(Address {
        name: mailbox.name.clone().filter(|n| !n.is_empty()),
        email,
    })
}

fn links_of(message: &Message) -> Links {
    Links {
        in_reply_to: message.in_reply_to.clone().filter(|v| !v.trim().is_empty()),
        references: message
            .references
            .as_deref()
            .unwrap_or_default()
            .split_whitespace()
            .map(str::to_string)
            .collect(),
    }
}

fn header<'a>(message: &'a Message, name: &str) -> Option<&'a str> {
    message
        .internet_message_headers
        .as_ref()?
        .internet_message_header
        .iter()
        .find(|h| h.header_name.eq_ignore_ascii_case(name))
        .and_then(|h| h.value.as_deref())
}

impl Ews {
    pub(super) fn meta_of(&self, message: &Message) -> Option<MessageMeta> {
        let id = message.item_id.as_ref()?.id.clone();
        let folder = message
            .parent_folder_id
            .as_ref()
            .map(|f| f.id.clone())
            .unwrap_or_default();
        let role = self
            .known()
            .roles
            .iter()
            .find(|(_, f)| **f == folder)
            .map(|(r, _)| *r);
        let mut held = Memberships {
            mailboxes: vec![folder],
            ..Memberships::default()
        };
        if message.is_read == Some(true) {
            held.keywords.push(SEEN.into());
        }
        if is_flagged(message) {
            held.keywords.push(FLAGGED.into());
        }
        if message.is_draft == Some(true) {
            held.keywords.push(DRAFT.into());
        }
        Some(MessageMeta {
            account_id: 0,
            thread_id: id.clone(),
            id,
            rfc822_msgid: message
                .internet_message_id
                .as_deref()
                .map(|m| m.trim().trim_matches(['<', '>']).to_string()),
            from: message.from.as_ref().and_then(address),
            to: message
                .to_recipients
                .iter()
                .flat_map(|r| r.iter())
                .filter_map(address)
                .collect(),
            cc: message
                .cc_recipients
                .iter()
                .flat_map(|r| r.iter())
                .filter_map(address)
                .collect(),
            subject: message.subject.clone().unwrap_or_default(),
            date: message
                .date_time_received
                .as_ref()
                .map(|d| (d.0.unix_timestamp_nanos() / 1_000_000) as i64)
                .unwrap_or_default(),
            // The preview is one paragraph wherever it is shown.
            snippet: message
                .preview
                .as_deref()
                .unwrap_or_default()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" "),
            size: message.size.unwrap_or(0) as i64,
            has_attachments: message.has_attachments.unwrap_or(false),
            held,
            roles: role.into_iter().collect(),
            list_unsubscribe: header(message, "List-Unsubscribe").map(str::to_string),
            one_click: header(message, "List-Unsubscribe-Post")
                .is_some_and(|v| v.to_ascii_lowercase().contains("one-click")),
        })
    }

    pub(super) async fn fetch_metas(&self, ids: Vec<String>) -> Result<Found, BackendError> {
        // A message's role comes from the folder listing.
        self.synced().await?;
        let mut found = Found::default();
        for chunk in ids.chunks(BATCH) {
            let answers = self.client().get_meta(chunk).await.map_err(backend)?;
            let mut seen = Vec::new();
            for message in &answers {
                if let Some(meta) = self.meta_of(message) {
                    found.links.insert(meta.id.clone(), links_of(message));
                    seen.push(meta.id.clone());
                    found.metas.push(meta);
                }
            }
            found
                .gone
                .extend(chunk.iter().filter(|id| !seen.contains(id)).cloned());
        }
        Ok(found)
    }

    /// The window's mail, folder by folder, newest first. The cursor holds
    /// the folder's place in the synced list and the offset in it.
    pub(super) async fn backfill_page(
        &self,
        days: i64,
        cursor: Option<&str>,
    ) -> Result<Backfill, BackendError> {
        let synced = self.synced().await?;
        let (mut at, mut offset): (usize, u32) = match cursor {
            Some(c) => serde_json::from_str(c).map_err(|_| BackendError::StateLost)?,
            None => (0, 0),
        };
        let since = window_since(days);
        loop {
            let Some(folder) = synced.get(at) else {
                return Ok(Backfill {
                    refs: Vec::new(),
                    next: None,
                });
            };
            let page = self
                .client()
                .list(&Listing {
                    folder,
                    since: since.as_deref(),
                    unread: false,
                    query: None,
                    offset,
                    max: LIST_PAGE_SIZE,
                })
                .await
                .map_err(backend)?;
            let done = page.done || page.ids.is_empty();
            let refs: Vec<RemoteRef> = page.ids.into_iter().map(remote_ref).collect();
            let (next_at, next_offset) = match done {
                true => (at + 1, 0),
                false => (at, offset + refs.len() as u32),
            };
            if refs.is_empty() {
                (at, offset) = (next_at, next_offset);
                continue;
            }
            let next = (next_at < synced.len())
                .then(|| serde_json::to_string(&(next_at, next_offset)).unwrap_or_default());
            return Ok(Backfill { refs, next });
        }
    }

    /// One page of a folder, newest first, outside the window. The cursor
    /// is the offset of the next page. `unread` lists the unread mail only.
    pub(super) async fn folder_page(
        &self,
        folder: &str,
        cursor: Option<&str>,
        limit: usize,
        unread: bool,
    ) -> Result<Backfill, BackendError> {
        let offset: u32 = match cursor {
            Some(c) => c.parse().map_err(|_| BackendError::StateLost)?,
            None => 0,
        };
        let page = self
            .client()
            .list(&Listing {
                folder,
                since: None,
                unread,
                query: None,
                offset,
                max: u32::try_from(limit).unwrap_or(u32::MAX),
            })
            .await
            .map_err(backend)?;
        let done = page.done || page.ids.is_empty();
        let next = (!done).then(|| (offset + page.ids.len() as u32).to_string());
        Ok(Backfill {
            refs: page.ids.into_iter().map(remote_ref).collect(),
            next,
        })
    }

    /// Every id in a folder, or in every synced folder, within the window.
    pub(super) async fn ids_in(
        &self,
        days: Option<i64>,
        folder: Option<String>,
    ) -> Result<Vec<RemoteRef>, BackendError> {
        let folders = match folder {
            Some(folder) => vec![folder],
            None => self.synced().await?,
        };
        let since = days.and_then(window_since);
        let mut ids = Vec::new();
        for folder in &folders {
            let mut offset = 0;
            loop {
                let page = self
                    .client()
                    .list(&Listing {
                        folder,
                        since: since.as_deref(),
                        unread: false,
                        query: None,
                        offset,
                        max: 500,
                    })
                    .await
                    .map_err(backend)?;
                offset += page.ids.len() as u32;
                let done = page.done || page.ids.is_empty();
                ids.extend(page.ids.into_iter().map(remote_ref));
                // Refused rather than cut, since a relist sweeps what it lacks.
                if ids.len() > MOST_IDS {
                    return Err(BackendError::Unsupported);
                }
                if done {
                    break;
                }
            }
        }
        Ok(ids)
    }

    pub(super) async fn sent_with(&self, message_id: &str) -> Result<Option<String>, BackendError> {
        self.synced().await?;
        let Some(sent) = self.known().roles.get(&Role::Sent).cloned() else {
            return Ok(None);
        };
        // The copy is the newest thing in Sent Items.
        let page = self
            .client()
            .list(&Listing {
                folder: &sent,
                since: None,
                unread: false,
                query: None,
                offset: 0,
                max: 25,
            })
            .await
            .map_err(backend)?;
        let wanted = message_id.trim_matches(['<', '>']);
        let metas = self.client().get_meta(&page.ids).await.map_err(backend)?;
        Ok(metas.into_iter().find_map(|m| {
            let msgid = m
                .internet_message_id
                .as_deref()?
                .trim()
                .trim_matches(['<', '>']);
            (msgid == wanted).then(|| m.item_id.map(|i| i.id))?
        }))
    }

    pub(super) async fn raws(&self, ids: &[String]) -> Result<Vec<RawMessage>, BackendError> {
        let mut got: HashMap<String, Vec<u8>> = HashMap::new();
        for chunk in ids.chunks(RAW_BATCH) {
            got.extend(self.client().get_mime(chunk).await.map_err(backend)?);
        }
        ids.iter()
            .map(|id| {
                got.remove(id)
                    .map(|bytes| RawMessage {
                        id: id.clone(),
                        bytes,
                    })
                    .ok_or(BackendError::NotFound)
            })
            .collect()
    }

    async fn raw_of(&self, id: &str) -> Result<Arc<Vec<u8>>, BackendError> {
        if let Some((held, bytes)) = &*self.raw.lock().unwrap_or_else(PoisonError::into_inner)
            && held == id
        {
            return Ok(Arc::clone(bytes));
        }
        let bytes = self
            .client()
            .get_mime(&[id.to_string()])
            .await
            .map_err(backend)?
            .into_iter()
            .next()
            .map(|(_, bytes)| Arc::new(bytes))
            .ok_or(BackendError::NotFound)?;
        *self.raw.lock().unwrap_or_else(PoisonError::into_inner) =
            Some((id.to_string(), Arc::clone(&bytes)));
        Ok(bytes)
    }

    pub(super) async fn structure(&self, id: &str) -> Result<Parts, BackendError> {
        let raw = self.raw_of(id).await?;
        mailrs_mime::outline(&raw)
            .map(|(parts, _)| parts)
            .ok_or(BackendError::NotFound)
    }

    pub(super) async fn part(&self, id: &str, path: &str) -> Result<Vec<u8>, BackendError> {
        let raw = self.raw_of(id).await?;
        mailrs_mime::part(&raw, path).ok_or(BackendError::NotFound)
    }
}
