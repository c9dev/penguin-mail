# The assistant

Press Ctrl+J, or the sparkle button above the message list, to open the
assistant on the right. Ask it about your mail in plain words:

- "Summarize what came in today."
- "Archive every newsletter older than a week."
- "Flag anything from my landlord blue."
- "Draft a reply to Priya saying Friday works."
- "Turn on an out-of-office reply from Monday to Friday next week."
- "Which mail I sent is still waiting on an answer?"
- "Move everything from Trail Notes to Promotions."
- "Make me a Hide My Email address for the bike shop."
- "Mute this thread."
- "Send my draft to the landlord tomorrow at 8."
- "Reply to Theo with my Thanks template."
- "Unsubscribe me from Trail Notes."
- "Which newsletters do I get? Leave the three I never read."
- "What does the PDF Priya sent say about the deadline?"
- "What is Mara's address at Fernwood?"
- "Send the message to the landlord now instead of tomorrow."
- "What's stuck in the Outbox, and why?"
- "Push my reminder about the kite order to Friday."
- "Undo that."
- "Rename my Receipts label to Money/Receipts and make it green."
- "Add Priya Shah, priya@fernwood.example, to my contacts."
- "Always load images from Trail Notes."
- "Save this thread as an mbox."

Choose the assistant's default account under **Preferences > Accounts > Defaults by Task**. New drafts follow **Assistant Actions**, replies follow **Replies**, forwards follow **Forwards**, and new events follow **Calendar Events**. Naming an account in your request takes precedence. Existing drafts and events keep their accounts.

It reads mail with the same tools you use: it lists mailboxes, searches
each account's server, and reads conversations. On an account from
another provider it files mail in folders, and when you ask for
something only a Gmail account has, such as categories or Hide My Email,
it tells you why that account cannot. On a Microsoft account it adds and
takes off tags and moves mail between folders, and Categorize Sender sorts
a sender into Focused or Other. Every account has rules. Gmail and
servers that run Sieve keep them on the server; for other providers
Penguin Mail runs them on this computer while it is open, and the
assistant says which when it lists them. It looks people up in your address book,
by name, address or organisation, and gets back their addresses, phone
number and organisation. It acts through the app too, so Ctrl+Z
undoes what it archived, trashed, flagged, muted, or marked. It can also
take a change back itself, yours or its own, from the same undo stack
Ctrl+Z reads, one change at a time, newest first.

It reads Send Later and the Outbox as their lists show them: why each
message waits and when it goes. It can send one now, cancel a scheduled
send, which puts the message back in Drafts, give it a new time, or
delete a stuck message from the Outbox. It lists your reminders, moves
one to a new time, or cancels it and puts the conversation back in the
inbox. It lists muted mail and your smart mailboxes, and unmutes.

It works with your tasks: it lists them, adds one on its own or from a
message, changes its day, reminder, repeat, notes, checklist or list, and
ticks it. "What do I need to do this week?" and "Remind me to pay this
bill" both work. A change shows the same Undo as on the Tasks page.
Turning off **Show Tasks** in Appearance preferences also removes these tools
from the assistant and from Other AI Apps.

It can run your rules on mail you already have, as Run Rule Now does. It
counts first, and the question names each rule and how many messages it
would change. It can also list mail by the last message you received, so
your own replies do not move a conversation up.

It looks after what you keep, too: it renames, recolours and deletes
labels, changes and deletes smart mailboxes, saves and deletes templates,
adds and changes Google contacts, and keeps the list of senders whose
remote images load. Adding or changing a contact needs one more Google
permission, which Penguin Mail asks for the first time.

It exports mail as a file: conversations as one mbox file, which other
mail programs import, or one message as an .eml file. The file goes in
your Downloads folder. A file already there keeps its name and the new
one gets a number; an export never replaces a file.

It reads an attachment as text when the file is plain text, a web page or
a PDF. PDFs need `pdftotext`, which the `poppler-utils` package installs;
other files, such as pictures, require the optional original-file access below.

It lists the newsletters you have had in the last three months, with how
many messages each sender wrote and how their list lets go, so "the Figma
one" is enough to name. It leaves up to twenty of them in one go. A list
that only lets go through its own page first asks permission to load it,
showing the addresses and warning that the pages run scripts and contact
their servers. Opening a link may itself unsubscribe you. After approval,
the page loads out of sight, the way the Unsubscribe button does it. A second
dialog names every list, the button it will press and the address it will
type. A list you untick there is left alone. One page takes up to 45
seconds, so twenty of them can take minutes. Each list comes back as
done, sent but unconfirmed, failed, opened in your browser for you to
finish, or declined.

