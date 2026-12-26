//! Putting a new release of the SwiftUI app in this one's place.
//!
//! [`Site::prepare`] downloads the release into a folder beside the app,
//! and refuses it unless the project's key signed its checksum and the app
//! inside is the right one. Nothing the person runs changes until they
//! restart. Then the app quits the usual way, [`Site::swap`] exchanges the
//! two apps in one step, and [`Site::reopen`] leaves a small script that
//! opens the new one once this process has ended. The old app waits in the
//! folder until the new one is up, and comes back if it never is: the
//! script asks the old app's own program to exchange the two again
//! ([`Site::go_back`]), and a new version that runs but cannot open its
//! store offers the same on its start failure page.
//!
//! The exchange waits for the quit because macOS checks a running app's
//! signature against its files, and the keychain turns away an app whose
//! files changed under it.

use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use mailrs_domain::translate::gettext;

use super::edition::Edition;
use super::version::{self, Method, Release, Version};
use super::{github, signature};

const APP: &str = Edition::THIS.app();
const PROGRAM: &str = "Contents/MacOS/PenguinMailApp";

/// The folder beside the app that holds the update, hidden in the Finder.
/// It is on the app's own disk, so the exchange moves no bytes, and making
/// it shows that this person may change the app at all.
const STAGE: &str = Edition::THIS.stage();

/// What a stage is called while it is being deleted. A rename takes it from
/// the script in one step, where a delete that stops halfway would leave it
/// half an app to put back.
const LEAVING: &str = Edition::THIS.leaving();

/// In the stage: the version it holds, and the same file renamed once that
/// version did not go in.
const HOLDS: &str = "version";
const FAILED: &str = "failed";

/// Where this copy of the app is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Site {
    app: PathBuf,
}

impl Site {
    /// The site of the running app, or `None` outside a bundle.
    pub fn of_this_copy() -> Option<Site> {
        let exe = crate::exe::path().ok()?;
        let app = exe.ancestors().nth(3)?;
        (app.join(PROGRAM) == exe).then(|| Site::at(app))
    }

    fn at(app: &Path) -> Site {
        Site { app: app.into() }
    }

    /// The site of the app at `app`, which the rollback script hands an
    /// older copy's program. Only an app of this edition's name has one.
    pub fn named(app: &Path) -> Option<Site> {
        (app.file_name()? == APP).then(|| Site::at(app))
    }

    fn stage(&self) -> PathBuf {
        self.app.with_file_name(STAGE)
    }

    /// Downloads `release`, checks it and unpacks it beside the app. An
    /// error says why in words for the person, and leaves nothing behind.
    pub async fn prepare(&self, client: &github::Client, release: &Release) -> Result<(), String> {
        self.prepare_with(client, release, signature::RELEASE_KEY)
            .await
    }

    async fn prepare_with(
        &self,
        client: &github::Client,
        release: &Release,
        key: &[u8],
    ) -> Result<(), String> {
        let done = self.fetch_and_check(client, release, key).await;
        if done.is_err() {
            let _ = tokio::fs::remove_dir_all(self.stage()).await;
        }
        done
    }

    async fn fetch_and_check(
        &self,
        client: &github::Client,
        release: &Release,
        key: &[u8],
    ) -> Result<(), String> {
        let files = version::pick(release, &Method::MacApp(Edition::THIS))
            .ok_or_else(|| gettext("This release has no app for this Mac."))?;
        let stage = self.stage();
        make_stage(&stage).map_err(|err| {
            tracing::warn!(error = %err, "could not make the update's folder");
            gettext(
                "Penguin Mail cannot change the folder it is in. Download the release from its page instead.",
            )
        })?;
        // The sums count only once the project's key has signed them, and
        // the zip only once it matches them, so both checks come before
        // anything is unpacked.
        let sums = github::text(client, files.sums).await.map_err(fetch_words)?;
        let by = files.signature.ok_or_else(signature::unsigned_words)?;
        let by = github::text(client, by).await.map_err(fetch_words)?;
        if !signature::signed(sums.as_bytes(), &by, key) {
            return Err(signature::not_ours_words());
        }
        let zip = stage.join("download.zip");
        github::download(client, files.package, &zip)
            .await
            .map_err(fetch_words)?;
        let (name, version) = (files.package.name.clone(), release.version);
        let checked = tokio::task::spawn_blocking(move || {
            signature::verify(&zip, &sums, &name)?;
            unpack(&zip, &stage).map_err(disk_words)?;
            std::fs::remove_file(&zip).map_err(disk_words)?;
            check_app(&stage.join(APP), version)?;
            std::fs::write(stage.join(HOLDS), version.to_string()).map_err(disk_words)
        });
        checked.await.map_err(disk_words)?
    }

