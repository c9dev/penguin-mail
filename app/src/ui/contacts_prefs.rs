//! Contacts and service servers belong to their account in Preferences.
//! The calendar page keeps reminders and GNOME Online Accounts together.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;
use mailrs_domain::translate::{fill, gettext, pgettext};
use mailrs_domain::{Account, AccountId, Provider};
use mailrs_store::services::{Miss, ServiceKind};
use mailrs_sync::{Missing, Offers, Withheld};

use crate::app::App;
use crate::ui::preferences::google_route::Contacts;
use mailrs_client::offered::reason;
use mailrs_client::settings::{Change, Settings};

/// The calendar settings and the accounts GNOME can show beside them.
pub fn calendar_page(
    app: &Rc<App>,
    accounts: &[(Account, Offers)],
    withheld: impl Fn(AccountId) -> Withheld,
    grant: impl Fn(AccountId) + Clone + 'static,
    calendar_rows: &[gtk::Widget],
) -> adw::PreferencesPage {
    let page = adw::PreferencesPage::builder()
        .title(gettext("Calendar"))
        .icon_name("x-office-calendar-symbolic")
        .name("calendar")
        .build();
    let missed = |id, missing| app.core.missed(id, missing);
    let known = |email: &str| crate::goa::known(&app.core, email);
    let (calendar, online) = calendar(accounts, &withheld, &missed, &known, grant, calendar_rows);
    page.add(&calendar);
    if let Some(online) = online {
        page.add(&online);
    }
    page
}

/// Adds the server settings and contacts control inside their account.
pub fn account_rows(
    app: &Rc<App>,
    settings: &Settings,
    account: &Account,
    offers: Offers,
    withheld: Withheld,
    grant: impl Fn(AccountId) + 'static,
    parent: &adw::ExpanderRow,
) -> Contacts {
    if matches!(
        account.provider,
        Provider::Imap | Provider::Pop3 | Provider::Jmap
    ) {
        let row = crate::ui::disclosure::row(adw::ExpanderRow::builder().use_markup(false)
            .title(gettext("Calendar, Contacts and Rules Servers"))
            .subtitle(gettext("Penguin Mail looks for these when you add an account, and signs in with the account's password, or the app password you gave for its calendar."))
            .build());
        row.add_css_class("preference-explanation");
        parent.add_row(&row);
        fill_servers(app, &row, account, &Rc::default());
    }
    // A Gmail account whose calendar is not connected says so in its own
    // Contacts row (`preferences::google_route`), which Connect fills; the
    // control joins that account's rows once the calendar connects.
    let grant: Rc<dyn Fn(AccountId)> = Rc::new(grant);
    let (weak_app, settings, owner) = (Rc::downgrade(app), settings.clone(), account.clone());
    let build: Rc<dyn Fn(Offers) -> gtk::Widget> = Rc::new(move |offers| {
        let Some(app) = weak_app.upgrade() else {
            return gtk::Box::new(gtk::Orientation::Vertical, 0).upcast();
        };
        let grant = Rc::clone(&grant);
        contact_control(&app, &settings, &owner, offers, withheld, move |id| {
            grant(id)
        })
    });
    let added = !mailrs_client::offered::calendar_link(account, offers).shows_connect();
    if added {
        parent.add_row(&build(offers));
    }
    Contacts { build, added }
}

/// A server's address and the user name the person typed for it, empty for
/// a login that is the account's own.
pub(crate) fn typed_server(
    found: &[mailrs_store::services::FoundService],
    kind: ServiceKind,
) -> (String, String) {
    found
        .iter()
        .find(|f| f.kind == kind)
        .map(|f| {
            let user = if f.source == "typed" {
                f.user_name.clone()
            } else {
                String::new()
            };
            (f.url.clone(), user)
        })
        .unwrap_or_default()
}

