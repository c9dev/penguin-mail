//! What the writer's spelling settings are: the languages each account
//! checks in and the words the writer asked to keep. The Mac checks
//! with the system's own spell checker, so these say which of its
//! languages to use and which words it leaves alone.

use mailrs_client::settings::Change;

use crate::compose::Answer;
use crate::{FfiError, PenguinMail};

/// An account and the languages it checks spelling in. Empty follows the
/// system.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SpellingAccountData {
    pub id: i64,
    pub email: String,
    pub languages: Vec<String>,
}

/// The Spelling group: every account's languages, and the kept words.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SpellingData {
    pub accounts: Vec<SpellingAccountData>,
    pub words: Vec<String>,
}

/// What one composer checks with.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SpellingForData {
    /// The languages of the account the message goes from. Empty follows
    /// the system.
    pub languages: Vec<String>,
    /// The words the writer asked to keep.
    pub words: Vec<String>,
}

#[uniffi::export]
impl PenguinMail {
    /// Every account's spelling languages and the kept words.
    pub async fn spelling(&self) -> Result<SpellingData, FfiError> {
        self.run(|owned| -> Answer<SpellingData> {
            Box::pin(async move {
                let settings = owned.settings.settings();
                let accounts = crate::compose::accounts(&owned, &settings).await?;
                Ok(SpellingData {
                    accounts: accounts
                        .into_iter()
                        .map(|account| SpellingAccountData {
                            languages: settings
                                .spell_languages
                                .get(&account.email.to_lowercase())
                                .cloned()
                                .unwrap_or_default(),
                            id: account.id,
                            email: account.email,
                        })
                        .collect(),
                    words: settings.spell_words.clone(),
                })
            })
        })
        .await?
    }

    /// What the composer of a message from `account` checks with.
    pub async fn spelling_for(&self, account: i64) -> Result<SpellingForData, FfiError> {
        self.run(move |owned| -> Answer<SpellingForData> {
            Box::pin(async move {
                let settings = owned.settings.settings();
                let accounts = crate::compose::accounts(&owned, &settings).await?;
                let languages = accounts
                    .iter()
                    .find(|a| a.id == account)
                    .and_then(|a| settings.spell_languages.get(&a.email.to_lowercase()))
                    .cloned()
                    .unwrap_or_default();
                Ok(SpellingForData {
                    languages,
                    words: settings.spell_words.clone(),
                })
            })
        })
        .await?
    }

    /// Sets the languages `account` checks in; none follows the system.
    pub async fn set_spell_languages(
        &self,
        account: i64,
        languages: Vec<String>,
    ) -> Result<(), FfiError> {
        self.run(move |owned| -> Answer<()> {
            Box::pin(async move {
                let settings = owned.settings.settings();
                let accounts = crate::compose::accounts(&owned, &settings).await?;
                let account = accounts
                    .iter()
                    .find(|a| a.id == account)
                    .ok_or_else(|| FfiError::failed("that account is gone"))?;
                owned.change_settings(Change::SpellLanguages {
                    account: account.email.clone(),
                    languages,
                });
                Ok(())
            })
        })
        .await?
    }

    /// Keeps a word the writer taught the spell checker.
    pub async fn keep_word(&self, word: String) -> Result<(), FfiError> {
        self.run(move |owned| -> Answer<()> {
            Box::pin(async move {
                owned.change_settings(Change::KeepWord(word));
                Ok(())
            })
        })
        .await?
    }

    /// Takes a kept word back.
    pub async fn forget_word(&self, word: String) -> Result<(), FfiError> {
        self.run(move |owned| -> Answer<()> {
            Box::pin(async move {
                owned.change_settings(Change::ForgetWord(word));
                Ok(())
            })
        })
        .await?
    }
}
