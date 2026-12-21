# Contributing

Penguin Mail is a mail client for Linux, macOS and Windows. It takes pull requests:
bug fixes, translations, packaging and features have all come in from
outside. This file covers reporting a problem, sending a change, building
the app, and how it works.

## Reporting a problem

Bug reports and ideas are welcome in
[Issues](https://github.com/c9dev/penguin-mail/issues). A useful bug
report says which version you run (`penguin-mail --version`), what you did,
what you expected, and what happened instead. Leave out message content
and addresses you would not post in public.

To report a security problem, see [SECURITY.md](SECURITY.md) instead of
opening an issue.

## Sending a pull request

Open an issue first for anything bigger than a fix, so we can agree on the
approach before you write it. Then:

- Keep one purpose per pull request, and fill in the template, including
  where the code came from.
- Run the checks under [Checks](#checks) before you push.
- Explain any new crate: what it does for the change, and why the
  standard library or a crate already in `Cargo.lock` does not do it.

Every pull request runs CI and the security checks listed in
[SECURITY.md](SECURITY.md#what-we-check-on-a-pull-request): cargo-deny on
crates and licences, GitHub's dependency review, zizmor on the workflows,
and a list of build scripts, new crates, `unsafe` and binary files for the
reviewer. A change to workflows, scripts, packaging, manifests, build
scripts, the app's data files, or the code that signs in or stores
secrets also needs the code owner's review; [.github/CODEOWNERS](.github/CODEOWNERS)
lists those paths.

By opening a pull request you agree to license your change under
GPL-3.0-or-later.

## Building from source

You need Rust 1.98 and the development packages:

```sh
sudo apt install libgtk-4-dev libadwaita-1-dev libwebkitgtk-6.0-dev libglib2.0-dev-bin gettext
scripts/install.sh
```

This builds and installs into `~/.local`. `scripts/uninstall.sh` removes it
again and leaves your mail and settings alone. A copy built from source
signs in to Google only with a Google client compiled in;
[docs/setup.md](docs/setup.md#building-your-own-copy) says how to give it
one. `cargo run -p mailrs -- --demo` opens the app on sample accounts, with
no client needed.

### Debian 13

Debian 13 ships GTK 4.18 and libadwaita 1.7, so the app's `gtk-4-20` and
`adwaita-1-8` features stay off there and the code takes its older path
for each. `scripts/package-debian.sh` makes a .deb for it:

```sh
sudo apt install libgtk-4-dev libadwaita-1-dev libwebkitgtk-6.0-dev \
  libjavascriptcoregtk-6.0-dev libsoup-3.0-dev libglib2.0-dev-bin gettext dpkg-dev
scripts/package-debian.sh
sudo apt install ./dist-debian/penguin-mail_*~deb13_*.deb
```

The package's dependencies come from the libraries it was linked
against, so it has to be built on Debian 13 itself; CI's `debian` job
does the same in a Debian 13 container, and each release carries the
.deb it builds. It leaves updates to you: the apt repository serves
Ubuntu builds, which Debian's libadwaita cannot run, so the package adds
no repository entry and the app says when a new release is out rather
than installing it.

### Nix

`nix develop` supplies the Linux build environment. `nix build` builds an
installable package, and `nix run -- --demo` opens it on sample mail.
See [Building and installing with Nix](docs/nix.md) for installation,
account sign-in, and checks.

### macOS

On a Mac with macOS 26, Xcode 27 and `librsvg` (it draws the app icon),
install Rust 1.98 and build the SwiftUI app. Nothing from Homebrew goes
into the app itself:

```sh
scripts/build-macos-app.sh --demo-check
open -n "target/macos-app/Penguin Mail.app" --args --demo
```

It writes `target/macos-app/Penguin Mail.app`, signed ad hoc, and
`--demo-check` starts it on the sample accounts to prove the bundle runs.
`swift test --package-path macos` runs its tests, after
`scripts/build-native-mac.sh`. [docs/macos-native.md](docs/macos-native.md)
explains how the app is built and the rules it follows.

The legacy GTK app, for macOS 14 and 15, needs Homebrew's libraries:

```sh
brew install gtk4 libadwaita adwaita-icon-theme gettext librsvg pkgconf
scripts/package-macos.sh dist
```

The zip in `dist` includes the GTK libraries. `scripts/install-macos.sh`
instead installs a copy linked to your local Homebrew libraries, for
development on that app. The [macOS release guide](docs/macos-release.md)
covers signing and notarization. Without the OAuth variables described in
[setup](docs/setup.md#building-your-own-copy), the app builds but cannot
add a Google or Microsoft account; use `--demo` to explore it.

### Windows

On Windows, install Rust's `x86_64-pc-windows-gnu` toolchain, MSYS2 with
the UCRT64 GTK 4 and libadwaita packages, and Inno Setup 6, then run this
from an MSYS2 UCRT64 shell:

```sh
scripts/build-windows.sh
```

The script builds the release exe and produces the installer under
`dist/`. The released installer uses a gtk4 package rebuilt with
`scripts/build-gtk4-msys2.sh`, which adds a monitor patch to MSYS2's GTK 4.
[docs/windows.md](docs/windows.md#building) lists the packages and
details. Without the OAuth variables described in
[setup](docs/setup.md#building-your-own-copy), `--demo` explores the
app on sample data.

### The Flatpak

Penguin Mail is not on Flathub. To build and install the Flatpak from
this repository:

```sh
flatpak-builder --user --install --force-clean build-dir \
  packaging/flatpak/io.github.c9dev.penguin-mail.yml
```

The manifest here carries no Google client, so this Flatpak cannot sign in
to Gmail; `flatpak run io.github.c9dev.penguin-mail --demo` shows the app on
sample data. It reads and writes `~/.gnupg` and reaches your gpg-agent, so
signing and encryption use your own keys, and it keeps its mail and
settings under `~/.var/app/io.github.c9dev.penguin-mail`.

The Flatpak's ID differs from every other package's
(`io.github.c9dev.PenguinMail`): Flathub takes an `io.github` ID from the
repository's name. The `packaging-flatpak` feature sets
`APP_ID` to it, and `scripts/stage.sh /app io.github.c9dev.penguin-mail`
installs the desktop file, icons and metainfo under it.

## How it is built

```
domain/   shared types, Gmail's label names, categories
mime/     reading mail: charsets, address lists, HTML to text
gmail/    Gmail REST client, OAuth, quota limiter
discover/ from an address to its mail servers: the provider table, MX,
          autoconfig files, SRV records and a probe
dav/      CalDAV and CardDAV: WebDAV's XML, a client, and calendars and
          contacts read from iCalendar and vCard
sieve/    Sieve rules and the automatic reply, and a ManageSieve client
store/    SQLite schema and queries
sync/     one sync loop per account: bootstrap, history replay, backfill,
          mail actions, mailbox listing, and each account's Gmail settings
pgp/      OpenPGP mail through the person's own gpg
smime/    S/MIME mail through their gpgsm
ai/       model providers, tool calls, the Claude Code bridge
client/   GTK-free client logic shared by frontends: HTML cleaning, quoted
          history, inline picture addresses, rich text, late answers,
          dates and clocks, the calendar's words, keeper, page and
          changes, contacts (the keeper, the lists, the page, the form,
          the card and the commands), the conversation page,
          drafts and the messages built from them, what gpg and gpgsm
          said about a message, what they hold and the import of a key
          or certificate file (key_import, preferences::protection),
          translating one, the thread on
          screen with the two runs that change it, the settings,
          account setup and the certificate review, what an account
          offers, rules, contacts, the model that reads bookings,
          search words, notifications and event reminders, the
          assistant and its tools (client::assistant::{words, markdown,
          pane, models, relay}, the AI settings in client::preferences::ai),
          reading an unsubscribe page (client::unsubscribe_page,
          with its hidden web view's script and state machine),
          loose message and calendar files (mail_file, calendar_file),
          the storage bands over a list, the wake burst (wake), the
          About page (about), the demo, and the core each frontend
          starts the engine through
ffi/      the core as Swift reaches it, through UniFFI: async calls,
          plain records and one listener for engine events, with the
          core on a thread of its own; the assistant is ffi::assistant,
          the outside-apps socket and relay ffi::relay, and the AI
          settings ffi::settings::ai;
          ffi/bindgen/ is UniFFI's Swift generator at the same version
macos/    the Swift package of the SwiftUI Mac app, built into
          Penguin Mail.app by scripts/build-macos-app.sh: PenguinMailModel
          (the observable models), PenguinMailUI (the views),
          PenguinMailApp (windows, menus, Dock, notifications, the
          network watch and the unsubscribe web view)
cli/      penguin-mail-cli
app/      the GTK 4 and libadwaita app, with the calendar view in
          app/src/ui/calendar/
```

Windows and dialogs stay thin. Archiving, flagging, listing a mailbox and
changing an automatic reply each live in one module in `sync`, which the
window and the assistant both call, so the two cannot drift apart. Those
modules take an account lookup and the store, so their tests run against an
in-memory database and a fake Gmail with no window on screen. The terms the
code uses are defined in [CONTEXT.md](CONTEXT.md), and
[AGENTS.md](AGENTS.md) has the conventions and the testing traps.

Sync follows Gmail's history API, polling every 30 seconds per account, so a
change made on your phone shows up within half a minute. When history runs
out, the account re-lists its mail and removes anything deleted in the gap.

## Checks

```sh
cargo test --workspace                                # no network
cargo clippy --workspace --all-targets -- -D warnings
scripts/update-po.sh --check                          # translation template current
scripts/a11y-names.sh                                 # every control has a name
```

CI runs those four on every push, in an Ubuntu 26.04 container set up by
`scripts/ci-deps.sh`, validates the AppStream metainfo and the desktop
entry, builds and starts the Flatpak, and checks both Mac apps on macOS runners. The OpenPGP and S/MIME tests
build a throwaway GnuPG keyring and skip when `gpg` or `gpgsm` is missing.
`PENGUIN_MAIL_REQUIRE_CRYPTO=1`, which CI sets, turns that skip into a
failure. The IMAP and SMTP tests start Dovecot and Mailpit in Docker and
skip without it; a separate CI job runs them on the runner with
`PENGUIN_MAIL_REQUIRE_IMAP=1`.

Release builds mask email addresses in the log, as `d…@example.com`.
Debug builds keep them whole, and `PENGUIN_MAIL_LOG_DETAILS=1` does the
same for an installed copy while you look into a problem.

### Keeping target/ in bounds

Cargo never deletes a build it has replaced. A change to any Cargo.toml
or to Cargo.lock gives every workspace crate downstream of it a new
hash, and the copies built before stay in `target/`: about 10 GiB for a
change to `domain/Cargo.toml` once the gate's builds have run. After a commit, a pull or a checkout that
changes a manifest or the lock file, run

```sh
scripts/prune-target.sh --dry-run    # what it would delete
scripts/prune-target.sh
```

It refuses to start while cargo runs. It asks cargo which units the
gate's `cargo test` and `cargo clippy` use, building any that are
missing, keeps those and the newest copy of every other unit, and
deletes the older copies and their incremental caches. A unit only
another command builds, such as `cargo test -p mailrs-ffi --features fake`
beside `cargo test --workspace`, may be rebuilt the next time you run
that command. Other folders, such as the ones `scripts/build-native-mac.sh`
and `scripts/clippy-linux.sh` build into, keep their units; so does
`target/debug` when either build fails.

On macOS a debug build also grows between manifest changes. A binary
reads its debug information from the object files rustc wrote for it,
and every compile of a crate writes a new set without deleting the last.
A day and a half of work on `client` and `ffi` left 58 GiB of objects
no binary read. Once a day or so, and whenever `target/` looks large, run

```sh
scripts/prune-target.sh --objects
```

It deletes only the objects no binary in `target/` lists, runs no cargo,
and rebuilds nothing. Backtraces and debuggers still find every line.

## Screenshots and the demo video

`scripts/screenshots.sh` retakes every picture in `docs/screenshots` from
the demo, on a hidden display, in about four minutes.

`scripts/demo-video.sh` records a tour of the demo. It starts
GNOME Shell headless in a throwaway session, with its own home, D-Bus and
PipeWire, and records the shell's virtual monitor. A shell extension
loaded only in that session moves a pointer and presses keys, so the
video shows a cursor reaching each control, which the tour finds through
the accessibility tree. The result lands in `target/demo-video`: an MP4, a
WebM, and `poster.png`.
`scripts/demo-video.sh probe` writes the accessibility tree at each stop
instead, for when a change to the UI breaks the tour.

Both run on the demo's sample accounts, and nothing talks to Google.

## Releasing

The [macOS release guide](docs/macos-release.md) covers the portable apps,
optional Developer ID signing and notarization, and the GitHub secrets.

`scripts/release.sh` bumps the version, opens the changelog draft in your
editor, writes the store listings' release notes with
`scripts/metainfo.sh`, runs the checks, then commits, tags and pushes. If
the push fails, it takes the tag back off and keeps the release commit,
and running it again pushes that commit.

If a packaging workflow fails after tagging, fix the workflow on `main`,
then run **Release** from the Actions tab on `main` with `release_tag` set
to the existing tag, such as `v1.0.11`. This builds that tag's source with
the corrected workflow and publishes after its CI passes. It keeps the tag
unchanged and disables the macOS build cache. Leave `release_tag` empty for
a trial build that publishes nothing.

If the packages passed and only publication failed, run **Publish built
release** instead. Supply the existing tag, its full source commit and the
Release run ID. It checks the package jobs and source CI, reads release
notes from that source, and signs and uploads the existing artifacts.

The tag starts the release workflow:

- It builds the `.deb`, tarball and zip on Ubuntu 26.04, the rpm on
  Fedora 43, and the Arch package in an archlinux container, starts each
  installed copy on a hidden display, and publishes them with the
  changelog once CI has passed on the tagged commit.
- The release's `SHA256SUMS` goes out signed as `SHA256SUMS.asc`, with the
  `APT_SIGNING_KEY` secret that also signs the repositories.
- It builds the snap and sends it to the Snap Store's edge channel once the
  `SNAPCRAFT_STORE_CREDENTIALS` secret exists.
- It builds the SwiftUI Mac app and the legacy GTK app as portable zips for
  Apple Silicon and Intel (the legacy Intel build is paused). With Apple
  signing credentials, it signs and notarizes them before publication;
  otherwise it marks their zips `-unsigned` for testing.
- Every package gets the Google client from the
  `PENGUIN_MAIL_GOOGLE_CLIENT_ID` and `PENGUIN_MAIL_GOOGLE_CLIENT_SECRET`
  secrets. For the snap, the workflow writes them into
  `snap/snapcraft.yaml` before it builds.

When the release is out, the Package repositories workflow rebuilds the apt
and dnf repositories on GitHub Pages from the five newest releases with
`scripts/apt-repo.sh` and `scripts/rpm-repo.sh`. Run it from the Actions
tab to publish again without a release.

Flathub, once Penguin Mail is there, builds from its own repository,
flathub/io.github.c9dev.penguin-mail. `scripts/flatpak-sources.sh --flathub
vX.Y.Z <dir>` writes the manifest, `cargo-sources.json` and `flathub.json`
for a pull request there, with the Google client from
`packaging/secrets.env`.

## Licence

The code is GPL-3.0-or-later. You may fork it, change it, and publish
your changes under the same licence.
