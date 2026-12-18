//! Signing and encrypting a message: whether the composer offers either,
//! what the recipients' keys allow, and which shield the message wears.
//! The window asks as the recipients change and draws what comes back.

use std::cell::{Cell, RefCell};

use mailrs_client::compose::{is_address, parse_recipients};
use mailrs_client::protection::{self, Standard};

use crate::compose::{Answer, Composer, DraftData};
use crate::owner::Owned;
use crate::{FfiError, PenguinMail};

/// The shield a message wears while it goes out signed or encrypted.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ProtectionShield {
    pub icon: String,
    pub said: String,
}

/// What the window shows of Sign and Encrypt for one message.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ProtectionData {
    /// This computer has an engine, so the two toggles exist at all.
    pub offered: bool,
    /// Sign is on.
    pub sign: bool,
    /// Every recipient can be encrypted to, so Encrypt can be chosen.
    pub can_encrypt: bool,
    /// Encrypt is on. The window writes this back to its draft.
    pub encrypt: bool,
    /// What stands under Encrypt: the standard it would use, or what is in
    /// the way.
    pub note: String,
    pub shield: Option<ProtectionShield>,
}

/// Lets this crate's tests see each question put to the engines and hold
/// its answer back.
#[cfg(feature = "fake")]
pub trait KeysHold: Send + Sync {
    /// Called with the addresses each time an engine is asked about them.
    /// The answer waits for the future it gives back.
    fn asking(&self, addresses: Vec<String>) -> Option<futures::future::BoxFuture<'static, ()>>;
}

/// What the engines were last asked, so the same question is put once.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Asked {
    addresses: Vec<String>,
    blind: bool,
}

impl Asked {
    /// Every address the message would go to, lower case and each once,
    /// with a half-typed one left out until it is one.
    fn of(draft: &DraftData) -> Asked {
        let mut addresses: Vec<String> = [&draft.to, &draft.cc, &draft.bcc]
            .into_iter()
            .flatten()
            .flat_map(|one| parse_recipients(one))
            .map(|address| address.email.trim().to_lowercase())
            .filter(|email| is_address(email))
            .collect();
        addresses.sort();
        addresses.dedup();
        Asked {
            addresses,
            blind: !draft.bcc.is_empty(),
        }
    }
}

/// What a composer remembers of the engines' answers.
pub(crate) struct Keys {
    /// The latest question put to the engines, answered or not.
    asked: RefCell<Option<Asked>>,
    /// The question `choice` is the answer to. A second call for the same
    /// recipients while the engines still answer must not read `choice`
    /// before it is true, so it asks again rather than trust `asked`.
    answered: RefCell<Option<Asked>>,
    /// The standard that would encrypt, or what stands in the way.
    choice: RefCell<Result<Standard, String>>,
    /// The address the signing standard was worked out for, and that
    /// standard.
    signing_from: RefCell<Option<String>>,
    signing_with: Cell<Standard>,
    /// The writer clicked Encrypt, so a chance taken for them is over.
    chosen: Cell<bool>,
}

impl Default for Keys {
    fn default() -> Self {
        Keys {
            asked: RefCell::default(),
            answered: RefCell::default(),
            choice: RefCell::new(Err(String::new())),
            signing_from: RefCell::default(),
            signing_with: Cell::default(),
            chosen: Cell::new(false),
        }
    }
}

impl Keys {
    /// The standard a message goes out under: the recipients' for an
    /// encrypted one, the sender's own holdings for one only signed.
    pub(crate) fn standard(&self, encrypt: bool) -> Standard {
        match (encrypt, &*self.choice.borrow()) {
            (true, Ok(standard)) => *standard,
            _ => self.signing_with.get(),
        }
    }
}

#[uniffi::export]
impl PenguinMail {
    /// What Sign and Encrypt offer for `draft` as it stands. The engines
    /// are asked once per set of recipients, and the answer for a set the
    /// writer has moved on from is dropped.
    pub async fn protection_options(&self, draft: DraftData) -> Result<ProtectionData, FfiError> {
        self.run(move |owned| -> Answer<ProtectionData> {
            Box::pin(async move {
                let composer = owned.composing.composer(&draft)?;
                check(&owned, &composer, &draft).await;
                Ok(describe(&owned, &composer, &draft, draft.encrypt))
            })
        })
        .await?
    }

