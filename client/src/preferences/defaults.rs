//! The default account, and the default for each task, as the pickers list
//! them.

use mailrs_domain::Account;
use mailrs_domain::translate::{fill, gettext};

use crate::settings::{AccountChoice, AccountUse, Change, Settings, accounts_for};

/// One picker: the general default account (`task` is `None`) or one task's.
#[derive(Debug, Clone, PartialEq)]
pub struct Picker {
    pub task: Option<AccountUse>,
    pub title: String,
    /// What a task picker's choices mean; the general one has none.
    pub explain: Option<String>,
    pub labels: Vec<String>,
    pub values: Vec<AccountChoice>,
    pub selected: usize,
    /// Off while there is no account to choose.
    pub enabled: bool,
}

/// The whole Defaults group.
#[derive(Debug, Clone, PartialEq)]
pub struct Pickers {
    pub general: Picker,
    /// Use Default Account for All Tasks.
    pub use_for_all: bool,
    /// The switch is off while there is no mail account.
    pub use_for_all_enabled: bool,
    /// Defaults by Task turn off while the one default serves them all.
    pub tasks_enabled: bool,
    pub tasks: Vec<Picker>,
}

pub fn task_title(task: AccountUse) -> String {
    match task {
        AccountUse::NewMessages => gettext("New Messages"),
        AccountUse::Replies => gettext("Replies"),
        AccountUse::Forwards => gettext("Forwards"),
        AccountUse::Calendar => gettext("Calendar Events"),
        AccountUse::Assistant => gettext("Assistant Actions"),
        AccountUse::Startup => gettext("At Startup"),
    }
}

pub fn automatic_label(task: AccountUse) -> String {
    match task {
        AccountUse::NewMessages => gettext("Account on Screen, Then First"),
        AccountUse::Replies => gettext("Account That Received the Message"),
        AccountUse::Forwards => gettext("Account of the Original Message"),
        AccountUse::Calendar => gettext("Last Calendar Account Used"),
        AccountUse::Assistant => gettext("Same as New Messages"),
        AccountUse::Startup => gettext("All Inboxes"),
    }
}

fn picker(settings: &Settings, accounts: &[Account], task: Option<AccountUse>) -> Picker {
    let accounts = accounts_for(task, accounts);
    let saved = task.map_or_else(
        || {
            settings
                .default_account
                .clone()
                .map_or(AccountChoice::Automatic, AccountChoice::Account)
        },
        |task| settings.account_defaults.choice(task).clone(),
    );
    let mut values = vec![AccountChoice::Automatic];
    let mut labels = vec![task.map_or_else(|| gettext("Automatic"), automatic_label)];
    if task.is_some() {
        values.push(AccountChoice::Default);
        labels.push(gettext("Use Default Account"));
    }
    for account in &accounts {
        values.push(AccountChoice::Account(account.email.clone()));
        labels.push(account.email.clone());
    }
    let same = |value: &AccountChoice| match (value, &saved) {
        (AccountChoice::Account(a), AccountChoice::Account(b)) => a.eq_ignore_ascii_case(b),
        _ => *value == saved,
    };
    // A saved account that was removed stays on show, so a change of
    // another row does not quietly drop the choice.
    let selected = values.iter().position(same).unwrap_or_else(|| {
        if let AccountChoice::Account(email) = &saved {
            values.push(saved.clone());
            labels.push(fill(
                &gettext("{account} (Not Available)"),
                &[("account", email)],
            ));
            values.len() - 1
        } else {
            0
        }
    });
    Picker {
        task,
        title: task.map_or_else(|| gettext("Default Account"), task_title),
        explain: task.map(|_| {
            gettext(
                "Automatic follows this task's context. Use Default Account follows the choice above.",
            )
        }),
        labels,
        values,
        selected,
        enabled: !accounts.is_empty(),
    }
}

