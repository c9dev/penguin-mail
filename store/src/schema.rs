//! Connection setup and migrations, tracked with `PRAGMA user_version`.

use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use rusqlite::functions::FunctionFlags;
use rusqlite::{Connection, OptionalExtension};

use crate::{Result, StoreError};

/// Every schema change, in order; append only.
///
/// Rebuilding `messages` (copy, drop, rename) drops the triggers on it:
/// `local_messages_follow`, which takes a POP3 message's bytes with its
/// row, and the contact triggers of migrations 61 to 64. Such a migration must
/// create them again. It also renumbers the implicit rowids the
/// correspondents tally counts by, as a VACUUM may, so either must mark
/// the tally stale (`UPDATE contact_marks SET stale = 1, counted_row = 0`).
const MIGRATIONS: &[&str] = &[
    r#"
CREATE TABLE accounts (
    id              INTEGER PRIMARY KEY,
    email           TEXT NOT NULL UNIQUE,
    state           TEXT NOT NULL DEFAULT 'bootstrapping',
    history_id      INTEGER,
    backfill_cursor TEXT,
    backfill_done   INTEGER NOT NULL DEFAULT 0,
    sync_gen        INTEGER NOT NULL DEFAULT 1,
    added_at        INTEGER NOT NULL
);

CREATE TABLE labels (
    account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    id         TEXT NOT NULL,
    name       TEXT NOT NULL,
    kind       TEXT NOT NULL,
    PRIMARY KEY (account_id, id)
);

CREATE TABLE messages (
    account_id      INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    id              TEXT NOT NULL,
    thread_id       TEXT NOT NULL,
    rfc822_msgid    TEXT,
    from_name       TEXT,
    from_addr       TEXT,
    to_addrs        TEXT NOT NULL,
    cc_addrs        TEXT NOT NULL,
    subject         TEXT NOT NULL,
    date            INTEGER NOT NULL,
    snippet         TEXT NOT NULL,
    size            INTEGER NOT NULL,
    has_attachments INTEGER NOT NULL,
    sync_gen        INTEGER NOT NULL,
    PRIMARY KEY (account_id, id)
);
CREATE INDEX messages_by_thread ON messages(account_id, thread_id);
CREATE INDEX messages_by_gen ON messages(account_id, sync_gen);

CREATE TABLE message_labels (
    account_id INTEGER NOT NULL,
    message_id TEXT NOT NULL,
    label_id   TEXT NOT NULL,
    PRIMARY KEY (account_id, message_id, label_id),
    FOREIGN KEY (account_id, message_id) REFERENCES messages(account_id, id) ON DELETE CASCADE
);

CREATE TABLE threads (
    account_id      INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    id              TEXT NOT NULL,
    last_message_at INTEGER NOT NULL,
    subject         TEXT NOT NULL,
    snippet         TEXT NOT NULL,
    from_display    TEXT NOT NULL,
    message_count   INTEGER NOT NULL,
    unread          INTEGER NOT NULL,
    starred         INTEGER NOT NULL,
    has_attachments INTEGER NOT NULL,
    PRIMARY KEY (account_id, id)
);
CREATE INDEX threads_by_recency ON threads(last_message_at DESC);

CREATE TABLE thread_labels (
    account_id INTEGER NOT NULL,
    thread_id  TEXT NOT NULL,
    label_id   TEXT NOT NULL,
    PRIMARY KEY (account_id, thread_id, label_id),
    FOREIGN KEY (account_id, thread_id) REFERENCES threads(account_id, id) ON DELETE CASCADE
);
CREATE INDEX thread_labels_by_label ON thread_labels(label_id, account_id, thread_id);

CREATE TABLE bodies (
    account_id  INTEGER NOT NULL,
    message_id  TEXT NOT NULL,
    html        TEXT,
    text        TEXT,
    size        INTEGER NOT NULL,
    fetched_at  INTEGER NOT NULL,
    accessed_at INTEGER NOT NULL,
    PRIMARY KEY (account_id, message_id),
    FOREIGN KEY (account_id, message_id) REFERENCES messages(account_id, id) ON DELETE CASCADE
);
CREATE INDEX bodies_by_access ON bodies(accessed_at);

CREATE TABLE attachments (
    account_id    INTEGER NOT NULL,
    message_id    TEXT NOT NULL,
    part_id       TEXT NOT NULL,
    filename      TEXT NOT NULL,
    mime_type     TEXT NOT NULL,
    size          INTEGER NOT NULL,
    attachment_id TEXT,
    content_id    TEXT,
    PRIMARY KEY (account_id, message_id, part_id),
    FOREIGN KEY (account_id, message_id) REFERENCES messages(account_id, id) ON DELETE CASCADE
);
"#,
    r#"
CREATE INDEX message_labels_by_label ON message_labels(label_id, account_id, message_id);
"#,
    r#"
CREATE TABLE scheduled (
    account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    draft_id   TEXT NOT NULL,
    message_id TEXT NOT NULL,
    thread_id  TEXT NOT NULL,
    subject    TEXT NOT NULL,
    recipients TEXT NOT NULL,
    send_at    INTEGER NOT NULL,
    PRIMARY KEY (account_id, draft_id)
);
CREATE INDEX scheduled_by_time ON scheduled(send_at);
"#,
    r#"
ALTER TABLE bodies ADD COLUMN list_unsubscribe TEXT;
ALTER TABLE bodies ADD COLUMN one_click_unsubscribe INTEGER NOT NULL DEFAULT 0;
"#,
    r#"
CREATE TABLE flags (
    account_id INTEGER NOT NULL,
    message_id TEXT NOT NULL,
    color      TEXT NOT NULL,
    PRIMARY KEY (account_id, message_id),
    FOREIGN KEY (account_id, message_id) REFERENCES messages(account_id, id) ON DELETE CASCADE
);
CREATE TABLE reminders (
    account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    thread_id  TEXT NOT NULL,
    subject    TEXT NOT NULL,
    remind_at  INTEGER NOT NULL,
    PRIMARY KEY (account_id, thread_id)
);
"#,
    r#"
ALTER TABLE labels ADD COLUMN color TEXT;
"#,
    r#"
CREATE TABLE follow_up_dismissals (
    account_id   INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    thread_id    TEXT NOT NULL,
    dismissed_at INTEGER NOT NULL,
    PRIMARY KEY (account_id, thread_id)
);
"#,
    // List rows used to look these two up per thread, with a sort each.
    // `messages::refresh_thread` keeps them now.
    r#"
ALTER TABLE threads ADD COLUMN flag_color TEXT;
ALTER TABLE threads ADD COLUMN from_email TEXT NOT NULL DEFAULT '';
UPDATE threads SET
    flag_color = (SELECT f.color FROM messages m
                  JOIN flags f ON f.account_id = m.account_id AND f.message_id = m.id
                  WHERE m.account_id = threads.account_id AND m.thread_id = threads.id
                  ORDER BY m.date DESC, m.id DESC LIMIT 1),
    from_email = COALESCE((SELECT m.from_addr FROM messages m
                  WHERE m.account_id = threads.account_id AND m.thread_id = threads.id
                  ORDER BY m.date DESC, m.id DESC LIMIT 1), '');
"#,
    // The wider index lets eviction total and rank the cache without
    // reading a single body.
    r#"
DROP INDEX bodies_by_access;
CREATE INDEX bodies_by_access ON bodies(accessed_at, account_id, message_id, size);
"#,
    // The address book each account reads from Google, and the sync token
    // that makes the next read cheap.
    r#"
CREATE TABLE contacts (
    account_id   INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    resource     TEXT NOT NULL,
    name         TEXT,
    organization TEXT,
    phone        TEXT,
    photo_url    TEXT,
    photo_file   TEXT,
    PRIMARY KEY (account_id, resource)
);

CREATE TABLE contact_addresses (
    account_id INTEGER NOT NULL,
    resource   TEXT NOT NULL,
    email      TEXT NOT NULL,
    rank       INTEGER NOT NULL,
    PRIMARY KEY (account_id, resource, email),
    FOREIGN KEY (account_id, resource) REFERENCES contacts(account_id, resource) ON DELETE CASCADE
);
CREATE INDEX contact_addresses_by_email ON contact_addresses(email);

CREATE TABLE contact_books (
    account_id INTEGER PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE,
    sync_token TEXT,
    synced_at  INTEGER NOT NULL
);
"#,
    // The invitation a message carries, and the answer the user gave it.
    r#"
ALTER TABLE bodies ADD COLUMN calendar TEXT;

CREATE TABLE invitations (
    account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    uid        TEXT NOT NULL,
    sequence   INTEGER NOT NULL,
    starts_at  INTEGER,
    all_day    INTEGER NOT NULL DEFAULT 0,
    summary    TEXT NOT NULL DEFAULT '',
    cancelled  INTEGER NOT NULL DEFAULT 0,
    answer     TEXT,
    message_id TEXT NOT NULL,
    seen_at    INTEGER NOT NULL,
    news       TEXT,
    moved_from INTEGER,
    PRIMARY KEY (account_id, uid)
);
"#,
    // Canned replies. They follow the person rather than an account, so
    // this table has no account_id to cascade from.
    r#"
CREATE TABLE templates (
    id       INTEGER PRIMARY KEY,
    name     TEXT NOT NULL,
    subject  TEXT NOT NULL DEFAULT '',
    markdown TEXT NOT NULL DEFAULT ''
);
"#,
    // Senders whose remote images may load. Like templates, this follows
    // the person rather than an account. `sender` holds a lower-case
    // address, or a lower-case domain when `whole_domain` is set, and an
    // address always carries an `@`, so the two never collide.
    r#"
CREATE TABLE image_senders (
    sender       TEXT PRIMARY KEY,
    whole_domain INTEGER NOT NULL DEFAULT 0,
    allowed_at   INTEGER NOT NULL
);
"#,
    // The OpenPGP wrapper a message arrived in, so a body read back from
    // here says as much about the message as the one Gmail just handed over.
    r#"
ALTER TABLE bodies ADD COLUMN protection TEXT;
"#,
    // Send Later grows into the outbox. A message that could not go out is
    // waiting for the same reason a scheduled one is, so it lands in the
    // same table, with the bytes it will be sent from and the count of
    // tries behind it. Gmail holds a scheduled message as a draft, so its
    // draft id stays; a message that never reached Gmail has none, and the
    // row's own id names it instead.
    r#"
CREATE TABLE outbox (
    id         INTEGER PRIMARY KEY,
    account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    draft_id   TEXT,
    message_id TEXT,
    thread_id  TEXT,
    subject    TEXT NOT NULL,
    recipients TEXT NOT NULL,
    send_at    INTEGER NOT NULL,
    raw        BLOB,
    composer   TEXT NOT NULL DEFAULT '',
    attempts   INTEGER NOT NULL DEFAULT 0,
    problem    TEXT
);
INSERT INTO outbox (account_id, draft_id, message_id, thread_id, subject, recipients, send_at)
    SELECT account_id, draft_id, message_id, thread_id, subject, recipients, send_at
    FROM scheduled;
DROP TABLE scheduled;
CREATE INDEX outbox_by_time ON outbox(send_at);
CREATE UNIQUE INDEX outbox_by_draft ON outbox(account_id, draft_id) WHERE draft_id IS NOT NULL;
"#,
    // What the headers say about where a message came from, for the
    // details panel. One column, since the three answers are read and
    // shown together and never queried on their own.
    r#"
ALTER TABLE bodies ADD COLUMN provenance TEXT;
"#,
    // Gmail's two names for one draft, so that opening a draft stops
    // paging `drafts.list` over the whole account to find its id. A
    // message belongs to one draft and a draft to one message, and the
    // unique index is what makes a draft edited elsewhere move its pair to
    // the new message rather than keep both.
    r#"
CREATE TABLE drafts (
    account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    message_id TEXT NOT NULL,
    draft_id   TEXT NOT NULL,
    PRIMARY KEY (account_id, message_id)
);
CREATE UNIQUE INDEX drafts_by_draft ON drafts(account_id, draft_id);
"#,
    // Whether the store holds every message of a thread. The window keeps
    // messages by date, so a thread in it can lack its older replies, and
    // opening one may trust the store only once a fetch brought it whole.
    r#"
ALTER TABLE threads ADD COLUMN whole INTEGER NOT NULL DEFAULT 0;
"#,
    // What a message's `List-Unsubscribe` and `List-Unsubscribe-Post`
    // headers said. The same two live on `bodies`, but a body arrives only
    // when someone opens the message, and the newsletters list has to
    // answer for hundreds of senders at once. Every metadata fetch now
    // carries them, so mail synced from here on answers for free. Mail
    // stored before this keeps `list_unsubscribe` empty, and
    // `mailrs_sync::Newsletters::list` fills those in.
    r#"
ALTER TABLE messages ADD COLUMN list_unsubscribe TEXT;
ALTER TABLE messages ADD COLUMN one_click INTEGER NOT NULL DEFAULT 0;
"#,
    // Bodies read while a Content-ID alone made a part an attachment.
    // LinkedIn gives its text and its HTML one each and no name, so those
    // messages were stored with no body and the two halves filed as
    // attachments. Dropping the cached body makes the next open fetch it
    // again and read it the way it is read now.
    r#"
DELETE FROM bodies WHERE (account_id, message_id) IN (
    SELECT account_id, message_id FROM attachments
    WHERE content_id IS NOT NULL AND attachment_id IS NULL
      AND (mime_type LIKE 'text/plain%' OR mime_type LIKE 'text/html%')
);
DELETE FROM attachments
    WHERE content_id IS NOT NULL AND attachment_id IS NULL
      AND (mime_type LIKE 'text/plain%' OR mime_type LIKE 'text/html%');
"#,
    // Indexes in the exact order a list is shown, tie-breakers included,
    // so a list of a label that holds most of the mail can walk rows
    // newest first and stop at a full page instead of sorting them all.
    // The recency index covered the date alone; this one replaces it.
    r#"
DROP INDEX IF EXISTS threads_by_recency;
CREATE INDEX IF NOT EXISTS threads_by_order ON threads(last_message_at DESC, account_id, id);
CREATE INDEX IF NOT EXISTS messages_by_order ON messages(date DESC, account_id, id);
"#,
    // Mail from given people, for the VIP mailboxes and their counts,
    // found without reading every message. The thread id makes the index
    // enough to say which threads they wrote in.
    r#"
CREATE INDEX IF NOT EXISTS messages_by_sender ON messages(lower(from_addr), account_id, thread_id);
"#,
    // When the sync engine last pruned the account and checked its inbox
    // against Gmail's. The app restarts itself to give memory back after
    // its window closes, and without this each restart ran both again.
    r#"
ALTER TABLE accounts ADD COLUMN checked_at INTEGER;
"#,
    // When a caller took a waiting message to send it. The Outbox window
    // and the pass that sends what is due can reach the same message
    // together, and whoever writes the row first is the one that sends
    // it. A claim older than a few minutes belongs to a run that died
    // mid-send. A table of its own rather than a column, so running this
    // again over a database that has it changes nothing.
    r#"
CREATE TABLE IF NOT EXISTS outbox_claims (
    id         INTEGER PRIMARY KEY REFERENCES outbox(id) ON DELETE CASCADE,
    claimed_at INTEGER NOT NULL
);
"#,
    // Which Google client each account signed in with. A new account signs
    // in with the client compiled into the build, so that is the default;
    // every account already here came through the setup page, where the
    // person pasted a client of their own.
    r#"
ALTER TABLE accounts ADD COLUMN oauth_client TEXT NOT NULL DEFAULT 'built_in';
UPDATE accounts SET oauth_client = 'own';
"#,
    // Labels become server mailboxes with integer keys, keywords and
    // categories; history_id moves into sync_state. See the file.
    include_str!("schema/26-mailboxes.sql"),
    // Bodies decoded before the bytes won over the declared charset. A
    // mailer that sends UTF-8 under a windows-1252 label came out as
    // "DireÃ§Ã£o", and the cache kept that text for good. The patterns
    // are UTF-8 sequences read as windows-1252: a lead byte for two, three
    // or four bytes, then that many continuation bytes less one. Dropping
    // those bodies makes the next open fetch them again. A body that only
    // looks like this is fetched once more and loses nothing.
    r#"
DELETE FROM bodies WHERE EXISTS (
    SELECT 1 FROM (
        SELECT '[' || char(128) || '-¿€‚ƒ„…†‡ˆ‰Š‹ŒŽ‘’“”•–—˜™š›œžŸ]' AS c
    )
    WHERE bodies.html GLOB '*[Â-ß]' || c || '*'
       OR bodies.html GLOB '*[à-ï]' || c || c || '*'
       OR bodies.html GLOB '*[ð-ô]' || c || c || c || '*'
       OR bodies.text GLOB '*[Â-ß]' || c || '*'
       OR bodies.text GLOB '*[à-ï]' || c || c || '*'
       OR bodies.text GLOB '*[ð-ô]' || c || c || c || '*'
);
"#,
    // Gmail's API sends Google Calendar's invitation part by attachment
    // id, and bodies read before the sync layer fetched it hold no
    // calendar, so the invitation card never showed. Dropping the bodies
    // that carry a calendar file but no calendar makes the next open fetch
    // the part.
    r#"
DELETE FROM bodies WHERE calendar IS NULL AND EXISTS (
    SELECT 1 FROM attachments a
    WHERE a.account_id = bodies.account_id AND a.message_id = bodies.message_id
      AND (lower(a.mime_type) LIKE 'text/calendar%'
           OR lower(a.mime_type) = 'application/ics'
           OR lower(a.filename) LIKE '%.ics')
);
"#,
    // The lists the person left, by the sender's lower-case address, so
    // a conversation from a list already left stops offering Unsubscribe
    // and the assistant can say when and how they left it. `how` is
    // `one_click`, `page` or `email`.
    r#"
CREATE TABLE unsubscribes (
    account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    sender     TEXT NOT NULL,
    how        TEXT NOT NULL,
    left_at    INTEGER NOT NULL,
    PRIMARY KEY (account_id, sender)
);
"#,
    // Local threading, for a server that keeps no threads. Each message
    // threaded here records the Message-IDs it names in References and
    // In-Reply-To, and its subject's base. The indexes cover only those
    // messages, so a Gmail store pays nothing for them.
    r#"
CREATE TABLE message_links (
    account_id INTEGER NOT NULL,
    message_id TEXT NOT NULL,
    msgid      TEXT NOT NULL,
    PRIMARY KEY (account_id, message_id, msgid),
    FOREIGN KEY (account_id, message_id) REFERENCES messages(account_id, id) ON DELETE CASCADE
);
-- Covers the join back to messages, so a lookup by msgid never returns
-- to the table for the message_id it already has.
CREATE INDEX message_links_by_msgid ON message_links(account_id, msgid, message_id);
ALTER TABLE messages ADD COLUMN base_subject TEXT;
CREATE INDEX messages_local_by_msgid ON messages(account_id, rfc822_msgid)
    WHERE base_subject IS NOT NULL;
CREATE INDEX messages_local_by_subject ON messages(account_id, base_subject, date)
    WHERE base_subject IS NOT NULL;
"#,
    // Both body paths now name each file by its MIME part path. Files
    // read before were named by Gmail attachment handles, which neither
    // path answers, so the bodies that carry files go with their file rows
    // and come back on the next open. Bodies without files stay.
    r#"
DELETE FROM bodies WHERE EXISTS (
    SELECT 1 FROM attachments a
    WHERE a.account_id = bodies.account_id AND a.message_id = bodies.message_id
);
DELETE FROM attachments;
"#,
    // IMAP accounts. `provider_name` is who runs the server as the person
    // knows them, such as Fastmail; a Gmail account leaves it empty. Each
    // IMAP account has one incoming and one outgoing server. The password
    // lives in the keyring and never here, and `pinned_certificate` waits
    // for a server with a certificate of its own, such as Proton Mail
    // Bridge.
    r#"
ALTER TABLE accounts ADD COLUMN provider_name TEXT;
CREATE TABLE account_servers (
    account_id         INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    role               TEXT NOT NULL CHECK (role IN ('imap', 'smtp')),
    host               TEXT NOT NULL,
    port               INTEGER NOT NULL,
    security           TEXT NOT NULL CHECK (security IN ('tls', 'starttls')),
    user_name          TEXT NOT NULL,
    pinned_certificate BLOB,
    PRIMARY KEY (account_id, role)
);
-- An IMAP folder's listing looks up its stored messages by location.
-- Gmail rows carry no mailbox, so the index leaves them out.
CREATE INDEX remote_refs_by_location ON remote_refs(account_id, mailbox, uidvalidity, uid)
    WHERE mailbox IS NOT NULL;
"#,
    // The calendar's local copy: each account's calendars, their events
    // with guests, and the queue of changes made here that the provider
    // has not taken yet. A series is one row with its rules; the window
    // expands it for the range on screen. Reminders are JSON because
    // nothing looks them up by value. `seen_at` marks the page a whole
    // read last wrote a row on, so a stale row a later page did not
    // repeat can be swept without touching one a change still owns.
    r#"
CREATE TABLE calendars (
    account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    id         TEXT NOT NULL,
    name       TEXT NOT NULL,
    color      TEXT NOT NULL,
    access     TEXT NOT NULL,
    zone       TEXT NOT NULL,
    is_primary INTEGER NOT NULL,
    shown      INTEGER NOT NULL DEFAULT 1,
    reminders  TEXT NOT NULL DEFAULT '[]',
    sync_token TEXT,
    synced_at  INTEGER,
    PRIMARY KEY (account_id, id)
);

CREATE TABLE events (
    account_id     INTEGER NOT NULL,
    calendar       TEXT NOT NULL,
    id             TEXT NOT NULL,
    uid            TEXT NOT NULL,
    etag           TEXT NOT NULL,
    starts_at      INTEGER NOT NULL,
    ends_at        INTEGER NOT NULL,
    zone           TEXT NOT NULL,
    all_day        INTEGER NOT NULL,
    title          TEXT NOT NULL,
    place          TEXT NOT NULL,
    description    TEXT NOT NULL,
    color          TEXT,
    busy           INTEGER NOT NULL,
    status         TEXT NOT NULL,
    private        INTEGER NOT NULL,
    organizer      TEXT,
    my_answer      TEXT,
    reminders      TEXT,
    conference     TEXT,
    rules          TEXT NOT NULL DEFAULT '',
    series_end     INTEGER,
    series         TEXT,
    original_start INTEGER,
    pending        INTEGER NOT NULL DEFAULT 0,
    seen_at        INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (account_id, calendar, id),
    FOREIGN KEY (account_id, calendar) REFERENCES calendars(account_id, id) ON DELETE CASCADE
);
CREATE INDEX events_by_start ON events(account_id, calendar, starts_at);
CREATE INDEX events_by_end ON events(account_id, calendar, ends_at);
CREATE INDEX events_by_series ON events(account_id, calendar, series, original_start);

CREATE TABLE event_guests (
    account_id INTEGER NOT NULL,
    calendar   TEXT NOT NULL,
    event      TEXT NOT NULL,
    email      TEXT NOT NULL,
    name       TEXT,
    answer     TEXT,
    organizer  INTEGER NOT NULL,
    me         INTEGER NOT NULL,
    PRIMARY KEY (account_id, calendar, event, email),
    FOREIGN KEY (account_id, calendar, event) REFERENCES events(account_id, calendar, id) ON DELETE CASCADE
);

CREATE TABLE calendar_changes (
    seq        INTEGER PRIMARY KEY AUTOINCREMENT,
    account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    calendar   TEXT NOT NULL,
    event      TEXT NOT NULL,
    kind       TEXT NOT NULL,
    etag       TEXT,
    body       TEXT
);
"#,
    // What Google told this account about its consent, kept as the
    // space-joined scopes: `granted_scopes` from the last token refresh
    // or exchange, `asked_scopes` from the last sign-in or Grant Access
    // that asked for everything. NULL means unknown: `granted_scopes`
    // until the first refresh after this migration, `asked_scopes` for
    // an account that has never been through a consent asking for every
    // scope, which is every account added before this one.
    r#"
ALTER TABLE accounts ADD COLUMN granted_scopes TEXT;
ALTER TABLE accounts ADD COLUMN asked_scopes TEXT;
"#,
    // Event reminders already put up on this computer, and when a snoozed
    // one comes back. A row outlives the idle restart, so a reminder goes
    // up once per occurrence. There is no foreign key to `events`: a
    // calendar read whole again deletes and re-inserts its events, and
    // the rows must stay through that or every reminder would go up
    // twice. `ends_at` lets old rows go a day after their event ends.
    r#"
CREATE TABLE event_reminders_shown (
    account_id    INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    calendar      TEXT NOT NULL,
    event         TEXT NOT NULL,
    starts_at     INTEGER NOT NULL,
    minutes       INTEGER NOT NULL,
    ends_at       INTEGER NOT NULL,
    shown_at      INTEGER NOT NULL,
    snoozed_until INTEGER,
    PRIMARY KEY (account_id, calendar, event, starts_at, minutes)
);
"#,
    // A held change waiting on its Undo toast, not yet in
    // `calendar_changes`. Only one change is held at a time, so
    // `account_id` alone is the key; a crash or a quit before the toast
    // closes leaves the row for the next start to queue, since no toast
    // survives to close over it. `steps` holds the change's
    // `series::Step`s as JSON.
    r#"
CREATE TABLE calendar_holds (
    account_id INTEGER PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE,
    steps      TEXT NOT NULL
);
"#,
    // The steps of one held change go out in order, each waiting on the
    // `seq` of the one before: a series split in two sends the cut of the
    // old series, then the new series, then the removals of later changed
    // occurrences. A step the provider turns down drops the steps after
    // it unsent. `prior_kind` and `prior_body` keep what a row held
    // before a waiting step folded into it, so dropping that step puts
    // the earlier edit back instead of losing it. `restores` is the old
    // series as it was before a split, on the new series' row: if the
    // provider turns that row down after taking the cut, the old series
    // gets its rules back. `calendar_holds.before` keeps the rows a held
    // change replaced, so a change queued after a restart still has them.
    r#"
ALTER TABLE calendar_changes ADD COLUMN waits_on INTEGER;
ALTER TABLE calendar_changes ADD COLUMN prior_kind TEXT;
ALTER TABLE calendar_changes ADD COLUMN prior_body TEXT;
ALTER TABLE calendar_changes ADD COLUMN restores TEXT;
ALTER TABLE calendar_holds ADD COLUMN before TEXT;
"#,
    // Whether the provider mails the guests about a queued or held
    // change. NULL tells them, as every change did before the person
    // could choose; 'nobody' keeps a move or a delete from them.
    r#"
ALTER TABLE calendar_changes ADD COLUMN notify TEXT;
ALTER TABLE calendar_holds ADD COLUMN notify TEXT;
"#,
    // Events Google sent without a zone of their own were filed in UTC
    // rather than their calendar's zone. A change read brings back only
    // what changed, so every calendar is read whole once more; the rows
    // stay until that read replaces them.
    r#"
UPDATE calendars SET sync_token = NULL;
"#,
    // The thread list marks each row that carries an invitation, and
    // looks invitations up by message. The table's key starts with the
    // uid, so without this each row read every invitation of its account.
    r#"
CREATE INDEX invitations_by_message ON invitations(account_id, message_id);
"#,
    // The organizer's version of each event (Google's `sequence`), which a
    // proposal for another time names. The rows already stored carry 0
    // until a whole read of each calendar replaces them.
    r#"
ALTER TABLE events ADD COLUMN sequence INTEGER NOT NULL DEFAULT 0;
UPDATE calendars SET sync_token = NULL;
"#,
    // Two choices the person makes about a calendar on this computer
    // alone, since the account may only read Google's calendar list:
    // whether the sidebar lists it, and a colour of their own in place
    // of Google's. A read of the list leaves both alone.
    r#"
ALTER TABLE calendars ADD COLUMN listed INTEGER NOT NULL DEFAULT 1;
ALTER TABLE calendars ADD COLUMN own_color TEXT;
"#,
    // What sort of entry each event is (Google's `eventType`: out of
    // office, focus time, a working location or a birthday), as JSON,
    // NULL for an ordinary event. Emptying the tokens makes the next read
    // take each calendar whole, so the rows already stored learn theirs.
    r#"
ALTER TABLE events ADD COLUMN kind TEXT;
UPDATE calendars SET sync_token = NULL;
"#,
    // How far back each calendar's copy reaches, so a range older than the
    // first read is fetched once and kept. Every calendar already read
    // began a year before its last read at the latest; that is close
    // enough, and a shorter reach only fetches a little twice.
    r#"
ALTER TABLE calendars ADD COLUMN reaches_back INTEGER;
UPDATE calendars SET reaches_back = synced_at - 31536000000
    WHERE sync_token IS NOT NULL AND synced_at IS NOT NULL;
"#,
    // Changes to an account's calendar list made here and not yet sent:
    // a new calendar, a new name or colour, hiding one from the list,
    // deleting one, and subscribing. `edit` holds the
    // `calendar::list::ListEdit` as JSON, in the order the person made
    // them. `provider_hidden` is the provider's own hidden flag as last
    // read, NULL until the first read after this migration, so a read
    // can tell a calendar hidden on another device since from one the
    // person hid only here.
    r#"
CREATE TABLE calendar_list_changes (
    seq        INTEGER PRIMARY KEY AUTOINCREMENT,
    account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    calendar   TEXT NOT NULL,
    edit       TEXT NOT NULL
);
ALTER TABLE calendars ADD COLUMN provider_hidden INTEGER;
"#,
    // The files linked to each event, as JSON, NULL while the copy has not
    // read them. A write of a row with NULL leaves Google's list alone, as
    // Google's guide asks of a client that starts sending attachments with
    // events it already keeps. Emptying the tokens makes the next read take
    // each calendar whole, so the rows already stored learn theirs.
    r#"
ALTER TABLE events ADD COLUMN attachments TEXT;
UPDATE calendars SET sync_token = NULL;
"#,
    // Where the person put each of an account's labels or folders among
    // its siblings in the sidebar, 0 first, NULL for one never moved.
    // Gmail and IMAP keep no order, so it lives here alone. The column
    // sits on the mailbox row, so a listing leaves it be and an IMAP
    // rename, which moves the row to its new id, takes it along.
    r#"
ALTER TABLE mailboxes ADD COLUMN position INTEGER;
"#,
    // Part 5. What serves an IMAP account beside its mail: the CalDAV and
    // CardDAV context URLs and the ManageSieve host that discovery found
    // or the person typed, with the user name that worked and whether the
    // person has said yes to a host outside the address's domain (`extra`,
    // JSON). The password is the account's IMAP one, in the keyring.
    //
    // Local rules are the neutral `Filter` as JSON, in the order the
    // person made them, for an account whose server runs no rules.
    // `rules_ran_until` is the newest INTERNALDATE the rules have looked
    // at; `local_rules_ran` holds the messages they ran on within an hour
    // of it, since INTERNALDATE has one-second steps and a burst of mail
    // shares one. Rows below the hour are pruned as the watermark moves.
    //
    // `rule_changes` holds changes to a ManageSieve account's rules made
    // while its server did not answer, sent in order once it does.
    r#"
CREATE TABLE account_services (
    account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    service    TEXT NOT NULL CHECK (service IN ('caldav', 'carddav', 'sieve')),
    url        TEXT NOT NULL,
    extra      TEXT NOT NULL DEFAULT '{}',
    PRIMARY KEY (account_id, service)
);
CREATE TABLE local_rules (
    account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    id         TEXT NOT NULL,
    position   INTEGER NOT NULL,
    filter     TEXT NOT NULL,
    PRIMARY KEY (account_id, id)
);
ALTER TABLE accounts ADD COLUMN rules_ran_until INTEGER;
CREATE TABLE local_rules_ran (
    account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    message_id TEXT NOT NULL,
    date       INTEGER NOT NULL,
    PRIMARY KEY (account_id, message_id)
);
CREATE TABLE rule_changes (
    seq        INTEGER PRIMARY KEY AUTOINCREMENT,
    account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    kind       TEXT NOT NULL CHECK (kind IN ('create', 'delete')),
    filter_id  TEXT NOT NULL,
    filter     TEXT
);
"#,
    // Part 6, POP3. `pop3_seen` holds each UIDL a POP3 account downloaded,
    // so a message deleted here is not fetched again while the server
    // still lists it; a row goes once the server stops listing it.
    // `remove_wanted` says the account's setting asks for a DELE, and
    // `removed` that a clean QUIT confirmed one; Leave on Server sets
    // neither. `pop3_failures` counts the RETRs a server refused per UIDL
    // that is not downloaded yet, with its last words.
    //
    // `local_messages` holds the raw bytes of mail that lives only here,
    // and goes with the message row (`local_messages_follow`, which a
    // migration rebuilding `messages` must create again).
    // `accounts.pop3_remove` is `never`, `downloaded` or `days`, with the
    // day count beside it. SQLite cannot
    // widen a CHECK in place, so `account_servers` is rebuilt to take a
    // 'pop3' role.
    r#"
CREATE TABLE pop3_seen (
    account_id    INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    uidl          TEXT NOT NULL,
    downloaded_at INTEGER NOT NULL,
    remove_wanted INTEGER NOT NULL DEFAULT 0,
    removed       INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (account_id, uidl)
);
CREATE TABLE pop3_failures (
    account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    uidl       TEXT NOT NULL,
    failures   INTEGER NOT NULL,
    last_error TEXT NOT NULL,
    PRIMARY KEY (account_id, uidl)
);
CREATE TABLE local_messages (
    account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    message_id TEXT NOT NULL,
    raw        BLOB NOT NULL,
    PRIMARY KEY (account_id, message_id)
);
CREATE TRIGGER local_messages_follow AFTER DELETE ON messages BEGIN
    DELETE FROM local_messages WHERE account_id = old.account_id AND message_id = old.id;
END;
ALTER TABLE accounts ADD COLUMN pop3_remove TEXT NOT NULL DEFAULT 'never'
    CHECK (pop3_remove IN ('never', 'downloaded', 'days'));
ALTER TABLE accounts ADD COLUMN pop3_remove_days INTEGER
    CHECK (pop3_remove_days IS NULL OR pop3_remove_days > 0);
CREATE TABLE account_servers_new (
    account_id         INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    role               TEXT NOT NULL CHECK (role IN ('imap', 'smtp', 'pop3')),
    host               TEXT NOT NULL,
    port               INTEGER NOT NULL,
    security           TEXT NOT NULL CHECK (security IN ('tls', 'starttls')),
    user_name          TEXT NOT NULL,
    pinned_certificate BLOB,
    PRIMARY KEY (account_id, role)
);
INSERT INTO account_servers_new SELECT account_id, role, host, port, security, user_name, pinned_certificate FROM account_servers;
DROP TABLE account_servers;
ALTER TABLE account_servers_new RENAME TO account_servers;
"#,
    // A POP3 account's first check takes the server's existing mail as old
    // mail. `pop3_first_check_done` is set once a check has dealt with
    // every message the server listed, so a first download cut short
    // carries on as a first check. An account that already holds downloaded
    // mail counts as done and does not start announcing it.
    r#"
ALTER TABLE accounts ADD COLUMN pop3_first_check_done INTEGER NOT NULL DEFAULT 0
    CHECK (pop3_first_check_done IN (0, 1));
UPDATE accounts SET pop3_first_check_done = 1
    WHERE EXISTS (SELECT 1 FROM pop3_seen WHERE pop3_seen.account_id = accounts.id);
"#,
    // A POP3 server may give a UIDL to a new message once the old one has
    // left it (RFC 1939 section 7), so a download's store id is
    // `pop3/<uidl>` only while that id is free. `pop3_seen.message_id`
    // names the message each UIDL brought, and a removal asked for by
    // message finds its row through it. Rows from before hold the old form.
    r#"
ALTER TABLE pop3_seen ADD COLUMN message_id TEXT;
UPDATE pop3_seen SET message_id = 'pop3/' || uidl;
CREATE INDEX pop3_seen_message ON pop3_seen (account_id, message_id);
"#,
    // Why a POP3 message did not download, as a code the window translates
    // when it shows it: the server refused it (`last_error` holds its
    // words), it is over the size Penguin Mail reads, its answer could not
    // be read, or the connection dropped during it. `sender` and `subject`
    // name the message once a `TOP` has read its headers. Over-size rows
    // from before held translated words, in English or Portuguese.
    r#"
ALTER TABLE pop3_failures ADD COLUMN reason TEXT NOT NULL DEFAULT 'refused'
    CHECK (reason IN ('refused', 'too_large', 'unreadable', 'dropped'));
ALTER TABLE pop3_failures ADD COLUMN sender TEXT;
ALTER TABLE pop3_failures ADD COLUMN subject TEXT;
UPDATE pop3_failures SET reason = 'too_large', last_error = ''
    WHERE last_error IN ('The message is larger than Penguin Mail downloads.',
                         'A mensagem é maior do que o Penguin Mail transfere.');
"#,
    // Why the last search found no calendar or contacts server for an
    // account: the server refused the login, nothing answered as one, or
    // nothing could be reached. Preferences words its line by it.
    r#"
CREATE TABLE service_misses (
    account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    service    TEXT NOT NULL CHECK (service IN ('caldav', 'carddav')),
    reason     TEXT NOT NULL CHECK (reason IN ('refused', 'not_found', 'unreachable')),
    PRIMARY KEY (account_id, service)
);
"#,
    // What the person answered when offered to save a sent message's new
    // recipients to the sending account's contacts. An address with a row
    // is not offered again for that account. `email` is lower case.
    r#"
CREATE TABLE contact_offers (
    account_id  INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    email       TEXT NOT NULL,
    answer      TEXT NOT NULL CHECK (answer IN ('declined', 'saved')),
    answered_at INTEGER NOT NULL,
    PRIMARY KEY (account_id, email)
);
"#,
    // The sync window, in days, an account's stored mail was loaded for
    // (0 for all mail, NULL until the account first runs under this
    // version), so a longer window brings older mail in and a shorter one
    // prunes at once. `backfill_extends` marks a backfill that lengthens
    // the window over mail already stored, which keeps what it holds.
    r#"
ALTER TABLE accounts ADD COLUMN window_days INTEGER;
ALTER TABLE accounts ADD COLUMN backfill_extends INTEGER NOT NULL DEFAULT 0;
"#,
    // A JMAP account's session URL, how it signs in (the account password
    // over Basic, with the user name Basic sends when it is not the
    // address, or a token over Bearer), whether its mail takes labels,
    // from the session's maxMailboxesPerEmail, and the capabilities the
    // session offered, as a JSON array, both read at sign-in. The password
    // or token lives in the keyring and never here.
    r#"
CREATE TABLE jmap_accounts (
    account_id   INTEGER PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE,
    session_url  TEXT NOT NULL,
    auth         TEXT NOT NULL CHECK (auth IN ('basic', 'bearer')),
    user_name    TEXT,
    labels       INTEGER NOT NULL DEFAULT 1,
    capabilities TEXT NOT NULL DEFAULT '[]'
);
"#,
    // A Send Later message the server holds names its hold, so the outbox
    // asks the server about it instead of sending it. A cached body keeps
    // the read receipt its sender asked for and the receipt it is. The
    // person's answer to a receipt asked for is kept here, since Gmail and
    // Outlook have no keyword for it.
    r#"
ALTER TABLE outbox ADD COLUMN held TEXT;
CREATE UNIQUE INDEX outbox_by_hold ON outbox(account_id, held) WHERE held IS NOT NULL;
ALTER TABLE bodies ADD COLUMN receipt_to TEXT;
ALTER TABLE bodies ADD COLUMN read_report TEXT;
CREATE TABLE receipts (
    account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    message_id TEXT NOT NULL,
    answered   TEXT NOT NULL CHECK (answered IN ('sent', 'declined')),
    at         INTEGER NOT NULL,
    PRIMARY KEY (account_id, message_id)
);
"#,
    // A JMAP account may sign in with OAuth: its client id, which a server
    // with dynamic registration made for it, and the token endpoint its
    // refreshes go to. SQLite cannot widen a CHECK in place, so the table
    // is rebuilt with every row copied across; nothing references it. The
    // new columns are nullable, so an older app still reads the table. The
    // tokens and the client secret live in the keyring and never here.
    r#"
CREATE TABLE jmap_accounts_new (
    account_id      INTEGER PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE,
    session_url     TEXT NOT NULL,
    auth            TEXT NOT NULL CHECK (auth IN ('basic', 'bearer', 'oauth')),
    user_name       TEXT,
    labels          INTEGER NOT NULL DEFAULT 1,
    capabilities    TEXT NOT NULL DEFAULT '[]',
    oauth_client_id TEXT,
    oauth_token_url TEXT
);
INSERT INTO jmap_accounts_new (account_id, session_url, auth, user_name, labels, capabilities)
    SELECT account_id, session_url, auth, user_name, labels, capabilities FROM jmap_accounts;
DROP TABLE jmap_accounts;
ALTER TABLE jmap_accounts_new RENAME TO jmap_accounts;
"#,
    // Every message's Message-ID, not only those threaded here: a read
    // receipt names the message it answers, and finding that copy in Sent
    // otherwise walks the whole mailbox. Adds an index; changes no row.
    r#"
CREATE INDEX messages_by_msgid ON messages(account_id, rfc822_msgid);
"#,
    // An invitation names its event by iCalendar UID, which the calendar
    // reads with any case, so finding the event walked every event of the
    // account. Adds an index on the lower-case UID; changes no row.
    r#"
CREATE INDEX events_by_uid ON events(account_id, lower(uid));
"#,
    // The recipient suggestions count correspondents from every message.
    // `correspondents` holds that tally as counted up to message row
    // `counted_row`, and the writer brings it up to date when idle
    // (`contacts::catch_up`), so nothing stays in memory between reads. A
    // change to a row it already counted marks it `stale`, and the next
    // catch-up counts every row again; a row past `counted_row` needs no
    // mark, since no tally holds it yet. The table is derived, so it starts
    // empty and stale, and it travels with the file.
    //
    // The tally keys on the messages table's implicit rowid. A VACUUM may
    // renumber it, and a migration that rebuilds `messages` renumbers it
    // and drops its triggers (these and `local_messages_follow`): either
    // must recreate the triggers and set `stale = 1, counted_row = 0`.
    r#"
CREATE TABLE contact_marks (
    id          INTEGER PRIMARY KEY CHECK (id = 1),
    stale       INTEGER NOT NULL DEFAULT 1,
    counted_row INTEGER NOT NULL DEFAULT 0
);
INSERT INTO contact_marks (id) VALUES (1);
CREATE TABLE correspondents (
    key       TEXT PRIMARY KEY,
    email     TEXT NOT NULL,
    name      TEXT,
    score     INTEGER NOT NULL,
    last_seen INTEGER NOT NULL
) WITHOUT ROWID;
CREATE TRIGGER contacts_message_gone AFTER DELETE ON messages
WHEN OLD.rowid <= (SELECT counted_row FROM contact_marks)
BEGIN
    UPDATE contact_marks SET stale = 1, counted_row = 0;
END;
CREATE TRIGGER contacts_message_changed AFTER UPDATE OF from_name, from_addr, to_addrs, cc_addrs, date ON messages
WHEN (OLD.from_name IS NOT NEW.from_name OR OLD.from_addr IS NOT NEW.from_addr
    OR OLD.to_addrs IS NOT NEW.to_addrs OR OLD.cc_addrs IS NOT NEW.cc_addrs OR OLD.date IS NOT NEW.date)
    AND NEW.rowid <= (SELECT counted_row FROM contact_marks)
BEGIN
    UPDATE contact_marks SET stale = 1, counted_row = 0;
END;
CREATE TRIGGER contacts_sent_filed AFTER INSERT ON message_mailboxes
WHEN EXISTS (SELECT 1 FROM mailboxes WHERE key = NEW.mailbox AND role = 'sent')
    AND (SELECT rowid FROM messages WHERE account_id = NEW.account_id AND id = NEW.message_id)
        <= (SELECT counted_row FROM contact_marks)
BEGIN
    UPDATE contact_marks SET stale = 1, counted_row = 0;
END;
CREATE TRIGGER contacts_sent_unfiled AFTER DELETE ON message_mailboxes
WHEN EXISTS (SELECT 1 FROM mailboxes WHERE key = OLD.mailbox AND role = 'sent')
    AND (SELECT rowid FROM messages WHERE account_id = OLD.account_id AND id = OLD.message_id)
        <= (SELECT counted_row FROM contact_marks)
BEGIN
    UPDATE contact_marks SET stale = 1, counted_row = 0;
END;
CREATE TRIGGER contacts_filing_moved AFTER UPDATE ON message_mailboxes
WHEN (SELECT counted_row FROM contact_marks) > 0
BEGIN
    UPDATE contact_marks SET stale = 1, counted_row = 0;
END;
CREATE TRIGGER contacts_sent_role AFTER UPDATE OF role ON mailboxes
WHEN (OLD.role IS 'sent') <> (NEW.role IS 'sent') AND (SELECT counted_row FROM contact_marks) > 0
BEGIN
    UPDATE contact_marks SET stale = 1, counted_row = 0;
END;
CREATE TRIGGER contacts_sent_gone AFTER DELETE ON mailboxes
WHEN OLD.role IS 'sent' AND (SELECT counted_row FROM contact_marks) > 0
BEGIN
    UPDATE contact_marks SET stale = 1, counted_row = 0;
END;
"#,
    // A deleted message used to mark the correspondents tally stale, and the
    // next catch-up counted every message again on the writer thread. Now
    // the delete leaves what it counted in `contact_gone`, and the catch-up
    // takes it off the tally. A deletion the tally cannot undo (one that
    // may have decided a name or a last date), or more than 5000 waiting,
    // still marks it stale. The delete runs BEFORE the row goes, while its
    // Sent filings still exist. When the deleted row is the last one
    // counted, `counted_row` steps back to the row before it, since SQLite
    // gives the next new message that number again.
    r#"
CREATE TABLE contact_gone (
    seq       INTEGER PRIMARY KEY,
    from_name TEXT,
    from_addr TEXT,
    to_addrs  TEXT,
    cc_addrs  TEXT,
    date      INTEGER NOT NULL,
    sent      INTEGER NOT NULL
);
DROP TRIGGER contacts_message_gone;
CREATE TRIGGER contacts_message_gone BEFORE DELETE ON messages
WHEN OLD.rowid <= (SELECT counted_row FROM contact_marks)
    AND (SELECT stale FROM contact_marks) = 0
    AND (SELECT coalesce(max(seq) - min(seq), 0) FROM contact_gone) < 5000
BEGIN
    INSERT INTO contact_gone (from_name, from_addr, to_addrs, cc_addrs, date, sent)
    VALUES (OLD.from_name, OLD.from_addr, OLD.to_addrs, OLD.cc_addrs, OLD.date,
        EXISTS (SELECT 1 FROM message_mailboxes f JOIN mailboxes b ON b.key = f.mailbox
            WHERE f.account_id = OLD.account_id AND f.message_id = OLD.id AND b.role = 'sent'));
    UPDATE contact_marks SET counted_row =
        (SELECT coalesce(max(rowid), 0) FROM messages WHERE rowid < OLD.rowid)
    WHERE counted_row = OLD.rowid;
END;
CREATE TRIGGER contacts_message_gone_many BEFORE DELETE ON messages
WHEN OLD.rowid <= (SELECT counted_row FROM contact_marks)
    AND ((SELECT stale FROM contact_marks) = 1
        OR (SELECT coalesce(max(seq) - min(seq), 0) FROM contact_gone) >= 5000)
BEGIN
    UPDATE contact_marks SET stale = 1, counted_row = 0;
END;
"#,
    // `contact_gone.sent` held whether a deleted message was filed in Sent,
    // but a recount counts a message once for each Sent folder it is filed
    // in, so the delete must take that many weights off. It now holds the
    // number of Sent filings; the 0 and 1 already kept mean the same as
    // before. A delete also now leaves its count while a recount runs, when
    // the row was one the recount already passed, rather than sending the
    // recount back to the start; only more than 5000 waiting does that.
    r#"
DROP TRIGGER contacts_message_gone;
DROP TRIGGER contacts_message_gone_many;
CREATE TRIGGER contacts_message_gone BEFORE DELETE ON messages
WHEN OLD.rowid <= (SELECT counted_row FROM contact_marks)
    AND (SELECT coalesce(max(seq) - min(seq), 0) FROM contact_gone) < 5000
BEGIN
    INSERT INTO contact_gone (from_name, from_addr, to_addrs, cc_addrs, date, sent)
    VALUES (OLD.from_name, OLD.from_addr, OLD.to_addrs, OLD.cc_addrs, OLD.date,
        (SELECT count(*) FROM message_mailboxes f JOIN mailboxes b ON b.key = f.mailbox
            WHERE f.account_id = OLD.account_id AND f.message_id = OLD.id AND b.role = 'sent'));
    UPDATE contact_marks SET counted_row =
        (SELECT coalesce(max(rowid), 0) FROM messages WHERE rowid < OLD.rowid)
    WHERE counted_row = OLD.rowid;
END;
CREATE TRIGGER contacts_message_gone_many BEFORE DELETE ON messages
WHEN OLD.rowid <= (SELECT counted_row FROM contact_marks)
    AND (SELECT coalesce(max(seq) - min(seq), 0) FROM contact_gone) >= 5000
BEGIN
    UPDATE contact_marks SET stale = 1, counted_row = 0;
END;
"#,
    // A filing that moved marked the tally stale whatever the folders were.
    // Only a move into or out of a Sent folder changes what it counts, and
    // only for a message it already counted, as the other filing triggers
    // check.
    r#"
DROP TRIGGER contacts_filing_moved;
CREATE TRIGGER contacts_filing_moved AFTER UPDATE ON message_mailboxes
WHEN (EXISTS (SELECT 1 FROM mailboxes WHERE key = OLD.mailbox AND role = 'sent')
        OR EXISTS (SELECT 1 FROM mailboxes WHERE key = NEW.mailbox AND role = 'sent'))
    AND (SELECT rowid FROM messages WHERE account_id = OLD.account_id AND id = OLD.message_id)
        <= (SELECT counted_row FROM contact_marks)
BEGIN
    UPDATE contact_marks SET stale = 1, counted_row = 0;
END;
"#,
    // Where a Gmail account's mail comes from: the Gmail API or Gmail's
    // IMAP and SMTP. Only Gmail rows read it.
    "ALTER TABLE accounts ADD COLUMN mail_route TEXT NOT NULL DEFAULT 'gmail_api';",
    // The Online Accounts account a Gmail account linked through the
    // desktop reads its mail with. It is kept to find the account again;
    // the address finds it when Online Accounts gives it a new id.
    "ALTER TABLE accounts ADD COLUMN goa_id TEXT;",
    // A shared mailbox has its own mail but uses its owner's sign-in.
    // Remove attached mailboxes before their owner, so none lose credentials.
    r#"
CREATE TABLE microsoft_shared (
    account_id INTEGER PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE,
    owner_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE RESTRICT,
    CHECK (account_id != owner_id)
);
"#,
    // Retire refresh callbacks after a sign-in or removal, even if an
    // account id is reused for the same address.
    "ALTER TABLE accounts ADD COLUMN microsoft_session TEXT;",
    // An IMAP account shows only the folders the person subscribes to,
    // as Thunderbird does, unless this asks for every folder.
    "ALTER TABLE accounts ADD COLUMN all_folders INTEGER NOT NULL DEFAULT 0;",
    "ALTER TABLE contacts ADD COLUMN details TEXT NOT NULL DEFAULT '{}';",
    // Old cursors describe the smaller set of contact fields. Keep the
    // cached cards until a complete read of the expanded fields succeeds.
    "UPDATE contact_books SET sync_token = NULL, synced_at = 0;",
    // Two contacts in different accounts that the person said are one
    // human. Neither contact changes; All contacts shows them as one row.
    // `shown_a` says whose name the row uses. No foreign key to `contacts`:
    // a refresh replaces those rows, and a link must outlive that.
    r#"
CREATE TABLE IF NOT EXISTS contact_links (
    account_a  INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    resource_a TEXT NOT NULL,
    account_b  INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    resource_b TEXT NOT NULL,
    shown_a    INTEGER NOT NULL DEFAULT 1,
    PRIMARY KEY (account_a, resource_a, account_b, resource_b)
);
"#,
    // Groups a server cannot keep, held on this computer beside the
    // contact. Google's CardDAV drops CATEGORIES, so its contacts' groups
    // live here. No foreign key to `contacts`, for the reason of the links.
    r#"
CREATE TABLE IF NOT EXISTS contact_local_groups (
    account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    resource   TEXT NOT NULL,
    name       TEXT NOT NULL,
    PRIMARY KEY (account_id, resource, name)
);
"#,
    // What mail says about a stay, a trip, an order, a bill or an account,
    // read on this computer. One row per booking, keyed by its kind, the
    // sender's domain and the sender's reference, so a later mail changes
    // the one row. The body is the whole booking as JSON and nothing queries
    // inside it; `brief` is the small part a list row reads. `booking_events`
    // and `leg_status` wait for the calendar link and the flight status.
    r#"
CREATE TABLE IF NOT EXISTS bookings (
    id           INTEGER PRIMARY KEY,
    account_id   INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    kind         TEXT NOT NULL,
    sender       TEXT NOT NULL,
    reference    TEXT NOT NULL,
    state        TEXT NOT NULL,
    source       TEXT NOT NULL,
    verified     INTEGER NOT NULL,
    body         TEXT NOT NULL,
    before       TEXT,
    brief        TEXT NOT NULL,
    starts_at    INTEGER,
    ends_at      INTEGER,
    version_at   INTEGER NOT NULL,
    cancelled_at INTEGER,
    hidden       INTEGER NOT NULL DEFAULT 0,
    UNIQUE (account_id, kind, sender, reference)
);
CREATE TABLE IF NOT EXISTS booking_messages (
    account_id INTEGER NOT NULL,
    message_id TEXT NOT NULL,
    booking_id INTEGER NOT NULL REFERENCES bookings(id) ON DELETE CASCADE,
    position   INTEGER NOT NULL,
    PRIMARY KEY (account_id, message_id, booking_id)
);
CREATE INDEX IF NOT EXISTS booking_messages_by_booking ON booking_messages(booking_id);
CREATE TABLE IF NOT EXISTS booking_events (
    booking_id INTEGER NOT NULL REFERENCES bookings(id) ON DELETE CASCADE,
    part       TEXT NOT NULL,
    account_id INTEGER NOT NULL,
    calendar   TEXT NOT NULL,
    uid        TEXT NOT NULL,
    PRIMARY KEY (booking_id, part)
);
CREATE TABLE IF NOT EXISTS booking_reads (
    account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    message_id TEXT NOT NULL,
    outcome    TEXT NOT NULL,
    tries      INTEGER NOT NULL DEFAULT 0,
    read_at    INTEGER NOT NULL,
    PRIMARY KEY (account_id, message_id)
);
CREATE TABLE IF NOT EXISTS leg_status (
    booking_id INTEGER NOT NULL REFERENCES bookings(id) ON DELETE CASCADE,
    leg        TEXT NOT NULL,
    source     TEXT NOT NULL,
    status     TEXT NOT NULL,
    checked_at INTEGER NOT NULL,
    calls      INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (booking_id, leg, source)
);
"#,
    // The wrapper a message arrived in, and what its receiving server's
    // headers said about its transport and sender (`domain::security`, two
    // bits a check), kept on the message so the list can mark it, and so
    // they outlive the cached body they were read from. Only a body read
    // gives the second, so older messages have none until opened.
    r#"
ALTER TABLE messages ADD COLUMN protection TEXT;
ALTER TABLE messages ADD COLUMN security INTEGER;
UPDATE messages SET protection = b.protection FROM bodies b
    WHERE b.account_id = messages.account_id AND b.message_id = messages.id
      AND b.protection IS NOT NULL;
"#,
    // The version of a booking its calendar events were last filed from,
    // so a card knows when a later mail makes Update Calendar the answer,
    // and where each event sits in the calendar's copy. Outlook reads an
    // event back under its own UID, so the card finds it by id, and keeps
    // the UID only to file the event again.
    r#"
ALTER TABLE booking_events ADD COLUMN synced_at INTEGER NOT NULL DEFAULT 0;
ALTER TABLE booking_events ADD COLUMN event_id TEXT NOT NULL DEFAULT '';
ALTER TABLE booking_events ADD COLUMN event_start INTEGER NOT NULL DEFAULT 0;
"#,
    // Server certificates the person accepted, one row per account, host
    // and port: the SHA-256 of the exact certificate, as 64 hex digits.
    // Not secrets, so they live beside the account and go with it.
    r#"
CREATE TABLE account_certificates (
    account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    host       TEXT NOT NULL,
    port       INTEGER NOT NULL,
    sha256     TEXT NOT NULL,
    PRIMARY KEY (account_id, host, port)
);
"#,
    // An Exchange account's EWS address and the user name the server took at
    // the last sign-in. The password lives in the keyring and never here.
    r#"
CREATE TABLE ews_accounts (
    account_id INTEGER PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE,
    url        TEXT NOT NULL,
    user_name  TEXT NOT NULL
);
"#,
    "ALTER TABLE calendars ADD COLUMN supports_teams INTEGER NOT NULL DEFAULT 0;",
    "ALTER TABLE calendars ADD COLUMN supports_meet INTEGER NOT NULL DEFAULT 0;",
    // The date of the newest message of a thread that sits in a Sent
    // mailbox, 0 for a thread with none. The Sent list sorts and dates its
    // threads by it, so a reply from someone else does not move your own
    // mail down the list.
    r#"
ALTER TABLE threads ADD COLUMN sent_at INTEGER NOT NULL DEFAULT 0;
UPDATE threads SET sent_at = COALESCE((
    SELECT MAX(m.date) FROM messages m
    JOIN message_mailboxes l ON l.account_id = m.account_id AND l.message_id = m.id
    JOIN mailboxes b ON b.key = l.mailbox
    WHERE m.account_id = threads.account_id AND m.thread_id = threads.id AND b.role = 'sent'), 0);
CREATE INDEX threads_by_sent_order ON threads(sent_at DESC, account_id, id) WHERE sent_at > 0;
"#,
    // Calendars subscribed to by link: the link, what the last fetch left
    // for the next one to send, and why it failed. The calendar and its
    // events are stored as any calendar's.
    r#"
CREATE TABLE feeds (
    account_id    INTEGER NOT NULL,
    calendar      TEXT NOT NULL,
    url           TEXT NOT NULL,
    named         INTEGER NOT NULL DEFAULT 0,
    etag          TEXT,
    last_modified TEXT,
    fetched_at    INTEGER,
    interval_secs INTEGER,
    error         TEXT,
    PRIMARY KEY (account_id, calendar),
    FOREIGN KEY (account_id, calendar) REFERENCES calendars(account_id, id) ON DELETE CASCADE
);
"#,
    // Two accounts may share an address when at most one of them has mail:
    // a Google account added for its calendar and contacts beside an IMAP
    // account at the same address. `email` stops being UNIQUE for that, which
    // SQLite can only do by rebuilding the table, so this one runs with
    // foreign keys off (see `migrate`) and checks them before it commits.
    // A partial unique index keeps one mail account per address, and
    // the same index refuses a later switch of `mail_off` to 0 that
    // would make two. The three choices name another account and clear
    // when it goes: where an accepted invitation is saved (account and
    // calendar) and which account's contacts a message's new recipients
    // are saved to. NULL means the account's own.
    r#"-- foreign keys off
CREATE TABLE accounts_new (
    id              INTEGER PRIMARY KEY,
    email           TEXT NOT NULL,
    state           TEXT NOT NULL DEFAULT 'bootstrapping',
    backfill_cursor TEXT,
    backfill_done   INTEGER NOT NULL DEFAULT 0,
    sync_gen        INTEGER NOT NULL DEFAULT 1,
    added_at        INTEGER NOT NULL,
    checked_at      INTEGER,
    oauth_client    TEXT NOT NULL DEFAULT 'built_in',
    provider        TEXT NOT NULL DEFAULT 'gmail',
    sync_state      TEXT,
    provider_name   TEXT,
    granted_scopes  TEXT,
    asked_scopes    TEXT,
    rules_ran_until INTEGER,
    pop3_remove     TEXT NOT NULL DEFAULT 'never'
        CHECK (pop3_remove IN ('never', 'downloaded', 'days')),
    pop3_remove_days INTEGER
        CHECK (pop3_remove_days IS NULL OR pop3_remove_days > 0),
    pop3_first_check_done INTEGER NOT NULL DEFAULT 0
        CHECK (pop3_first_check_done IN (0, 1)),
    window_days     INTEGER,
    backfill_extends INTEGER NOT NULL DEFAULT 0,
    mail_route      TEXT NOT NULL DEFAULT 'gmail_api',
    goa_id          TEXT,
    microsoft_session TEXT,
    all_folders     INTEGER NOT NULL DEFAULT 0,
    mail_off        INTEGER NOT NULL DEFAULT 0 CHECK (mail_off IN (0, 1)),
    invitation_calendar_account INTEGER REFERENCES accounts(id) ON DELETE SET NULL,
    invitation_calendar TEXT,
    contacts_account INTEGER REFERENCES accounts(id) ON DELETE SET NULL
);
INSERT INTO accounts_new (id, email, state, backfill_cursor, backfill_done, sync_gen, added_at,
    checked_at, oauth_client, provider, sync_state, provider_name, granted_scopes, asked_scopes,
    rules_ran_until, pop3_remove, pop3_remove_days, pop3_first_check_done, window_days,
    backfill_extends, mail_route, goa_id, microsoft_session, all_folders)
SELECT id, email, state, backfill_cursor, backfill_done, sync_gen, added_at,
    checked_at, oauth_client, provider, sync_state, provider_name, granted_scopes, asked_scopes,
    rules_ran_until, pop3_remove, pop3_remove_days, pop3_first_check_done, window_days,
    backfill_extends, mail_route, goa_id, microsoft_session, all_folders
FROM accounts;
DROP TABLE accounts;
ALTER TABLE accounts_new RENAME TO accounts;
CREATE UNIQUE INDEX accounts_mail_address ON accounts(email) WHERE mail_off = 0;
CREATE INDEX accounts_by_address ON accounts(email);
"#,
    // A message stored when Send is pressed waits out its Undo delay in the
    // table, so quitting or crashing in that time leaves it for the next
    // start to send. While this is set, no list or count shows the row.
    r#"
ALTER TABLE outbox ADD COLUMN undoing INTEGER NOT NULL DEFAULT 0;
"#,
    // Tasks kept on this computer: lists, tasks and their steps. A task made
    // from a message keeps the sender, subject and snippet, so it still says
    // where it came from after the message or its account is gone;
    // `account_id` is the only part that clears. `due` is an ISO date,
    // `remind` is HH:MM and `reminded` the date a reminder last went up.
    // `repeat_from` is the day a repeat started from, so a monthly task on the
    // 31st comes back on the 31st after a short month. Ids are never reused,
    // so putting a deleted task back cannot overwrite a newer one.
    r#"
CREATE TABLE task_lists (
    id       INTEGER PRIMARY KEY AUTOINCREMENT,
    name     TEXT NOT NULL,
    color    TEXT NOT NULL,
    position INTEGER NOT NULL
);
CREATE TABLE tasks (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    list_id       INTEGER NOT NULL REFERENCES task_lists(id) ON DELETE CASCADE,
    title         TEXT NOT NULL,
    notes         TEXT NOT NULL DEFAULT '',
    due           TEXT,
    remind        TEXT,
    repeat        TEXT CHECK (repeat IS NULL OR repeat IN ('daily', 'weekly', 'monthly', 'yearly')),
    done_at       INTEGER,
    created_at    INTEGER NOT NULL,
    account_id    INTEGER REFERENCES accounts(id) ON DELETE SET NULL,
    thread_id     TEXT,
    message_id    TEXT,
    from_name     TEXT,
    from_email    TEXT,
    subject       TEXT,
    snippet       TEXT,
    done_on_reply INTEGER NOT NULL DEFAULT 0,
    reminded      TEXT,
    repeat_from   TEXT,
    sent_at       INTEGER,
    outgoing      INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX tasks_by_list ON tasks(list_id);
CREATE INDEX tasks_by_due ON tasks(due) WHERE due IS NOT NULL;
CREATE INDEX tasks_by_thread ON tasks(account_id, thread_id) WHERE thread_id IS NOT NULL;
CREATE TABLE task_steps (
    id       INTEGER PRIMARY KEY AUTOINCREMENT,
    task_id  INTEGER NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    title    TEXT NOT NULL,
    done     INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX task_steps_by_task ON task_steps(task_id, position);
"#,
    // Who organized the event a stored invitation row is about, so a mail
    // about the same UID from anyone else cannot take the row over.
    r#"
ALTER TABLE invitations ADD COLUMN organizer TEXT NOT NULL DEFAULT '';
"#,
    // The date of the newest draft of a thread, 0 for one with none, which
    // the Drafts list sorts by, and of the newest message received, for the
    // Last Received order. A thread with no mail received keeps the date of
    // its newest message there. A draft no longer counts as the newest
    // message of a thread that holds others, so writing a reply does not
    // move the conversation.
    r#"
ALTER TABLE threads ADD COLUMN draft_at INTEGER NOT NULL DEFAULT 0;
ALTER TABLE threads ADD COLUMN received_at INTEGER NOT NULL DEFAULT 0;
UPDATE threads SET draft_at = COALESCE((
    SELECT MAX(m.date) FROM messages m
    JOIN message_mailboxes l ON l.account_id = m.account_id AND l.message_id = m.id
    JOIN mailboxes b ON b.key = l.mailbox
    WHERE m.account_id = threads.account_id AND m.thread_id = threads.id AND b.role = 'drafts'), 0);
UPDATE threads SET (last_message_at, snippet, from_display, from_email) = (
    SELECT m.date, m.snippet, COALESCE(m.from_name, m.from_addr, ''), COALESCE(m.from_addr, '')
    FROM messages m WHERE m.account_id = threads.account_id AND m.thread_id = threads.id
    ORDER BY EXISTS (SELECT 1 FROM message_mailboxes l JOIN mailboxes b ON b.key = l.mailbox
                     WHERE l.account_id = m.account_id AND l.message_id = m.id
                     AND b.role = 'drafts'), m.date DESC, m.id DESC LIMIT 1)
WHERE draft_at > 0 AND EXISTS (SELECT 1 FROM messages m
    WHERE m.account_id = threads.account_id AND m.thread_id = threads.id);
UPDATE threads SET received_at = COALESCE((
    SELECT MAX(m.date) FROM messages m
    WHERE m.account_id = threads.account_id AND m.thread_id = threads.id
    AND (EXISTS (SELECT 1 FROM message_mailboxes l JOIN mailboxes b ON b.key = l.mailbox
                 WHERE l.account_id = m.account_id AND l.message_id = m.id AND b.role = 'inbox')
         OR NOT (EXISTS (SELECT 1 FROM message_mailboxes l JOIN mailboxes b ON b.key = l.mailbox
                         WHERE l.account_id = m.account_id AND l.message_id = m.id
                         AND b.role IN ('sent', 'drafts'))
                 OR COALESCE(lower(m.from_addr) = (SELECT lower(email) FROM accounts
                                                   WHERE id = m.account_id), 0)))),
    last_message_at);
CREATE INDEX threads_by_draft_order ON threads(draft_at DESC, account_id, id) WHERE draft_at > 0;
CREATE INDEX threads_by_received_order ON threads(received_at DESC, account_id, id);
"#,
    // Outlook sends a draft under the id it had, and Sent kept the text and
    // files stored while it was a draft. Those are read again on the next
    // opening, and so are the ones a refetch marked as having files that
    // the kept text does not list.
    r#"
CREATE TEMP TABLE sent_as_draft AS
SELECT m.account_id, m.id, m.thread_id FROM messages m
JOIN accounts a ON a.id = m.account_id AND a.provider = 'microsoft'
WHERE EXISTS (SELECT 1 FROM message_mailboxes l JOIN mailboxes b ON b.key = l.mailbox
              WHERE l.account_id = m.account_id AND l.message_id = m.id AND b.role = 'sent')
AND (EXISTS (SELECT 1 FROM message_keywords k WHERE k.account_id = m.account_id
             AND k.message_id = m.id AND k.keyword = '$draft')
     OR (m.has_attachments
         AND EXISTS (SELECT 1 FROM bodies t WHERE t.account_id = m.account_id AND t.message_id = m.id)
         AND NOT EXISTS (SELECT 1 FROM attachments f
         WHERE f.account_id = m.account_id AND f.message_id = m.id)));
DELETE FROM attachments WHERE (account_id, message_id) IN (SELECT account_id, id FROM sent_as_draft);
DELETE FROM bodies WHERE (account_id, message_id) IN (SELECT account_id, id FROM sent_as_draft);
UPDATE threads SET whole = 0 WHERE (account_id, id) IN (SELECT account_id, thread_id FROM sent_as_draft);
DELETE FROM message_keywords WHERE keyword = '$draft'
AND (account_id, message_id) IN (SELECT account_id, id FROM sent_as_draft);
DROP TABLE sent_as_draft;
"#,
    // A Google calendar the person switched off in Online Accounts. Its
    // events stay stored, for when it is switched on again, and no view
    // reads them.
    "ALTER TABLE accounts ADD COLUMN calendar_off INTEGER NOT NULL DEFAULT 0 CHECK (calendar_off IN (0, 1));",
    // The All Attachments page. A row of `attachments` now outlives its
    // body, `drawn` says the HTML draws the picture (unknown until the
    // message is read or looked through again), `thumb` holds a small
    // copy of a picture seen here, and `files_tries` follows the look
    // through older mail: NULL not yet, -1 done, then failures.
    r#"
ALTER TABLE attachments ADD COLUMN drawn INTEGER;
ALTER TABLE attachments ADD COLUMN thumb BLOB;
ALTER TABLE messages ADD COLUMN files_tries INTEGER;
CREATE INDEX messages_to_look_through ON messages(account_id, date DESC)
    WHERE has_attachments = 1 AND (files_tries IS NULL OR files_tries > 0);
"#,
    // What the Privacy page counts. A message is remembered by its id
    // alone, so that it counts once.
    r#"
CREATE TABLE privacy_counts (
    kind  TEXT PRIMARY KEY CHECK (kind IN ('pictures', 'links', 'receipts')),
    count INTEGER NOT NULL DEFAULT 0
) WITHOUT ROWID;
CREATE TABLE privacy_since (id INTEGER PRIMARY KEY CHECK (id = 1), at INTEGER NOT NULL);
CREATE TABLE pictures_held (
    account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    message_id TEXT NOT NULL,
    loaded     INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (account_id, message_id)
) WITHOUT ROWID;
CREATE TABLE receipts_held (
    account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    message_id TEXT NOT NULL,
    PRIMARY KEY (account_id, message_id)
) WITHOUT ROWID;
-- A trigger, not a foreign key: a file opened from disk and a queued send
-- count too, and neither has a message row. The totals stay.
CREATE TRIGGER privacy_message_gone AFTER DELETE ON messages BEGIN
    DELETE FROM pictures_held WHERE account_id = old.account_id AND message_id = old.id;
    DELETE FROM receipts_held WHERE account_id = old.account_id AND message_id = old.id;
END;
"#,
    // What the sender warnings read (`sender_facts`). Pruning, a sweep and
    // a recount of the tally leave these alone, so whom the person knows
    // outlasts the mail that told it: a row only gains. Each address by
    // account, whether it was written to and when it first wrote, and each
    // domain with whether it was written to and wrote back. The tally is
    // counted again to fill them. `known_senders` holds the addresses the
    // person said they know.
    r#"
CREATE TABLE sender_history (
    address        TEXT NOT NULL,
    account_id     INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    email          TEXT NOT NULL,
    name_key       TEXT,
    domain         TEXT NOT NULL,
    written        INTEGER NOT NULL,
    first_received INTEGER,
    last_seen      INTEGER NOT NULL,
    PRIMARY KEY (address, account_id)
) WITHOUT ROWID;
CREATE INDEX sender_history_by_name ON sender_history(name_key)
    WHERE written AND name_key IS NOT NULL;
CREATE INDEX sender_history_by_domain ON sender_history(domain, last_seen) WHERE written;
CREATE TABLE sender_domains (
    domain          TEXT NOT NULL,
    account_id      INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    suffix          TEXT NOT NULL,
    skeleton        TEXT NOT NULL,
    skeleton_length INTEGER NOT NULL,
    length          INTEGER NOT NULL,
    written         INTEGER NOT NULL,
    received        INTEGER NOT NULL,
    PRIMARY KEY (domain, account_id)
) WITHOUT ROWID;
CREATE INDEX sender_domains_by_look ON sender_domains(suffix, skeleton);
CREATE INDEX sender_domains_by_length ON sender_domains(suffix, skeleton_length, length, skeleton);
CREATE TABLE known_senders (
    address  TEXT PRIMARY KEY,
    added_at INTEGER NOT NULL
);
UPDATE contact_marks SET stale = 1, counted_row = 0;
"#,
];

/// How long the copy taken before a migration stays once the store has
/// opened on the new version.
const KEEP_COPY_FOR: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// Opens the database at `path`, creating it if needed, switches it to WAL,
/// applies pending migrations, and brings the planner's statistics up to
/// date. Before migrating a store that holds mail it copies it next to
/// itself, and puts the copy back if the migration fails.
pub fn open_connection(path: &Path) -> Result<Connection> {
    let conn = open_with(path, MIGRATIONS)?;
    repair_dates(&conn)?;
    Ok(conn)
}

/// `open_connection` up to the end of `migrations`, so a test can hand it
/// one that fails.
fn open_with(path: &Path, migrations: &[&str]) -> Result<Connection> {
    // A copy ready to go back means the app stopped while putting it back,
    // and the store may already lack its log.
    if beside(path, READY).exists() {
        finish_restore(path).map_err(|err| StoreError::SafetyCopy(err.to_string()))?;
    }
    let mut conn = Connection::open(path)?;
    configure(&conn)?;
    conn.pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get::<_, String>(0))?;
    let current = usize::try_from(schema_version(&conn)?).unwrap_or(0);
    if current == 0 || current >= migrations.len() {
        // A store file cut to nothing by a power cut while a copy was put
        // back reads as version 0. The copy beside it is the mail.
        if current == 0
            && let Some(copy) = copy_beside(path)
        {
            return Err(StoreError::EmptyBesideCopy { copy });
        }
        // A new store has nothing to lose, and one already up to date
        // has nothing to migrate.
        migrate(&mut conn, migrations)?;
        forget_old_copies(path, SystemTime::now());
    } else {
        let copy = copy_path(path, migrations.len());
        safety_copy(&conn, &copy)?;
        if let Err(err) = migrate(&mut conn, migrations) {
            drop(conn);
            let reason = match restore(path, &copy) {
                Ok(()) => err.to_string(),
                Err(restore) => format!("{err}; putting the copy back failed too: {restore}"),
            };
            return Err(StoreError::Migration {
                version: migrations.len(),
                kept: copy,
                reason,
            });
        }
    }
    // 0x10000 looks at every table rather than the ones this connection
    // has queried, which on opening is none; 0x02 analyzes the ones whose
    // statistics are missing or stale. SQLite caps each analysis, so this
    // costs milliseconds and does nothing once the statistics are current.
    conn.execute_batch("PRAGMA optimize=0x10002")?;
    Ok(conn)
}

/// Gives a thread its `sent_at` when it has mail in a Sent mailbox and 0
/// there, and its `draft_at` and `received_at` the same way. An older
/// version knows no such columns, so threads it synced while the store was
/// downgraded carry 0, and the Sent and Drafts lists would never show them.
/// Each search starts at the role's mailboxes or at the index, so a store
/// with nothing to repair reads only those entries.
fn repair_dates(conn: &Connection) -> Result<()> {
    for (column, role) in [("sent_at", "sent"), ("draft_at", "drafts")] {
        conn.execute(
            &format!(
                "UPDATE threads SET {column} = COALESCE((
                     SELECT MAX(m.date) FROM messages m
                     JOIN message_mailboxes l ON l.account_id = m.account_id AND l.message_id = m.id
                     JOIN mailboxes b ON b.key = l.mailbox
                     WHERE m.account_id = threads.account_id AND m.thread_id = threads.id AND b.role = '{role}'), 0)
                 WHERE {column} = 0 AND (account_id, id) IN (
                     SELECT m.account_id, m.thread_id FROM mailboxes b
                     CROSS JOIN message_mailboxes l ON l.mailbox = b.key
                     CROSS JOIN messages m ON m.account_id = l.account_id AND m.id = l.message_id
                     WHERE b.role = '{role}')"
            ),
            [],
        )?;
    }
    conn.execute(
        "UPDATE threads SET received_at = last_message_at WHERE received_at = 0 AND last_message_at != 0",
        [],
    )?;
    Ok(())
}

