# The native Mac windows

Penguin Mail on macOS can show a main window and a composer written in
SwiftUI instead of GTK. They are opt-in and unfinished: with the switch off,
the app is the GTK app it always was. This page says what the native windows
do, how to build and try them, the three rules that keep the Swift code
portable, which windows still come from GTK, and what is not there yet.

## What they do

The windows follow Mail's layout on macOS 26: their buttons sit in the
window's unified toolbar, which `PenguinMailGTKHost` bridges from the
views' SwiftUI `.toolbar`, and the controls are the system's.

The native main window has three columns, as Mail does: a sidebar of
mailboxes with a section per account and unread counts, a message list,
and a conversation. Its toolbar holds New Message, Archive, Move to Trash,
Reply, Reply All, Forward, Flag, and Mark as Read or Unread. The list
shows threads with an unread dot, the sender, the date, the subject and
two lines of preview, with flag and attachment marks, and
shows non-Latin text, including Japanese and right-to-left names. The conversation shows each message's HTML, loads remote
images by the settings in `settings.toml` (with a prompt when a thread mixes
senders), saves attachments, and takes Reply, Reply All, Forward, Archive,
Move to Trash, Flag and Mark as Read or Unread, each with an Undo toast.
A right-click on a row opens Mail's menu for it: Open in New Window,
Reply, Reply All, Forward, Mark as Read or Unread, Flag or Unflag,
Archive and Move to Trash. It acts on the row clicked and leaves the
conversation shown as it is.

The search field at the end of the toolbar searches as the GTK window's
does: after a pause in typing it searches the mail on this computer, and
from three letters on the servers too, with Gmail's search words for a
Gmail account. Return searches at once. It searches the account of the
mailbox shown, or every account when the mailbox spans them. Clearing
the field, or choosing a mailbox in the sidebar, brings the mailbox back.

A double-click on a row, Return, the row's Open in New Window, or
Command-O opens the conversation in a window of its own, as in the GTK
window. It shows the same page as the reading pane under the subject, with
Archive, Move to Trash, Reply, Reply All, Forward and Flag in its toolbar,
and keeps the mailbox it was opened from. Each conversation has one such
window: opening it again brings that window forward. When Archive or
Move to Trash takes the mail out of that mailbox, the window closes, as
GTK's does, and the main window shows the toast with its Undo. A window
whose conversation goes elsewhere, archived from the main window for one,
stays open, as GTK's does, and one whose messages leave the store goes
blank. Notifications still open their thread in the main window.

The native composer has To, Cc and Subject rows, Bcc behind the Header
Fields button, and From when the person has more than one address. Its
toolbar holds Send (Command-Shift-D, or Command-Return), attachments, and
bold, italic, links, bulleted and numbered lists. Send goes through Undo Send
with the delay from settings. Drafts are saved as in the GTK composer.

Both follow `settings.toml`: the Undo Send delay, threading, mark-read
policy, remote images, signatures, and the inbox's default category,
though the native list has no category tabs to switch it. New Message, Reply and
`mailto:` links open the native composer while the switch is on.
Notifications and the Dock badge stay with the GTK code, which opens a
thread in whichever main window is in use.

## Build and try

The native windows need macOS 26 and the Swift toolchain that comes with
Xcode.

```sh
cargo build -p mailrs --features native-mac
```

builds the app with them. `app/build.rs` runs `scripts/build-native-mac.sh`,
which writes UniFFI's Swift bindings into `macos/Generated` and builds the
Swift package as a static library under `target/native-mac`. Run
`scripts/build-native-mac.sh` by hand before `swift test --package-path macos`.
`scripts/install-macos.sh` takes cargo flags, so
`scripts/install-macos.sh --features native-mac` puts a native-capable
`Penguin Mail.app` in `/Applications`.

In a build with `native-mac`, open Preferences, then Appearance, and turn on "Use
the new Mac window". The app asks to restart. "Restart Now" quits the way
Quit does (drafts saved, pending sends handled) and opens the app again;
"Later" keeps the setting and the current window until the next start. Turn
the switch off to get the GTK window back. The setting is
`native_mac_window` in `settings.toml`, off by default.

The demo keeps its preferences in a folder it removes at quit, so it takes
the switch from a start option instead:

```sh
open -n "/Applications/Penguin Mail.app" --args --demo --native-window
cargo run -p mailrs --features native-mac -- --demo --native-window
```

`--native-window` turns the switch on in the demo's own preferences before
the windows open, so Preferences shows it on, and Restart Now starts the
demo again with `--native-window` when the switch is on and without it when
it is off. The option goes only with `--demo`, so it never touches your own
`settings.toml`: without `--demo`, and in builds without `native-mac`, it is
refused as any unknown option is. A second `--demo` launch while a demo copy
runs only brings that copy forward, and its `--native-window` is ignored.

## The three rules

The native code is worth having only if a later move to a fully native app
costs window shells and app-level jobs, not views. Three rules keep that
true, and `scripts/check-native-rules.sh` checks them in CI.

1. **Views do not know their host.** `PenguinMailUI` imports SwiftUI,
   Foundation, Observation, WebKit and the generated `ffi` module, and names
   no GTK, GLib, window, panel, alert or application type. Window shells, the
   menu bar and app start live in `PenguinMailGTKHost`. The package's target
   graph forbids the dependency the other way, and the script fails on a
   forbidden name.
