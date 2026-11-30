//! Preferences → AI → Other AI Apps: whether Claude Desktop, Claude Code
//! and other MCP clients on this computer may use the mail, calendar and
//! contacts, and the settings to paste into one.

use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;

use crate::app::App;
use crate::settings::Change;
use mailrs_domain::translate::gettext;

/// What an MCP client's configuration file holds to start this app.
fn client_settings() -> String {
    let command = mailrs_ai::bridge::bridge_command()
        .map(|path| path.display().to_string())
        .unwrap_or_else(|_| "penguin-mail".into());
    serde_json::to_string_pretty(&serde_json::json!({
        "mcpServers": {
            mailrs_ai::bridge::SERVER_NAME: {"command": command, "args": ["--mcp"]}
        }
    }))
    .unwrap_or_default()
}

pub fn group(app: &Rc<App>) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder()
        .title(gettext("Other AI Apps"))
        .description(gettext(
            "Lets Claude Desktop, Claude Code and other MCP apps on this computer read, search, send, move and delete your mail, and change your calendar events and contacts. Nothing asks first. Only programs you run can reach it, and only while Penguin Mail is open.",
        ))
        .build();
    let on = app.settings().mcp_server;
    let switch = adw::SwitchRow::builder()
        .title(gettext("Let Other AI Apps Use Penguin Mail"))
        .subtitle(gettext("They act as you, with no question asked first"))
        .active(on)
        .build();
    let weak = Rc::downgrade(app);
    switch.connect_active_notify(move |row| {
        if let Some(app) = weak.upgrade() {
            app.change_settings(Change::McpServer(row.is_active()));
        }
    });
    group.add(&switch);

    let settings = client_settings();
    let row = adw::ActionRow::builder()
        .title(gettext("Settings for the App"))
        .subtitle(glib::markup_escape_text(&settings))
        .subtitle_lines(0)
        .subtitle_selectable(true)
        .css_classes(["monospace"])
        .visible(on)
        .build();
    let copy = gtk::Button::builder()
        .icon_name("edit-copy-symbolic")
        .valign(gtk::Align::Center)
        .css_classes(["flat"])
        .tooltip_text(gettext("Copy Settings"))
        .build();
    crate::ui::name(&copy, &gettext("Copy Settings"));
    let copied = crate::ui::copied::Copied::new(&copy);
    copy.connect_clicked(move |button| {
        button.clipboard().set_text(&settings);
        copied.show();
        button.announce(
            &gettext("Settings copied"),
            gtk::AccessibleAnnouncementPriority::Medium,
        );
    });
    row.add_suffix(&copy);
    group.add(&row);
    switch
        .bind_property("active", &row, "visible")
        .sync_create()
        .build();
    group
}
