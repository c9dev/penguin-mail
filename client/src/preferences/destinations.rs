//! Two rows on a mail account's settings: the calendar an invitation
//! accepted in its mail is saved to, and the account whose contacts get the
//! new recipients of what it sends. Both default to the account itself, so a
//! person with one account sees "Default" and nothing changes. Both front
//! ends read and write them here.

use std::collections::HashMap;

use anyhow::Result;
use mailrs_domain::calendar::Calendar;
use mailrs_domain::translate::{fill, gettext};
use mailrs_domain::{Account, AccountId};
use mailrs_store::accounts;
use mailrs_sync::Offers;

use crate::core::Core;

/// A calendar the invitation row offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarChoice {
    pub account: AccountId,
    pub calendar: String,
    pub label: String,
}

/// The name an account goes by in these lists: the person's own name for
/// it, else its address, with its provider after it when another account
/// shares the address (a Google account added for its calendar beside a
/// mail account).
fn account_name(account: &Account, all: &[Account], named: &HashMap<String, String>) -> String {
    let base = named
        .get(&account.email)
        .cloned()
        .unwrap_or_else(|| account.email.clone());
    match all.iter().filter(|a| a.email == account.email).count() {
        1 => base,
        _ => format!("{base}, {}", account.provider_name()),
    }
}

/// Every calendar a person can write to, account by account in the order
/// given, each labelled with its account so one account's calendars read
/// as a group.
pub fn calendar_choices(
    accounts: &[Account],
    calendars: &HashMap<AccountId, Vec<Calendar>>,
    named: &HashMap<String, String>,
) -> Vec<CalendarChoice> {
    let mut choices = Vec::new();
    for account in accounts {
        let name = account_name(account, accounts, named);
        for calendar in calendars.get(&account.id).into_iter().flatten() {
            if calendar.access.can_write() {
                choices.push(CalendarChoice {
                    account: account.id,
                    calendar: calendar.id.clone(),
                    label: fill(
                        // Translators: {calendar} is a calendar's name and {account} the account that holds it.
                        &gettext("{calendar} ({account})"),
                        &[("calendar", &calendar.name), ("account", &name)],
                    ),
                });
            }
        }
    }
    choices
}

/// Which row of the list, counting "Default" as 0, holds `chosen`.
pub fn position_of(choices: &[CalendarChoice], chosen: Option<&(AccountId, String)>) -> u32 {
    chosen
        .and_then(|(account, calendar)| {
            choices
                .iter()
                .position(|c| c.account == *account && c.calendar == *calendar)
        })
        .map_or(0, |at| at as u32 + 1)
}

/// One of the two rows: its words, what it offers, the first being the
/// account's own choice, and which is chosen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub title: String,
    pub subtitle: String,
    pub labels: Vec<String>,
    pub selected: u32,
}

impl Row {
    /// Whether the label at `index` is still `label`: the calendars and
    /// accounts can change between showing the row and the choice, and a
    /// choice made on an older list must not land on another entry.
    pub fn still(&self, index: u32, label: &str) -> bool {
        self.labels.get(index as usize).is_some_and(|l| l == label)
    }
}

/// Both rows of `account`, and what each label stands for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choices {
    pub account: AccountId,
    pub invitations: Row,
    pub contacts: Row,
    calendars: Vec<CalendarChoice>,
    others: Vec<AccountId>,
}

