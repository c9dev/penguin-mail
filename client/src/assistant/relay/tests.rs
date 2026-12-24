use std::path::PathBuf;

use super::*;

fn run_args(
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
        run_args(Packaging::Debian, None, login()),
        Some(vec!["/usr/bin/penguin-mail".into(), "--mcp".into()])
    );
    assert_eq!(
        run_args(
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
        run_args(Packaging::Snap, None, None),
        Some(vec!["/snap/bin/penguin-mail".into(), "--mcp".into()])
    );
    // An AppImage without FUSE unpacks itself again, from the file.
    let image = Some((
        PathBuf::from("/home/dana/Apps/Penguin_Mail.AppImage"),
        &["--appimage-extract-and-run"][..],
    ));
    assert_eq!(
        run_args(Packaging::AppImage, None, image),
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
    assert_eq!(run_args(Packaging::AppImage, None, mount), None);
    assert_eq!(run_args(Packaging::AppImage, None, None), None);
}

#[test]
fn the_settings_name_the_executable_and_dash_dash_mcp() {
    let json = settings_json(
        "/Applications/Penguin Mail.app/Contents/MacOS/penguin-mail",
        &["--mcp".into()],
    )
    .expect("settings");
    let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
    let server = &parsed["mcpServers"][mailrs_ai::bridge::SERVER_NAME];
    assert_eq!(
        server["command"],
        "/Applications/Penguin Mail.app/Contents/MacOS/penguin-mail"
    );
    assert_eq!(server["args"], serde_json::json!(["--mcp"]));
}

#[test]
fn the_switch_is_unavailable_without_a_socket_folder() {
    let settings = Settings {
        mcp_server: true,
        ..Settings::default()
    };
    let json = Some("{}".to_string());
    let without_socket = outside(&settings, None, json.clone());
    assert!(!without_socket.available);
    assert!(!without_socket.on, "a switch that cannot work reads off");
    assert_eq!(without_socket.switch_line, "Not available on this computer");
    assert!(without_socket.settings_json.is_empty());
    let without_command = outside(&settings, Some(PathBuf::from("/run/x/mcp.sock")), None);
    assert!(!without_command.available && !without_command.on);
    let ready = outside(&settings, Some(PathBuf::from("/run/x/mcp.sock")), json);
    assert!(ready.available && ready.on);
    assert_eq!(
        ready.switch_line,
        "They act as you, with no question asked first"
    );
    assert_eq!(ready.settings_json, "{}");
    let off = outside(
        &Settings::default(),
        Some(PathBuf::from("/run/x/mcp.sock")),
        Some("{}".into()),
    );
    assert!(off.available && !off.on);
}

#[test]
fn the_relay_picks_its_socket_from_its_flag() {
    let standing = Some(PathBuf::from("/run/x/mcp.sock"));
    assert_eq!(
        socket_for("--mcp", None, standing.clone()),
        Ok(PathBuf::from("/run/x/mcp.sock"))
    );
    assert_eq!(
        socket_for("--mcp-bridge", Some("/tmp/own.sock"), standing.clone()),
        Ok(PathBuf::from("/tmp/own.sock"))
    );
    assert!(socket_for("--mcp-bridge", None, standing).is_err());
    assert!(socket_for("--mcp", None, None).is_err());
    let args = |words: &[&str]| words.iter().map(|w| w.to_string()).collect::<Vec<_>>();
    assert!(is_relay(&args(&["penguin-mail", "--mcp"])));
    assert!(is_relay(&args(&["penguin-mail", "--mcp-bridge", "/x"])));
    assert!(!is_relay(&args(&["penguin-mail", "--demo"])));
    assert!(!is_relay(&args(&["penguin-mail"])));
}

#[test]
fn the_relay_exits_nonzero_without_a_socket() {
    let args = |words: &[&str]| words.iter().map(|w| w.to_string()).collect::<Vec<_>>();
    // No socket named.
    assert_eq!(run(&args(&["penguin-mail", "--mcp-bridge"])), 1);
    // A socket nothing listens on is found out when a call needs it, so
    // the relay waits on its input: the answer is the socket's, not ours.
    let folder = tempfile::tempdir().unwrap();
    let missing = folder.path().join("nothing.sock");
    assert!(
        socket_for("--mcp-bridge", missing.to_str(), None).is_ok(),
        "a named socket is taken as given"
    );
}
