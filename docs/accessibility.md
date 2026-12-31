# Accessibility

What a screen reader gets from Penguin Mail, how to check it, and what is
still out of a keyboard's reach.

While the app lock holds, one window shows. The password field has the
focus, Enter unlocks, Tab reaches the Unlock button and the recovery code
link, and a wrong answer is announced. Ctrl+L (Command+L on macOS) locks
from the main window, a conversation window or the composer. Ctrl+W closes
the lock window and leaves the app locked, and Ctrl+Q quits.

## Mail navigation

Moving between single rows with the keyboard or pointer sets the direction
used after deleting, archiving, or moving mail. At the list edge, selection
falls back to the other side. A new mailbox starts by choosing the next row.
Turn off **Follow Navigation After Removing Mail** in Reading preferences
to always prefer the next row.

## Names

Every control a person acts on carries a name in the accessible tree. A
button with an icon and no label has none of its own, and GTK never reads
a tooltip out, so `mailrs::ui` holds four helpers and the call sites use
them:

- `name` sets the name.
- `name_with_shortcut` takes a tooltip that ends in its keys, such as
  `Archive (E or Ctrl+Alt+A)`, and splits it: the words become the name
  and the keys a property of their own.
- `describe` adds the line read after the name.
- `labelled_by` ties a field to the word standing beside it.

A menu built from a `gio::Menu` needs one more step. GTK makes each item
itself and ties it to its words through a relation whose target never
reaches the accessible tree, so a reader heard "menu item" and nothing
else. `name_menu_items` names the items of a `PopoverMenu` each time it
opens and again when its model changes while it is open;
`name_menu_items_of` does the same for the menu of a `MenuButton` or an
`adw::SplitButton`. Every menu built from a model goes through one of
them, and WebKit's own right-click menu in a message is named with
`name_menu_items_under` once it appears.

Every name is a translated string like any other word a person reads, and
the wording a count or a state decides is built by a function of its own
so a test can read it without a window.

Two things a box cannot do: a widget whose role is `generic`, which is
what a `GtkBox` gets, is given no name however one is set on it, and a
widget the list view wraps for itself cannot be named from outside
without crashing GTK. The thread row takes the `ListItem` role instead,
and then the name it builds is the one a reader hears.

## Toolbar customization

Customize Toolbar is in the main menu and the conversation’s More Actions menu.
Checkboxes choose buttons; Move Up and Move Down reorder them without dragging.
Restore Defaults restores the original set. Changes apply to open conversation
windows and persist across starts. Narrow windows keep secondary actions in More.

## Column widths

The mailbox sidebar and message list have named, focusable dividers.
Drag either divider, or Tab to it and use Left and Right to resize in
12-pixel steps. Home and End select its minimum and maximum width.
The Mail, Calendar and Contacts buttons switch to icons when the sidebar is narrow.
Their tooltips and accessible names keep the space name and unread or
invitation count. Expanding the sidebar restores the labels.
The widths are remembered between starts. In a narrow window, the
existing sidebar overlay and one-page mail navigation take over, and
hidden dividers leave the keyboard focus order.

## Message list previews

Appearance preferences offer zero, one, or two preview lines and a switch for
bold unread messages. Turning off bold keeps the unread dot and the screen
reader's unread announcement. Turning off previews also removes their text
from the row's accessible name. Send Later keeps its scheduled time visible,
and Outbox keeps its sending status. A separate switch keeps senders bold in
both read and unread messages. Avatars can be hidden to leave more room for
message text; sender names remain visible and announced.

## The message

Selected message text copies with Ctrl+C on Linux and Windows and Command+C on macOS.
The macOS message menu shows Command+C beside Copy.

Message Details includes a selectable delivered-to row for delivery addresses
absent from To/Cc. These are transport header values, not verified identities.

Hovering over a web or email link, or focusing it with Tab, shows its destination at the bottom-right of the reading pane. The preview is a status region for screen readers. It names the destination site before the full address and explains any signs of deception. A message with such links also has a warning above its body, outside the sender's styles. These local checks compare displayed addresses with destinations and look for disguised hosts and hidden characters. They make no network requests and do not certify that a site is safe.

