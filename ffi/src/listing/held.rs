//! A listing whose answers arrive when this crate's tests say, so a test
//! can make an answer late on purpose.

use std::sync::Arc;
use std::time::Duration;

use mailrs_client::listing::core_lists::CoreLists;
use mailrs_client::listing::feed::Named;
use mailrs_client::listing::{FollowAccount, Lists, Work};
use mailrs_client::wanted::Answer;
use mailrs_domain::{AccountId, Folder, Target};
use mailrs_sync::{Changed, Listing, Loaded, Mailbox, Scope, Stop, View};

use super::Hold;

/// `client`'s lists over the core, with each listing's answer held back
/// as this crate's tests ask.
pub(super) struct HeldLists {
    pub(super) lists: CoreLists,
    pub(super) hold: Arc<dyn Hold>,
}

impl Lists for HeldLists {
    fn is_remote(&self, mailbox: &Mailbox, scope: &Scope) -> bool {
        self.lists.is_remote(mailbox, scope)
    }

    fn list(
        &self,
        mailbox: Mailbox,
        scope: Scope,
        view: View,
        held: Loaded,
    ) -> Answer<'_, anyhow::Result<Listing>> {
        let hold = self.hold.listed(&mailbox);
        let answer = self.lists.list(mailbox, scope, view, held);
        Box::pin(async move {
            let answer = answer.await;
            if let Some(hold) = hold {
                hold.await;
            }
            answer
        })
    }

    fn cached_page(
        &self,
        mailbox: Mailbox,
        scope: Scope,
        view: View,
    ) -> Answer<'_, anyhow::Result<Listing>> {
        self.lists.cached_page(mailbox, scope, view)
    }

    fn stored_search(
        &self,
        query: String,
        only: Option<AccountId>,
        scope: Scope,
        view: View,
    ) -> Answer<'_, anyhow::Result<Listing>> {
        let hold = self.hold.listed(&Mailbox::Search {
            query: query.clone(),
            account_id: only,
        });
        let answer = self.lists.stored_search(query, only, scope, view);
        Box::pin(async move {
            let answer = answer.await;
            if let Some(hold) = hold {
                hold.await;
            }
            answer
        })
    }

    fn server_search(
        &self,
        mailbox: Mailbox,
        scope: Scope,
        view: View,
        stop: Stop,
    ) -> Answer<'_, anyhow::Result<Listing>> {
        self.lists.server_search(mailbox, scope, view, stop)
    }

    fn changed(
        &self,
        mailbox: Mailbox,
        named: Vec<Named>,
        view: View,
    ) -> Answer<'_, Option<Changed>> {
        self.lists.changed(mailbox, named, view)
    }

    fn gone_from(&self, folder: Folder, targets: Vec<Target>) -> Answer<'_, Vec<Target>> {
        self.lists.gone_from(folder, targets)
    }

    fn account(&self, account_id: AccountId) -> Option<FollowAccount> {
        self.lists.account(account_id)
    }

    fn follow(
        &self,
        account_id: AccountId,
        server_mailbox: String,
    ) -> Answer<'_, anyhow::Result<()>> {
        self.lists.follow(account_id, server_mailbox)
    }

    fn preview(&self, target: Target) -> Answer<'_, anyhow::Result<Option<String>>> {
        self.lists.preview(target)
    }

    fn sleep(&self, time: Duration) -> Answer<'_, ()> {
        self.lists.sleep(time)
    }

    fn spawn(&self, work: Work) {
        self.lists.spawn(work);
    }
}
