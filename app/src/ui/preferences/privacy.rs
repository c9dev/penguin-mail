//! The Privacy page: what was kept from senders, then the settings that
//! decide it.

use std::rc::Rc;

use adw::prelude::*;
use chrono::Local;
use gtk::glib;
use mailrs_client::preferences::pane::{self, Row};
use mailrs_client::preferences::privacy::{rows, since};
use mailrs_domain::translate::{fill, gettext};
use mailrs_store::privacy::Counts;

use crate::app::App;

#[derive(Clone)]
struct Shown {
    group: adw::PreferencesGroup,
    rows: Vec<(adw::ActionRow, gtk::Label)>,
}

impl Shown {
    fn set(&self, counts: &Counts) {
        self.group.set_title(&since(counts, Local::now()));
        for ((row, value), count) in self.rows.iter().zip(rows(counts)) {
            value.set_label(&count.count);
            // A screen reader gets the number with its title.
            row.upcast_ref::<gtk::Widget>()
                .reset_relation(gtk::AccessibleRelation::LabelledBy);
            crate::ui::name(
                row,
                &fill(
                    &gettext("{title}: {count}"),
                    &[("title", &count.title), ("count", &count.count)],
                ),
            );
        }
    }
}

pub(super) fn page(app: &Rc<App>) -> adw::PreferencesPage {
    let page = adw::PreferencesPage::builder()
        .title(gettext("Privacy"))
        .name("privacy")
        .icon_name("penguin-mail-shield-symbolic")
        .build();
    counts_group(app, &page);
    settings_group(app, &page);
    page.add(&crate::ui::lock_prefs::group(app));
    page
}

fn counts_group(app: &Rc<App>, page: &adw::PreferencesPage) {
    // The heading waits for the date in a space of its own, so the rows
    // do not move when it comes.
    let group = adw::PreferencesGroup::builder().title("\u{a0}").build();
    let empty = Counts {
        since: 0,
        pictures: 0,
        links: 0,
        receipts: 0,
    };
    let mut shown = Vec::new();
    for words in rows(&empty) {
        let row = adw::ActionRow::builder()
            .title(&words.title)
            .subtitle(&words.line)
            .build();
        let value = gtk::Label::builder()
            .css_classes(["privacy-count", "numeric"])
            .build();
        row.add_suffix(&value);
        group.add(&row);
        shown.push((row, value));
    }
    let note = adw::ActionRow::builder()
        .title(gettext(
            "Counted on this computer. Nothing is sent anywhere.",
        ))
        .build();
    note.add_css_class("privacy-note");
    let again = gtk::Button::builder()
        .label(gettext("Start Again"))
        .valign(gtk::Align::Center)
        .build();
    note.add_suffix(&again);
    group.add(&note);
    page.add(&group);
    let shown = Shown { group, rows: shown };

    let (app_, on) = (Rc::clone(app), shown.clone());
    glib::spawn_future_local(async move {
        let now = chrono::Utc::now().timestamp_millis();
        match app_
            .core
            .write(move |c| mailrs_store::privacy::counts(c, now))
            .await
        {
            Ok(counts) => on.set(&counts),
            Err(err) => tracing::warn!(error = %err, "could not read the privacy counts"),
        }
    });
    let app = Rc::clone(app);
    again.connect_clicked(move |_| {
        let (app, on) = (Rc::clone(&app), shown.clone());
        glib::spawn_future_local(async move {
            let now = chrono::Utc::now().timestamp_millis();
            let zeroed = app
                .core
                .write(move |c| {
                    mailrs_store::privacy::start_again(c, now)?;
                    mailrs_store::privacy::counts(c, now)
                })
                .await;
            match zeroed {
                Ok(counts) => on.set(&counts),
                Err(err) => tracing::warn!(error = %err, "could not start the counts again"),
            }
        });
    });
}

fn settings_group(app: &Rc<App>, page: &adw::PreferencesPage) {
    for shown in pane::privacy(&app.settings()) {
        let group = adw::PreferencesGroup::new();
        if let Some(title) = &shown.title {
            group.set_title(title);
        }
        for row in &shown.rows {
            match row {
                Row::Switch {
                    key,
                    title,
                    line,
                    on,
                    ..
                } => group.add(&switch_row(app, key, title, line.as_deref(), *on)),
                Row::Choice {
                    key,
                    title,
                    line,
                    labels,
                    selected,
                    ..
                } => group.add(&choice_row(
                    app,
                    key,
                    title,
                    line.as_deref(),
                    labels,
                    *selected,
                )),
            }
            // The list of allowed senders belongs under the pictures.
            if row.key() == "remote-images" {
                let senders = super::allowed_image_senders(app);
                senders.add_css_class("privacy-senders");
                group.add(&senders);
            }
        }
        page.add(&group);
    }
}

fn explain(row: &adw::ActionRow, line: &str) {
    row.set_subtitle(line);
    row.add_css_class("preference-explanation");
    row.set_tooltip_text(Some(line));
}

fn switch_row(
    app: &Rc<App>,
    key: &str,
    title: &str,
    line: Option<&str>,
    on: bool,
) -> adw::SwitchRow {
    let row = adw::SwitchRow::builder().title(title).active(on).build();
    if let Some(line) = line {
        explain(row.upcast_ref(), line);
    }
    let (app, key) = (Rc::clone(app), key.to_string());
    row.connect_active_notify(move |row| {
        if let Some(change) = pane::switch_change(&key, row.is_active()) {
            app.change_settings(change);
        }
    });
    row
}

fn choice_row(
    app: &Rc<App>,
    key: &str,
    title: &str,
    line: Option<&str>,
    labels: &[String],
    selected: usize,
) -> adw::ComboRow {
    let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
    let row = adw::ComboRow::builder()
        .title(title)
        .model(&gtk::StringList::new(&labels))
        .selected(u32::try_from(selected).unwrap_or(0))
        .build();
    if let Some(line) = line {
        explain(row.upcast_ref(), line);
    }
    let (app, key) = (Rc::clone(app), key.to_string());
    row.connect_selected_notify(move |row| {
        let change = pane::choice_change(&app.settings(), &key, row.selected() as usize);
        if let Some(change) = change {
            app.change_settings(change);
        }
    });
    row
}
