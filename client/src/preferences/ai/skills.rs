//! Settings > AI > Skills: the skills found on this computer, a switch for
//! each, and for a skill with scripts whether they may reach the internet.
//!
//! A skill's instructions work anywhere. Its scripts run in a sandbox, so
//! where there is none the group says why and offers no Allow Network
//! switch: a Mac has no sandbox for them, and a Flatpak or a snap cannot
//! start one.

use std::path::PathBuf;

use mailrs_domain::translate::{fill, fill_plural, gettext};

use crate::assistant::sources::skills::{self, Skill, sandbox};
use crate::packaging;
use crate::settings::{Change, Settings};

/// What the computer says about skills: what was found, which sandbox the
/// package runs inside, and whether one can start.
#[derive(Debug, Clone)]
pub struct Look {
    pub found: Vec<Skill>,
    /// The product the app runs inside, for a Flatpak or a snap.
    pub packaged_in: Option<String>,
    /// Why scripts cannot run, when they cannot.
    pub scripts_blocked: Option<String>,
}

impl Look {
    /// Looks at this computer.
    pub fn here() -> Look {
        let found = skills::discover(&skills::roots());
        Look {
            scripts_blocked: match found.iter().any(|skill| skill.has_scripts) {
                true => scripts_blocked(),
                false => None,
            },
            found,
            packaged_in: packaging::BUILT_FOR.sandbox_name().map(str::to_string),
        }
    }
}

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

/// The group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skills {
    pub title: String,
    /// "3 skills", or "Not Available" where skills are off.
    pub count_line: String,
    pub about_title: String,
    pub about_line: String,
    pub open_label: String,
    pub open_tooltip: String,
    /// Set where a Flatpak or a snap has no skills at all.
    pub off: Option<Note>,
    /// Set when some skill has scripts and none can run.
    pub warning: Option<Note>,
    /// Set when no skill was found.
    pub empty: Option<Note>,
    pub rows: Vec<SkillRow>,
}

/// A titled line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub title: String,
    pub line: String,
}

/// One skill.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillRow {
    pub id: String,
    pub name: String,
    /// Where it came from, then what it does.
    pub line: String,
    pub enabled: bool,
    pub use_name: String,
    /// Present only for a skill with scripts that can run here.
    pub network: Option<Network>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Network {
    pub title: String,
    pub line: String,
    pub allowed: bool,
}

pub fn skills_group(settings: &Settings, look: &Look) -> Skills {
    let mut group = Skills {
        title: gettext("Skills"),
        count_line: String::new(),
        about_title: gettext("About Skills"),
        about_line: gettext(
            "Instructions the assistant follows for one kind of task, found in Penguin \
             Mail's skills folder and in Claude Code's. Each skill is off until you turn it \
             on. Scripts in a skill run in a sandbox that cannot reach your mail, keys or \
             home folder, and the assistant asks before each command.",
        ),
        open_label: gettext("Open Folder"),
        open_tooltip: gettext("Open Penguin Mail's skills folder"),
        off: None,
        warning: None,
        empty: None,
        rows: Vec::new(),
    };
    if let Some(sandbox) = &look.packaged_in {
        group.count_line = gettext("Not Available");
        group.off = Some(Note {
            title: gettext("Skills Are Off in This Version"),
            line: fill(
                &gettext(
                    "Skill scripts run in a sandbox of their own, which cannot start inside the \
                     {sandbox} sandbox Penguin Mail runs in. The .deb and the rpm have skills.",
                ),
                &[("sandbox", sandbox)],
            ),
        });
        return group;
    }
    group.count_line = fill_plural(
        "{count} skill",
        "{count} skills",
        look.found.len(),
        &[("count", &look.found.len().to_string())],
    );
    if let Some(reason) = &look.scripts_blocked {
        group.warning = Some(Note {
            title: gettext("Scripts Cannot Run"),
            line: reason.clone(),
        });
    }
    if look.found.is_empty() {
        group.empty = Some(Note {
            title: gettext("No Skills Found"),
            line: fill(
                &gettext("Put a folder holding a SKILL.md file in {folder}."),
                &[("folder", &skills::own_folder().to_string_lossy())],
            ),
        });
    }
    group.rows = look
        .found
        .iter()
        .map(|skill| {
            let saved = settings.skill(&skill.id);
            SkillRow {
                id: skill.id.clone(),
                name: skill.name.clone(),
                line: fill(
                    &gettext("{origin}: {description}"),
                    &[
                        ("origin", &skill.origin.label()),
                        ("description", &skill.description),
                    ],
                ),
                enabled: saved.enabled,
                use_name: fill(&gettext("Use the skill {skill}"), &[("skill", &skill.name)]),
                network: (skill.has_scripts && look.scripts_blocked.is_none()).then(|| Network {
                    title: gettext("Allow Network"),
                    line: gettext(
                        "Let this skill's scripts reach the internet. Without it they can only use \
                         what is on this computer.",
                    ),
                    allowed: saved.allow_network,
                }),
            }
        })
        .collect();
    group
}

/// The change that turns a skill on or off. Each skill is off until turned
/// on.
pub fn enable_change(id: &str, on: bool) -> Change {
    Change::SkillEnabled { id: id.into(), on }
}

/// The change that lets a skill's scripts reach the network, or not.
pub fn network_change(id: &str, on: bool) -> Change {
    Change::SkillNetwork { id: id.into(), on }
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