A message whose sender is probably not who they seem has a warning above its body, before any note about its links. It is a note with a title and one sentence naming both addresses, and the letters that differ in a lookalike address are marked. Move to Junk and I Know This Address are links with the button role, reached with Tab and pressed with Enter. After I Know This Address, a status line with Undo takes the place of the warning. Focus moves to Undo, and after Undo back to I Know This Address.

`client/src/render.rs` writes the page the WebView shows, so the message
gets HTML accessibility: the subject is the page's only `h1` and each
sender is a heading under it, the details panel is a real `<details>`,
the attachment rows are a list whose links say which file they act on,
and the page carries the language it is written in. A picture the sender
described keeps their words; one nobody described is given an empty
description in `client/src/sanitize.rs`, so a reader passes over it rather
than spelling a kilobyte of base64 out.

## Labels, tags and the inbox tabs

The Labels button and the Tags button sit in one capsule of the header
bar. The Tags button shows only while the open mail comes from one
account that keeps tags, and not in a conversation's own window. Its
name is "Tags"; the Tags… item in the More menu and in the message menu
opens the same picker, and `win.tag` has no key. The picker names each
row like a label row, with the tag's name, and "{tag}, on this mail"
when the tag is ticked, since the tick itself is drawn without a name.
An account with no tags, or mail from several accounts, gets a line of
words instead of rows.

The label and folder picker opens with focus in a search entry named
"Find a label" or "Find a folder". Typing narrows the rows, Up and Down
move the highlighted row, Enter applies it, and Escape closes the
picker. When nothing matches, a line of words says so.

Focused and Other are the category bar's toggles, the same control as
Gmail's categories, and each is named with its unread count, as in
"Focused, 6 unread". Only one of the two bars shows over an inbox.

Mailbox rows announce their unread count, including custom folders, Sent,
Junk and Trash. Drafts keep their total count. Nested folders follow the
server mailbox they belong to, including the account's Inbox.

Drag mail onto another folder in the same account to move it there. Trash
and Junk can move directly to custom folders or back to Inbox. The Labels
or Move to Folder menu also offers Move to Inbox, and folder accounts list
their system folders there. These menu actions work with the keyboard and
keep the same Undo as a drag. Gmail reserves Sent and Drafts, so ordinary
mail cannot be dragged into those destinations on a Gmail account.

## Add Account

Each provider tile in Add Account and on the first-run page is one
button, named with its title, its subtitle and how it signs in, as in
"Microsoft, Outlook, 365, signs in through your browser". The globe on
the Google and Microsoft tiles is drawn without a name, since the name
already says it. A copy built without Microsoft's client shows no
Microsoft tile; typing an Outlook or Microsoft 365 address there shows a
card that says the copy cannot sign in to Microsoft. The page that waits
for the browser lists each provider's own steps, two for Microsoft and
three for Google, and the band above it is read as "Waiting for your
browser, Microsoft".

## Sender signatures

Each additional address under Addresses You Send From has a Signature button.
Its dialog offers the account signature, a custom signature, or no signature.
The custom text field is named for the address and describes the Markdown and
sender placeholders. Save applies the choice; Cancel leaves it unchanged.

## The composer from the keyboard

Tab goes From, Address Suffix when enabled, To, Cc and Bcc while they show, Subject, the formatting
bar, then the body. The bar is one stop: it has the toolbar role, and
Left, Right, Home and End move between its buttons while Tab leaves it.
Tab comes back to the button you left it on. `ui::roving` holds this, and
a click on a button leaves the focus in the text.

Every formatting button has a shortcut as well, Insert Image included
(Ctrl+Shift+P). The headings and block styles have none and are reached
through More Formatting, the last button on the bar.

The chips in an address field stay out of the Tab chain too, so crossing
a field takes one press. Left at the start of the entry steps onto the
last chip, Left and Right move between chips, and Right from the last one
goes back to the entry; Home and End go to the first chip and to the
entry. Delete or Backspace removes the chip with the focus. Backspace
moves the focus to the chip before it and Delete to the one after, and
the focus goes back to the entry once no chip is left. Menu or Shift+F10
on a chip lists Move to To, Cc and Bcc, minus the row it is in, which is
the keyboard way to do what dragging does. A hidden Cc or Bcc row is
shown first, and the focus lands on the moved chip. Each chip reads as
its name and address with "Press Delete to remove, or the Menu key to
move" after it, and carries a `recipient.remove` action a screen reader can run; its close button
runs the same action.