pub fn pickers(settings: &Settings, accounts: &[Account]) -> Pickers {
    Pickers {
        general: picker(settings, accounts, None),
        use_for_all: settings.account_defaults.use_for_all,
        use_for_all_enabled: !mailrs_domain::mail_accounts(accounts).is_empty(),
        tasks_enabled: !settings.account_defaults.use_for_all,
        tasks: AccountUse::ALL
            .into_iter()
            .map(|task| picker(settings, accounts, Some(task)))
            .collect(),
    }
}

/// The change a picker's choice makes: a task's default, or the default
/// account over them all.
pub fn pick(settings: &Settings, task: Option<AccountUse>, choice: AccountChoice) -> Change {
    match task {
        Some(task) => {
            let mut defaults = settings.account_defaults.clone();
            defaults.set(task, choice);
            Change::AccountDefaults(defaults)
        }
        None => Change::DefaultAccount(match choice {
            AccountChoice::Account(email) => Some(email),
            _ => None,
        }),
    }
}

pub fn use_for_all(settings: &Settings, on: bool) -> Change {
    let mut defaults = settings.account_defaults.clone();
    defaults.use_for_all = on;
    Change::AccountDefaults(defaults)
}

#[cfg(test)]
mod tests {
    use mailrs_domain::{AccountState, Provider};

    use super::*;

    fn account(id: i64, email: &str, provider: Provider) -> Account {
        Account {
            mail_off: false,
            id,
            email: email.into(),
            state: AccountState::Ok,
            provider,
            provider_name: None,
        }
    }

    fn mail() -> Vec<Account> {
        vec![
            account(1, "a@example.com", Provider::Imap),
            account(2, "b@example.com", Provider::Imap),
        ]
    }

    #[test]
    fn a_task_picker_keeps_a_removed_account_as_not_available() {
        let mut settings = Settings::default();
        settings
            .account_defaults
            .set(AccountUse::Replies, AccountChoice::Account("gone@example.com".into()));
        let pickers = pickers(&settings, &mail());
        let replies = pickers
            .tasks
            .iter()
            .find(|p| p.task == Some(AccountUse::Replies))
            .unwrap();
        assert_eq!(
            replies.labels[replies.selected],
            "gone@example.com (Not Available)"
        );
    }

    #[test]
    fn use_default_for_all_turns_the_task_pickers_off() {
        let mut settings = Settings::default();
        assert!(pickers(&settings, &mail()).tasks_enabled);
        settings.account_defaults.use_for_all = true;
        assert!(!pickers(&settings, &mail()).tasks_enabled);
    }

    #[test]
    fn with_no_account_every_picker_and_the_switch_are_off() {
        let pickers = pickers(&Settings::default(), &[]);
        assert!(!pickers.general.enabled && !pickers.use_for_all_enabled);
        assert!(pickers.tasks.iter().all(|p| !p.enabled || p.task == Some(AccountUse::Calendar)));
    }

    #[test]
    fn a_task_picker_offers_automatic_then_the_default_then_each_account() {
        let pickers = pickers(&Settings::default(), &mail());
        let new = &pickers.tasks[0];
        assert_eq!(new.values[0], AccountChoice::Automatic);
        assert_eq!(new.values[1], AccountChoice::Default);
        assert_eq!(new.values.len(), 4);
        assert!(new.explain.is_some() && pickers.general.explain.is_none());
    }

    #[test]
    fn choosing_for_a_task_and_for_all_make_their_changes() {
        let settings = Settings::default();
        assert!(matches!(
            pick(&settings, None, AccountChoice::Account("a@example.com".into())),
            Change::DefaultAccount(Some(_))
        ));
        assert!(matches!(
            pick(&settings, None, AccountChoice::Automatic),
            Change::DefaultAccount(None)
        ));
        assert!(matches!(
            pick(&settings, Some(AccountUse::Replies), AccountChoice::Default),
            Change::AccountDefaults(_)
        ));
        let Change::AccountDefaults(defaults) = use_for_all(&settings, true) else {
            panic!()
        };
        assert!(defaults.use_for_all);
    }
}