/// The rows of `account`, from every account with what its server offers,
/// the calendars each holds, the names the person gave addresses, and the
/// two choices the store keeps.
pub fn choices(
    account: AccountId,
    everyone: &[(Account, Offers)],
    calendars: &HashMap<AccountId, Vec<Calendar>>,
    named: &HashMap<String, String>,
    chosen: Option<&(AccountId, String)>,
    target: Option<AccountId>,
) -> Choices {
    let all: Vec<Account> = everyone.iter().map(|(a, _)| a.clone()).collect();
    let mut listed = calendar_choices(&all, calendars, named);
    // The store keeps the calendars of an account that offers none now, such
    // as one switched off in Online Accounts. No invitation is saved there.
    listed.retain(|c| {
        everyone
            .iter()
            .any(|(a, offers)| a.id == c.account && offers.calendar)
    });
    let mut labels = vec![gettext("Default")];
    labels.extend(listed.iter().map(|c| c.label.clone()));
    let invitations = Row {
        title: gettext("Calendar for Invitations"),
        subtitle: gettext(
            "Where events you accept here are saved. Your reply still goes out through this account.",
        ),
        labels,
        selected: position_of(&listed, chosen),
    };
    let others: Vec<Account> = everyone
        .iter()
        .filter(|(a, offers)| offers.contacts && a.id != account)
        .map(|(a, _)| a.clone())
        .collect();
    let mut labels = vec![gettext("This Account")];
    labels.extend(others.iter().map(|a| account_name(a, &others, named)));
    let contacts = Row {
        title: gettext("Save New Contacts To"),
        subtitle: gettext(
            "Where the people you write to are offered for saving when you send from this account.",
        ),
        labels,
        selected: target
            .and_then(|t| others.iter().position(|a| a.id == t))
            .map_or(0, |at| at as u32 + 1),
    };
    Choices {
        account,
        invitations,
        contacts,
        calendars: listed,
        others: others.iter().map(|a| a.id).collect(),
    }
}

/// Reads the rows of `account` from the store.
pub async fn read(
    core: &Core,
    account: AccountId,
    everyone: &[(Account, Offers)],
    named: &HashMap<String, String>,
) -> Result<Choices> {
    let (held, chosen, target) = core
        .read(move |c| {
            let mut held = HashMap::new();
            for one in accounts::list_accounts(c)? {
                held.insert(one.id, mailrs_store::calendar::calendars(c, one.id)?);
            }
            Ok((
                held,
                accounts::invitation_calendar(c, account)?,
                accounts::contacts_account(c, account)?,
            ))
        })
        .await?;
    Ok(choices(
        account,
        everyone,
        &held,
        named,
        chosen.as_ref(),
        target,
    ))
}

impl Choices {
    /// The calendar the invitations row's label `index` stands for; None
    /// for Default and for an index past the end.
    fn calendar_at(&self, index: u32) -> Option<(AccountId, String)> {
        (index as usize)
            .checked_sub(1)
            .and_then(|at| self.calendars.get(at))
            .map(|c| (c.account, c.calendar.clone()))
    }

    /// The account the contacts row's label `index` stands for; None for
    /// This Account and for an index past the end.
    fn contacts_at(&self, index: u32) -> Option<AccountId> {
        (index as usize)
            .checked_sub(1)
            .and_then(|at| self.others.get(at))
            .copied()
    }

    /// Keeps the calendar the label `index` names, Default for 0.
    pub async fn choose_calendar(&self, core: &Core, index: u32) -> Result<()> {
        let (id, pick) = (self.account, self.calendar_at(index));
        core.write(move |c| {
            let choice = pick.as_ref().map(|(a, cal)| (*a, cal.as_str()));
            accounts::set_invitation_calendar(c, id, choice)
        })
        .await
    }

    /// Keeps the account the label `index` names, This Account for 0.
    pub async fn choose_contacts(&self, core: &Core, index: u32) -> Result<()> {
        let (id, pick) = (self.account, self.contacts_at(index));
        core.write(move |c| accounts::set_contacts_account(c, id, pick))
            .await
    }
}

#[cfg(test)]
mod tests {
    use mailrs_domain::calendar::Access;
    use mailrs_domain::{AccountState, Provider};

    use super::*;

    fn account(id: AccountId, email: &str, provider: Provider, mail_off: bool) -> Account {
        Account {
            id,
            email: email.into(),
            state: AccountState::Ok,
            provider,
            provider_name: None,
            mail_off,
        }
    }

    fn cal(id: &str, name: &str, access: Access) -> Calendar {
        Calendar {
            id: id.into(),
            name: name.into(),
            access,
            ..Calendar::default()
        }
    }

    fn world() -> (Vec<Account>, HashMap<AccountId, Vec<Calendar>>) {
        let accounts = vec![
            account(1, "me@work.example", Provider::Imap, false),
            account(2, "me@work.example", Provider::Gmail, true),
            account(3, "me@home.example", Provider::Gmail, false),
        ];
        let calendars = HashMap::from([
            (
                2,
                vec![
                    cal("primary", "Personal", Access::Owner),
                    cal("team", "Team", Access::Writer),
                    cal("holidays", "Holidays", Access::Reader),
                ],
            ),
            (3, vec![cal("primary", "Home", Access::Owner)]),
        ]);
        (accounts, calendars)
    }

