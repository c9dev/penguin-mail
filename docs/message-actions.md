# Message actions

A message action hands a message to a program of your own: a script that
files it in a ticket system, sends it to a spam report address, saves it
to a document archive, or turns it into a task. Penguin Mail runs the
program, waits for it, and says in a toast how it went.

It works like a webhook on a web service, with a command line in place
of a URL. Each run delivers one message with a JSON payload, the
program's exit status says whether the delivery worked, and a test
delivery checks the setup before you use it.

## Adding one

Open **Preferences > Reading > Message Actions** and press the add
button. Give the action a name, which is what the menus show, and a
command line:

```
file-message --queue support %f
```

The command line is split into words once, when you save it, the way a
shell would split it, with quotes and backslashes, but no shell runs it.
`%f` stands for the message's file, on its own or inside a word such as
`--file=%f`.
`NAME=value` words in front set variables for the program:

```
TICKETS_URL=https://tickets.example.com file-message %f
```

The switch on an action's row takes it out of the menus without removing
it.

On a Mac the program is also looked for in the folders of Homebrew and
MacPorts, which an app started from the Finder does not see by itself.

## Testing one

Press **Send Test Message** in the action's dialog to run the command
as typed, saved or not, on the newest message of the open conversation.
Below the button the dialog shows what the program answered and what its
reply asked for, but nothing it asks for is done, so a test never
labels, flags or archives anything.

## Running one from a menu

Right-click a message in an open conversation, or press the Menu key,
and pick the action below the message's own items. The More menu (the
Message menu on a Mac), and the menu of a row in the list, list the actions
too. From there an
action runs once for each selected conversation, or for the open one
when nothing is selected, and a conversation hands over its newest
message that is not an unsent draft. A loose message, opened from an
`.eml` file, has no actions.

For a selection, the program runs for one message after another, never
in the window's way. A run that takes longer than two minutes is
stopped, together with any program it started, and so is one that still
runs when you close the window.

## What the program gets

The message itself, as the bytes the server holds, headers and all, in
an `.eml` file that only you can read, in a folder only you can open. The
file is taken away again when the program ends. One that a crash left
behind goes the next time Penguin Mail starts.

An encrypted message is handed over as it arrived, still encrypted, even
when Penguin Mail can show it to you. The program needs a key of its own
to read it.

Its headers come as variables, so a short script need not read MIME:

| Variable | Holds |
| --- | --- |
| `PENGUIN_MAIL_EVENT` | What started the run: `menu`, or `test` for Send Test Message |
| `PENGUIN_MAIL_FILE` | The path of the `.eml` file, the same as `%f` |
| `PENGUIN_MAIL_MESSAGE_ID` | The `Message-ID` header, or empty |
| `PENGUIN_MAIL_FROM` | The sender, as `Name <address>` |
| `PENGUIN_MAIL_TO` | The recipients, separated by `, ` |
| `PENGUIN_MAIL_CC` | The copied recipients, separated by `, ` |
| `PENGUIN_MAIL_SUBJECT` | The subject |
| `PENGUIN_MAIL_DATE` | When the message was sent, as RFC 3339 in UTC |
| `PENGUIN_MAIL_ACCOUNT` | The address of the account the message is in |
| `PENGUIN_MAIL_MAILBOX` | The mailbox it was picked from, as the window names it, or empty for Send Test Message |

A variable holds at most 16 KB. A longer one, such as the recipients of
a message sent to thousands of people, is cut after the last whole
recipient that fits, since the system would refuse to start the program
otherwise. The payload keeps the full value.

Standard input carries the same facts as one JSON object, the payload,
the way a webhook's body does. A program can read it instead of the
variables:

```json
{"version": 1, "event": "menu", "file": "/home/me/.cache/penguin-mail/message-actions/m-1.eml",
 "account": "me@example.com", "mailbox": "Inbox",
 "message": {"message_id": "<kite@example.com>", "from": "Ana <ana@example.com>",
             "to": "me@example.com", "cc": "", "subject": "Kite plans",
             "date": "2026-11-14T22:13:20+00:00"}}
```

A program that does not read its input loses nothing.

## What the program answers

The exit status decides. A program that exits with 0 succeeded. Each
change it asks for shows its own toast with Undo, and a run that asks
for nothing and says nothing gets a toast saying it is done. Any other
status is a failure: the toast names the status and the last line the
program wrote to its standard error, and nothing else happens.

On success, the program may print a reply to its standard output: one
JSON object on one line, of up to 64 KB. Any other output is ignored and
noted in the log. A reply reads like this:

```json
{"version": 1, "toast": "Filed as case 4211", "label": "Filed", "flag": "green", "mark_read": true, "archive": true}
```

| Key | Does |
| --- | --- |
| `version` | The format of the reply. This is version 1. |
| `toast` | Words for the toast, shown as plain text and cut at 200 characters. |
| `label` | Adds the label with this name, on an account that has labels. A label that does not exist is skipped, and a toast names it. |
| `remove_label` | Takes the label with this name off the message. A label that does not exist is skipped, and a toast names it. |
| `flag` | Flags the message in `red`, `orange`, `yellow`, `green`, `blue`, `purple` or `gray`. `none` takes the flag off. |
| `mark_read` | `true` marks the message read, `false` unread. |
| `draft_reply` | Opens a reply to the sender with this text (Markdown) above the quote. You read it, change it and send it. Penguin Mail never sends it for you. |
| `junk` | `true` moves the message to Junk, `false` takes it back out. |
| `move` | Moves the message to the folder with this name. On an account with labels, it adds the label and takes the message out of the mailbox you picked it from. A folder that does not exist is skipped, and a toast names it. |
| `remind` | Archives the conversation and brings it back to the inbox at this time, such as `2030-05-17T09:00` in local time or with an offset. A time in the past is skipped. |
| `archive` | `true` archives the message. |

A label or folder inside another is named by its full path, such as
`Work/Cases`, not by the last part the sidebar shows. Case does not
matter.

Every key is optional. The changes apply to what the action ran on: the
conversation, or from a message's own menu that one message. Each is
made the way the matching button makes it, so Undo takes it back. Mail
goes to one place: `junk` wins over `move`, `move` over `remind`, and
`remind` over `archive`. A draft opens only when the action ran on one
conversation or message, not on a selection, and its recipients come
from the message, never from the program. A key Penguin Mail does not
know, or a value of the wrong kind, is left out and noted in the log. A
reply never runs anything and never reaches past what the action ran on.

A script that files a message and labels it:

```sh
#!/bin/sh
set -e
case=$(curl -fsS --data-binary @"$1" https://tickets.example.com/api/import)
printf '{"version": 1, "toast": "Filed as case %s", "label": "Filed"}\n' "$case"
```

A script that lets an AI agent write the first draft of an answer, with
no tools to do anything else:

```sh
#!/bin/sh
set -e
claude -p --tools "" "Write a short, friendly answer to this email. Print only its text." < "$1" |
  jq -Rsc '{version: 1, toast: "Draft is ready", draft_reply: .}'
```

## Safety

Only you add actions, in Preferences. Nothing in a message, and nothing
the assistant or another AI app does, can add one, change one or run
one. No part of a message ever becomes a word of the command line: the
subject, the sender and the rest reach the program only as variables, in
the payload and as the file's contents, and no shell reads them.

## Flatpak and Snap

Message actions are off in the Flatpak and in the Snap. Their sandbox
keeps Penguin Mail from starting the programs on your computer, and
Preferences says so in place of the list.