    /// The writer clicked Encrypt. It turns on only when the keys allow,
    /// and a choice, either way, ends "encrypt when I can".
    pub async fn choose_encrypt(
        &self,
        draft: DraftData,
        on: bool,
    ) -> Result<ProtectionData, FfiError> {
        self.run(move |owned| -> Answer<ProtectionData> {
            Box::pin(async move {
                let composer = owned.composing.composer(&draft)?;
                check(&owned, &composer, &draft).await;
                let can = composer.keys.choice.borrow().is_ok();
                if can {
                    composer.keys.chosen.set(true);
                    composer.secret.set(on);
                }
                Ok(describe(&owned, &composer, &draft, on && can))
            })
        })
        .await?
    }
}

impl PenguinMail {
    /// Has the demo core answer for the engines from these addresses,
    /// instead of running the person's own gpg and gpgsm. None is an
    /// engine this computer does not have.
    #[cfg(feature = "fake")]
    pub async fn fake_engines(
        &self,
        pgp: Option<Vec<String>>,
        smime: Option<Vec<String>>,
    ) -> Result<(), FfiError> {
        self.run(move |owned| -> Answer<()> {
            Box::pin(async move {
                owned
                    .core
                    .fake_the_engines(Some(mailrs_client::protection::FakeKeys { pgp, smime }));
                Ok(())
            })
        })
        .await?
    }

    /// Has `hold` see every question to the engines.
    #[cfg(feature = "fake")]
    pub async fn hold_keys(&self, hold: std::sync::Arc<dyn KeysHold>) -> Result<(), FfiError> {
        self.run(move |owned| -> Answer<()> {
            Box::pin(async move {
                owned.composing.hold_keys(hold);
                Ok(())
            })
        })
        .await?
    }
}

/// Asks the engines what they hold for the recipients, and what for the
/// sender, when either changed since the last time.
async fn check(owned: &Owned, composer: &Composer, draft: &DraftData) {
    if !offered(owned) {
        return;
    }
    let asked = Asked::of(draft);
    if composer.keys.answered.borrow().as_ref() != Some(&asked) {
        *composer.keys.asked.borrow_mut() = Some(asked.clone());
        let held = protection::held(&owned.core, &asked.addresses).await;
        #[cfg(feature = "fake")]
        if let Some(wait) = owned.composing.keys_asked(&asked.addresses) {
            wait.await;
        }
        // The recipients moved on while the engines were answering: the
        // newer question's answer is the one that counts.
        if composer.keys.asked.borrow().as_ref() == Some(&asked) {
            *composer.keys.choice.borrow_mut() = protection::encrypting(&held, asked.blind);
            *composer.keys.answered.borrow_mut() = Some(asked.clone());
        }
    }
    let from = draft.from.trim().to_lowercase();
    if composer.keys.signing_from.borrow().as_deref() != Some(from.as_str()) {
        *composer.keys.signing_from.borrow_mut() = Some(from.clone());
        let standard = protection::signing_for(&owned.core, &from).await;
        if composer.keys.signing_from.borrow().as_deref() == Some(from.as_str()) {
            composer.keys.signing_with.set(standard);
        }
    }
}

fn offered(owned: &Owned) -> bool {
    owned.core.has_gpg() || owned.core.has_gpgsm()
}

/// What the window shows now, with `encrypt` as the writer's own wish.
fn describe(
    owned: &Owned,
    composer: &Composer,
    draft: &DraftData,
    encrypt: bool,
) -> ProtectionData {
    if !offered(owned) {
        return ProtectionData {
            offered: false,
            sign: false,
            can_encrypt: false,
            encrypt: false,
            note: String::new(),
            shield: None,
        };
    }
    let choice = composer.keys.choice.borrow().clone();
    let can_encrypt = choice.is_ok();
    let when_possible = owned.settings.settings().encrypt_when_possible;
    // "Encrypt when I can" is a chance taken for the writer, which their
    // own choice ends; a missing key turns it off without ending anything.
    let encrypt = can_encrypt && (encrypt || (when_possible && !composer.keys.chosen.get()));
    let note = match &choice {
        Ok(standard) => protection::encrypting_with(*standard),
        Err(problem) => problem.clone(),
    };
    let shield = protection::shield(draft.sign, encrypt).map(|shield| ProtectionShield {
        icon: shield.icon.to_string(),
        said: shield.said,
    });
    ProtectionData {
        offered: true,
        sign: draft.sign,
        can_encrypt,
        encrypt,
        note,
        shield,
    }
}