    /// The version that did not go in, when the last update failed.
    pub fn failed(&self) -> Option<Version> {
        let version = std::fs::read_to_string(self.stage().join(FAILED)).ok()?;
        Version::parse(version.trim())
    }

    /// The version the last update replaced, while it waits beside this app
    /// to be put back. None once this one has settled and cleared it, after
    /// an update that failed, and for one that was prepared and never went
    /// in: what waits then is newer than this app.
    pub fn previous(&self) -> Option<Version> {
        let stage = self.stage();
        let holds = std::fs::read_to_string(stage.join(HOLDS)).ok()?;
        let here = plist(&self.app, "CFBundleShortVersionString").ok()?;
        if Version::parse(holds.trim())? != Version::parse(&here)? {
            return None;
        }
        let old = stage.join(APP);
        if !old.join(PROGRAM).is_file() {
            return None;
        }
        Version::parse(&plist(&old, "CFBundleShortVersionString").ok()?)
    }

    /// Puts the app the last update replaced back in this one's place, in
    /// one step, and marks that update failed: the old app says so when it
    /// starts, and the script watching the new one stops. The new app waits
    /// beside it until the old one clears the folder. An error means the app
    /// in place did not change.
    pub fn go_back(&self) -> Result<(), String> {
        let stage = self.stage();
        let old = stage.join(APP);
        if !old.join(PROGRAM).is_file() {
            return Err("no earlier app waits beside this one".into());
        }
        exchange(&old, &self.app).map_err(|err| err.to_string())?;
        // The old app is back whatever this says, so a failure here is only
        // logged: a second exchange would undo the first.
        if let Err(err) = std::fs::rename(stage.join(HOLDS), stage.join(FAILED)) {
            tracing::warn!(error = %err, "could not mark the update failed");
        }
        Ok(())
    }

    /// Removes what the last update left. The script in [`Site::reopen`]
    /// takes the old app's going for the sign that the new one is up, so
    /// only an app whose window has been up a while calls this.
    pub fn clear(&self) {
        if let Err(err) = discard(&self.stage()) {
            tracing::info!(error = %err, "could not remove an old update");
        }
    }

    /// The app is quitting the way the person asked. One that quits before
    /// it cleared the old app looks like a crash to the script in
    /// [`Site::reopen`], so the old app goes now. An update that waits to go
    /// in stays.
    pub fn quits(&self) {
        if self.previous().is_some() {
            self.clear();
        }
    }

    /// Exchanges the app and the one [`Site::prepare`] checked. Days may lie
    /// between the two, so it is checked again, and an app that is as new by
    /// now stays. On an error the app is where it was, and the next start
    /// says the update failed.
    pub fn swap(&self) -> Result<(), String> {
        let stage = self.stage();
        let holds = std::fs::read_to_string(stage.join(HOLDS)).ok();
        let version = holds
            .and_then(|version| Version::parse(&version))
            .ok_or("no update was prepared")?;
        let swapped = self.swap_in(&stage.join(APP), version);
        if swapped.is_err() {
            let _ = std::fs::rename(stage.join(HOLDS), stage.join(FAILED));
        }
        swapped
    }

    fn swap_in(&self, new: &Path, version: Version) -> Result<(), String> {
        check_app(new, version)?;
        let here = plist(&self.app, "CFBundleShortVersionString")?;
        if Version::parse(&here).is_some_and(|here| here >= version) {
            return Err(format!("the app is {here} already"));
        }
        exchange(new, &self.app).map_err(|err| err.to_string())
    }

    /// Starts the script that opens the app with `arguments` once the
    /// process `pid` has ended, and puts the old app back if the new one
    /// does not come up.
    pub fn reopen(&self, pid: u32, arguments: &[String]) -> io::Result<()> {
        self.script(pid, "/usr/bin/open", arguments).spawn().map(drop)
    }