/// The rows an earlier fill put in an account's row. They are held
/// weakly, as is the account's row in the buttons' handlers: the buttons
/// live inside those rows, so a strong hold would keep every row, button
/// and the app alive after Preferences closes.
type Shown = Rc<RefCell<Vec<glib::WeakRef<adw::ActionRow>>>>;

/// Fills `row` with `account`'s server lines and its two buttons, after
/// taking out what an earlier fill put there.
fn fill_servers(app: &Rc<App>, row: &adw::ExpanderRow, account: &Account, shown: &Shown) {
    let (app, weak_row, account, shown) = (
        Rc::clone(app),
        row.downgrade(),
        account.clone(),
        Rc::clone(shown),
    );
    glib::spawn_future_local(async move {
        let found = app
            .core
            .services_found(account.id)
            .await
            .unwrap_or_default();
        let (refused_calendar, refused_contacts) = app.core.login_refusals(account.id);
        let rules_here = app.core.rules_here(account.id);
        // Preferences may have closed while the store answered.
        let Some(row) = weak_row.upgrade() else {
            return;
        };
        for old in shown.borrow_mut().drain(..) {
            if let Some(old) = old.upgrade() {
                row.remove(&old);
            }
        }
        let lines = mailrs_client::servers::lines(
            &found,
            refused_calendar.as_deref(),
            refused_contacts.as_deref(),
            rules_here,
        );
        for line in lines {
            let child = adw::ActionRow::builder()
                .use_markup(false)
                .title(&line.title)
                .subtitle(&line.subtitle)
                .build();
            if let Some(kind) = line.ask {
                let host = found
                    .iter()
                    .find(|f| f.kind == kind)
                    .map(|f| f.url.clone())
                    .unwrap_or_default();
                let use_it = gtk::Button::builder()
                    .label(gettext("Use It"))
                    .valign(gtk::Align::Center)
                    .css_classes(["flat"])
                    .build();
                crate::ui::name(
                    &use_it,
                    &fill(
                        &gettext("Use {host} for {account}"),
                        &[("host", &host), ("account", &account.email)],
                    ),
                );
                let (app, weak_row, account, shown) = (
                    Rc::clone(&app),
                    weak_row.clone(),
                    account.clone(),
                    Rc::clone(&shown),
                );
                use_it.connect_clicked(move |button| {
                    button.set_sensitive(false);
                    let (app, weak_row, account, shown) = (Rc::clone(&app), weak_row.clone(), account.clone(), Rc::clone(&shown));
                    glib::spawn_future_local(async move {
                        if let Err(err) = app.core.confirm_server(account.clone(), kind).await {
                            tracing::info!(account = account.id, %err, "the server did not take the login");
                        }
                        if let Some(row) = weak_row.upgrade() {
                            fill_servers(&app, &row, &account, &shown);
                        }
                    });
                });
                child.add_suffix(&use_it);
            }
            row.add_row(&child);
            shown.borrow_mut().push(child.downgrade());
        }
        let again = gtk::Button::builder()
            .label(gettext("Find Again"))
            .valign(gtk::Align::Center)
            .build();
        let edit = gtk::Button::builder()
            .label(gettext("Edit…"))
            .valign(gtk::Align::Center)
            .build();
        let holder = adw::ActionRow::builder().activatable(false).build();
        holder.add_suffix(&again);
        holder.add_suffix(&edit);
        row.add_row(&holder);
        shown.borrow_mut().push(holder.downgrade());
        {
            let (app, weak_row, account, shown) = (
                Rc::clone(&app),
                weak_row.clone(),
                account.clone(),
                Rc::clone(&shown),
            );
            again.connect_clicked(move |button| {
                button.set_sensitive(false);
                let (app, weak_row, account, shown) = (
                    Rc::clone(&app),
                    weak_row.clone(),
                    account.clone(),
                    Rc::clone(&shown),
                );
                glib::spawn_future_local(async move {
                    if let Err(err) = app.core.find_services(account.clone()).await {
                        tracing::info!(account = account.id, %err, "the search for servers failed");
                    }
                    if let Some(row) = weak_row.upgrade() {
                        fill_servers(&app, &row, &account, &shown);
                    }
                });
            });
        }
        let (calendar, contacts) = (
            typed_server(&found, ServiceKind::CalDav),
            typed_server(&found, ServiceKind::CardDav),
        );
        edit.connect_clicked(move |button| {
            let (again_app, again_row, again_account, again_shown) = (
                Rc::clone(&app),
                weak_row.clone(),
                account.clone(),
                Rc::clone(&shown),
            );
            super::dav_edit::present(
                &app,
                &account,
                (calendar.0.as_str(), calendar.1.as_str()),
                (contacts.0.as_str(), contacts.1.as_str()),
                button,
                move || {
                    if let Some(row) = again_row.upgrade() {
                        fill_servers(&again_app, &row, &again_account, &again_shown);
                    }
                },
            );
        });
    });
}

