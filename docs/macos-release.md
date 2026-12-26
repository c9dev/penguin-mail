# macOS releases

## Two Mac apps

Each release has two Mac apps. One word in `macos/App/edition` says how they
go out:

| | `preview` | `main` |
| --- | --- | --- |
| SwiftUI app, macOS 26 and later | Penguin Mail Preview | Penguin Mail |
| its bundle identifier | `io.github.c9dev.PenguinMail.Preview` | `io.github.c9dev.PenguinMail` |
| its zips, `arm64` and `x86_64` | `penguin-mail-preview-VERSION-macos-ARCH` | `penguin-mail-VERSION-macos-ARCH` |
| GTK app, macOS 14 and later | Penguin Mail | Penguin Mail (Legacy) |
| its bundle identifier | `io.github.c9dev.PenguinMail` | `io.github.c9dev.PenguinMail.Legacy` |
| its zip, `arm64` | `penguin-mail-VERSION-macos-ARCH` | `penguin-mail-legacy-VERSION-macos-ARCH` |
| Homebrew installs | the GTK app | the SwiftUI app, and on macOS 14 and 15 the GTK app |

The word is `preview` now. Nobody on the GTK app is offered the preview: that
app has no update check on a Mac, the cask is made from the plain zip, and
the preview takes only its own.

### Going from one app to the other

Both apps read the same accounts, mail, settings and drafts in
`~/Library/Application Support/penguin-mail/`, so a person can go to the
SwiftUI app and back without moving or losing anything. The store has the
same schema in both. What to know:

- One app at a time. The second one says that another copy is syncing the
  mail and opens nothing.
- Keychain asks once for each saved sign-in the other app stored. Always
  Allow keeps the answer. An `-unsigned` build is a new app to Keychain after
  each update and asks again.
- Go back to a GTK app of the same version or a newer one. An older one opens
  the mail too, but may not show what the newer version added, as after any
  downgrade. The preview updates itself and the GTK app does not, so whoever
  goes back updates Penguin Mail first.
- The GTK app ignores one setting, whether the icon shows in the menu bar. A
  GTK app from before the SwiftUI one drops it when it saves its settings.
- A preview has permissions of its own, so macOS asks again about
  notifications. The default mail app stays the one chosen before.
- An outside program that reaches Penguin Mail over MCP starts the app named
  in its settings. Copy the settings again from the app that stays.

### A preview that does not build

While the word is `preview`, the release waits for the preview's two jobs and
for nothing longer: it goes out without a zip whose job failed, or that found
no macOS 26 runner within an hour (`scripts/mac-release-jobs.py`). The people
on that preview keep the version they have. To add the zip later, run the
failed jobs of the Release run again, then run Publish built release with that
run's number. With `main` there, the release waits for both and stops when one
fails.

### Making the SwiftUI app the main one

1. Put `main` in `macos/App/edition`. The app, its identifier, zip and update
   check change with it, and the GTK app becomes Legacy.
2. Change the words that name the GTK app as today's Mac app: the macOS parts
   of `README.md` and `docs/setup.md`, `install.sh`, and
   `packaging/apt/index.html`.
3. Say in the release notes that macOS 14 and 15 need the zip with `legacy`
   in its name, that Keychain asks again as above, and that people on the
   preview download the main app once by hand, since the preview takes only
   previews. The preview tells them itself: its daily check sees a release
   without a preview whose plain zip holds the SwiftUI app, posts a
   notification once, and its About window links to the release.
4. After the release, run `scripts/brew-cask.sh`. It sees the legacy zip and
   writes a cask that keeps macOS 14 and 15 on Legacy.

Finder refuses to open the SwiftUI app on macOS 14 and 15 and names the
version it needs.

## Installing a release

