//! When a composer saves on its own and what it says on closing. The
//! timing and the words are the client crate's, so the Mac and GTK
//! composers keep to the same rules.

use mailrs_client::compose::autosave;
use mailrs_domain::translate::gettext;
use mailrs_sync::MailBackend;

use crate::compose::{Answer, DraftData};
use crate::{FfiError, PenguinMail};

/// What a composer is doing, as far as saving goes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, uniffi::Record)]
pub struct AutosaveState {
    pub enabled: bool,
    pub locked: bool,
    pub handed: bool,
    pub closing: bool,
    pub prompting: bool,
    pub send_queued: bool,
    pub holding: bool,
    pub busy: bool,
    pub dirty: bool,
    pub blank: bool,
    pub secret: bool,
}

/// The question asked when a window with unsaved words closes.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CloseQuestionData {
    pub title: String,
    /// Where the draft would be kept.
    pub detail: String,
    pub save: String,
    pub discard: String,
    pub cancel: String,
}

#[uniffi::export]
impl PenguinMail {
    /// How long, in seconds, the writer's last edit rests before a save:
    /// the quiet time while saves work, the backoff after `fails` failed
    /// ones. `quiet` says the writer has rested that long already.
    pub fn autosave_wait(&self, fails: u32, quiet: bool) -> f64 {
        autosave::wait(fails, quiet).as_secs_f64()
    }

    /// Whether a composer in `state` may save quietly. A message the writer
    /// chose to encrypt is saved only by hand, since sealing it may ask for
    /// a passphrase, and stays so after Encrypt turned itself off for want
    /// of a recipient's key: the composer remembers what the writer meant.
    pub async fn autosave_allowed(
        &self,
        draft: DraftData,
        state: AutosaveState,
    ) -> Result<bool, FfiError> {
        self.run(move |owned| -> Answer<bool> {
            Box::pin(async move {
                let composer = owned.composing.composer(&draft)?;
                let secret = state.secret || composer.secret.get() || draft.encrypt;
                Ok(autosave::State {
                    enabled: state.enabled,
                    locked: state.locked,
                    handed: state.handed,
                    closing: state.closing,
                    prompting: state.prompting,
                    send_queued: state.send_queued,
                    // A message called back from the server's hold goes back
                    // for its hour when it closes as it opened; a quiet
                    // save would keep it here instead.
                    holding: state.holding || composer.holds_for_server(),
                    busy: state.busy,
                    dirty: state.dirty,
                    blank: state.blank,
                    secret,
                }
                .should_save())
            })
        })
        .await?
    }

    /// How long a writer who never pauses goes between saves, in seconds.
    pub fn autosave_cap(&self) -> f64 {
        autosave::CAP.as_secs_f64()
    }

    /// Whether the person turned Autosave Drafts on. A composer asks again
    /// as it opens, so a change shows in the next window.
    pub async fn autosave_drafts(&self) -> Result<bool, FfiError> {
        self.run(|owned| -> Answer<bool> {
            Box::pin(async move { Ok(owned.settings.settings().autosave_drafts) })
        })
        .await?
    }

    /// Where `draft` would be kept if it were saved, in words.
    pub async fn draft_kept_line(&self, draft: DraftData) -> Result<String, FfiError> {
        self.run(move |owned| -> Answer<String> {
            Box::pin(async move {
                let Some(sync) = owned.core.account(draft.account) else {
                    return Ok(gettext("That account is not connected."));
                };
                let mail = &sync.services().mail;
                let provider = mailrs_discover::resolved_provider_name(mail.provider_name());
                Ok(autosave::kept_line(
                    Some(&provider),
                    mail.capabilities().local_mailboxes,
                ))
            })
        })
        .await?
    }

    /// The question for closing the window of `draft` with unsaved words.
    pub async fn close_question(&self, draft: DraftData) -> Result<CloseQuestionData, FfiError> {
        let detail = self.draft_kept_line(draft).await?;
        Ok(CloseQuestionData {
            title: gettext("Save as Draft?"),
            detail,
            save: gettext("Save Draft"),
            discard: gettext("Discard"),
            cancel: gettext("Cancel"),
        })
    }
}
