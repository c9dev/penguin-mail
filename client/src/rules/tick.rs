//! The minute rules tick, for every frontend: local rules over mail no
//! new-mail event names (what an account's first listing brought, and what
//! arrived already read), and rule changes that waited for a ManageSieve
//! server. The GTK app drove this from its own timer; the host here only
//! says when.

use anyhow::Result;
use futures::future::LocalBoxFuture;
use mailrs_domain::{Account, AccountId, Provider};
use mailrs_sync::SentRules;

use crate::core::Core;

/// What one tick asks of the accounts' rules.
pub trait Ticking {
    /// Whether this account's rules run on this computer.
    fn here(&self, account: AccountId) -> bool;
    /// Whether the computer has a network.
    fn network(&self) -> bool;
    /// Runs the local rules over what is due.
    fn run(&self, account: AccountId) -> LocalBoxFuture<'_, Result<()>>;
    /// Sends the changes that waited for a server.
    fn send(&self, account: AccountId) -> LocalBoxFuture<'_, Result<SentRules>>;
}

impl Ticking for Core {
    fn here(&self, account: AccountId) -> bool {
        self.rules_here(account)
    }

    fn network(&self) -> bool {
        Core::network(self)
    }

    fn run(&self, account: AccountId) -> LocalBoxFuture<'_, Result<()>> {
        Box::pin(async move { self.run_rules(account).await.map(|_| ()) })
    }

    fn send(&self, account: AccountId) -> LocalBoxFuture<'_, Result<SentRules>> {
        Box::pin(self.send_rule_changes(account))
    }
}

/// One pass over the accounts that have rules of their own. Returns the
/// server's words for each change it refused, for the host to say.
pub async fn tick(rules: &impl Ticking, accounts: &[Account]) -> Vec<String> {
    let mut refused = Vec::new();
    for account in accounts.iter().filter(|a| {
        matches!(
            a.provider,
            Provider::Imap | Provider::Pop3 | Provider::Jmap | Provider::Ews
        )
    }) {
        if rules.here(account.id) {
            if let Err(err) = rules.run(account.id).await {
                tracing::warn!(account = account.id, %err, "local rules did not run");
            }
            continue;
        }
        if !rules.network() {
            continue;
        }
        match rules.send(account.id).await {
            Ok(sent) => {
                refused.extend(sent.refused);
                if sent.would_replace.is_some() {
                    tracing::info!(
                        account = account.id,
                        "a rule change waits for the person to say it may replace their script"
                    );
                }
            }
            Err(err) => tracing::info!(account = account.id, %err, "rule changes still wait"),
        }
    }
    refused
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    #[derive(Default)]
    struct Fake {
        here: Vec<AccountId>,
        online: bool,
        refusing: Vec<String>,
        calls: RefCell<Vec<String>>,
    }

    impl Ticking for Fake {
        fn here(&self, account: AccountId) -> bool {
            self.here.contains(&account)
        }
        fn network(&self) -> bool {
            self.online
        }
        fn run(&self, account: AccountId) -> LocalBoxFuture<'_, Result<()>> {
            self.calls.borrow_mut().push(format!("run {account}"));
            Box::pin(async { Ok(()) })
        }
        fn send(&self, account: AccountId) -> LocalBoxFuture<'_, Result<SentRules>> {
            self.calls.borrow_mut().push(format!("send {account}"));
            let refused = self.refusing.clone();
            Box::pin(async move {
                Ok(SentRules {
                    refused,
                    ..SentRules::default()
                })
            })
        }
    }

    fn account(id: AccountId, provider: Provider) -> Account {
        Account {
            mail_off: false,
            id,
            email: format!("{id}@example.com"),
            state: mailrs_domain::AccountState::Ok,
            provider,
            provider_name: None,
        }
    }

    #[test]
    fn local_rules_run_and_server_changes_are_sent() {
        let fake = Fake {
            here: vec![1],
            online: true,
            ..Fake::default()
        };
        let accounts = [account(1, Provider::Imap), account(2, Provider::Jmap)];
        futures::executor::block_on(tick(&fake, &accounts));
        assert_eq!(*fake.calls.borrow(), ["run 1", "send 2"]);
    }

    #[test]
    fn changes_wait_while_offline_but_local_rules_still_run() {
        let fake = Fake {
            here: vec![1],
            online: false,
            ..Fake::default()
        };
        let accounts = [account(1, Provider::Imap), account(2, Provider::Imap)];
        futures::executor::block_on(tick(&fake, &accounts));
        assert_eq!(*fake.calls.borrow(), ["run 1"]);
    }

    #[test]
    fn an_account_without_rules_of_its_own_is_left_alone() {
        let fake = Fake {
            online: true,
            ..Fake::default()
        };
        let accounts = [account(1, Provider::Gmail)];
        futures::executor::block_on(tick(&fake, &accounts));
        assert!(fake.calls.borrow().is_empty());
    }

    #[test]
    fn what_a_server_refused_comes_back_to_be_said() {
        let fake = Fake {
            online: true,
            refusing: vec!["no such folder".into()],
            ..Fake::default()
        };
        let said = futures::executor::block_on(tick(&fake, &[account(2, Provider::Imap)]));
        assert_eq!(said, ["no such folder"]);
    }
}
