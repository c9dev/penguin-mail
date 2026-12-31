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

/// What one tick leaves for the host to say or ask.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Ticked {
    /// A line for each waiting change a server refused, ready to show.
    pub refused: Vec<String>,
    /// The accounts whose next waiting change would replace a script of
    /// the person's own, with that script's name. The change keeps
    /// waiting until the person says it may (`replace_and_send`).
    pub would_replace: Vec<(AccountId, String)>,
}

/// One pass over the accounts that have rules of their own.
pub async fn tick(rules: &impl Ticking, accounts: &[Account]) -> Ticked {
    let mut ticked = Ticked::default();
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
                ticked.refused.extend(
                    sent.refused
                        .iter()
                        .map(|words| crate::notices::rule_refused(words)),
                );
                if let Some(script) = sent.would_replace {
                    ticked.would_replace.push((account.id, script));
                }
            }
            Err(err) => tracing::info!(account = account.id, %err, "rule changes still wait"),
        }
    }
    ticked
}

/// The person said a waiting rule may take the place of their own script
/// on `account`'s server: Penguin Mail's rules take over, and the changes
/// that waited go out at once. Returns a line for each one refused.
pub async fn replace_and_send(core: &Core, account: AccountId) -> Vec<String> {
    let settings = core.gmail_settings();
    let sent = core
        .call(async move {
            settings.take_over_rules(account).await?;
            settings.send_rule_changes(account).await
        })
        .await;
    match sent {
        Ok(sent) => sent
            .refused
            .iter()
            .map(|words| crate::notices::rule_refused(words))
            .collect(),
        Err(err) => vec![crate::notices::rule_refused(&err.to_string())],
    }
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
        replacing: Option<String>,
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
            let would_replace = self.replacing.clone();
            Box::pin(async move {
                Ok(SentRules {
                    refused,
                    would_replace,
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
        // Imported mail runs no rules.
        let accounts = [
            account(1, Provider::Imap),
            account(2, Provider::Jmap),
            account(3, Provider::Local),
        ];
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
        assert_eq!(
            said.refused,
            ["A rule that waited was refused: no such folder"]
        );
    }

    #[test]
    fn a_change_that_would_replace_a_script_comes_back_to_be_asked() {
        let fake = Fake {
            online: true,
            replacing: Some("roundcube".into()),
            ..Fake::default()
        };
        let accounts = [account(2, Provider::Imap), account(3, Provider::Gmail)];
        let said = futures::executor::block_on(tick(&fake, &accounts));
        assert_eq!(said.would_replace, [(2, "roundcube".to_string())]);
        assert!(said.refused.is_empty());
    }
}
