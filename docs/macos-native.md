# Penguin Mail for macOS

Penguin Mail on macOS is two apps. **Penguin Mail** is written in SwiftUI
for macOS 26 and later, with no GTK in it. **Penguin Mail (Legacy)** is the
GTK app, kept for macOS 14 and 15, with the bundle identifier
`io.github.c9dev.PenguinMail.Legacy`. Both read the same data folder,
settings and store, so a person can switch between them. Keychain items are
not shared: the app that did not store an item asks once for each.

The SwiftUI app is unfinished. This page says how it is built, the rules
that keep its Swift code thin, what it does so far, and what is still to
come.

## How it is built

Swift owns the process: SwiftUI's `App` lifecycle with an
`NSApplicationDelegate` adaptor for the few things SwiftUI leaves out (files
and links opened with the app, quitting). The Rust core runs on a thread of
`ffi`'s own, opened before any window. The Swift package in `macos/` has
these targets:

- `PenguinMailFFI`: UniFFI's generated bindings to `mailrs-ffi`. Written
  into `macos/Generated` by `scripts/build-native-mac.sh`.
- `PenguinMailModel`: what the windows show and ask, with no views.
  `MainModel`, `MessageModel`, `Conversation`, `SendingModel`, `tr`.
- `PenguinMailUI`: the views, plus the composer's model and its rich text
  bridge.
- `PenguinMailApp`: the app. `AppCore` holds the core and what every window
  shares; the scenes are the main window, `composer`, `conversation` and
  Settings.

`scripts/build-macos-app.sh [--release] [--demo-check]` builds the Rust
static library and the Swift package and writes
`target/macos-app/Penguin Mail.app`, signed ad hoc. `--demo-check` starts it
on the demo and waits for its first line of log. `scripts/check-macos-app.sh`
fails when the bundle's binary links a Homebrew, GTK or GLib library or its
identifier or minimum system differ from what the app promises. Run
`scripts/build-native-mac.sh` by hand before `swift test --package-path macos`.

```sh
scripts/build-macos-app.sh --demo-check
open -n "target/macos-app/Penguin Mail.app" --args --demo
```

The legacy app is built by `scripts/install-macos.sh`, which needs
Homebrew's GTK, and packaged by `scripts/package-macos.sh`.

## The rules

1. **Rust decides; Swift draws and asks.** Toasts, leaving rules, reply
   targets, image blocking, the next row, mime types, read marking, search
   scope and undo are decided in `client`, `sync` and `ffi`. Swift holds the
   answer for the views.
2. **No GTK in `ffi`.** No gtk, glib, gio, gdk or libadwaita, and no `app`
   crate, in the dependency tree of `mailrs-ffi` or `mailrs-client`. Calls are
   async functions and plain records, and engine events arrive through one
   listener.
3. **No second copy of logic.** What GTK does in `app` moves into `client` or
   `sync` first, and GTK calls the moved code.
4. **A late answer is dropped.** A window that closes lets go of its
   handles, and Rust drops answers for a target that left the screen.
5. **Words** go through `tr("...")` and `fill(...)` from the same gettext
   catalogue as the Rust code. `scripts/update-po.sh` reads every Swift file
   under `macos/Sources` through `scripts/extract-swift-po.py`, which takes
   only the plain string given to `tr`. A new string needs European
   Portuguese in `po/pt_PT.po` in the same change.

## Quitting

Cmd-Q, the Dock's Quit, logout and Restart all end in
`applicationShouldTerminate`. The app keeps what every open composer holds,
then asks the core to send each message still inside its Undo Send delay or
leave it in the Outbox. Both wait at most `quit_patience_seconds()` (20 s,
the GTK app's wait). A composer that cannot save keeps the app open and
comes forward. A message that could be kept nowhere, not sent, not in the
Outbox and not in Drafts, comes back as a composer saying why, and the app
stays open.

## Two copies

A second copy on the same data folder, the legacy app or this one, does not
open the store. The core answers that another copy of Penguin Mail is
syncing the mail, and the app shows it in place of the mail.

## What it does so far

A three-column main window (sidebar, message list, conversation) with the
actions in its toolbar, search, a message window for each conversation, a
composer with Undo Send, drafts, and `mailto:` links. `.eml` and `.ics`
files are accepted by the app and get their windows later.

Accounts and signing in are all here. A first start opens a welcome, and the
sidebar's plus button and Penguin Mail > Add Account open the same sheet. It
signs in with a password or an app password, with Server Settings typed by
hand, with Exchange or a calendar alone, through the browser for Google,
Microsoft and JMAP servers, and through a Google project of the person's
own. A server certificate the system does not trust is shown for review
before anything is kept. An account's menu in the sidebar holds Sign In
Again, Review Certificate, Switch to JMAP, Add Shared Mailbox (Microsoft
365) and Hide My Email. A secret the keychain refuses or lacks shows "Sign in
again", never a hang, and a start with no network shows the stored mail and
tries again when the network returns.

Settings opens with Command-comma or the sidebar's gear, as a window of panes
with a search field: Accounts, Reading, Writing, Notifications, Calendar,
Appearance, Keyboard, Rules and Sync. Rust builds every row of the general
panes, with its words, its line and whether it is turned off; the window
draws them and hands the row's key back to change it, through the same
`client::settings::change` the GTK app uses. Sync choices apply at once. The
Accounts pane holds the defaults, the order of the accounts, and for each
one its signature, the addresses it sends from, its servers, contacts,
calendar and the space its server reports. An account's menu, in the sidebar
and in that pane, also has Rename, Color and Remove Account. Rules is a pane
and Automatic Reply is a sheet from the account's menu; when a switch to JMAP
turned rules off, its line has a Show Rules button. Keyboard shortcuts are
recorded with a sheet that reads the key press and sends it to Rust, which
decides what it means, swaps and refusals included. The assistant's settings
come with the assistant, spelling with the composer, and signing and
encryption with encryption.

Left to the GTK app for now: typing a calendar, contacts or rules server by
hand, dragging accounts into order (they move up or down), Create Rule from a
message, and the start-at-login switch, which the Mac app hides.

## Signing in

The browser opens for the Google project, Microsoft and JMAP sign-ins, and
the sheet waits for it for five minutes. The keychain holds every secret
under the same names as the legacy app, so either app finds what the other
stored, though each asks once for an item it did not make.

## Linux only

GNOME Online Accounts and the snap keyring plug notice appear only in the
Linux app. A Mac has neither.

## Still to come

Parity means what works in the GTK app on macOS today. Planned in phases,
in `docs/superpowers/plans`: the rest of
the main window, the composer, calendar, contacts, encryption, the assistant,
and files with the remaining app shell.

Not in the first release, because they do nothing on a Mac today or are new:
the menu bar extra and background mode, start at login, and the update
check.
