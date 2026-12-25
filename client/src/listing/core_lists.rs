//! The listing run's store, servers and main loop: the [`Lists`] port over
//! the core, which the GTK window and the Mac app share. Each hands it its own
//! main loop as a [`Clock`].

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use mailrs_domain::{AccountId, Folder, Target};
use mailrs_sync::{Changed, Listing, Loaded, Mailbox, Scope, Stop, View};

use super::feed::Named;
use super::{FollowAccount, Lists, Work};
use crate::core::Core;
use crate::sending::Clock;
use crate::wanted::Answer;

/// The store, the servers and the main loop, as the listing run asks them.
pub struct CoreLists(
    Rc<Core>,
    RefCell<Option<(Mailbox, Arc<crate::core::Lists>)>>,
    Rc<dyn Clock>,
);

impl CoreLists {
    /// Lists through `core`, waiting and starting work on `clock`, the
    /// frontend's main loop.
    pub fn new(core: Rc<Core>, clock: Rc<dyn Clock>) -> Self {
        Self(core, RefCell::new(None), clock)
    }

    /// Give each first page its own cursors before work reaches the
    /// runtime. An older task can start later without resetting this view.
    fn reader(&self, mailbox: &Mailbox, held: &Loaded) -> Arc<crate::core::Lists> {
        let mut current = self.1.borrow_mut();
        if held.count > 0 {
            if let Some((shown, reader)) = current.as_ref()
                && shown == mailbox
            {
                return Arc::clone(reader);
            }
            return Arc::new(self.0.lists().reader());
        }
        let reader = Arc::new(self.0.lists().reader());
        *current = Some((mailbox.clone(), Arc::clone(&reader)));
        reader
    }
}

impl Lists for CoreLists {
    fn is_remote(&self, mailbox: &Mailbox, scope: &Scope) -> bool {
        self.0.lists().is_remote_in(mailbox, scope)
    }

    fn list(
        &self,
        mailbox: Mailbox,
        scope: Scope,
        view: View,
        held: Loaded,
    ) -> Answer<'_, anyhow::Result<Listing>> {
        let lists = if matches!(
            &mailbox,
            Mailbox::Label { .. } | Mailbox::Standard { .. } | Mailbox::Unified(_)
        ) && self.0.lists().is_remote_in(&mailbox, &scope)
        {
            self.reader(&mailbox, &held)
        } else {
            self.0.lists()
        };
        Box::pin(
            self.0
                .call(async move { lists.list(&mailbox, &scope, &view, held).await }),
        )
    }

    fn cached_page(
        &self,
        mailbox: Mailbox,
        scope: Scope,
        view: View,
    ) -> Answer<'_, anyhow::Result<Listing>> {
        let lists = self.0.lists();
        Box::pin(
            self.0
                .call(async move { lists.cached_page(&mailbox, &scope, &view).await }),
        )
    }

    fn stored_search(
        &self,
        query: String,
        only: Option<AccountId>,
        scope: Scope,
        view: View,
    ) -> Answer<'_, anyhow::Result<Listing>> {
        let lists = self.0.lists();
        Box::pin(
            self.0
                .call(async move { lists.stored_search(&query, only, &scope, &view).await }),
        )
    }

    fn server_search(
        &self,
        mailbox: Mailbox,
        scope: Scope,
        view: View,
        stop: Stop,
    ) -> Answer<'_, anyhow::Result<Listing>> {
        let lists = self.0.lists();
        Box::pin(self.0.call(async move {
            lists
                .list_until(&mailbox, &scope, &view, Loaded::nothing(), &stop)
                .await
        }))
    }

    fn changed(
        &self,
        mailbox: Mailbox,
        named: Vec<Named>,
        view: View,
    ) -> Answer<'_, Option<Changed>> {
        let lists = self.0.lists();
        let call = self
            .0
            .call(async move { lists.changed(&mailbox, &named, &view).await });
        Box::pin(async move { call.await.unwrap_or(None) })
    }

    fn gone_from(&self, folder: Folder, targets: Vec<Target>) -> Answer<'_, Vec<Target>> {
        let actions = self.0.actions();
        let call = self
            .0
            .call(async move { actions.gone_from(folder, &targets).await });
        Box::pin(async move { call.await.unwrap_or_default() })
    }

    fn account(&self, account_id: AccountId) -> Option<FollowAccount> {
        self.0.account(account_id).map(FollowAccount::of)
    }

    fn follow(
        &self,
        account_id: AccountId,
        server_mailbox: String,
    ) -> Answer<'_, anyhow::Result<()>> {
        let account = self.0.account(account_id);
        Box::pin(async move {
            let account = account.ok_or(mailrs_sync::SyncError::UnknownAccount(account_id))?;
            self.0
                .call(async move { account.follow_mailbox(&server_mailbox).await })
                .await
        })
    }

    fn preview(&self, target: Target) -> Answer<'_, anyhow::Result<Option<String>>> {
        let lists = self.0.lists();
        Box::pin(self.0.call(async move { lists.preview(target).await }))
    }

    fn sleep(&self, time: Duration) -> Answer<'_, ()> {
        self.2.sleep(time)
    }

    fn spawn(&self, work: Work) {
        self.2.spawn(work);
    }
}
