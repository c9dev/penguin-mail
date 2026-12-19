//! The address books kept read by the owner: the keeper of `client` reads
//! at start, every hour, when Contacts opens and after a setting asks for
//! it. What a read finds reaches Swift as engine events.

use std::rc::{Rc, Weak};
use std::sync::Arc;

use mailrs_client::contacts::keeper::{Ears, HOUR, Keeper};
use mailrs_client::sending::Clock;
use mailrs_client::settings::carry::{CoreBooks, reading};
use mailrs_domain::AccountId;

use crate::PenguinMail;
use crate::events::{EngineEvent, EngineListener};
use crate::listing::OwnerClock;
use crate::owner::Owned;

/// The owner's side of the keeper. It holds the owner weakly, since the
/// owner keeps the keeper.
pub(crate) struct OwnerEars {
    owned: Weak<Owned>,
    listener: Arc<dyn EngineListener>,
}

impl Ears for OwnerEars {
    fn needs_permission(&self, account: AccountId) {
        self.listener
            .changed(EngineEvent::ContactsNeedPermission { account });
    }

    fn api_off(&self, service: &str, enable_url: &str, _ask: bool) {
        tracing::warn!(%service, %enable_url, "the People API is switched off");
        self.listener.changed(EngineEvent::ContactsApiOff {
            service: service.to_owned(),
            enable_url: enable_url.to_owned(),
        });
    }

    fn banner(&self) {
        if let Some(owned) = self.owned.upgrade() {
            owned.reload_contacts();
        }
        self.listener.changed(EngineEvent::ContactsChanged);
    }

    fn changed(&self) {
        if let Some(owned) = self.owned.upgrade() {
            // The composers' suggestions and the photos of faces read the
            // books again.
            owned.composing.people.stale();
            owned.faces.stale();
            // An open Contacts shows what was read.
            owned.reload_contacts();
        }
        self.listener.changed(EngineEvent::ContactsChanged);
    }
}

impl Owned {
    /// Starts reading the address books: one read now, with the first-run
    /// fold of the old single switch, and one every hour on the owner's
    /// tasks.
    pub(crate) fn start_contacts(self: &Rc<Self>) {
        let keeper = Rc::new(Keeper::new(OwnerEars {
            owned: Rc::downgrade(self),
            listener: Arc::clone(&self.listener),
        }));
        *self.contacts_keeper.borrow_mut() = Some(Rc::clone(&keeper));
        let (owned, clock) = (
            Rc::clone(self),
            OwnerClock {
                core: Rc::clone(&self.core),
                tasks: self.tasks.spawner(),
            },
        );
        self.tasks.spawner().spawn(Box::pin(async move {
            loop {
                owned.read_contacts(false).await;
                clock.sleep(HOUR).await;
            }
        }));
    }

    /// The keeper, once the owner started it.
    pub(crate) fn contacts_keeper(&self) -> Option<Rc<Keeper<OwnerEars>>> {
        self.contacts_keeper.borrow().clone()
    }

    /// Reads the stale books of the accounts whose contacts are on. With
    /// `ask`, a missing permission is said.
    pub(crate) async fn read_contacts(self: &Rc<Self>, ask: bool) {
        let Some(keeper) = self.contacts_keeper() else {
            return;
        };
        let Ok(accounts) = self.core.read(mailrs_store::accounts::list_accounts).await else {
            return;
        };
        // Contacts were one switch for every account before they were
        // chosen per account: fold it into each account's own, once.
        if self.settings.settings().contacts {
            let emails = accounts.iter().map(|a| a.email.clone()).collect();
            self.change_settings(mailrs_client::settings::Change::AllContacts(emails));
        }
        let on = reading(&self.settings.settings(), &accounts);
        keeper.read(&CoreBooks(&self.core), &on, ask).await;
    }
}

#[uniffi::export]
impl PenguinMail {
    /// Reads the stale address books now. The Contacts space asks with
    /// `ask` when it opens, so a missing permission or a switched-off
    /// People API is said; the answer comes when the read ended.
    pub async fn refresh_contacts(&self, ask: bool) {
        let _ = self
            .run(move |owned| Box::pin(async move { owned.read_contacts(ask).await }))
            .await;
    }
}
