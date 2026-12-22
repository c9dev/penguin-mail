//! Moving, marking and erasing mail. A message sits in one folder, so
//! filing is a move, and a move gives the message a new id. The answer
//! names the new ids, which the engine keeps as the message's remote ref.

use mailrs_domain::Role;
use mailrs_domain::mailbox::keyword::{FLAGGED, SEEN};

use super::{EXCHANGE, Ews, backend};
use crate::services::{Landed, Relocated, Unapplied};
use crate::{BackendError, MailOp};

#[derive(Debug, Clone, PartialEq, Eq)]
enum Destination {
    Role(Role),
    Folder(String),
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Plan {
    read: Option<bool>,
    flagged: Option<bool>,
    to: Option<Destination>,
    destroy: bool,
}

fn plan(ops: &[MailOp]) -> Result<Plan, BackendError> {
    let mut plan = Plan::default();
    for op in ops {
        match op {
            MailOp::Destroy => plan.destroy = true,
            MailOp::SetKeyword { keyword, on } if keyword == SEEN => plan.read = Some(*on),
            MailOp::SetKeyword { keyword, on } if keyword == FLAGGED => plan.flagged = Some(*on),
            // Any other keyword stays on this computer (`split_keywords`).
            MailOp::SetKeyword { .. } => {}
            MailOp::SetCategory { .. } => return Err(BackendError::Unsupported),
            MailOp::AddToMailbox(id) | MailOp::MoveToMailbox(id) => {
                plan.to = Some(Destination::Folder(id.clone()))
            }
            // A message is in one folder; leaving it means a move.
            MailOp::RemoveFromMailbox(_) => {}
            MailOp::MoveToRole(role) => plan.to = Some(Destination::Role(*role)),
        }
    }
    Ok(plan)
}

impl Ews {
    pub(super) async fn write(
        &self,
        messages: &[String],
        ops: &[MailOp],
    ) -> Result<Vec<Relocated>, Unapplied> {
        let refuse = |taken: usize, error: BackendError| Unapplied {
            taken,
            error,
            relocated: Vec::new(),
        };
        let plan = plan(ops).map_err(|e| refuse(0, e))?;
        let batch = EXCHANGE.batch_limit;
        let mut taken = 0;
        let mut relocated = Vec::new();
        for chunk in messages.chunks(batch) {
            match self.write_chunk(chunk, &plan).await {
                Ok(moved) => relocated.extend(moved),
                Err(error) => {
                    return Err(Unapplied {
                        taken,
                        error,
                        relocated,
                    });
                }
            }
            taken += chunk.len();
        }
        Ok(relocated)
    }

    /// Writes one chunk and answers where the server put each message it
    /// moved, under the id it gave it.
    async fn write_chunk(
        &self,
        ids: &[String],
        plan: &Plan,
    ) -> Result<Vec<Relocated>, BackendError> {
        if plan.destroy {
            self.client().delete(ids, true).await.map_err(backend)?;
            return Ok(Vec::new());
        }
        // Marks go before the move, which gives each message a new id.
        if let Some(read) = plan.read {
            self.client().set_read(ids, read).await.map_err(backend)?;
        }
        if let Some(flagged) = plan.flagged {
            self.client()
                .set_flag(ids, flagged)
                .await
                .map_err(backend)?;
        }
        if let Some(to) = &plan.to {
            let folder = match to {
                Destination::Folder(id) => id.clone(),
                Destination::Role(role) => self
                    .known()
                    .roles
                    .get(role)
                    .cloned()
                    .ok_or(BackendError::Unsupported)?,
            };
            let new = self
                .client()
                .move_items(ids, &folder)
                .await
                .map_err(backend)?;
            // The answer lists the new ids in the order sent. Any other
            // count cannot be matched to the messages, so the next look
            // finds them where they are.
            if new.len() != ids.len() {
                tracing::warn!(
                    sent = ids.len(),
                    answered = new.len(),
                    "a move answered another number of ids"
                );
                return Ok(Vec::new());
            }
            return Ok(ids
                .iter()
                .zip(new)
                .map(|(from, id)| Relocated {
                    from: from.clone(),
                    to: Landed::Item {
                        id,
                        mailbox: folder.clone(),
                    },
                })
                .collect());
        }
        Ok(Vec::new())
    }
}
