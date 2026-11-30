//! Asking snapd whether the snap's plugs are connected. What the answer
//! means, and the last one found, are `mailrs_client::keyring_plug`.

use gtk::{gio, glib};
use mailrs_client::keyring_plug::{COMMAND, Plug, last_checked, read, remember};
use mailrs_domain::translate::{fill, gettext};

/// The plug that lets the snap read the desktop's Online Accounts, and
/// what connects it. Like the keyring's, the Snap Store does not connect it
/// on install.
pub const ACCOUNTS_PLUG: &str = "accounts-service";
pub const ACCOUNTS_COMMAND: &str = "snap connect penguin-mail:accounts-service";

/// The Online Accounts plug as snapd answers now, asked off the main
/// thread and not kept: the person may connect it while the app runs.
pub async fn accounts_plug() -> Plug {
    gio::spawn_blocking(|| read(mailrs_client::packaging::BUILT_FOR, || ask(ACCOUNTS_PLUG)))
        .await
        .unwrap_or(Plug::Unknown)
}

fn ask_snapctl() -> Option<i32> {
    ask("password-manager-service")
}

/// Runs `snapctl is-connected` for `plug`, which exits 0 when the plug is
/// connected and 1 when it is not.
pub fn ask(plug: &str) -> Option<i32> {
    let status = std::process::Command::new("snapctl")
        .args(["is-connected", plug])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    match status {
        Ok(status) => status.code(),
        Err(err) => {
            tracing::warn!(error = %err, "snapctl could not run");
            None
        }
    }
}

/// Reads the plug off the main thread, since snapctl talks to snapd. A
/// settled answer is kept for the run; any other is asked again, since
/// the person may have connected the plug while the app ran.
/// `unplugged_demo` stands in a disconnected plug for the demo, so its
/// notice can be seen without a snap.
pub async fn check(unplugged_demo: bool) -> Plug {
    if let Some(plug) = last_checked().filter(|plug| plug.settled()) {
        return plug;
    }
    let plug = if unplugged_demo {
        Plug::Disconnected
    } else {
        gio::spawn_blocking(|| read(mailrs_client::packaging::BUILT_FOR, ask_snapctl))
            .await
            .unwrap_or(Plug::Unknown)
    };
    if plug != Plug::NotNeeded {
        tracing::info!(?plug, "read the password-manager-service plug");
    }
    remember(plug);
    plug
}

/// The notice's words as Pango markup, with the command in monospace.
pub fn notice_markup() -> String {
    let words = gettext(
        "Penguin Mail cannot save sign-ins until the snap can reach your keyring. \
         Run {command} in a terminal, then restart Penguin Mail.",
    );
    fill(
        &glib::markup_escape_text(&words),
        &[(
            "command",
            &format!("<tt>{}</tt>", glib::markup_escape_text(COMMAND)),
        )],
    )
}

#[cfg(test)]
mod tests {
    use mailrs_client::packaging::Packaging;

    use super::*;

    #[test]
    fn the_accounts_plug_is_asked_by_its_own_name() {
        assert_eq!(read(Packaging::Snap, || Some(1)), Plug::Disconnected);
        assert_eq!(ACCOUNTS_PLUG, "accounts-service");
        assert_eq!(
            ACCOUNTS_COMMAND,
            "snap connect penguin-mail:accounts-service"
        );
        assert_ne!(ACCOUNTS_COMMAND, COMMAND);
    }

    #[test]
    fn the_notice_names_the_command_in_monospace_and_says_to_restart() {
        let markup = notice_markup();
        assert!(markup.contains(&format!("<tt>{COMMAND}</tt>")), "{markup}");
        assert!(markup.contains("restart"), "{markup}");
    }
}
