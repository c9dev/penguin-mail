//! Preferences → AI → Skills: the skills found on this computer, a switch
//! for each, and for a skill with scripts whether they may reach the
//! internet.

use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};

use crate::app::App;
use mailrs_client::assistant::sources::skills::{self, Skill, sandbox};
use mailrs_client::settings::Change;
use mailrs_domain::translate::{fill, fill_plural, gettext};

pub fn group(app: &Rc<App>) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::new();
    let section =
        crate::ui::disclosure::row(adw::ExpanderRow::builder().title(gettext("Skills")).build());
    group.add(&section);
    section.add_row(
        &adw::ActionRow::builder()
            .title(gettext("About Skills"))
            .subtitle(gettext(
                "Instructions the assistant follows for one kind of task, found in Penguin \
             Mail's skills folder and in Claude Code's. Each skill is off until you turn it \
             on. Scripts in a skill run in a sandbox that cannot reach your mail, keys or \
             home folder, and the assistant asks before each command.",
            ))
            .subtitle_lines(0)
            .build(),
    );
    if let Some(sandbox) = mailrs_client::packaging::BUILT_FOR.sandbox_name() {
        section.set_subtitle(&gettext("Not Available"));
        section.add_row(&off_row(sandbox));
        return group;
    }
    let open = gtk::Button::builder()
        .label(gettext("Open Folder"))
        .valign(gtk::Align::Center)
        .tooltip_text(gettext("Open Penguin Mail's skills folder"))
        .build();
    open.connect_clicked(open_folder);
    section.add_suffix(&open);

    // The folder scan and the sandbox test read the disk and start a
    // program, so they run off the window's thread.
    section.set_subtitle(&gettext("Looking Up…"));
    let app = Rc::clone(app);
    let section = section.clone();
    glib::spawn_future_local(async move {
        let Ok((found, unrunnable)) = gio::spawn_blocking(|| {
            let found = skills::discover(&skills::roots());
            let unrunnable = match found.iter().any(|skill| skill.has_scripts) {
                true => sandbox::check().err(),
                false => None,
            };
            (found, unrunnable)
        })
        .await
        else {
            return;
        };
        section.set_subtitle(&fill_plural(
            "{count} skill",
            "{count} skills",
            found.len(),
            &[("count", &found.len().to_string())],
        ));
        if let Some(reason) = unrunnable {
            let row = adw::ActionRow::builder()
                .title(gettext("Scripts Cannot Run"))
                .subtitle(glib::markup_escape_text(&reason))
                .build();
            row.add_prefix(&gtk::Image::from_icon_name("dialog-warning-symbolic"));
            section.add_row(&row);
        }
        if found.is_empty() {
            section.add_row(
                &adw::ActionRow::builder()
                    .title(gettext("No Skills Found"))
                    .subtitle(glib::markup_escape_text(&fill(
                        &gettext("Put a folder holding a SKILL.md file in {folder}."),
                        &[("folder", &skills::own_folder().to_string_lossy())],
                    )))
                    .build(),
            );
        }
        for skill in found {
            section.add_row(&skill_row(&app, &skill));
        }
    });
    group
}

/// Says why a Flatpak or a snap has no skills. `sandbox` is the product
/// the app runs inside.
fn off_row(sandbox: &str) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .title(gettext("Skills Are Off in This Version"))
        .subtitle(glib::markup_escape_text(&fill(
            &gettext(
                "Skill scripts run in a sandbox of their own, which cannot start inside the \
                 {sandbox} sandbox Penguin Mail runs in. The .deb and the rpm have skills.",
            ),
            &[("sandbox", sandbox)],
        )))
        .subtitle_lines(4)
        .build();
    row.add_prefix(&gtk::Image::from_icon_name("dialog-information-symbolic"));
    row
}

/// Where the skill came from, then what it does.
fn subtitle(skill: &Skill) -> String {
    glib::markup_escape_text(&fill(
        &gettext("{origin}: {description}"),
        &[
            ("origin", &skill.origin.label()),
            ("description", &skill.description),
        ],
    ))
    .to_string()
}

fn skill_row(app: &Rc<App>, skill: &Skill) -> gtk::Widget {
    let settings = app.settings().skill(&skill.id);
    let title = glib::markup_escape_text(&skill.name);
    if !skill.has_scripts {
        let row = adw::SwitchRow::builder()
            .title(title)
            .subtitle(subtitle(skill))
            .subtitle_lines(3)
            .active(settings.enabled)
            .build();
        let (weak, id) = (Rc::downgrade(app), skill.id.clone());
        row.connect_active_notify(move |row| {
            if let Some(app) = weak.upgrade() {
                app.change_settings(Change::SkillEnabled {
                    id: id.clone(),
                    on: row.is_active(),
                });
            }
        });
        return row.upcast();
    }
    // A skill with scripts opens to its second switch.
    let row = crate::ui::disclosure::row(
        adw::ExpanderRow::builder()
            .title(title)
            .subtitle(subtitle(skill))
            .subtitle_lines(3)
            .build(),
    );
    let on = gtk::Switch::builder()
        .active(settings.enabled)
        .valign(gtk::Align::Center)
        .build();
    crate::ui::name(
        &on,
        &fill(&gettext("Use the skill {skill}"), &[("skill", &skill.name)]),
    );
    row.add_suffix(&on);
    let (weak, id) = (Rc::downgrade(app), skill.id.clone());
    on.connect_active_notify(move |on| {
        if let Some(app) = weak.upgrade() {
            app.change_settings(Change::SkillEnabled {
                id: id.clone(),
                on: on.is_active(),
            });
        }
    });
    let network = adw::SwitchRow::builder()
        .title(gettext("Allow Network"))
        .subtitle(gettext(
            "Let this skill's scripts reach the internet. Without it they can only use \
             what is on this computer.",
        ))
        .active(settings.allow_network)
        .build();
    let (weak, id) = (Rc::downgrade(app), skill.id.clone());
    network.connect_active_notify(move |row| {
        if let Some(app) = weak.upgrade() {
            app.change_settings(Change::SkillNetwork {
                id: id.clone(),
                on: row.is_active(),
            });
        }
    });
    row.add_row(&network);
    row.upcast()
}

/// Creates Penguin Mail's skills folder when it is missing, readable by
/// this user alone like the rest of its folders, and shows it in Files.
fn open_folder(button: &gtk::Button) {
    let folder = skills::own_folder();
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    if let Err(err) = builder.create(&folder) {
        tracing::warn!(folder = %folder.display(), error = %err, "could not make the skills folder");
        return;
    }
    let window = button.root().and_downcast::<gtk::Window>();
    gtk::FileLauncher::new(Some(&gio::File::for_path(&folder))).launch(
        window.as_ref(),
        gio::Cancellable::NONE,
        |_| {},
    );
}