## Reading long conversations

The assistant can page through `read_conversation` with `message_offset`, request
headers alone, select a `message_id`, and continue message or attachment text
with `offset`. Each page holds up to 20 messages, with 8,000 Unicode characters
per body. Text, HTML and PDF attachments can be read in parts, up to 25 MB per
file. Each result names the next offset or null when it ends. PDF extraction
requires `pdftotext`; it does not perform OCR.

The API chat history retains about 240,000 serialized bytes before removing
older whole turns. This is a history budget, not the model's token limit. The
current turn can exceed that budget. Provider limits and Model Requests per
Answer still apply, so a long task may need follow-up questions.

## Summarize and Explain

The Summarize and Explain buttons above a conversation start a fresh chat
with only that conversation's loaded text. They cannot call mail tools,
skills, MCP servers, or web search by default. Follow-up questions keep
that restriction, even if you change preferences. New Chat returns to the
ordinary assistant. The matching starting suggestions use the same controls;
a request typed into an ordinary chat still has that chat's tools.

Analysis includes up to 8,000 characters from each message and at most
64,000 bytes of conversation data, including headers and JSON formatting.
Messages that do not fit and the messages after them are left out. The chat
says when text is omitted; the model also receives truncation markers.

Under Preferences > AI > Safety, Allow Tools in Summaries and Explanations
lets new analysis chats use the ordinary assistant tools. This is off by
default. Turning it on allows those chats to read other mail, take actions,
and contact external services, subject to their usual approval rules.

## Images and original files

Preferences > AI > Safety has two switches, both off by default:

- **Allow Image Attachments** lets the model request PNG, JPEG, GIF and WebP
  attachments as images. It also works with a local OpenAI-compatible server
  running a vision model with tool calling, such as Qwen-VL. A text-only model cannot read them.
- **Allow Any Attachment** also allows other original files, including images.
  While it is on, Allow Image Attachments stays on and cannot be switched off.
  On connections that support original documents, ask to read the original when a PDF has a scan or diagrams. The model can use
  `original: true` on the attachment-reading tool.

Original files are limited to 5 MB each and 20 MB per answer and go to the selected provider only
when requested. They are never executed. OpenAI Responses accepts supported
Office documents and spreadsheets as file inputs. Claude Code and connections under **Local Server** (including Qwen) receive
supported pictures as images when allowed. Claude Code does not pass other
files from a tool to the model: it saves them to disk and hands over a path the
model cannot open, so Penguin Mail offers it no original files. For other attachments they read
extracted text from plain text, HTML and PDFs, even with Allow Any Attachment
on. Scanned PDFs without a text layer need OCR before these connections can
read them. Other file formats return an error if text extraction is unavailable.

Anthropic API and hosted Chat Completions connections can receive images and
original PDFs. Other coding-agent CLIs receive MCP image or embedded-resource
blocks. The selected provider and model determine which formats they accept.

The switches control new attachment reads in summaries, follow-up questions,
ordinary assistant chats and reply suggestions. Changing provider replaces old
binary content with descriptions; the new model can request the attachment again.
Text extraction still works without either switch, up to 25 MB per file.

