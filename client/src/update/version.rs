//! Release versions and the file each kind of install fetches.

use std::fmt;
use std::path::PathBuf;

use super::edition::Edition;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}

impl Version {
    /// Reads `0.2.0` or a tag such as `v0.2.0`. Anything with a suffix is not
    /// a release this app offers.
    pub fn parse(text: &str) -> Option<Version> {
        let text = text.strip_prefix('v').unwrap_or(text);
        let mut parts = text.split('.').map(|p| p.parse::<u64>().ok());
        let version = Version {
            major: parts.next()??,
            minor: parts.next()??,
            patch: parts.next()??,
        };
        parts.next().is_none().then_some(version)
    }

    /// The version this binary was built as.
    pub fn running() -> Version {
        Version::parse(env!("CARGO_PKG_VERSION")).expect("Cargo.toml holds a plain version")
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

/// One file attached to a release, with the two addresses GitHub serves it
/// from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asset {
    pub name: String,
    /// The download link a browser follows.
    pub url: String,
    /// The same file through GitHub's API. It takes a separate path through
    /// GitHub's servers, which has kept working while the first failed.
    pub api: Option<String>,
    /// In bytes, as GitHub says it.
    pub size: Option<u64>,
}

/// A published version: its number, its page on GitHub, and its files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: Version,
    pub page: String,
    pub assets: Vec<Asset>,
}

/// How this copy was installed, which decides what an update fetches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Method {
    /// From the .deb, under `/usr`. apt replaces it, behind a password.
    Deb,
    /// From a tarball or `scripts/install.sh`, into a prefix the person owns.
    Local { prefix: PathBuf },
    /// From the Windows installer. The new installer replaces the files
    /// once this copy has quit.
    WindowsInstaller,
    /// The SwiftUI app, from its edition's zip. `mac::newer` also looks
    /// inside it.
    MacApp(Edition),
}

/// The files an update downloads.
#[derive(Debug)]
pub struct Download<'a> {
    pub package: &'a Asset,
    pub sums: &'a Asset,
    /// The project key's signature over the sums. The install refuses a
    /// release without one, and says so.
    pub signature: Option<&'a Asset>,
}

/// The architecture word in this build's .deb name.
#[cfg(target_arch = "aarch64")]
const DEB_ARCH: &str = "arm64";
#[cfg(not(target_arch = "aarch64"))]
const DEB_ARCH: &str = "amd64";

/// The CPU word in this build's macOS zip name.
#[cfg(target_arch = "aarch64")]
pub(super) const MAC_ARCH: &str = "arm64";
#[cfg(not(target_arch = "aarch64"))]
pub(super) const MAC_ARCH: &str = "x86_64";

/// The CPU word in this build's tarball name.
#[cfg(target_arch = "aarch64")]
const TARBALL_ARCH: &str = "aarch64";
#[cfg(not(target_arch = "aarch64"))]
const TARBALL_ARCH: &str = "x86_64";

/// The folder a tarball of `version` unpacks into, which is also its name
/// without `.tar.gz`.
pub fn tarball_name(version: &Version) -> String {
    format!("penguin-mail-{version}-{TARBALL_ARCH}")
}

