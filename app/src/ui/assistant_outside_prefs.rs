//! Preferences → AI → Other AI Apps: whether Claude Desktop, Claude Code
//! and other MCP clients on this computer may use the mail, calendar and
//! contacts, and the settings to paste into one.

use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;

use crate::app::App;
use mailrs_client::settings::Change;
use mailrs_domain::translate::gettext;

/// What an MCP client's configuration file holds to start this app, or
/// `None` when no command a client on the host could run is known.
fn client_settings() -> Option<String> {
    let (command, args) = client_command(
        mailrs_client::packaging::BUILT_FOR,
        std::env::var("FLATPAK_ID").ok().as_deref(),
        mailrs_client::exe::login().ok(),
    )?;
    serde_json::to_string_pretty(&serde_json::json!({
        "mcpServers": {
            mailrs_ai::bridge::SERVER_NAME: {"command": command, "args": args}
        }
    }))
    .ok()
}

/// The command, with its arguments, that a client outside the app starts.
/// It must work from the host and outlive this process: the AppImage file,
/// never the folder it unpacks or mounts into `/tmp`; Flatpak's own
/// launcher; the snap's command, which keeps the snap's runtime folder.
fn client_command(
    packaging: mailrs_client::packaging::Packaging,
    flatpak_id: Option<&str>,
    login: Option<(std::path::PathBuf, &'static [&'static str])>,
) -> Option<(String, Vec<String>)> {
    use mailrs_client::packaging::Packaging;
    let mut args: Vec<String> = Vec::new();
    let command = match packaging {
        Packaging::Flatpak => {
            let id = flatpak_id.unwrap_or("io.github.c9dev.penguin-mail");
            args.extend(["run".into(), "--command=penguin-mail".into(), id.into()]);
            "flatpak".to_string()
        }
        Packaging::Snap => "/snap/bin/penguin-mail".to_string(),
        _ => {
            let (path, flags) = login?;
            args.extend(flags.iter().map(|f| f.to_string()));
            let path = path.to_str()?.to_string();
            if path.starts_with("/tmp/") {
                return None;
            }
            path
        }
    };
    args.push("--mcp".into());
    Some((command, args))
}

pub fn group(app: &Rc<App>) -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder()
        .title(gettext("Other AI Apps"))
        .description(gettext(
            "Lets Claude Desktop, Claude Code and other MCP apps on this computer read, search, send, move and delete your mail, run your rules, and change your calendar events, contacts and tasks. Nothing asks first. Only programs you run can reach it, and only while Penguin Mail is open.",
        ))
        .build();
    // Without a place for the socket or a command a client can run, the
    // switch says so and stays off.
    let settings = client_settings().filter(|_| mailrs_ai::bridge::mcp_socket().is_some());
    let available = settings.is_some();
    let settings = settings.unwrap_or_default();
    let on = app.settings().mcp_server;
    let switch = adw::SwitchRow::builder()
        .title(gettext("Let Other AI Apps Use Penguin Mail"))
        .subtitle(match available {
            true => gettext("They act as you, with no question asked first"),
            false => gettext("Not available on this computer"),
        })
        .active(on && available)
        .sensitive(available)
        .build();
    let weak = Rc::downgrade(app);
    switch.connect_active_notify(move |row| {
        if let Some(app) = weak.upgrade() {
            app.change_settings(Change::McpServer(row.is_active()));
        }
    });
    group.add(&switch);

    let row = adw::ActionRow::builder()
        .title(gettext("Settings for the App"))
        .subtitle(format!("<tt>{}</tt>", glib::markup_escape_text(&settings)))
        .subtitle_lines(0)
        .subtitle_selectable(true)
        .visible(on && available)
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

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::client_command;
    use mailrs_client::packaging::Packaging;

    fn run(
        packaging: Packaging,
        id: Option<&str>,
        login: Option<(PathBuf, &'static [&'static str])>,
    ) -> Option<Vec<String>> {
        client_command(packaging, id, login).map(|(c, mut a)| {
            a.insert(0, c);
            a
        })
    }

    #[test]
    fn the_command_runs_from_the_host_and_names_no_temporary_folder() {
        let login = || Some((PathBuf::from("/usr/bin/penguin-mail"), &[][..]));
        assert_eq!(
            run(Packaging::Debian, None, login()),
            Some(vec!["/usr/bin/penguin-mail".into(), "--mcp".into()])
        );
        assert_eq!(
            run(
                Packaging::Flatpak,
                Some("io.github.c9dev.penguin-mail"),
                None
            ),
            Some(
                [
                    "flatpak",
                    "run",
                    "--command=penguin-mail",
                    "io.github.c9dev.penguin-mail",
                    "--mcp"
                ]
                .map(String::from)
                .to_vec()
            )
        );
        assert_eq!(
            run(Packaging::Snap, None, None),
            Some(vec!["/snap/bin/penguin-mail".into(), "--mcp".into()])
        );
        // An AppImage without FUSE unpacks itself again, from the file.
        let image = Some((
            PathBuf::from("/home/dana/Apps/Penguin_Mail.AppImage"),
            &["--appimage-extract-and-run"][..],
        ));
        assert_eq!(
            run(Packaging::AppImage, None, image),
            Some(
                [
                    "/home/dana/Apps/Penguin_Mail.AppImage",
                    "--appimage-extract-and-run",
                    "--mcp"
                ]
                .map(String::from)
                .to_vec()
            )
        );
        // A path under /tmp (an AppImage mount) is never offered.
        let mount = Some((PathBuf::from("/tmp/.mount_PenguiAbc/AppRun"), &[][..]));
        assert_eq!(run(Packaging::AppImage, None, mount), None);
        assert_eq!(run(Packaging::AppImage, None, None), None);
    }
}