2. **The `ffi` interface is the native app's interface.** No GTK or GLib type
   or main-loop idea appears in it. Calls are async functions and plain
   records, and engine events arrive through one listener. `ffi` runs its
   owner either on GTK's main thread (hosted, as the app does now) or on a
   thread of its own, and its tests run in both modes. The script fails on
   `gtk`, `glib`, `gio`, `gdk` or libadwaita in the dependency tree of `ffi`
   or `client`.
3. **One handover point to GTK.** A SwiftUI view that needs a window still in
   GTK asks by intent through the `Handover` protocol, never by naming GTK.
   `app/src/native/handover.rs` is the only place that opens a GTK window on
   Swift's behalf. GTK windows never embed SwiftUI and SwiftUI never embeds
   GTK. The script fails on a GTK window opened from Swift anywhere else.

## The handover list

Every request the native windows make of GTK. The list shrinks as windows
move to SwiftUI, and it is empty before the switch is the only window.

- Add an account.
- Open Preferences, by page name. An unknown page opens Preferences and
  writes a line to the log.
- Open the calendar.
- Open contacts.
- Open the assistant.

A handover brings the GTK main window forward. The calendar, contacts and
the assistant are panes in it, and Preferences and Add Account are dialogs
on it.

## Not in the first PR

Everything the GTK build does on macOS that the native windows leave out.
While the switch is off, nobody loses any of it.

Main window:

- Search suggestions.
- Selecting several threads, and actions across accounts.
- Flags in seven colors (the native window has one), and labels: applying,
  creating, renaming, coloring, moving to folders.
- Category tabs and Categorize Sender.
- Cards for bookings, orders, bills and codes.
- Sender logos and contact photos in the list.
- Security marks, and reading OpenPGP and S/MIME.
- Links without trackers, and link safety checks.
- Translating messages, and find in a conversation.
- Invitations in mail, and opening `.eml` and `.ics` files.
- Junk, Trash and All Mail beyond listing them, and Empty Trash.
- VIPs, Smart Mailboxes, Remind Me, follow-ups and Mute.
- The Outbox view and scheduled messages.
- Customizing the list, arranging the sidebar and Export.
- Unsubscribe and Block Sender.
- The assistant pane.

Composer:

- Markdown mode, templates and Send Later.
- Recipient suggestions from contacts.
- HTML signatures and send-as aliases.
- OpenPGP and S/MIME signing and encryption, and read receipts.
- The attachment reminder.

Windows that stay in GTK until their own change:

- Account setup of every kind, the certificate review and signing in again.
- Preferences, rules, automatic replies and Hide My Email.
- Calendar and contacts.
- The assistant's own windows and settings.

Not tested yet, and to check with the first real port: input methods, drag
and drop between a GTK and a native window, full screen and VoiceOver.

Shipping: the fully native host that removes GTK from the macOS build, a
Homebrew cask, and a thread-safe `Core` if another frontend needs one.

## Known effects and gaps

- Composers opened from ready-made drafts open the GTK composer even with the
  switch on. That covers the assistant's drafts, editing a saved or scheduled
  draft, and GTK's Undo Send reopening a message GTK sent.
- Notices that only the GTK main window shows are not shown while the native
  window is in use.
- Quitting by a signal skips the native composers' save. Quit and Dock Quit
  go through the app's Quit and save them. A logout runs the same Quit, but
  GTK answers macOS with a cancel, so the logout stops while the app quits
  itself, and the person logs out again. The GTK build has always done this.
- The native composer has no underline, because the rich text model has none.
  The GTK composer has none either.
- A numbered list in the native composer starts at 1 and counts up by one,
  because the rich text model keeps no start number. A line typed "3. Foo"
  on its own, or one that skips a number, goes out as plain text with the
  number as typed.
- A message window's Flag button follows the main window's row for the
  conversation. Once the main list no longer holds that row, it follows
  only the window's own presses. A message window has no Mark as Read or
  Unread, labels, or the conversation's other menus, and its title stays
  the subject the list showed when it opened.
- Closing the native main window makes sync look at mailboxes other than
  the inbox less often, as with no window open, even while message
  windows stay open.
- Quick actions are not merged into one toast with one Undo, and a toast
  counts the mail asked for, not the mail done.
- These parts of a conversation do nothing yet: preview, save all
  attachments, the message menu, the link menu, the contact, view source,
  summarize and explain, cards and the read receipt buttons. Quoted text and
  expanding older messages work.
- Attachment types are guessed from about 25 file extensions. Other files go
  out as `application/octet-stream`.
- The sidebar ignores GTK's hidden and reordered unified mailboxes.
- The second page of unified All Mail repeats rows of the first. This is an
  older bug in `sync` and shows in GTK too.
- The native build targets macOS 26. A release with the feature on needs
  that as its minimum, which is a product decision to make before shipping.

## Words

Swift views get their words from the same gettext catalogue as the Rust code.
They call `tr("...")` and fill named values with `fill(...)`, both from
`PenguinMailUI`. `scripts/update-po.sh` reads every Swift file under
`macos/Sources` through `scripts/extract-swift-po.py`, which takes only the
plain string given to `tr`. A new string needs European Portuguese in
`po/pt_PT.po` in the same change.