/// What one account's contacts switch shows.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ContactsRow {
    /// A switch, on as the person set it.
    Switch,
    /// The person unticked the contacts scope on Google's consent
    /// screen, or it has never been asked: a Grant Access row.
    Withheld,
    /// The server keeps no contacts to read.
    NotOffered(String),
}

fn contact_control(
    app: &Rc<App>,
    settings: &Settings,
    account: &Account,
    offers: Offers,
    withheld: Withheld,
    grant: impl Fn(AccountId) + 'static,
) -> gtk::Widget {
    if app.microsoft_owner(account.id).is_some() {
        return adw::SwitchRow::builder()
            .title(gettext("Contacts"))
            .subtitle(gettext("Shared mailboxes support mail only."))
            .active(false)
            .sensitive(false)
            .build()
            .upcast();
    }
    match contacts_row(
        account,
        offers,
        withheld,
        app.core.missed(account.id, Missing::Contacts),
    ) {
        ContactsRow::Withheld => {
            let row = grant_access_row(account, grant);
            row.set_title(&gettext("Contacts"));
            row.upcast()
        }
        ContactsRow::NotOffered(reason) => adw::SwitchRow::builder()
            .use_markup(false)
            .title(gettext("Contacts"))
            .subtitle(reason)
            .active(false)
            .sensitive(false)
            .build()
            .upcast(),
        ContactsRow::Switch => {
            let row = adw::SwitchRow::builder()
                .use_markup(false)
                .title(gettext("Contacts"))
                .active(settings.reads_contacts(&account.email))
                .build();
            super::preferences::dialog::explain(
                &row,
                &gettext(
                    "Penguin Mail can read an account's contacts: names, email addresses, photos, \
                 organizations, and phone numbers. It uses them to suggest recipients, to show \
                 faces beside mail, and to fill the card behind a sender's name. What it reads \
                 stays on this computer, and turning an account off deletes its contacts.",
                ),
            );
            let weak = Rc::downgrade(app);
            let email = account.email.clone();
            row.connect_active_notify(move |row| {
                if let Some(app) = weak.upgrade() {
                    app.change_settings(Change::AccountContacts {
                        email: email.clone(),
                        on: row.is_active(),
                    });
                }
            });
            row.upcast()
        }
    }
}

/// The subtitle of `account`'s contacts switch, and whether the switch
/// works: it does not on a server that keeps no contacts, and then the
/// subtitle says why.
fn contacts_row(
    account: &Account,
    offers: Offers,
    withheld: Withheld,
    missed: Option<Miss>,
) -> ContactsRow {
    if !offers.contacts {
        return ContactsRow::NotOffered(reason(account, Missing::Contacts, missed));
    }
    if withheld.contacts {
        return ContactsRow::Withheld;
    }
    ContactsRow::Switch
}

/// What one account's calendar row shows in Preferences.
#[derive(Debug, Clone, PartialEq, Eq)]
enum CalendarRow {
    /// The account can be added to GNOME Online Accounts.
    Available,
    /// The person unticked the calendar scope, or it has never been
    /// asked: a Grant Access row.
    Withheld,
    /// The server has no calendar to read.
    NotOffered(String),
}

