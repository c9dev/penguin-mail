//! Two rows on a mail account's Preferences: the calendar an invitation
//! accepted in its mail is saved to, and the account whose contacts get the
//! new recipients of what it sends. Both default to the account itself, so a
//! person with one account sees "Default" and nothing changes.

use std::collections::HashMap;
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;
use mailrs_domain::calendar::Calendar;
use mailrs_domain::translate::{fill, gettext};
use mailrs_domain::{Account, AccountId};
use mailrs_store::accounts;
use mailrs_sync::Offers;

use crate::app::App;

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
        _ => format!("{base} ({})", account.provider_name()),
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
                        // Translators: {calendar} is a calendar's name and {account} the account that holds it, as in "Team, in dana@example.com".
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

/// The two rows for `account`, added to its expander once the store has
/// said what there is to choose from. `everyone` lists every account with
/// what its server offers.
pub fn add_rows(
    app: &Rc<App>,
    account: &Account,
    everyone: &[(Account, Offers)],
    row: &adw::ExpanderRow,
) {
    let invitations = adw::ComboRow::builder()
        .title(gettext("Calendar for Invitations"))
        .subtitle(gettext(
            "Where events you accept here are saved. Your reply still goes out through this account.",
        ))
        .model(&gtk::StringList::new(&[&gettext("Default")]))
        .build();
    crate::ui::combo_value::widen_value(&invitations);
    let contacts = adw::ComboRow::builder()
        .title(gettext("Save New Contacts To"))
        .subtitle(gettext(
            "Where the people you write to are offered for saving when you send from this account.",
        ))
        .model(&gtk::StringList::new(&[&gettext("This Account")]))
        .build();
    crate::ui::combo_value::widen_value(&contacts);
    row.add_row(&invitations);
    row.add_row(&contacts);

    let (id, accounts_now) = (
        account.id,
        everyone
            .iter()
            .map(|(a, _)| a.clone())
            .collect::<Vec<Account>>(),
    );
    let with_contacts: Vec<Account> = everyone
        .iter()
        .filter(|(a, offers)| offers.contacts && a.id != id)
        .map(|(a, _)| a.clone())
        .collect();
    let named: HashMap<String, String> = app
        .settings()
        .account_names
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let (app, invitations, contacts) = (
        Rc::clone(app),
        invitations.downgrade(),
        contacts.downgrade(),
    );
    glib::spawn_future_local(async move {
        let read = app
            .core
            .read(move |c| {
                let mut held = HashMap::new();
                for account in accounts::list_accounts(c)? {
                    held.insert(
                        account.id,
                        mailrs_store::calendar::calendars(c, account.id)?,
                    );
                }
                Ok((
                    held,
                    accounts::invitation_calendar(c, id)?,
                    accounts::contacts_account(c, id)?,
                ))
            })
            .await;
        let (Ok((held, chosen, target)), Some(invitations), Some(contacts)) =
            (read, invitations.upgrade(), contacts.upgrade())
        else {
            return;
        };
        let choices = Rc::new(calendar_choices(&accounts_now, &held, &named));
        fill_calendars(&app, id, &invitations, &choices, chosen.as_ref());
        fill_contacts(&app, id, &contacts, &with_contacts, &named, target);
    });
}

fn fill_calendars(
    app: &Rc<App>,
    id: AccountId,
    row: &adw::ComboRow,
    choices: &Rc<Vec<CalendarChoice>>,
    chosen: Option<&(AccountId, String)>,
) {
    let mut names = vec![gettext("Default")];
    names.extend(choices.iter().map(|c| c.label.clone()));
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    row.set_model(Some(&gtk::StringList::new(&names)));
    row.set_selected(position_of(choices, chosen));
    // Connected after the selection above, which is not the person's choice.
    let (app, choices) = (Rc::clone(app), Rc::clone(choices));
    row.connect_selected_notify(move |row| {
        let pick = (row.selected() as usize)
            .checked_sub(1)
            .and_then(|at| choices.get(at))
            .map(|c| (c.account, c.calendar.clone()));
        let app = Rc::clone(&app);
        glib::spawn_future_local(async move {
            let saved = app
                .core
                .write(move |c| {
                    let choice = pick.as_ref().map(|(a, cal)| (*a, cal.as_str()));
                    accounts::set_invitation_calendar(c, id, choice)
                })
                .await;
            if let Err(err) = saved {
                tracing::warn!(account = id, error = %err, "could not keep the calendar for invitations");
            }
        });
    });
}

fn fill_contacts(
    app: &Rc<App>,
    id: AccountId,
    row: &adw::ComboRow,
    others: &[Account],
    named: &HashMap<String, String>,
    target: Option<AccountId>,
) {
    let all = others.to_vec();
    let mut names = vec![gettext("This Account")];
    names.extend(others.iter().map(|a| account_name(a, &all, named)));
    let list: Vec<&str> = names.iter().map(String::as_str).collect();
    row.set_model(Some(&gtk::StringList::new(&list)));
    row.set_selected(
        target
            .and_then(|t| others.iter().position(|a| a.id == t))
            .map_or(0, |at| at as u32 + 1),
    );
    let (app, others) = (Rc::clone(app), others.to_vec());
    row.connect_selected_notify(move |row| {
        let pick = (row.selected() as usize)
            .checked_sub(1)
            .and_then(|at| others.get(at))
            .map(|a| a.id);
        let app = Rc::clone(&app);
        glib::spawn_future_local(async move {
            let saved = app
                .core
                .write(move |c| accounts::set_contacts_account(c, id, pick))
                .await;
            if let Err(err) = saved {
                tracing::warn!(account = id, error = %err, "could not keep where new contacts go");
            }
        });
    });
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
        assert_eq!(choices[1].label, "Team in me@work.example (Gmail)");
        assert_eq!(choices[2].label, "Home in me@home.example");
    }

    #[test]
    fn a_name_the_person_gave_replaces_the_address() {
        let (accounts, calendars) = world();
        let named = HashMap::from([("me@home.example".to_string(), "Home".to_string())]);
        let choices = calendar_choices(&accounts, &calendars, &named);
        assert_eq!(choices[2].label, "Home in Home");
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