/// Where the copy taken before migrating to `version` goes: beside the
/// store, as `mailrs.db.before-26`.
fn copy_path(path: &Path, version: usize) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".before-{version}"));
    path.with_file_name(name)
}

/// A copy taken before a migration that lies beside the store, if any.
fn copy_beside(path: &Path) -> Option<PathBuf> {
    let (dir, name) = (path.parent()?, path.file_name()?);
    let prefix = format!("{}.before-", name.to_string_lossy());
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .find(|entry| entry.file_name().to_string_lossy().starts_with(&prefix))
        .map(|entry| entry.path())
}

/// Copies the store into `copy` as one file, write-ahead log included. A
/// copy an earlier failed attempt left is replaced: that attempt put it
/// back, or could not and left the store and its log whole.
fn safety_copy(conn: &Connection, copy: &Path) -> Result<()> {
    let target = copy
        .to_str()
        .ok_or_else(|| StoreError::SafetyCopy(format!("{} is not UTF-8", copy.display())))?;
    remove_if_present(copy).map_err(|err| StoreError::SafetyCopy(err.to_string()))?;
    conn.execute("VACUUM INTO ?1", [target])
        .map_err(|err| StoreError::SafetyCopy(err.to_string()))?;
    Ok(())
}

/// The name a copy waits under once it is whole and on disk.
const READY: &str = ".restored";

