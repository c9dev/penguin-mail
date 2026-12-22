//! Typing an IMAP account's CalDAV and CardDAV URLs, for a server
//! discovery did not find, each with a user name and password of its own
//! when the server wants them. Each URL is checked with its login, the
//! account's where none is typed, before it is kept.

use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;
use mailrs_domain::translate::{fill, gettext, with_reason};
use mailrs_domain::{Account, Provider};
use mailrs_store::services::ServiceKind;

use crate::app::App;

/// A server's address and the user name kept with it when the person
/// typed one. The user name is empty for the account's own.
pub type Typed<'a> = (&'a str, &'a str);

/// An address and the user name and password typed beside it.
type NewServer = (String, (String, String));

pub fn present(
    app: &Rc<App>,
    account: &Account,
    calendar: Typed,
    contacts: Typed,
    parent: &impl IsA<gtk::Widget>,
    done: impl Fn() + 'static,
) {
    let rows =
        |url: &str, user: &str, url_title: String, user_title: String, password_title: String| {
            (
                adw::EntryRow::builder().title(url_title).text(url).build(),
                adw::EntryRow::builder()
                    .title(user_title)
                    .text(user)
                    .build(),
                adw::PasswordEntryRow::builder()
                    .title(password_title)
                    .build(),
            )
        };
    let (caldav, caldav_user, caldav_password) = rows(
        calendar.0,
        calendar.1,
        gettext("Calendar (CalDAV) URL"),
        gettext("Calendar User Name"),
        gettext("Calendar Password"),
    );
    let (carddav, carddav_user, carddav_password) = rows(
        contacts.0,
        contacts.1,
        gettext("Contacts (CardDAV) URL"),
        gettext("Contacts User Name"),
        gettext("Contacts Password"),
    );
    let problem = gtk::Label::builder()
        .wrap(true)
        .xalign(0.0)
        .css_classes(["error"])
        .visible(false)
        .build();
    let group = adw::PreferencesGroup::builder()
        .description(fill(
            &gettext("Leave a user name and password empty to sign in with {account}'s login."),
            &[("account", &account.email)],
        ))
        .build();
    let page = adw::PreferencesPage::new();
    // A calendar account's own server is its sign-in, so only the address
    // book beside it is typed here; its rows stay out of the dialog and,
    // unchanged, out of the save.
    if account.provider == Provider::CalDav {
        group.add(&carddav);
        group.add(&carddav_user);
        group.add(&carddav_password);
        page.add(&group);
    } else {
        group.add(&caldav);
        group.add(&caldav_user);
        group.add(&caldav_password);
        let contacts_group = adw::PreferencesGroup::new();
        contacts_group.add(&carddav);
        contacts_group.add(&carddav_user);
        contacts_group.add(&carddav_password);
        page.add(&group);
        page.add(&contacts_group);
    }
    let save = gtk::Button::builder()
        .label(gettext("Save"))
        .css_classes(["suggested-action"])
        .build();
    let header = adw::HeaderBar::new();
    header.pack_end(&save);
    let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
    content.append(&page);
    content.append(&problem);
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    toolbar.set_content(Some(&content));
    let dialog = adw::Dialog::builder()
        .title(gettext("Calendar and Contacts Servers"))
        .content_width(480)
        .child(&toolbar)
        .build();
    let (app, account, weak) = (Rc::clone(app), account.clone(), dialog.downgrade());
    let (was_calendar, was_contacts) = (
        (calendar.0.to_string(), calendar.1.to_string()),
        (contacts.0.to_string(), contacts.1.to_string()),
    );
    let done = Rc::new(done);
    save.connect_clicked(move |button| {
        // A change to the user name or a password typed again counts as
        // much as a new address: the server is checked with it.
        let wanted: Vec<(ServiceKind, Option<NewServer>)> = [
            (
                ServiceKind::CalDav,
                (&caldav, &caldav_user, &caldav_password),
                &was_calendar,
            ),
            (
                ServiceKind::CardDav,
                (&carddav, &carddav_user, &carddav_password),
                &was_contacts,
            ),
        ]
        .into_iter()
        .filter_map(|(kind, (url, user, password), was)| {
            let (url, user) = (
                url.text().trim().to_string(),
                user.text().trim().to_string(),
            );
            // An address the person emptied stops using that server.
            if url.is_empty() {
                return (!was.0.is_empty()).then_some((kind, None));
            }
            let changed = url != was.0 || user != was.1 || !password.text().is_empty();
            changed.then(|| (kind, Some((url, (user, password.text().to_string())))))
        })
        .collect();
        button.set_sensitive(false);
        let (app, account, weak, problem, button, done) = (
            Rc::clone(&app),
            account.clone(),
            weak.clone(),
            problem.clone(),
            button.clone(),
            Rc::clone(&done),
        );
        glib::spawn_future_local(async move {
            for (kind, server) in wanted {
                let done = match server {
                    Some((url, login)) => {
                        app.core
                            .use_typed_server(account.clone(), kind, url, login)
                            .await
                    }
                    None => app.core.drop_server(account.clone(), kind).await,
                };
                if let Err(err) = done {
                    problem.set_label(&with_reason(
                        &gettext("Could not use that server: {reason}"),
                        &err,
                        &[],
                    ));
                    problem.set_visible(true);
                    button.set_sensitive(true);
                    return;
                }
            }
            done();
            if let Some(dialog) = weak.upgrade() {
                dialog.close();
            }
        });
    });
    dialog.present(Some(parent));
}
