//! Opening a draft from Drafts: what Gmail (or another server) holds of it,
//! and what the Send Later queue says about it. A draft the server holds
//! for its hour is called back before the composer may touch it, or the
//! server would send it beside whatever the person does here.

pub mod editing;

use std::sync::Arc;

use mailrs_domain::translate::{gettext, with_reason};
use mailrs_domain::{AccountId, MessageMeta, Target};
use mailrs_store::outbox::Queued;
use mailrs_sync::outbox::Reopened;

use crate::compose::Draft;
use crate::core::{Core, Waiting};

/// A draft ready for a composer, and what the composer must know about it.
#[derive(Debug)]
pub struct Reopening {
    pub draft: Draft,
    /// The row of a held message called back for this composer. Closed
    /// unchanged, the composer hands it back to the server.
    pub reopened: Option<i64>,
    /// The Send Later row the composer holds open. The pass that sends what
    /// is due leaves the row alone until this drops with the composer.
    pub open_row: Option<OpenRow>,
    /// Why the draft shows read-only, and the conversation whose Cancel
    /// Send the banner offers, when the server lets it be canceled.
    pub locked: Option<(String, Option<Target>)>,
    /// The Send Later list changed while this opened.
    pub scheduled_changed: bool,
}

/// A Send Later row a composer holds open. Dropping it lets the queue have
/// the row again, whichever way the composer went.
pub struct OpenRow {
    outbox: Arc<Waiting>,
    id: i64,
}

impl std::fmt::Debug for OpenRow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("OpenRow").field(&self.id).finish()
    }
}

impl Drop for OpenRow {
    fn drop(&mut self) {
        self.outbox.close_composer(self.id);
    }
}

/// Why a draft would not open. Empty `words` has nothing to tell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub words: String,
    /// The Send Later list changed anyway, as when a copy turned out to be
    /// sent or canceled already.
    pub scheduled_changed: bool,
}

/// What a composer opened from Send Later says once the hour its message
/// was to go passes. The row waits for the composer, so nothing went out.
pub fn hour_passed_line() -> String {
    gettext("Its time has passed. Send it now or pick a new time.")
}

/// What a composer says when saving took its message out of Send Later:
/// the draft holds no signature or encryption for the recipients, so it
/// could not go out at its hour as the writer means it to.
pub fn unscheduled_line() -> String {
    gettext("Saved as a draft. Choose Send Later again to send it signed or encrypted.")
}

/// Where opening has got to, between the server's answers.
#[derive(Debug, Default, PartialEq, Eq)]
struct Found {
    /// The message whose bytes the draft is read from.
    source: String,
    draft_id: Option<String>,
    /// The bytes of a copy the Send Later row keeps, which hold the Bcc.
    kept_bytes: Option<Vec<u8>>,
    reopened: Option<i64>,
    locked: Option<(String, Option<Target>)>,
    scheduled_changed: bool,
}

/// What the server said when a held copy was called back, written into
/// `found`; or the refusal, when the copy is not there to open.
fn called_back(
    answer: Reopened,
    row: &Queued,
    account_id: AccountId,
    found: &mut Found,
) -> Result<(), Refusal> {
    match answer {
        Reopened::Free => {}
        Reopened::Draft(now) => {
            found.reopened = Some(now.id);
            found.draft_id.clone_from(&now.draft_id);
            if let Some(message) = now.message_id.clone() {
                found.source = message;
            }
            found.kept_bytes = now.raw;
            found.scheduled_changed = true;
        }
        Reopened::AlreadySent => {
            return Err(Refusal {
                words: gettext("The server had already sent this message."),
                scheduled_changed: true,
            });
        }
        Reopened::Gone => {
            return Err(Refusal {
                words: gettext(
                    "This message was canceled in another app and is no longer in Drafts.",
                ),
                scheduled_changed: true,
            });
        }
        Reopened::Locked { notice, can_cancel } => {
            let target = row.thread_id.clone().map(|thread| Target {
                account_id,
                thread_id: thread,
                message_id: row.message_id.clone(),
            });
            found.locked = Some((notice, target.filter(|_| can_cancel)));
            // The server's copy has no Bcc; the row's bytes do.
            found.kept_bytes.clone_from(&row.raw);
            found.draft_id = None;
        }
    }
    Ok(())
}

/// `refusal` as it stands once the server gave the held copy back: the
/// Send Later list changed, though no composer opens.
fn after(found: &Found, refusal: Refusal) -> Refusal {
    Refusal {
        scheduled_changed: refusal.scheduled_changed || found.scheduled_changed,
        ..refusal
    }
}