/// `path` with `suffix` after its whole name.
fn beside(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

/// Puts `copy` back over the store. It is copied beside the store and
/// synced before anything of the store goes, so a full disk leaves the
/// store and its log as they were.
fn restore(path: &Path, copy: &Path) -> io::Result<()> {
    let aside = beside(path, ".restoring");
    if let Err(err) = whole_copy(copy, &aside) {
        // On a full disk the piece written would hold the last space.
        let _ = remove_if_present(&aside);
        return Err(err);
    }
    std::fs::rename(&aside, beside(path, READY))?;
    finish_restore(path)
}

fn whole_copy(copy: &Path, aside: &Path) -> io::Result<()> {
    // SQLite would roll a journal an earlier try left into this copy.
    remove_if_present(&beside(aside, "-journal"))?;
    std::fs::copy(copy, aside)?;
    // Before the swap, so an app that stops during it loses no mark.
    mark_tally_stale(aside).map_err(io::Error::other)?;
    // Windows flushes only a file opened for writing.
    std::fs::OpenOptions::new()
        .write(true)
        .open(aside)?
        .sync_all()
}

/// Swaps the whole copy in for the store. The write-ahead log and its index
/// belong to the store the failed migration left, so they go first. The
/// next start does this again if the app stops partway.
// shortcut: an older version run between the two starts knows nothing of the
// waiting copy, and what it saved goes when the copy is swapped in; date the
// copy if people are seen to go back after a failed update.
fn finish_restore(path: &Path) -> io::Result<()> {
    for suffix in ["-wal", "-shm"] {
        remove_if_present(&beside(path, suffix))?;
    }
    std::fs::rename(beside(path, READY), path)
}

/// The copy came from a VACUUM, which may number the messages' rowids
/// differently from the store it replaces, and the correspondents tally
/// counts by those rowids. A store old enough to have no tally needs
/// nothing.
fn mark_tally_stale(path: &Path) -> rusqlite::Result<()> {
    let conn = Connection::open(path)?;
    let has_tally: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'contact_marks')",
        [],
        |row| row.get(0),
    )?;
    if has_tally {
        conn.execute("UPDATE contact_marks SET stale = 1, counted_row = 0", [])?;
    }
    Ok(())
}

