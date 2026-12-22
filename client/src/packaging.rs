//! The kind of package this binary was built for, chosen at build time with
//! a cargo feature: `packaging-rpm`, `packaging-debian`, `packaging-arch`,
//! `packaging-flatpak`, `packaging-snap`, `packaging-nix` or
//! `packaging-appimage`, and none for the Ubuntu .deb, the tarball and a
//! build from source. It decides who installs new versions and whether skill
//! scripts can run.

use mailrs_domain::translate::gettext;

#[cfg(all(
    feature = "packaging-appimage",
    not(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))
))]
compile_error!("the AppImage package requires x86_64 or aarch64 Linux");

#[cfg(any(
    all(
        feature = "packaging-appimage",
        any(
            feature = "packaging-rpm",
            feature = "packaging-debian",
            feature = "packaging-arch",
            feature = "packaging-nix",
            feature = "packaging-flatpak",
            feature = "packaging-snap"
        )
    ),
    all(
        feature = "packaging-debian",
        any(
            feature = "packaging-rpm",
            feature = "packaging-arch",
            feature = "packaging-nix",
            feature = "packaging-flatpak",
            feature = "packaging-snap"
        )
    ),
    all(feature = "packaging-rpm", feature = "packaging-arch"),
    all(feature = "packaging-rpm", feature = "packaging-flatpak"),
    all(feature = "packaging-rpm", feature = "packaging-snap"),
    all(feature = "packaging-arch", feature = "packaging-flatpak"),
    all(feature = "packaging-arch", feature = "packaging-snap"),
    all(feature = "packaging-flatpak", feature = "packaging-snap"),
    all(feature = "packaging-nix", feature = "packaging-rpm"),
    all(feature = "packaging-nix", feature = "packaging-arch"),
    all(feature = "packaging-nix", feature = "packaging-flatpak"),
    all(feature = "packaging-nix", feature = "packaging-snap"),
))]
compile_error!("a build is for one kind of package; pick one packaging-* feature");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Packaging {
    /// The Ubuntu .deb, the tarball, or `scripts/install.sh`.
    Native,
    /// The .deb built on Debian 13, whose libraries the apt repository's
    /// Ubuntu builds cannot run on.
    Debian,
    Rpm,
    Arch,
    Flatpak,
    Snap,
    Nix,
    AppImage,
}

/// Who installs new versions of a package that does not update itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdatedBy {
    /// A new .deb from the releases page, by hand.
    Deb,
    Dnf,
    Pacman,
    Flatpak,
    SnapStore,
    Nix,
    AppImage,
}

pub const BUILT_FOR: Packaging = if cfg!(feature = "packaging-rpm") {
    Packaging::Rpm
} else if cfg!(feature = "packaging-debian") {
    Packaging::Debian
} else if cfg!(feature = "packaging-arch") {
    Packaging::Arch
} else if cfg!(feature = "packaging-flatpak") {
    Packaging::Flatpak
} else if cfg!(feature = "packaging-snap") {
    Packaging::Snap
} else if cfg!(feature = "packaging-nix") {
    Packaging::Nix
} else if cfg!(feature = "packaging-appimage") {
    Packaging::AppImage
} else {
    Packaging::Native
};

/// What sets one package apart, in one table so a new package kind is
/// one row.
struct Traits {
    updated_by: Option<UpdatedBy>,
    /// The sandbox the whole app runs in, by its product name.
    sandbox: Option<&'static str>,
}

impl Packaging {
    const fn traits(self) -> Traits {
        let (updated_by, sandbox) = match self {
            Packaging::Native => (None, None),
            Packaging::Debian => (Some(UpdatedBy::Deb), None),
            Packaging::Rpm => (Some(UpdatedBy::Dnf), None),
            Packaging::Arch => (Some(UpdatedBy::Pacman), None),
            Packaging::Flatpak => (Some(UpdatedBy::Flatpak), Some("Flatpak")),
            Packaging::Snap => (Some(UpdatedBy::SnapStore), Some("Snap")),
            Packaging::Nix => (Some(UpdatedBy::Nix), None),
            Packaging::AppImage => (Some(UpdatedBy::AppImage), None),
        };
        Traits {
            updated_by,
            sandbox,
        }
    }

