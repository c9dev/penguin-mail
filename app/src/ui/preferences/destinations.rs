//! Two rows on a mail account's Preferences: the calendar an invitation
//! accepted in its mail is saved to, and the account whose contacts get the
//! new recipients of what it sends. `client::preferences::destinations`
//! words them, says what they offer and keeps the choice.

use std::collections::HashMap;
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;
use mailrs_client::preferences::destinations::{self, Row};
use mailrs_domain::Account;
use mailrs_domain::translate::gettext;
use mailrs_sync::Offers;

use crate::app::App;

/// The two rows for `account`, added to its expander once the store has
/// said what there is to choose from. `everyone` lists every account with
/// what its server offers.
pub fn add_rows(
    app: &Rc<App>,
    account: &Account,
    everyone: &[(Account, Offers)],
    row: &adw::ExpanderRow,
) {
    let invitations = combo(
        &gettext("Calendar for Invitations"),
        &gettext(
            "Where events you accept here are saved. Your reply still goes out through this account.",
        ),
        &gettext("Default"),
    );
    let contacts = combo(
        &gettext("Save New Contacts To"),
        &gettext(
            "Where the people you write to are offered for saving when you send from this account.",
        ),
        &gettext("This Account"),
    );
    row.add_row(&invitations);
    row.add_row(&contacts);
    let (id, everyone) = (account.id, everyone.to_vec());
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
        let read = destinations::read(&app.core, id, &everyone, &named).await;
        let (Ok(choices), Some(invitations), Some(contacts)) =
            (read, invitations.upgrade(), contacts.upgrade())
        else {
            return;
        };
        let choices = Rc::new(choices);
        fill(&invitations, &choices.invitations);
        fill(&contacts, &choices.contacts);
        // Connected after the selections above, which are not the person's
        // choice.
        let (calendar_app, calendar_choices) = (Rc::clone(&app), Rc::clone(&choices));
        invitations.connect_selected_notify(move |row| {
            let (app, choices, index) = (
                Rc::clone(&calendar_app),
                Rc::clone(&calendar_choices),
                row.selected(),
            );
            glib::spawn_future_local(async move {
                if let Err(err) = choices.choose_calendar(&app.core, index).await {
                    tracing::warn!(account = id, error = %err, "could not keep the calendar for invitations");
                }
            });
        });
        contacts.connect_selected_notify(move |row| {
            let (app, choices, index) = (Rc::clone(&app), Rc::clone(&choices), row.selected());
            glib::spawn_future_local(async move {
                if let Err(err) = choices.choose_contacts(&app.core, index).await {
                    tracing::warn!(account = id, error = %err, "could not keep where new contacts go");
                }
            });
        });
    });
}

/// A row with a title, a line under it and, until the store answers, only
/// the account's own choice.
fn combo(title: &str, subtitle: &str, own: &str) -> adw::ComboRow {
    let row = adw::ComboRow::builder()
        .title(title)
        .subtitle(subtitle)
        .model(&gtk::StringList::new(&[own]))
        .build();
    crate::ui::combo_value::widen_value(&row);
    row
}

fn fill(combo: &adw::ComboRow, row: &Row) {
    let labels: Vec<&str> = row.labels.iter().map(String::as_str).collect();
    combo.set_model(Some(&gtk::StringList::new(&labels)));
    combo.set_selected(row.selected);
}