fn remove_if_present(path: &Path) -> io::Result<()> {
    match std::fs::remove_file(path) {
        Err(err) if err.kind() != io::ErrorKind::NotFound => Err(err),
        _ => Ok(()),
    }
}

/// Removes the copies taken before earlier migrations once they are a
/// week old, since the store has opened on the new version at every start
/// since. A copy that cannot be read or removed stays, which costs disk
/// space and nothing else.
fn forget_old_copies(path: &Path, now: SystemTime) {
    let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
        return;
    };
    let prefix = format!("{}.before-", name.to_string_lossy());
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if !entry.file_name().to_string_lossy().starts_with(&prefix) {
            continue;
        }
        let aged = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|at| now.duration_since(at).ok())
            .is_some_and(|age| age > KEEP_COPY_FOR);
        if aged {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Refreshes the planner's statistics for the tables this connection has
/// used, when their row counts have moved far enough to matter.
pub(crate) fn optimize(conn: &Connection) -> Result<()> {
    conn.execute_batch("PRAGMA optimize")?;
    Ok(())
}

/// A migrated in-memory database, for tests.
pub fn open_in_memory() -> Result<Connection> {
    let mut conn = Connection::open_in_memory()?;
    configure(&conn)?;
    migrate(&mut conn, MIGRATIONS)?;
    Ok(conn)
}

pub fn schema_version(conn: &Connection) -> Result<i64> {
    Ok(conn.pragma_query_value(None, "user_version", |row| row.get(0))?)
}

/// Whether a newer Penguin Mail changed the store with steps this one does
/// not know, as after going back to an older version. It opens all the
/// same, and what the newer one added may not show.
pub fn from_newer(conn: &Connection) -> Result<bool> {
    Ok(usize::try_from(schema_version(conn)?).unwrap_or(0) > MIGRATIONS.len())
}

/// The size in bytes the write-ahead log is cut back to after a checkpoint.
const JOURNAL_SIZE_LIMIT: i64 = 16 << 20;

pub(crate) fn configure(conn: &Connection) -> Result<()> {
    conn.busy_timeout(Duration::from_secs(5))?;
    conn.pragma_update(None, "foreign_keys", true)?;
    // 1 is NORMAL: with WAL, a crash can lose the last commit but never corrupts.
    conn.pragma_update(None, "synchronous", 1)?;
    // A bootstrap can grow the write-ahead log by hundreds of megabytes,
    // and SQLite keeps the file at its largest size unless told a limit
    // to cut it back to after a checkpoint.
    conn.pragma_update(None, "journal_size_limit", JOURNAL_SIZE_LIMIT)?;
    // SQLite's `lower` folds ASCII letters alone, so a search for "élia"
    // would miss "Élia". Query trees fold text through this instead.
    conn.create_scalar_function(
        crate::query::FOLD,
        1,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| {
            Ok(ctx
                .get::<Option<String>>(0)?
                .unwrap_or_default()
                .to_lowercase())
        },
    )?;
    conn.create_scalar_function(
        crate::files::KIND,
        2,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| {
            let (mime, name): (String, String) = (ctx.get(0)?, ctx.get(1)?);
            Ok(mailrs_domain::files::Kind::of(&mime, &name) as i64)
        },
    )?;
    // An event description may be the HTML Google Calendar's own editor
    // writes; a search matches the words it shows, not its tags.
    conn.create_scalar_function(
        crate::calendar::NOTES_TEXT,
        1,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| {
            Ok(mailrs_mime::notes::text(
                &ctx.get::<Option<String>>(0)?.unwrap_or_default(),
            ))
        },
    )?;
    Ok(())
}

fn migrate(conn: &mut Connection, migrations: &[&str]) -> Result<()> {
    let current = usize::try_from(schema_version(conn)?).unwrap_or(0);
    for (index, sql) in migrations.iter().enumerate().skip(current) {
        // Rebuilding a table other tables point at needs foreign keys off,
        // or dropping it would cascade through every row that names it.
        // The pragma does nothing inside a transaction, so it is set here.
        let rebuild = sql.starts_with(REBUILD_MARK);
        if rebuild {
            conn.pragma_update(None, "foreign_keys", false)?;
        }
        let done = run_one(conn, sql, index, rebuild);
        if rebuild {
            conn.pragma_update(None, "foreign_keys", true)?;
        }
        done?;
    }
    Ok(())
}

/// What a migration that rebuilds a parent table starts with.
const REBUILD_MARK: &str = "-- foreign keys off";

fn run_one(conn: &mut Connection, sql: &str, index: usize, rebuild: bool) -> Result<()> {
    let tx = conn.transaction()?;
    tx.execute_batch(sql)?;
    if rebuild {
        let broken: Option<String> = tx
            .query_row(
                "SELECT \"table\" FROM pragma_foreign_key_check LIMIT 1",
                [],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(table) = broken {
            return Err(StoreError::Corrupt {
                column: "foreign key after a rebuild",
                value: table,
            });
        }
    }
    tx.pragma_update(None, "user_version", (index + 1) as i64)?;
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
mod migration_tests;