/// The draft `message` of the conversation `thread_id`, as a composer can
/// take it. `blank` is a new message from the draft's account, which the
/// draft fills in; `in_thread` says whether the conversation holds other
/// messages, which makes the draft a reply in it.
pub async fn reopen(
    core: &Core,
    blank: Draft,
    thread_id: &str,
    in_thread: bool,
    message: &MessageMeta,
) -> Result<Reopening, Refusal> {
    let account_id = blank.account_id;
    let refused = |words: String| Refusal {
        words,
        scheduled_changed: false,
    };
    let could_not = |err: &dyn std::fmt::Display| {
        refused(with_reason(
            &gettext("Could not open the draft: {reason}"),
            &err,
            &[],
        ))
    };
    let Some(sync) = core.account(account_id) else {
        return Err(refused(String::new()));
    };
    let (s, m) = (sync.clone(), message.id.clone());
    let draft_id = core
        .call(async move { s.draft_id_for(&m).await })
        .await
        .ok()
        .flatten();
    let waiting = match draft_id.clone() {
        Some(id) => {
            let outbox = core.outbox();
            core.call(async move { outbox.find_draft(account_id, &id).await })
                .await
                .ok()
                .flatten()
        }
        None => None,
    };
    let mut found = Found {
        source: message.id.clone(),
        draft_id,
        ..Found::default()
    };
    let send_at = waiting.as_ref().map(|row| row.send_at);
    let mut open_row = None;
    if let Some(row) = waiting {
        let (outbox, id) = (core.outbox(), row.id);
        open_row = Some(OpenRow {
            outbox: Arc::clone(&outbox),
            id,
        });
        match core.call(async move { outbox.reopen_held(id).await }).await {
            Ok(answer) => called_back(answer, &row, account_id, &mut found)?,
            Err(err) => return Err(could_not(&err)),
        }
    }
    // Only the message as the server holds it carries the Bcc, the reply
    // headers and the bytes of the files, readable or encrypted. Opening
    // without them would save a draft that had lost them.
    let raw = match found.kept_bytes.take() {
        Some(raw) => raw,
        None => {
            let (s, source) = (sync.clone(), found.source.clone());
            match core.call(async move { s.raw_message(&source).await }).await {
                Ok(raw) => raw.as_ref().clone(),
                Err(err) => return Err(after(&found, could_not(&err))),
            }
        }
    };
    let mut draft = blank;
    crate::protection::saving::reopened(core, raw, &mut draft)
        .await
        .map_err(|words| after(&found, refused(words)))?;
    draft.thread_id = in_thread.then(|| thread_id.to_string());
    draft.send_at = send_at;
    draft.draft_id = found.draft_id;
    Ok(Reopening {
        draft,
        reopened: found.reopened,
        open_row,
        locked: found.locked,
        scheduled_changed: found.scheduled_changed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_draft_that_fails_after_it_was_called_back_still_changes_the_list() {
        let refusal = || Refusal {
            words: "Could not open the draft".into(),
            scheduled_changed: false,
        };
        let mut found = Found::default();
        assert!(!after(&found, refusal()).scheduled_changed);
        found.scheduled_changed = true;
        assert!(after(&found, refusal()).scheduled_changed);
    }

    fn row() -> Queued {
        Queued {
            id: 4,
            account_id: 1,
            draft_id: Some("draft-1".into()),
            message_id: Some("msg-1".into()),
            thread_id: Some("thread-1".into()),
            raw: Some(b"Bcc: grace@example.com\r\n\r\nbody".to_vec()),
            ..Queued::default()
        }
    }

    fn start() -> Found {
        Found {
            source: "msg-0".into(),
            draft_id: Some("draft-0".into()),
            ..Found::default()
        }
    }

    #[test]
    fn a_draft_that_was_never_scheduled_opens_as_written() {
        let mut found = start();
        called_back(Reopened::Free, &row(), 1, &mut found).unwrap();
        assert_eq!(found, start(), "nothing about it changed");
    }

    #[test]
    fn a_held_copy_is_called_back_before_it_opens() {
        let now = Queued {
            id: 4,
            draft_id: Some("draft-9".into()),
            message_id: Some("msg-9".into()),
            raw: Some(b"whole message".to_vec()),
            ..row()
        };
        let mut found = start();
        called_back(Reopened::Draft(Box::new(now)), &row(), 1, &mut found).unwrap();
        assert_eq!(found.reopened, Some(4));
        assert_eq!(found.draft_id.as_deref(), Some("draft-9"));
        assert_eq!(found.source, "msg-9", "the copy the hold left is what opens");
        assert_eq!(found.kept_bytes.as_deref(), Some(&b"whole message"[..]));
        assert!(found.scheduled_changed && found.locked.is_none());
    }

    #[test]
    fn a_locked_copy_opens_read_only_with_its_notice() {
        let locked = |can_cancel| Reopened::Locked {
            notice: "The server still holds this message.".into(),
            can_cancel,
        };
        let mut found = start();
        called_back(locked(true), &row(), 1, &mut found).unwrap();
        let (notice, cancel) = found.locked.clone().unwrap();
        assert_eq!(notice, "The server still holds this message.");
        assert_eq!(
            cancel,
            Some(Target {
                account_id: 1,
                thread_id: "thread-1".into(),
                message_id: Some("msg-1".into()),
            })
        );
        assert_eq!(found.draft_id, None, "nothing here may save over it");
        assert_eq!(
            found.kept_bytes.as_deref(),
            Some(&b"Bcc: grace@example.com\r\n\r\nbody"[..]),
            "the row's bytes carry the Bcc"
        );
        assert!(found.reopened.is_none());
        // A server that cannot cancel offers no way to.
        let mut found = start();
        called_back(locked(false), &row(), 1, &mut found).unwrap();
        assert_eq!(found.locked.unwrap().1, None);
    }

    #[test]
    fn a_draft_the_server_already_sent_says_so() {
        let mut found = start();
        let refused = called_back(Reopened::AlreadySent, &row(), 1, &mut found).unwrap_err();
        assert_eq!(refused.words, "The server had already sent this message.");
        assert!(refused.scheduled_changed, "the list must drop the row");
        let gone = called_back(Reopened::Gone, &row(), 1, &mut start()).unwrap_err();
        assert!(gone.words.contains("canceled in another app"));
        assert!(gone.scheduled_changed);
    }
}
