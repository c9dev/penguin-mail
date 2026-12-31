//! The sender warnings on screen: which messages to judge, what the store
//! answered, and which addresses the reader said they know.

use std::collections::HashMap;

use mailrs_domain::Role;

use super::OpenThread;
use crate::render::sender::Note;
use crate::sender_warning::{Received, Warned, Warning};

impl OpenThread {
    /// Every received message whose body has arrived. The person's own
    /// sent mail and drafts are never judged, and neither is a message in
    /// no mailbox.
    pub fn to_judge(&self) -> Vec<Received> {
        if self.queued.is_some() || self.loose.is_some() {
            return Vec::new();
        }
        self.messages
            .iter()
            .filter(|meta| !meta.in_role(Role::Sent) && !meta.in_role(Role::Drafts))
            .filter_map(|meta| {
                let from = meta.from.as_ref()?;
                let body = self.bodies.get(&meta.id)?.as_ref().ok()?;
                Some(Received {
                    message_id: meta.id.clone(),
                    name: from.name.clone(),
                    email: from.email.clone(),
                    date: meta.date,
                    list: body.list_unsubscribe.is_some() || body.provenance.list == Some(true),
                    forwarded: body.provenance.forwarded == Some(true),
                    headers_read: body.provenance.list.is_some(),
                })
            })
            .collect()
    }

    /// Adds the warnings on screen that `found` lacks, for an answer given
    /// while the senders are being counted.
    pub fn keep_warnings(&self, found: &mut HashMap<String, Warned>) {
        for (id, warned) in &self.warnings {
            found.entry(id.clone()).or_insert_with(|| warned.clone());
        }
    }

    /// Takes what the store now says. A note saying an address is known
    /// stays, with its Undo, though the store no longer doubts it.
    pub fn take_warnings(&mut self, mut found: HashMap<String, Warned>) -> bool {
        for (id, warned) in &self.warnings {
            if self.said_known.contains(&warned.address.to_lowercase()) {
                found.entry(id.clone()).or_insert_with(|| warned.clone());
            }
        }
        let changed = found != self.warnings;
        self.warnings = found;
        changed
    }

    /// The address the warning on `message_id` is about.
    pub fn warned_address(&self, message_id: &str) -> Option<String> {
        Some(self.warnings.get(message_id)?.address.clone())
    }

    /// Notes that the reader said they know the address on `message_id`,
    /// or took that back.
    pub fn take_sender_known(&mut self, message_id: &str, known: bool) {
        let Some(address) = self.warned_address(message_id) else {
            return;
        };
        match known {
            true => self.said_known.insert(address.to_lowercase()),
            false => self.said_known.remove(&address.to_lowercase()),
        };
    }

    /// What the page says above `message_id`.
    pub(super) fn sender_note(&self, message_id: &str) -> Option<Note<'_>> {
        let warned = self.warnings.get(message_id)?;
        Some(Note {
            warned,
            bare: self.bare_warnings,
            // A failed check is about this message, so knowing the
            // address leaves its warning up.
            known: warned.doubt != Warning::Unconfirmed
                && self.said_known.contains(&warned.address.to_lowercase()),
        })
    }
}
