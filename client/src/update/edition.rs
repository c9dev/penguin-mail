//! Which of the project's Mac apps the SwiftUI one is.
//!
//! It goes out in one of two ways. As the preview it stands beside the GTK
//! app, under a name, a bundle identifier and a zip of its own, so nobody on
//! the GTK app is offered it. As the main app it takes over the plain name
//! and the GTK app becomes Penguin Mail (Legacy). The one word in
//! `macos/App/edition` decides, for this code and, through
//! `scripts/mac-edition.sh`, for the scripts that build and pack both apps.

use super::version::{MAC_ARCH, Version};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edition {
    Preview,
    Main,
}

impl Edition {
    /// The one this copy was built as.
    pub const THIS: Edition = Edition::read(include_str!("../../../macos/App/edition"));

    const fn read(word: &str) -> Edition {
        match word.trim_ascii().as_bytes() {
            b"preview" => Edition::Preview,
            b"main" => Edition::Main,
            _ => panic!("macos/App/edition holds one word, preview or main"),
        }
    }

    /// The app's folder in Applications.
    pub const fn app(self) -> &'static str {
        match self {
            Edition::Preview => "Penguin Mail Preview.app",
            Edition::Main => "Penguin Mail.app",
        }
    }

    pub const fn identifier(self) -> &'static str {
        match self {
            Edition::Preview => "io.github.c9dev.PenguinMail.Preview",
            Edition::Main => "io.github.c9dev.PenguinMail",
        }
    }

    /// The folder beside the app that holds an update. Each edition has its
    /// own, since both may sit in Applications and update at once.
    pub(super) const fn stage(self) -> &'static str {
        match self {
            Edition::Preview => ".Penguin Mail Preview update",
            Edition::Main => ".Penguin Mail update",
        }
    }

    /// What the stage is called while it is being deleted.
    pub(super) const fn leaving(self) -> &'static str {
        match self {
            Edition::Preview => ".Penguin Mail Preview update leaving",
            Edition::Main => ".Penguin Mail update leaving",
        }
    }

    /// Whether Homebrew's penguin-mail cask installs this app. The cask
    /// follows the plain name, which the preview does not have.
    pub(super) fn has_cask(self) -> bool {
        self == Edition::Main
    }

    /// The name of the notarized zip `version` goes out in. The preview's
    /// name matches no pattern today's app or its cask looks for.
    pub(super) fn zip(self, version: &Version) -> String {
        let name = match self {
            Edition::Preview => "penguin-mail-preview",
            Edition::Main => "penguin-mail",
        };
        format!("{name}-{version}-macos-{MAC_ARCH}.zip")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_holds_one_word_with_or_without_a_line_end() {
        assert_eq!(Edition::read("preview\n"), Edition::Preview);
        assert_eq!(Edition::read("main"), Edition::Main);
    }

    #[test]
    #[should_panic(expected = "preview or main")]
    fn any_other_word_stops_the_build() {
        Edition::read("Preview");
    }

    #[test]
    fn the_two_editions_share_no_name() {
        let version = Version::parse("1.2.3").unwrap();
        let names = |edition: Edition| {
            [
                edition.app().to_string(),
                edition.identifier().into(),
                edition.stage().into(),
                edition.leaving().into(),
                edition.zip(&version),
            ]
        };
        for (preview, main) in names(Edition::Preview).iter().zip(&names(Edition::Main)) {
            assert_ne!(preview, main);
        }
    }

    /// The scripts name the bundle the updater then looks for.
    #[cfg(unix)]
    #[test]
    fn the_scripts_give_the_same_names() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let says = |what: &str| {
            let out = std::process::Command::new(root.join("scripts/mac-edition.sh"))
                .arg(what)
                .output()
                .unwrap();
            assert!(out.status.success(), "{what}");
            String::from_utf8(out.stdout).unwrap().trim().to_string()
        };
        assert_eq!(format!("{}.app", says("app-name")), Edition::THIS.app());
        assert_eq!(says("app-id"), Edition::THIS.identifier());
    }
}