    #[test]
    fn the_list_holds_every_writable_calendar_of_every_account_in_account_order() {
        let (accounts, calendars) = world();
        let choices = calendar_choices(&accounts, &calendars, &HashMap::new());
        let got: Vec<_> = choices
            .iter()
            .map(|c| (c.account, c.calendar.as_str()))
            .collect();
        assert_eq!(got, [(2, "primary"), (2, "team"), (3, "primary")]);
    }

    #[test]
    fn two_accounts_at_one_address_are_told_apart_by_provider() {
        let (accounts, calendars) = world();
        let choices = calendar_choices(&accounts, &calendars, &HashMap::new());
        assert_eq!(choices[1].label, "Team (me@work.example, Gmail)");
        assert_eq!(choices[2].label, "Home (me@home.example)");
    }

    #[test]
    fn a_name_the_person_gave_replaces_the_address() {
        let (accounts, calendars) = world();
        let named = HashMap::from([("me@home.example".to_string(), "Home".to_string())]);
        let choices = calendar_choices(&accounts, &calendars, &named);
        assert_eq!(choices[2].label, "Home (Home)");
    }

    #[test]
    fn the_rows_offer_default_then_each_calendar_and_each_other_contacts_account() {
        let (accounts, calendars) = world();
        let everyone: Vec<(Account, Offers)> = accounts
            .into_iter()
            .map(|a| {
                let contacts = a.id != 1;
                (
                    a,
                    Offers {
                        contacts,
                        ..Offers::EVERYTHING
                    },
                )
            })
            .collect();
        let rows = choices(
            1,
            &everyone,
            &calendars,
            &HashMap::new(),
            Some(&(2, "team".into())),
            Some(3),
        );
        assert_eq!(rows.invitations.labels[0], "Default");
        assert_eq!(rows.invitations.labels.len(), 4);
        assert_eq!(rows.invitations.selected, 2);
        assert_eq!(rows.calendar_at(2), Some((2, "team".to_string())));
        assert_eq!(rows.calendar_at(0), None, "Default keeps no calendar");
        assert_eq!(rows.calendar_at(9), None);
        assert_eq!(
            rows.contacts.labels,
            ["This Account", "me@work.example", "me@home.example"],
            "every other account with contacts, by its address"
        );
        assert_eq!(rows.contacts.selected, 2);
        assert_eq!(rows.contacts_at(1), Some(2));
        assert_eq!(rows.contacts_at(0), None);
        assert!(rows.contacts.still(1, "me@work.example"));
        assert!(!rows.contacts.still(1, "me@home.example"), "the list moved");
        assert!(!rows.contacts.still(7, "me@work.example"));
    }

    #[test]
    fn an_account_that_offers_no_calendar_leaves_the_invitations_row() {
        let (accounts, calendars) = world();
        let everyone: Vec<(Account, Offers)> = accounts
            .into_iter()
            .map(|a| {
                let calendar = a.id != 2;
                (
                    a,
                    Offers {
                        calendar,
                        ..Offers::EVERYTHING
                    },
                )
            })
            .collect();
        let chosen = (2, "team".into());
        let rows = choices(
            1,
            &everyone,
            &calendars,
            &HashMap::new(),
            Some(&chosen),
            None,
        );
        assert_eq!(
            rows.invitations.labels,
            ["Default", "Home (me@home.example)"]
        );
        assert_eq!(rows.invitations.selected, 0);
        assert_eq!(rows.calendar_at(1), Some((3, "primary".to_string())));
    }

    #[test]
    fn the_row_shows_default_for_no_choice_and_for_a_calendar_that_went() {
        let (accounts, calendars) = world();
        let choices = calendar_choices(&accounts, &calendars, &HashMap::new());
        assert_eq!(position_of(&choices, None), 0);
        assert_eq!(position_of(&choices, Some(&(2, "team".into()))), 2);
        assert_eq!(position_of(&choices, Some(&(2, "gone".into()))), 0);
    }
}