    /// Who installs new versions, when the app does not.
    pub fn updated_by(self) -> Option<UpdatedBy> {
        self.traits().updated_by
    }

    /// The sandbox Flatpak or a snap puts the whole app in.
    pub fn sandbox_name(self) -> Option<&'static str> {
        self.traits().sandbox
    }

    /// Skill scripts run under bubblewrap, which cannot start inside the
    /// sandbox Flatpak or a strict snap already puts the app in. Running
    /// them without one would hand a skill the person's mail and keys, so
    /// skills stay off there.
    pub fn runs_skills(self) -> bool {
        self.sandbox_name().is_none()
    }
}

impl UpdatedBy {
    /// The line Preferences and the About window show in place of the
    /// update controls.
    pub fn line(self) -> String {
        match self {
            UpdatedBy::Deb => gettext("Download a new .deb to update"),
            UpdatedBy::Dnf => gettext("Updates come from dnf"),
            UpdatedBy::Pacman => gettext("Updates come from pacman"),
            UpdatedBy::Flatpak => gettext("Updates come from Flatpak"),
            UpdatedBy::SnapStore => gettext("Updates come from the Snap Store"),
            UpdatedBy::Nix => gettext("Updates come from Nix"),
            UpdatedBy::AppImage => gettext("Download a new AppImage to update"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rpm_arch_and_store_packages_leave_updates_to_someone_else() {
        assert_eq!(Packaging::Rpm.updated_by(), Some(UpdatedBy::Dnf));
        assert_eq!(Packaging::Debian.updated_by(), Some(UpdatedBy::Deb));
        assert_eq!(Packaging::Arch.updated_by(), Some(UpdatedBy::Pacman));
        assert_eq!(Packaging::Flatpak.updated_by(), Some(UpdatedBy::Flatpak));
        assert_eq!(Packaging::Snap.updated_by(), Some(UpdatedBy::SnapStore));
        assert_eq!(Packaging::Native.updated_by(), None);
    }

    #[test]
    fn the_appimage_never_installs_a_native_update() {
        assert!(Packaging::AppImage.updated_by().is_some());
        assert!(Packaging::AppImage.runs_skills());
        assert_eq!(Packaging::Nix.updated_by(), Some(UpdatedBy::Nix));
        assert_eq!(Packaging::Native.updated_by(), None);
    }

    #[test]
    fn skills_run_only_outside_another_sandbox() {
        assert!(Packaging::Native.runs_skills());
        assert!(Packaging::Rpm.runs_skills());
        assert!(Packaging::Debian.runs_skills());
        assert!(Packaging::Arch.runs_skills());
        assert!(Packaging::Nix.runs_skills());
        assert!(!Packaging::Flatpak.runs_skills());
        assert!(!Packaging::Snap.runs_skills());
    }

    #[test]
    fn a_plain_build_is_native() {
        if !cfg!(any(
            feature = "packaging-rpm",
            feature = "packaging-debian",
            feature = "packaging-arch",
            feature = "packaging-flatpak",
            feature = "packaging-snap",
            feature = "packaging-nix",
            feature = "packaging-appimage"
        )) {
            assert_eq!(BUILT_FOR, Packaging::Native);
        }
    }

    #[test]
    fn each_updater_names_itself() {
        assert_eq!(UpdatedBy::Dnf.line(), "Updates come from dnf");
        assert_eq!(UpdatedBy::Pacman.line(), "Updates come from pacman");
        assert_eq!(UpdatedBy::Flatpak.line(), "Updates come from Flatpak");
        assert_eq!(
            UpdatedBy::SnapStore.line(),
            "Updates come from the Snap Store"
        );
    }
}
