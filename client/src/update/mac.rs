//! What a Mac's update check needs beyond the shared rules: which copy this
//! is, and whether a release's archive holds the same app.
//!
//! Two apps share the project's releases. The zip named
//! `penguin-mail-VERSION-macos-ARCH` holds the GTK app until the SwiftUI
//! app takes that name over ([`Edition`]), so the name cannot say. The
//! archive's own list of files can, and it sits at the end of the zip, so a
//! range of bytes answers without the whole download.

use std::path::Path;

use anyhow::{Context, bail};

use super::edition::Edition;
use super::version::{Asset, Method, Release};
use super::{Found, github, version};

/// The program only the SwiftUI app's bundle has.
const PROGRAM: &str = "/Contents/MacOS/PenguinMailApp";

/// How much of the archive's end is read. The GTK app's list of its 1844
/// files takes 260 KB, and the SwiftUI app has far fewer.
const TAIL: u64 = 1024 * 1024;

/// How this copy of the SwiftUI app gets a new version.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Copy {
    /// From a zip, by hand. This is the copy that looks for releases.
    Zip,
    /// `brew upgrade` brings it.
    Homebrew,
    /// A build tree or a test, which has no releases to follow.
    Build,
}

/// Which copy the program at `exe` is. `caskroom` says whether Homebrew
/// keeps a penguin-mail cask, whose app sits in Applications. Beside a
/// preview that cask is the GTK app's.
pub fn copy_at(exe: &Path, caskroom: bool, edition: Edition) -> Copy {
    let Some(app) = exe
        .parent()
        .filter(|folder| folder.ends_with("Contents/MacOS"))
        .and_then(|folder| folder.parent()?.parent())
    else {
        return Copy::Build;
    };
    if app.components().any(|c| c.as_os_str() == "target") {
        return Copy::Build;
    }
    let cask = Path::new("/Applications").join(edition.app());
    match caskroom && edition.has_cask() && app == cask {
        true => Copy::Homebrew,
        false => Copy::Zip,
    }
}

/// Which copy is running.
pub fn this_copy() -> Copy {
    let caskroom = ["/opt/homebrew", "/usr/local"]
        .iter()
        .any(|prefix| Path::new(prefix).join("Caskroom/penguin-mail").is_dir());
    crate::exe::path().map_or(Copy::Build, |exe| {
        copy_at(&exe, caskroom, Edition::THIS)
    })
}

/// The newest release that holds the SwiftUI app for this computer and is
/// newer than `running`.
pub async fn newer(
    client: &reqwest::Client,
    running: version::Version,
) -> anyhow::Result<Option<Found>> {
    match github::latest(client).await? {
        Some(release) => found_in(client, release, running, Edition::THIS).await,
        None => Ok(None),
    }
}

/// What `release` has for a copy of `edition`. A preview takes only
/// previews. Once a release has none and its plain zip holds the SwiftUI
/// app, that app has become the main one and no preview will follow. While
/// the plain zip holds the GTK app, a release without a preview says
/// nothing.
async fn found_in(
    client: &reqwest::Client,
    release: Release,
    running: version::Version,
    edition: Edition,
) -> anyhow::Result<Option<Found>> {
    if release.version <= running {
        return Ok(None);
    }
    if let Some(files) = version::pick(&release, &Method::MacApp(edition)) {
        let ours = holds_app(client, files.package, edition).await?;
        return Ok(ours.then_some(Found::Newer(release)));
    }
    if edition == Edition::Preview
        && let Some(files) = version::pick(&release, &Method::MacApp(Edition::Main))
        && holds_app(client, files.package, Edition::Main).await?
    {
        return Ok(Some(Found::Moved(release)));
    }
    Ok(None)
}

/// Whether the zip `asset` holds the SwiftUI app of `edition`.
async fn holds_app(
    client: &reqwest::Client,
    asset: &Asset,
    edition: Edition,
) -> anyhow::Result<bool> {
    let size = asset.size.context("the release does not say how big the zip is")?;
    let from = size.saturating_sub(TAIL);
    let tail = github::range(client, asset, from, size).await?;
    Ok(holds(&names(&tail)?, edition))
}

fn holds(names: &[String], edition: Edition) -> bool {
    names
        .iter()
        .any(|name| name.strip_prefix(edition.app()) == Some(PROGRAM))
}

