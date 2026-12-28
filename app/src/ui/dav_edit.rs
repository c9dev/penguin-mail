//! Typing an IMAP account's CalDAV and CardDAV URLs, for a server
//! discovery did not find, each with a user name and password of its own
//! when the server wants them. Each URL is checked with its login, the
//! account's where none is typed, before it is kept.

use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;
use mailrs_client::add_account::refused_dav_certificate;
use mailrs_client::preferences::typed_servers::{self, Group, Typed};
use mailrs_domain::Account;
use mailrs_domain::translate::gettext;
use mailrs_store::services::FoundService;

use crate::app::App;

pub fn present(
    app: &Rc<App>,
    account: &Account,
    found: Vec<FoundService>,
    parent: &impl IsA<gtk::Widget>,
    done: impl Fn() + 'static,
) {
    let sheet = typed_servers::sheet(account, &found);
    let rows = |group: &Group| {
        (
            adw::EntryRow::builder()
                .title(&group.url_title)
                .text(&group.url)
                .build(),
            adw::EntryRow::builder()
                .title(&group.user_title)
                .text(&group.user)
                .build(),
            adw::PasswordEntryRow::builder()
                .title(&group.password_title)
                .build(),
        )
    };
    // A calendar account's own server is its sign-in: its rows stay out of
    // the dialog, empty, and `wanted` ignores them.
    let (caldav, caldav_user, caldav_password) = rows(&sheet.calendar.clone().unwrap_or(Group {
        url_title: String::new(),
        user_title: String::new(),
        password_title: String::new(),
        url: String::new(),
        user: String::new(),
    }));
    let (carddav, carddav_user, carddav_password) = rows(&sheet.contacts);
    let problem = gtk::Label::builder()
        .wrap(true)
        .xalign(0.0)
        .css_classes(["error"])
        .visible(false)
        .build();
    let group = adw::PreferencesGroup::builder()
        .description(&sheet.description)
        .build();
    let page = adw::PreferencesPage::new();
    if sheet.calendar.is_none() {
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
        .title(&sheet.title)
        .content_width(480)
        .child(&toolbar)
        .build();
    let (app, account, weak) = (Rc::clone(app), account.clone(), dialog.downgrade());
    let found = Rc::new(found);
    let done = Rc::new(done);
    save.connect_clicked(move |button| {
        let typed =
            |(url, user, password): (&adw::EntryRow, &adw::EntryRow, &adw::PasswordEntryRow)| {
                Typed {
                    url: url.text().to_string(),
                    user: user.text().to_string(),
                    password: password.text().to_string(),
                }
            };
        let wanted = typed_servers::wanted(
            &account,
            &found,
            typed((&caldav, &caldav_user, &caldav_password)),
            typed((&carddav, &carddav_user, &carddav_password)),
        );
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
            for server in wanted {
                let mut kept = typed_servers::keep(&app.core, &account, server.clone()).await;
                // Each certificate the person accepts lets the server be
                // tried again; it can show another on the way.
                while let Err(err) = &kept
                    && let Some(issue) = refused_dav_certificate(err)
                    && let Some(dialog) = weak.upgrade()
                    && super::certificate::ask(&dialog, &issue).await
                {
                    kept = match app.core.accept_certificate(account.id, &issue).await {
                        Ok(()) => typed_servers::keep(&app.core, &account, server.clone()).await,
                        refused => refused,
                    };
                }
                if let Err(err) = kept {
                    problem.set_label(&typed_servers::problem(&err));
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
