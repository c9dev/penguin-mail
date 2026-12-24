//! Hide My Email addresses kept in the settings file, for the dialog and
//! the composer. The work is `mailrs_client::hidden`; this gives it the
//! app's accounts and settings.

use std::rc::Rc;

use mailrs_domain::AccountId;
use mailrs_sync::Permitted;
use mailrs_sync::hidden::HiddenAddress;
use mailrs_sync::masked::{MaskedAddress, MaskedState};

use super::{App, AppSettings};

impl App {
    pub fn hidden_addresses(self: &Rc<Self>) -> Vec<HiddenAddress> {
        mailrs_client::hidden::list(&AppSettings(self))
    }

    /// Makes a new alias of `account_id`, gives it its Gmail filters, and
    /// saves it.
    pub async fn create_hidden_address(
        self: &Rc<Self>,
        account_id: AccountId,
        note: &str,
    ) -> anyhow::Result<Permitted<HiddenAddress>> {
        mailrs_client::hidden::create(
            &self.core,
            &AppSettings(self),
            &self.accounts(),
            account_id,
            note,
        )
        .await
    }

    /// Turns an alias on or off. Off sends its mail to the Trash.
    pub async fn set_hidden_address_active(
        self: &Rc<Self>,
        address: &str,
        active: bool,
    ) -> anyhow::Result<Permitted<()>> {
        mailrs_client::hidden::set_active(
            &self.core,
            &AppSettings(self),
            &self.accounts(),
            address,
            active,
        )
        .await
    }

    /// Removes an alias and its Gmail filters. Mail to it then arrives like
    /// any other mail.
    pub async fn delete_hidden_address(
        self: &Rc<Self>,
        address: &str,
    ) -> anyhow::Result<Permitted<()>> {
        mailrs_client::hidden::delete(&self.core, &AppSettings(self), &self.accounts(), address)
            .await
    }

    /// Every masked address of `account_id`, from its server.
    pub async fn masked_addresses(
        self: &Rc<Self>,
        account_id: AccountId,
    ) -> anyhow::Result<Vec<MaskedAddress>> {
        mailrs_client::hidden::masked(&self.core, account_id).await
    }

    /// A new masked address of `account_id` for `site`, with `note` saying
    /// where it was given out.
    pub async fn create_masked_address(
        self: &Rc<Self>,
        account_id: AccountId,
        site: &str,
        note: &str,
    ) -> anyhow::Result<MaskedAddress> {
        mailrs_client::hidden::create_masked(&self.core, account_id, site, note).await
    }

    /// Turns a masked address on or off, or deletes it.
    pub async fn set_masked_state(
        self: &Rc<Self>,
        account_id: AccountId,
        id: &str,
        state: MaskedState,
    ) -> anyhow::Result<()> {
        mailrs_client::hidden::set_masked_state(&self.core, account_id, id, state).await
    }
}