## The thread list from the keyboard

Ctrl+B (Cmd+B on macOS) shows or hides the sidebar in the main window,
in both Mail and Calendar. The Keyboard Shortcuts dialog lists it under
General. In the composer, the same key formats bold text.

A paged IMAP folder has a **More** button below the thread list while the
server has another page, or while a failed page can be tried again. It is
reachable with Tab even when grouping leaves too few rows for a scrollbar.
Loading another page keeps selected conversations selected when they remain
in the list.

The thread list is one Tab stop, like the mailbox list. Its list view
uses GTK's `ListTabBehavior::Item`, so Tab and Shift+Tab leave it, and
Up, Down, Home, End, Page Up and Page Down move between rows. Moving
selects the row and opens its conversation, as a click does, since the
reading pane is where the row's content is. With nothing open, the
first arrow opens the row under the focus rather than the next one;
GTK's list view does that. Enter opens the
conversation in a window of its own. Tab lands on the open
conversation's row, or the first row when none is open: GTK would go
back to the row the focus last left, which a reload can leave somewhere
else (`thread_list/entry.rs`). Each list item carries the row's spoken
name, so a screen reader reads the row the focus reaches. GTK draws
libadwaita's focus ring on a row the arrows reach in a list view, so
this list needs none of the sidebar's `keyed` class.

The row under the pointer shows Move to Trash and Flag in the date's
place. They fade in and out, or switch at once where the desktop turns
animations off. Both have names, and neither takes the focus, so the list stays one Tab stop. Delete,
Ctrl+Shift+L and the row's menu do the same from the keyboard and by
touch.

## Menus