/// Which accounts GNOME knows, since that is what puts their meetings in
/// GNOME Calendar and the clock. Answering an invitation needs nothing
/// here: sign-in already asked for the calendar permission. An account
/// whose server has no calendar, or whose own consent withheld it, gets
/// a row that says so instead. `settings_rows`, the calendar's own
/// settings, sit above the accounts.
///
/// The Online Accounts rows go in a group of their own, the second one
/// returned, so they do not sit among Event Reminders and Working Hours
/// under no heading. It is `None` when there are none.
fn calendar(
    accounts: &[(Account, Offers)],
    withheld: &impl Fn(AccountId) -> Withheld,
    missed: &impl Fn(AccountId, Missing) -> Option<Miss>,
    known: &impl Fn(&str) -> Option<bool>,
    grant: impl Fn(AccountId) + Clone + 'static,
    settings_rows: &[gtk::Widget],
) -> (adw::PreferencesGroup, Option<adw::PreferencesGroup>) {
    let group = adw::PreferencesGroup::builder()
        .title(gettext("Calendar"))
        .description(gettext(
            "Penguin Mail shows each account's meetings and reminds you before they start.",
        ))
        .build();
    let online = adw::PreferencesGroup::builder()
        .title(gettext("GNOME Online Accounts"))
        .description(gettext(
            "Add an account to GNOME Online Accounts to see its meetings in GNOME \
             Calendar and the clock too.",
        ))
        .build();
    let mut online_rows = 0;
    // The calendar's own settings come first, above the accounts.
    for row in settings_rows {
        group.add(row);
    }
    let mut online_accounts = true;
    for (account, offers) in accounts {
        if mailrs_client::offered::calendar_link(account, *offers).shows_connect() {
            let row = adw::ActionRow::builder()
                .use_markup(false)
                .title(&account.email)
                .subtitle(gettext("Not connected"))
                .build();
            let button = gtk::Button::builder()
                .label(gettext("Connect"))
                .valign(gtk::Align::Center)
                .build();
            crate::ui::name(
                &button,
                &fill(
                    &gettext("Connect the calendar for {account}"),
                    &[("account", &account.email)],
                ),
            );
            let (account_id, connect) = (account.id, grant.clone());
            button.connect_clicked(move |_| connect(account_id));
            row.add_suffix(&button);
            crate::ui::preferences::google_route::note_calendar_row(account.id, &row, &button);
            group.add(&row);
            continue;
        }
        match calendar_lack(
            account,
            *offers,
            withheld(account.id),
            missed(account.id, Missing::Calendar),
        ) {
            CalendarRow::NotOffered(lack) => {
                group.add(
                    &adw::ActionRow::builder()
                        .use_markup(false)
                        .title(&account.email)
                        .subtitle(lack)
                        .build(),
                );
                continue;
            }
            CalendarRow::Withheld => {
                group.add(&grant_access_row(account, grant.clone()));
                continue;
            }
            CalendarRow::Available => {}
        }
        if !online_accounts {
            continue;
        }
        let Some(known) = known(&account.email) else {
            // No Online Accounts on this desktop: there is nothing to add
            // the account to, so the rows would only say so.
            online_accounts = false;
            continue;
        };
        let row = adw::ActionRow::builder()
            .use_markup(false)
            .title(&account.email)
            .build();
        if known {
            row.set_subtitle(&pgettext("an account in Online Accounts", "Added"));
        } else {
            row.set_subtitle(&pgettext("an account in Online Accounts", "Not added"));
            let add = gtk::Button::builder()
                .label(gettext("Add to Online Accounts…"))
                .valign(gtk::Align::Center)
                .build();
            crate::ui::name(
                &add,
                &fill(
                    &gettext("Add {account} to GNOME Online Accounts"),
                    &[("account", &account.email)],
                ),
            );
            add.connect_clicked(|_| {
                gtk::glib::spawn_future_local(async {
                    if let Err(err) = crate::goa::open_online_accounts().await {
                        tracing::warn!(error = %err, "could not open Online Accounts");
                    }
                });
            });
            row.add_suffix(&add);
        }
        online.add(&row);
        online_rows += 1;
    }
    (group, (online_rows > 0).then_some(online))
}

