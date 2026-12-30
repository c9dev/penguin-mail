# Penguin Mail for macOS

Penguin Mail on macOS is two apps: one written in SwiftUI for macOS 26 and
later, with no GTK in it, and the GTK app, for macOS 14 and later. The
SwiftUI app goes out as **Penguin Mail Preview** beside the GTK app until it
takes over the name Penguin Mail, and the GTK app then becomes **Penguin
Mail (Legacy)**. The word in `macos/App/edition` decides which;
[macos-release.md](macos-release.md#two-mac-apps) has the names of each. Both
read the same data folder, settings and store, so a person can switch
between them. Keychain items are not shared: the app that did not store an
item asks once for each. Below, the legacy app is the GTK one under either
name.

This page says how the SwiftUI app is built, the rules that keep its Swift
code thin, what it does, where it differs from the GTK app, what is Linux
only, and the follow-ups.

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
`target/macos-app/Penguin Mail Preview.app`, or `Penguin Mail.app` once that
is its name. `--demo-check` starts it
on the demo and waits for its first line of log. `scripts/check-macos-app.sh`
fails when the bundle's binary links a Homebrew, GTK or GLib library or its
identifier or minimum system differ from what the app promises. Run
`scripts/build-native-mac.sh` by hand before `swift test --package-path macos`.

```sh
scripts/build-macos-app.sh --demo-check
open -n "target/macos-app/Penguin Mail Preview.app" --args --demo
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
6. **The Mac follows GTK, and GTK never waits for it.** A change to the GTK
   app does not have to touch this one. Whoever maintains the Mac app ports
   the feature afterwards, or lists it in `macos/parity.toml`: `missing`
   with a follow-up below, `linux_only`, or `mac_has` where this app does it
   its own way. `scripts/mac-parity.py` lists the strings only the GTK app
   shows that the file does not cover. It only reports, and never fails a
   pull request. `AGENTS.md`, under "Two front ends", says what to do after
   bringing `main` in.

## Quitting

Cmd-Q, the Dock's Quit, logout and Restart all end in
`applicationShouldTerminate`. The app keeps what every open composer holds,
then asks the core to send each message still inside its Undo Send delay or
leave it in the Outbox. Both wait at most `quit_patience_seconds()` (15 s,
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
composer with Undo Send, drafts, and `mailto:` links.

A double-clicked `.eml` opens in a message window of its own, with Reply,
View Source, Export and Print, and an `.ics` opens in a window that shows its
events and adds them to a calendar the person picks. Both open with no main
window, as Mail.app does, and a file that is not a message or a calendar says
so. Opening the same file twice gives it a fresh window and closes the old
one. An attached `.eml` opens the same way. The logic is in
`client::{mail_file,calendar_file}`.

A slow touchpad pull past the top of the message list checks for mail when
Settings > Reading has Pull to Check for Mail on. `client::pull` holds the
rule for both apps; `PullWatcher` hands it the list's scrolling.

The storage warnings of the GTK app show over the message list: one line per
account near its limit, with Review Storage (it opens Settings on that
account) and Hide Until Next Launch. Rust works out the lines
(`client::storage::bands`) and when a hidden one comes back. After the Mac
wakes, or the network answers again, the accounts reconnect: Rust settles the
burst of signals for three seconds and resets the connections once
(`client::wake`). About Penguin Mail is a window with the version, the
operating system, the accounts and the links (`client::about`). View has Make
Text Bigger, Make Text Smaller and Normal Text Size, with the keys Rust's table
gives them.

Accounts and signing in are all here. A first start opens a welcome, and the
sidebar's plus button and Penguin Mail > Add Account open the same sheet. It
signs in with a password or an app password, with Server Settings typed by
hand, with Exchange or a calendar alone, through the browser for Google
and Microsoft, and through a Google project of the person's own. On a JMAP
server such as Fastmail it takes a token or a password, signs in through the
server's own page in the browser, or turns to the IMAP servers found beside
it, and a provider that also offers POP3 says so. Switch to JMAP signs a
JMAP server in through the browser too. A server certificate the system
does not trust is shown for review before anything is kept. An account's
menu in the sidebar holds Sign In Again, Review Certificate, Switch to JMAP,
Add Shared Mailbox (Microsoft 365) and Hide My Email. A secret the keychain refuses or lacks shows "Sign in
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
decides what it means, swaps and refusals included. Settings > AI holds the
assistant's switches, connections, web search, MCP servers, skills and Other
AI Apps, described below. Settings > Writing holds Signing and Encryption
where gpg or gpgsm is installed, described below.

The main window matches the GTK app, apart from what `macos/parity.toml`
lists as missing. Several rows can be selected,
across accounts, and an action acts on all of them with one toast and one
Undo; Edit > Undo takes it back. A flag has its seven colors. The sidebar
holds Favorites, VIPs, the flag colors, the Outbox, Send Later, Remind Me,
Follow Up, Smart Mailboxes and nested labels in their colors; Customize
Mailboxes hides and orders them, a label dragged onto another nests, folders
are made, renamed, colored and deleted, and Manage Folders handles an IMAP
account's. Move to... searches labels and folders. Categories sit over a Gmail
inbox, and Categorize Sender files a sender under one. Faces and security
marks show in the rows, links are checked before they open, and a message
can be translated, found in (Command-F), printed, exported, viewed as source
and read with Quick Look on its attachments. Invitations answer in the
conversation, with Propose a New Time and Add to Calendar; booking cards add
to the calendar, give directions and show the boarding pass. Remind Me, Mute,
follow-ups and Send Later work as in the GTK app. Unsubscribe and Block Sender
ask first and say what happened, Create Rule from a message opens Rules
prefilled, and the search field suggests contacts and labels as you type.

Seasonal Touches dresses the main window around six holidays, as in the GTK
app: the penguin on the Next event card, the scenes in the empty reading pane
and an empty inbox, the season's color, a greeting with Turn Off, and the
switches in Settings > Appearance. `client::seasonal` has the dates, the
words, the colors, the art and its motion; `ffi` hands Swift one SVG sheet,
which AppKit draws once, and a list of steps for each frame, which a SwiftUI
`Canvas` follows. The art plays for eight seconds and then holds, and stays
still when the system asks for less motion. `PENGUIN_MAIL_TODAY=2026-12-24`
gives the demo another day.

The menu bar holds the mail commands with the keys Rust gives them, so a key
recorded in Settings > Keyboard moves the menu item at once. With the Gmail
preset, single letters and two-key sequences such as `g` then `i` work in
the main window, and type normally in a text field. The Dock tile counts
unread mail in All Inboxes, and its menu lists each inbox with unread mail,
Mark All as Read, New Message and Check for Mail. New mail notifies with the
buttons the settings choose (Mark as Read, Delete, Reply, Archive, and Copy
Code for a sign-in code); a click opens the thread, and a notice goes when
its mail is read anywhere. The window follows every setting at once: preview
lines, density, text size, layout, VIPs, categories and the rest.

The composer matches the GTK app, apart from what `macos/parity.toml` lists
as missing. Recipients are chips with
suggestions from the address book, and a chip drags between To, Cc and Bcc.
The From row offers each address an account sends as, a suffix on it
(`name+suffix@`) and a masked address Rust makes. The body is written in a
text view with a Format menu and a toolbar: bold, italic, underline,
strikethrough, code, links, headings, lists and quote levels, and from the
Format menu a font, a size, a text and a highlight color and the alignment.
What Settings > Writing > Default Text Style names goes into the writer's own
words when the message is saved or sent, as in the GTK app. The files a
message carries are counted over their chips, each with its size. Write in Markdown shows the
source with a preview, a typed `**word**` offers to turn into formatting, and
pasted Markdown can be pasted as plain text instead. Pictures go in from
Insert Image, a paste or a drop, drawn in the body and named by their alt
text; a picture a signature names by address is fetched and drawn when it
arrives. The system spell checker uses the languages Settings > Writing
gives each account and leaves the words you kept alone. Templates fill their
placeholders in at the cursor and Save as Template keeps what is written.
Write with AI, the sparkle at the start of the toolbar while a model is set
up, writes, improves, corrects or translates the selected words or the
writer's part above the signature, and on a reply suggests one from the
conversation. A review shows where the words go, takes the instruction and
lets the suggestion be edited before Apply to Draft puts it in one step
Undo takes back; it refuses when the draft changed meanwhile. The menu, the
held part and the model call are `client::compose::writing`'s, as in GTK.
The Security menu signs and encrypts where gpg or gpgsm is installed, says
why Encrypt is off, and wears a shield while the message goes out protected;
the same menu asks for a read receipt. Send Later, Undo Send, a message that
failed and came back with its reason, and the Send questions (a promised file
missing, a message that would go readable) work as in the GTK app. A draft
autosaves on Rust's timing, closing unsaved words asks Save Draft, Discard or
Cancel, and Command-S saves by hand. A draft opens from Drafts with Return,
a double click or Edit, Bcc and files included; one the server still holds
for its hour opens read-only under a banner with Cancel Send. Edit > Undo in
a composer or a message window leaves the main window's last mail action
alone.

Signing and Encryption in Settings > Writing names the programs that hold your
keys, says which of your addresses gpg holds a key for and gpgsm a certificate
for, and has the two switches Sign My Messages by Default and Encrypt When I
Can. Import chooses a key file or a certificate file; the app reads the file,
hands its bytes to Rust and shows what Rust reports: what came in, with Try
Again when a passphrase was wrong or never typed. gpg and gpgsm do the work
and ask for the passphrase themselves, through your own pinentry; the app never
sees it, and the demo refuses to touch your keyring. The group is absent with
neither program installed. A Mac app started from the Finder has a short
`PATH`, so the app also looks in Homebrew's, MacPorts' and GPG Suite's folders.
A message's card above its page says what the engine made of it, and a screen
reader reads its tone ("Checked", "Warning", "Not checked") before the words.

The calendar sits beside Mail in the same window. A switch at the top of the
sidebar (Option-1 for Mail, Option-2 for the Calendar, both in the View menu)
remembers the space and counts the invitations that wait for an answer. The
page shows a day, a week, a month or the agenda, with Today and the arrows
(T, D, W, M, A and the arrow keys as in the GTK app), a red line at now,
working hours left unshaded, overlapping events sharing a column and "N more"
on a crowded day. The sidebar lists the calendars of every account: untick one
and its events leave, change its color, rename it, delete it after a question,
add a holiday calendar, show the hidden ones, mute its reminders. A mini month
moves the page. Clicking an event opens its popover with the guests, the
place in Maps, Join, a Yes, Maybe or No with a note, and Open the invitation in
Mail. Dragging an event moves it, stretching its end changes its length, and
dragging across empty time makes a new one (N does the same, with More Details
to open the editor). The editor is a sheet with every row of the GTK editor:
repeat and custom repeat, time zone, guests with suggestions, Google Meet,
reminders and a file from this Mac on a Google account with Drive. A change
shows a toast with Undo, which Command-Z also takes, a meeting asks whether
the guests hear of it, a repeating event asks which events, and quitting with
an Undo toast up writes the change first. The calendar has its own search.
The View menu carries Day, Week, Month, Agenda, Today, Go to Date (G),
Refresh (Command-R, which turns the toolbar button into a spinner) and Show
Declined Events, File has New Event and Edit has Delete, all with Rust's
words and keys. A card under the mailboxes names the next event and opens it.
A reminder before an event arrives as a notification with Join and Snooze 5
Minutes, and clicking it opens the event. An invitation in mail offers Show in
Calendar, and a booking card offers Add to Calendar, then Show, Remove from
Calendar with Undo, and Remind.

Contacts is the third space of the switch (Option-3, in the View menu). Three
columns: the lists, groups and accounts at the left, the people of the chosen
list in the middle with a search field, and the person at the right. The five
lists show their counts, an account row says On or Off, and Turn Off Contacts
in its menu asks first and has an Undo. A person in two accounts is one row
with a chip for each account, a search marks its words, and an account that is
off says so and offers Turn On, which asks for a permission when Google withheld
it. The page shows Reach, Details, Notes, the Mail from them (open the last
message or search the conversations) and, On this computer, the key line and
the Remote images switch. Add to VIPs, All Their Mail, New Message, Edit and
View Photo sit on the page, and a website opens in the browser. The buttons beside a
phone number open the Mac’s messaging and calling apps. With a country code
starting with +, the message button also offers Telegram and WhatsApp when
installed. It opens the only available app directly or lists the choices.
The Mac checks link handlers without sharing the number. The form
edits every row: an address in seven parts, a group, a date, a custom field,
Save to with several accounts, Which account, and a photo you add or replace
and crop with zoom and drag. Delete takes the contact off the list with an
Undo lane, and Command-click picks several rows to delete together. Same
address and Same person offer Merge and Link, and From mail offers Save to
Contacts with the account to save to; each has its Undo. Command-N makes a new
contact, Command-L edits the card, Command-F searches, the slash does the same
and C writes to the person on the page, except in a field. A banner with Rust's
words appears while the People API is off in the person's Google project.
Click a sender's face in a conversation and the contact card shows their photo,
organization, addresses and phone: an address starts a message, All Their Mail
searches, and Show in Contacts opens the person.
The Servers sheet under Settings, Accounts, Edit holds an account's calendar
and contacts servers: a bad address says why, and what was typed is kept.

Tasks is the last space of the switch (Option-4, in the View menu). The lists
sit at the left, the tasks of the chosen view in the middle under the line you
type a task in, and the open task at the right. N puts the cursor in that
line, the slash and Command-F in the search; on a row Space ticks, Delete
deletes and Escape closes the task, and each change has its Undo in a lane.
Words typed in the open task are saved a moment later, and when the window
closes or the app quits. Add Task, in the toolbar and the Message menu, opens
New Task with a name and a day read from the message. A conversation with an
open task has a strip above it with a ring and Show Task, and its row carries a
mark. Day and Week list the tasks in a row of their own over the all-day
events, Month and Agenda show them with a ring, and Tasks in the calendar's
sidebar hides them. A reminder has Mark Done and Snooze 5 Minutes, and a click
opens the task. A reply that goes out ticks the task made from its
conversation. What was ticked or made outside the page is said in the main
window's toast, with Undo; Mark Done on a reminder says nothing, as in the GTK
app.

Message actions, the programs a message can be handed to, are in Settings >
Reading with Send Test Message, and run from the Message menu, a row's menu
and the menu of one message. What the program answers and what it asks for are
one toast with one Undo, where the GTK app shows a toast for each. A main
window that closes stops the programs a person started. An action can also run
on new mail (`client/src/message_actions/new_mail.rs`, which both apps drive):
those runs go on with only the menu bar icon, and stop when the app quits.

Differences from the GTK app the owner decides on: three fixed columns, the
contact form in place of the page rather than a sheet, picking several rows
with Command or Shift rather than a Select mode, the photo cropped in Swift
from the square Rust chooses, and Show in Contacts on the contact card.

Accounts move up or down with buttons in Settings, where the GTK app drags
them into order.

**The menu bar icon and Start at Login.** Both are switches under Settings >
Sync > Startup, and both start off. `client/src/tray_menu.rs` words the menu
for the GTK tray and for the icon, which adds the next event
(`PenguinMail.menu_bar_menu`, `MenuBarIconModel`). Turning the switch off or
dragging the icon out of the menu bar removes it at once. Start at Login is
`SMAppService.mainApp`: macOS keeps the answer and the switch shows it, with a
button to System Settings while macOS waits for an approval. The demo has no
login item. With the icon on, the main window waits at launch until the
delegate knows whether macOS started the app at login, and then stays closed.
`--background` starts a copy the same way, and `--demo-menu-bar` shows the icon
in the demo; `scripts/check-macos-app.sh --start` uses both.

**Looking for a newer release.** `client/src/update/` holds the rules both
apps follow: a check a day while the switch is on, one word about each
release, and an answer to a check the person asks for. A Mac needs more
(`update/mac.rs`): a preview takes only the preview's zip
(`update/edition.rs`), and the zip with the plain name has held the GTK app,
so the check also reads the list of files at the zip's end and offers only a
release with this edition's `Contents/MacOS/PenguinMailApp` in it. Once a
release has no preview and its plain zip holds the SwiftUI app, the preview
says that it has ended and links to that release (`State::Moved`).
Check for Updates in the app menu opens the About window, which has the
button for each next step: check, install, restart. A copy Homebrew
installed leaves updates to `brew upgrade`, and the demo and a build tree
never check.

**Installing a release** (`client/src/update/mac_install.rs`). Install
downloads the zip into a hidden folder beside the app, `.Penguin Mail Preview
update` or `.Penguin Mail update`. It goes no further unless the project's key signed `SHA256SUMS`, the
zip matches it, and the app inside is the SwiftUI app of that version with a
whole signature. A Mac has no gpgv, so `update/signature.rs` reads the
signature itself and checks it with the crypto library TLS already uses. The
running app stays untouched until the person presses Restart, because the
keychain turns away an app whose files changed under it. A restart waits for
a message inside its Undo Send delay, stops at an open sheet, and otherwise
quits as Command-Q does, so every composer keeps its words. With the core
closed, `finish_update` exchanges the two apps in one step and leaves a
script that opens the new one. The old app is deleted once the new one is
up. If the new one never comes up, the script puts the old one back, and
that one says the update failed. The old app's own program does that
(`--put-back`, answered before SwiftUI starts) with one exchange; two
renames stand in only when it cannot run. A new version that runs but
cannot open its store stays on its start page, which offers Go Back to the
version it replaced. An app put back on a store the newer one had already
changed says so. Quitting without Restart drops the download, and the
release is offered again.

A release without an Apple certificate has a new identity each time, so the
keychain may ask for the login password after an update.

## Signing in

The browser opens for the Google project and Microsoft sign-ins, where the
sheet waits for it for five minutes, and for a JMAP server, in Add Account
and Switch to JMAP, which waits ten. The keychain holds every secret
under the same names as the legacy app, so either app finds what the other
stored, though each asks once for an item it did not make.

## The assistant

Command-J, or the sparkle button in the toolbar, opens the assistant as an
inspector on the right of the main window. Detach moves the same chat into
a window of its own and Dock brings it back; closing the detached window
docks the chat instead of ending it. The words, the markdown blocks, the
approval cards, the model list and the rules for what a question may do
come from Rust (`client::assistant::{words,markdown,pane,models}`), and the
window draws them. One chat belongs to the app, not to a window. Summarize and Explain sit beside
the assistant's button in the toolbar, in a message window's toolbar and in the View menu. A link in an answer asks
"Open this link?" before it opens, and an approval card has no default
button, so Return never allows an action.

Settings > AI has the same groups as the GTK Preferences page, from
`client::preferences::ai`: Safety, Always Allowed, AI Language, Reasoning
and Conversation; Connections with Test; what each feature uses; Web Search;
MCP Servers with a status line that refreshes while the page is open;
Skills; and Other AI Apps. A saved key or token is write-only: the field
never shows it, and an empty typed value removes it.

What differs on a Mac:

- **Skill scripts do not run.** They need a Linux sandbox (`bwrap`), so the
  Skills group says scripts are unavailable and offers no Allow Network. A
  skill's instructions still work. Open Folder shows the skills folder
  (`~/Library/Application Support/penguin-mail/skills`) in Finder.
- **Other AI Apps go through a relay.** The app listens on a standing
  socket while the switch is on, and the settings text it shows starts
  the app's own executable with `--mcp` (or `--mcp-bridge` for Claude's
  subscription tools). That start is answered before SwiftUI loads. The
  socket and its file go when the app quits.
- **Quitting needs no question.** Command-Q with a turn running stops it,
  answers No to every open card, stops the MCP servers the app started and
  closes the socket. It does not wait for a model.
- **Unsubscribe pages are read out of sight** in a web view the person
  never sees, with no stored cookies, pictures blocked and scripts that
  Rust sends (`client::unsubscribe_page`). The person says yes to loading
  the page, then yes again to the button Rust names. A page that goes
  elsewhere on its own stays where it was.

## Differences the owner decides on

Where the SwiftUI app does something other than the GTK app on purpose.
Each is a ruling in the plan's ledger, and each can be turned around.

- **Layout.** Three fixed columns; the contact form in place of the page
  rather than a sheet; picking several rows with Command or Shift rather than
  a Select mode; the event editor as a sheet; one calendar page with no swipe
  between weeks and no narrow mode.
- **Contacts.** The photo is cropped in Swift from the square Rust chooses;
  Show in Contacts is on the contact card.
- **Files.** An `.eml` or `.ics` opens in its own window with no main window;
  GTK brings the main window up first for an `.eml`. There is no Open Recent
  and no File > Open.
- **Wake.** A wake is a signal as well as a network change, because a Mac
  that sleeps with Wi-Fi up does not always report a path change. The first
  answer of the network monitor resets nothing. Cost if wrong: one extra
  reconnect after a wake.
- **Storage.** The band's close button hides it until the next launch, as
  GTK's does.
- **Keys.** Help > Keyboard Shortcuts opens Settings > Keyboard, where the
  keys can be changed; the GTK app has a separate dialog. The GTK Donate
  menu item is a link in About.
- **Unsubscribe.** The page is read in two steps with two questions, the
  same as GTK; there is no https-only check, because the system refuses plain
  http for an app.
- **Reply quote.** A reply's quote sits in the body, as in Mail, rather than
  folded behind a button; Format > Remove Quoted Text takes it out and Undo
  brings it back. A forward's original shows under the editor with Do Not
  Forward the Original. Ruled by the owner on 2026-12-22.
- **Seasonal Touches.** The season's color dresses the main window's icons,
  dots, chips and filled buttons; plain buttons stay neutral, as GTK's do. The selected row keeps the system's accent,
  since AppKit draws it. About wears the hatted mark; the Dock icon does not,
  where the GTK app hats its tray icon.
- **Toolbars.** No Customize Toolbar, neither a dialog nor the system's own:
  a customizable toolbar in the mail space crashes AppKit's layout when the
  window changes space (`Commands.swift`, `MainToolbar`).
- **Color themes.** No theme gallery, no light and dark theme, no Use the
  Theme's Accent and no theme import. macOS draws the sidebar, toolbar,
  menus, selection and Settings forms in its own materials, so a theme
  could recolor only part of the window. The Mac follows the system's
  appearance and accent color; Settings > Appearance > Style still picks
  the system's, light or dark. Ruled by the owner on 2026-12-22.

## What is Linux only

These parts of the GTK app have no Mac counterpart on purpose. A Mac has
the system's own way of doing each.

- **GNOME Online Accounts** (`ui/goa_page.rs`, `window/goa_banner.rs`, the
  "Add to Online Accounts" rows in Settings). A Mac signs in to Google in the
  browser and keeps every secret in the keychain.
- **The Secret portal and the snap keyring notice.** The keychain replaces
  them.
- **Flatpak and sandbox setup** (`ui/sandbox_setup.rs`). It helps a Linux user
  allow `bwrap`. The Mac cannot run skill scripts, so the Skills group says
  so.
- **The AppImage's own files** (`client/src/appimage.rs`) and the banner
  above the panes with its update log. The Mac's About window has the steps
  and says why an install failed.

## Follow-ups

Parity means what works in the GTK app on macOS today. A GTK feature that
arrives before its Mac side goes here, with what it costs, and its words go
in `macos/parity.toml` as `missing`.

- **Search in long lists** (small). The folder lists of a rule and of Run
  Rule Now have no search on the Mac, and the time zone list does not take
  the first match on Return or say when nothing matches. `ZonePicker.swift`
  is the shape to share.

`mac-parity.py` compares words, so it cannot see a feature that shares its
words with the GTK app and behaves differently: the agenda grew once and
then stopped at its end, and the report had nothing to say. Try a ported feature in
the app as well.