/// The package this install method needs from a release, the sums to check
/// it by, and their signature. A release missing the package or the sums
/// offers nothing.
pub fn pick<'a>(release: &'a Release, method: &Method) -> Option<Download<'a>> {
    let v = release.version;
    let find = |name: &str| release.assets.iter().find(|a| a.name == name);
    let wanted = match method {
        Method::Deb => format!("penguin-mail_{v}_{DEB_ARCH}.deb"),
        Method::Local { .. } => format!("{}.tar.gz", tarball_name(&v)),
        Method::WindowsInstaller => format!("penguin-mail-{v}-setup.exe"),
        Method::MacApp(edition) => {
            // A build without Apple's certificates says so in its name.
            let signed = edition.zip(&v);
            match find(&signed) {
                Some(_) => signed,
                None => signed.replace(".zip", "-unsigned.zip"),
            }
        }
    };
    Some(Download {
        package: find(&wanted)?,
        sums: find("SHA256SUMS")?,
        signature: find("SHA256SUMS.asc"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn deb_name() -> String {
        format!("penguin-mail_0.2.0_{DEB_ARCH}.deb")
    }

    fn tarball() -> String {
        format!("{}.tar.gz", tarball_name(&Version::parse("0.2.0").unwrap()))
    }

    fn release(version: &str, names: &[&str]) -> Release {
        Release {
            version: Version::parse(version).unwrap(),
            page: String::new(),
            assets: names
                .iter()
                .map(|n| Asset {
                    name: n.to_string(),
                    url: format!("https://x/{n}"),
                    api: None,
                    size: None,
                })
                .collect(),
        }
    }

    #[test]
    fn a_version_reads_with_or_without_its_v() {
        assert_eq!(Version::parse("v0.1.10"), Version::parse("0.1.10"));
        assert_eq!(Version::parse("0.1.10").unwrap().to_string(), "0.1.10");
        assert_eq!(Version::parse("0.1"), None);
        assert_eq!(Version::parse("v0.1.x"), None);
        assert_eq!(Version::parse("0.1.0-rc1"), None);
        assert_eq!(Version::parse("0.1.0.4"), None);
    }

    #[test]
    fn versions_order_by_number_not_by_text() {
        assert!(Version::parse("0.1.10") > Version::parse("0.1.9"));
        assert!(Version::parse("1.0.0") > Version::parse("0.99.99"));
    }

    #[test]
    fn the_running_version_is_the_one_cargo_built() {
        assert_eq!(Version::running().to_string(), env!("CARGO_PKG_VERSION"));
    }

    #[test]
    fn the_windows_installer_fetches_its_setup_program() {
        let r = release(
            "0.2.0",
            &[
                "penguin-mail-0.2.0-setup.exe",
                "SHA256SUMS",
                "SHA256SUMS.asc",
            ],
        );
        let files = pick(&r, &Method::WindowsInstaller).unwrap();
        assert_eq!(files.package.name, "penguin-mail-0.2.0-setup.exe");
        assert!(files.signature.is_some());
    }

    #[test]
    fn each_install_method_fetches_its_own_file_and_the_sums() {
        let deb_name = deb_name();
        let tarball = tarball();
        let r = release(
            "0.2.0",
            &[
                deb_name.as_str(),
                "penguin-mail_0.2.0_other.deb",
                tarball.as_str(),
                "penguin-mail-0.2.0-x86_64.zip",
                "SHA256SUMS",
            ],
        );
        let deb = pick(&r, &Method::Deb).unwrap();
        assert_eq!(deb.package.name, deb_name);
        assert_eq!(deb.sums.name, "SHA256SUMS");
        let local = pick(
            &r,
            &Method::Local {
                prefix: "/home/a/.local".into(),
            },
        )
        .unwrap();
        assert_eq!(local.package.name, tarball);
    }

    #[test]
    fn a_release_with_both_cpus_gives_each_build_its_own_files() {
        let both = [
            "penguin-mail_0.2.0_amd64.deb",
            "penguin-mail_0.2.0_arm64.deb",
            "penguin-mail-0.2.0-x86_64.tar.gz",
            "penguin-mail-0.2.0-aarch64.tar.gz",
            "SHA256SUMS",
        ];
        let local = Method::Local {
            prefix: "/home/a/.local".into(),
        };
        let r = release("0.2.0", &both);
        let (deb, tar) = if cfg!(target_arch = "aarch64") {
            (
                "penguin-mail_0.2.0_arm64.deb",
                "penguin-mail-0.2.0-aarch64.tar.gz",
            )
        } else {
            (
                "penguin-mail_0.2.0_amd64.deb",
                "penguin-mail-0.2.0-x86_64.tar.gz",
            )
        };
        assert_eq!(pick(&r, &Method::Deb).unwrap().package.name, deb);
        assert_eq!(pick(&r, &local).unwrap().package.name, tar);
        // A release with only the other CPU's files offers nothing.
        let other: Vec<&str> = both
            .iter()
            .copied()
            .filter(|n| !n.contains(deb) && !n.contains(tar))
            .collect();
        let r = release("0.2.0", &other);
        assert!(pick(&r, &Method::Deb).is_none());
        assert!(pick(&r, &local).is_none());
    }

    #[test]
    fn the_signature_comes_with_the_sums_when_the_release_has_one() {
        let deb_name = deb_name();
        let signed = release(
            "0.2.0",
            &[deb_name.as_str(), "SHA256SUMS", "SHA256SUMS.asc"],
        );
        let files = pick(&signed, &Method::Deb).unwrap();
        assert_eq!(
            files.signature.map(|a| a.name.as_str()),
            Some("SHA256SUMS.asc")
        );
        // An unsigned release is still picked, so the install can say why
        // it refuses it.
        let unsigned = release("0.2.0", &[deb_name.as_str(), "SHA256SUMS"]);
        assert!(pick(&unsigned, &Method::Deb).unwrap().signature.is_none());
    }

    #[test]
    fn a_mac_takes_the_signed_zip_first_and_never_the_legacy_one() {
        let unsigned = format!("penguin-mail-0.2.0-macos-{MAC_ARCH}-unsigned.zip");
        let signed = format!("penguin-mail-0.2.0-macos-{MAC_ARCH}.zip");
        let legacy = format!("penguin-mail-legacy-0.2.0-macos-{MAC_ARCH}.zip");
        let both = release("0.2.0", &[&unsigned, &signed, "SHA256SUMS"]);
        let main = Method::MacApp(Edition::Main);
        assert_eq!(pick(&both, &main).unwrap().package.name, signed);
        let one = release("0.2.0", &[&legacy, &unsigned, "SHA256SUMS"]);
        assert_eq!(pick(&one, &main).unwrap().package.name, unsigned);
        let old = release("0.2.0", &[&legacy, "SHA256SUMS"]);
        assert!(pick(&old, &main).is_none());
    }

    #[test]
    fn a_preview_and_the_main_app_never_take_each_others_zip() {
        let plain = format!("penguin-mail-0.2.0-macos-{MAC_ARCH}-unsigned.zip");
        let preview = format!("penguin-mail-preview-0.2.0-macos-{MAC_ARCH}-unsigned.zip");
        let r = release("0.2.0", &[&plain, &preview, "SHA256SUMS"]);
        for (edition, wanted, other) in [
            (Edition::Preview, &preview, &plain),
            (Edition::Main, &plain, &preview),
        ] {
            let method = Method::MacApp(edition);
            assert_eq!(&pick(&r, &method).unwrap().package.name, wanted);
            let without = release("0.2.0", &[other, "SHA256SUMS"]);
            assert!(pick(&without, &method).is_none(), "{edition:?}");
        }
    }

    #[test]
    fn a_release_missing_a_file_offers_nothing() {
        let r = release("0.2.0", &["penguin-mail_0.2.0_amd64.deb"]);
        assert!(pick(&r, &Method::Deb).is_none());
    }
}
