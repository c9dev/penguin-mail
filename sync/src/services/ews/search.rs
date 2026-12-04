//! Searching with FindItem's query string. The neutral query tree prints in
//! the syntax Graph's `$search` reads, which shares its property names and
//! operators with Exchange's Advanced Query Syntax for the terms it can say;
//! a query it cannot say is answered from the store alone, as with IMAP.

use std::collections::{HashSet, VecDeque};

use mailrs_domain::MailSet;
use mailrs_ews::Listing;

use super::{Ews, backend};
use crate::BackendError;
use crate::services::microsoft::search::kql::{self, Place};
use crate::services::{RemoteRef, SearchQuery};

impl Ews {
    pub(super) async fn find(
        &self,
        query: &SearchQuery,
        limit: usize,
    ) -> Result<Vec<RemoteRef>, BackendError> {
        let SearchQuery::Tree(tree) = query else {
            return Err(BackendError::Unsupported);
        };
        let today = chrono::Local::now().date_naive();
        let printed = kql::print_parts(tree, today).map_err(|_| BackendError::Unsupported)?;
        self.synced().await?;
        let mut pages: Vec<VecDeque<String>> = Vec::new();
        for printed in printed {
            let folder = match printed.within {
                None => self.inbox().await?,
                Some(Place::Set(MailSet::Role(role))) => self
                    .known()
                    .roles
                    .get(&role)
                    .cloned()
                    .ok_or(BackendError::Unsupported)?,
                Some(Place::Set(MailSet::Mailbox(id))) => id,
                Some(Place::Set(_)) => return Err(BackendError::Unsupported),
                Some(Place::Named(name)) => {
                    let wanted = name.to_lowercase();
                    self.known()
                        .names
                        .iter()
                        .find(|(_, path)| path.to_lowercase() == wanted)
                        .map(|(id, _)| id.clone())
                        .ok_or(BackendError::Unsupported)?
                }
            };
            // shortcut: a search with no folder named looks in the Inbox
            // only; EWS finds in one folder per call, so every folder would
            // cost a call each.
            let page = self
                .client()
                .list(&Listing {
                    folder: &folder,
                    since: None,
                    unread: false,
                    query: (!printed.kql.is_empty()).then_some(printed.kql.as_str()),
                    offset: 0,
                    max: u32::try_from(limit.clamp(1, 250)).unwrap_or(250),
                })
                .await
                .map_err(backend)?;
            pages.push(page.ids.into_iter().take(limit).collect());
        }
        let mut found = Vec::new();
        let mut seen = HashSet::new();
        while found.len() < limit && pages.iter().any(|page| !page.is_empty()) {
            for page in &mut pages {
                if let Some(id) = page.pop_front()
                    && seen.insert(id.clone())
                {
                    found.push(RemoteRef {
                        thread_id: id.clone(),
                        id,
                    });
                }
                if found.len() == limit {
                    break;
                }
            }
        }
        Ok(found)
    }
}
