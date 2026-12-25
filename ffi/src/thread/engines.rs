//! Reading signed and encrypted mail: the engine run's adapter on the
//! owner. `mailrs_client::protection::run` decides what happens to a
//! protected message; this gives it the conversation on screen and the
//! calls it asks for, which `CoreThread` answers for both windows.
//!
//! Every `gpg` and `gpgsm` run goes through the core, which never lets a
//! pinentry up unless the person is decrypting. What the engine opened
//! stays in memory with the conversation: the store keeps the ciphertext.

use std::rc::Rc;
use std::sync::Arc;

use mailrs_client::open_thread::run::ThreadRun;
use mailrs_client::protection::run::{Answer, Claimed, Desk, Effects, Engines, Installed};
use mailrs_client::protection::{Engine, Read};
use mailrs_domain::{AccountId, MessageBody, Target};

use super::View;
use super::ports::Ports;

impl View {
    /// The thread's protected messages, claimed once each for one engine run.
    pub(crate) fn take_protected(&self, installed: Installed) -> Vec<Claimed> {
        self.change(|open| open.take_protected(installed))
            .unwrap_or_default()
    }

    /// What the engine made of a message: the mark for the card and, when it
    /// opened one, the body and the files inside. The thread is drawn again
    /// since the message on screen may now be the opened one. Says whether
    /// the engine opened a body, whose invitation and language then have to
    /// be read again.
    pub(crate) fn engine_answered(&self, message_id: String, read: Read) -> bool {
        let opened = self
            .change(|open| open.take_engine_answer(message_id, read))
            .unwrap_or(false);
        // The opened body's pictures come under new addresses, and a request
        // for one of the old ones reaches nothing now.
        self.release_held();
        self.render();
        opened
    }
}

impl Ports {
    /// Starts the engines on the message on screen, without holding up
    /// whatever the caller does next: gpg can wait on a pinentry for as
    /// long as the person takes to type.
    pub(super) fn start_engines_now(&self) {
        let Some(ports) = self.me() else {
            return;
        };
        let engines = Engines::new(Rc::clone(&ports) as Rc<dyn Desk>, ports as Rc<dyn Effects>);
        self.spawn(Box::pin(async move { engines.run().await }));
    }
}

impl Desk for Ports {
    fn installed(&self) -> Installed {
        self.reads().installed()
    }

    fn claim(&self, installed: Installed) -> Vec<Claimed> {
        self.view().take_protected(installed)
    }
}

impl Effects for Ports {
    fn raw_message(
        &self,
        account_id: AccountId,
        message_id: String,
    ) -> Answer<'_, Result<Arc<Vec<u8>>, String>> {
        // A loose message is its own bytes; nothing else holds them.
        if let Some(raw) = self.view().find(|open| open.raw_of(&message_id)) {
            return Box::pin(async move { Ok(raw) });
        }
        self.reads().raw_message(account_id, message_id)
    }

    fn ask(
        &self,
        opening: Engine,
        raw: Arc<Vec<u8>>,
        body: MessageBody,
    ) -> Answer<'_, Result<Read, String>> {
        Box::pin(async move {
            let read = self.reads().ask_engine(opening, raw, body).await;
            self.acted("engine").await;
            read
        })
    }

    fn remembered(&self, opening: Engine, account_id: AccountId, message_id: &str) -> Option<Read> {
        self.reads().remembered(opening, account_id, message_id)
    }

    fn remember(&self, opening: Engine, account_id: AccountId, message_id: String, read: &Read) {
        // A loose message goes when its window does, and what was inside
        // its encryption goes with it rather than staying in the cache.
        if self.view().find(|open| open.raw_of(&message_id)).is_some() {
            return;
        }
        self.reads().remember(opening, account_id, message_id, read);
    }

    /// Hands what the engine said to the thread run, which decides what
    /// else an opened body leaves stale.
    fn answered(&self, target: Target, message_id: String, read: Read) {
        let Some(ports) = self.me() else {
            return;
        };
        let run = ThreadRun::new(Rc::clone(&ports) as _, ports as _);
        self.spawn(Box::pin(async move {
            run.engine_answered(target, message_id, read).await
        }));
    }
}

/// How much of the message the card vouches for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SealTone {
    /// The text is the text the signer wrote.
    Good,
    /// Something is wrong with the message.
    Bad,
    /// Nothing on this computer could check it.
    Unchecked,
}

/// What the engine said about the message being read, as the card above
/// the page draws it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SealData {
    pub title: String,
    /// The line under the title, when there is more to say.
    pub detail: Option<String>,
    pub tone: SealTone,
    /// What the icon stands for in words: "Checked", "Warning" or "Not
    /// checked". The colour and the symbol say it to the eye only.
    pub tone_name: String,
}

impl SealData {
    pub(crate) fn of(mark: &mailrs_client::protection::Mark) -> SealData {
        use mailrs_client::protection::Tone;
        SealData {
            title: mark.title.clone(),
            detail: mark.detail.clone(),
            tone: match mark.tone {
                Tone::Good => SealTone::Good,
                Tone::Bad => SealTone::Bad,
                Tone::Unchecked => SealTone::Unchecked,
            },
            tone_name: mark.tone.name(),
        }
    }
}