    fn script(&self, pid: u32, opener: &str, arguments: &[String]) -> Command {
        let mut command = Command::new("/bin/sh");
        command
            .args(["-c", REOPEN, "sh"])
            .arg(pid.to_string())
            .arg(&self.app)
            .arg(self.stage())
            .arg(APP)
            .arg(opener)
            .args(arguments)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        // A group of its own, so nothing that ends this app's group ends it.
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        command
    }
}

/// `$1` is the process to wait for, `$2` the app, `$3` the stage, `$4` the
/// old app's name in it and `$5` what opens an app; the rest goes to the
/// app. Paths are only ever quoted arguments. The new app clears the stage as it starts, which takes the
/// old app away and ends the watch, and going back from its start failure
/// page marks the update failed, which ends it too. A new app that ran and
/// ended before that, or did not run within a minute, has failed.
///
/// Putting the old app back is the old app's own program, which this
/// script came with: `--put-back` exchanges the two in one step, so no
/// moment has no app. Should it not run, two renames do it.
const REOPEN: &str = r#"
pid=$1 app=$2 stage=$3 old=$3/$4 opener=$5
shift 5
PATH=/usr/bin:/bin:/usr/sbin:/sbin
while kill -0 "$pid" 2>/dev/null; do sleep 0.2; done
"$opener" "$app" --args "$@"
[ -e "$stage/failed" ] && exit 0
ran=
tries=0
while [ "$tries" -lt 120 ]; do
    [ -d "$old" ] || exit 0
    [ -e "$stage/failed" ] && exit 0
    if ps -axww -o comm= | grep -Fxq "$app/Contents/MacOS/PenguinMailApp"; then
        ran=1
    elif [ -n "$ran" ]; then
        break
    fi
    tries=$((tries + 1))
    sleep 0.5
done
if [ -n "$ran" ] && [ "$tries" -ge 120 ]; then exit 0; fi
[ -d "$old" ] || exit 0
[ -e "$stage/failed" ] && exit 0
if "$old/Contents/MacOS/PenguinMailApp" --put-back "$app" </dev/null >/dev/null 2>&1; then
    [ -e "$stage/version" ] && mv "$stage/version" "$stage/failed"
else
    mkdir -p "$stage/new" && mv "$app" "$stage/new/" || exit 1
    mv "$old" "$app" || { mv "$stage/new/${app##*/}" "$app"; exit 1; }
    mv "$stage/version" "$stage/failed"
fi
"$opener" "$app" --args "$@"
"#;

/// Why a file of the release did not come. The log has the error itself,
/// which names addresses and says nothing a person can act on.
fn fetch_words(err: anyhow::Error) -> String {
    if !err.chain().any(|cause| cause.is::<reqwest::Error>()) {
        return disk_words(format!("{err:#}"));
    }
    tracing::warn!(error = %format!("{err:#}"), "could not download the update");
    gettext("Could not reach GitHub. Check your connection and try again.")
}

/// Why a download that came could not be kept or unpacked.
fn disk_words(err: impl std::fmt::Display) -> String {
    tracing::warn!(error = %err, "could not store the update");
    gettext("Could not save the update. Check that your disk has room and try again.")
}

/// An empty stage only this person can read.
fn make_stage(stage: &Path) -> io::Result<()> {
    discard(stage)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new().mode(0o700).create(stage)
    }
    #[cfg(not(unix))]
    std::fs::create_dir(stage)
}

/// Deletes a stage, if there is one, out of the script's sight.
fn discard(stage: &Path) -> io::Result<()> {
    let gone = |done: io::Result<()>| match done {
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        done => done,
    };
    let leaving = stage.with_file_name(LEAVING);
    gone(std::fs::remove_dir_all(&leaving))?;
    gone(std::fs::rename(stage, &leaving))?;
    gone(std::fs::remove_dir_all(&leaving))
}

/// One value of an app's Info.plist.
fn plist(app: &Path, key: &str) -> Result<String, String> {
    let list = app.join("Contents/Info.plist");
    let arguments = ["-extract", key, "raw", "-o", "-"].map(std::ffi::OsStr::new);
    let arguments = [&arguments[..], &[list.as_os_str()]].concat();
    system("/usr/bin/plutil", &arguments)
}

