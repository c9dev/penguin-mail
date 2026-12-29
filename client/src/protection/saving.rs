//! Saving and reopening a draft through the engines this computer has.
//! What an encrypted draft looks like, and how either kind is read back
//! into the composer, is in [`crate::protection::draft`]; here
//! are the calls that run gpg or gpgsm and talk to the account.

use crate::compose::{self, Draft};
use crate::protection::Standard;
use crate::protection::draft::{
    build, for_writer_pgp, for_writer_smime, reopen, reopen_plain, standard_of,
};
use crate::{pgp, smime};
use mailrs_domain::MessageBody;
use mailrs_domain::translate::{fill, gettext, with_reason};
use mailrs_pgp::PgpError;
use mailrs_smime::SmimeError;
use mailrs_sync::{SavedDraft, now_millis};

use crate::core::Core;

/// What Gmail keeps for `draft` while the writer means it to go out
/// encrypted. `preferred` is the standard to try first; the other one gets
/// a turn when the first holds nothing of the writer's own. The answer is
/// an error to show, in the writer's language, when neither can do it.
pub async fn sealed(
    core: &Core,
    draft: &Draft,
    preferred: Standard,
    date_secs: i64,
    message_id: &str,
) -> Result<Vec<u8>, String> {
    let failed = |reason: &str| fill(&gettext("Draft not saved: {reason}"), &[("reason", reason)]);
    let kept = draft.clone();
    let part = compose::off_thread(move || compose::build_saved_body_part(&kept))
        .await
        .and_then(|built| built)
        .map_err(|err| failed(&err))?;
    let order = match preferred {
        Standard::Pgp => [Standard::Pgp, Standard::Smime],
        Standard::Smime => [Standard::Smime, Standard::Pgp],
    };
    for standard in order {
        let (part, from) = (part.clone(), draft.from.email.clone());
        let entity = match standard {
            Standard::Pgp if core.has_gpg() => {
                core.gpg(move |pgp| for_writer_pgp(pgp, &part, &from)).await
            }
            Standard::Smime if core.has_gpgsm() => {
                core.gpgsm(move |smime| for_writer_smime(smime, &part, &from))
                    .await
            }
            _ => continue,
        };
        match entity {
            Ok(Some(entity)) => {
                return build(draft, date_secs, message_id, entity).map_err(|err| failed(&err));
            }
            Ok(None) => continue,
            Err(err) => return Err(failed(&err.to_string())),
        }
    }
    Err(fill(
        &gettext(
            "Draft not saved. An encrypted message waits in Drafts encrypted to your own key, and \
             this computer holds no key or certificate for {address}.",
        ),
        &[("address", &draft.from.email)],
    ))
}

/// Saves `draft` as [`save_apart`] does. A message that waits to go out
/// from the draft takes the new words.
///
/// `unscheduled` is true when a Send Later message waited on the draft and
/// the save took it out of Send Later: the draft holds no signature or
/// encryption for the recipients, so sending it at its hour would send the
/// wrong message.
pub async fn save(
    core: &Core,
    draft: &Draft,
    secret: bool,
    standard: Standard,
) -> Result<Saved, String> {
    let saved = save_apart(core, draft, secret, standard).await?;
    // A Send Later message waiting on this draft now names its new message,
    // unless the writer meant it signed or encrypted.
    let (outbox, account_id, kept, old) = (
        core.outbox(),
        draft.account_id,
        saved.clone(),
        draft.draft_id.clone(),
    );
    let protected = secret || draft.sign || draft.encrypt;
    let unscheduled = core
        .call(async move { outbox.draft_saved(account_id, old, kept, protected).await })
        .await
        .unwrap_or_else(|err| {
            tracing::warn!(error = %err, "could not update the store");
            false
        });
    Ok(Saved {
        draft: saved,
        unscheduled,
    })
}

/// Saves `draft` into Gmail's Drafts and gives back where Gmail keeps it.
/// With `secret`, the body goes in encrypted to the writer, trying
/// `standard` first, as [`sealed`] says; otherwise it goes in readable.
/// The composer's Save Draft and the assistant's edit of a draft both come
/// through here. The error is what to tell the writer. A message that waits
/// to go out from the draft keeps the words it was sent with.
pub async fn save_apart(
    core: &Core,
    draft: &Draft,
    secret: bool,
    standard: Standard,
) -> Result<SavedDraft, String> {
    let Some(account) = core.account(draft.account_id) else {
        return Err(gettext("That account is not connected."));
    };
    let (date, message_id) = (
        now_millis() / 1000,
        compose::new_message_id(&draft.from.email),
    );
    let raw = match secret {
        true => {
            let mut kept = draft.clone();
            kept.encrypt = true;
            sealed(core, &kept, standard, date, &message_id).await?
        }
        false => {
            // The copy shares the files' bytes.
            let (kept, id) = (draft.clone(), message_id.clone());
            compose::off_thread(move || compose::build_saved_draft(&kept, date, &id))
                .await
                .and_then(|built| built)
                .map_err(|err| fill(&gettext("Could not save: {reason}"), &[("reason", &err)]))?
        }
    };
    let (thread, draft_id) = (draft.thread_id.clone(), draft.draft_id.clone());
    let saved = core
        .call(async move { account.save_draft(raw, thread, draft_id).await })
        .await
        .map_err(|err| with_reason(&gettext("Draft not saved: {reason}"), &err, &[]))?;
    core.poke(draft.account_id);
    Ok(saved)
}

/// What [`save`] did.
#[derive(Debug, Clone)]
pub struct Saved {
    pub draft: SavedDraft,
    /// A Send Later message left Send Later because of this save.
    pub unscheduled: bool,
}

/// Opens the draft `raw`, encrypted under `standard`, and fills `draft`
/// from it. The engine may ask for a passphrase, as it does for any
/// encrypted message. The error is what to tell the writer when it would
/// not open.
async fn opened(
    core: &Core,
    raw: Vec<u8>,
    standard: Standard,
    draft: &mut Draft,
) -> Result<(), String> {
    let unopened = |reason: &str| {
        fill(
            &gettext("Could not open the draft: {reason}"),
            &[("reason", reason)],
        )
    };
    let ciphertext = raw.clone();
    let read = match standard {
        Standard::Pgp => {
            core.gpg(move |pgp| {
                Ok::<_, PgpError>(pgp::read(
                    pgp,
                    pgp::Opening::Decrypt,
                    &ciphertext,
                    &MessageBody::default(),
                ))
            })
            .await
        }
        Standard::Smime => {
            core.gpgsm(move |smime| {
                Ok::<_, SmimeError>(smime::read(
                    smime,
                    smime::Opening::Decrypt,
                    &ciphertext,
                    &MessageBody::default(),
                ))
            })
            .await
        }
    }
    .map_err(|err| unopened(&err.to_string()))?;
    reopen(&raw, standard, read, draft).map_err(|reason| unopened(&reason))
}

/// Opens the draft `raw` whichever way Gmail holds it, and fills `draft`
/// from it. The error is what to tell the writer when it would not open.
pub async fn reopened(core: &Core, raw: Vec<u8>, draft: &mut Draft) -> Result<(), String> {
    match standard_of(&raw) {
        Some(standard) => opened(core, raw, standard, draft).await,
        None => {
            reopen_plain(&raw, draft);
            Ok(())
        }
    }
}