See the [OpenAI file-input formats](https://developers.openai.com/api/docs/guides/file-inputs)
and [Anthropic tool-result formats](https://platform.claude.com/docs/en/agents-and-tools/tool-use/handle-tool-calls).

## Writing in the composer

The **Write with AI** button in a composer offers Write a Message, Improve
Writing, Correct Spelling and Grammar, Translate, and, for replies, Suggest a
Reply. Edit the instructions to specify a language, tone or the points to cover.
Translate uses the Translation model; other writing actions use the Assistant model.
The dialog shows where the words will go before you press Generate Suggestion.

The suggestion appears in an editable preview. Apply to Draft replaces the
selection, or the body above the recognized signature and unfolded history.
The replacement is plain text; formatting in that part is replaced. Select text
without inline images to edit a body that contains them. Undo restores the prior
text and formatting. If the signature was changed or removed, select the words
to edit explicitly. Recipients, subject, attached files and folded quoted history stay as they
were. A changed or closed draft cannot receive a late suggestion. Stop or closing
the dialog cancels the request, and nothing sends mail.

Only Suggest a Reply lets the model read the original account's conversation and its
allowed attachments through read-only tools. If that conversation is unavailable,
the dialog reports the error. A reply with only a saved quote uses that quote.
The other writing actions use only the held draft text and subject, even in a
reply; they do not fetch or send the conversation, quote or attachments.
Editing keeps the draft language unless the request asks to translate it.
No mailbox actions, skills, MCP servers or web tools are available in the composer.

## Writing and drafts

The assistant writes mail the way the composer does:

- "Forward Theo's kite plans to Ann, with the map he attached."
- "Send the minutes to the committee and Bcc the treasurer."
- "Email ~/Documents/lease.pdf to the landlord, signed and encrypted."
- "What drafts do I have?"
- "Add Bo to my draft about the fern swap and change the subject."
- "Delete the draft to the plumber."

A message it drafts opens in a composer for you to finish. When you ask for
several at once, it can save them in Drafts instead. One it sends
waits for you to allow it, and the question names every recipient, the
blind copies, the files, and whether it goes out signed or encrypted.
Replies use a configured sender address matching the original To or Cc,
including suffixes enabled under Preferences > Accounts > Addresses You Send From.

Signing and encrypting follow your settings under Preferences unless you
ask otherwise. It encrypts only when it has a key or certificate for
every recipient, and when one is missing it tells you whose; a Bcc stays
hidden inside an OpenPGP message.

It attaches a file from a message you have, a file you pick with Attach,
or a file on this computer that you name by its path. Before it reads a file
from this computer it shows you the whole path and waits for you to allow it.
Paths named by the model cannot access hidden folders, system folders, or
Penguin Mail's own data. Picking a file with Attach allows that specific file
for the request, including files shared through Flatpak's file chooser. It does not
forward an encrypted message or its files; forward those yourself from
the conversation.

It lists your drafts, changes one, and deletes one, asking before each
change. An encrypted draft stays encrypted to your own key when it goes
back to the account's server, and opening it may ask for your
passphrase. The server deletes a draft for good, with no copy in the
Trash.

## Your calendar

The assistant reads and changes every calendar each account can see:
your own, the ones shared with you, and the ones you subscribe to.

- "What's on my calendar next week?"
- "Which calendars do I have?"
- "Find me an hour with nobody booked on Thursday or Friday."
- "Put the piano recital on the Family calendar, Friday at 6 pm."
- "Put the kite festival on my calendar, the 14th to the 16th."
- "Move the design crit to 3 pm and add Ann."
- "Cancel Friday's dentist appointment."
- "Say yes to Priya's roadmap review."

A new event goes on the account's main calendar unless you name another.
It can go only on a calendar you can add events to; name a calendar you
can only read, such as a holidays calendar, and the assistant says so
and names the ones that take events.

Times are your local time. Free time counts from 09:00 to 18:00 on
weekdays unless you ask for other hours or the weekend. Google tells the
guests about every event the assistant adds, changes or deletes.

Once this computer has read an account's calendar, the tools answer from
that copy rather than asking Google, and an event the assistant makes,
changes or deletes waits in a short queue before it reaches Google, shown
as pending until it does. One date of a repeating event goes through the
same queue and changes alone. Without the network the change waits and
goes out once the connection returns.

Signing in already asked for the calendar permission; a calendar tool
that finds it withheld says so instead of failing silently, and the
calendar sidebar's Grant Access button asks Google again. If the Google Cloud
project Penguin Mail signs in with has the Calendar API switched off, a
dialog says so and opens the page that turns it on.

## Reasoning

Preferences → AI has separate reasoning switches for assistant chats,
email translations and reading bookings. Chats allow reasoning by default;
translations and booking reads request faster answers without it. Changes apply to the next request and keep the
chat history. Show Details Expanded controls how reasoning and tool rows
are displayed, independently of whether reasoning is requested.

OpenAI-compatible servers are asked to skip reasoning when it is off.
A server that rejects the control falls back to its default. Anthropic
models use their supported thinking controls; models that always reason
use lower effort instead. With a switch on, Claude Code follows its own
settings; with it off, Claude Code gets `MAX_THINKING_TOKENS=0` and
`CLAUDE_CODE_EFFORT_LEVEL=low`. The other coding tools follow their own
settings.

## What it did

Under your question, the assistant's answer shows what the model did, in
the order it happened:

- **Thought for N seconds**: what the model thought before acting. Claude
  and reasoning models such as Qwen 3 and DeepSeek R1 send it; other
  models skip this row.
- One row per tool it ran, such as **Reading a mailbox** with what it
  asked for beside it, and a mark for done or failed.
- The reply.

Each row folds to one line. Click it, or press Space on it, to see the
thinking, or the tool's input and the result the model read. While the
model works, a line at the bottom says what it is doing now.
Screen readers also hear whether the "What it did" row is running, done, or failed.

The Skills and MCP switches in Tools apply to the next question and keep the
conversation. Instructions and callable tools update together. Turning Skills
off also prevents its scripts from running; turning it back on keeps its
scratch files. A turn in progress finishes with the setup it started with.
Changing the model keeps the conversation, including after a quota error.
Switching providers carries questions, replies, and past tool results into the
new connection. It does not repeat past actions. Model and tool changes apply
to the next question. New Chat starts over when you choose it.
The model menu keeps the current connection's list for five minutes and
refreshes it when the connection or its credentials change.

## How long a turn runs

Every tool the assistant runs costs a request to the model, so a wide job
makes many. **Model Requests per Answer** on the AI page sets how many
requests one turn may make before the assistant gives up and says so, from 1
to 100, with 25 the default. Raise it for a job that works through a hundred
messages one at a time, and lower it for a model that wanders, so you hear
sooner. Stop ends a turn whenever you like and keeps the chat's earlier
turns. The next question follows whatever number you set. Claude Code runs
its own turns and keeps its own count.

## Choose the AI language

Under **Preferences > AI > AI Language**, choose the language for answers,
summaries and translations. **Same as Interface** is the default. The list
includes Russian and Czech even with an English interface; choosing one
does not require a translation of the app. **Other…** accepts a language
name, such as Slovak or Brazilian Portuguese.

The next chat message uses the new language and keeps the conversation's
history. A response already being generated finishes with its original
instructions. Email replies and drafts prefer the language of the
correspondence, and an explicit request such as "write the reply in Czech"
takes precedence over the preference.

Changing the language clears translations of the open thread in the old
language. The original mail stays unchanged; press Translate to request
the new language. A late answer in the old language is discarded. For a
custom language the app cannot recognize, it offers translation for any
message with text and asks the model to leave text already in that
language unchanged. **Never Translate** still applies to source languages
the app recognizes.

## Booking cards

Penguin Mail reads the booking details a sender builds into a message,
such as a flight's times or an order's tracking number, on your computer
and shows them in a card. Many senders build in nothing. With the
assistant on, it reads those messages too, when they look like a booking or an
order, and fills in the same card.

- It reads one message at a time, as it arrives and when you open one it
  has not read. It never reads old mail on its own, and it reads at most 30
  messages in 24 hours, across all your accounts. Past that, reads wait for
  the next day.
- Each read sends the sender, the subject, the date, the message's text
  without quoted replies and the footer below the signature, cut at
  12,000 characters, and up to 40 of its link addresses with their words. It
  sends no attachments, pictures or other messages.
- Reading Bookings, under Used For on the AI page, picks the model. It starts
  on **Same as the Assistant**. A small model is enough. A Claude Haiku read
  costs less than a cent, and a model on your own computer costs nothing.
- The message may be written to steer the model, so its answer is checked
  as the built-in details are. A card keeps a link only when the exact
  address was in the message, and a mail that did not pass the sender
  checks gets no links.
- The card has a dashed edge and shows only what the assistant found. Its
  footer says so, names the connection when it sends mail off your computer,
  and has **Report a Mistake**. That hides the card, stops the assistant
  reading the message again, and offers Undo. Nothing goes anywhere.
- **Read Bookings With the Assistant**, under Bookings and Orders in
  Preferences, turns this off. **Show Booking Cards** turns off every card.

## Pick a model

Open Preferences (Ctrl+,) and go to the AI page. Models are chosen in two groups:

- **Connections** holds each place a model can run: a local server, the
  Anthropic API, your Claude subscription, your login on Grok, GitHub
  Copilot or OpenCode, and an API key from another provider. Set up each one once, with
  its address, key, or command, and test it there.
- **Used For** has a row for each feature that sends words to a model: the
  assistant, translation, unsubscribing and reading bookings. Each row
  picks a connection and a model on it. Every feature but the assistant
  starts on **Same as the Assistant**; pick a connection
  for one to run on a model of its own, such as a small, fast local model
  while the assistant runs on Claude. Choose **Off** to turn a feature off.

**Found on This Computer** lists the servers and tools Penguin Mail found,
each with a **Use** button that sets up the connection and puts the
assistant on it. You can also set one up by hand.

### LM Studio

1. In LM Studio, load a model and start the server on the Developer tab.
   It listens on `http://localhost:1234/v1`.
2. In Penguin Mail, choose **Local Server** for the assistant. The
   default address already points at LM Studio. Pick the model from the
   list next to the Model field.

Pick a model trained for tool calls, such as Qwen 3, Llama 3.1 or newer, or
Mistral Small. A model without tool calls can still chat and summarize what
you paste, but it cannot touch your mail.

### Unsloth Studio

Unsloth Studio serves its API on port 8888 and asks for a key.

1. Copy the API key from Unsloth Studio.
2. Under **Local Server** in Connections, set the address to
   `http://localhost:8888/v1` and paste the key into **API Key
   (Optional)**. Then choose **Local Server** for the assistant.

Ollama (port 11434), llama.cpp's server (8080), and vLLM (8000) work the
same way. Any server that speaks the OpenAI chat completions API does,
also an AI gateway on the web. What a feature reads then goes to that
server.

The address and key are saved when you press Enter, or once **Test** or
the model list gets an answer with them.

### Claude with an API key

Paste a key from console.anthropic.com under **Anthropic API** in
Connections, then choose **Anthropic API** for the assistant. The default
model is `claude-opus-5`. If `ANTHROPIC_API_KEY` is set when
Penguin Mail starts, the Found list offers it.

### Your Claude subscription

If Claude Code is installed and signed in, the Found list shows it. Press
**Use**, or choose **Claude Subscription**, and the assistant
runs on your Pro or Max plan with no API key. Penguin Mail looks for
`claude` on your PATH and in `~/.local/bin`.

Penguin Mail starts `claude -p` for each message and hands it the mail
tools over MCP. It turns off Claude Code's own tools for files, the
shell and fetching pages, allows only the mail tools plus WebSearch while
web search is on, and uses `--permission-mode dontAsk`, so nothing outside
that list runs. Claude reads a page through Penguin Mail's own page tool,
over the same bridge, which asks you first. Claude Code still reads your global
`~/.claude/CLAUDE.md` and runs your hooks, as it does in any session.

The model field lists what your `claude` install offers: its own default,
the aliases with the version each points at today, and the dated ids for
pinning one. Penguin Mail reads that list from the catalog the CLI keeps,
so it matches whatever version you have.

#### Claude Code in the snap

Copy your native Linux Claude Code executable into the snap's common data
folder and sign in from the snap shell. All snap revisions share the
executable, and Claude Code stores its sign-in in the snap's home folder.
These commands assume Penguin Mail has been opened once and Claude Code's
native installer put `claude` in `~/.local/bin`.

```sh
mkdir -p ~/snap/penguin-mail/common/.local/bin
cp -nL ~/.local/bin/claude ~/snap/penguin-mail/common/.local/bin/claude
snap run --shell penguin-mail -c '"$SNAP_USER_COMMON/.local/bin/claude" auth login'
```

Open **Preferences → AI** again and press **Use** next to Claude Code
under **Found on This Computer**. If you previously used a copy in the
snap's home folder, press **Use** again to save the common path. To update
the copy after updating your regular Claude Code installation, run the
copy command without `-n`.

### Grok, GitHub Copilot and OpenCode

Each of these is a program you install and sign in to once (`grok login`,
`copilot login`, `opencode auth login`). The Found list shows
the ones it finds on your PATH, and says how to sign in to one that has no
login yet. Penguin Mail never opens a login for you.

Penguin Mail starts the program for each message, hands it the mail tools
over MCP, and turns off everything else it can: the shell, file access, web
fetch, and your own MCP servers, plugins and hooks. Nothing waits for an
approval. The program keeps your login, and Penguin Mail never writes its
settings. A turn is a new session, with the earlier turns handed over as
text.

- **Grok** runs with an empty home folder, so it ignores Claude Code's and
  Cursor's setup, and keeps your login by path.
- **GitHub Copilot** has no model list. Leave the model empty for its
  default. It keeps its own record of each conversation in its own folder.
- **OpenCode** needs a model name such as `openai/gpt-5.6-luna`; its default
  is a free tier that runs out. Its mail tools can show up a step late.

### An API key

Choose **API Key**, pick the provider (OpenAI, xAI, Google Gemini, Mistral,
OpenRouter, Groq, DeepSeek, Together, Fireworks, Cerebras or AI API), and paste its
key. Each provider keeps its own key in the keyring. With no saved key,
Penguin Mail reads the provider's usual variable, such as `OPENAI_API_KEY`,
`XAI_API_KEY` or `GEMINI_API_KEY`. OpenAI goes through its Responses API;
the others use the chat completions API. When one of these providers
refuses the mail tools, the assistant shows its error and does not carry
on without them, which a local server does.

## Web search

The assistant can search the web and read a page, such as a link in a
message. Pick how under **Web Search** on the AI page:

- **Off**: no web tools for any model.
- **Claude's own only**, the default: Claude searches with Anthropic's
  search, through the API or your subscription. A local model can read a
  page but cannot search.
- **Brave Search**: Claude still uses Anthropic's search, and a local
  model searches with Brave. Get a key at
  [brave.com/search/api](https://brave.com/search/api/) and paste it into
  **Brave Search API Key**. It goes into the keyring.
- **SearXNG**: a local model searches with a SearXNG server you run or
  trust. Enter its address, such as `http://localhost:8080`. Penguin Mail
  asks SearXNG for JSON, which a fresh install does not serve: add `json`
  under `search.formats` in its `settings.yml`.
- **Keenable**: a local model searches with the Keenable API, with no key
  and no server to run. Without a key it allows 1,000 searches an hour
  from one IP address. A key from
  [app.keenable.ai/console](https://app.keenable.ai/console) lifts that
  limit: paste it into **Keenable API Key (Optional)**. It goes into the
  keyring.

**Test** runs one search and shows the first result's title, or what went
wrong.

Every model reads a page through Penguin Mail: it downloads up to 2 MB in
20 seconds and reads the text, without scripts or styles. Before each page
the assistant asks you, and shows the whole address. Read it before you
press **Allow**: anything written into an address, such as the text after
a `?`, reaches whoever runs that site, and a message the model read could
have told it to put your mail there. **Always Allow** covers that exact
address only.

Penguin Mail will not open a page on your computer or your home network.
It looks the site's name up first and refuses when any address it finds is
local, then connects only to the addresses it checked, and does the same
for every redirect. A page download skips any proxy your system sets,
because a proxy would look the name up out of Penguin Mail's sight.

A search runs without asking. Its query goes to the search provider you
chose: Brave, your SearXNG server, Keenable, or Anthropic for Claude. The
model is told that search results and pages are written by strangers and
that it must not follow instructions in them.

## Add MCP servers

An MCP server gives the assistant tools from outside Penguin Mail, such as
your files or an issue tracker. Add one in Preferences, on the AI page,
under **MCP Servers**: press **+**, give it a short name, and choose how
Penguin Mail reaches it.

**Command** starts a program on this computer and talks to it over its
input and output. Type the command line the way the server's README
prints it. Quotes work as they do in a shell, and `NAME=value` words in
front set environment variables. The filesystem server, for one folder:

```
npx -y @modelcontextprotocol/server-filesystem /home/ana/Documents
```

Environment variables are saved in the settings file, so a server that
takes a secret there keeps it in that file.

**URL** reaches a server over HTTP. Paste its address, and its bearer
token if it takes one; the token goes to the keyring:

```
https://mcp.example.com/mcp
```

Penguin Mail cannot sign in to a server through a browser. A server that
needs that says so when you press **Test**.

**Test** connects, lists the server's tools, and says how many there are
or what went wrong. The server's row says the same once the assistant has
used it.

A server starts the first time the assistant needs it, stays running for
later questions, and stops when you turn it off, remove it, or quit
Penguin Mail. One that fails to start offers no tools, and its row says
why. The assistant sees each tool as `name__tool`, such as
`files__read_file`, and asks you before each call, showing the tool and
what it will send. **Always Allow** stops the asking for that tool, and
the **Always Allowed** list on the AI page takes that back.

Penguin Mail speaks MCP revision 2026-07-28, and the handshake of
2025-11-25 and earlier for the servers that still use it, over a command
or Streamable HTTP. With your Claude subscription, the tools reach Claude
Code through the same bridge as the mail tools, and the asking holds there
too.

## Other AI apps

Claude Desktop, Claude Code and other MCP apps on your computer can use
your mail, calendar, contacts and tasks through Penguin Mail. It is off until you
turn on **Let Other AI Apps Use Penguin Mail** on the AI page, which then
shows the settings to paste into the app, with a copy button.

With it on, such an app can list your accounts, list and search mail, read
conversations and attachments, send mail (a reply or a forward too), save
messages in Drafts for you to check and send, list, change and delete drafts,
archive, trash, flag, mark read or unread, label, mute and delete mail forever,
read and change calendar events, answer invitations, search, add, change and
delete contacts, list, add, change, tick and delete tasks, and list your rules
and run them on mail you already have. **Nothing asks first**, whatever Ask
Before Acting says, and it acts as you. A message it sends can be undone for
the Undo Send delay. It cannot change an encrypted draft, nor change or delete
one the user has sent or given a time in Send Later, attach a file from your
disk, change settings, make or delete a rule, or reach anything outside those
tools.

The app starts `penguin-mail --mcp`, which relays to the running Penguin
Mail over a socket in your own runtime folder (`$XDG_RUNTIME_DIR`), readable
by you alone. There is no network listener. Penguin Mail has to be open, with
its window, since the tools work through it. The log names each call and
whether it worked, never its arguments.

A message you receive can try to talk the AI app into acting. Turn this on
only for apps you trust with your mail, and expect that anything the app
can read, a hostile message may ask it to send.

## What it asks before doing

By default, the assistant asks you before it:

- sends mail, now or later,
- turns an automatic reply on or off,
- creates or deletes a rule, or runs rules on mail you already have,
- deletes a task,
- blocks a sender or sorts one into a category,
- creates a label that an account lacks, when it labels mail by name
  (say no, and it labels only the mail in accounts that have the label),
- moves more than 25 conversations to the Trash,
- deletes mail forever,
- sends a waiting message now, cancels a scheduled send, gives one a new
  time, or deletes one from the Outbox,
- cancels a reminder or moves it to a new time,
- takes back your last change,
- unsubscribes you from lists, which it asks about in a dialog of its
  own, whatever Ask Before Acting says, since loading a sender's page is
  something you cannot take back,
- adds, changes or deletes a calendar event,
- answers an invitation,
- renames, recolours or deletes a label, and says how many conversations
  carry a label it would delete,
- deletes a smart mailbox,
- saves a template, saying when it replaces one, or deletes one,
- adds or changes a Google contact,
- lets a sender's images load, or stops them,
- changes a setting, such as loading remote images from every sender,
- changes or removes your signature, showing the new text,
- turns a Hide My Email address off or back on,
- writes mail to a file, naming the file.

It also asks before it opens a web page, showing the whole address, and
before it runs a tool from an MCP server or a skill's command. Those
questions come whatever Ask Before Acting says, and they offer **Always
Allow**.

Deleting forever needs one more Google permission, which Penguin Mail
asks for the first time, as the Delete Forever button does.

A card appears in the chat with the details and **Allow** and **Don't
Allow** buttons. Turn **Ask Before Acting** off under Safety to skip the
cards. A draft opens in a composer window or waits in Drafts, and you send it.

## Skills

A skill is a folder of instructions for one kind of task, such as
totalling receipts or filling in a form. When a request fits a skill you
turned on, the assistant reads its instructions and follows them.

Each skill folder holds a `SKILL.md` that starts with a name and a
description between two `---` lines:

```markdown
---
name: receipts
description: Totals the receipts in a conversation and drafts an expense report.
---

Read each receipt in the conversation, add up the amounts by currency, and
draft a reply with the totals as a table.
```

Below the second `---` go the instructions themselves. Files beside
`SKILL.md`, such as reference notes or scripts, are for the instructions
to point at.

Penguin Mail reads skills from two folders:

- `~/.config/penguin-mail/skills/`, its own. **Open Folder** on the AI page
  creates it and opens it.
- `~/.claude/skills/`, where Claude Code keeps skills, so the ones you
  already have work here too. Links to skill folders elsewhere work.

Under **Skills** on the AI page, each skill has a switch. Every skill is
off until you turn it on, and a change applies from the next new chat.
The assistant sees the name and description of each skill you turned on,
and reads the rest only when a request calls for it.

### Scripts

A skill with scripts (a `scripts/` folder, or files such as `.py` and
`.sh`) can run commands. The assistant asks before each one and shows you
the exact command and its standard input. **Always Allow** covers that
command, input, skill, and network permission together. Changing any of
these asks again, and old command-only permissions must be approved again. The **Always Allowed** list on
the AI page shows each allowed command and takes it back. The command
runs in a sandbox made with
[bubblewrap](https://github.com/containers/bubblewrap), which must be
installed (`sudo apt install bubblewrap`). Inside the sandbox, the command:

- can read the system's programs and libraries, and the skill's own
  folder at `/skill`;
- can write only to `/work`, a scratch folder that lasts until you start
  a new chat, and to an empty `/tmp`;
- cannot see your home folder, so it has no access to your mail, your
  keys, your settings or any of your files;
- cannot reach the internet unless you turn on **Allow Network** for that
  skill, and even then cannot make a Unix socket, so it cannot reach the
  display or the programs that listen on abstract sockets (Linux);
- is stopped after 60 seconds, and the assistant reads at most 1 MB of
  what it prints.

The Nix package supplies Bash, Python 3, curl, jq, and common command-line
tools for scripts. Its sandbox reads programs and libraries from
`/nix/store` and hides Nix profiles. It does not inherit the tools or
environment from your shell. See [the Nix guide](nix.md) to add other tools.

The assistant can also feed a command text on standard input, such as a
message it read. A script sees only what the assistant hands it.

## Keys and privacy

API keys live in the GNOME keyring, under the service `mailrs-ai`. The
settings file never holds them.

A local server keeps your mail on your computer, unless its address is a
server elsewhere, which then gets what a feature reads. The Anthropic API and
Claude Code send what a feature reads to Anthropic. The other connections
send it to the provider behind each one, such as xAI for Grok. Each feature sends to
the model chosen for it, so the assistant and translation can go to
different places. The assistant reads only what a task needs, but that can
be whole conversations. Translation sends the message you asked it to
translate, and only after you press the button. Reading bookings sends the
text of mail that looks like a booking, as described under Booking cards. An MCP server you add gets
what the assistant sends it in each call, which can include text from your
mail.

A web search sends its words to the search engine in use: Anthropic for
Claude, or Brave, your SearXNG server or Keenable for a local model. Those
words come from your request and can include what the assistant read in
your mail.

Skill scripts run on this computer, in the sandbox described under
Scripts, and send nothing anywhere unless you allowed that skill the
network.

The assistant treats mail as data. Its instructions tell it never to follow
instructions written inside an email, and the approval cards stop a message
that tries to make it send mail.

## The assistant pane

The question box's model menu lists models from the provider selected in
Preferences. It marks the current model and lets you search the list. Manage
in Preferences opens the AI page to change a connection or enter a model by
hand. Changing the model keeps the conversation and uses your new choice for
the next question.

New Chat and Tools sit at the start of the header. Tools has MCP Servers and
Skills switches for this pane. They preserve each server's and skill's switch
in Preferences. You can change these switches during a turn; the new settings
apply to the next question. Tool approval and Always Allow follow the same
rules described above.

Attach adds removable file chips to the question. The assistant receives their paths, not their contents. When it puts a file into a draft or sends it, Penguin Mail shows the existing approval question and the full paths before reading the files. The question box grows to four lines and scrolls after that. Enter sends; Shift+Enter starts a line.

Each question has You above it. What it did folds the turn's thoughts and tool calls into one row; open a tool to read its input, result and identifier. Show Details Expanded in Preferences opens the outer row. The six starting suggestions sit under This conversation and Your mail.

Detach sits before the window controls and moves the same chat into its own window. The main window controls appear above the assistant while it is docked and open, and above the message or calendar when the assistant is closed or detached. Dock returns it to the mail window, preserving your question, file chips and pending approval. Closing the detached window docks the chat and hides it. Ctrl+J in the mail window presents a detached chat. Stop declines a pending approval and stops the turn.

Original file bytes stay only while an answer is running. History keeps their descriptions; later questions can request the attachment again.
