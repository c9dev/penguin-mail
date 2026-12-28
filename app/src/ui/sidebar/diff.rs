//! What the sidebar was last built from, and what a new read changed.
//!
//! An account starting or a label changing on one account is the common
//! read. It leaves the other accounts' rows alone, so the sidebar patches
//! the changed accounts' blocks instead of building every row again.

use std::collections::{HashMap, HashSet};

use mailrs_domain::{Account, AccountId, Label, SmartMailbox};
use mailrs_sync::Offers;

use super::{Extras, favorite_look, mailbox_choices};
use crate::ui::Mailbox;
use mailrs_client::settings::SidebarLayout;

/// A favorite's icon and colour.
type Look = (&'static str, Option<String>);

/// Everything outside the accounts' own blocks. Any change here builds
/// every row again.
#[derive(Debug, Clone, PartialEq)]
struct Shell {
    sidebar: SidebarLayout,
    vips: Vec<(String, String)>,
    smart: Vec<SmartMailbox>,
    muted_inboxes: HashSet<AccountId>,
    /// The accounts in the order shown, and the ones with a Junk folder,
    /// which words the Empty Junk of the rows above them.
    order: Vec<AccountId>,
    has_junk: HashSet<AccountId>,
    /// The Favorites rows, which name labels of any account, each with the
    /// icon and colour it wears.
    favorites: Vec<(String, String, Mailbox, Look)>,
}

/// Everything one account's block is made of.
#[derive(Debug, Clone, PartialEq)]
struct Block {
    account: Account,
    labels: Vec<Label>,
    offers: Offers,
    name: Option<String>,
    label_order: Option<HashMap<String, i64>>,
    not_downloading: bool,
    switchable: bool,
}

/// The inputs of one build of the sidebar.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Seen {
    shell: Shell,
    blocks: Vec<Block>,
}

/// What a read changed.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Change {
    Nothing,
    /// Only these accounts' blocks differ.
    Accounts(Vec<AccountId>),
    Everything,
}

impl Seen {
    pub(super) fn of(
        accounts: &[(Account, Vec<Label>)],
        extras: &Extras,
        offers: impl Fn(AccountId) -> Offers,
    ) -> Seen {
        let favorites = match &extras.sidebar.favorites {
            Some(wanted) => {
                let choices = mailbox_choices(accounts, &extras.smart, &extras.vips);
                wanted
                    .iter()
                    .filter_map(|favorite| {
                        let choice = choices.iter().find(|c| c.key == favorite.key)?;
                        Some((
                            favorite.key.clone(),
                            choice.name.clone(),
                            choice.mailbox.clone(),
                            favorite_look(choice, accounts, &offers),
                        ))
                    })
                    .collect()
            }
            None => Vec::new(),
        };
        Seen {
            shell: Shell {
                // Folding a folder changes no row, so it must not build them again.
                sidebar: SidebarLayout {
                    collapsed: Vec::new(),
                    ..extras.sidebar.clone()
                },
                vips: extras.vips.clone(),
                smart: extras.smart.clone(),
                muted_inboxes: extras.muted_inboxes.clone(),
                order: accounts.iter().map(|(a, _)| a.id).collect(),
                has_junk: accounts
                    .iter()
                    .filter(|(_, labels)| {
                        labels
                            .iter()
                            .any(|l| l.role == Some(mailrs_domain::Role::Junk))
                    })
                    .map(|(a, _)| a.id)
                    .collect(),
                favorites,
            },
            blocks: accounts
                .iter()
                .map(|(account, labels)| Block {
                    account: account.clone(),
                    labels: labels.clone(),
                    offers: offers(account.id),
                    name: extras.names.get(&account.id).cloned(),
                    label_order: extras.label_order.get(&account.id).cloned(),
                    not_downloading: extras.not_downloading.contains(&account.id),
                    switchable: extras.switchable.contains(&account.id),
                })
                .collect(),
        }
    }
}

/// What `new` changes from `old`.
pub(super) fn diff(old: &Seen, new: &Seen) -> Change {
    if old.shell != new.shell {
        return Change::Everything;
    }
    // The shell holds the order, so the blocks pair up by position.
    let changed: Vec<AccountId> = old
        .blocks
        .iter()
        .zip(&new.blocks)
        .filter(|(before, after)| before != after)
        .map(|(_, after)| after.account.id)
        .collect();
    match changed.is_empty() {
        true => Change::Nothing,
        false => Change::Accounts(changed),
    }
}

