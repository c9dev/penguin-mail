# Changelog

Each release of Penguin Mail, newest first. GitHub shows the same text on
the [releases page](https://github.com/c9dev/penguin-mail/releases).

## Unreleased

### New

- You can sign in to Microsoft through an app you registered in your own Microsoft Entra ID, for an organization that does not allow Penguin Mail's. The [setup guide](https://github.com/c9dev/penguin-mail/blob/main/docs/setup.md#your-own-microsoft-client) says how.
- A warning above a message whose sender is probably not who they seem: an address that only looks like one you write to, a name you know at a different address, or a sender whose check failed. Move it to Junk, or say you know the address. Penguin Mail Preview shows the warning without the buttons.
- Preferences has a Storage page. It shows how much space each account takes, clears downloaded pictures and previews, and asks before a shorter time removes older mail from this computer. You can now keep 6 months.
- Preferences has a Privacy page. It counts the messages whose web pictures were held back, the links cleaned of tracking codes and the read receipts you declined. The counts stay on this computer.
- Attachments, a new line in the sidebar, shows the files from every account on one page, newest first. Search by file name or sender, filter by kind, and open, save or jump to the message. The first time you open it, Penguin Mail looks through older mail for the names of its files. Penguin Mail Preview does not have this page.
- Import Mail brings your old mail from Thunderbird, from a mailbox exported from Apple Mail, or from saved mail files into a place called On This Computer. It only copies, keeps folders, dates and read, replied and starred marks, and skips what is already here. Find it in the main menu and on the first window. Penguin Mail Preview shows imported mail but has no Import Mail of its own.
- In a dark window, a message whose sender made a dark design now shows it. A message without one keeps its own light look, and so does one whose dark design would be hard to read. Penguin Mail Preview keeps the light look for every such message.
- A password can lock Penguin Mail. Turn it on in Preferences, under Privacy. It locks with your screen or after a time away, and on Ctrl+L (Command+L on a Mac). A fingerprint, Touch ID or Windows Hello opens it too, and a recovery code gets you back in if you forget the password. While it is locked, mail keeps arriving and notifications leave out who wrote and what. The lock does not encrypt the mail files on the disk. Penguin Mail Preview does not open while a lock is on.
- The calendar shows the next 2, 3, 4, 5 or 7 days, starting today. Pick 3 Days between Day and Week, and press it again to choose how many; the arrows move by that many days.
- A new list layout, Above the Message, shows the open message under the list. Drag the line between them to share the height. It is in Preferences, under Appearance.
- On Linux and macOS, you can now message a contact through Telegram or WhatsApp if the app is installed and the number includes its country code. SMS still works with local numbers.
- On Linux and macOS, open a phone number in your calling or messaging app from Contacts.
- If you never use Tasks, turn it off with Show Tasks in Preferences, under Appearance. It leaves the sidebar, the messages and the calendar, and your saved tasks are there when you turn it on again.
- Print a week of your calendar: choose Print in the main menu, or press Ctrl+P in the calendar. Each day has a box with its events, places and the start of their notes, and a quiet week leaves room to write by hand.
- Lists that mix folders, such as All Mail and search, now say which folder each message is in.
- Penguin Mail Preview is a new Mac app for macOS 26 and later, made for the Mac with its own windows, menus and toolbar. Install it beside Penguin Mail: it uses the same accounts, mail and settings. To go back, update Penguin Mail to the same version or a newer one first.
- Markdown tables go out as real HTML tables, and a data table in received mail, one with a header row or a visible border, keeps its rows when you reply to it. Tables that arrange a signature or a page keep their arrangement instead.

### Improved

- The AI page has one more provider under API Key: AI API (aiapi.network), which offers models from several companies with one key.
- AI apps you let use Penguin Mail can now save messages in Drafts for you to check and send, and list, change and delete drafts. They cannot open an encrypted draft.
- After you add Gmail with a password from Google, Penguin Mail offers to set up your own Google project for your calendar and contacts, and walks you through it.
- A long conversation shows the messages that are open first, without waiting for the older, folded ones. Their pictures, invitation and other cards, and the opening of an encrypted message, no longer wait either.
- The offer to load pictures from the web counts the messages you have open. A folded one brings it up when you open it.
- The list of folders or labels in a rule, and in Run Rule Now, has a search. It finds words anywhere in a name, and Enter takes the first match. The calendar's list of time zones searches the same way, so "lisbon" finds Europe/Lisbon.
- A right-click on a mailbox, folder or smart mailbox in the sidebar has Add to Favorites and Remove from Favorites. Before, only Customize Mailboxes in the main menu could do it.
- With several accounts, a favorite that belongs to one of them shows the account's name after its own, so two Inboxes no longer look the same.
- Choosing Other under AI Language starts with an empty name instead of the language you had.
- On a Mac, the AI skills list says that scripts cannot run there, instead of asking you to install a Linux package.

### Fixed

- The address you type for an AI server is now kept once **Test** or the model list gets an answer from it, and so is its API key. Before, the assistant went back to the old address unless you also pressed Enter or the tick beside it.
- Some newsletters lost the background and text colors their sender set for the whole message. They now show as designed. Hebrew and Arabic mail that sets its direction for the whole message now reads from right to left.
- A photo larger than 5 MB sent inside the message now shows. Before, the message looked empty and the photo was not listed as an attachment either. A picture that could not be downloaded is now listed as an attachment, so you can try again.
- A message whose styles would keep the reading pane busy for minutes now shows after a few seconds, without those styles. It left the pane blank, and every conversation opened after it. Penguin Mail Preview does not do this.
- Styles a message keeps for printing or for phones no longer apply to it on screen at every width.
- Printing from a dark window no longer covers the paper in black. The page prints dark on white.
- Remove from Calendar on a booking card now goes away when you had already deleted the event. It stayed and did nothing.
- On the card of a hotel booking, a date that changed no longer touches the edge of its box, the two months line up, and the number of nights no longer covers the boxes beside it. In a narrow window the copy button no longer covers the word above it.
- Booking and bill cards show their counts in your language, such as the guests of a hotel stay, the days until a bill is due and the size of a table. They were always in English.
- With a larger or smaller text size set for the whole desktop, the event card in an invitation stays in its place, and a message's menu opens where you right-clicked.
- When a Google sign-in fails, Penguin Mail says why. It could close or stop responding.
- When a message or a calendar week does not print, Penguin Mail now says so and why.
- When you press Use It for a calendar or contacts server in Preferences and the server does not take it, Penguin Mail now says why. The button did nothing you could see. With a wrong password, the Edit window told you to add the account again; it now says that the server refused the user name or password.
- Subscribing to a Google calendar with the link of its web page now says which link to copy instead. It showed "401 Unauthorized".
- On Linux, Gmail added through the Google account on your computer shows its Google calendar right away, and you can change it. The Calendar and Contacts switches in Online Accounts now count too, and a booking card says when its calendar was turned off there.
- The Help link in the setup of your own Google project opens the written steps. It led to a missing page. The guide also says how to add Gmail with its calendar and contacts without a project on Linux, through Online Accounts.
- A Google calendar you added by link no longer shows its events a second time when your account shows the same calendar.
- A notice above the message list no longer squeezes its text into a thin column beside the button. In a narrow list the button goes under the text.
- A calendar or contacts server with a certificate your computer does not trust, such as one you run at home, is now offered in Preferences instead of being reported as not found. Penguin Mail asks about the certificate before it sends your password.
- An invitation you accept is saved to your default calendar when the one you chose for it is on a Microsoft account whose organization blocks the calendar. It was not saved anywhere.
- For a Google account whose calendar comes from Online Accounts, switching Calendar off there now takes its events out of the calendar, search and reminders. They come back when you switch it on again. Calendar for Invitations in Preferences leaves it out for that time too.
- On a first start in the holidays, the greeting no longer covers the choices for adding an account. It shows on a later start.
- Outlook accounts: a message in Sent shows the text and attachments that went out. One written in another app could keep an earlier draft without its attachment. Sent messages already missing one are read again when you open them.
- The Flatpak trusts the certificates you added to your computer, such as the root of your own home server. It read only the list that comes with Flatpak.
- Contacts load for every account when one of them fails. An account whose server did not answer left the accounts after it empty.
- A calendar or contacts server whose certificate your computer does not trust now shows it and lets you accept it, as a mail server does: when you add the server, and later if its certificate changes. Before, adding one failed, and contacts or a calendar beside working mail stopped updating without a word.
- In a very narrow window, the mail list and Contacts fit again. The close button was cut off, and "All Inboxes" was cut to three dots. Sort and Filter now sit at the foot of the list there, and Contacts puts Cancel and Delete on a row of their own while you select.
- When the mail list has the window to itself, as with Full Window Width, the category buttons show their names. They showed icons only, however wide the window.
- In the composer, the labels From, To, Cc, Bcc and Subject line up with what stands beside them, and every row has the same height. Recipients follow one another instead of standing in columns.
- In the menu of a recipient in the composer, the Down key reaches Move to Bcc. It stayed on the first item.
- Pressing Enter with several list items selected no longer leaves a line without its bullet or number.
- List items, headings and code you copy and paste inside a message go out as what they look like. A pasted bullet could reach the reader as a plain line.
- Backspace works again after you delete the whole of a list item with Shift+Home or Ctrl+A.
- A numbered list keeps counting right after the assistant rewrites part of it, and after you redo an unfolded quote.
- A picture in a code block reaches the reader as a picture, not as its description.
- A picture in text you copy inside a message is pasted with it.
- Text you copy from one message you are writing into another keeps its lists, headings, links and pictures. It arrived as plain text, without the pictures.
- Dragging a picture to another place in the message, or into another message, no longer loses it. Words you drag keep their styles.
- Typing no longer does nothing when the cursor lands inside a bullet or a number.
- A table you type keeps the cells that reach past its header row.
- The Flagged row keeps its orange flag after you change your Favorites. It turned black.
- In a menu with a single item, such as Remove from VIPs, the Up and Down keys stay in the menu. They moved to the list behind it, so Enter did nothing.
- A message whose text is already on this computer shows at once, and its pictures from the web fill in as they arrive. The window stayed black or kept the message before until the last picture was in, which could take 15 seconds. This came with 1.1.2.
- On Linux, a malformed message from another program on your computer could cut Penguin Mail off from the desktop. The tray icon stopped answering, and saved passwords could not be read until a restart. Penguin Mail now ignores the parts of such a message it does not know (RUSTSEC-2026-0724).
- A mailbox you switch to no longer shows a few of its messages for a moment, as if they were all of it, before the rest.
- A picture of more than 67 million pixels is no longer decoded for its thumbnail, for Quick Look, for a contact or in the composer. A 400 KB file could take 400 MB of memory, and a larger one several gigabytes, as soon as you opened the message. The same holds for an SVG with such a picture inside it, and for a file whose size cannot be read. Quick Look hands these to your desktop's own viewer, and one in a message you write still goes out.
- Quitting with a Send Later message open and unchanged hands it back to the server, as closing its window does. Before, it went at its hour only if Penguin Mail was running.
- Folders in the sidebar have the same height as the other rows again. Each was 10 pixels taller, with or without subfolders.
- Typing in the Move to or Labels menu and pressing Enter at once takes the folder or label you typed. The menu took the one at the top of the list if Enter came before it had caught up, so mail could end up in the wrong folder.
- On Windows, a right-click on selected words in a message opens a menu with Copy. Nothing opened before.
- A reply that arrives in an open conversation while you are in another app or window stays unread until you come back to it, and its notification stays up. It could be marked as read before you saw it.
- Deleting or typing over a selection that runs from one item of a numbered list into the next no longer freezes the app, which lost the words you had not saved. In any list it no longer leaves a bullet or number in the middle of a line, and Undo brings everything back.
- Words pasted or typed between two bullets or numbers of a list are part of the message you send. They showed on screen but were left out of it.
- On a Mac, Command+Delete in the message you are writing deletes to the start of the line. It did nothing before.
- Ctrl+Backspace at the start of a list item takes the item out of the list, as Backspace does. It deleted a word of the item above. On a Mac, Control+H does the same, and no longer leaves a bullet or number in the middle of a line.
- In a narrow window, the holiday greeting shows its whole Turn Off button. The button was cut to "…".
- When a newsletter's page needs you to finish leaving the list, Open Page opens the page Penguin Mail loaded. The page could name another address before.
- A message no longer fails to open with "The server asked Penguin Mail to wait" when the server only asks for a second or two. Penguin Mail waits and asks again.
- A Gmail account connected through Google's own service stays within the limits Google publishes. Its first sync and large exports can take longer.
- Add to Calendar for a file with several events adds all of them on an Outlook account, not only the first.
- On a Mac, denying Penguin Mail a keychain item asks you to sign in again instead of retrying every few minutes.
- On a Mac, signing and encryption find gpg from Homebrew, MacPorts or GPG Suite when Penguin Mail was opened from the Finder.
- The calendar's list of days goes on when you scroll to its end while the calendar is syncing, instead of now and then stopping there or skipping a month.
- The dates of the seasonal holidays in Preferences are written in the language Penguin Mail runs in.
- Checking for updates yourself always answers, even when the daily check is already under way.
- Stop ends what the assistant was doing at once. It no longer asks a question after that, or labels part of the mail.
- Renaming an AI tool server keeps its access token when the keyring could not be read as the dialog opened.
- Writing a message no longer fetches a picture from an address inside your own network, which a link that opens a message could ask for. Behind a proxy, a signature's web picture is left out while you write; it still goes out with the message.
- Import from Gmail refuses a signature whose picture is a file on this computer, and says so.
- A message you open or mark as read in Junk, Trash, a search or another list the server keeps shows as read at once.
- After Undo, a booking card offers Remove from Calendar only when its events are back on the calendar.
- A booking card you reported as wrong no longer comes back when its mail was still being read in the background.
- On a Mac, a message action finds programs from Homebrew and MacPorts when Penguin Mail was opened from the Finder.
- Deleting a contact takes the birthday off the calendar at once.
- Forwarding a message with files from an account that is not connected opens the message and names the files it could not include, instead of doing nothing.
- A Send Later message whose draft could not be opened still goes out at its hour.
- Edit Draft brings the open message forward after it was saved, instead of opening a second window on the same draft.
- Quitting waits for a message that is on its way, also when you log out during its Undo time, and a message that cannot be sent then is kept in Drafts.
- On a Mac, looking up an account's servers and sender logos follows the system's DNS settings, such as encrypted DNS or the servers a VPN adds.
- The demo keeps the AI keys you type into it to itself. Saving or clearing one there changed your own.
- Removing an account says so when its saved sign-in could not be deleted. It said the account was not removed. A JMAP server is told to end the sign-in then too.
- A file attached under a hidden name, such as `.profile`, is saved as `_.profile`, so you see it in the folder and no program picks it up by itself.
- The text a mail link on a web page puts in a new message is plain text. It could format the message, or load a picture from the web.
- Leaving a mailing list with one click sends nothing to a device on your own network, whatever address the sender gives.
- Remote images in a message that arrived encrypted wait until you press Load Images, also when images always load for other mail.
- A Fastmail or other JMAP account no longer stops syncing after the computer wakes from sleep, which left its messages on “Loading…”.
- Mail syncs again soon after the computer wakes from sleep, instead of staying stuck on a connection the server dropped.
- On a slow connection, a file you put in Google Drive is no longer given up after 30 seconds.
- A reply to a message with a table that has no header row and no border keeps a space between the cells. Their words ran together before.
- On a computer without graphics acceleration, such as some virtual machines, a holiday picture no longer shows a pink block.
- The calendar of a JMAP account keeps up with changes made somewhere else. After a check that found nothing new, it could miss every new, changed or deleted event until you restarted Penguin Mail.
- On a JMAP account, an event or a contact deleted somewhere else no longer stays when the server lists it as changed and then no longer has it.
- The row titles on the Preferences pages now start at the same place. Rows that fold open and **Space on the Server** sat 2 and 4 pixels further in. In an account, a row that folds open now lights up across its whole width when you point at it.
- An event or a contact deleted on a CalDAV or CardDAV server now goes here too when the server reports the deletion in a less common way. Each such calendar is read again once after the update, which clears deleted events that stayed.
- Birthdays and Tasks line up with the calendars under them in the calendar's sidebar, and a screen reader no longer finds notices that are not showing, such as the one about hidden images.
- In Day and Week, the calendar now finishes updating when new events arrive while the box for a new event is open. It stopped partway, and the time you had picked lost its mark.

## 1.1.4 (2026-12-24)

### New

- Let a message action run by itself on new mail, for every account or one, such as a script or an AI agent that labels and flags each message as it arrives. Turn on New Mail in the action's dialog in Preferences, under Reading. It is off until you do, runs one program at a time, and never runs on mail an account already had.

### Fixed

- This version closes security holes, listed first below. Please update soon.
- A crafted message can no longer open a web page by itself or cover the app's own buttons.
- A crafted invitation or plain text message no longer closes the app or stops the calendar from loading.
- Sender logos are looked up for the sender's main domain only, so the lookup no longer tells a sender who read a message.
- Sender checks are read more strictly, so a sender has less room to make a message look checked.
- A small message can no longer grow into a page of hundreds of megabytes. Penguin Mail shows its text instead.
- A message built from endless attributes or special characters no longer takes half a minute to open.
- POP3 and Sieve connections stop when anything arrives before encryption starts, as IMAP and SMTP already did.
- Drag the window by the top of Tasks and Contacts, as you can in Mail and Calendar. The window's buttons now stay in one place when you switch between the four.
- The Add Task button above a message has room around its label.
- In a narrow window, the buttons above a message no longer push the window's close button out of sight. The ones that do not fit move into the More menu.
- Changing or deleting a calendar event through the assistant, or through an AI tool connected to Penguin Mail, no longer closes the app.

## 1.1.3 (2026-12-23)

### New

- Point at a message in the list to flag it or move it to the Trash with one click, without opening it.
- Set up Claude Code in the snap using one copy shared across snap updates.
- Tasks sits beside Mail, Calendar and Contacts. Type a day, a time or a #list into the entry and Penguin Mail reads it, tick a task off and undo it, repeat tasks, add steps and notes, and make a task from a message with Add Task. A task made from a message ticks itself when you reply. Tasks with a day show in the calendar. Tasks stay on this computer.
- Hand a message to a program of your own, such as a script that files it in a ticket system. Add message actions in Preferences, under Reading, try them with Send Test Message, and run one from a message's menu or the More menu. The program can ask Penguin Mail to label, flag, mark, move or archive the message, to file it as junk or not junk, to bring it back later, or to open a reply with a draft in it for you to send. docs/message-actions.md has the details.
- Run Rule Now, in each rule's menu in the Rules window, and Run All Rules Now at the top of it, apply your rules to mail you already have. Pick a folder, see how many messages each rule would change, then run. Undo takes the whole run back. Rules Penguin Mail cannot check exactly, such as ones that forward mail or use Gmail search operators, say why they are left out.
- Install Penguin Mail on macOS from its Homebrew tap, and get later releases with `brew upgrade`.
- Install Penguin Mail on Windows from its Scoop bucket, and get later releases with `scoop update`.
- Pick a color theme for light mode and one for dark mode in Preferences, under Appearance. There are 173 to choose from, such as Dracula, Catppuccin, Nord, Solarized and Gruvbox. Customize any of them with a color picker and an eyedropper, save your own, export a theme to a file, or import a VS Code or terminal theme. Every theme keeps text readable.
- Pick how Penguin Mail's icons look in Preferences, under Appearance, then Icon Style. There are more than 30 styles, such as Lucide, Phosphor and Material, and you can also follow your desktop's icon theme. About lists each icon set and its license.

### Improved

- The assistant can list, add, change, tick and delete your tasks, make a task from a message, and run your rules on mail you already have. Before it runs rules it counts the messages and asks. Other AI apps you let use Penguin Mail can do all of this too and, as with their other tools, nothing asks first.
- The Sort menu has a new choice, Last Received. It sorts conversations by the last message you got, so replying to one no longer moves it to the top.
- With more than one address, such as several accounts, a shared mailbox or a send-as address, a message's To line now says which one it went to: "me (work@example.com)" instead of just "me". With a single address it still says "me".
- Notices such as an update, a missing keyring, a permission to grant or a nearly full mailbox now sit behind a bell beside Search, with a count. Open it to see each one, press its button or hide it. Signing in again and reviewing a certificate stay in the list as a small card until you fix them.
- Unsubscribe finds the unsubscribe link in a newsletter's text in every language Penguin Mail is translated into, such as German "abbestellen", when the message offers no other way out.

### Fixed

- The Nix package brings the Adwaita icons it draws, so the sidebar has its icons on a system without them.
- IMAP accounts on servers that number mail by the clock, such as Coremail, no longer hang and go offline after the first sync, for folders of up to 50,000 messages.
- Notifications on Linux name the app "Penguin Mail" on desktops that show the name they are sent, such as niri with DankMaterialShell. They used to show `io.github.c9dev.PenguinMail`.
- A signature copied from another mail app or a web page keeps its table, colors and logo when you paste it into Preferences. Before, only the words, bold and links stayed. HTML copied from an editor that colors its text now pastes as it is too.
- The message list stays still while you write a reply. Each saved draft used to move the conversation to the top.
- The assistant's questions show everything they are about. A long question scrolls instead of stopping after a few lines, a tool from another program shows each of its fields in full, and an automatic reply, a template, a calendar event, a new draft text and the conversations you are about to delete forever show their whole text or their subjects. A character that cannot be seen, such as a zero byte, shows as a mark instead of hiding the rest.
- Before the assistant changes or deletes a calendar event, the question names the event as your calendar holds it, with its day and time, and says when it is a whole series. A sender it sorts shows the address, and a rule it deletes shows what it does.
- Allow on the assistant's Undo undoes the action the question named, even when something else happened while it waited.
- After the assistant's question times out or you press Stop, pressing Allow does nothing, and a call still waiting in the queue no longer runs.
- A reply from DeepSeek or Gemini 3 no longer fails with an error after the first mail lookup.
- When a model stops mid-answer, because of a length limit, a content filter or a dropped connection, the assistant says so. Apply no longer puts half a draft over yours.
- A Claude reply with no text no longer stops the next questions in that chat.
- The assistant saves a mail export in your Downloads folder under a new name, and never over a file you have.
- A link in an assistant answer opens only if it is a web or mail address that passes the same checks as links in a message. Its tooltip and the text after it show where it goes. Other addresses show as text.
- If Penguin Mail cannot read its settings file for a reason other than a missing file, it keeps a copy of it before anything saves over it, and tells you.
- Preferences shows the signature Gmail sends when you have none of your own, and removing a signature that Gmail also holds keeps it removed.
- An MCP server on the web that forgets its session starts a new one instead of failing every call.
- An MCP program that stops reading no longer hangs a call for good, and saving an MCP server before its token has loaded no longer erases the token.
- Changing the guests of an event with the assistant keeps the answers of the guests who stay, and the assistant refuses an end before the start.
- The skills list and the sandbox test no longer freeze the window, and a skill allowed to use the network can no longer reach the display.
- A follow-up question in a Summarize chat with Grok, Copilot or OpenCode still sees the start of the conversation.
- Add Another Account clears the Exchange form, and the note that an Online Accounts sign-in has no filters or aliases stays on the last page.
- The sandbox window points to Penguin Mail's own install page instead of a Flathub page that does not exist.
- Calls from other AI apps reach the log without setting RUST_LOG.
- The command line tool no longer prints terminal codes that a sender put in a subject or text.
- A brief problem with the accept of outside tools no longer turns them off until the next restart.
- On Windows, Claude Subscription finds Claude Code when it is installed as claude.exe or claude.cmd. On macOS a second demo no longer deletes the first one's folder.
- A PDF that holds a huge amount of text no longer fills the memory when the assistant reads it.
- Verification codes are offered for mail on Outlook.com and Microsoft 365 accounts. Penguin Mail fetched these messages without the result of the sender checks, so it did not trust the code.
- On Windows, a sender's name can no longer run a command on your computer when the assistant uses Copilot or OpenCode. Your mail also no longer shows on the command line of those two programs, on any system.
- A reply the assistant writes goes to the address the message asks for, such as a help desk's.
- Before the assistant sends a message, its question names everyone who gets a copy. For Send Later it also names blind copies, attached files and a forwarded message.
- Backspace at the start of a bulleted or numbered item in the composer now takes the item out of the list.
- Taking an item out of the middle of a numbered list now numbers the items after it from one again.
- Dragging a repeating event to a day after the clocks change no longer puts every meeting of the series an hour off.
- Quitting Penguin Mail, or restarting it for a new language, now asks about an open message or an unsaved contact first. It used to close them and lose what you had typed since the last save.
- A message no longer goes out without a file you attached. Send waits for a file that is still being read, which shows in the list with a spinner, and says which file when it cannot be read.
- Saving a draft with Ctrl+S, or pasting a picture, no longer swallows the next things you type.
- After a Redo or a pasted picture, words you wrote between the lines of a quote no longer turn into part of the quote.
- A quote you deleted by hand stays deleted when you undo something else.
- Write in Markdown keeps the place of an unfolded quote, so Improve Writing sees your words and a Redo leaves them alone.
- Undo after deleting contacts brings every one of them back with its photo, labels, job title and other details. The delete waits for the Undo bar to go away, and is sent then or when you close the window or quit.
- Merging two contacts adds to the one that stays whatever only the deleted one had, such as an address, a number or a birthday. The page lists it first, with anything it cannot keep, and fits a narrow window.
- Closing the window with an unsaved contact asks before it throws the form away.
- Saving a contact no longer throws away what you typed in the form while the save was still running.
- Saving a person from mail puts the contact in the account you picked, not the first one.
- A new message starts from the address the account last sent from, not always the default one.
- A message no longer leaves from your real address when you asked for a masked one and sent before it was made. Send waits for it.
- Send Later's "Tomorrow at 08:00" means the day you choose it, also in a window that stayed open overnight.
- Hiding Cc and Bcc keeps the rows that hold people visible, since the message still goes to them.
- A picture you took out of a message is no longer sent as a file when the message goes as plain text.
- Text you type after a link is no longer part of the link.
- Undo after making a list takes the bullet or number off the words and the sent message.
- Enter in a list replaces the words you selected, as it does everywhere else.
- Correcting a misspelled word keeps its bold, link or heading, and a quoted line loses its red underline.
- Messages in Arabic, Hebrew and Persian arrive reading from right to left, with the full stop on the correct side.
- Enter in To takes the address you typed in full, not a longer one that starts with it.
- A sender name made to look like another address can no longer add a second recipient, and a chip shows the real address when the name looks like a different one.
- Escape closes the list of suggestions and leaves the message open.
- Enter, Backspace and Escape belong to an input method while it composes a word, as for Japanese, Chinese or Korean, instead of starting a bullet, removing a recipient or closing the message.
- Copying a link from a web page and pasting it into a message inserts the link instead of attaching the page.
- A template saved from a message keeps only your words, not the signature, the quote or the pictures.
- Escape in the template, automatic reply and signature windows asks before it throws away a long text, and a template that cannot be saved stays open.
- A message to an address at a domain with letters such as "ü" is sent, even on servers that do not support international addresses.
- A theme with an emoji or an accent in its name stays in the gallery after it is saved.
- A name or an error with "&" no longer leaves a toast, a row or a dialog line empty.
- Emptying a calendar or contacts server address in Calendar and Contacts Servers now stops using that server.
- Opening a large address book on two accounts no longer freezes the window for seconds.
- Ctrl+K and Ctrl+T on a Mac no longer delete or swap the wrong letters after a picture in a message.
- An edited Send Later message that cannot be sent right away now keeps the edit, not the version before it.
- Opening a Send Later message to change it no longer lets it go out half edited at its hour, or twice when you then send it. The message waits while its window is open, and the window says when the hour has passed.
- Saving a change to a signed or encrypted Send Later message no longer sends the unsigned or unreadable draft copy. The message leaves Send Later and says so.
- Removing an account now says how many messages have not been sent, saves each to Drafts first, and names the ones it could not save.
- A power cut just after a message goes out no longer sends it a second time at the next start.
- A message you send is no longer lost when you quit Penguin Mail, log out or lose power within the Undo delay or while it uploads. Quitting sends what waits, up to 15 seconds, and anything still on its way goes at the next start. Undo says "Too late to undo" when the message is already being sent.
- A message to a mail server that takes several minutes to accept it, such as one that scans large attachments first, is no longer sent again when Penguin Mail gives up waiting.
- A Send Later message on a Gmail account that reads mail over IMAP is no longer sent twice when the connection drops after Gmail took it. A POP3 draft is no longer sent twice when Penguin Mail cannot remove it afterwards.
- A Send Later message whose draft you edited or deleted in another mail program is no longer reported as sent when nothing went out. It waits in the Outbox and says its draft is gone.
- Deleting or editing a message in the Outbox while it is being sent no longer brings it back. Penguin Mail now says it is being sent, and the message goes out once.
- Reply goes to the address a message asks for in its Reply-To header, such as a help desk or a contact form, and the composer says where it goes. It went to the sender before, which for these messages is an address nobody reads.
- Text that comes after a picture in a message shows in the same order, and a reply or a forward quotes it. Only the text before the first picture showed before.
- Details no longer says a message was signed by a domain whose signature failed or was never checked.
- Forward waits until the message and its files have loaded, and says so when they cannot. Pressed too early, it forwarded one line of the message and none of its files.
- A signed message no longer shows the card and the text of another account's message that has the same id.
- A message that was only signed no longer says it arrived encrypted.
- A saved reply that quotes a forwarded message reopens whole instead of cut at the forward.
- Forwarding a message that has another message attached, or reopening a draft with one, no longer attaches the files inside that message a second time.
- A message made of thousands of unclosed links no longer freezes the window while Penguin Mail looks for an unsubscribe link.
- A message with many inline pictures no longer freezes the window each time it draws.
- A reply that arrives while you have its conversation open opens, and a Mark as Read delay no longer marks it read before you see it.
- A reply quotes the words it answers exactly. Numbers such as "15. März", asterisks, underscores, backslashes and angle brackets stay as written.
- The order card shows the order number in Portuguese, Spanish, French, German, Italian, Polish, Romanian, Russian, Turkish and Ukrainian.
- A file name no longer hides its kind with direction marks and other invisible characters. The row, the save dialog and the saved file show the same name.
- Changing a sync setting while an account is being added no longer leaves it without mail sync, calendar or contacts until you restart.
- A short Chinese message in GB2312 or GB18030, such as 谢谢, reads as Chinese instead of Cyrillic letters.
- A message that was signed and then encrypted names its signer.
- A translation made before the signature check no longer stays on the page beside a signature that covers only part of the message.
- A reply to an HTML message with no closing head tag quotes its text.
- A message made of thousands of quotes opens instead of staying on Loading for minutes.
- A trip with several flights no longer says "1 passenger".
- An encrypted message goes to the key the composer checked. A key you vouched for wins over another key with the same address.
- On KDE, Penguin Mail's icon is sharp in the launcher and the tray. KDE was stretching the 16 pixel one.
- The unread numbers on Primary, Updates and the other inbox categories sit in the middle of their circles again. They stood a pixel too high.
- Unsubscribe no longer fails on a newsletter whose unsubscribe link is broken, such as one with stray words in the middle of it. Penguin Mail skips that link and uses the next way out the message offers.
- When a list's server turns down or never answers the one-click unsubscribe request, the message that says so has an Open Page button that opens the list's own page, where you can finish it.
- IMAP accounts reconnect within seconds after the computer wakes from sleep or changes network, and Check for Mail reconnects an offline account at once. In 1.1.2 they could stay offline for ten minutes.
- On Microsoft accounts, the older versions of a draft you keep writing no longer come back into the conversation a moment after each save. Exchange keeps a deleted message in a hidden folder, and Penguin Mail took it for a move.
- Answering No to an Outlook meeting, or to one occurrence of it, no longer says "deleted elsewhere" and puts the answer back. Outlook had taken the decline, then removed the meeting from your calendar as it always does.
- A folder the mail server will not open, such as one taken away from you, no longer stops new mail from arriving in the other folders.
- Mail on servers without change tracking, such as Exchange over IMAP and Courier, keeps syncing when an Inbox has many gaps in its numbering.
- Archiving or moving mail over a bad connection no longer leaves two or three copies in the new folder on servers that copy and then delete.
- Folders with a quotation mark or a backslash in their name open, sync and move mail again.
- Two copies of one message that you archive together each keep their own place on the server.
- Archive and New Folder work on servers that keep every folder under INBOX, such as Courier.
- Search finds mail in the other folders when one folder will not open.
- A draft saved over a bad connection no longer leaves a second copy in Drafts.
- Removing an old Gmail draft over IMAP no longer risks deleting another message after Gmail renumbers its mail.
- Gmail over IMAP keeps working after you change the language of the account, which renames All Mail.
- Deleting a folder on Courier works even if it was the last one you opened.
- A rule you add after months with no rules runs on new mail only, not on everything that arrived while you had none.
- If Penguin Mail stops while rules forward mail, it no longer forwards the same messages again at the next start.
- Removing a Gmail account that used an app password removes the app password from the keyring too.
- A calendar change that waited in the queue while Penguin Mail updated no longer goes out again every few seconds.
- Contacts kept only on this computer stay when the account gets a contacts server.
- Remind Me still brings a conversation back after its mail has aged out of the sync window.
- Dragging a conversation to another account takes the mail from the folder you dragged it from, and leaves its drafts, sent replies and trashed messages.
- Deleting a folder on an IMAP account removes its mail from search, Flagged and the counts.
- Scrolling Junk, Trash or Archive for several accounts shows every message once.
- If a power cut empties the mail store while an update is put back, Penguin Mail says where the copy is instead of starting empty.
- Exchange accounts open folders that have no special role with their mail, empty Trash and Junk, mark all as read, wake up quickly after sleep, and wait out a refused sign-in a few times before asking again.
- An automatic reply written with Windows line endings is found again, and rules or text added by hand to the Sieve script stay when you change a rule.
- On an Exchange account, Undo after archiving or deleting a message finds the message again, and a reminder brings it back to the Inbox. Both failed before, because Exchange gives a moved message a new id.
- A large message sent or opened over a slow line on an Exchange account no longer fails after 90 seconds. The call fails only when the line stops moving for a minute, or when the server takes two minutes to start its answer.
- Changing a new event while it is still being created on Outlook no longer jumps it back to its old time, and Undo no longer leaves a second copy of it in your calendar.
- A calendar change the server turned down is always reported, also when a later change in the same send fails. You were not told before, and the event went back to the server's version without a word.
- A file you take off an event while it is still uploading is no longer attached or shared with the guests, and its copy in Drive is deleted.
- On Outlook and JMAP accounts, a server error such as a 502 or 504 no longer throws away the calendar change you made or stops the message. It waits and goes out when the server answers.
- On Outlook, a repeating event keeps the days you deleted and moved, also after you change its title or reminder. Tentative, Confidential and events with several places keep those settings when you edit them here.
- On Outlook, one day of a repeating event that you change with "This event only" shows once, and older months of a repeating event no longer show every meeting twice.
- On Outlook, an event whose answer was lost is saved once, with the edit you made meanwhile, instead of being turned down. Outlook events that repeat on the 29th, 30th or 31st show in short months, and events in a custom time zone keep their hour when the clocks change.
- On Outlook, a message over 3 MB whose last answer was lost goes out once, a draft with files over 3 MB saves, and a retry before the folders have loaded looks in Sent first.
- Sending, saving and opening a message with files works on a slow connection with Gmail and Outlook. A call no longer stops after 30 seconds while the message is still going up.
- Editing an Outlook rule keeps its place in the order and its name. A flag or a category set elsewhere on a message in one of your own Outlook folders arrives.
- A calendar that Outlook refuses no longer turns off the whole Outlook calendar, and going back more than three years in an Outlook calendar no longer stops it from updating.
- On CalDAV, a change that tells the guests tells them also after an earlier change that did not. Changing one day of a series keeps the guests' answers, the organizer and the meeting link, and moving a series moves its changed days with it.
- An address book with photos loads over CardDAV, and a contact saved again after a failure is not made twice.
- On JMAP, a second phone number can be removed or corrected, and contacts after the first page arrive from servers that send short pages.
- Changing the company of a Google contact with two jobs keeps the other job, and a Google Drive upload that makes no progress gives up instead of starting over.
- A stray request to the sign-in port of Google or Microsoft, or a browser's idle connection, no longer stops the sign-in. The address of a failed upload stays out of the log and the Outbox. The one-click unsubscribe follows no redirect.
- Searching `newer_than:300000y` no longer stops the search on Outlook and JMAP, and a rule limited to some months is not sent to Outlook as every month.
- Pressing Ctrl+Z in the calendar while the Undo bar is showing takes the change back. It used to close Penguin Mail, and the event you wanted to keep was deleted.
- Opening a calendar file or a mail with an invitation no longer closes Penguin Mail when the file holds an absurdly long event length or a repeat rule with an odd weekday. The card shows what it can read.
- In the event editor, an all-day event now shows the last day it covers under Ends, and saves the days you see. A one-day event no longer reads "Starts 24, Ends 25", and picking dates no longer shifts the event a day when your computer's time zone is west of UTC or crosses a clock change.
- Changing the time zone of an event in the editor keeps the clock times on screen and moves the event, as Google Calendar does: 10:00 in Lisbon becomes 10:00 in New York, and your guests get that hour.
- In the event editor, picking an end time earlier than the start means the next day, and the end date changes at once. An overnight event no longer saves as a day long.
- Splitting a repeating event with This and Following keeps the dates you deleted deleted, with the times after a move, and a series with an end date keeps its last meeting when you move all of it. Moving a monthly or yearly event that names its day of the month, as Outlook writes them, moves that day, and the first half of a split ends on the day before the split.
- A calendar or invitation with an event that repeats every second no longer holds the calendar up. Penguin Mail shows it once, at its start.
- A repeating event that ends on a plain date, such as UNTIL=20261030, now shows that day's meeting, and an event that repeats only on listed dates shows its first date and shows a date listed twice once.
- Events that start and end at the same time show on a series, the same as on a single event, when you open the calendar at that time.
- An invitation that starts in the hour the clocks skip, such as 01:30 on the night Lisbon goes forward, shows its time and can be added to the calendar. A repeat of every weekday sent as a daily rule reads "Every Monday, Tuesday, Wednesday, Thursday and Friday", and the second Tuesday sent as BYSETPOS reads "Every month on the second Tuesday".
- Flights of airlines whose code has a digit, such as easyJet U2, Wizz Air W6 and JetBlue B6, show their right number, and their boarding passes show a flight.
- A notice that says "avant le 15 juil. 2026" now gives July, not June, and dates written "15 de dezembro de 2026" are read. Looking for a code in a very long notice no longer takes seconds.
- Add to Calendar for a hotel stay that gives a check-out hour but no check-in hour makes a stay of all its days, and a bill with a date at the edge of time no longer closes Penguin Mail when you press Remind.
- Events that start and end at the same time now show in Day and Week view, as they already did in Month and Agenda.
- The event popover and the agenda name the day an event ends when it is not the day it starts, such as Friday 18:00 to Monday 08:00.
- A reminder at the start of an event with no length goes up, and reminders for all-day events on CalDAV and JMAP calendars with no time zone go up at the right hour.
- A card under Waiting for your answer names the date, such as "14 Oct 10:00", for an invitation more than a week away.
- In Week view, dragging an event that runs past midnight, such as a 22:00 to 06:00 shift, keeps its whole length, and pulling its bottom edge keeps its end. Shift+arrow moves across the night the clocks go forward keep the length, and a click on empty time picks the right half hour in Nepal and the Chatham Islands.
- Dropping an event and pressing again at once no longer puts it back where it was.
- Show in Calendar and event reminders open the event's popover in a tall window that shows all 24 hours.
- In New York and other zones west of UTC, the agenda no longer lists an all-day event twice where two reads of it meet.
- The agenda keeps loading when a month has no events, so a trip four months away shows up, and Show in Calendar for an event on a hidden calendar no longer opens its popover later, over what you are doing.
- Opening one moved date of a repeating event, such as a second Tuesday moved to a Thursday, and changing its title no longer rewrites the repeat rule for every date. On Windows and macOS the calendar reads the computer's time zone from the same place the rest of Penguin Mail does, and after the computer changes zone repeats with no zone follow it without a restart.
- Removing the events of a cancelled trip from its card and pressing Undo brings back every event, not only the last, and the booking stays filed when nothing was removed.
- Answering No to one date of a weekly meeting no longer shows No on the card of the whole series, an update to one date no longer says the series moved, and mail from someone who is not the organizer can no longer hide a real update.
- Add to Calendar for a file that holds a weekly series and one moved date adds both, whichever the file lists first. Invitations from Exchange with a custom time zone, or from a Windows zone Penguin Mail did not list, such as Azores, Egypt, Tasmania and Newfoundland, show the right hour in summer.
- A guest's proposal of another time shows as a proposal, with who made it, and no longer reads as the meeting itself.
- The answer chooser on an invitation starts on This Event for each invitation, and answering No to All Events asks first, naming how many meetings it declines.
- A single letter such as Backspace, E or J no longer acts on the mail behind a dialog or an open menu, and no longer trashes the conversation while you record a new shortcut in Preferences.
- Pressing E, # or Delete right after J acts on the conversation you moved to, not the one you left.
- Clicking a new-mail notification while the calendar, contacts or tasks are on screen shows the mail, and it is marked read only once you can see it. The mail opens even when the inbox category you chose does not list it.
- Remind Me on a bill or subscription card in a conversation's own window reminds about that conversation, not about the one open in the main window.
- Mail arriving or an unread message you open no longer sends a list you scrolled through, such as a search, Trash or All Mail, back to its first page.
- An update waits for an open dialog, an unsaved contact or a task you are editing, and restarts when you close it.
- Ctrl+Z undoes the last thing you did, even when an earlier action in a slower account finished after it.
- Sending, editing or canceling a queued message no longer closes the conversation you opened meanwhile.
- A file whose name is very long, such as one in Chinese or Russian, opens and saves with Save All, with its name cut short.
- A question about a conversation in its own window, such as Load Images, Unsubscribe, Block or Add to Calendar, comes up over that window and not over the main one.
- A `mailto:` link that starts Penguin Mail on a busy computer opens its message once your accounts have loaded, instead of losing the address.
- Install on a slow connection no longer starts the download again every two minutes.
- The Install and Check for Updates entries no longer stay grey when a release is still uploading, and an update check that ends while you install no longer offers Install again.
- On Linux, installing a .deb update checks the package again as root, so a program that swaps the file while the password prompt is up cannot install its own.
- Update files of older versions no longer pile up in the cache folder.
- Ctrl and a number goes to the mailbox you see in that place, and skips flag colors you do not use.
- A conversation that crashes the page again as soon as it is drawn stays blank instead of flashing in a loop.
- A second press of Edit Draft while the draft loads brings its message forward instead of opening a second one.
- Sign In while a browser sign-in still waits opens the sign-in page again.
- Restarting after a language change opens the window, also when Penguin Mail started in the tray.
- Copy Code on a notification copies the code when Penguin Mail runs in the tray with no window.
- A sender's logo stays when the lookup for a newer one fails.
- On a Mac, a file you open from a message gets macOS's downloaded-file warning first.
- On Windows, calendar reminders show for Google and Outlook calendars, and a subject with an odd character no longer drops its notification.
- On Windows, messages draw again after WebView2 ends its browser process, and a middle click or Ctrl+click on a link opens it in your browser.
- On Windows, a message page between 1 MB and 2 MB draws, and a hidden message no longer wakes the app ten times a second.
- The message list no longer wakes the computer at every frame while the window sits idle.
- The cards above a message (translation, encryption, waiting to be sent and tasks) are as wide as the message, show all their text in a narrow window, and no longer sit on the edge of the bar when a desktop theme colors the message page.
- Removing an account, or using Cancel Send, saves the last words you typed to Drafts, not an older save of the message.

## 1.1.2 (2026-12-20)

### New

- A Preview toggle at the end of the signature box's bar in Preferences shows the signature the way messages carry it.
- Bold, Italic and Link buttons above the signature box in Preferences, with Ctrl+B, Ctrl+I and Ctrl+K, write the Markdown for you, or the tags in a signature written in HTML.
- Let AI read image and original file attachments when allowed in AI preferences, with images and extracted document text for Claude Code and local vision models.
- Seasonal Touches: for a few days around Christmas, New Year, Lunar New Year, Valentine's Day, Easter and Halloween, a small dressed-up penguin hops into the sidebar's corner, the penguin also dresses up in the empty reading pane and in an empty inbox, the accent takes the season's colour, and a greeting appears on the holiday's first day. Your mail and what you send never change. Preferences, under Appearance, turn it off, keep your own accent colour, stop the movement, or switch off single holidays.
- Mail from one provider and a calendar from another can share an address. Add the Google account through Online Accounts with Mail turned off, and it joins your IMAP account for its calendar and contacts. A Calendar for Invitations choice in each account's preferences saves the events you accept to any calendar you can write to, while your reply still goes out through that account. A Save New Contacts To choice does the same for the people you write to.
- Write, improve, correct and translate drafts with AI, or review a suggested reply before applying it. Undo restores the original text and formatting.
- Penguin Mail now comes as packages for 64-bit ARM computers too, for Ubuntu, Debian and Fedora, plus an AppImage, a tarball and a zip.
- A one-line installer for Linux. Paste the line from the README into a terminal and it installs Penguin Mail the way that suits your system. It also works on Linux Mint, Pop!_OS and other systems built on Ubuntu, Debian or Fedora. Run it again to update the app.
- Underline, color and highlight words, and align lines left, center, right or justified, while you write. The color and highlight pickers and the alignment menu hide while you write in Markdown, which has no marks for them.
- Choose a font, a size and a text color while you write, from the formatting bar. Preferences, under Writing, set the defaults for what you type in new messages, replies and forwards. Quoted text keeps its own look, and Markdown and plain text ignore the choices.
- Create a rule from a message in the list or its menu, choosing its sender, recipient, subject or attachments. Sieve and local rules can also match a sender domain and its subdomains.
- Send as Plain Text, in the composer's More menu, sends a message as plain text only, with no HTML version. Line breaks, quote marks and attachments stay.
- A Signature Separator switch in Preferences, under Writing, leaves the "-- " line out above your signature, in the composer and in what you send. It stays on by default.
- Folders with subfolders in the sidebar have an arrow that hides or shows them, or Left and Right on the keyboard. Penguin Mail remembers which ones you closed.
- A Top Bar Icon setting in Preferences, under Startup, shows the tray icon with the unread count, as an icon only, or hides it. Hidden keeps Penguin Mail syncing and notifying with no window open. Start Penguin Mail again to open the window. It applies at once.
- Subscribe to a public calendar by its link, such as a holiday calendar, from Add Calendar in the calendar sidebar. It needs no sign-in, shows under Subscriptions, can only be read, and updates itself every few hours.
- The event editor shows Google Meet below the guests on calendars that can create a Meet link.
- New invitations on Microsoft 365 calendars that support Teams include a Teams meeting by default. You can turn it off for one invitation or in account preferences. If your organization turns Teams meetings off, the invitation still goes out, without one.

### Improved

- Read messages in the list now use regular text in a slightly softer colour, so unread ones stand out at a glance. Unread messages keep their dot, bold text and coloured time.
- Messages sent as Markdown, with headings, lists, links and code, now show with that formatting instead of as plain text. Messages that also carry an HTML version still show the HTML.
- The assistant can read long conversations and text or PDF attachments in parts.
- Formatted text pasted into a signature in Preferences keeps its bold, italics and links, written as Markdown. Before, only the words arrived.
- A collapsed message in a conversation shows a paperclip when it has attachments, and an open message lists its attachments above the text instead of below it.
- Simple messages, such as short notes and mail with only a link color or a plain table, follow the dark theme instead of sitting on a white panel. Messages that set their own colors or backgrounds keep the white page so their design stays readable.
- Files dropped onto a message you are writing attach to it, and pictures go into the text, wherever you drop them. Files copied in a file manager and pasted into a message attach the same way. Before, a dropped or pasted file added its file address to the text instead.
- Preview shows an HTML signature the way it goes out, with its layout, colors and pictures, instead of its plain text.
- A message you open in an unread list, such as a smart mailbox with Is unread or the Unread Only filter, stays in the list and selected after it is marked read. It leaves when you pick another message or change mailbox or filter, so Delete and Archive move on to the next message.

### Fixed

- Holiday decorations move for a few seconds when the window opens or you come back to it, then hold still. Before, they kept the processor busy all day.
- The Calendar button works when no account has a calendar, so you can subscribe to a public calendar by its link without signing in. The page says what is missing and offers to add a calendar or subscribe to a link.
- A Gmail account added through Online Accounts now tells you its calendar is not connected, with a button that connects it, instead of leaving the Calendar button dead.
- Mail written in Markdown shows its words in the message list instead of the Markdown marks, and its tables show a grid.
- A window left open through the night now changes its holiday look when the day changes, and takes it off again when the season ends. Before, it kept the old look until you changed a setting.
- On a holiday, the tray icon keeps its unread dot under the hat.
- A calendar subscription that cannot refresh now says why. Before, the Refresh button failed without a word.
- When a link in Subscribe to Calendar Link does not work, the dialog stays open with the reason, and the link and name you typed stay in it.
- A calendar whose changes were all very large events no longer stops syncing.
- The installer stops when it cannot download the release signature on a system that can check it, and says when a system cannot check it.
- A calendar subscription that fails to load waits ten minutes before it tries again, and a failed load no longer risks emptying the calendar.
- A subscription link now refuses a website name that points to this computer or your local network. Links written as an address, and localhost, still work.
- A signature in plain text or Markdown now shows your default font, size and color while you write, the way it goes out, and keeps them when you change the From address.
- Oversized original attachments are refused before downloading, and allowing all attachments also shows images as allowed.
- In the Sent folder, conversations are sorted and dated by the newest message you sent, not by a reply someone sent after it. Other folders still go by the newest message.
- iCloud calendars that stayed empty now fill in. Penguin Mail reads every calendar once more after this update, and no longer marks an iCloud calendar as read when iCloud listed its events but sent none.
- Translating a draft uses the Translation model, and reply suggestions load messages only when needed.
- Asking the assistant to read a PDF no longer crashes the app.
- The window where you write a message no longer freezes in rich text when you paste or delete text in a numbered list.
- A setting in the preferences file that Penguin Mail cannot read, such as an unknown composer format, now falls back to its default by itself. Before, the whole file was set aside and your signatures, identities and assistant settings went with it.
- The Mac app now comes for Apple silicon Macs only. The tools that build it no longer supply the Intel parts it needs, so Intel Macs can keep using 1.1.1 for now.
- Editing a contact or an event on a mailbox.org account now works. Before, contact edits failed with "it changed elsewhere first" and event edits never reached mailbox.org.
- Nix, Flatpak and self-built copies of Penguin Mail can add Microsoft and Outlook.com accounts. Before, only the release packages could.
- Installing the Fedora package on KDE Plasma or another desktop no longer pulls in GNOME. The tray icon helper it suggests now comes only where GNOME Shell is already installed.
- With Gmail shortcuts, V now moves a message into the label you pick and takes it out of the Inbox. Before, it only added the label and the message stayed in the Inbox. L still adds labels without moving.
- On a Mac, Command+W closes a message you are writing, and the other windows apart from the main one, as it does the main window.
- On a Mac, the usual text-editing keys work in the message you are writing and in text fields: Command+Delete, Option+Delete forward, Option+Up and Down, and the Control keys for moving, deleting, cutting to the end of the line, swapping letters and opening a line.
- Signing in to an Exchange server that answers "411 Length Required" to the first request now works.
- The interface keeps its language when the app starts through a launcher outside its own folder, such as a wrapper that runs it through another loader. Before, every word came out English and Preferences offered no other language.
- Mail from a Dovecot server whose mailbox keeps no change counters (the server log said it can't use MODSEQ) now loads, where the account used to stop syncing.
- On a Mac, files dragged from Finder onto a message attach to it.
- Icons keep one consistent Adwaita style on desktops with another icon theme, such as Ubuntu's Yaru.
- Saving a draft again no longer leaves the older versions in the conversation or in search results. Each version goes as soon as the next one is saved.
- Mail deleted on another device now leaves the list on servers such as Purelymail that don't always report a deletion. Before, the message stayed until you opened it or restarted the app.
- Editing a new event before it syncs keeps the Google Meet link it asked for.
- A folder that lists its mail from the server, such as Sent or a folder on an IMAP account, shows the mail already on this computer at once, instead of an empty list while the server answers.
- Opening a conversation whose messages are not downloaded yet no longer jumps as each message replaces its Loading… line. The conversation appears once the messages are in, or after a short wait on a slow server.
- Mail on servers that number messages by timestamp, such as NetEase 163, no longer makes the sync crawl through tens of thousands of requests per folder.
- An empty folder on Proton Mail Bridge, such as Drafts, no longer stops the whole account from syncing.
- The Snap opens natively on Wayland desktops and includes the keyboard layouts it needs to start there.
- An order card the assistant read lists what you bought, so the orders of one checkout no longer look like the same card three times. It names the shop that sent the mail, not a product's brand, and no longer says "0 items".
- Mail accounts reconnect at once after the computer wakes from sleep or the network changes, instead of staying offline for about ten minutes. Check for Mail and pull to refresh also reconnect an account that shows as offline.
- Quoted history in German, French, Italian and Dutch replies written in Outlook folds away like it does in English.
- A meeting invitation you sent yourself no longer asks you to answer it in the conversation.
- Accepting an Outlook invitation that sits on a calendar the organizer shares with you no longer fails with "HTTP 400 ErrorInvalidRequest". The invitation card answers the organizer by mail, and the calendar no longer offers Accept on the organizer's own copy of their meeting.

## 1.1.1 (2026-12-04)

### New

- Add a company Exchange Server account, for mail on an Exchange server your company runs itself that is reachable only through its web address. Choose Exchange Server when you add an account, then give your email address, your company's Exchange web address (the form suggests one from your email domain), your user name with its Windows domain and your password. Penguin Mail signs in with NTLM, the way Outlook does, including on servers that require Extended Protection; a server that offers only Negotiate or Basic over an encrypted connection works too, and a server without one never gets your password. You get your folders, new mail, reading, read and unread, flags, moving, deleting, searching, drafts and sending, and a server certificate your computer does not trust goes through the same review as other accounts. Microsoft 365 stays on Microsoft Graph. Exchange accounts have so far run only against a test server, not a real Exchange server, so please report what you find. They have no calendar, contacts or rules on the server, and they check for mail instead of being told of it.
- The label and folder picker has a search box that has focus when it opens. Type to narrow the list, press Up or Down to move through the matches, and press Enter to apply the first one or the one you moved to. With Gmail's shortcuts, `v` opens the picker.
- Accept the certificate of a server your computer does not trust, as other mail apps let you. When adding an account, and later on an account whose server shows a new or changed certificate, a review shows the server, why it was refused, the names it covers, who issued it, its dates and its SHA-256 fingerprint. Accept This Certificate trusts that one certificate for that server and account, and Penguin Mail asks again if the server shows another. It covers mail, sending, POP3, rules, calendars and contacts.

### Fixed

- A company's registration number or a phone number near the word "code" no longer shows as a one-time code card, as it did for the "company code" in Revolut's statement mail.
- Penguin Mail gives back the memory its mail viewer collects while you read. After a few minutes with the window minimized or hidden, or with no conversation open, the viewer restarts, and the next conversation you open appears as usual. It never restarts while a message is on screen.
- In Sent, and in a conversation you have replied to, the message list shows who the last message went to (To Ana Lima), with their photo, color and VIP star, in place of your own name.
- Penguin Mail asks calendar and contact servers for each event and contact by its path, as other mail apps do, for iCloud calendars that listed no events and an iCloud address book that failed to load.
- On an IMAP, JMAP or Microsoft account, Archive lists the Archive folder and no longer every message in a folder you made. Its unread count follows.
- The Flatpak syncs again on Ubuntu 24.04, Linux Mint 22 and other systems with an older Flatpak D-Bus proxy. Since 1.1.0 it could not reach the keyring there, so no account synced.
- In Contacts, moving the pointer over a person no longer opens them; a click does. Contacts now has the window's close, minimize and maximize buttons, and on a narrow window a button that opens the sidebar, and the person page fits a phone-width window.

## 1.1.0 (2026-12-02)

### New

- Use the assistant, translation and the other AI features with more providers. Grok, GitHub Copilot and OpenCode work through the login you already have on your computer, and each runs with only Penguin Mail's own mail tools, never a shell, your files or your other servers. The new API Key connection takes a key from OpenAI, xAI, Google Gemini, Mistral, OpenRouter, Groq, DeepSeek, Together, Fireworks or Cerebras and keeps it in your credential store. Found on This Computer now lists the tools you have signed in to and the keys in your environment.
- Let Claude Desktop, Claude Code and other MCP apps on your computer read, search, send, move, flag and delete mail, and read and change calendar events and contacts, by turning on Let Other AI Apps Use Penguin Mail on the AI page in Preferences and pasting the settings it shows. It is off until you turn it on, nothing asks first, and only programs you run can reach it.
- See a sender's logo in place of their initials, in the message list and on each message in a conversation, for mail that passed the sender checks. Penguin Mail looks a logo up once for each sender domain, never for each message, and tells the sender nothing about your mail. Turn it off with Show Sender Logos in Preferences.
- Choose your own keyboard shortcuts in Preferences, on the new Keyboard page: press a row, press the key you want, and swap it with the shortcut that already has it. Start from Gmail's single-letter keys or Penguin Mail's, and reset everything with one button.
- Show each message on one line, with the sender, subject, a dimmed preview and the date, by choosing Compact list density in Preferences. Hover the sender to see the address.
- Let the message list fill the window and open a conversation at full width, with the back button or Escape returning to the list, by choosing Full Window Width for the list layout in Preferences.
- Mail about a stay, a flight, an order, a train or bus ticket, a rental car, a ride, a table, a ticket, an appointment, a bill or a subscription shows its dates and times in the message list, with a mark beside the subject. Penguin Mail reads the details on your computer, with no network and no assistant.
- Those messages also show a card in the reading pane: dates, times, codes and the next step, with buttons to add the trip to a calendar you pick, open a map, check in, show a boarding pass code, track a parcel, pay a bill or set a reminder. A one-time code shows large with a Copy Code button, also on its notification. Sign-in alerts, codes and account links appear only when the sender signed the mail, and Show Booking Cards in Preferences turns every card off.
- Add a hotel stay or a flight to your calendar from its card. Once it is there the card says Show in Calendar, a later mail that changes the booking offers Update Calendar, and a cancelled booking offers Remove from Calendar.
- With the assistant on, bookings without built-in details get a card too.
- Flight cards show delays and gate changes.
- Right-click a link in a message, or press the Menu key on it, to copy the link or its address, and to copy it without the tracking codes senders add when it has any. Penguin Mail also strips those codes from a link you click, which you can turn off with Remove Trackers From Links in Preferences.
- Mute the notifications of one account's Inbox from its menu in the sidebar. The mail still arrives and counts as unread.
- Each message in an open conversation has a More Actions button on its header, opening the same menu as a right click: reply, forward, archive, move, delete, mark read or unread, and flag.
- Sort the message list by date, sender or subject, either way round, from the button beside Filter in the list header. The choice stays for every mailbox, and server-listed views such as search and smart mailboxes keep their own order.
- Contacts is a third mode beside Mail and Calendar: one row per person across your accounts, VIPs and groups, people found only in mail, and duplicates you can merge within an account or link across accounts, with Undo for each change. You can add, edit and delete contacts with their groups, birthdays, addresses, websites, notes, custom fields and photos.
- Accounts with no contacts server, such as plain IMAP and POP3, keep their contacts on this computer, and a Google account linked through GNOME Online Accounts reads its contacts over Google's CardDAV.
- Turn Off Contacts for one account from its row or from the foot of its list. The app asks first, names the account, and offers Undo. Google accounts read through CardDAV keep their groups on this computer, because Google drops them, and keep a birthday without a year.
- See your contacts' birthdays in the calendar, with the age they turn when the year is known.
- Penguin Mail runs on Windows 10 and later: mail pages draw with WebView2, a tray icon keeps it working in the background, toast notifications carry their action buttons, the taskbar button shows the unread count, Preferences can start it at sign-in, and PGP and S/MIME work with Gpg4win installed.
- On Windows, a per-user installer sets up the app, its Start Menu entry and its mail and calendar file associations, and removes all of it on uninstall.
- On Windows, Penguin Mail updates itself from About, like on Linux, and brings its own spell checking dictionaries.
- On Windows, assistant skills run their scripts inside a sandbox that opens only the skill's folder and a scratch folder to them, not your files.
- Notifications can show a message preview with a choice of length, and macOS can show the subject in bold, when enabled in Preferences.
- An open message saves itself to Drafts while you write, so closing the lid loses nothing. Writing preferences can turn this off.
- Smart mailboxes can hide unread counts, count downloaded messages, or count matching messages on supported servers in the background.
- Choose which mailboxes and accounts appear in the sidebar, reorder them, and name mailboxes in Favorites.
- Smart mailboxes can combine any chosen folders, such as Inbox and Sent from one account.
- Paste an HTML signature, such as one with a table, a logo and colored lines, into Preferences: messages go out with it as designed, and its pictures travel inside the message.
- Drag mail onto another account's folder, label or Inbox to carry it there. It arrives with its read and flagged marks and its original arrival date, and Undo brings it back. Outlook folders and POP3 accounts refuse the drop, since their servers cannot take the copy.
- Optionally check for mail by slowly pulling past the top of the message list with a touchpad. Enable Pull to Check for Mail in Reading preferences; quick flicks do not start a check.
- Right-click any folder in the sidebar, or press Menu on it, to Mark All as Read, with Undo. Junk offers Empty Junk beside Trash's Empty Trash, and your own folders offer Mark All as Read beside Rename and Delete.
- IMAP accounts show only the folders you subscribe to, as Thunderbird does. Turn off Show Only Subscribed Folders in Preferences → Accounts to see every folder.
- Subscribe to IMAP folders and unsubscribe from them in Manage Folders, in the account's menu in the sidebar.
- Moving mail on an IMAP account offers the folders the sidebar shows, and its search finds every other folder on the server.
- Drag a recipient from To, Cc or Bcc onto one of the other rows to move them there, or press the Menu key on a chip and choose Move to To, Cc or Bcc.
- Drag a message onto a collapsed account and hold it there: the account opens so the message can be dropped on a folder that was out of sight.
- Give a CalDAV or CardDAV server you typed for an IMAP, POP3 or JMAP account its own user name and password, for servers such as Infomaniak's whose login differs from the mail login. Empty fields keep the account's login, and the password stays in the keyring. A calendar-only account can hold a CardDAV address book the same way: Edit beside Contacts (CardDAV) URL in its Preferences row.
- A Join button appears for a video call link in an event's place or notes, and on an invitation card, for Google Meet, Microsoft Teams, Zoom, Jitsi, Webex and Whereby, and names the service. Only `https` links to those services count.
- Show Security Marks in Preferences puts a lock or seal beside a conversation in the message list when its message arrived encrypted or signed with S/MIME or OpenPGP, and a shield that sums what your mail server checked: TLS, DKIM, SPF and DMARC. Hover the shield, or let a screen reader read it, for each check and its result; one the server did not report shows as unknown. It is off by default, and a message shows its marks once it has been opened or downloaded.

### Improved

- Mute the event reminders of one calendar from its menu in the calendar list, for a shared calendar you only want to see.
- Show Declined Events is in Preferences too, and now also shows canceled events, struck through. Events you answered Maybe have a dashed bar.
- The mailing list notice has a close button that hides it for that sender. Unsubscribe stays in the message's sender menu.
- The main window reopens at the size you left it, and maximized if it was, cut down to fit the screen.
- The event editor shows the Time zone under Starts and Ends instead of under More, so you see which zone the times are read in, and it follows a change of calendar.
- Paste clipboard images into a draft with Paste or Cmd/Ctrl+V, and open attached files from their rows before sending.
- Deleting a conversation from a smart mailbox asks before also moving matching sent messages to Trash, with a separate remember choice for each smart mailbox.
- The smart mailbox folder picker groups folders by account and searches only the accounts chosen for each folder.
- The smart mailbox folder picker shows readable folder names in a wider list.
- Customize Mailboxes separates sections into tabs and places available mailboxes beside editable, draggable Favorites.
- The first download of an IMAP account is about eight times faster: 100,000 messages from a local server now take under two minutes instead of fourteen.
- On Linux, Penguin Mail gives memory back after heavy work: about 40 MB less after downloading a large mailbox.
- On IMAP accounts, the messages of a conversation opened for the first time load faster.
- An IMAP account counts unread mail only in the folders it shows, which takes far fewer trips to a server with hundreds of folders.
- An account with hundreds of folders uses far less memory: on one with 800 folders, about 230 MB less.

### Fixed

- On macOS, right-clicking a link or text inside a message opens Penguin Mail's link or message menu instead of selecting the word under the pointer and opening WebKit's menu.
- Right-clicking a message or pressing its menu button now opens the message menu on IMAP, POP3, and Microsoft 365 accounts whose message ids contain slashes, non-ASCII characters, or `=`.
- Link previews for IP-address links show the full host (such as `192.168.0.1`) instead of the last two octets.
- Show event reminders and mail notifications from the Snap on GNOME, where the desktop portal refused them as an unknown app, and keep a reminder the desktop refused due until its event ends, so a later check or a restart posts it instead of skipping it as shown.
- Typing a time such as 17:00 in the Start or End time list of the event editor now narrows the list to that time.
- A calendar file Penguin Mail cannot read says "Could Not Read This Calendar File" and where the problem is, instead of "No Events in This File".
- A one-off Outlook or Microsoft 365 event keeps the time zone it was made in, and the event editor names that zone beside the start and end times when it differs from your computer's. Events already synced keep their stored zone until they change on the server.
- A picture inside a message shows when the message refers to it as `CID:` in capital letters; it stayed blank before.
- On a desktop other than GNOME, such as KDE Plasma, the calendar's Automatic clock follows your region's 12-hour or 24-hour format instead of always showing 24-hour.
- When the message list is scrolled to the top and new mail arrives, the list stays at the top so the new mail shows. A list you scrolled down stays where it is.
- A mail server that offers special folders but not extended LIST, such as some Dovecot setups, no longer fails every sync with "the server answered something unexpected".
- When the system lacks the locale the desktop asks for, the app uses another UTF-8 one and still shows its translation, instead of falling back to English with ASCII-only text, which could stop the Flatpak from opening messages.
- A Microsoft 365 account no longer says it needs more access when Microsoft refuses to show one quarantined message; the rest of the mail keeps syncing.
- Mail that a Microsoft 365 rule files into a folder you have not opened now arrives, and the folder's unread count follows.
- An account whose sign-in expired or was revoked no longer retries its calendar every 15 seconds; it waits for the usual interval.
- In the Flatpak, accounts that renew their sign-in at the same time no longer lose a new sign-in token, so they stay signed in.
- The Flatpak offers every language again, not only English.
- In the Flatpak, the tray icon shows the Penguin Mail icon on GNOME instead of "...".
- On macOS, the composer's fields and text are as large as the mail lists, instead of smaller.
- Add to Calendar in a calendar file's window no longer opens the window again, and files from booking sites whose events carry no id can be added.
- A reply to a reply keeps every level of quoting after "•••" opens the earlier messages, and a list in a quoted message stays quoted.
- Deleting or moving many Microsoft 365 messages at once no longer fails when some of them are large.
- Clicking a link on a calendar event now closes the event's window once the browser or the meeting app opens, instead of leaving it open over the calendar.
- Microsoft 365 messages open when Outlook asks the app to slow down, instead of staying blank.
- Moving or renaming a folder keeps its Favorites and order, and the app no longer stops showing new mail and other changes afterwards until it restarts.
- On macOS, Command+C copies selected message text, and the Copy menu item shows its shortcut.
- A recipient chip no longer runs its background past its Remove button when a longer chip sits beside it.
- Large unread counts are centered and easier to read on the inbox categories and the Mail and Calendar switch.
- Closing Customize Mailboxes releases its folder lists.
- An open mail list updates its dates ("Yesterday", the weekday) when the day changes.
- Smart mailboxes combining Gmail folders over IMAP include selected Trash and Junk messages and keep the newest matches when results are limited.
- Renaming or moving IMAP folders preserves their Favorites, visibility and custom order, including nested folders.
- Favorites stay visible when their account is collapsed, and folder moves respect the customized order.
- On IMAP accounts, a check for new mail no longer skips a message for good when the app was also reading or changing mail on that account at the time, which left the Inbox badge counting unread mail the list did not show.
- A picture a signature or Markdown body names by an address, such as a logo, now shows while you write and goes out with the message instead of vanishing.
- Encrypting to someone whose key you do not have fails at once instead of waiting up to half a minute while gpg looks for a key online.
- The pull-to-check indicator stays readable over message rows in light and dark themes.
- Horizontal touchpad swipes no longer trigger Check for Mail at the top of the message list.
- Closing a draft or scheduling a message no longer crashes on Linux with IBus input methods.
- On a dark KDE panel, the tray icon is light instead of nearly black.
- The Mail and Calendar switch stays centered when the sidebar has no window controls on its starting side.
- Microsoft accounts no longer list the folders Outlook keeps hidden.
- `nix build` and `nix flake check` build the app again: the Nix package now links the aws-lc and SQLite libraries the bundled Rust crates build against.

## 1.0.12 (2026-11-05)

### New


- Message details show delivery addresses missing from To/Cc, and replies use a matching sender address for mailing lists and blind copies.
- Choose and reorder conversation toolbar buttons, including Read or Unread, Print and View Source, from Customize Toolbar.
- Add a shared Microsoft 365 mailbox by address in Accounts preferences, using an existing account's sign-in.
- Choose how many model requests the assistant can make per answer in Preferences → AI.
- Explain the open conversation beside Summarize, with tools disabled by default for both and their follow-up questions.
- Choose automatic, 12-hour or 24-hour times for the calendar in Preferences.
- Choose Draw Messages Without the GPU in Preferences → Appearance when messages show blank or garbled on a computer whose graphics driver fails WebKit.
- Penguin Mail builds and installs on Debian 13 from `scripts/package-debian.sh`, as a .deb against its GTK 4.18 and libadwaita 1.7.

### Improved

- The mailbox sidebar can be narrower, with Mail and Calendar switching to icons when their labels do not fit.
- Deleting, archiving, or moving mail selects a neighbor in your last navigation direction, with an option in Reading preferences to always select the next row.

### Fixed

- Refreshing delivery headers keeps decrypted or verified message content and attachments intact.
- The calendar time indicator catches up when shown and advances each minute while the calendar stays open.
- On macOS, messages stay visible after shrinking and expanding the window.
- Hidden calendar content and absent switch counts no longer keep the mailbox sidebar wide.
- Summarize and Explain limit the mail sent to the model and say when some text was left out.
- Unsubscribe asks before loading a sender's page, and image loading asks before enabling several senders in a conversation.
- A skill command's saved approval covers its standard input as well as its command line.
- Closing or sending a message lets its window go, instead of keeping every composer ever opened alive in the background.
- A shared calendar the server refuses to show is left alone until the calendar list is read again, instead of being asked for and logged every minute.
- A crash is written to the log with where it happened, so it can be reported.
- The message pane takes its colors from a GTK theme loaded over libadwaita, instead of staying near black under a theme of its own.
- Adding a reminder to an event no longer stacks another Add Reminder row each time.
- The week and day views keep their day headings over their columns on desktops without overlay scrollbars.
- The message view scrolls at once with the wheel instead of animating each tick, which stuttered on some graphics drivers.
- Microsoft 365 calendars keep syncing when Outlook leaves fields unset or schedules a reminder after an event starts.
- Mail pages release cached resources sooner, and signed messages share a fixed memory budget for bodies and attachments.
- Marking mail read clears the unread mark in the list and open conversation while keeping expanded message details and quoted text open.
- Mail belonging to one account no longer turns up as a row in the mailbox you are looking at in another account, whether it arrived or was read, starred or moved elsewhere.

## 1.0.11 (2026-10-28)

### New

- New ways to sign in to Gmail: a Google project of your own, set up step by step inside Penguin Mail, or this computer's Online Accounts on Linux or a password from Google.
- Adding a Google account asks how it signs in, and lists the ways this computer offers.
- A Gmail account made before keeps working, and signs in again through your own Google project when it has to.
- Download recent Inbox message text in the background for faster opening and offline reading, with an optional limit in Sync preferences.
- A local model can search the web with Keenable, with no API key or server to set up.
- Filter the message list to unread mail, flagged mail, or mail with attachments.
- Open .eml files from Files or the command line, and messages attached to other messages, in a window of their own, with Reply and Forward.
- Choose message preview lines, hide avatars, and control bold text for unread messages and senders.
- Give each sending address its own signature or use the account signature, with `<email>` and `<domain>` filled from the actual sender.
- Mark all unread inbox mail as read in every account from the tray menu.
- Empty Trash from its mailbox menu, including older mail outside the local cache, with bounded memory use and a fresh check before each delete batch.

### Fixed

- Attachment saving, moving mail to Inbox, and Keenable settings show in every supported language.

- On macOS, native message views follow completed layouts without keeping an idle window updating.
- Move mail directly between folders in the same account, including out of Trash, and choose Inbox from the mail's folder menu.
- Choose where to save a single attachment, including in Flatpak, and see errors when its default application cannot open it.
- Show shared and group calendars discovered through CalDAV or JMAP, with their read-only and editing permissions.

- Google Calendar edits can switch events between timed and all-day without reverting.
- Microsoft 365 searches show each matching message once and open mail outside the local sync window.
- Message list settings, sender signature settings, and Empty Trash controls now appear in Traditional Chinese.
- A conversation opened in its own window keeps working after the main window closes, instead of vanishing when the app goes to the background a minute later.
- A message with no Date header shows no date instead of 1 January 1970.
- With Attachments includes queued messages with files in Send Later and Outbox, even right after scheduling them.

- Screen readers omit hidden message previews when navigating the list with the keyboard.
- IMAP messages show preview text in the list without needing to open them first.
- IMAP and POP3 accounts stay signed in while their mail server restarts or updates, and try again every few minutes instead of asking you to sign in ([#79](https://github.com/c9dev/penguin-mail/issues/79)).
- Changing From replaces signatures containing quotes, and typing an address suffix no longer rereads the whole message.
- TLS connections reject distrusted emSign certificates.
- Empty Trash removes deleted JMAP messages from the app and Undo even when the server refuses another message in the same batch.

## 1.0.10 (2026-10-20)

### New

- Drag the mailbox and message-list dividers to resize their columns; widths are remembered between starts.
- Choose reasoning separately for assistant chats and email translations in Preferences → AI.
- Russian and Czech can be selected in Never Translate.
- Choose Simplified Chinese, Russian, Italian, Japanese, Korean, Polish, Turkish, or Indonesian in Preferences.
- Show or hide the mailbox sidebar with Ctrl+B, or Cmd+B on macOS.
- An AppImage bundles the current runtime for Ubuntu 22.04 and newer, and Debian 13.
- Choose Greek, Romanian or Ukrainian in Preferences.
- Build and install Penguin Mail with Nix, or enter its development environment with `nix develop`.

### Fixed

- The tray shows one orange unread dot, including on hosts that recolor symbolic icons ([#41](https://github.com/c9dev/penguin-mail/issues/41)).

- Gmail Sent, Drafts, and custom labels show older server mail as you scroll, even outside the sync period.
- Mail translations ask compatible local models to skip reasoning by default for faster replies.
- IMAP folders, including nested folders, Sent, and Drafts, show older server mail as you scroll. Failed first loads can be retried without restarting ([#60](https://github.com/c9dev/penguin-mail/issues/60)). Thanks to [zwnk](https://github.com/zwnk) for the reproductions and patches.
- Upgrading an Outlook account keeps pending deletions and moves, without notifications for old mail found during repair ([#66](https://github.com/c9dev/penguin-mail/issues/66)).
- Outlook unread counts update when older inbox messages are read in another app ([#66](https://github.com/c9dev/penguin-mail/issues/66)).
- The Snap can access the graphics devices it needs at startup ([#62](https://github.com/c9dev/penguin-mail/issues/62)).
- macOS notifications use temporary banners by default, offer all selected buttons, and keep mail actions in the background.
- Setting Language back to Follow System and pressing Restart shows your system's language again, instead of the language you had picked before.
- Assistant skill scripts can run with the Nix package, including on NixOS.
- Microsoft messages with attachments open without the contentId request error.
- IMAP Junk and Trash show messages on the server even when they have not synced to this computer.
- A deleted or archived message no longer flashes back into the list before the server has it, on any account ([#58](https://github.com/c9dev/penguin-mail/issues/58)).
- The Undo toast shows as soon as you act, and its Undo takes back the action it names. Undo pressed while the action is still on its way waits for it. Quick deletes or archives share one toast, such as "Moved 3 conversations to Trash" ([#54](https://github.com/c9dev/penguin-mail/issues/54), [#57](https://github.com/c9dev/penguin-mail/issues/57)).
- On macOS the shortcuts use Command: Cmd+W closes the window, Cmd+Z undoes, Cmd+F finds, and the rest follow ([#55](https://github.com/c9dev/penguin-mail/issues/55)).
- Pressing the Preferences or About shortcut again no longer opens a second dialog ([#53](https://github.com/c9dev/penguin-mail/issues/53)).
- On macOS the sidebar title shows "Mailboxes" in full beside the window buttons ([#56](https://github.com/c9dev/penguin-mail/issues/56)).

## 1.0.9 (2026-10-16)

### New

- Hover over a message link or focus it with the keyboard to see its destination. Messages with potentially deceptive links show a warning.
- Add a calendar from a CalDAV server, such as Nextcloud, without a mail account: Add Account, then Add a calendar without mail. Remove it before going back to Penguin Mail 1.0.8 or older, which cannot open any of your accounts while it is there.
- Vietnamese translations, chosen in Preferences.
- The unread count sits on the app icon in Linux docks that draw badges, such as Dash to Dock, Ubuntu Dock, Dash to Panel and KDE Plasma, matching the tray.

### Improved

- Choose the assistant model beside your question, start a chat and manage tools from its header, attach files, and move the chat into its own window. The docked assistant shares the mail list's background, with a divider beside the message pane. Window controls follow the open pane. Turn details fold under one row, replies use restrained headings and more readable spacing, and the input grows to four lines.
- Nested Preferences sections have inset backgrounds and single separators, and server-space rows update when reports arrive.
- Preferences groups settings by task, with signatures, sender addresses, contacts and server space under each account, and a page list on narrow windows.
- Reorder accounts by dragging them in Preferences, and choose one default account for all tasks or separate accounts for new messages, replies, forwards, calendar events, assistant actions and startup. Skills and MCP settings expand when you need them.

### Fixed

- Link previews appear when you hover links inside HTML messages.
- Rate-limit errors name the account's provider when it is known. Draft dialogs say whether the draft stays in the account or on this computer, and report when the account is not connected.
- The snap's panel unread count updates without requiring developer mode.
- The Snap package finds libproxy's backend when it starts, avoiding the missing libpxbackend-1.0.so error.
- A new-mail notification leaves the notification center once its message is read, archived or deleted, in the window or on another device. A summary of several messages leaves once every one of them has.
- Mail that arrived while Penguin Mail was closed gets its notifications when the app opens.
- An account removed and added again shows its calendars at once, rather than half an hour later.
- Server-space reports update as each account answers, keep newer results when reads overlap, and refresh while the mail window is closed.
- Switching AI providers keeps web search matched to the selected provider.
- Files picked with the assistant's Attach button work through Flatpak and in hidden folders. Tool and model switches keep the conversation, model menus reuse recent lists without search-data tooltips, and screen readers hear turn status.
- Complete Preferences and assistant translations in French, German, Spanish, Vietnamese, and Traditional Chinese.
- Calendar-file imports point to the Calendar page in Preferences when a calendar needs enabling.
- Fastmail accounts signed in through the browser report server storage through IMAP when JMAP provides no quota. Gmail signature import appears only for Gmail accounts.
- JMAP server-space reports recognize Email quotas and use the mail account even when the server lists no quota-primary account. Expansion controls keep their chevrons with custom icon themes.

## 1.0.8 (2026-10-13)

### New

- French, German and Spanish translations, chosen in Preferences.
- Sign in to Gmail with a Google client from your own Google Cloud project, named in two environment variables, when Google blocks Penguin Mail's own client. docs/setup.md says how.
- Give the outgoing server a password of its own in Server Settings, for an IMAP or POP3 account whose SMTP password differs from its incoming one.
- The tray icon shows how many messages are unread in an orange badge, and "99+" past 99.
- Keep 2 years, 5 years or all of your mail on this computer. Older mail downloads in the background while new mail keeps arriving, and a shorter choice frees the space at once.
- Show the unread All Inboxes count on the macOS Dock icon, at startup and while the main window is closed.
- Add a JMAP account, such as Fastmail, signing in through the browser, which also reaches its calendar and contacts, or with an API token, or Stalwart with your password: mail arrives as soon as the server says so, and the server files what you send in Sent. The addresses and names you set up on the server appear in the From menu, each with its own signature. Contacts kept on the server sync both ways, and so does the automatic reply when the server offers one. A server that runs Sieve, such as Stalwart or Cyrus, keeps the reply in the same script as your rules, so each keeps working while the other is on.
- A JMAP account brings its contacts and rules from its server. Its calendar comes from JMAP when the server offers JMAP Calendars, as Stalwart and Cyrus do, with no separate calendar password; otherwise from CalDAV, and Fastmail's calendar takes an app password beside the API token.
- Send Later on a JMAP server that can hold mail, such as Fastmail, leaves the message with the server, which sends it at its hour even with Penguin Mail closed. Such a message shows "On the server" in Send Later, and Cancel Send says when the server had already sent it, when another app canceled it, or when Penguin Mail could not find out and you should check Sent. Going back to an older Penguin Mail while a message waits on the server can send it twice.
- Make, turn off and delete Fastmail masked addresses from Hide My Email, and write from a new one with the shield button on the composer's From row. A reply to mail sent to a masked address comes from that address, and the assistant makes masked addresses on such an account.
- Switch an IMAP account to JMAP from its menu when its server speaks both, keeping its reminders, flags, rules and drafts.
- Ask for a read receipt from the composer's More menu. It stays off unless you turn it on for a message.
- When a sender asks for a read receipt, the message offers to send one, and nothing goes until you choose. Set Read Receipts to Never ask in Preferences to stop the question. A receipt for mail you sent shows as one line that says who read it and when.
- See how full each account's space on its server is in Preferences › Sync, with a banner once it nears its limit. Gmail, and IMAP and JMAP servers that report a quota, say how full they are.

### Improved

- The assistant's question box wraps a long question and grows to six lines, so you can read all of it before you send it. Shift+Enter starts a new line, and you can write your next question while the assistant answers.
- Sending or saving a message with a large attachment no longer freezes the window, and holds the file in memory once rather than three times.
- A message that cannot be displayed offers View Source beside the notice, to read it as it arrived or save it as an .eml file.

### Fixed

- The tray icon with unread mail is as large as the other icons in the panel, where before the penguin was drawn small with a wide margin around it.
- Delete Forever on an IMAP account removes a message you had moved, such as one in the Trash, from the server too, where before it stayed there.
- A calendar event deleted right after a change to it stays deleted, on the calendar and on the server, instead of coming back.
- Rules on a server that runs Sieve follow a folder you rename. A rule whose folder is deleted turns off and says so in Rules, where before every later rule change failed.
- An automatic reply whose last day is the day the clocks go back answers until midnight, not an hour less.
- The tray's unread count matches the sidebar's for every account, including mail on an IMAP or JMAP server that has not reached this computer yet.
- When Penguin Mail starts in the tray with no window, the tray's unread count includes unread mail on the server older than what this computer keeps.
- Closing a message while its draft saves no longer leaves two drafts behind, and choosing Discard then leaves none.
- A read receipt you sent no longer comes back to offer itself again while the message redraws.

### Fixed

- A message no longer goes out twice when Penguin Mail stops while sending it; the next try finds it in Sent.
- Exporting mail over a file you already have keeps that file's permissions, and a shortcut (symlink) to it stays a shortcut. The command-line export can also write to standard output.
- On IMAP and POP3, a sent message whose copy the Sent folder would not take gets a second try, and you hear when it still has no copy there.
- Canceling a Send Later message at the moment it goes out says it had already gone, instead of also leaving a copy in Drafts.
- On an Outlook account keeping more than 20,000 messages on this computer, mail no longer disappears from the list when Outlook loses track of what changed; Penguin Mail downloads the mail again instead.
- A mail list left open while a new account downloads its mail for the first time keeps loading older mail as you scroll, instead of stopping at the first few messages.
- Copy buttons show that they copied: the button says "Copied" with a check mark for two seconds.
- A Send Later message on Outlook, Yahoo Mail, AOL Mail or Zoho Mail no longer goes out twice when the connection drops just as it is sent.
- On IMAP, mail another device marks as deleted leaves the list at the next check, and comes back if that device restores it. On Outlook, Check for Mail now refreshes every folder at once; until now folders other than the Inbox waited for their regular check, every five minutes while the window is open ([#35](https://github.com/c9dev/penguin-mail/issues/35)).

## 1.0.7 (2026-10-10)

### Fixed

- Reorder folders with mixed-case Inbox paths without renaming them, and reject moving a folder into its own descendants.
- Keep Inbox subfolders beside their parent when path casing differs, including with a custom folder order.
- Keep children under nested system folders when the server mixes Inbox and INBOX in their paths.
- Restart pending folder counts when mail changes so unopened folders get fresh unread counts.
- Show local unread counts while IMAP servers are answering, and keep completed folder counts if a request times out.
- Show nested folders under their own Inbox or other parent mailbox, including servers that mix Inbox and INBOX, and unread counts beside folders, including unopened IMAP folders.
- Discard pending translations after changing the AI language, even when changing back before the answer arrives.
- Proton Mail Bridge connections work with its local TLS certificate when you pin that certificate in Penguin Mail.
- Pictures embedded in IMAP messages appear in the message again.
- Check for Mail checks Sent and other IMAP folders at once, even if their regular check is not due yet.

### New

- Traditional Chinese (zh_TW, Taiwan) language support.
- Open the sponsor page from the main menu or About Penguin Mail.
- Choose a language for AI answers, summaries and translations without changing the interface language.
- Add sender addresses to IMAP and POP3 accounts, use optional + or . suffixes, and reply from the address a message was sent to.

## 1.0.6 (2026-10-09)

### New

- Install Penguin Mail from its signed Flatpak repository and get later releases with `flatpak update`.
- macOS releases include apps for Apple Silicon and Intel, with their GTK libraries and translations bundled.
- Pick the languages you read as they are, under Never Translate in
  Preferences or with Never Translate on a message's translation card,
  and their messages stop offering a translation.

### Improved

- Mailbox names and messages in the list use larger text on macOS.

### Fixed

- Earlier messages in IMAP conversations expand when clicked.
- IMAP search results open their conversation instead of showing zero messages.
- Inline pictures keep loading after every conversation window has been closed and reopened on Linux.
- Resizing a window on macOS keeps the message visible around cards drawn over it.
- macOS shows Penguin Mail's own menu, with Settings available through Command-comma.
- On macOS, Tab leaves a message, clearing Find cannot hang the page, and hidden unsubscribe pages block pictures.

## 1.0.5 (2026-10-08)

### Improved

- New-mail notifications offer Mark as Read, Delete and Reply out of the box, since GNOME shows only three buttons; Archive is still one switch away in Preferences.

## 1.0.4 (2026-10-08)

### Improved

- Penguin Mail now builds as a Flatpak on GNOME 51, ready for Flathub, and signs in to Google and Microsoft accounts inside it.

## 1.0.3 (2026-10-07)

### Fixed

- The assistant asks before it opens a web page, and shows you the whole
  address, with Claude as well as with a local model.
- The assistant never opens a page on your computer or your home network,
  whatever address it is given.
- The assistant asks before it changes a setting, your signature, or a
  Hide My Email address.
- Opening an OpenPGP or S/MIME message that expands to an enormous size
  shows "This message is too large to open" instead of using up memory.
- Unsubscribing by email shows the address, the subject and the message
  before sending, and sends only to that one address, as plain text.

## 1.0.2 (2026-10-07)

### Fixed

- The snap builds again, so the font, icon, tray icon and closing fixes
  from 1.0.1 reach snap users too.

## 1.0.1 (2026-10-07)

### Fixed

- The snap shows its text in your desktop's normal sans-serif font again,
  not in a fixed-width fallback, on desktops other than Ubuntu 26.04.
- Buttons and lists show their icons on desktops whose icon theme the
  snap or Flatpak cannot see, such as Cinnamon on Linux Mint or Pop!_OS.
- The tray shows the Penguin Mail icon on Cinnamon and other panels that
  cannot find the app's icon by name, instead of a blank circle.
- Closing the window before you add an account quits Penguin Mail, rather
  than leaving it running in the background with nothing to sync.
- In the snap, the notice about connecting your keyring goes away once
  you connect it and open the window again.

## 1.0.0 (2026-10-06)

### New

- Address suggestions show which account each contact comes from, and
  after you send a message you can save its new recipients to that
  account's contacts with one press.
- Import your OpenPGP keys and S/MIME certificates in Preferences, under
  Writing: choose Import beside either row and pick an .asc, .p12 or .pem
  file.
- Add a POP3 account for a provider that offers only POP3, or to keep an
  account's mail on this computer alone: choose Other, then Enter Server
  Settings, and pick POP3. Mail stays on the server unless you choose to
  remove it after downloading or after some days. A message the server
  will not hand over after three tries appears in the account's menu with
  the server's own words, and About names the file that holds mail kept
  only on this computer.
- Add Outlook.com, Hotmail and Microsoft 365 accounts: choose Microsoft in
  Add Account, or on the first page, and sign in on Microsoft's own page.
- Outlook accounts get their calendars, with repeating events, invitations
  and the calendar list, and their contacts, rules and automatic reply.
- Outlook accounts get a Tags button and Focused and Other tabs over the
  inbox.
- Fastmail, iCloud, Yahoo and other accounts added with a password get their
  calendars and contacts: Penguin Mail finds their CalDAV and CardDAV
  servers, and Preferences shows what it found and lets you type an address
  it missed.
- Rules for accounts added with a password: on the mail server where it runs
  them, with the automatic reply beside them, or on this computer while
  Penguin Mail is open where it does not. A rule change made while the server
  is not answering goes out once it does.
- Markdown you paste into a rich text message arrives formatted, with Paste
  as Plain Text on the notice that follows if you wanted the marks. Markdown
  you type shows a bar with a Format button that turns it into rich text.
- Edit a rule: click it in Rules, or press Enter on it, to change what it
  matches or does. Parts the form can't show, such as a forward set up in
  Gmail, stay as they were.
- Each label in the sidebar has a ⋯ button on hover with Rename, New Label
  Inside, Color, Move Up, Move Down and Delete, the same menu a right click
  opens.
- Drag a label in the sidebar to put it in the order you like, or drop it
  on another label to nest it there. Folder accounts work the same way.
- Events show their attached files, such as Google Drive documents, in the
  event popover and the editor. Click one to open it in the browser.
- Attach a file from this computer to an event with Attach File… in the
  editor. It uploads to your Google Drive with a progress bar you can
  cancel, large files included, and the event's guests can open it unless
  you untick sharing. A file attached while offline uploads when you are
  back online. Removing a file takes it off the event and leaves it in
  Drive.
- A file that cannot upload, for want of Drive access or because it moved,
  no longer holds up your other calendar changes. It shows "Waiting for
  access" or "File not found" in the editor, with Grant Access or Remove.
- A calendar file that is not an invitation, such as a train ticket or a
  booking, now shows an event card in the message with Add to Calendar.
  Pick the calendar, and for a file with several events, which of them to
  add. Adding the same file twice does not repeat the events, and the card
  then says "Added to" the calendar and offers Show in Calendar.
- Penguin Mail opens .ics files from Files. The file shows the same card in
  a small window, and says so when no Google account can use its calendar.
- A reply or a forward opens with the quoted message folded behind a
  "•••" button under your words, as in Gmail, and still sends with it.
  Click "•••" to read it, and in a reply to trim it, or × to send
  without it.
- The calendar has an Agenda view beside Day, Week and Month, on the A key.
  It lists the coming days in a centered column, with today at the top,
  earlier days above and more days loading as you scroll down. A narrow
  window still shows this list in place of Week and Month.
- Fold an account's calendars away by clicking its address in the
  calendar sidebar. The list stays folded the next time you open the app.
- Right-click a calendar, or use its "⋮" button, to hide it from the list
  and the grid, or to give it a color of your own. Hidden Calendars at the
  foot of the list brings one back.
- Make a calendar of your own with Add Calendar at the foot of the
  calendar list, and rename or delete one you own from its "⋮" menu. A
  color or a hidden calendar now changes in Google Calendar too, so your
  phone shows the same. Each change shows at once and reaches Google when
  you are next online.
- Subscribe to a calendar someone publishes by pasting its https or webcal
  address, or add public holidays from Holiday Calendars, Portugal first.
  Both stay read-only here and show on every device, and Unsubscribe in
  the calendar's "⋮" menu takes one off again.
- The Mail and Calendar switch shows how much unread mail waits while
  you are in the calendar, and how many invitations wait for your answer
  while you are in mail.
- The mini month marks the day the calendar shows and, in Week or Month,
  the days in view. Click a day there to go to it.
- Out of office shows as a striped block, focus time with a target and
  a birthday with a cake, and where you work each day (Home, Office or the
  building) sits under the day's heading instead of in the all-day row.
- On a work or school account, make an out-of-office or focus-time entry
  from the event editor's new Type row, and choose whether it declines new
  or existing meetings and what the message to the organizer says.

- The earlier messages quoted under a reply or forward fold away behind
  a small "•••" button, as in Gmail; click it to read them in place.
- An invitation's card shows the hours around the meeting from your
  calendar and says whether anything else is on then.
- Answer one occurrence of a repeating invitation: after Yes, Maybe or
  No in the calendar, choose This event only or All events. An answer
  given offline goes out once you are back online, even after a restart.
- Add a note to your answer, in the event popover or on the invitation
  in your mail. The organizer reads it next to your Yes, Maybe or No.
- Propose a New Time from the calendar's event popover, the same way as
  from the invitation in your mail.
- Remove an invitation from your calendar with Remove in its popover or
  the Delete key. The organizer sees that you declined, and nobody else
  gets mail about it. Edit in the same popover changes your own
  reminders, color and busy or free.
- Move an event to another of your calendars: pick it in the editor's
  Calendar row and save. A new event from a quick drag can go on any of
  your calendars too.
- Penguin Mail comes as a package for Arch Linux: download the
  `.pkg.tar.zst` from the releases page and install it with
  `sudo pacman -U`.
- A calendar beside the mail: switch to it at the top of the sidebar or
  with Alt+2 to see your Google calendars by day, week or month, or as
  a scrolling list on a narrow window. Answer an invitation from its
  event and search your events.
- Add a mail account from Fastmail, iCloud, Yahoo or any other provider
  with IMAP: choose Add Account, then Another Provider, and type your
  address and password. Penguin Mail finds the servers, says when the
  provider wants an app password, and offers gmail.com when you type
  gmial.com. Archiving on a server with no Archive folder makes one,
  and a message says so; opening a folder lists its mail right away.
  Folders that only hold other folders show in the sidebar with their
  folders under them; you cannot open them or drop mail on them.
- Calendar events remind you with a notification before they start, with
  Join for video calls and Snooze for five minutes. Preferences can turn
  them off.
- Make, move and delete calendar events: press New Event or N to add
  one, click an empty slot or day, drag across a day to sketch one out,
  drag a block to move or stretch it, or open an event and press the
  pencil or the trash icon. A short event keeps a readable card however
  briefly it runs.
  Deleting or dragging offers Undo, and changing or deleting one date of
  a repeating event asks which occurrences it covers first. Moving a
  repeating event to another weekday moves its other dates with it, and
  setting it to not repeat leaves only the one you changed. When Google
  turns down part of a change to several dates of a repeating event, the
  event goes back to how it was and a message says why. Double-click an
  invitation to change its reminders, color and busy status.
- The assistant can tell you which calendars you have and put an event
  on the one you name, such as "the Family calendar".
- The calendar sidebar lists invitations you have not answered yet: open
  one to see it on the calendar, or open its mail when you still have
  it.
- Show in Calendar on an invitation opens the calendar on that day, with
  the event's details open. Its popover offers Open the invitation in
  Mail back to the message it arrived in.
- A Summarize button above a conversation asks the assistant for a
  summary, when the assistant is set up.
- The next event on your calendar shows at the foot of the mail sidebar
  from three hours before it starts; a click opens it in the calendar.
- An event's popover shows its notes under the place, as readable text
  with clickable links, and a repeating event says when, such as
  "Weekly on Wednesday". Its guest list shows every guest's own answer
  and marks the organizer, with Show all past a few names.
- Preferences has a Week Starts On choice, next to Working Hours:
  Automatic follows your locale, or pick Monday or Sunday yourself.
- Refresh syncs your calendars now, from the calendar's menu, F5, or
  Ctrl+R.

### Improved
- The composer fits a window as narrow as a phone: its title and Send's word give way and the formatting buttons pack closer. Its formatting menu marks the paragraph style the cursor is in and names its Markdown items by what they do, and the Subject field no longer says "Subject" twice.
- An empty search, Remind Me or Drafts says what to do next, and "No Conversation Selected" reads at full strength like the empty list beside it.
- Preferences names spelling dictionaries by language, "English (Australia)" rather than "en_AU", with each account's address as its row's title, and an address chosen in a drop-down shows whole rather than cut short with room to spare.
- A message that names no font of its own reads in your desktop's interface font, the one the rest of the window uses, rather than Liberation Sans.
- A person without a photo has one avatar colour, picked from their address, in the list, the conversation and their contact card.
- In a window as narrow as a phone, the mail list's title shows whole: the unread line under it goes and New Message moves to a bar at the foot of the list.
- Dates read one way across the app: "Mon, 5 Oct" in Automatic Reply and Hide My Email, with the year when it is not this year, and "Monday, 5 October 2026 at 13:36" in a message's details and on an invitation, with the time in your desktop's clock.
- Schedule focus time or out of office from the New Event button's menu or the type switch in quick add, offered only on calendars that can keep them: Google Workspace has both, Outlook has out of office.
- The category chips over the inbox show each category's name and unread count, "Primary 2", wrapping onto a second or third line when one is too short, and fold to icons in a narrow window.
- Mail search shows results as you type: a moment after you stop, the mail on this computer shows first and the servers' results follow from three letters on. Enter still searches at once.
- The composer's header holds Attach Files, a More menu and Send. More has Templates, Preview, Sign and Encrypt, and a shield shows beside Attach Files while the message goes out signed or encrypted.
- Today's day, date and place over the calendar's days are dark enough to read on their tint in light.
- The mini month marks today with the only fill and the day you're viewing with a ring, and tints the week in view only in Week view.
- Section headings in the sidebar and the calendar's hour labels, week number, ALL-DAY, account names, days outside the month and agenda times are dark enough to read in light and dark.
- Conversations in the list light up under the pointer, as the sidebar's rows do.
- An event's bubble lists each guest once, calls you "You", marks guests who haven't answered with a clock, and shows a map pin beside the place.
- The Google tile shows Google's logo and the iCloud tile a cloud, in place of a colored letter.
- In the snap, when Penguin Mail cannot reach your keyring, the window and
  Add Account give the command that connects it, with a Copy button, in
  place of a keyring error. The snap's GnuPG now keeps its own keyring, so
  keys and certificates in `~/.gnupg` no longer appear there.

- The tray menu lists only the accounts with unread mail, and choosing one
  opens its inbox. With nothing unread it says "No unread mail" instead of
  listing every address.
- Add Account and the first window have a new look: pick your provider from
  a tile, see what it needs before you continue, and follow Google's
  sign-in, the server lookup and the first download on their own pages,
  with Cancel and Try Again where you need them.
- Penguin Mail now describes itself as mail and calendar for Linux, in
  the About window and in app stores.

- A new icon and logo.
- The page your browser shows after you sign in to Google says so with the
  Penguin Mail icon, in light or dark, and says how to try again if you
  didn't allow access.

- With an orange accent, buttons and pills that carry white text, such as
  Yes on an invitation and the chosen inbox category, are darker so the
  text reads clearly. Links and small accent text in mail follow the
  contrast the desktop sets for text.
- The calendar goes back as far as you look. Go to an older week, month
  or date, or scroll the Agenda up, and the events of that time load from
  Google once and stay on this computer. While they load, a small note says
  so, and offline it says older events can't load, instead of showing an
  empty week.
- Resize an event from its top edge as well as its bottom in Day and
  Week, or change its start with Ctrl+Shift+Up and Ctrl+Shift+Down.
- Drag an event to another day in Month. It keeps its time and length.
- Drag an all-day event to another day in Week, or stretch it from
  either end.
- Drop an event on the all-day row to make it all-day, or drag an
  all-day event into the hours to give it an hour at that time.
- Event reminders, the first day of the week and working hours now sit in
  the Calendar section of Preferences, on the Contacts & Calendar page.
- The Labels button in the reading pane has the same shape as the Flag
  button beside it, an icon and an arrow in one pill.
- An invitation's card now sits inside its message, under the sender and
  above the text, and scrolls with it.
- The mailboxes sit in their own rounded panel under Favorites,
  Mailboxes and Accounts, and the one you are in is tinted with your
  accent color.
- A plain-text message sits on the page, lined up with the sender's
  avatar, with no grey box around it. HTML mail keeps its white sheet.
- The inbox categories are chips: the one you are in shows its name on
  an accent pill, and the others show their unread count on the corner.
- The conversation you are reading is a tinted card in the list, and an
  invitation you have opened shows a calendar mark on its row.
- In Month, an event over several days draws as one bar across them, and
  a busy week gets more room than an empty one before it folds into "N
  more".
- Adding a Google account asks for every permission Penguin Mail uses
  in one visit to Google, and anything you leave unticked says why it
  is off, with Grant Access where you would use it. An account added
  earlier shows a bar above its mail that names what it lacks, until
  you go through Google's screen once more.
- The assistant and the invitation card read your Google calendars from
  this computer, so they answer without the network. A change the
  assistant makes waits there until Google takes it, even one to a
  single meeting of a repeating series, which leaves the others alone.
- An invitation no longer asks you to add the account to GNOME Online
  Accounts. When Penguin Mail lacks permission to read that calendar,
  the card offers Grant Access, so the event can show in Calendar.
- Moving an event, by dragging it, with Shift and an arrow key, or with
  a new time in the editor, asks first, and you can Cancel to leave it
  where it was. When the event has guests, the same question asks
  whether to send them an update; deleting one asks whether to send
  them a cancellation. A repeating event asks which dates it covers in
  that same question.
- Pressing Shift and an arrow key several times asks once, about the
  whole move. Changing the title, place, notes or guests of a meeting
  asks whether to tell the guests, and Keep Old Time in the editor's
  move question saves your other changes at the time the event had;
  Escape there throws the whole edit away.
- With Claude Opus 5 or newer, translating a message and reading an unsubscribe
  page take less time, because those quick jobs no longer think at length.
- The buttons above a conversation sit in rounded groups: replying,
  filing, moving and flagging.
- Undo Send sits at the foot of the sidebar with the seconds left. In a
  window too narrow for the sidebar it stays a toast.
- The message header is shorter: who sent it, who it went to, and
  Details for the rest.
- A sparkle button beside More opens the assistant from the reading
  pane, and the calendar's header carries the same button.
- The Day, Week and Month grids shade the hours and days outside your
  working hours, which you set in Preferences next to Event Reminders.
  The assistant's free-time tool now looks inside the same hours.
- The week starts on the day your locale expects, and every time the
  calendar shows follows your desktop's clock, 12-hour or 24-hour.
- The editor's Repeats menu offers "Monthly on the second Tuesday" or
  "the last Friday" worked out from the event's own date, and keeps
  showing such a rule from Google as that choice instead of a rule it
  cannot open. Moving the whole series a day still follows the right
  weekday.
- G opens a small date picker and jumps to the day you pick; Ctrl+Z
  undoes your last calendar change while its Undo toast is still up;
  and Shift with the Left or Right arrow moves the focused event a day
  earlier or later. The Keyboard Shortcuts window now lists every
  calendar key, including the ones that move or resize an event.
- The event popover names the event's own time zone beside the time
  when it differs from your desktop's, such as "09:00 New York".
- Offline, or when a calendar sync fails, the sidebar says so and when
  it last updated, instead of leaving you guessing.

### Fixed
- A repeating Outlook meeting made in a time zone such as Sofia or Detroit stays at its time after the clocks change.
- An Outlook meeting every other week on Sunday and Monday shows on the same weeks in Penguin Mail as in Outlook.
- Saving the automatic reply while a waiting rule goes out to a mail server with Sieve keeps both, where one of them could be lost.
- Archiving on a server that has no Archive folder yet no longer says it failed when the mail did move.
- When your mail server is too busy to move mail, the message names the folder as you spelled it.
- A rule you add while your mail server is not answering, on a server that runs only one set of rules, now waits and asks before replacing the rules you run there, instead of vanishing with an English error.
- Deleting an event on an Outlook calendar with many repeating meetings no longer costs a call to Microsoft for each of them on the next refresh, which could get the account slowed down.
- A day moved in an all-day repeating Outlook event made outside UTC, such as in Berlin, no longer shows on both days, and changing or deleting one day of such a series finds it.
- Add to Calendar on an Outlook account, for a file about a meeting already on your calendar, no longer drops its guests or turns a repeating meeting into one event, and says which calendar holds it.
- Editing an Outlook meeting keeps its formatted description, such as a Teams join link, when you leave the description alone, and keeps optional guests optional and booked rooms as rooms.
- New mail on an IMAP account whose connection keeps dropping while it waits for mail arrives within a minute, rather than up to a quarter of an hour late.
- Answering an invitation to one date of a repeating meeting that your calendar has not caught up with yet mails the answer for that date, instead of answering the nearest date your calendar holds.
- A rule on this computer that forwards mail no longer forwards its own forwards when they come back to the Inbox, which could repeat without end.
- Undo takes back what you did last, even after a rule on this computer has moved new mail since.
- Deleting one date of a repeating meeting on a CalDAV account mails nobody when you pick Don't send, and deleting one date you were invited to keeps the other dates you were invited to.
- Declining one date of a repeating meeting on a Fastmail or other CalDAV account declines only that date. It used to answer the whole series.
- An Outlook account with categories keeps syncing after Microsoft loses track of what changed, where it used to stop syncing for good.
- The arrow keys stop on a folder that holds only other folders, and Enter opens its menu, so you can rename, move or delete it from the keyboard.
- The arrow keys move through an account's or a label's menu in the mailbox list, where they used to jump back to the list after the first item.
- Showing a forwarded message in the composer, or the composer's Preview, no longer loads its remote images, and a link in it opens in your browser.
- A message that quotes an address or a name with "&" or "<" in it, such as "tom&jerry is not an email address", shows its words instead of an empty bar. The same goes for the Grant Access banner, a signature's first line in Preferences, and the addresses and names in Preferences and contact cards.
- After you untick every event of a calendar file, the next invitation you open has Add to Calendar ready, where it stayed greyed out.
- Hiding an Outlook calendar from the list keeps it hidden here without a message saying Outlook refused, since Outlook has no way to hide it on your other devices.
- Working Hours in Preferences keeps the end after the start, moving the other time when you pick one past it, and a working day can now end at midnight. A day set to end before it starts used to shade the whole calendar.
- The offer to save new recipients as contacts stays while the pointer is over it or a screen reader is on it, where it could vanish mid-read.
- In Add Account, going Back while the address is being looked up stops the lookup and turns Continue back on, and a password typed for one address no longer stays filled in for another.
- Saving a rule with nothing filled in says what is missing in your language, not in English.
- The event editor names an event's call by what it is, Google Meet, Microsoft Teams, Zoom or a video call, where it called every call Google Meet.
- After adding a work or school Microsoft account whose organization refused some permissions, the last page says so, where it told you that you had left boxes unticked on a page that has none.
- Opening a calendar file by a relative path from a terminal, such as `penguin-mail invite.ics`, works while Penguin Mail runs in the tray, and so does a file whose name is not UTF-8.
- The assistant's panel no longer runs off the right edge of a smaller
  window. The mailboxes fold away to make room for it, and in a window
  too narrow for both, the panel slides over the mail instead.
- The calendar's Day, Week and Month switch keeps its full width on a
  smaller screen. The week number, the year and the search button make
  way for it instead.
- Searching the calendar finds two new events you made before the server
  answered, instead of showing only one of them.
- A photo added to an Outlook contact after Penguin Mail first checked
  for one now shows up.
- A server that sends a message's flags and date apart from its headers no
  longer leaves the message unread and dated 1970.
- Add Account words a server's unreadable answer in your own language,
  where it showed an English sentence.
- Switching between the 12-hour and 24-hour clock in GNOME's settings changes the calendar's hours and event times at once.
- When Undo cannot take back a calendar move or delete, a message now says the change stays and why.
- After Show all in an event's details opens the full guest list, Escape still closes the details.
- Deleting a calendar, subscribing to one or adding holidays says it worked only once it has, and a holiday calendar that could not be added keeps its Add button.
- Deleting or making a calendar on an Outlook account no longer says Google Calendar.
- On an Outlook account, Add Calendar offers only New Calendar and a shared calendar's menu no longer offers Unsubscribe, since Outlook turns down subscriptions and holiday calendars.
- The event editor shows guests, calendars and attached files whose names hold an ampersand or angle brackets, such as "R&D Team" or "Q&A.pdf", where their rows used to come up blank.
- In a narrow window, Show in Calendar, a search result or a Waiting card opens the event's details over the calendar's list, where they used to point at the hidden month grid.
- In a narrow window, scrolling to the top of the calendar's list while it starts over no longer shows the same earlier days twice.
- In a narrow window, the calendar's list keeps the days you scrolled to and your place in it when a sync or your own change refreshes it, where it used to jump back to the first days.
- In Week and Day view, dragging an out-of-office day or another entry that runs midnight to midnight along the all-day row moves it to the day under the pointer, and it stays a timed entry.
- Turning All day off for an event in the editor shows its new 09:00 start, and the time you then pick is the time it saves at, in your own time zone.
- Changing a Google Calendar meeting you organize, even only its title, keeps optional guests optional and keeps a public event public.
- A POP3 server that accepts the connection and then never starts the encrypted session no longer stalls that account's mail checks until you restart Penguin Mail; the check gives up after 30 seconds.
- With the interface in Portuguese or German and a 12-hour clock, times show AM and PM, and the event editor's time choices work again.
- A repeating Outlook meeting with one date cancelled shows every other date in the calendar again, where it showed only the first.
- Answering an invitation on a Fastmail or other CalDAV account leaves the meeting's revision number to the organizer, so their calendar matches your answer to the meeting they sent.
- Adding a ticket or booking to a Fastmail or other CalDAV calendar no longer overwrites another event whose id happens to contain the new one's.
- Saving rules or the automatic reply on a Sieve server that stops answering after the save no longer leaves the dialog waiting.
- A rule that moves mail to the Trash, kept on a mail server whose account has no Trash folder, files the mail into a new Trash folder, or leaves it in the inbox, instead of deleting it for good.
- An automatic reply of more than one line on an IMAP account with Sieve keeps showing in Penguin Mail after you save it, and saving it again no longer leaves the server with two replies.
- In the snap, keys and certificates you import stay when you revert the snap to an earlier revision.
- An Outlook account with more than a hundred calendars, contact folders or rules shows all of them.
- An Outlook message no longer shows twice in the list when Penguin Mail fetched it in a batch after first seeing it in a sync.
- Show in Calendar opens the event's popover even when the calendar refreshes at that moment.
- The automatic reply dialog names the provider that answers for an IMAP
  account with Sieve, where it used to say Gmail.
- An invitation to one date of a repeating meeting on a Fastmail or other CalDAV account says how the series runs, such as "Every Tuesday, 6 left". On an Outlook account the same line no longer waits on Microsoft each time you open the message.
- When the assistant asks before adding an event with guests, it says the guests get an invitation, and no longer names Google on an Outlook or CalDAV account.
- The assistant mails an event's guests only when the calendar would: a change they would not notice, or one to your copy of someone else's meeting, goes out without mail, and its question says who hears of the change.
- An edit you make to an event while an earlier edit of it is still on its way to the server no longer disappears from the calendar, and Undo then shows what the server took.
- A new colour, reminder or busy setting on one date of your own repeating meeting no longer mails its guests.
- The conversation list is one Tab stop: Tab lands on the open conversation and the next Tab leaves the list, while the arrow keys, Home, End, Page Up and Page Down move between conversations. A screen reader reads each conversation the focus reaches.
- The assistant can change a contact on an Outlook or CardDAV account, even with that account's contacts off in Preferences, and it no longer calls an Outlook account's contacts or categories Gmail's.
- Changing an Outlook contact's company or phone keeps its name. Outlook used to rename the contact after its company.
- Attachments under a plain-text message start where its words start, rather than 52 pixels in.
- The Outbox in the sidebar shows a warning only while a message in it failed to send, and an outbox tray of its own otherwise.
- Dimmed text in light mode, such as the composer's From and Subject labels and the lines under each row in Preferences, is dark enough to read, and the composer's focused field label reads in both modes.
- Preferences reads "gpg and gpgsm, which hold your keys" with the verb in the plural, and the assistant's setup page names the same model servers as Preferences.
- Inserting a GIF or WebP picture into a message, or showing a contact photo in such a format, no longer holds up the window while it loads. The composer shows a placeholder until the picture is ready.
- Muting a conversation on an Outlook, IMAP or POP3 account keeps its later replies out of the Inbox: each goes to the Archive, read and without a notification, while Penguin Mail runs.
- Format and Format Markdown in the composer keep the pictures in your message where they were, and Undo and Redo keep them too.
- An account that cannot start syncing no longer stops the accounts after it, as when Penguin Mail restarts itself in the tray; it shows as retrying and starts once it can.
- Penguin Mail finds the calendars and contacts of Fastmail, GMX, WEB.DE, mail.com and Zoho accounts, and when it finds none, Preferences says whether the password was refused or the server did not answer.
- Undo in the composer brings words back with the styles they had, after Format and after typing over or deleting them, and Redo brings back the lists Format made.
- Undo in the composer takes out a picture you just inserted and brings back one you deleted, and Redo does the reverse.
- Format Markdown in the composer keeps the bold, italics, links and lists you had already made.
- Pictures in a message keep the words that describe them, which go out with the message for people who cannot see the picture. A picture inserted from a file starts with the file's name, and Describe Picture on its right-click menu changes the words.
- An invitation's buttons move onto a second line in a narrow reading pane, so the card no longer runs past the edge.
- A message's details can be selected and copied. Only the Details button, now with a chevron, opens and closes them, and a collapsed message opens from a click anywhere on it.
- In Month view, the clock on an event waiting to be sent no longer covers its time, and an unanswered invitation's dashed outline no longer cuts through its time.
- In Month view, an event with a short name such as Gym shows its time again.
- A label's menu offers Move Up or Move Down only when the label has somewhere to move.
- Yes no longer looks already chosen on an invitation you haven't answered. The three answers look alike until you pick one.
- An invitation in a message and the same event in the calendar give the same date, time and count of guests who said yes.
- The week number in the calendar header is the same in Week and Day view for every day of the week, whichever day your weeks start on.
- Two short events at the same time in Week or Day show their whole titles on two lines when the column has room, rather than "Sprint p…" and "Call wit…".
- The calendar's Agenda opens with today's heading at the top, rather than with the day's first event and no day above it.
- The calendar's view switch always shows the view on screen. When the header runs short it becomes one button, such as "Week", that lists Day, Week, Month and Agenda, and the week keeps all seven days in view.
- On a phone-width window the calendar keeps New Event, Search and the window buttons in its header, with Today and the arrows beside List and Day at the bottom, and agenda rows fit their card.
- A window too narrow for the mail list beside the conversation shows one at a time, with a back button, instead of cutting off the conversation's right side.
- On a phone-width window the mail list and the open conversation fit the screen again, with times, New Message and the window buttons in view.
- Double-clicking an event opens the editor without leaving the event's bubble open beside it.
- Show more in an event's bubble opens the rest of the notes instead of closing the bubble. Notes too long for the screen scroll inside it, and Escape still closes it afterwards.
- A click on empty time in the calendar while an event's bubble is open closes the bubble and nothing more, so it no longer opens a new event that your next click has to close.
- Answering an invitation in the calendar keeps the hours where you had scrolled them, rather than jumping back to midnight.
- An event's tooltip no longer covers the bubble you just opened from it.
- The time on a calendar event is darker in light mode and brighter in dark mode, so it reads clearly on every event colour.
- The year beside the month in the calendar header is easier to read in both light and dark mode.
- A reply's quoted message folds behind "•••" again, including replies Penguin Mail sent earlier with each quoted paragraph set apart.
- The calendar sidebar shows a newly listed calendar as soon as it arrives, even before any of its events do.
- The assistant's button in the mail and calendar headers is a plain button
  like its neighbours; only its sparkle turns orange while the panel is open.
- Switching the calendar between Day, Week and Month no longer jumps months
  back to an empty range. It stays on the day you were looking at.
- The calendar's header no longer flickers, with the search button
  appearing and disappearing, at some window widths.
- A message opened in a wide window is no longer cut short when you narrow
  the window: the whole text stays readable.
- Newsletters keep their own layout: a narrow table column no longer
  breaks a word one letter per line, and a message designed at a set
  width keeps it.
- The page title some mail carries no longer shows as a stray line above
  the message.
- Mail that sets its font and colors for the whole message, as GitHub's
  notifications do, shows in that font, as in Gmail. Small icons in a
  message's tables no longer vanish, and a count beside one sits level
  with it.
- A message with a wide space character, such as some bank and shop
  receipts, opens again instead of leaving the reading pane stuck.
- Events side by side in a narrow week lane stay inside their blocks. A
  title that does not fit ends in "…", and the time shortens to the
  start, or leaves, when the lane has no room for it.
- In dark mode, a reply with quoted text shows on the dark page instead of
  in a white box.
- Picking a contact from the suggestions in an event's Guests field adds
  the guest at once and empties the field, with a gap above it; the start
  and end times now stand as tall as the dates beside them.
- Calendar search keeps the events that matter even when a common word
  matches hundreds of past ones: upcoming events first, then the most
  recent past ones, instead of whichever rows happened to load first.
- Calendar search matches an event's notes as the text they show, not
  Google's HTML tags: a `<br>` no longer matches a search for "br", and
  a word a tag splits still matches.
- The assistant's calendar tools read an event's notes as the text they
  show, not Google's HTML tags.
- Calendar search results and the "N more" popover show each event's
  end time and calendar, not just when it starts.
- At 700 pixels wide, the calendar's Day, Week and Month switch no
  longer squeezes its labels into each other; Week gives way to Month
  until the window is wide enough for all three.
- The month view's "N more" popover lets a long event title use the
  room it has before cutting it short.
- An event's notes from Google Calendar show as readable text in the
  editor instead of HTML tags, and their links still work after you
  save.
- A Google event made outside Google Calendar shows at its real time
  and zone in the editor, not in UTC, and saving it keeps that zone.
- Dragging a weekday event to another day with All events keeps it on Monday to Friday, even after the series was split with This and following.
- A guest you add to an event gets Google's invitation, even when you
  pick them from the suggestions and press Save without pressing Enter.
- Archive, Junk, Trash, All Mail, smart mailboxes and searches show mail
  you delete, junk, archive or move as soon as you open them, and no
  longer bring back mail that left them.
- Marking a Gmail message as junk from the Trash moves it to Junk, and
  deleting one from Junk moves it to the Trash, instead of leaving it
  in neither.
- Moving or changing a second calendar event while the first one's Undo is still showing no longer closes Penguin Mail.
- The Flatpak keeps its Google sign-in, IMAP passwords and AI keys in
  its own encrypted store instead of the desktop's shared keyring, which
  it no longer opens for every app to read; sign in again once to move
  an existing account over.
- `penguin-mail --demo` removes its sample store when it closes, and clears what earlier demo runs left in the temporary folder, which often lives in memory.
- The message after Undo names the label, such as Receipts, where it
  showed a code such as Label_5.
- Archiving or moving a whole conversation on an IMAP account no longer
  pulls your own reply out of Sent, or an old message out of Trash.
- Archiving, deleting or moving a conversation on an IMAP account moves
  only its messages in the folder you are looking at. A message filed
  in another folder stays there.
- An account set up manually under a listed provider, such as Fastmail,
  shows that provider's name and rules instead of its bare domain.
- `penguin-mail --demo`'s sample invitation keeps its series ending on
  the same time of day it started; the clocks going back used to move
  it an hour earlier.
- Send Later, Remind Me and Follow Up stay listed in the sidebar when
  empty, so the rows below them no longer jump.
- Dragging across empty time on the calendar stays in the day and column
  where it started, instead of scrolling the grid and offering to create
  an event that ran off the end of the wrong day.
- Double-clicking a calendar event opens its editor, instead of leaving
  only its popover open.
- In light mode, message previews, dates, mailbox counts and the grey
  sender lines above each message are darker and easier to read.
- Tab moves through a conversation's messages and links with a ring on
  the one it reaches, then on out of the page, instead of stopping on
  something invisible where letter shortcuts no longer worked.
- The mailbox list is one Tab stop: the arrow keys move through it without
  opening each mailbox on the way, Enter or Space opens one, and the Menu
  key or Shift+F10 opens a row's menu.
- The card above an unsent or translated message lines up with the
  message under it, instead of running past it on both sides.

## 0.3.0 (2026-09-24)

### New

- A message forwarded as an attachment is listed as an .eml file named
  after its subject, which you can open or save, with its own files
  listed after it.

### Improved

- Pictures and files in a message under 2 MB open without a second
  download, since the message arrived with them inside.

## 0.2.2 (2026-09-24)

### New

- Penguin Mail speaks British English as well as American. Pick English
  (United Kingdom) under Language in Preferences, or leave it following a
  desktop set to British English.
- Penguin Mail remembers the lists you unsubscribed from. Mail that still
  arrives from one no longer offers Unsubscribe, and you can ask the
  assistant whether and when you left a list.

### Fixed

- The assistant stays closed when a narrowed window grows wide again,
  where it used to open by itself.
- Always Allow on a skill's command allows that one command. It used
  to let the skill run any command without asking, and Penguin Mail
  forgets any Always Allow saved that way.
- An S/MIME message whose certificate could not be checked for revocation
  is checked again when you open it next, so the card no longer says "could
  not check" until you restart.
- An account whose syncing crashes starts again after half a minute. If it
  crashes a second time, the sidebar marks the account instead of leaving
  it silent with no new mail.
- Invitations sent from Google Calendar show their card with Yes, No and
  Maybe again. Penguin Mail missed the invitation inside them and showed
  Google's own buttons, which open the browser.
- With the network gone, your accounts show Offline and wait for it,
  where they used to keep trying Gmail and failing. They check for mail as
  soon as the network returns.
- A screen reader reads out the items of every menu, such as Reply or
  Archive in a conversation's right-click menu. It used to announce each
  one as a menu item with no name.
- Unsubscribe finishes pages that ask why you are leaving. Penguin Mail
  ticks the box saying you no longer want the mail, and never one that
  reports the sender for spam or fraud.
- Unsubscribe no longer ticks a box such as "Send me all emails" on a
  preferences page. It ticks an "all" box only when the box says to
  unsubscribe.
- A page that answers Unsubscribe with the one word "Unsubscribed" now
  counts as done, where Penguin Mail said it could not tell.
- Open Page, after "Sent, but the page did not say it worked", opens the
  page the unsubscribe form led to, not the form you already sent.
- When a mailing list turns down an unsubscribe request, the message
  names the list's server, where it used to blame Gmail.
- The reason an unsubscribe page failed now appears in your language, not
  in English inside a Portuguese message.
- A list you leave by email hears from the address it writes to, not
  always the account's main one, and Penguin Mail says "Unsubscribed"
  only once the request has left. A request stuck in the Outbox says so.
- After the assistant unsubscribes you from a list, the open conversation
  stops offering Unsubscribe, as it does when you press the button
  yourself.
- Unsubscribe finds a button that shows only a picture, or a Submit button
  with no words on it, where it used to send you to the browser.
- An unsubscribe page that answers a moment after the press, without
  leaving the page, now counts as done instead of "did not say it worked".

## 0.2.0 (2026-09-23)

### Improved

- Adding a Gmail account opens Google's sign-in straight away. You no
  longer create a Google Cloud project first.
- Before installing an update, Penguin Mail checks that the release is
  signed with its own key, and refuses one that is unsigned or signed by
  anyone else.
- The Social and Forums category lists in 1 ms instead of 10 on an inbox of
  15,000 conversations, and unread counts for the inbox, its categories and
  VIPs take under a millisecond where they took 6 to 29.
- The sidebar works out every mailbox's count in 6 ms instead of 55.
- A conversation with many pictures opens faster and never stalls the
  window: pictures arrive several at a time, and the small pictures on
  attachment rows are made away from the window, where ten large photos
  used to hold it up for about a second and a half.
- A list with thousands of conversations selected keeps up: new mail,
  Escape and moving on after an action no longer look at every row
  against every selected one, which with 14,800 selected took 167 ms.
- A change to an account or a label counts unread mail once rather than
  twice, and a burst of changes rereads only the open conversations it
  touched.
- Penguin Mail keeps at most 48 MB of pictures from mail it has shown,
  where it could hold 430 MB before.
- The assistant on the Anthropic API costs less per question. Each request
  used to send its tools and instructions, about 12,000 tokens, at full
  price; now the API reads them and the chat so far from its cache.
- Delete Forever on a Trash full of conversations goes out as one request
  per thousand messages. Erasing 200 conversations used to make 400
  requests and use up Gmail's allowance for about a minute.
- Catching up after the computer was off for a week or more fetches only
  the mail that changed meanwhile, instead of every message again, so the
  account is ready sooner and leaves Gmail's allowance to you.
- Typing in a long quoted reply keeps up: each key used to restyle the
  whole message, several milliseconds on a reply of 5,000 lines, and now
  touches only the line you are on. The spell check that runs when you
  pause looks at the lines you changed rather than all of them, and
  saving or sending that reply reads it in about 13 ms instead of 280.
- A message with big attachments leaves the composer sooner: it is built
  once rather than twice, and Undo Send no longer copies every file it
  carries.
- Opening a signed conversation again shows its card at once, without
  fetching the message from Gmail or starting gpg, until your keyring
  changes.
- The window keeps responding while Save to Downloads or Save All writes
  a large file from an encrypted message or a preview.
- A conversation you read before opens in about 0.2 seconds where a
  thread of forty newsletters took 1.4: the page loads once instead of
  twice, and the messages you have not opened are no longer laid out.
- A message still loading when a conversation opens, the pictures on
  attachment rows, a decrypted message and a translation now appear in
  place, so you keep your place in a long conversation instead of landing
  back at the top.
- A conversation shows its text before the pictures inside its messages,
  which fill in as they arrive. Eight large pictures used to make a 3 MB
  conversation a 12 MB page for WebKit to read.
- Opening a long conversation no longer holds up the window while its mail
  is cleaned for display: forty newsletters took the window 50 ms, and that
  work now happens on another thread.
- S/MIME signed mail opens quickly even offline. Penguin Mail waits at most
  ten seconds for the certificate authority, and when it could not check
  whether the certificate was revoked, the card says so instead of showing
  green.

### Fixed

- Accented letters in mail an older version stored show correctly again:
  "devolução", not "devoluÃ§Ã£o".
- An S/MIME signature from a certificate its authority revoked shows in
  red and says the certificate was taken back, where it used to read as a
  certificate nobody vouched for.
- An OpenPGP signature from a key only partly trusted people vouched for
  no longer shows in green. The card says the key is not fully checked.
- Unsubscribing works on pages that ask "Are you sure?" after you press
  their button, and a page that says you were
  "successfully removed" now counts as done instead of opening in your
  browser.
- Scrolling down a long mailbox while mail arrives or leaves shows each
  conversation once. The next page could repeat a conversation or skip
  one.
- Penguin Mail and `penguin-mail-cli sync` take turns on your mail. The
  one you start second stops and says why, where both used to sync the
  same store at once.
- Signing an account in again fetches the addresses it can send from. An
  alias added in Gmail used to take up to a day to reach the From menu.
- Installed from the tarball into a folder with a space in its path,
  Penguin Mail starts from the app grid and at login, where the launcher
  used to run nothing.
- A Flag mailbox's count includes a starred conversation with one of its
  messages in the Trash, as the mailbox's list already did.
- In Send Later, the Outbox and Remind Me, the Delete button and its menu
  item say what they do there, Cancel Send, Delete from Outbox and Cancel
  Reminder, where they said Move to Trash.
- Dragging mail from Sent or Flagged onto a label keeps it open, since it
  stays in that list. Moving mail out of the label on screen, by dragging
  it to another label or to All Mail, opens the next conversation.
- Starting a search drops the rows selected before it, so the buttons act
  on the results, and the Outbox's own buttons switch off.
- A new account colour reaches every row in the list. The list could
  redraw before the colour had been read.
- Opening an attachment no longer leaves a copy behind for good. The copy
  only you can read goes when its preview closes, or the next time Penguin
  Mail starts, and a copy of a file from encrypted mail goes when the
  window closes.
- Opening a large photo no longer holds up the window while it loads.
- Reply on a new-mail notification answers that mail, and no longer the
  conversation you opened while it was still loading.
- The toast after moving mail to a label with an ampersand in its name,
  such as R&D, names the label again instead of showing nothing.
- Your preferences survive a damaged settings file. Penguin Mail used to
  start from the defaults and save over the file; it now keeps the old
  file beside the new one and tells you its name. A save also replaces
  the file in one step, so a crash in the middle cannot empty it.
- MCP servers the assistant started stop when Penguin Mail restarts
  itself to free memory or to install an update, where they used to keep
  running with nothing talking to them.
- The assistant reports sorting a sender into a category once their mail
  has moved, where it used to say so before anything happened, and it
  says when the rule for their future mail still needs a permission.
- A chat with the assistant keeps working after you press Stop, and after
  it reads one very long conversation. Either could leave every later
  question failing until you started a new chat.
- Undo puts back only what the action changed. Undoing Trash on an archived
  conversation leaves it archived instead of moving it to the inbox, and
  undoing Mark as Read leaves the messages you had already read as read.
- A message in the Outbox goes out once, even when you press Send Now while
  the outbox is already sending it, or the connection drops just after
  Gmail took it.
- Labels made, renamed, recoloured or deleted in Gmail on the web reach the
  sidebar within the hour, and at once when mail arrives carrying a new
  one. Before, the sidebar only learned of them when the account was
  added.
- Your contacts stay in the address book when Google stops part way
  through sending them again, instead of leaving it empty or half full.
- Moving a few conversations out of the Trash puts them back in the inbox
  at Gmail too, as moving ten or more already did.
- Quoting, forwarding or reopening HTML mail with a ">" inside a tag's
  attribute, such as a link's title, no longer spills the rest of that
  tag into the text, and paragraphs quote with a blank line between them.
- Choosing another From address swaps the signature and nothing else: the
  cursor stays where you were typing, and Undo still reaches what you
  wrote before.
- Clear Formatting takes the bullets and numbers off a list along with its
  styles, where it used to leave "•" and "1." behind as typed text.
- A signed message shows only what its signature covers. A part somebody
  added beside the signed one, or text written around a signed block, no
  longer appears under "Signed by".
- An S/MIME message encrypts only to certificates you trust. Opening a
  stranger's signed message used to store their certificate, and the next
  message to the address it named could go to them.
- "Signed by" turns green only when you trust the key and it belongs to
  the address the message is from. A key nobody vouched for, or one that
  names somebody else, now says so on the card.
- Replying to or forwarding a message that arrived encrypted starts with
  Encrypt on, and asks before the quoted words go out readable.
- Opening a signed OpenPGP message never fetches the signer's key from the
  network, even when gpg.conf asks for that, so the sender cannot learn
  when you read it.
- Every signed or encrypted message in a conversation opens, not only the
  newest, so an older encrypted reply no longer stays unreadable.
- What gpg and gpgsm say when they fail now shows in the language the
  window is in, on the card and in the composer.
- Pictures inside a message show when you open a conversation you read
  before. They used to appear only the first time.
- The Load Images bar no longer offers to load a picture the sender hid
  in a comment, which the message never shows.

## 0.1.7 (2026-09-23)

### New

- Penguin Mail comes as an rpm for Fedora, with a dnf repository of its
  own, so `sudo dnf upgrade` brings each new version.

### Improved

- A big inbox lists faster. Opening the inbox or one of its categories
  reads about a page of mail instead of sorting all of it first, which on
  an inbox of 15,000 conversations took the wait from 25 to 45 ms down to
  1 to 13 ms.
- Switching between All, Primary, Updates, Promotions and Social answers
  at once: the switcher takes its new shape on the next frame and only
  the category's name fades in, where it used to slide for a fifth of a
  second while every icon drifted sideways.
- Right-clicking a conversation in the list offers everything the
  conversation's More Actions menu does: reply, archive, trash, flag,
  labels, mute, remind, print and the sender's options.

### Fixed

- LinkedIn's mail, and any other mail that labels its text the same way,
  shows its message again instead of an empty box and two attachments
  called text-text-body.txt and text-html-body.html.
- Naming a label Important, Starred, Inbox or another name Gmail keeps for
  itself now says why it cannot be used, instead of failing with Gmail's
  "Invalid label name".
- When Gmail refuses something, the message shows Gmail's own words, not
  the whole reply it sent.
- Unsubscribing no longer sits on "Reading the page…" for ever when
  the page needs the AI model and the model is Claude Code.
- Right-clicking a conversation that was not selected yet opens its
  menu. Before, the menu closed as the conversation opened.
- The icons in the category switcher above the inbox sit in the middle
  of their highlight instead of leaving a gap on the right.
- Shift+F10 and the Menu key open a message's own menu. Before, they
  opened an empty Cut and Paste menu in the window's top corner.

## 0.1.6 (2026-09-22)

### Fixed

- A message the assistant writes puts your signature under the words,
  not above them, with a blank line before it.
- A message that sets no colours of its own is drawn in the window's
  colours instead of on a white sheet, which in a dark window meant a
  bright slab. Mail that picks its own colours, such as a newsletter,
  keeps its white page.

### Improved

- The composer's header has room for its title again: Sign and Encrypt
  sit behind one button that says what the message goes out as.
- A message in a conversation slides open and shut instead of appearing
  all at once, and mailbox rows, conversation rows and attachments fade
  under the pointer. Turning off animations in the desktop settings turns
  all of it off.

### New

- Unsubscribe fills in and sends a newsletter's own unsubscribe page,
  after you confirm what it will press. A page it cannot read still opens
  in your browser, and a newsletter that hides its way out in a link at
  the foot of the message now has an Unsubscribe button too.
- Right-click a message inside an open conversation for a menu that acts
  on that message alone: reply to it, archive it, trash it, mark it,
  flag it in a colour, label it, export it, or copy its sender's address.
  Archiving one message of five leaves the other four in the inbox, and
  Ctrl+Z takes it back. The Menu key and Shift+F10 open the same menu for
  the message you are on.
- Ask the assistant to unsubscribe you from several newsletters at once.
  It lists the ones you get first, and asks about all of them together.
- The assistant can send a message waiting in Send Later or the Outbox
  now, cancel it, give it a new time, or delete it from the Outbox.
- The assistant lists your reminders and can move or cancel one.
- The assistant can unmute mail, read your muted mail and smart
  mailboxes, and undo your last change, as Ctrl+Z does.
- The assistant can rename, recolour and delete labels, change and delete
  smart mailboxes, and save and delete templates. Before deleting a label
  it tells you how many conversations carry it.
- The assistant can add people to your Google contacts and change the ones
  there, after asking.
- The assistant can let a sender's remote images load, or stop them, and
  tell you whose images load now.
- The assistant can export conversations as an mbox file, or one message
  as an .eml file, to your Downloads folder or a place you name. It never
  replaces a file without saying so first.
- The assistant can forward a message, add a Bcc, attach files from your
  mail or from this computer, and sign or encrypt what it sends. It asks
  before it reads a file from this computer, and names the path.
- The assistant lists your drafts, and changes or deletes one when you
  ask, encrypted drafts included.

### Fixed

- Cancel Send keeps a message you scheduled while offline. It goes to
  Drafts, or, while Gmail is still out of reach, opens in a composer for
  you to save.

## 0.1.5 (2026-09-22)

### New

- Penguin Mail has an apt repository. Add it once, or install the .deb,
  and `sudo apt upgrade` brings each new version.
- An Archive mailbox lists the mail you took out of the inbox, across all
  accounts and under each one. Drag mail onto it to archive it.
- You can label mail from several accounts at once by picking a label name.
- An invitation to one meeting of a repeating series now says how the
  series runs, such as "Every Wednesday, 6 left", read from your Google
  Calendar.
- An encrypted message can carry a Bcc when it goes out with OpenPGP. The
  people in To and Cc cannot tell who got the blind copy. S/MIME cannot
  hide one, so the Encrypt button says why it stays off there.
- A message waiting in the Outbox or in Send Later opens in the reading
  pane, with why it has not gone or when it goes, and buttons to edit,
  send or delete it.

### Improved

- With several accounts open in the sidebar, each account's heading has
  space above it, so you can tell where one account ends.
- Menu or Shift+F10 opens the menu of the conversation in focus, so Export
  and the Outbox's Edit, Send Now and Delete work from the keyboard.
- The Outbox stays in the sidebar, so you can check it before a message
  gets stuck there.
- A new account finishes its first sync sooner: Penguin Mail fetches each
  conversation in one request instead of one request per message.
- A conversation with several results in a search, the Trash or Junk opens
  without waiting on Gmail again.
- Labelling mail by name asks before it creates the label in an account
  that lacks it. Say no, and only mail in accounts with the label gets it.
- A short message in another language, such as "Ok, obrigado!", now gets
  the offer to translate it, and so does a short reply from someone who
  wrote to you in that language earlier in the conversation.
- The composer's formatting bar is one Tab stop: the arrow keys move
  between its buttons, and a screen reader hears it as a toolbar.
- Ctrl+Shift+P inserts an image in the composer, and the Keyboard
  Shortcuts window lists it.
- You can reach any recipient in an address field from the keyboard: Left
  from the start of the field steps onto the addresses, and Delete removes
  the one you are on.

### Fixed

- Dates name the weekday and month in the language the app speaks, so a
  Portuguese window says "sex 11 set" instead of "Fri 11 Sep".
- The offer to translate a message no longer names the wrong language
  when it could be Portuguese or Spanish, or German or Dutch. When the
  words leave it close, it says the message is in another language.
- A conversation opened right after a sync shows its older replies too,
  not only the recent messages kept on this computer.
- Declining a rule the assistant proposed no longer leaves its new label
  behind in Gmail.
- Mail archived in Gmail no longer stays in Penguin Mail's inbox when the
  app missed the change. It now checks its inbox against Gmail's when it
  starts and every hour after.
- An action Gmail refuses part way, such as archiving a long conversation
  when the connection drops, leaves the messages Gmail did change as Gmail
  has them, and no longer undoes changes made in the browser meanwhile.
- In demo mode, a message you send now shows up in Sent and in its
  conversation.
- The inbox category switcher fits a narrow list without scrolling
  sideways: when the chosen category's name has no room, it shows icons
  alone.
- The assistant no longer loses its right edge in a window about 1000
  pixels wide, or in a narrow window with the app in Portuguese. In a
  window narrower than 1100 pixels it opens over the mail.
- An encrypted message you send without signing it stays readable in your
  Sent folder.
- A draft of an encrypted message no longer waits in Gmail as readable
  text. Penguin Mail saves it encrypted to your own key, and Edit opens it
  with its Bcc, its files and Encrypt on again.
- An encrypted message you undo the send of, or that comes back from the
  Outbox, reopens with Encrypt on. If a recipient's key has gone missing,
  Send asks before the message goes out readable.
- Edit on a draft brings back its Bcc, its files and the message it
  replies to, and so does a draft the assistant schedules with Send Later.
- Cancel Send no longer tells you to look in Drafts for a message you
  scheduled while offline. Gmail never had that one, and the toast now
  says it is gone.
- A message waiting in Send Later shows the day it goes, such as
  "Tomorrow at 08:00", instead of "Today" for any day to come.
- A waiting message opened in a window of its own has working Edit, Send
  Now, Delete and Cancel Send buttons, and they act on that message
  rather than on the row selected in the main window.
- A template's `{{date}}` comes out in the language the app speaks, so a
  Portuguese window writes "22 de setembro de 2026".
- A Send Later message due tomorrow or later in the week says so in the
  list, not only the hour it goes out.

## 0.1.4 (2026-09-22)

### Improved

- Penguin Mail masks email addresses in its log, so the system journal no
  longer holds the addresses of your accounts or the people you write to.
- Cancel Reminder and dragging the open conversation onto a mailbox open
  the next conversation, as Archive does.

### Fixed

- A conversation whose first messages you deleted shows in the inbox again
  when a reply arrives, as it does in Gmail.
- A conversation you clicked just before switching mailboxes or inbox
  categories no longer opens in the new one and gets marked read there.
- Marking a conversation read or unread shows in its own window, whether
  you did it there or in the main window.
- Delete Forever no longer closes a conversation you opened while Gmail was
  still deleting.
- The Keyboard Shortcuts window lists Ctrl+J, which shows or hides the
  assistant.
- A conversation in its own window decides whether Archive, Delete or Mute
  close it by the mailbox you opened it from, not the one the main window
  has moved on to.
- Ctrl+Z after dismissing a follow-up brings it back, rather than undoing
  what you did before, and it also takes back a dismissal the assistant made.
- "Always load images from" a sender works again, and so does removing a
  sender from that list in Preferences.
- New Message from the dock or the app menu starts from your default
  account and adds your signature.
- Conversations open in their own windows follow changes to the text size,
  VIPs and contact photos.
- An encrypted message shows its invitation and offers translation once
  it is decrypted.
- Allowing images, an invitation card and the unsubscribed note stay on the
  conversation they belong to when you open another one while they load.
  Clicking two conversations quickly no longer shows the first one.
- Opening another conversation while one is still loading no longer adds
  the first one's newest messages to it.
- Trash in a conversation open in its own window moves it to the Trash or
  deletes it forever depending on where that conversation was opened from,
  not on the mailbox the main window shows now.

## 0.1.3 (2026-09-21)

### New

- Preferences has a Contacts & Calendar page. Google contacts turn on and
  off for each account, and it shows which accounts GNOME Calendar can see,
  with a button to add the others.
- Translation can use a model of its own, such as a small local one while
  the assistant runs on Claude. Preferences calls the page AI now.
- The assistant shows what the model thought and each tool it ran, as
  rows under your question that open to show the details, with a line
  underneath saying what it is doing now: waiting, thinking, running a
  tool, waiting for your answer, or writing.
- The assistant can search the web and read pages. Claude uses Anthropic's
  own search; a local model can search with Brave Search or your own
  SearXNG server, chosen under Web Search on the AI page.
- The assistant can use your Google calendar: it lists what is on, finds
  free time, adds, moves and deletes events, and answers invitations,
  asking you before each change.
- The assistant can mute conversations, delete mail forever, send mail
  later, write from your templates, unsubscribe you from lists, read
  text, web page and PDF attachments, and look people up in your
  contacts.
- The assistant can use tools from MCP servers you add on the AI page, by
  a command or a URL. It asks before each call, and Always Allow stops the
  asking for a tool you trust.
- The assistant can follow skills: folders of instructions for one kind of
  task, from Penguin Mail's own skills folder or Claude Code's. Turn each
  one on under Skills on the AI page. A skill's scripts run in a sandbox
  with no access to your mail or home folder, after you allow each
  command, and reach the internet only if you allow it for that skill.

### Improved

- The thinking and tool rows under an answer use smaller, dimmer text and
  a smaller arrow, so they sit quietly beside the reply.
- Your mail, settings and cache folders can only be opened by your own
  user account, not by other people who use the same computer.

### Fixed

- Asking the assistant something scrolls the chat down to your question
  when the chat is already full. The chat glides down with the answer
  only while you are at the end, so reading an earlier answer keeps your
  place.
- Updates download even while GitHub's download links are failing, and a
  brief server error no longer stops an update.
- Rules open for an account that has none yet, instead of showing an
  error.
- Contacts load for every account, not only the first one.
- When the Google Cloud project has the People or Calendar API switched
  off, Penguin Mail says which one and opens the page that turns it on,
  instead of doing nothing. An invitation answer still reaches the
  organizer by email.
- The focus ring in a new message is a single thin line around the whole
  row, with room around the text.

## 0.1.2 (2026-09-21)

### New

- The About window has a Check for Updates button that shows its progress
  and installs the new version when one is out.
- The main menu has an entry for updates: check, install, or restart into
  the new version.

### Fixed

- The Install, Restart and Show Log buttons on the update banner work.

## 0.1.1 (2026-09-21)

The first public release.

### New

- Penguin Mail keeps itself up to date. Once a day it checks for a new
  version, and one click installs it.
- Install it from a `.deb`, or from a tarball or zip without admin rights.
- `penguin-mail --version` shows which version you have.

### Fixed

- The tray icon no longer disappears after the app has sat in the
  background for a while.
- After you install a new version, the app switches to it on its own
  instead of running the old one until you quit it.

### Already in Penguin Mail

- Every Gmail account in one inbox, kept in sync from the tray.
- Encrypted and signed mail with OpenPGP and S/MIME.
- Undo Send, Send Later, and an outbox that tries again when you are back
  online.
- Flags in seven colors, VIPs, smart mailboxes, reminders and follow-ups.
- Gmail rules, automatic replies and Hide My Email addresses.
- An optional assistant that runs on a model on your own computer, or on
  Claude.
- English and European Portuguese.