/// Why `account`'s calendar row is not the Online Accounts row: the
/// server has none, or the person's own consent withheld it.
fn calendar_lack(
    account: &Account,
    offers: Offers,
    withheld: Withheld,
    missed: Option<Miss>,
) -> CalendarRow {
    if !offers.calendar {
        return CalendarRow::NotOffered(reason(account, Missing::Calendar, missed));
    }
    if withheld.calendar || withheld.calendar_list {
        return CalendarRow::Withheld;
    }
    CalendarRow::Available
}

/// A row for a withheld account: the reason below its address and a
/// Grant Access button that runs `grant`, named so a screen reader tells
/// several such rows apart.
fn grant_access_row(account: &Account, grant: impl Fn(AccountId) + 'static) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .use_markup(false)
        .title(&account.email)
        .subtitle(gettext("Not allowed when you signed in"))
        .build();
    let button = gtk::Button::builder()
        .label(gettext("Grant Access"))
        .valign(gtk::Align::Center)
        .css_classes(["flat"])
        .build();
    crate::ui::name(
        &button,
        &fill(
            &gettext("Grant Access for {account}"),
            &[("account", &account.email)],
        ),
    );
    let account_id = account.id;
    button.connect_clicked(move |_| grant(account_id));
    row.add_suffix(&button);
    row
}

#[cfg(test)]
mod tests {
    use mailrs_domain::{Account, AccountState, Provider};
    use mailrs_sync::{Missing, Offers, Withheld};

    use super::{CalendarRow, ContactsRow, calendar_lack, contacts_row};
    use mailrs_client::offered::reason;

    fn account() -> Account {
        Account {
            mail_off: false,
            id: 1,
            email: "me@gmail.com".into(),
            state: AccountState::Ok,
            provider: Provider::Gmail,
            provider_name: None,
        }
    }

    #[test]
    fn a_granted_account_switches_its_contacts_as_before() {
        assert_eq!(
            contacts_row(&account(), Offers::EVERYTHING, Withheld::NONE, None),
            ContactsRow::Switch
        );
        assert_eq!(
            calendar_lack(&account(), Offers::EVERYTHING, Withheld::NONE, None),
            CalendarRow::Available
        );
    }

    #[test]
    fn an_account_without_contacts_or_a_calendar_says_why() {
        let bare = Offers {
            contacts: false,
            calendar: false,
            ..Offers::EVERYTHING
        };
        assert_eq!(
            contacts_row(&account(), bare, Withheld::NONE, None),
            ContactsRow::NotOffered(reason(&account(), Missing::Contacts, None))
        );
        assert_eq!(
            calendar_lack(&account(), bare, Withheld::NONE, None),
            CalendarRow::NotOffered(reason(&account(), Missing::Calendar, None))
        );
    }

    #[test]
    fn a_withheld_account_gets_a_grant_access_row() {
        let withheld_contacts = Withheld {
            contacts: true,
            ..Withheld::NONE
        };
        assert_eq!(
            contacts_row(&account(), Offers::EVERYTHING, withheld_contacts, None),
            ContactsRow::Withheld
        );
        let withheld_calendar = Withheld {
            calendar: true,
            ..Withheld::NONE
        };
        assert_eq!(
            calendar_lack(&account(), Offers::EVERYTHING, withheld_calendar, None),
            CalendarRow::Withheld
        );
        let withheld_list = Withheld {
            calendar_list: true,
            ..Withheld::NONE
        };
        assert_eq!(
            calendar_lack(&account(), Offers::EVERYTHING, withheld_list, None),
            CalendarRow::Withheld
        );
    }
}