Choose `macos-arm64` on an Apple Silicon Mac from the [latest release](https://github.com/c9dev/penguin-mail/releases/latest).
Unzip the download, move `Penguin Mail.app` to Applications, and open it in
Finder. This is the GTK app; the [README](../README.md#the-preview-for-macos-26)
has the preview's steps. The app includes its GTK libraries and does not need Homebrew on
the computer where you use it. The bundle's `Contents/Info.plist` records
the minimum macOS version, which depends on the libraries in that build.

A zip with `-unsigned` in its name is ad hoc signed, without Apple
notarization. Every macOS build is one of these until the Apple certificates
are in place, so macOS blocks the first launch: open the app once, then
choose Open Anyway in System Settings → Privacy & Security. To update, download the next macOS zip and replace the app in
Applications. Your mail and settings remain in
`~/Library/Application Support/penguin-mail/`; sign-in tokens stay in
Keychain. The macOS app has no tray icon or in-app installer. GnuPG and
command-line assistants need separate installs.

The release workflow builds the Apple Silicon (`arm64`) app on GitHub's
macOS 15 runners. Releases up to 1.1.1 also had an Intel (`x86_64`) app.
Homebrew stopped shipping Intel bottles, and building GTK's stack from
source on the Intel runner takes longer than a job may run, so the Intel
app is paused until it has another source of GTK. The zip contains
`Penguin Mail.app`, including GTK, libadwaita, image loaders, icons, fonts
configuration and translations. WebKit and the other Apple frameworks
come from macOS. Homebrew is needed on the build machine only.

The app's minimum macOS version is taken from the bundled binaries, so a
dependency built for a newer macOS cannot silently raise the requirement
above what Finder reports. GnuPG, Claude Code and other optional external
programs are not bundled. Updates are installed by downloading the next
macOS release and replacing the app; the Linux updater does not run inside
the bundle.

CI builds both architectures without secrets, extracts each archive into
another directory and starts its demo with Homebrew paths blocked. The
release workflow reuses that build with the repository's secrets. A manual
run of **Release** uploads artifacts only; a version tag publishes them
alongside the Linux packages after CI passes.

The SwiftUI app has a workflow of its own, `macos-app.yml`, on GitHub's
macOS 26 runners. It runs the Swift tests, checks that the app links no
Homebrew, GTK or GLib library, starts the unpacked zip on the demo and walks
through its windows. GitHub has no Intel runner with macOS 26, so the Intel
app is cross-compiled on Apple silicon and is not started there.

## Notifications

New installs use temporary banners. macOS owns their duration and keeps
an existing notification style when the app is updated. If notifications
stay on screen, open System Settings → Notifications → Penguin Mail and
choose the temporary banner style rather than persistent alerts.

The notification's action menu offers the buttons selected in Penguin
Mail's Preferences. Archive, Mark as Read, Delete and a calendar reminder's
Snooze run in the background. Reply and clicking a notification open the
app. The demo and a binary run outside an app bundle do not request
notification permission or post notifications.

## Google and Microsoft

Both macOS apps use the same repository secrets as Linux:

- `PENGUIN_MAIL_GOOGLE_CLIENT_ID`
- `PENGUIN_MAIL_GOOGLE_CLIENT_SECRET`
- `MICROSOFT_CLIENT_ID`

No new Google client is needed for macOS. These identify the desktop app,
not a person's account or tokens. A fork does not inherit upstream's
secrets. Without these settings the app still builds, but the corresponding
sign-in is unavailable, as described in [setup](setup.md#building-your-own-copy).

## Optional Apple signing

Until all five Apple secrets below exist, each app's job makes an ad hoc
signed zip whose name ends in `-unsigned`. It reports a warning and
continues. This archive is for testing: downloaded copies can be blocked
by Gatekeeper. Missing or partial signing settings do not stop the Linux
release. Once all five are set, invalid credentials, signing failures or a
notarization rejection fail the job instead of publishing an unsigned
replacement.

### Get the Developer ID Application certificate

1. Enroll in the [Apple Developer Program](https://developer.apple.com/programs/enroll/).
   Use the Account Holder account to create the certificate.
2. On a Mac, open **Keychain Access > Certificate Assistant > Request a
   Certificate From a Certificate Authority**. Save the certificate signing
   request to disk. Its private key stays in that Mac's keychain.
3. In [Certificates, Identifiers & Profiles](https://developer.apple.com/account/resources/certificates/list),
   click **+**, then **Developer ID Application**, and upload the request.
   This app uses a zip, so it needs no Developer ID Installer certificate.
4. Download the `.cer` file and open it on the Mac that made the request.
   In Keychain Access, under **My Certificates**, select the Developer ID
   Application identity and export it as a password-protected `.p12`.
   Include its private key; the `.cer` alone cannot sign an app.
5. Encode the exported file with `base64 -i DeveloperID.p12 | pbcopy`.
   Paste the result into the secret below, never into a tracked file.

Apple's [certificate instructions](https://developer.apple.com/help/account/certificates/create-developer-id-certificates/)
and [signing identity export instructions](https://developer.apple.com/documentation/xcode/sharing-your-teams-signing-certificates)
describe these steps.

### Add the GitHub secrets

In the **upstream repository**, open **Settings > Secrets and variables >
Actions > New repository secret** and add:

| Secret | Value |
| --- | --- |
| `MACOS_CERTIFICATE_P12` | The base64 text of the exported `.p12`, including the private key. |
| `MACOS_CERTIFICATE_PASSWORD` | The password chosen when exporting the `.p12`. |
| `APPLE_ID` | The Apple Account email used for notarization. |
| `APPLE_TEAM_ID` | The Team ID shown under Membership details at developer.apple.com/account. |
| `APPLE_APP_SPECIFIC_PASSWORD` | A password generated at account.apple.com, under Sign-In and Security > App-Specific Passwords. This is not the account's login password. |

Use a notarization account belonging to the same developer team as the
certificate. Apple requires two-factor authentication to generate an
[app-specific password](https://support.apple.com/en-us/102654).

The job imports the certificate into a temporary keychain, signs the app
and every bundled library with hardened runtime and a timestamp, submits
the zip with `notarytool`, checks for **Accepted**, then staples and
validates the ticket. It removes the temporary keychain and certificate on
exit. Signed and notarized archives have no `-unsigned` suffix.

Run **Actions > Release > Run workflow** first to check the credentials
without publishing a release. Download the artifact for each architecture
and test Google sign-in before publishing a tag. Apple's service may take
longer on its first submission; a timeout fails the job and can be retried.

## Building locally

The SwiftUI app needs macOS 26, Xcode 27, and `librsvg` and `gettext` for its
icon and translations:

```sh
brew install librsvg gettext
scripts/build-macos-app.sh --release --demo-check
```

It writes `target/macos-app/Penguin Mail Preview.app`. `--arch x86_64` builds
the Intel app on an Apple silicon Mac, with the Intel Rust target installed
(`rustup target add x86_64-apple-darwin`). Run `scripts/build-native-mac.sh`
again before `swift test --package-path macos`, since the build points
`macos/Generated/lib` at the last architecture built.

The GTK app:

```sh
brew install gtk4 libadwaita adwaita-icon-theme gettext librsvg pkgconf
scripts/package-macos.sh dist
python3 scripts/check-macos-bundle.py dist/*-macos-*.zip
```

Use the Rust version from `Cargo.toml`. Local builds can read the OAuth
values from the ignored `packaging/secrets.env`. Apple signing values are
environment variables; leave them unset for an unsigned test archive.
`scripts/install-macos.sh` remains the faster local installation that uses
the computer's Homebrew libraries.