A thread row's menu holds `Export…`, and in the Outbox `Edit…`, `Send
Now` and `Delete`. A right-click or a long press opens it, and so do Menu
and Shift+F10 on the row with the focus. The focus sits on the list item
GTK wraps each row in, and the row is a child of that item, so a key
controller on the row would never see the key: the list view takes both
keys itself and opens the menu of the row in focus, over the row. The
Keyboard Shortcuts dialog lists them.

One message of an open conversation has a menu of its own, holding what
acts on that message alone. The messages are drawn in a web view, so the
page answers both the right click and the keys: a script injected into
every load listens for `contextmenu`, and for Menu and Shift+F10, finds
the message under the pointer or under the focus, and asks the app for
its menu through a `mailrs:menu/` link. The header link that opens and
closes a message is what takes the focus, so the keys always have a
message to name. The menu's first section carries a heading saying whose
message it is, since the items themselves read as `Archive` and
`Move to Trash`, the same words the header buttons use. The Keyboard
Shortcuts dialog lists both keys.

A queued message opens in the conversation pane like any other, with a
card above it that says when it goes or why it has not gone, with
buttons that act on it.

## The calendar from the keyboard

The Time Format row in Calendar preferences offers Automatic, 12-hour and
24-hour clocks. It has an accessible name and uses the standard combo row
keyboard controls. Changing it redraws the calendar without a restart.

In Day and Week, Tab passes the day headings first, each of which opens
its day, then the all-day row, then the events, day by day and earliest
first. A "N more" button sits among a day's events at the hour it
starts. Space opens the event with the focus, and the popover starts on
your current answer when you are a guest; Enter opens the editor
instead, for an event the account may change as a whole, and otherwise
opens the popover, same as Space. Escape closes the popover and gives
the focus back to the event; the popover no longer auto-hides, so a
press anywhere else in the window closes it the same way. Delete (and
the numeric keypad's own Delete) takes the focused event off the grid
at once and offers Undo, for an event the account may change as a
whole. Tab reaches only the range on screen: the ranges either side,
kept ready for a swipe, are hidden from the keyboard and from screen
readers. In a week or a month each event names its day, such as
"Stand-up, Monday 21, 09:30 to 09:45, Work".

T goes to today; D, W and M switch to Day, Week and Month; Left and
Right step to the previous or next range. The view of the next few days
has no letter. Its toggle, between Day and Week, is read as "3 Days,
opens a menu"; once it is on, Enter, Space or Alt+Down opens the menu of
2, 3, 4, 5 and 7 days, the arrows move through it, and Escape closes it
and returns the focus to the toggle. After a change of view or
range, the focus goes to the first event on screen, or to Today when
there is none. Ctrl+F opens the calendar's own search bar, which wins
over the main window's search while the calendar shows. N opens quick
create at the focused slot in Day or Week, or at nine in the morning on
the focused day in Month; the narrow list has no grid to point quick
create at, so N opens the editor there instead. It does nothing while
no calendar takes new events, the same as the New Event button beside
the header. Every one of these gives way while a text field, such as
search, has the focus. The main menu's Assistant item, and Ctrl+J, open
the assistant in either space.

A double click opens the popover on its first click and the editor on
its second, for an event the account may change as a whole; on any
other event the second click does nothing more, since the popover
already answers it. Edit and Delete sit as two icons in the popover's
title row, for the same events; an invitation the account only
answers, such as the mockup draws, has neither.

In Day and Week, a drag of a card has a keyboard path beside it: with
the focus on a card the account may move, Shift+Up and Shift+Down move
it a quarter hour earlier or later, and Shift+Alt+Up and Shift+Alt+Down
shorten or lengthen it by the same step. A card that offers this says so
in the line read after its name.

## All Attachments

The Attachments line in the sidebar opens a page of files. Tab reaches the
search field, the kind chips and the files; the arrows move between files,
and Enter opens one. A file is announced as its name, sender, date and
size. While the page is up, the keys that act on mail do nothing, since the
list and conversation they would act on are hidden.

## Checking it

```
scripts/a11y-names.sh
```

opens the demo on a hidden display, walks the accessible tree over
AT-SPI, and names every control that would be announced as nothing. It
exits 1 while anything is unnamed. A menu is in the tree only while it
is open, so on the hidden display the script also right-clicks every
row it can scroll to and presses every button that opens a menu, then
opens each submenu, and reads the items of each menu it sees. It
reaches the menus of the main window this way, but not the message
menu, which the page opens, nor the composer's menus. It also switches
to the calendar and walks Day, the next few days and their menu, Week,
Month and the list a narrow window shows, opens an invitation's popover in Week and a crowded day's
"N more" list in Month, reads the main menu there, Show Declined Events
included, opens the New Event button and the editor it shows, expands
its More section, walks it, then opens the Repeats row's Custom Repeat
page and walks that too before closing the editor, and reports the
calendar's own line of controls apart from the mail walk's. It opens All Attachments and a file's dialog as well. `--here`
reads the copy already on your screen instead, which is how to check a
dialog or the composer: open it, then run the script.

The SwiftUI Mac app has `macos/Tests/PenguinMailUITests/NamesTests.swift`.
It shows the demo's four spaces, the composer and every Settings pane in a
window behind the others, reads what macOS would hand to VoiceOver, and
fails for a control without a name. It does not read the page of an open
message, which WebKit answers for from a process of its own, nor the sheets.
Two things leave a control without a name there: `labelsHidden()` on a text
field with an empty prompt, and `accessibilityElement(children: .contain)`
on the view that labels it.

Two more make it say the wrong thing. `badge()` becomes the value of a row,
and VoiceOver reads a text's value in place of its name. An SF Symbol with a
tick counts as "selected", and so does the button or row around it.

## What the keyboard cannot reach

Nothing known. The last four gaps closed in September 2026: the row
menus open with Menu or Shift+F10, the formatting bar is one tab stop,
Insert Image has Ctrl+Shift+P, and the arrow keys reach every recipient
chip. Write a new gap down here when you find one, with why it was left.

Preferences uses a single page-list Tab stop, with arrow keys to choose a page and Enter to open it. Search also finds controls inside folded account, Skills and MCP sections and expands the path to the selected control. Account drag handles have named Move Up and Move Down alternatives; after a move, focus stays on an available move button for that account.

The model menu in the assistant's question box and the Tools menu in its header work from the keyboard. File chips have a named Remove button. What it did is one disclosure per turn, with nested thought and tool disclosures whose input and result remain selectable. Detach and Dock move the same widgets and return focus to the question field. Closing a detached assistant preserves the chat in the mail window.

Every folder row with a server folder behind it offers Mark All as Read in its Options menu, Trash offers Empty Trash and Junk offers Empty Junk, through right-click, Menu or Shift+F10. A confirmation names the accounts whose Trash will be emptied and warns that deletion cannot be undone.

## Message list filters

The Filter Messages button opens named checkboxes for Unread Only, Flagged Only
and With Attachments. All selected conditions apply together. Clear Filters
unchecks them. The button announces when filters are active. More remains
reachable when filters leave a server page empty; No Matching Mail explains
that another page may still contain matches. Conditions stay selected when
switching mailboxes and reset when the window closes.

Paste in the composer body accepts clipboard images through the text menu and Cmd+V on macOS or Ctrl+V on Linux. Attachment rows have an Open button named for the file, separate from Remove; Tab reaches both and Enter opens the attached copy. Images open in a dialog that closes with Escape; other files use the desktop viewer.

Deleting a conversation from a smart mailbox asks before moving matching Sent messages to Trash. Cancel and closing the question leave the mail unchanged. The labeled Don't Ask Again for This Smart Mailbox checkbox saves consent only when Move to Trash is chosen. The smart mailbox editor has a Delete Sent Messages Without Asking switch to turn that choice off again.

Pull to Check for Mail is a named switch in Reading preferences, off by default. When enabled, a touchpad pull past the top of the message list shows progress and requires both distance and time before running Check for Mail. Turning the switch off cancels a pull in progress. The menu item and its keyboard shortcut remain available without the gesture.

## Mail notification previews

Show Message Preview is a named switch on the Notifications page. It is
available when Notify About New Mail and Show Sender and Subject are on.
Turning either off keeps the preview choice for later and disables the switch.

Message Preview Length chooses 80, 140 or 280 characters and is available only
when Show Message Preview is on. The desktop controls the displayed line count.
On macOS, Bold Subject puts the subject on a separate native subtitle line. It
requires Notify About New Mail and Show Sender and Subject. Disabling either
keeps both choices for later. Linux notifications keep the subject in plain text.

## Contacts

Open Contacts with the Contacts button at the top of the sidebar or Alt+3. Tab
reaches the sidebar's lists, groups and accounts, then search, the contact list,
and the selected person's actions. Arrow keys select a contact. In Select, arrow
keys move without picking, Enter picks or unpicks the row, and each picked row
says "Selected". On a narrow window, Show Lists opens the sidebar. Email and phone rows have named compose, mail search,
copy, call and SMS buttons, and the photo and website lines are buttons too. A
button that redraws its pane, such as Add to VIPs, keeps the keyboard on its
place. Edit opens a keyboard-accessible form. Add and Remove Field buttons manage
repeatable fields. Crop Photo uses named zoom and position sliders; dragging is
not required. Leaving an edited form by Cancel, another row, another list, New
contact or another account asks whether to discard its changes. A sync while the
form is open leaves it as typed. The Undo lane under the list announces what it
says.

Phone and SMS actions open the system's `tel:` and `sms:` handlers. On Linux,
KDE Connect can provide these handlers and let the person choose a paired phone.
Penguin Mail does not place a call or send an SMS by itself.

Create Rule from This Message is available in the message list menu and a
message's own menu. The rule editor names the source message. Match Sender
chooses no sender, sender text or a domain on accounts that support it;
Include Subdomains controls child domains. Use Recipient from Message offers
To and Cc addresses, and Use This Subject enables the editable Subject Contains
field. Has an Attachment starts off. All selected conditions must match.

## Writing with AI

The composer's Write with AI menu opens a dialog with named Writing Instructions
and Suggested Text fields, Generate Suggestion, Stop and Apply to Draft buttons.
Suggestions remain editable before applying. Closing the dialog cancels work;
applying returns focus to the body, where Undo restores the previous text and formatting. Empty previews and changed
drafts report why Apply could not run.

AI Safety preferences include named switches for Allow Image Attachments and
Allow Any Attachment, with descriptions of where files go and supported formats.