#[cfg(test)]
mod tests {
    use mailrs_domain::{AccountState, Provider};

    use super::*;

    fn account(id: AccountId) -> Account {
        Account {
            mail_off: false,
            id,
            email: format!("person{id}@example.com"),
            state: AccountState::Ok,
            provider: Provider::Gmail,
            provider_name: None,
        }
    }

    fn label(id: &str) -> Label {
        Label {
            role: None,
            account_id: 1,
            id: id.into(),
            name: id.into(),
            kind: mailrs_domain::LabelKind::User,
            color: None,
        }
    }

    fn seen(accounts: &[(Account, Vec<Label>)], extras: &Extras) -> Seen {
        Seen::of(accounts, extras, |_| Offers::EVERYTHING)
    }

    fn two() -> Vec<(Account, Vec<Label>)> {
        vec![
            (account(1), vec![label("Work")]),
            (account(2), vec![label("Home")]),
        ]
    }

    #[test]
    fn the_same_read_changes_nothing() {
        let extras = Extras::default();
        assert_eq!(
            diff(&seen(&two(), &extras), &seen(&two(), &extras)),
            Change::Nothing
        );
    }

    #[test]
    fn a_label_change_on_one_account_changes_that_account_only() {
        let extras = Extras::default();
        let before = seen(&two(), &extras);
        let mut after = two();
        after[0].1.push(label("Trips"));
        assert_eq!(
            diff(&before, &seen(&after, &extras)),
            Change::Accounts(vec![1])
        );
    }

    #[test]
    fn an_account_starting_changes_its_own_block_only() {
        let extras = Extras::default();
        let accounts = two();
        let before = Seen::of(&accounts, &extras, |_| Offers::EVERYTHING);
        let bare = Offers {
            rules: false,
            ..Offers::EVERYTHING
        };
        let after = Seen::of(&accounts, &extras, |id| match id {
            2 => bare,
            _ => Offers::EVERYTHING,
        });
        assert_eq!(diff(&before, &after), Change::Accounts(vec![2]));
    }

    #[test]
    fn a_renamed_account_or_a_failing_download_changes_its_block() {
        let before = seen(&two(), &Extras::default());
        let mut extras = Extras::default();
        extras.names.insert(2, "Home".into());
        extras.not_downloading.insert(1);
        assert_eq!(
            diff(&before, &seen(&two(), &extras)),
            Change::Accounts(vec![1, 2])
        );
    }

    #[test]
    fn a_new_account_or_a_new_order_builds_every_row() {
        let extras = Extras::default();
        let before = seen(&two(), &extras);
        let mut three = two();
        three.push((account(3), vec![]));
        assert_eq!(diff(&before, &seen(&three, &extras)), Change::Everything);
        let mut swapped = two();
        swapped.reverse();
        assert_eq!(diff(&before, &seen(&swapped, &extras)), Change::Everything);
    }

    #[test]
    fn a_change_outside_the_accounts_builds_every_row() {
        let before = seen(&two(), &Extras::default());
        let mut extras = Extras::default();
        extras.vips.push(("a@b.example".into(), "A".into()));
        assert_eq!(diff(&before, &seen(&two(), &extras)), Change::Everything);
        let mut hidden = Extras::default();
        hidden
            .sidebar
            .hidden
            .push("account:person1@example.com:label:Work".into());
        assert_eq!(diff(&before, &seen(&two(), &hidden)), Change::Everything);
    }

    #[test]
    fn a_junk_folder_appearing_builds_every_row() {
        let extras = Extras::default();
        let before = seen(&two(), &extras);
        let mut after = two();
        after[1].1.push(Label {
            role: Some(mailrs_domain::Role::Junk),
            ..label("Junk")
        });
        assert_eq!(diff(&before, &seen(&after, &extras)), Change::Everything);
    }

    #[test]
    fn a_favorite_that_names_a_changed_label_builds_every_row() {
        let mut extras = Extras::default();
        extras.sidebar.favorites = Some(vec![mailrs_client::settings::FavoriteMailbox {
            key: "account:person1@example.com:label:Work".into(),
            name: String::new(),
        }]);
        let before = seen(&two(), &extras);
        let mut after = two();
        after[0].1[0].name = "Jobs".into();
        assert_eq!(diff(&before, &seen(&after, &extras)), Change::Everything);
        // The favorite wears the label's colour.
        let mut after = two();
        after[0].1[0].color = Some("#cc3a21".into());
        assert_eq!(diff(&before, &seen(&after, &extras)), Change::Everything);
    }
}
