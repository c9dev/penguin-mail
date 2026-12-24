//! Settings > AI > Skills: the skills found on this computer, a switch for
//! each, and for a skill with scripts whether they may reach the internet.
//!
//! A skill's instructions work anywhere. Its scripts run in a sandbox, so
//! where there is none the group says why and offers no Allow Network
//! switch: a Mac has no sandbox for them, and a Flatpak or a snap cannot
//! start one.

use std::path::PathBuf;

use mailrs_domain::translate::{fill, gettext};

use crate::assistant::sources::skills::{self, sandbox};

/// Why skill scripts cannot run here, or none when they can. A Mac has no
/// sandbox to run them in, which installing a package would not change.
pub fn scripts_blocked() -> Option<String> {
    if cfg!(target_os = "macos") {
        return Some(gettext(
            "Skill scripts run in a sandbox, which Penguin Mail cannot make on a Mac yet. \
             A skill's instructions still work.",
        ));
    }
    sandbox::check().err()
}

/// Creates Penguin Mail's skills folder when it is missing, readable by
/// this user alone like the rest of its folders, and gives its path for the
/// window to show.
pub fn open_folder() -> Result<PathBuf, String> {
    make_folder(skills::own_folder())
}

fn make_folder(folder: PathBuf) -> Result<PathBuf, String> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    match builder.create(&folder) {
        Ok(()) => Ok(folder),
        Err(err) => {
            tracing::warn!(folder = %folder.display(), error = %err, "could not make the skills folder");
            Err(fill(
                &gettext("Could not make the skills folder: {reason}"),
                &[("reason", &err.to_string())],
            ))
        }
    }
}

#[cfg(test)]
mod tests;
