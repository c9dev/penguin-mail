# Setting up Penguin Mail

Penguin Mail works with Google accounts and with any mail provider that
offers IMAP and SMTP, such as Fastmail, iCloud or Yahoo. Add each account in
the app, or from the command line.

## Adding an account

The first window shows the providers you can add. For each account after the
first, open the main menu and choose **Add Account**. From a terminal,
`penguin-mail-cli account add` does the same for a Google account.

### Google

Choose **Google**, then pick how Penguin Mail signs in to Gmail.

**The quick way** starts with your mail:

- On Linux, choose **Add your Google account to this computer**, or **Use the
  Google account on this computer** when it is listed. Your computer's Online
  Accounts signs in, and the calendar and contacts come with it. To leave one
  out, turn off its switch in Online Accounts. If your computer has no Online
  Accounts, choose **Other ways to sign in**, then **Use a password from
  Google**.
- On Windows and on a Mac, choose **Use a password from Google**. Google makes
  a separate password for Penguin Mail, and needs 2-Step Verification turned on
  for your account first.

With a password from Google, Penguin Mail then asks **Add your Google Calendar
and contacts?** Choose **Set up your own Google project**, which walks you
through making a project of your own, once. It takes about 10 minutes, and you
can use it again for another account or computer. See
[Your own Google project](#your-own-google-project).

If you chose **Not Now**, open the calendar later and choose **Connect** under
your account in the sidebar.

**Your own Google project** gives you every Gmail feature: also Gmail filters,
the automatic reply, send-as addresses with their signatures, and label
colors. It takes about 10 minutes, once. See
[Your own Google project](#your-own-google-project).

An account keeps the way it signed in. To change it, remove the account and
add it again. Your mail stays at Google.

### Other providers

Choose your provider, or **Other**, and type your address. Penguin Mail finds
the server settings for you and says what the provider needs, such as an app
password for iCloud, Fastmail or Yahoo, with a link to the page where you make
one. If it can't find them, **Enter Server Settings** lets you type the
incoming (IMAP) and outgoing (SMTP) servers yourself. The password goes to
your desktop's keyring, never into a file.

The account appears in the sidebar and starts downloading.

### Account order and defaults

In **Preferences > Accounts**, drag an account's handle above or below another
account. **Move Up** and **Move Down** do the same from the keyboard. This order
applies to the sidebar and account menus throughout Penguin Mail.

Choose **Default Account** above the account list. Turn on **Use Default Account
for All Tasks** to use it for new messages, replies, forwards, calendar events,
assistant actions and startup. Otherwise, expand **Defaults by Task** to choose
each separately. Turning the switch off restores your individual choices.

The automatic choices keep the account on screen for new messages, the original
account for replies and forwards, the last calendar account used for events, and
All Inboxes at startup. Assistant actions follow the new-message choice unless
you choose another account. An account you explicitly choose in a composer or
assistant request takes precedence. Saved drafts and existing events keep their
accounts. If a chosen account is unavailable, the task falls back to its
automatic choice; calendar events also require a writable calendar.

### Sender addresses and suffixes

Under **Preferences > Accounts**, expand your IMAP or POP3 account and
open **Addresses You Send From**. Add the addresses you send from through
that account there. Each uses that account's existing
SMTP server and credentials. Choose a default address for new messages and
an optional sender name. Google accounts keep using the addresses verified
in Gmail.

Enable **Allow +suffix** or **Allow .suffix** for each address whose server
accepts them. In the composer's **From** row, choose an address and enter a
suffix including its separator, such as `+shop` or `.orders`. The full
address appears below it. A suffix inherits its base address's name and
signature and stays with the saved draft.

Replies select the matching address in the original message's To or Cc,
including permitted suffixes on the same domain. Reply All leaves those
addresses out of the recipients. If no address matches, the account's
default is used. Delivery headers such as Delivered-To are not used, so
mail received through a blind copy or forwarding may need a manual From
choice. A reply to your own sent message can keep its original From.

### Shared Microsoft 365 mailboxes

In **Preferences → Accounts**, expand the Microsoft 365 account that has
access and choose **Add Shared Mailbox**. Enter the shared mailbox's address
and sign in as the account shown to grant shared-mail access. Penguin Mail
checks access before adding the mailbox as a separate account in the sidebar.
No password or separate sign-in is needed for the shared address.

Your administrator must grant **Full Access** to read and manage its mail.
Sending also requires **Send As** or **Send on Behalf** permission. Microsoft
checks those permissions when sending. Mail sent through the shared mailbox
is saved in its Sent Items by default, subject to your organization's policy.

Shared mailboxes offer mail, folders, drafts and attachments. Their calendars,
contacts, categories, rules and automatic replies are not included. Add each
mailbox by address; automatic discovery and on-premises Exchange are not
supported. Remove shared mailboxes before removing their sign-in account.

Messages sent or saved as drafts in a shared mailbox must be at most 3 MB,
including the encoded attachments. Make files smaller or send them apart to
stay within this limit. Microsoft does not support large attachment uploads
through delegated shared-mail access.

### Proton Mail Bridge

Proton Mail needs Bridge for IMAP and SMTP. Set up its certificate before
signing in to Penguin Mail:

1. Start Bridge. Under **Settings > Advanced settings > Export TLS
   certificates**, export the certificate to a folder only you can access.
   Bridge also exports a private key. Keep that key out of Penguin Mail's
   certificate file and remove the exported copy when you no longer need it.
2. Create Penguin Mail's config directory and copy **only the public
   certificate** to the path for your installation:
   - Linux `.deb`, `.rpm`, or source build:
     `~/.config/penguin-mail/proton-bridge-cert.pem`
   - Snap: `penguin-mail/proton-bridge-cert.pem` under the snap's config
     directory (`$XDG_CONFIG_HOME`, or `.config` under its home directory).
   - Flatpak:
     `~/.var/app/io.github.c9dev.penguin-mail/config/penguin-mail/proton-bridge-cert.pem`
   - macOS: `~/Library/Application Support/penguin-mail/proton-bridge-cert.pem`

   The file must contain one PEM `BEGIN CERTIFICATE` block and no private key.
   Create the parent directory first if it does not exist. You can copy the
   exported certificate even if Bridge gave it a different file extension.
3. In Bridge, copy the account's IMAP and SMTP settings and its Bridge
   password. Choose **Enter Server Settings** in Penguin Mail. Use
   `127.0.0.1` for both hosts and enter the ports and security types shown
   by Bridge. Use the Bridge password, not your Proton account password.

Penguin Mail accepts that exact certificate for connections to `127.0.0.1`.
If Bridge replaces its certificate, export and copy the new public certificate
before signing in again. Penguin Mail reads the file on each connection, so
you do not need to restart it. A different certificate on `127.0.0.1`, and
all certificates on other hosts, still go through the system's certificate
checks, and the review described under
[A server with its own certificate](#a-server-with-its-own-certificate).
[Proton's Bridge settings guide](https://proton.me/support/comprehensive-guide-to-bridge-settings)
describes the export option.

### A server with its own certificate

A company server, or one you run yourself, often shows a certificate your
computer does not trust: one signed by the company's own authority, one the
server signed itself, or one made for another name. Penguin Mail checks it
against your system's trusted authorities first. When that fails it stops and
shows you the facts: the server and port, why your computer refused the
certificate, the names it covers, who issued it, the dates it is valid, and its
SHA-256 fingerprint in groups of four digits. Check the fingerprint with
whoever runs the server, then choose **Accept This Certificate**, or Cancel.

- While you add an account, the review opens when the connection test fails on
  a certificate. After you accept, the test runs again. A server's incoming and
  outgoing hosts can each show their own certificate, so you may see it twice.
- On an account that is already set up, the sidebar marks the account and a
  banner offers **Review Certificate** when a server's certificate is new or has
  changed.

What you accept is that exact certificate, for that host and port, for that
account. It is not the issuer and not the server in general. If the server
shows any other certificate later, Penguin Mail asks again and shows the old
and the new fingerprint. The handshake's signature checks still run on a
certificate you accepted. Removing the account removes what you accepted. A
certificate your system does trust passes without a question, and sign-in and
API hosts of Google and Microsoft never offer the choice.

It applies to the mail, outgoing mail, POP3, ManageSieve, CalDAV and CardDAV
servers of your own accounts. Adding your company's authority to the system's
trusted authorities still works too, and then no review appears.

### Calendars, contacts and rules on other providers

Penguin Mail looks for an IMAP account's calendar (CalDAV), contacts
(CardDAV) and rules server (ManageSieve) when you add the account, with
the same password. Fastmail, iCloud, Yahoo, Zoho, GMX, WEB.DE, mail.com,
Yandex, mailbox.org and Posteo are known; for another server it asks the
domain's DNS and its well-known addresses. **Preferences > Accounts**
lists what it found inside each account under **Calendar, Contacts and Rules
Servers**, with **Find Again**, and **Edit** to type a CalDAV or CardDAV
address yourself. A server outside your address's domain waits there for
you to press **Use It** before your password goes to it. Where the server
runs no rules, Penguin Mail runs them on this computer while it is open.

### A calendar without mail

A calendar that belongs to none of your mail accounts, such as one on a
Nextcloud or Radicale server, is added on its own. Choose **Add Account**,
then **Add a calendar without mail** under the tiles, and type the
server's address, your user name and your password. The address must be
HTTPS. Where the server uses two-step sign-in, make an app password for
Penguin Mail there and type that one.

The server's calendars appear in the calendar under your user name and
the server's host, beside your other accounts' calendars. The account has
no mail, so it is listed nowhere in the mail window. The button beside its
heading in the calendar's sidebar signs it in again or removes it. An
invitation you answer there reaches its organizer when the server sends
replies itself, as Nextcloud does; on a server that does not, the answer is
saved on your calendar and Penguin Mail says nobody was told. Until the
server has said which it does, as it does when the calendar first reads,
Penguin Mail says nobody will be told. Propose New Time goes out as mail,
so it is not offered on these invitations.

With your own Google project, leave a box unticked on Google's page and the
feature it serves turns off with a reason. **Grant Access** then stands where you would use it: in the calendar
sidebar, on an invitation, in Preferences, or when you first try the feature.

Accounts you added through the old setup page signed in with a Google Cloud
client of your own, kept in `~/.config/penguin-mail/config.toml`. They keep
working, and signing one in again keeps its client.

## The config file

Penguin Mail needs no config file. To change how often it checks for mail,
how many days of mail it keeps, or how much message text it caches, write
`~/.config/penguin-mail/config.toml` on Linux or
`~/Library/Application Support/penguin-mail/config.toml` on macOS:

```toml
# These are the defaults.
[sync]
poll_seconds = 30
window_days = 30
body_cache_mb = 1024
body_prefetch_count = 0
```

**Preferences → Storage → Recent inbox messages** can keep
text for the newest 100, 300, or 1,000 Inbox messages per account before you
open them. Off is the default. A custom `body_prefetch_count` in the config
file uses the same setting. The existing message cache limit still applies,
so this is a cache rather than a permanent offline archive. Downloads run
after sync and backfill, yield to foreground actions, and preserve unread
state. Attached files and remote images stay on the server. POP3 ignores
this setting because it already downloads whole messages.

Temporary failures retry with the sync engine's backoff. Attempt tracking
stays within the selected newest messages, so it does not grow with the
account's lifetime or repeatedly download bodies the cache cannot hold.
Based on [zwnk's proposal for issue #50](https://github.com/c9dev/penguin-mail/issues/50).

Opening a custom or nested IMAP folder, Sent, or Drafts lists its server mail
beyond this background window. Each page reads at most 25 messages' metadata
per IMAP account, without
message text or attachments, and leaves unread mail unread. Scroll down or
choose **More** below the list for another page. More also works when a page
contains only replies to one conversation and has no scrollbar. A failed
page leaves the rows already loaded and can be tried again with More.
Refresh starts a fresh server listing after mail moves or is deleted.

Pages walk the server's UIDs from newest to oldest. The loaded rows are
sorted by date and grouped with the same local threading as synced mail;
imported mail can therefore change the order as more pages arrive. Listing
keeps metadata in the mail cache for threading and offline use, not message
bodies. This metadata still follows normal sync-window pruning and is not
protected by opening the folder. Offline, only cached mail is available;
a failed server listing says so rather than claiming the folder is empty.
The body cache limit still applies to message text, not listing metadata.
Gmail labels, JMAP, Outlook and local POP3 folders keep their existing
listing behavior. Unified Sent and Drafts combine these accounts' cached
mail with the IMAP server pages.

A failed first folder load can be retried by reopening the folder or choosing
**Check for Mail**. Pending loads coalesce until the headers reach the store;
a later visit can retry a load that failed or was canceled. The first visit
after a restart also repairs headers an older client may have skipped.

Penguin Mail keeps your refresh tokens in Keychain on macOS or the desktop
keyring on Linux, not in this file. The Flatpak keeps them in its own store
instead, through the Secret portal; see "Which package" below.

## Your own Google project

Choose **Add Account**, **Google**, then **Set up your own Google project**.
Penguin Mail opens each Google page for you. Use the Google account whose mail
you want to read. These are the same six steps, for when a page looks
different or you want to read ahead.

### Step 1

**Make a project.** Google may ask you to agree to its terms first. In
**Project name**, type `Penguin Mail`. Leave **Location** as it is, click
**Create**, and wait for the bell icon to say the project is ready.

### Step 2

**Turn on Gmail, Calendar and Contacts.** Check that the project named at the
top is Penguin Mail. If it is not, click it and pick Penguin Mail. Then click
**Next** and **Enable**. This turns on four services: the Gmail API, the People
API for contacts, the Google Calendar API and the Google Drive API.

If the calendar later says it is turned off in your project, this step was
done in another project.

### Step 3

**Name the sign-in screen.** Click **Get started**.

- **App name**: `Penguin Mail`. **User support email**: your address.
- **Audience**: **External**. An account from work or school may offer
  **Internal**. Pick that when you see it.
- **Contact information**: your address again.

Tick the agreement and click **Create**.

### Step 4

**Publish it.** Under **Publishing status**, click **Publish app**, then
**Confirm**. It should now say **In production**. Without this step, Google
signs you out of Penguin Mail every 7 days. If you chose Internal, there is
nothing to do here.

### Step 5

**Make the key for Penguin Mail.** For **Application type**, choose **Desktop
app**. Name it `Penguin Mail` and click **Create**. Click **Download JSON**
before you close the next screen, because Google shows it once. If you closed
it already, delete that key and make a new one.

### Step 6

**Give the file to Penguin Mail**, then sign in with Google. Google says it
hasn't verified this app. The app it means is your own project. Click
**Advanced**, then **Go to Penguin Mail (unsafe)**, and tick every box so that
every feature works, the calendar included.

### Using a key from the command line

Penguin Mail also takes the key from two environment variables,
`PENGUIN_MAIL_GOOGLE_CLIENT_ID` and `PENGUIN_MAIL_GOOGLE_CLIENT_SECRET`. When
both are set, choosing your own project goes straight to Google's page.

```sh
PENGUIN_MAIL_GOOGLE_CLIENT_ID=1234567890-abc.apps.googleusercontent.com \
PENGUIN_MAIL_GOOGLE_CLIENT_SECRET=GOCSPX-... \
penguin-mail
```

Quit Penguin Mail first: a second start hands over to the copy already
running, which does not see the new variables. `penguin-mail-cli account add`
reads the same two variables.

The Flatpak reads its environment from Flatpak's overrides:

```sh
flatpak override --user \
  --env=PENGUIN_MAIL_GOOGLE_CLIENT_ID=1234567890-abc.apps.googleusercontent.com \
  --env=PENGUIN_MAIL_GOOGLE_CLIENT_SECRET=GOCSPX-... \
  io.github.c9dev.penguin-mail
```

Quit Penguin Mail and start it again for it to see them. Once the account
is added, remove them again. This also removes any other
override you made for Penguin Mail:

```sh
flatpak override --user --reset io.github.c9dev.penguin-mail
```

For the snap, quit Penguin Mail and start it from a terminal with the
variables set:

```sh
PENGUIN_MAIL_GOOGLE_CLIENT_ID=1234567890-abc.apps.googleusercontent.com \
PENGUIN_MAIL_GOOGLE_CLIENT_SECRET=GOCSPX-... \
snap run penguin-mail
```

snapd passes variables like these through to a strictly confined snap
(checked with snapd 2.77). A start from the app grid does not have them.

On macOS, quit the app and start it from Terminal:

```sh
PENGUIN_MAIL_GOOGLE_CLIENT_ID=... PENGUIN_MAIL_GOOGLE_CLIENT_SECRET=... \
"/Applications/Penguin Mail.app/Contents/MacOS/penguin-mail"
```

A copy installed with `scripts/install-macos.sh` also needs
`XDG_DATA_DIRS="$(brew --prefix)/share:/usr/local/share:/usr/share"` before
the command when started from Terminal. Finder sets this through the
app's `Info.plist`.

### What Penguin Mail keeps

An account added this way keeps its client in the keyring beside its
refresh token, under the service `penguin-mail-google-client` (in the
Flatpak's own store through the Secret portal), and refreshes through that
client at every start, with or without the variables. You need them again
only to add another account. Signing an account in again keeps its client.
Removing the account deletes its client from the keyring.

Your shell's history, a script that sets the variables, and Flatpak's
override file (`~/.local/share/flatpak/overrides/io.github.c9dev.penguin-mail`)
keep the client secret in plain text. Google issues a desktop client secret
to identify the app rather than to protect it, so this exposes no mail, but
remove the override once the account is added.

## Your own Microsoft client

Penguin Mail signs in to Microsoft with its own client. When your
organization does not allow that one, you can register an app in Microsoft
Entra ID and sign in through it.

1. In the [Microsoft Entra admin center](https://entra.microsoft.com), open
   **App registrations** and choose **New registration**. Pick who may use
   the app: your organization only, or any organization and personal
   accounts.
2. Under **Authentication**, add the platform **Mobile and desktop
   applications** with the redirect address `http://localhost`. The app
   needs no secret.
3. Under **API permissions**, add these delegated permissions of Microsoft
   Graph: `openid`, `offline_access`, `User.Read`, `Mail.ReadWrite`,
   `Mail.Send`, `MailboxSettings.ReadWrite`, `Calendars.ReadWrite` and
   `Contacts.ReadWrite`. For shared mailboxes, add `Mail.ReadWrite.Shared`
   and `Mail.Send.Shared`. Your administrator may have to approve them.
4. Copy the **Application (client) ID** from the app's overview page. If the
   app is for your organization only, copy the **Directory (tenant) ID** too.

Quit Penguin Mail and start it from a terminal with the two values:

```sh
PENGUIN_MAIL_MICROSOFT_OWN_CLIENT_ID=12345678-1234-1234-1234-123456789abc \
PENGUIN_MAIL_MICROSOFT_OWN_TENANT_ID=contoso.com \
penguin-mail
```

The tenant is the directory ID or a domain name of your organization. Set it
when the app is for your organization only. Leave it out for an app that any
organization may use. The Flatpak, the snap and macOS take these variables
the way [the Google ones](#using-a-key-from-the-command-line) are set.

Then add your Microsoft account. It keeps its client in the keyring beside
its refresh token, under the service `penguin-mail-microsoft-client`, and
uses it at every start, with or without the variables. You need them again
only to add another account. Removing the account deletes its client from
the keyring.

## Building your own copy

A build signs in to Google only when it was compiled with the project's
client, from these variables:

- `PENGUIN_MAIL_GOOGLE_CLIENT_ID`
- `PENGUIN_MAIL_GOOGLE_CLIENT_SECRET`
- `PENGUIN_MAIL_MICROSOFT_CLIENT_ID`

The release workflow takes them from the secrets
`PENGUIN_MAIL_GOOGLE_CLIENT_ID`, `PENGUIN_MAIL_GOOGLE_CLIENT_SECRET` and
`MICROSOFT_CLIENT_ID`. `scripts/install.sh` and `scripts/install-macos.sh`
read them from `packaging/secrets.env` when that file exists. A copy built
without them works in every other way and says so when you try to add a
Google account.
Without `PENGUIN_MAIL_MICROSOFT_CLIENT_ID`, a build signs in to Microsoft
with the project's client from `graph/microsoft-client-id`. It is a public
client with no secret.

To build with a client of your own instead, make one as
[Your own Google project](#your-own-google-project) says, and put its ID and
secret in `packaging/secrets.env`:

```sh
PENGUIN_MAIL_GOOGLE_CLIENT_ID=1234567890-abc.apps.googleusercontent.com
PENGUIN_MAIL_GOOGLE_CLIENT_SECRET=GOCSPX-...
```

Google issues a desktop client secret to identify the app, and anyone who
downloads a desktop app can read it. Your refresh tokens are what grant access
to mail.

To build with a Microsoft client of your own, register a public client in
Microsoft Entra for "Accounts in any organizational directory and personal
Microsoft accounts", with the platform "Mobile and desktop applications" and
the redirect `http://localhost`. Put its id in `packaging/secrets.env`:

```sh
PENGUIN_MAIL_MICROSOFT_CLIENT_ID=...
```

## The command line

```sh
cargo run --release -p mailrs-cli -- sync                 # Ctrl-C to stop
cargo run --release -p mailrs-cli -- threads              # unified inbox
cargo run --release -p mailrs-cli -- threads --account you@gmail.com --label SENT
cargo run --release -p mailrs-cli -- show you@gmail.com <thread-id>
cargo run --release -p mailrs-cli -- triage you@gmail.com <thread-id> archive
```

## Which package

Every package is the same app. The Linux packages use a cargo feature that
says what kind they are (`packaging-rpm`, `packaging-debian`,
`packaging-arch`, `packaging-flatpak`, `packaging-snap`, or none for the
Ubuntu .deb and tarball; a Debian 13 .deb is built with
`scripts/package-debian.sh` and updated by hand).
The macOS app uses the native build. Its WebKit view and app menu use macOS
instead of Linux's WebKitGTK and tray. The Windows installer sets up a
per-user copy; a Scoop bucket in the same repository installs and updates
it with `scoop update penguin-mail`.

| | .deb | rpm | Arch | Flatpak | Snap | macOS app | Windows |
|---|---|---|---|---|---|---|---|
| Updates | Install in the app, or the apt repository | the dnf repository | pacman, by hand | the Flatpak remote | Snap Store | `brew upgrade`, or replace the app from a release zip | Install in the app, or `scoop update` |
| GnuPG | system | system | system | runtime's `gpg`, on `~/.gnupg` | snap's `gpg`, on a keyring inside the snap | install separately | Gpg4win's, optional |
| Assistant skills | yes | yes | yes | no | no | no | yes |
| Claude Code | yes | yes | yes | no | [separate setup](assistant.md#claude-code-in-the-snap) | if available on the app's PATH | yes |
| MCP servers run as a command | yes | yes | yes | no | no | if available on the app's PATH | yes |
| Tray icon | yes | yes | yes | yes | yes | no | yes |
| Start at login | autostart file | autostart file | autostart file | Background portal | snapd autostart | no | a registry entry the app writes |

- **Updates.** The .deb checks GitHub once a day and offers Install,
  which downloads the new .deb and installs it through apt; `apt upgrade`
  brings the same version from the apt repository. The tarball updates
  itself the same way, into its own folder. The rpm leaves updates to
  dnf, and the Arch package to pacman, though there is no Arch
  repository yet, so that means downloading and installing the new
  `.pkg.tar.zst` by hand; see `packaging/aur/PKGBUILD` for what an AUR
  package would add. The Flatpak gets updates from its remote, and the
  snap from the Snap Store. On macOS, a copy from the Homebrew tap
  updates with `brew upgrade penguin-mail`, and a copy from a zip updates
  by downloading the next zip from the
  [releases page](https://github.com/c9dev/penguin-mail/releases/latest)
  and replacing `Penguin Mail.app`. On Windows, the same two paths update
  the app; a copy installed with `scoop bucket add penguin-mail
  https://github.com/c9dev/penguin-mail` also updates with
  `scoop update penguin-mail`. Preferences and the About window say
  which update method applies to the Linux packages.
- **GnuPG.** The Flatpak reaches two places for signing and encryption:
  `~/.gnupg`, read and written, and the gpg-agent socket folder under
  `$XDG_RUNTIME_DIR/gnupg`, read-only, so your own agent and pinentry
  handle passphrases. It also talks to the tray and the notification
  daemon, and writes to Downloads; the manifest says why for each. The
  snap's `gpg` and `gpgsm` use a keyring of their own inside the snap, in
  `~/snap/penguin-mail/current/.gnupg`, so the OpenPGP keys and S/MIME
  certificates in `~/.gnupg` do not appear there. The app has no way yet
  to import them, so signing and decrypting with your existing keys and
  certificates does not work in the snap yet.
- **Secrets.** Outside a sandbox, Google's refresh tokens, an IMAP
  password, and the assistant's API keys and MCP tokens sit in the
  desktop's keyring, service `mailrs` or `penguin-mail-imap`. On macOS,
  that is Keychain. The
  Flatpak keeps them in its own encrypted file instead, through the
  Secret portal, so no other app on the desktop can read them; the snap
  still uses the desktop's keyring, the same as the .deb. The snap reaches
  it only once you run `snap connect penguin-mail:password-manager-service`.
  Until then it cannot save a sign-in, and a bar across the top of the
  window says so and gives the command. The app asks snapd again each
  time the window opens, and the bar goes once the plug is connected.
- **Skills.** A skill's scripts run under bubblewrap, which cannot start
  inside Flatpak's or a strict snap's sandbox and cannot start on macOS.
  Running scripts without it would hand a skill your mail and keys, so
  Flatpak and snap turn skills off. On macOS, the sandbox check refuses to
  run a script.
- **Programs on your system.** Flatpak and snap have their own view of
  the system. The snap can run [Claude Code from its common data
  folder](assistant.md#claude-code-in-the-snap). A local model, the
  Anthropic API, and MCP servers you reach by address work in every
  package. On macOS, install command-line programs separately and make
  them available on the app's PATH.
- **AppImage.** The AppImage, for x86_64 and arm64 (aarch64), carries the current app and its runtime
  for Ubuntu 22.04 and newer, and Debian 13. It keeps WebKit and image-loader
  sandboxes enabled and uses your desktop's services and GnuPG. On Ubuntu
  24.04 it shows a command to run once, which lets it start those sandboxes.
  Download a new AppImage to update. See [AppImage](appimage.md) for
  installation, extraction mode, build instructions and testing limits.

## Where things live

| What on Linux | Where | Override |
|---|---|---|
| Config | `~/.config/penguin-mail/config.toml` | `MAILRS_CONFIG` |
| Mail cache | `~/.local/share/penguin-mail/mailrs.db` | `MAILRS_DATA_DIR` |
| Refresh tokens | GNOME keyring, service `mailrs`, one entry per address | |

The keyring service keeps the app's old name, mailrs, so accounts added
before the rename stay signed in. The Flatpak keeps refresh tokens, IMAP
passwords and AI keys in its own file through the Secret portal instead;
see "Which package" above. A Flatpak installed before this file moved
those secrets there cannot read what it left in the desktop's keyring, so
its accounts ask you to sign in again once, and any IMAP password or AI
key needs typing in again too.

On macOS, the config file and mail database live under
`~/Library/Application Support/penguin-mail/`. The cache lives under
`~/Library/Caches/penguin-mail/`, and Keychain holds sign-in tokens.

The Flatpak keeps its config and mail under
`~/.var/app/io.github.c9dev.PenguinMail/`, in `config/penguin-mail` and
`data/penguin-mail`, and the snap under `~/snap/penguin-mail/current/`, in
`.config/penguin-mail` and `.local/share/penguin-mail`. Moving from the
.deb to one of them starts with an empty store; copy `config.toml` across
to keep your sync settings, then add each account again, since the list
of accounts lives in the store.

`penguin-mail-cli account remove you@gmail.com` deletes an account's local mail and
its keyring entry. To revoke access on Google's side as well, use
<https://myaccount.google.com/permissions>.


### Space on the server

Expand an account in Preferences to see **Space on the Server**. Reported usage
shows a bar and the used and total amounts. The row updates if the report arrives
while Preferences is open. When the server provides no report, the row says so.
Gmail reports its shared Google storage. IMAP and JMAP accounts report quotas when
their servers offer them. Fastmail accounts signed in through the browser also
read their IMAP quota when JMAP does not offer one, using the same OAuth session.
Outlook connected through Microsoft Graph does not
currently provide a mailbox quota report in Penguin Mail.

## Attachments

Use the save button beside an attachment to choose its filename and destination.
The desktop file chooser grants Flatpak access to the selected file. Opening
an attachment uses the system's default application for its type. A picture's
**Open in Another Program** button opens the desktop's application chooser.

## Spelling

Penguin Mail checks spelling with Hunspell dictionaries: a pair of files
named after the language, such as `en_US.aff` and `en_US.dic`. It looks for
them in these folders, in this order:

1. the folders in `$DICPATH`
2. `~/.local/share/hunspell`
3. on Windows, `share\hunspell` in the folder Penguin Mail is installed in
4. `/usr/share/hunspell`
5. `/usr/share/myspell/dicts`

With the `.deb`, rpm or Arch package, install your distribution's
dictionary package, then open a new message:

- Debian and Ubuntu: `sudo apt install hunspell-en-us` (or `hunspell-pt-pt`, `hunspell-es`, ...)
- Fedora: `sudo dnf install hunspell-en-US`
- Arch: `sudo pacman -S hunspell-en_us`

On a Mac, or for a language your distribution doesn't package, put the two
files in `~/.local/share/hunspell/`. The
[LibreOffice dictionaries](https://github.com/LibreOffice/dictionaries)
repository has them for most languages: for English, take `en/en_US.aff`
and `en/en_US.dic`.

The Flatpak can't see those folders on its own. Put the files in
`~/.local/share/hunspell` and let the app read that folder:

```sh
flatpak override --user --filesystem=~/.local/share/hunspell:ro \
  --env=DICPATH=$HOME/.local/share/hunspell io.github.c9dev.penguin-mail
```

Preferences > Writing > Spelling lists the dictionaries Penguin Mail found
and picks the language per account. If none are installed, it says so
there.