/// Runs one of the system's own programs and gives what it printed.
fn system(program: &str, arguments: &[&std::ffi::OsStr]) -> Result<String, String> {
    let out = Command::new(program)
        .args(arguments)
        .stdin(Stdio::null())
        .output()
        .map_err(|err| format!("{program}: {err}"))?;
    if !out.status.success() {
        let said = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(format!("{program}: {said}"));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn unpack(zip: &Path, stage: &Path) -> Result<(), String> {
    let arguments = ["-x".as_ref(), "-k".as_ref(), zip.as_os_str(), stage.as_os_str()];
    system("/usr/bin/ditto", &arguments).map(drop)
}

/// Whether `app` is the SwiftUI Penguin Mail of `version`, whole, and runs
/// on this Mac.
fn check_app(app: &Path, version: Version) -> Result<(), String> {
    let refuse = |why: String| {
        tracing::warn!(reason = %why, "the downloaded app is not one to install");
        gettext("The download does not hold a Penguin Mail that runs on this Mac.")
    };
    let whole = std::fs::symlink_metadata(app).is_ok_and(|found| found.is_dir());
    if !whole || !app.join(PROGRAM).is_file() {
        return Err(refuse("the app is not in it".into()));
    }
    let read = |key: &str| plist(app, key).map_err(refuse);
    let wanted = version.to_string();
    for (key, value) in [
        ("CFBundleIdentifier", Edition::THIS.identifier()),
        ("CFBundleExecutable", "PenguinMailApp"),
        ("CFBundleShortVersionString", &wanted),
    ] {
        let found = read(key)?;
        if found != value {
            return Err(refuse(format!("{key} is {found}")));
        }
    }
    let needs = read("LSMinimumSystemVersion")?;
    let runs = system("/usr/bin/sw_vers", &["-productVersion".as_ref()]).map_err(refuse)?;
    if numbers(&needs) > numbers(&runs) {
        return Err(refuse(format!("it needs macOS {needs}")));
    }
    let arguments = ["--verify", "--deep", "--strict"].map(std::ffi::OsStr::new);
    let arguments = [&arguments[..], &[app.as_os_str()]].concat();
    system("/usr/bin/codesign", &arguments).map_err(refuse)?;
    Ok(())
}

/// "26.1" as numbers to compare, without zeros at the end.
fn numbers(version: &str) -> Vec<u64> {
    let mut parts: Vec<u64> = version.split('.').map(|p| p.parse().unwrap_or(0)).collect();
    while parts.last() == Some(&0) {
        parts.pop();
    }
    parts
}

/// Exchanges two folders on one disk. macOS does it in one step, so no
/// moment has no app; a disk that cannot gets three renames.
fn exchange(new: &Path, app: &Path) -> io::Result<()> {
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::ffi::OsStrExt;
        let path = |path: &Path| std::ffi::CString::new(path.as_os_str().as_bytes());
        let (from, to) = (path(new)?, path(app)?);
        // SAFETY: both are strings that end in a zero and outlive the call.
        if unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_SWAP) } == 0 {
            return Ok(());
        }
        let err = io::Error::last_os_error();
        if err.raw_os_error() != Some(libc::ENOTSUP) {
            return Err(err);
        }
    }
    let aside = new.with_extension("old");
    std::fs::rename(app, &aside)?;
    if let Err(err) = std::fs::rename(new, app) {
        std::fs::rename(&aside, app)?;
        return Err(err);
    }
    std::fs::rename(&aside, new)
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use crate::update::version::Asset;

    const NEW: &str = "9.9.9";

    /// An app whose program is `source` in C, signed ad hoc.
    fn app(at: &Path, version: &str, identifier: &str, source: &str) {
        let program = at.join(PROGRAM);
        std::fs::create_dir_all(program.parent().unwrap()).unwrap();
        let list = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict>
            <key>CFBundleIdentifier</key><string>{identifier}</string>
            <key>CFBundleExecutable</key><string>PenguinMailApp</string>
            <key>CFBundlePackageType</key><string>APPL</string>
            <key>CFBundleShortVersionString</key><string>{version}</string>
            <key>LSMinimumSystemVersion</key><string>26.0</string></dict></plist>"#
        );
        std::fs::write(at.join("Contents/Info.plist"), list).unwrap();
        let code = at.with_extension("c");
        std::fs::write(&code, source).unwrap();
        run("/usr/bin/cc", &["-o", text(&program), text(&code)]);
        std::fs::remove_file(&code).unwrap();
        run("/usr/bin/codesign", &["--force", "--sign", "-", text(at)]);
    }

    fn text(path: &Path) -> &str {
        path.to_str().unwrap()
    }

    fn run(program: &str, arguments: &[&str]) {
        let out = Command::new(program).args(arguments).output().unwrap();
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{program}: {said}");
    }

    const OURS: &str = Edition::THIS.identifier();
    const ENDS: &str = "int main(void) { return 1; }";

    /// Applications, with version 1.0.0 in it.
    fn applications() -> (tempfile::TempDir, Site) {
        let dir = tempfile::tempdir().unwrap();
        // The script finds the app by the path `ps` prints, which has no
        // links in it.
        let root = dir.path().canonicalize().unwrap();
        let site = Site::at(&root.join(APP));
        app(&site.app, "1.0.0", OURS, ENDS);
        (dir, site)
    }

    /// A key pair that signs as the release workflow's gpg does.
    struct Signer(aws_lc_rs::signature::Ed25519KeyPair);

    impl Signer {
        fn new() -> Signer {
            Signer(aws_lc_rs::signature::Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap())
        }

        fn keyring(&self) -> Vec<u8> {
            use aws_lc_rs::signature::KeyPair;
            let mut key = signature::RELEASE_KEY[..53].to_vec();
            key[21..].copy_from_slice(self.0.public_key().as_ref());
            key
        }

        fn sign(&self, text: &str) -> String {
            use base64::Engine;
            use sha2::Digest;
            let head = [4, 0, 22, 8, 0, 0];
            let end = [4, 0xff, 0, 0, 0, 6];
            let digest = sha2::Sha256::digest([text.as_bytes(), &head, &end].concat());
            let made = self.0.sign(&digest);
            let mut body = [&head[..], &[0, 0], &digest[..2]].concat();
            for half in made.as_ref().chunks(32) {
                let from = half.iter().position(|byte| *byte != 0).unwrap();
                let bits = (32 - from) as u32 * 8 - half[from].leading_zeros();
                body.extend_from_slice(&(bits as u16).to_be_bytes());
                body.extend_from_slice(&half[from..]);
            }
            let packet = [&[0x88, body.len() as u8], &body[..]].concat();
            let body = base64::engine::general_purpose::STANDARD.encode(packet);
            format!("-----BEGIN PGP SIGNATURE-----\n\n{body}\n-----END PGP SIGNATURE-----\n")
        }
    }

    /// A release server with `identifier`'s app of version `inside`, and
    /// the release that names its files.
    async fn release(
        inside: &str,
        identifier: &str,
        change: impl FnOnce(&mut Vec<u8>, &mut String),
    ) -> (wiremock::MockServer, Release) {
        use wiremock::{Mock, MockServer, ResponseTemplate, matchers};
        let dir = tempfile::tempdir().unwrap();
        let built = dir.path().join(APP);
        app(&built, inside, identifier, ENDS);
        let zip = dir.path().join("a.zip");
        run(
            "/usr/bin/ditto",
            &["-c", "-k", "--keepParent", text(&built), text(&zip)],
        );
        let mut bytes = std::fs::read(&zip).unwrap();
        let wanted = Release {
            version: Version::parse(NEW).unwrap(),
            page: String::new(),
            assets: Vec::new(),
        };
        let name = Edition::THIS.zip(&wanted.version);
        let sum: String = {
            use sha2::Digest;
            let sum = sha2::Sha256::digest(&bytes);
            sum.iter().map(|byte| format!("{byte:02x}")).collect()
        };
        let sums = format!("{sum}  {name}\n");
        let mut signature = Signer::new().sign(&sums);
        change(&mut bytes, &mut signature);
        let server = MockServer::start().await;
        let mut assets = Vec::new();
        for (name, body) in [
            (name, bytes),
            ("SHA256SUMS".into(), sums.into_bytes()),
            ("SHA256SUMS.asc".into(), signature.into_bytes()),
        ] {
            Mock::given(matchers::path(format!("/{name}")))
                .respond_with(ResponseTemplate::new(200).set_body_bytes(body))
                .mount(&server)
                .await;
            assets.push(Asset {
                url: format!("{}/{name}", server.uri()),
                name,
                api: None,
                size: None,
            });
        }
        (server, Release { assets, ..wanted })
    }

    async fn prepare(site: &Site, release: &Release) -> Result<(), String> {
        let key = Signer::new().keyring();
        site.prepare_with(&github::client(), release, &key).await
    }

    fn version_at(app: &Path) -> String {
        let list = app.join("Contents/Info.plist");
        let list = std::fs::read_to_string(list).unwrap();
        let versions = ["1.0.0", NEW];
        let found = versions.iter().find(|v| list.contains(**v));
        found.unwrap().to_string()
    }

    #[tokio::test]
    async fn a_checked_release_waits_beside_the_app_and_then_takes_its_place() {
        let (_dir, site) = applications();
        let (_server, release) = release(NEW, OURS, |_, _| {}).await;
        prepare(&site, &release).await.unwrap();
        assert_eq!(version_at(&site.app), "1.0.0", "nothing changes yet");
        site.swap().unwrap();
        assert_eq!(version_at(&site.app), NEW);
        assert_eq!(version_at(&site.stage().join(APP)), "1.0.0");
        assert_eq!(site.failed(), None);
        site.clear();
        let left = std::fs::read_dir(site.app.parent().unwrap()).unwrap();
        assert_eq!(left.count(), 1, "only the app is left");
    }

    #[tokio::test]
    async fn an_update_that_waited_is_checked_again_before_it_goes_in() {
        let (_server, release) = release(NEW, OURS, |_, _| {}).await;
        // Something changed the app that waits.
        let (_dir, site) = applications();
        prepare(&site, &release).await.unwrap();
        let waits = site.stage().join(APP);
        std::fs::write(waits.join("Contents/extra"), "x").unwrap();
        assert!(site.swap().unwrap_err().contains("does not hold"));
        assert_eq!(version_at(&site.app), "1.0.0");
        assert_eq!(site.failed(), Version::parse(NEW));
        // The person put the same version in by hand meanwhile.
        let (_dir, site) = applications();
        prepare(&site, &release).await.unwrap();
        std::fs::remove_dir_all(&site.app).unwrap();
        app(&site.app, NEW, OURS, ENDS);
        assert!(site.swap().unwrap_err().contains("already"));
    }

    #[tokio::test]
    async fn a_release_that_fails_a_check_leaves_the_app_alone() {
        let (_dir, site) = applications();
        let refused = async |release: &Release| {
            let why = prepare(&site, release).await.unwrap_err();
            assert_eq!(version_at(&site.app), "1.0.0");
            assert!(!site.stage().exists(), "nothing is left: {why}");
            assert!(site.swap().is_err(), "and nothing can go in");
            why
        };
        let (_a, changed) = release(NEW, OURS, |zip, _| zip[200] ^= 1).await;
        assert!(refused(&changed).await.contains("checksum"));
        let (_b, forged) = release(NEW, OURS, |_, by| *by = Signer::new().sign("other")).await;
        assert_eq!(refused(&forged).await, signature::not_ours_words());
        let (_c, mut unsigned) = release(NEW, OURS, |_, _| {}).await;
        unsigned.assets.pop();
        assert_eq!(refused(&unsigned).await, signature::unsigned_words());
        // The GTK app, the other edition, and an older version under the
        // new name.
        let other = match Edition::THIS {
            Edition::Preview => Edition::Main,
            Edition::Main => Edition::Preview,
        };
        for (inside, identifier) in [
            (NEW, "io.github.c9dev.PenguinMail.Legacy"),
            (NEW, other.identifier()),
            ("1.0.0", OURS),
        ] {
            let (_d, wrong) = release(inside, identifier, |_, _| {}).await;
            assert!(refused(&wrong).await.contains("does not hold"));
        }
        // The project's real key refuses what the test's key signed.
        let (_e, ours) = release(NEW, OURS, |_, _| {}).await;
        let why = site.prepare(&github::client(), &ours).await.unwrap_err();
        assert_eq!(why, signature::not_ours_words());
    }

    #[tokio::test]
    async fn a_folder_the_person_may_not_change_says_so() {
        use std::os::unix::fs::PermissionsExt;
        let (dir, site) = applications();
        let (_server, release) = release(NEW, OURS, |_, _| {}).await;
        let mode = |mode| {
            std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(mode)).unwrap();
        };
        mode(0o555);
        let why = prepare(&site, &release).await;
        mode(0o755);
        assert!(why.unwrap_err().contains("cannot change the folder"));
    }

    /// Swaps in an app whose program is `source` and runs the script to its
    /// end. The opener starts the app's program, as `open` does.
    fn restart(source: &str) -> (tempfile::TempDir, Site) {
        restart_from(ENDS, source)
    }

    /// [`restart`] from an old app whose program is `old`.
    fn restart_from(old: &str, source: &str) -> (tempfile::TempDir, Site) {
        let (dir, site) = applications();
        app(&site.app, "1.0.0", OURS, old);
        let root = site.app.parent().unwrap();
        make_stage(&site.stage()).unwrap();
        app(&site.stage().join(APP), NEW, OURS, source);
        std::fs::write(site.stage().join(HOLDS), NEW).unwrap();
        site.swap().unwrap();
        let opener = root.join("opener");
        let script = format!(
            "#!/bin/sh\necho \"$3\" >> \"{}\"\n\"$1/{PROGRAM}\" \"{}\" &\n",
            text(&root.join("opened")),
            text(&site.stage()),
        );
        std::fs::write(&opener, script).unwrap();
        run("/bin/chmod", &["+x", text(&opener)]);
        let mut waited = Command::new("/bin/sleep").arg("1").spawn().unwrap();
        let mut script = site
            .script(waited.id(), text(&opener), &["--two words".into()])
            .spawn()
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(400));
        assert!(!root.join("opened").exists(), "it waits for the old process");
        waited.wait().unwrap();
        script.wait().unwrap();
        (dir, site)
    }

    #[test]
    fn a_new_app_that_comes_up_stays() {
        // It takes the old app away, as `clear` does.
        let (dir, site) = restart(
            r#"#include <stdio.h>
            #include <stdlib.h>
            #include <unistd.h>
            int main(int c, char **v) { char s[4096]; sleep(1);
              snprintf(s, sizeof s, "rm -rf '%s'", v[1]); system(s); sleep(1); return 0; }"#,
        );
        assert_eq!(version_at(&site.app), NEW);
        let opened = std::fs::read_to_string(dir.path().join("opened")).unwrap();
        assert_eq!(opened, "--two words\n");
        assert_eq!(site.failed(), None);
    }

    #[test]
    fn a_new_app_that_ends_at_once_gives_the_old_one_back() {
        let (dir, site) = restart("#include <unistd.h>\nint main(void) { sleep(2); return 1; }");
        assert_eq!(version_at(&site.app), "1.0.0");
        let opened = std::fs::read_to_string(dir.path().join("opened")).unwrap();
        assert_eq!(opened.lines().count(), 2, "the old one was opened again");
        assert_eq!(site.failed(), Version::parse(NEW));
        site.clear();
        assert!(!site.stage().exists());
    }

    /// An old app's program that answers `--put-back` as the real one does,
    /// by exchanging itself with the app the script names, and leaves a
    /// mark that it did.
    fn puts_back() -> String {
        r#"#include <stdio.h>
        #include <string.h>
        #include <unistd.h>
        int main(int c, char **v) {
          if (c != 3 || strcmp(v[1], "--put-back")) return 1;
          char old[4096], mark[4096]; char *app = v[2]; char dir[4096];
          snprintf(dir, sizeof dir, "%s", app); *strrchr(dir, '/') = 0;
          snprintf(old, sizeof old, "%s/STAGE/APP", dir);
          snprintf(mark, sizeof mark, "%s/put back", dir);
          if (renamex_np(old, app, RENAME_SWAP)) return 1;
          fclose(fopen(mark, "w")); return 0; }"#
            .replace("STAGE", STAGE)
            .replace("APP", APP)
    }

    #[test]
    fn the_old_app_puts_itself_back_in_one_step() {
        let (dir, site) = restart_from(&puts_back(), "int main(void) { return 1; }");
        assert_eq!(version_at(&site.app), "1.0.0");
        assert!(dir.path().join("put back").exists(), "the old program did it");
        assert!(!site.stage().join("new").exists(), "no renames");
        assert_eq!(version_at(&site.stage().join(APP)), NEW);
        assert_eq!(site.failed(), Version::parse(NEW));
    }

    #[test]
    fn going_back_from_the_new_app_ends_the_watch() {
        // The new app runs and goes back as its start failure page does,
        // then stays up a moment: the script must not put it in again.
        let source = r#"#include <stdio.h>
            #include <unistd.h>
            int main(int c, char **v) { char a[4096], o[4096], h[4096], f[4096];
              sleep(1);
              snprintf(o, sizeof o, "%s/APP", v[1]);
              snprintf(a, sizeof a, "%s/../APP", v[1]);
              snprintf(h, sizeof h, "%s/version", v[1]);
              snprintf(f, sizeof f, "%s/failed", v[1]);
              if (renamex_np(o, a, RENAME_SWAP) || rename(h, f)) return 2;
              sleep(2); return 0; }"#;
        let (dir, site) = restart(&source.replace("APP", APP));
        assert_eq!(version_at(&site.app), "1.0.0");
        let opened = std::fs::read_to_string(dir.path().join("opened")).unwrap();
        assert_eq!(opened.lines().count(), 1, "nothing opened it again");
        assert_eq!(site.failed(), Version::parse(NEW));
    }

    #[test]
    fn go_back_puts_the_replaced_version_in_and_marks_the_update_failed() {
        let (_dir, site) = applications();
        assert_eq!(site.previous(), None, "no update waits");
        make_stage(&site.stage()).unwrap();
        app(&site.stage().join(APP), NEW, OURS, ENDS);
        std::fs::write(site.stage().join(HOLDS), NEW).unwrap();
        site.swap().unwrap();
        assert_eq!(site.previous(), Version::parse("1.0.0"));
        site.go_back().unwrap();
        assert_eq!(version_at(&site.app), "1.0.0");
        assert_eq!(version_at(&site.stage().join(APP)), NEW);
        assert_eq!(site.failed(), Version::parse(NEW));
        assert_eq!(site.previous(), None, "nothing to go back to now");
        assert!(Site::named(&site.app).is_some());
        assert!(Site::named(&site.stage()).is_none(), "only an app of ours");
    }

    #[tokio::test]
    async fn an_update_that_never_went_in_is_nothing_to_go_back_to() {
        let (_dir, site) = applications();
        let (_server, release) = release(NEW, OURS, |_, _| {}).await;
        prepare(&site, &release).await.unwrap();
        assert_eq!(site.previous(), None, "what waits is the newer one");
        site.quits();
        site.swap().expect("a quit leaves it to go in");
        assert_eq!(site.previous(), Version::parse("1.0.0"));
    }

    #[tokio::test]
    async fn a_quit_soon_after_the_update_keeps_the_new_version() {
        let (_dir, site) = applications();
        let (_server, release) = release(NEW, OURS, |_, _| {}).await;
        prepare(&site, &release).await.unwrap();
        site.swap().unwrap();
        // The script is watching a new version that has not settled yet.
        let mut app = Command::new("/bin/sleep").arg("1").spawn().unwrap();
        site.quits();
        let mut script = site.script(app.id(), "/usr/bin/true", &[]).spawn().unwrap();
        app.wait().unwrap();
        script.wait().unwrap();
        assert_eq!(version_at(&site.app), NEW);
        assert_eq!(site.failed(), None);
    }

    #[tokio::test]
    async fn a_download_that_does_not_come_says_so_in_plain_words() {
        let (_dir, site) = applications();
        let (server, release) = release(NEW, OURS, |_, _| {}).await;
        server.reset().await;
        let why = prepare(&site, &release).await.unwrap_err();
        assert_eq!(
            why,
            gettext("Could not reach GitHub. Check your connection and try again.")
        );
        assert!(!why.contains("http"), "{why}");
    }

    #[test]
    fn a_system_version_compares_by_its_numbers() {
        assert!(numbers("26.0") <= numbers("26"));
        assert!(numbers("26.10") > numbers("26.9"));
        assert!(numbers("27.0") > numbers("26.4.1"));
    }
}
