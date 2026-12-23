//! The unread counts the Dock badge and the Dock menu show: the client's
//! count run over the owner's core, with each change of All Inboxes said
//! to Swift once.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use mailrs_client::core::Core;
use mailrs_client::sending::Clock;
use mailrs_client::tray_menu::AccountUnread;
use mailrs_client::unread::{Ask, Counted, Counter, Unread};
use mailrs_domain::AccountId;
use mailrs_sync::mailbox::Counts;

use crate::events::EngineEvent;
use crate::listing::OwnerClock;
use crate::owner::Owned;

/// The unread counts, read through the core's runtime.
pub(crate) struct OwnCounts(pub(crate) Rc<Core>);

impl Counter for OwnCounts {
    async fn count(&self, ask: Ask) -> Result<Counts, String> {
        let lists = self.0.lists();
        self.0
            .call(async move { mailrs_client::unread::read(&lists, ask).await })
            .await
            .map_err(|err| err.to_string())
    }
}

/// What the last count said.
#[derive(Default)]
pub(crate) struct Latest {
    pub(crate) all_inboxes: Cell<i64>,
    inboxes: RefCell<HashMap<AccountId, i64>>,
}

impl Latest {
    /// Each account's inbox count, the accounts named in order.
    pub(crate) fn accounts(&self, named: &[(AccountId, String)]) -> Vec<AccountUnread> {
        let inboxes = self.inboxes.borrow();
        named
            .iter()
            .map(|(id, email)| AccountUnread {
                id: *id,
                email: email.clone(),
                unread: inboxes.get(id).copied().unwrap_or(0),
            })
            .collect()
    }
}

impl Owned {
    /// Starts the counts, and says `UnreadChanged` when an inbox's count moves.
    pub(crate) fn start_unread(&self) {
        let clock = OwnerClock {
            core: Rc::clone(&self.core),
            tasks: self.tasks.spawner(),
        };
        let run = self.unread.start(move |time| Clock::sleep(&clock, time));
        self.tasks.spawner().spawn(Box::pin(run));
        let (latest, listener) = (Rc::clone(&self.latest), Arc::clone(&self.listener));
        self.unread.listen(Box::new(move |counted: &Counted| {
            let inboxes: HashMap<AccountId, i64> = counted
                .counts
                .mailboxes
                .iter()
                .filter_map(|(mailbox, count)| match mailbox {
                    mailrs_sync::mailbox::Mailbox::Standard {
                        account_id,
                        which: mailrs_sync::mailbox::Standard::Inbox,
                    } => Some((*account_id, *count)),
                    _ => None,
                })
                .collect();
            let total = counted.all_inboxes();
            // A message read in one inbox as another arrives elsewhere leaves
            // the total, and still changes the lines of the menus.
            let moved = latest.inboxes.replace(inboxes.clone()) != inboxes;
            if latest.all_inboxes.replace(total) != total || moved {
                listener.changed(EngineEvent::UnreadChanged {
                    all_inboxes: u32::try_from(total.max(0)).unwrap_or(u32::MAX),
                });
            }
        }));
        self.unread_accounts();
    }

    /// Tells the counts which accounts there are now.
    pub(crate) fn unread_accounts(&self) {
        let (core, unread) = (Rc::clone(&self.core), Rc::clone(&self.unread));
        self.tasks.spawner().spawn(Box::pin(async move {
            if let Ok(accounts) = core.read(mailrs_store::accounts::list_accounts).await {
                unread.set_accounts(
                    mailrs_domain::mail_accounts(&accounts)
                        .into_iter()
                        .map(|a| a.id)
                        .collect(),
                );
            }
        }));
    }
}

/// The type the owner keeps.
pub(crate) type Run = Rc<Unread<OwnCounts>>;