/// The names in a zip's central directory, read from the archive's last
/// bytes. The bytes come from outside, so every offset is checked.
fn names(tail: &[u8]) -> anyhow::Result<Vec<String>> {
    const END: &[u8] = b"PK\x05\x06";
    const ENTRY: &[u8] = b"PK\x01\x02";
    let number = |at: usize, len: usize| -> anyhow::Result<usize> {
        let bytes = tail.get(at..at + len).context("the zip ends early")?;
        Ok(bytes
            .iter()
            .rev()
            .fold(0, |sum, byte| (sum << 8) | usize::from(*byte)))
    };
    let end = tail
        .windows(END.len())
        .rposition(|bytes| bytes == END)
        .context("no list of files at the zip's end")?;
    let size = number(end + 12, 4)?;
    let mut at = end
        .checked_sub(size)
        .context("the zip's list is longer than what was read")?;
    let mut names = Vec::new();
    while at < end {
        if tail.get(at..at + ENTRY.len()) != Some(ENTRY) {
            bail!("the zip's list does not read");
        }
        let (name, extra, comment) = (
            number(at + 28, 2)?,
            number(at + 30, 2)?,
            number(at + 32, 2)?,
        );
        let start = at + 46;
        let bytes = tail.get(start..start + name).context("the zip ends early")?;
        names.push(String::from_utf8_lossy(bytes).into_owned());
        at = start + name + extra + comment;
    }
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update::version::Version;

    /// A zip's end: the list of `files` and the record after it.
    fn zip_end(files: &[&str]) -> Vec<u8> {
        let mut list = Vec::new();
        for file in files {
            list.extend_from_slice(b"PK\x01\x02");
            list.extend_from_slice(&[0; 24]);
            list.extend_from_slice(&(file.len() as u16).to_le_bytes());
            list.extend_from_slice(&[2, 0, 0, 0]);
            list.extend_from_slice(&[0; 12]);
            list.extend_from_slice(file.as_bytes());
            list.extend_from_slice(&[7, 7]);
        }
        let mut out = b"the files themselves".to_vec();
        out.extend_from_slice(&list);
        out.extend_from_slice(b"PK\x05\x06");
        out.extend_from_slice(&[0; 8]);
        out.extend_from_slice(&(list.len() as u32).to_le_bytes());
        out.extend_from_slice(&[0; 6]);
        out
    }

    fn program() -> String {
        format!("{}{PROGRAM}", Edition::THIS.app())
    }

    #[test]
    fn the_zips_own_list_says_which_app_it_holds() {
        let main = "Penguin Mail.app/Contents/MacOS/PenguinMailApp";
        let preview = "Penguin Mail Preview.app/Contents/MacOS/PenguinMailApp";
        let gtk = "Penguin Mail.app/Contents/MacOS/penguin-mail";
        for (program, edition) in [
            (main, Some(Edition::Main)),
            (preview, Some(Edition::Preview)),
            (gtk, None),
        ] {
            let read = names(&zip_end(&["Penguin Mail.app/", program])).unwrap();
            assert_eq!(read, ["Penguin Mail.app/", program]);
            for asks in [Edition::Main, Edition::Preview] {
                assert_eq!(holds(&read, asks), edition == Some(asks), "{program}");
            }
        }
    }

    #[test]
    fn a_damaged_list_is_an_error_and_never_a_yes() {
        let whole = zip_end(&["Penguin Mail.app/", &program()]);
        for cut in 0..whole.len() {
            assert!(names(&whole[cut..]).is_ok_and(|n| n.len() == 2) || names(&whole[cut..]).is_err());
            let _ = names(&whole[..cut]);
        }
        let mut long = zip_end(&[&program()]);
        let end = long.len() - 10;
        long[end..end + 4].copy_from_slice(&[255; 4]);
        assert!(names(&long).is_err());
    }

    #[test]
    fn a_copy_in_applications_follows_homebrew_only_when_it_has_the_cask() {
        let exe = Path::new("/Applications/Penguin Mail.app/Contents/MacOS/PenguinMailApp");
        let main = |exe: &Path, caskroom| copy_at(exe, caskroom, Edition::Main);
        assert_eq!(main(exe, false), Copy::Zip);
        assert_eq!(main(exe, true), Copy::Homebrew);
        let elsewhere = Path::new("/Users/a/Penguin Mail.app/Contents/MacOS/PenguinMailApp");
        assert_eq!(main(elsewhere, true), Copy::Zip);
        let built = "/code/target/macos-app/Penguin Mail.app/Contents/MacOS/PenguinMailApp";
        assert_eq!(main(Path::new(built), false), Copy::Build);
        assert_eq!(main(Path::new("/code/.build/debug/x"), false), Copy::Build);
        // Beside a preview the cask is the GTK app's, so the preview looks
        // for its own releases.
        let preview = "/Applications/Penguin Mail Preview.app/Contents/MacOS/PenguinMailApp";
        assert_eq!(copy_at(Path::new(preview), true, Edition::Preview), Copy::Zip);
    }

    /// Serves one release, with `end` as the last bytes of its zip.
    fn server(tag: &str, zip: &str, end: Vec<u8>) -> (reqwest::Client, Release) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}", listener.local_addr().unwrap());
        let size = end.len() as u64;
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                let mut request = [0; 2048];
                let read = stream.read(&mut request).unwrap_or(0);
                let asked = String::from_utf8_lossy(&request[..read]).to_lowercase();
                assert!(asked.contains("range: bytes=0-"), "{asked}");
                let head = format!(
                    "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    end.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&end);
            }
        });
        let asset = |name: &str| Asset {
            name: name.into(),
            url: format!("{at}/{name}"),
            api: None,
            size: Some(size),
        };
        let release = Release {
            version: Version::parse(tag).unwrap(),
            page: String::new(),
            assets: vec![asset(zip), asset("SHA256SUMS")],
        };
        (github::client(), release)
    }

    #[tokio::test]
    async fn the_app_inside_is_read_from_a_range_of_the_zip() {
        let ours = |asset: Asset, client: reqwest::Client| async move {
            holds_app(&client, &asset, Edition::THIS).await.unwrap()
        };
        let (client, release) = server("2.0.0", "zip", zip_end(&[&program()]));
        assert!(ours(release.assets[0].clone(), client).await);
        let (client, release) = server("2.0.0", "zip", zip_end(&[GTK]));
        assert!(!ours(release.assets[0].clone(), client).await);
    }

    const MAIN: &str = "Penguin Mail.app/Contents/MacOS/PenguinMailApp";
    const PREVIEW: &str = "Penguin Mail Preview.app/Contents/MacOS/PenguinMailApp";
    const GTK: &str = "Penguin Mail.app/Contents/MacOS/penguin-mail";

    /// What a copy of `edition` at 1.0.0 makes of a release `tag` whose one
    /// zip goes out as `named`'s and holds `program`.
    async fn finds(edition: Edition, tag: &str, named: Edition, program: &str) -> Option<Found> {
        let zip = named.zip(&Version::parse(tag).unwrap());
        let zip = zip.replace(".zip", "-unsigned.zip");
        let (client, release) = server(tag, &zip, zip_end(&[program]));
        let running = Version::parse("1.0.0").unwrap();
        found_in(&client, release, running, edition).await.unwrap()
    }

    #[tokio::test]
    async fn a_preview_hears_when_the_swiftui_app_takes_the_plain_zip() {
        use Edition::{Main, Preview};
        let next = finds(Preview, "2.0.0", Preview, PREVIEW).await;
        assert!(matches!(next, Some(Found::Newer(_))), "{next:?}");
        let moved = finds(Preview, "2.0.0", Main, MAIN).await;
        assert!(matches!(moved, Some(Found::Moved(_))), "{moved:?}");
        // A release that went out without its preview is no such sign.
        assert_eq!(finds(Preview, "2.0.0", Main, GTK).await, None);
        // Neither is one that is not newer than this copy.
        assert_eq!(finds(Preview, "1.0.0", Main, MAIN).await, None);
        // The main app installs that release itself, and has nowhere to go
        // when a release has only a preview.
        let main = finds(Main, "2.0.0", Main, MAIN).await;
        assert!(matches!(main, Some(Found::Newer(_))), "{main:?}");
        assert_eq!(finds(Main, "2.0.0", Preview, PREVIEW).await, None);
    }
}
