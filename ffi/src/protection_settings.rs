//! The Signing and Encryption group of Settings > Writing: the two
//! switches and the lines that say what gpg and gpgsm hold.
//!
//! Every answer here means running a program, so the lines come from
//! `mailrs_client::preferences::protection::lines`, which asks through the
//! core and so through the engines' own `Program::run` rules; Swift never
//! starts gpg.

use mailrs_client::preferences::{pane, protection};

use crate::PaneGroup;
use crate::compose::Answer;
use crate::settings::panes;
use crate::{FfiError, PenguinMail};

/// What the group shows.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ProtectionSettingsData {
    /// Sign by Default and Encrypt When I Can.
    pub groups: Vec<PaneGroup>,
    /// The footer: which programs sign and encrypt.
    pub description: String,
    /// What gpg holds for the person's addresses; none without gpg.
    pub keys: Option<String>,
    /// What gpgsm holds; none without gpgsm.
    pub certificates: Option<String>,
}

#[uniffi::export]
impl PenguinMail {
    /// The group, or nothing on a computer with neither gpg nor gpgsm: a
    /// switch that could do nothing is worse than no switch.
    pub async fn protection_settings(&self) -> Result<Option<ProtectionSettingsData>, FfiError> {
        self.run(|owned| -> Answer<Option<ProtectionSettingsData>> {
            Box::pin(async move {
                if !owned.core.has_gpg() && !owned.core.has_gpgsm() {
                    return Ok(None);
                }
                let settings = owned.settings.settings();
                let accounts: Vec<String> = crate::compose::accounts(&owned, &settings)
                    .await?
                    .into_iter()
                    .map(|account| account.email)
                    .collect();
                let addresses = protection::addresses_of(&accounts, &settings);
                let lines = protection::lines(&owned.core, &addresses).await;
                Ok(Some(ProtectionSettingsData {
                    groups: panes::groups(pane::protection(&settings)),
                    description: lines.description,
                    keys: lines.keys,
                    certificates: lines.certificates,
                }))
            })
        })
        .await?
    }
}
