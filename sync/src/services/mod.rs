//! What an account can be asked to do, split by kind of work, since
//! providers split it the same way: Fastmail reads mail over IMAP and its
//! calendar over CalDAV. Each kind is a trait here. A provider's adapter
//! implements the kinds it offers; [`Google`] is the only adapter so far.
//!
//! The mail trait still speaks a few of Gmail's shapes: drafts go by
//! Gmail's draft id, a search reaches the server in Gmail's syntax, and
//! mailbox colours come from Gmail's palette. Its feed of changes, its
//! listings and fetches, its server mailboxes, its operations, its errors
//! and its pacing are neutral.

mod any;
mod beside;
mod caldav;
mod carddav;
mod clients;
mod dav_read;
mod feeds;
pub mod finding;
mod google;

pub use google::withheld as withheld_by_grant;
mod created;
pub mod ews;
pub mod imap;
pub mod jmap;
pub(crate) mod local;
pub(crate) mod local_contacts;
pub mod microsoft;
mod no_mail;
mod pacing;
pub mod pop3;
mod setup;
mod sieve;

pub use any::{AnyAutoReply, AnyCalendar, AnyContacts, AnyIdentities, AnyMail, AnyRules};
pub use beside::RulesBeside;
pub use caldav::CalDav;
pub use carddav::CardDav;
pub use clients::{AnyDav, AnyGmail, AnyGraph, AnyImap, AnyJmap, AnyPop3, AnySieve, AnySmtp};
pub use ews::{Ews, EwsSettings};
pub use feeds::Feeds;
pub use google::{Google, ID_PAGE_SIZE, LIST_PAGE_SIZE, is_workspace};
pub use imap::{GmailImap, Imap, ImapApi, ImapSettings, Submit};
pub use jmap::{Jmap, JmapApi, JmapSettings, JmapSieve, SERVER_REPLY_SCRIPT};
pub use local::LocalRules;
pub use local_contacts::LocalContacts;
pub use microsoft::{GraphApi, Microsoft, MicrosoftSettings};
pub use no_mail::NoMail;
pub use pacing::{Priority, background, priority};
pub use pop3::{Pop3, Pop3Settings};
pub(crate) use pop3::{local_meta, place_mailboxes};
pub(crate) use setup::{Beside, FoundServer};
pub use sieve::SieveRules;

/// Where an account's rules run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RulesPlace {
    /// On the mail server, whether this computer is on or not.
    Server,
    /// On this computer, while Penguin Mail is open.
    ThisComputer,
}

use std::collections::{BTreeSet, HashMap};
use std::ops::RangeInclusive;
use std::sync::Arc;
use std::time::Duration;

use mailrs_domain::calendar as model;
use mailrs_domain::invitation::Answer;
use mailrs_domain::query::Query;
use mailrs_domain::{
    AccountId, EpochMillis, Filter, Location, MailSet, Membership, MessageMeta, RemoteMailbox,
    Role, Vacation,
};
use mailrs_gmail::{ConnectionsPage, ContactFields, LabelColor, Person};
use mailrs_imap::UidSet;
use mailrs_mime::Parts;
use mailrs_store::Db;
use mailrs_store::threading::Links;

use crate::api::{DraftRef, SavedDraft};
#[cfg(any(test, feature = "fake"))]
use crate::fake::{FakeGmail, FakeGraph, FakeImap, FakeJmap, FakeSmtp};
use crate::{BackendError, MailOp};

/// One address an account may send mail as: its own, or an alias whose
/// owner has confirmed it. The server keeps a display name and a signature
/// per address, so all three travel together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendAsAddress {
    pub email: String,
    pub name: Option<String>,
    /// The signature the server holds for this address, as plain text.
    pub signature: String,
    /// The address the server sends from when the writer picks none.
    pub default: bool,
}

/// What an account's mail service can do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MailCapabilities {
    /// A message can sit in several mailboxes at once, as with labels.
    pub labels: bool,
    /// The server groups messages into threads itself.
    pub server_threads: bool,
    /// The server files a copy of what the account sends.
    pub files_sent_mail: bool,
    /// The server sorts the inbox into categories.
    pub categories: bool,
    /// Mail can be erased for good, not only moved to the Trash.
    pub delete_forever: bool,
    /// The most messages one write may name.
    pub batch_limit: usize,
    /// The keywords the server stores. Any other a message carries stays
    /// on this computer, marked local, and never syncs.
    pub keywords: &'static [&'static str],
    /// The server reads a search in its own syntax, as the person typed
    /// it, so `SearchQuery::Native` reaches it untouched.
    pub native_search: bool,
    /// Explicit server mailboxes can be browsed in metadata pages outside
    /// the background sync window, through `MailBackend::mailbox_page`.
    pub paged_mailboxes: bool,
    /// A message takes a new name on the server when it moves, as an IMAP
    /// message's mailbox and UID do. The engine then keeps remote refs.
    pub renames: bool,
    /// The change feed hands over each changed message whole, as it stands
    /// now, and names new mail no differently from a change: Graph's delta
    /// queries. A message it names that the store lacks is new to the
    /// store, and the engine fetches it.
    pub restates: bool,
    /// The account keeps tags: server mailboxes that are marks beside the
    /// one folder a message sits in.
    pub tags: bool,
    /// The server sorts the inbox into Focused and Other.
    pub focus: bool,
    /// One `fetch_raw` call for several messages costs about one round
    /// trip, as one IMAP command per mailbox does, so reading a thread's
    /// bodies asks once instead of once per message. Where it is false,
    /// as for an API that answers one message a request, the bodies are
    /// asked for one by one, several at a time.
    pub fetches_raw_together: bool,
    /// The account's mailboxes live only in the store, as a POP3 account's
    /// do. A move, a flag or a mailbox change is complete once the store
    /// has it, so the engine sends nothing, and nothing prunes or relists
    /// the account's mail.
    pub local_mailboxes: bool,
    /// The server files a muted thread's replies itself, as Gmail's own
    /// filter does. Without it the engine files each one as it arrives,
    /// which works only while Penguin Mail runs.
    pub files_muted_replies: bool,
}

/// How far a write got before the server refused the rest: the first
/// `taken` messages went through. The caller waits, if the error is
/// worth waiting out, and sends the rest.
#[derive(Debug, Clone)]
pub struct Unapplied {
    pub taken: usize,
    pub error: BackendError,
    /// Where the server moved the messages it took before the refusal.
    pub relocated: Vec<Relocated>,
}

/// Where a write moved a message on a server that renames what it moves:
/// `from` is the name the caller handed in, `to` the message's place now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Relocated {
    pub from: String,
    pub to: Landed,
}

/// A moved message's place, in the words of the server that moved it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Landed {
    /// An IMAP mailbox, UIDVALIDITY and UID.
    At(Location),
    /// An item id the server gave the message, as Exchange does, and the
    /// folder that holds it. The id is the remote ref's text as it is.
    Item { id: String, mailbox: String },
}

impl Landed {
    /// The mailbox that holds the message.
    pub fn mailbox(&self) -> &str {
        match self {
            Landed::At(at) => &at.mailbox,
            Landed::Item { mailbox, .. } => mailbox,
        }
    }
}

impl From<Location> for Landed {
    fn from(at: Location) -> Landed {
        Landed::At(at)
    }
}

/// Where a mail backend's feed of changes stands, in that backend's own
/// words: a Gmail history id, later an IMAP mailbox state or a Graph delta
/// link. The store keeps it as text in `accounts.sync_state`; only the
/// adapter that wrote it reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncState(String);

impl SyncState {
    pub fn new(text: impl Into<String>) -> SyncState {
        SyncState(text.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// What changed on the server since a sync state, and the state after.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Changes {
    pub changes: Vec<RemoteChange>,
    pub state: SyncState,
}

/// How one look for new mail went, as the mail service answers it.
#[derive(Debug)]
pub enum Look {
    /// The service has no look of its own: the caller replays the server's
    /// changes since the stored sync state, through [`MailBackend::changes`].
    Replay,
    /// The service looked and stored what it found.
    Done(Looked),
}

/// What a look the service made itself stored, for the caller to announce.
/// A look that fails partway still hands back what it stored before the
/// failure, since that mail stays stored.
#[derive(Debug, Default)]
pub struct Looked {
    /// The threads the stored messages went into.
    pub threads: BTreeSet<String>,
    /// The stored messages to announce as new mail.
    pub new_mail: Vec<String>,
    /// The account's menu changed: a download that keeps failing joined
    /// it, or one left it.
    pub menu_changed: bool,
    /// Why the look stopped early, if it did.
    pub failed: Option<BackendError>,
}

/// One change the server reports. A new message comes without its
/// metadata: which messages need fetching depends on what the store
/// already holds, which the adapter does not read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteChange {
    Added {
        id: String,
        thread_id: String,
    },
    Deleted {
        id: String,
    },
    Gained {
        id: String,
        thread_id: String,
        memberships: Vec<Membership>,
    },
    /// Memberships found during a repair, applied only to messages the
    /// store already holds. A repair fetches no missing mail and raises
    /// no new-mail notice.
    Refresh {
        id: String,
        memberships: Vec<Membership>,
    },
    Lost {
        id: String,
        memberships: Vec<Membership>,
    },
    /// The messages `mailbox` expunged, by UID under `uidvalidity`. The
    /// set is the server's and one range can name four billion UIDs, so
    /// the engine tests each stored message's UID with
    /// [`UidSet::contains`] and never walks the set.
    Vanished {
        mailbox: String,
        uidvalidity: u32,
        uids: UidSet,
    },
    /// Every message `mailbox` holds now, by UID under `uidvalidity`, from
    /// a server that names no message it expunged. A stored message
    /// located in the mailbox that the set lacks has gone, as has one
    /// located under another UIDVALIDITY.
    Holds {
        mailbox: String,
        uidvalidity: u32,
        uids: UidSet,
    },
    /// The message the store holds as `id` sits at `at` now. A server
    /// whose ids outlive a move (Gmail over IMAP keeps the API's hex id)
    /// reports where its message went this way, so the ref follows the
    /// message between mailboxes while its id stays. The engine writes
    /// every one before it reads refs for `Vanished` and `Holds`, so a
    /// message that moved is not read as gone.
    Located {
        id: String,
        at: Location,
    },
    /// The server renumbered `mailbox`, as a new UIDVALIDITY says, and
    /// every name the store holds for its messages is void. The engine
    /// lists that mailbox again, whose UIDs now belong to `uidvalidity`,
    /// before the other changes apply; the rest of the account is as it
    /// was.
    StateLost {
        mailbox: String,
        uidvalidity: u32,
    },
    /// The messages of the window in `mailbox` with a UID in `uids`, under
    /// `uidvalidity`, whose flag changes the server cannot name, as one
    /// without CONDSTORE cannot. The engine reads their keywords from the
    /// server a window at a time through [`MailBackend::keywords_in`] and
    /// compares them with the store's, so a look holds one window's flags
    /// and hands on only what differs.
    CompareKeywords {
        mailbox: String,
        uidvalidity: u32,
        uids: RangeInclusive<u32>,
    },
}

/// The keywords one message carries on the server, by its UID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeywordsOf {
    pub uid: u32,
    pub keywords: Vec<String>,
}

/// One window of [`MailBackend::keywords_in`]'s answer: the messages it
/// covered, lowest UID first, and the UID the next window starts at.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KeywordsPage {
    pub found: Vec<KeywordsOf>,
    /// The UIDs this page covered, which the caller compares; the next
    /// page starts above them.
    pub covered: Option<RangeInclusive<u32>>,
    /// The keywords this mailbox's own PERMANENTFLAGS store, read as it
    /// was selected. Unset (empty) when nothing was covered.
    pub storable: &'static [&'static str],
}

/// What the server calls one message, with its thread, as a listing or a
/// search hands it over. For Gmail the id is the store's own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteRef {
    pub id: String,
    pub thread_id: String,
}

/// One message whose metadata a caller wants, with its thread when the
/// caller knows it. Only a known thread lets a fetch share one call
/// between messages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Want {
    pub id: String,
    pub thread_id: Option<String>,
}

impl Want {
    /// A message whose thread the caller does not know.
    pub fn message(id: impl Into<String>) -> Want {
        Want {
            id: id.into(),
            thread_id: None,
        }
    }
}

impl From<RemoteRef> for Want {
    fn from(listed: RemoteRef) -> Want {
        Want {
            id: listed.id,
            thread_id: Some(listed.thread_id),
        }
    }
}

/// What a metadata fetch brought back.
#[derive(Debug, Default)]
pub struct Found {
    /// The wanted messages the server still has, in no particular order.
    pub metas: Vec<MessageMeta>,
    /// The wanted messages the server no longer has.
    pub gone: Vec<String>,
    /// Every message of each thread fetched along the way, including ones
    /// nobody wanted, for a caller that keeps whole threads.
    pub whole: Vec<Vec<MessageMeta>>,
    /// Threads asked for whole that the server no longer has.
    pub gone_threads: Vec<String>,
    /// The messages each message's `In-Reply-To` and `References` name,
    /// by message id, from a server that keeps no threads. The engine
    /// threads the message from them.
    pub links: HashMap<String, Links>,
    /// Where each message sits on the server, by message id, from a
    /// server whose name for a message changes when it moves.
    pub located: HashMap<String, Location>,
}

/// One page of the sync window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Backfill {
    pub refs: Vec<RemoteRef>,
    /// The cursor for the next page; `None` after the last.
    pub next: Option<String>,
}

/// A message under this many bytes is fetched raw and read whole; one at
/// or over it, or of unknown size, is fetched as its structure and its
/// text parts, and its files come one at a time when opened. A raw
/// message carries every file inside it, so without the line a 20 MB
/// attachment would download before the text showed.
pub const RAW_LIMIT: i64 = 2 * 1024 * 1024;

/// A message as it arrived, in RFC 822 form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawMessage {
    pub id: String,
    pub bytes: Vec<u8>,
}

/// Where a message carried in from another account lands: the mailboxes
/// it belongs in on this account, the keywords it keeps, and the hour it
/// first arrived. A move files one mailbox; Undo restores every mailbox
/// the message sat in at home. A server that stores no arrival hour
/// stamps the copy with the present instead.
#[derive(Debug)]
pub struct Landing<'a> {
    pub mailboxes: &'a [String],
    pub keywords: &'a [String],
    pub at: Option<EpochMillis>,
    /// The store id it had here before it left, when Undo brings it back.
    /// Only imported mail keeps it, so a second import knows the message.
    pub was: Option<&'a str>,
}

/// A search. A backend that speaks the syntax takes what the person typed
/// as they typed it, which is how every Gmail operator keeps working.
/// Folders and smart mailboxes search with a tree, which each backend
/// prints in its own syntax.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SearchQuery {
    Native(String),
    Tree(Query),
}

/// The services an organization refused a Microsoft account this run,
/// learned from Graph's answers. The account offers each one it refused
/// as missing, with a reason naming the organization.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Refused {
    pub calendar: bool,
    pub contacts: bool,
    pub rules: bool,
    pub auto_reply: bool,
}

/// The mail and identity of a Gmail account that reads its mail over
/// Gmail's IMAP and sends over its SMTP, on the clients `imap` and `smtp`.
/// The clients carry the sign-in: `mailrs_imap::Login::new(address,
/// app_password)` for an app password, `Login::bearer(address, token)` for
/// an OAuth access token from another source. The account's own address
/// is `address`.
pub fn gmail_over_imap(
    imap: impl Into<AnyImap>,
    smtp: impl Into<AnySmtp>,
    address: &str,
    window_days: i64,
) -> (AnyMail, AnyIdentities) {
    let adapter = GmailImap::over(Imap::new(
        Arc::new(imap.into()),
        Arc::new(smtp.into()),
        ImapSettings {
            address: address.to_string(),
            provider_name: "Gmail".to_string(),
            files_sent_mail: true,
            window_days,
            all_folders: false,
        },
    ));
    (
        AnyMail::GmailImap(adapter.clone()),
        AnyIdentities::GmailImap(adapter),
    )
}

/// The parts of a Gmail account whose mail comes over IMAP. `google` is
/// `None` while the account holds no calendar token.
pub struct GmailImapParts {
    pub mail: AnyMail,
    pub identities: AnyIdentities,
    pub rules: AnyRules,
    pub google: Option<Google<AnyGmail>>,
}

/// The services one account is served by. A provider that lacks one leaves
/// its field `None`, and the module that needs it answers
/// `BackendError::Unsupported`.
#[derive(Clone)]
pub struct AccountServices {
    pub mail: AnyMail,
    pub calendar: Option<AnyCalendar>,
    pub contacts: Option<AnyContacts>,
    pub rules: Option<AnyRules>,
    pub auto_reply: Option<AnyAutoReply>,
    pub identities: AnyIdentities,
}

impl AccountServices {
    /// A Google account: every service, all over the one client, which
    /// spends one quota bucket for all of them. Tests and the demo hand
    /// it the in-memory Gmail.
    pub fn google(client: impl Into<AnyGmail>) -> Self {
        let google = Google::new(Arc::new(client.into()));
        AccountServices {
            mail: AnyMail::Google(google.clone()),
            calendar: Some(AnyCalendar::Google(google.clone())),
            contacts: Some(AnyContacts::Google(google.clone())),
            rules: Some(AnyRules::Google(google.clone())),
            auto_reply: Some(AnyAutoReply::Google(google.clone())),
            identities: AnyIdentities::Google(google),
        }
    }

    /// A Gmail account whose mail comes over IMAP: the mail and the
    /// address from `parts`, rules kept on this computer, and the
    /// calendar and contacts of `parts.google` when the account holds a
    /// calendar token. Google keeps no automatic reply for it here.
    pub fn gmail_imap(parts: GmailImapParts) -> Self {
        let GmailImapParts {
            mail,
            identities,
            rules,
            google,
        } = parts;
        AccountServices {
            mail,
            calendar: google.clone().map(AnyCalendar::Google),
            contacts: google.map(AnyContacts::Google),
            rules: Some(rules),
            auto_reply: None,
            identities,
        }
    }

    /// An account on an IMAP server: its mail and the address it sends
    /// from. `connect_imap` adds the calendar, contacts, rules and
    /// automatic reply the account's servers offer.
    pub fn imap(
        imap: impl Into<AnyImap>,
        smtp: impl Into<AnySmtp>,
        settings: ImapSettings,
    ) -> Self {
        let adapter = Imap::new(Arc::new(imap.into()), Arc::new(smtp.into()), settings);
        AccountServices {
            mail: AnyMail::Imap(adapter.clone()),
            calendar: None,
            contacts: None,
            rules: None,
            auto_reply: None,
            identities: AnyIdentities::Imap(adapter),
        }
    }

    /// A calendar account: the calendars of the CalDAV server behind
    /// `dav` and no mail. The mail and the identities are the stand-ins
    /// that answer for an account with neither, and the calendar asks the
    /// server which addresses the account goes by.
    pub fn calendar_only(dav: impl Into<AnyDav>) -> Self {
        let calendar = CalDav::new(Arc::new(dav.into()), AnyMail::NoMail(NoMail), Vec::new());
        AccountServices {
            mail: AnyMail::NoMail(NoMail),
            calendar: Some(AnyCalendar::Dav(calendar)),
            contacts: None,
            rules: None,
            auto_reply: None,
            identities: AnyIdentities::NoMail(NoMail),
        }
    }

    /// The holder of the calendars subscribed to by link: calendars read
    /// from their links, and no mail.
    pub fn feeds(db: mailrs_store::Db, account_id: mailrs_domain::AccountId) -> Self {
        Self::feeds_with(Feeds::new(db, account_id))
    }

    /// [`Self::feeds`] over a `Feeds` a test built with its own lookup.
    pub fn feeds_with(feeds: Feeds) -> Self {
        AccountServices {
            mail: AnyMail::NoMail(NoMail),
            calendar: Some(AnyCalendar::Feeds(feeds)),
            contacts: None,
            rules: None,
            auto_reply: None,
            identities: AnyIdentities::NoMail(NoMail),
        }
    }

    /// Whether the account has mail at all. A calendar account has
    /// none, and the engine runs no mail loop for it.
    pub fn serves_mail(&self) -> bool {
        self.mail.serves_mail()
    }

    /// Whether an answer to an invitation reaches its organizer, as the
    /// calendar stands now. A calendar account's server says whether it
    /// sends replies only once it has been read, so this is asked when
    /// the answer is offered and never kept.
    pub fn tells_organizer(&self) -> bool {
        self.calendar
            .as_ref()
            .is_none_or(AnyCalendar::tells_organizer)
    }

    pub fn with_calendar(mut self, calendar: AnyCalendar) -> Self {
        self.calendar = Some(calendar);
        self
    }

    pub fn with_contacts(mut self, contacts: AnyContacts) -> Self {
        self.contacts = Some(contacts);
        self
    }

    pub fn with_rules(mut self, rules: AnyRules) -> Self {
        self.rules = Some(rules);
        self
    }

    pub fn with_auto_reply(mut self, auto_reply: AnyAutoReply) -> Self {
        self.auto_reply = Some(auto_reply);
        self
    }

    /// An account on a JMAP server: its mail and the addresses it sends
    /// as, and nothing else. [`AccountServices::jmap_from`] adds the
    /// calendar, contacts, rules and automatic reply its session and its
    /// found servers offer.
    pub fn jmap(jmap: impl Into<AnyJmap>, settings: JmapSettings) -> Self {
        let adapter = Jmap::new(Arc::new(jmap.into()), settings);
        AccountServices {
            mail: AnyMail::Jmap(adapter.clone()),
            calendar: None,
            contacts: None,
            rules: None,
            auto_reply: None,
            identities: AnyIdentities::Jmap(adapter),
        }
    }

    /// The in-memory JMAP server, as a Fastmail account, for tests and the
    /// demo, set up as the connector sets up a real one from what the
    /// session offers. With no store beside it, its rules run nowhere
    /// unless the session runs Sieve; the tests that need other rules give
    /// it some.
    #[cfg(any(test, feature = "fake"))]
    pub fn fake_jmap(fake: Arc<FakeJmap>) -> Self {
        let settings = JmapSettings {
            address: "me@example.com".into(),
            provider_name: "Fastmail".into(),
            window_days: crate::DEFAULT_WINDOW_DAYS,
            labels: fake.with(|s| s.session.mailboxes_per_email() != Some(1)),
            capabilities: fake.with(|s| {
                s.session
                    .capabilities
                    .keys()
                    .filter(|c| s.session.offers(c))
                    .cloned()
                    .collect()
            }),
            auto_reply_needs_sign_in: false,
        };
        let beside = Beside::nothing(&settings.address, &settings.provider_name);
        AccountServices::jmap_from(fake, settings, beside)
    }

    /// A Microsoft account: every service over the one Graph client.
    pub fn microsoft(graph: impl Into<AnyGraph>, settings: MicrosoftSettings) -> Self {
        let shared = settings.shared;
        let adapter = Microsoft::new(Arc::new(graph.into()), settings);
        AccountServices {
            mail: AnyMail::Microsoft(adapter.clone()),
            calendar: (!shared).then(|| AnyCalendar::Microsoft(adapter.clone())),
            contacts: (!shared).then(|| AnyContacts::Microsoft(adapter.clone())),
            rules: (!shared).then(|| AnyRules::Microsoft(adapter.clone())),
            auto_reply: (!shared).then(|| AnyAutoReply::Microsoft(adapter.clone())),
            identities: AnyIdentities::Microsoft(adapter),
        }
    }

    /// The in-memory Graph, for tests and the demo, as an Outlook account.
    #[cfg(any(test, feature = "fake"))]
    pub fn fake_microsoft(fake: Arc<FakeGraph>) -> Self {
        let settings = MicrosoftSettings {
            shared: false,
            address: "me@outlook.com".into(),
            provider_name: "Outlook".into(),
            window_days: crate::DEFAULT_WINDOW_DAYS,
        };
        AccountServices::microsoft(fake, settings)
    }

    /// The in-memory Gmail with other capabilities, for tests of an
    /// account whose server does less than Gmail.
    #[cfg(any(test, feature = "fake"))]
    pub fn fake_with_capabilities(gmail: Arc<FakeGmail>, caps: MailCapabilities) -> Self {
        let mut services = AccountServices::google(Arc::clone(&gmail));
        services.mail =
            AnyMail::Google(Google::new(Arc::new(AnyGmail::from(gmail))).with_capabilities(caps));
        services
    }

    /// The in-memory IMAP server, as a Fastmail account that files no copy
    /// of what it sends, for tests and the demo.
    #[cfg(any(test, feature = "fake"))]
    pub fn fake_imap(imap: Arc<FakeImap>, smtp: Arc<FakeSmtp>) -> Self {
        let settings = ImapSettings {
            address: "me@example.com".into(),
            provider_name: "Fastmail".into(),
            files_sent_mail: false,
            window_days: crate::DEFAULT_WINDOW_DAYS,
            all_folders: false,
        };
        AccountServices::imap(imap, smtp, settings)
    }

    /// A POP3 account: its mail and address, over the store, with rules
    /// kept on this computer. `connect_pop3` adds the calendar and
    /// contacts found for it.
    pub fn pop3(
        db: Db,
        account_id: AccountId,
        client: impl Into<AnyPop3>,
        smtp: impl Into<AnySmtp>,
        settings: Pop3Settings,
    ) -> Self {
        let adapter = Pop3::new(
            db.clone(),
            account_id,
            Arc::new(smtp.into()),
            Arc::new(client.into()),
            settings,
        );
        AccountServices {
            mail: AnyMail::Pop3(adapter.clone()),
            calendar: None,
            contacts: Some(AnyContacts::Local(LocalContacts::new(
                db.clone(),
                account_id,
            ))),
            rules: Some(AnyRules::Local(LocalRules::new(db, account_id))),
            auto_reply: None,
            identities: AnyIdentities::Pop3(adapter),
        }
    }

    /// The place imported mail lives: its mail over the store, and nothing
    /// else.
    pub fn place(db: Db, account_id: AccountId) -> Self {
        let adapter = Pop3::<AnySmtp, AnyPop3>::place(db, account_id);
        AccountServices {
            mail: AnyMail::Pop3(adapter.clone()),
            calendar: None,
            contacts: None,
            rules: None,
            auto_reply: None,
            identities: AnyIdentities::Pop3(adapter),
        }
    }

    /// Whether these are the services of the imported mail, which has no
    /// server to watch, check or send through.
    pub fn is_place(&self) -> bool {
        matches!(&self.mail, AnyMail::Pop3(mail) if mail.is_place())
    }

    /// An on-premises Exchange account over EWS. Contacts and rules live on
    /// this computer, as for POP3.
    pub fn ews(
        db: Db,
        account_id: AccountId,
        client: Arc<mailrs_ews::EwsClient>,
        settings: EwsSettings,
    ) -> Self {
        let adapter = Ews::new(client, settings);
        AccountServices {
            mail: AnyMail::Ews(adapter.clone()),
            calendar: None,
            contacts: Some(AnyContacts::Local(LocalContacts::new(
                db.clone(),
                account_id,
            ))),
            rules: Some(AnyRules::Local(LocalRules::new(db, account_id))),
            auto_reply: None,
            identities: AnyIdentities::Ews(adapter),
        }
    }

    pub fn capabilities(&self) -> MailCapabilities {
        self.mail.capabilities()
    }

    /// What the account's own consent leaves off, read from its mail
    /// adapter: an IMAP account withholds nothing, since it grants
    /// nothing to Google to begin with.
    pub fn withheld(&self) -> Withheld {
        match (&self.mail, &self.calendar) {
            (AnyMail::Google(_), _) => self.mail.withheld(),
            (_, Some(AnyCalendar::Google(google))) => google.withheld().without_mail(),
            _ => self.mail.withheld(),
        }
    }

    /// Whether Hide from the List reaches the provider's own list. Only
    /// Google keeps a hidden flag; elsewhere a hide stays on this computer.
    pub fn hides_calendars(&self) -> bool {
        CalendarFeatures::of(self.calendar.as_ref()).hides
    }

    pub fn offers(&self) -> Offers {
        let caps = self.capabilities();
        let features = CalendarFeatures::of(self.calendar.as_ref());
        let refused = self.mail.refused();
        Offers {
            labels: caps.labels,
            categories: caps.categories,
            delete_forever: caps.delete_forever,
            calendar: self.calendar.is_some() && !refused.calendar,
            contacts: self.contacts.is_some() && !refused.contacts,
            rules: self.rules.is_some() && !refused.rules,
            auto_reply: self.auto_reply.is_some() && !refused.auto_reply,
            auto_reply_needs_sign_in: self.auto_reply.is_none()
                && self.mail.auto_reply_needs_sign_in(),
            auto_reply_subject: self
                .auto_reply
                .as_ref()
                .is_some_and(AutoReplyService::keeps_subject),
            auto_reply_contacts_only: self
                .auto_reply
                .as_ref()
                .is_some_and(AutoReplyService::limits_to_contacts),
            // Gmail, IMAP and Graph search on the server. A POP3 account's
            // server keeps nothing to search; its mail is all in the store.
            // A calendar account has no mail to search at all.
            search: self.serves_mail() && !caps.local_mailboxes,
            tags: caps.tags,
            lands_mail: self.mail.lands_copies(),
            focused: caps.focus,
            event_files: features.event_files,
            moves_events: features.moves_events,
            calendar_list: features.calendar_list,
            subscriptions: features.subscriptions,
            quiet_changes: features.quiet_changes,
            out_of_office: features.out_of_office,
            focus_time: features.focus_time,
            declines: features.declines,
            masked_email: self.mail.masked_email(),
            label_colors: self.mail.label_colors()
                && (caps.labels || self.mail.keeps_colors_here()),
        }
    }
}

/// What a calendar adapter can do beyond reading and writing events.
/// Gated here, once, so no adapter is asked for a write it can never do:
/// an `Unsupported` answer would keep its change in the queue and every
/// later calendar change of the account would wait behind it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CalendarFeatures {
    event_files: bool,
    moves_events: bool,
    calendar_list: bool,
    /// A calendar can join the list by its address or as a public
    /// holiday calendar, and leave it again. Graph has no call for any.
    subscriptions: bool,
    /// Hide from the List reaches the provider's own list, so the
    /// person's other devices hide the calendar too. Graph keeps no such
    /// flag and refuses the call.
    hides: bool,
    /// A change can go without mailing the guests. Graph mails them on
    /// every change an organizer makes and has no switch against it.
    quiet_changes: bool,
    /// The primary calendar keeps an out-of-office entry: Google's
    /// `outOfOffice` event type, or Graph's `showAs: oof`.
    out_of_office: bool,
    /// The primary calendar keeps a focus-time entry, Google's
    /// `focusTime`. Graph has no such entry.
    focus_time: bool,
    /// Out of office and focus time keep which meetings they decline and
    /// the message that goes with each refusal. Graph's `showAs` keeps
    /// neither.
    declines: bool,
}

impl CalendarFeatures {
    const NONE: CalendarFeatures = CalendarFeatures {
        event_files: false,
        moves_events: false,
        calendar_list: false,
        subscriptions: false,
        hides: false,
        quiet_changes: false,
        out_of_office: false,
        focus_time: false,
        declines: false,
    };
    const MICROSOFT: CalendarFeatures = CalendarFeatures {
        event_files: false,
        moves_events: false,
        calendar_list: true,
        subscriptions: false,
        hides: false,
        quiet_changes: false,
        out_of_office: true,
        focus_time: false,
        declines: false,
    };
    /// A personal Google account. [`CalendarFeatures::google`] adds what
    /// a Workspace one keeps.
    const GOOGLE: CalendarFeatures = CalendarFeatures {
        event_files: true,
        moves_events: true,
        calendar_list: true,
        subscriptions: true,
        hides: true,
        quiet_changes: true,
        out_of_office: false,
        focus_time: false,
        declines: false,
    };
    /// JMAP Calendars: an event moves by its `calendarIds`, and a change
    /// can go without mailing anyone (`sendSchedulingMessages`). No files,
    /// and no edits to the calendar list here.
    const JMAP: CalendarFeatures = CalendarFeatures {
        event_files: false,
        moves_events: true,
        calendar_list: false,
        subscriptions: false,
        hides: false,
        quiet_changes: true,
        out_of_office: false,
        focus_time: false,
        declines: false,
    };

    /// CalDAV keeps no files, moves an event by copying its resource, which
    /// the queue must not rely on, and lists the calendars its server
    /// holds without letting the app edit the list.
    const CALDAV: CalendarFeatures = CalendarFeatures {
        event_files: false,
        moves_events: false,
        calendar_list: false,
        subscriptions: false,
        hides: false,
        quiet_changes: true,
        out_of_office: false,
        focus_time: false,
        declines: false,
    };

    /// Calendars read from links: they take a new name, a colour and an
    /// unsubscribe, which stay on this computer, and nothing else.
    const FEEDS: CalendarFeatures = CalendarFeatures {
        calendar_list: true,
        subscriptions: true,
        ..CalendarFeatures::NONE
    };

    /// Google's calendar: a Workspace account keeps out of office and
    /// focus time with their declines, a personal one keeps neither.
    fn google(workspace: bool) -> CalendarFeatures {
        CalendarFeatures {
            out_of_office: workspace,
            focus_time: workspace,
            declines: workspace,
            ..CalendarFeatures::GOOGLE
        }
    }

    /// The match has no wildcard, so an adapter added to `AnyCalendar`
    /// has to say what it can do.
    fn of(calendar: Option<&AnyCalendar>) -> CalendarFeatures {
        match calendar {
            None => CalendarFeatures::NONE,
            Some(AnyCalendar::Google(google)) => CalendarFeatures::google(google.workspace()),
            // Graph holds no files for an event and keeps each event in
            // its calendar, but it lists, makes and changes calendars.
            Some(AnyCalendar::Microsoft(_)) => CalendarFeatures::MICROSOFT,
            Some(AnyCalendar::Dav(_)) => CalendarFeatures::CALDAV,
            Some(AnyCalendar::Jmap(_)) => CalendarFeatures::JMAP,
            Some(AnyCalendar::Feeds(_)) => CalendarFeatures::FEEDS,
        }
    }
}

/// What the person left unticked on Google's consent screen, once per
/// scope Penguin Mail asks for. `true` means the account never granted
/// it, so the feature it serves turns off with a reason rather than
/// failing as an error. `NONE` fits an account whose grants are not
/// known yet, so nothing turns off before the first read says otherwise.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Withheld {
    pub settings: bool,
    pub delete: bool,
    pub contacts: bool,
    pub change_contacts: bool,
    pub calendar: bool,
    pub calendar_list: bool,
    /// Making, renaming and deleting the account's own calendars.
    pub calendars: bool,
    /// Changing the account's calendar list: a calendar's colour and
    /// whether it is hidden on every device, and subscribing to one.
    pub change_calendar_list: bool,
    /// Putting files in the account's Drive, which attaching a file from
    /// this computer to an event needs. Reading attachments does not.
    pub drive: bool,
}

impl Withheld {
    pub const NONE: Withheld = Withheld {
        settings: false,
        delete: false,
        contacts: false,
        change_contacts: false,
        calendar: false,
        calendar_list: false,
        calendars: false,
        change_calendar_list: false,
        drive: false,
    };

    pub fn is_empty(self) -> bool {
        self == Withheld::NONE
    }

    /// Without the two grants that belong to mail, which an account
    /// that reads its mail elsewhere never asked Google for.
    pub fn without_mail(self) -> Withheld {
        Withheld {
            settings: false,
            delete: false,
            ..self
        }
    }
}

/// What one account can do, read once from its services: the mail
/// capabilities the window shows or hides something for, and which of the
/// optional services it has. The window and the assistant read this, not
/// the services themselves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Offers {
    /// Mail can sit in several mailboxes; otherwise it moves between
    /// folders.
    pub labels: bool,
    pub categories: bool,
    pub delete_forever: bool,
    pub calendar: bool,
    pub contacts: bool,
    pub rules: bool,
    pub auto_reply: bool,
    /// The server keeps an automatic reply that this sign-in cannot reach,
    /// as a Fastmail API token cannot. Preferences says why.
    pub auto_reply_needs_sign_in: bool,
    /// The automatic reply has a subject of its own. Outlook keeps only
    /// the message.
    pub auto_reply_subject: bool,
    /// The automatic reply can go to the person's contacts only. Sieve
    /// cannot say it.
    pub auto_reply_contacts_only: bool,
    /// The server searches past the mail kept on this computer. False for
    /// an account whose mailboxes are local, whose whole mail the store
    /// holds.
    pub search: bool,
    /// The account keeps tags beside its folders, so the window offers
    /// Tags… beside Move to Folder.
    pub tags: bool,
    /// The server takes a copy of a message carried in from another
    /// account, so the window may let one land on this account's
    /// mailboxes. Microsoft does not: Graph has no call that files a
    /// message in a chosen folder, and its arrival date is read-only.
    pub lands_mail: bool,
    /// The inbox splits into Focused and Other.
    pub focused: bool,
    /// An event can carry files the person attaches from this computer.
    pub event_files: bool,
    /// An event can move to another calendar of the account.
    pub moves_events: bool,
    /// The calendar list can change: a new calendar, a rename, a colour,
    /// a subscription, removing one.
    pub calendar_list: bool,
    /// A calendar can join the list by its address or as a public holiday
    /// calendar, and a subscribed one can leave it. Google offers these;
    /// Outlook changes its list but has no call for them.
    pub subscriptions: bool,
    /// A change to an event can go without mailing its guests, so the
    /// window may offer to send none. Outlook mails them on every change.
    pub quiet_changes: bool,
    /// A new entry on the primary calendar can be out of office.
    pub out_of_office: bool,
    /// A new entry on the primary calendar can be focus time.
    pub focus_time: bool,
    /// Out of office and focus time keep which meetings they decline and
    /// a message, so the editor offers both.
    pub declines: bool,
    /// The account makes masked addresses on its server, as Fastmail does.
    pub masked_email: bool,
    /// A label can take a colour. Gmail over IMAP keeps none; an IMAP or JMAP
    /// folder takes one that stays on this computer.
    pub label_colors: bool,
}

impl Offers {
    /// Everything Gmail offers (it has neither tags nor Focused), and as the window assumes of an account
    /// that has not started yet, so nothing disappears for a moment.
    pub const EVERYTHING: Offers = Offers {
        labels: true,
        categories: true,
        delete_forever: true,
        calendar: true,
        contacts: true,
        rules: true,
        auto_reply: true,
        auto_reply_needs_sign_in: false,
        auto_reply_subject: true,
        auto_reply_contacts_only: true,
        search: true,
        tags: false,
        lands_mail: true,
        focused: false,
        event_files: true,
        moves_events: true,
        calendar_list: true,
        subscriptions: true,
        quiet_changes: true,
        // A personal Gmail account keeps neither type, and an account
        // still starting offers none until it says it keeps them.
        out_of_office: false,
        focus_time: false,
        declines: false,
        masked_email: false,
        label_colors: true,
    };

    /// What the account lacks, in the order Preferences lists it.
    pub fn missing(&self) -> Vec<Missing> {
        [
            (self.calendar, Missing::Calendar),
            (self.contacts, Missing::Contacts),
            (self.rules, Missing::Rules),
            (self.auto_reply, Missing::AutoReply),
            (self.delete_forever, Missing::DeleteForever),
            (self.categories, Missing::Categories),
        ]
        .into_iter()
        .filter(|(has, _)| !has)
        .map(|(_, missing)| missing)
        .collect()
    }
}

/// One thing an account cannot do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Missing {
    Calendar,
    Contacts,
    Rules,
    AutoReply,
    DeleteForever,
    Categories,
}

/// A message the server holds to send at its hour. `handle` calls the
/// hold back; `message_id` is the copy waiting in Drafts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    pub handle: String,
    pub message_id: String,
    pub thread_id: String,
}

/// A hold found by the copy it left in Drafts, which another install of
/// the app may have made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Claimed {
    /// The server still holds it: the hold, the hour it goes, and the
    /// message as it goes out, blind copies and all.
    Held {
        held: Held,
        send_at: EpochMillis,
        raw: Vec<u8>,
    },
    /// It went, or someone called it back. The copy is filed as such: in
    /// Sent, or back in Drafts as an ordinary draft.
    Settled,
    /// No submission sends it any more and the copy cannot say whether it
    /// went.
    Unknown,
}

/// What calling a hold back left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unheld {
    /// The server will not send it; the copy is an ordinary draft now.
    InDrafts,
    /// The server sent it before the call arrived, and it is filed in Sent.
    AlreadySent,
    /// The server no longer knows the hold, and its copy cannot say whether
    /// it went. Nothing may send it again; the person checks Sent.
    Unknown,
}

/// Where a hold stands once its hour came.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Settled {
    /// Still waiting; the server sends it at this time.
    Waiting(EpochMillis),
    /// Sent, and filed in Sent.
    Sent,
    /// Called back elsewhere; the copy is a draft.
    Canceled,
    /// The server no longer knows the hold, and its copy cannot say whether
    /// it went. Nothing may send it again; the person checks Sent.
    Unknown,
}

/// How much of the account's space on its server its mail takes, in
/// bytes, and where the server starts warning.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Storage {
    pub used: u64,
    pub limit: u64,
    pub warn: Option<u64>,
}

impl Storage {
    /// `None` for a limit of 0, which says nothing a person can act on.
    pub fn new(used: u64, limit: u64, warn: Option<u64>) -> Option<Storage> {
        (limit > 0).then_some(Storage { used, limit, warn })
    }

    /// How full, from 0 to 100; past the limit reads as 100.
    pub fn percent(self) -> u64 {
        (self.used.saturating_mul(100) / self.limit).min(100)
    }

    pub fn full(self) -> bool {
        self.used >= self.limit
    }

    /// Past the server's own warning mark, or 90 % when it names none.
    pub fn past_warning(self) -> bool {
        self.warn.is_some_and(|warn| self.used >= warn)
            || self.used.saturating_mul(10) >= self.limit.saturating_mul(9)
    }
}

/// A read receipt for the message `message_id` (the server's id), from
/// the account's address `from` to `to`, in the person's language.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceiptOut {
    pub message_id: String,
    pub from: String,
    pub to: String,
    pub subject: String,
    pub text: String,
}

/// Listing, reading, changing and sending mail.
pub trait MailBackend: Send + Sync + 'static {
    fn capabilities(&self) -> MailCapabilities;

    /// Who runs the account's server, in the words a person reads: a
    /// brand such as "Gmail", or an IMAP account's own provider name.
    fn provider_name(&self) -> &str;

    /// Whether the person is waiting on this account's server now.
    /// Backfill reads it between pages and gives way.
    fn person_waiting(&self) -> bool;

    /// The gap between window pages, for a server whose quota does not
    /// call for the engine's. `None` keeps the engine's.
    fn backfill_pause(&self) -> Option<Duration> {
        None
    }

    /// Sits out `wait` on the person's behalf, as a mail action waiting
    /// out a rate limit does. The account's background work stands aside
    /// for the whole wait.
    fn stand_by(&self, wait: Duration) -> impl Future<Output = ()> + Send;

    /// Whether a person made the mailbox `id` rather than the server. A
    /// change naming such a mailbox the store has not listed means the
    /// mailbox list changed.
    fn made_by_person(&self, id: &str) -> bool;

    /// Whole-mailbox unread message counts where the local window is incomplete.
    fn unread_counts(
        &self,
    ) -> impl Future<Output = Result<HashMap<MailSet, i64>, BackendError>> + Send {
        async { Ok(HashMap::new()) }
    }

    /// Every mailbox the server lists.
    fn mailboxes(&self) -> impl Future<Output = Result<Vec<RemoteMailbox>, BackendError>> + Send;

    /// With no state, where the feed stands now and no changes. With one,
    /// every change since it, and where the feed stands after. Answers
    /// `BackendError::StateLost` when the server no longer keeps changes
    /// that old or cannot read the state, and the caller lists the mail
    /// again.
    fn changes(
        &self,
        since: Option<&SyncState>,
    ) -> impl Future<Output = Result<Changes, BackendError>> + Send;

    /// Makes a mailbox a person names. Slashes nest it under another.
    fn create_mailbox(
        &self,
        name: &str,
    ) -> impl Future<Output = Result<RemoteMailbox, BackendError>> + Send;

    fn rename_mailbox(
        &self,
        id: &str,
        name: &str,
    ) -> impl Future<Output = Result<RemoteMailbox, BackendError>> + Send;

    fn delete_mailbox(&self, id: &str) -> impl Future<Output = Result<(), BackendError>> + Send;

    fn set_mailbox_color(
        &self,
        id: &str,
        color: &LabelColor,
    ) -> impl Future<Output = Result<RemoteMailbox, BackendError>> + Send;

    /// How many conversations the mailbox holds on the server, not only in
    /// the part this computer keeps.
    fn mailbox_threads(&self, id: &str) -> impl Future<Output = Result<u64, BackendError>> + Send;

    /// Starts keeping `mailbox` in step, for a mailbox the account does
    /// not sync on its own. A server that keeps every mailbox in step
    /// ignores it and answers `false`. Answers whether this is the first
    /// time anyone asked to follow `mailbox`, so a caller that already
    /// asked once does no work a second time.
    fn follow(&self, mailbox: &str) -> bool;

    /// Whether a mailbox a person opens is kept in step from then on,
    /// which [`Self::follow`] starts. A folder server that renames what it
    /// moves does, by polling it. So does one that restates each changed
    /// message, as Exchange and Outlook do, by reading it in its feed.
    fn follows_mailboxes(&self) -> bool {
        let capabilities = self.capabilities();
        (capabilities.renames || capabilities.restates) && !capabilities.labels
    }

    /// Forgets a first follow whose initial load failed or was canceled,
    /// including the listing's starting point for the feed. The caller
    /// keeps polls out until that load commits or this reset runs.
    fn reset_follow(&self, _mailbox: &str) {}

    /// Tells the backend whether the main window is open, which sets how
    /// often it looks at mail nobody is watching.
    fn set_window_open(&self, open: bool);

    /// Makes the next check include every mailbox the backend keeps in step.
    fn check_now(&self) {}

    /// Drops the connections the backend keeps, so the next call opens
    /// new ones. A computer that slept leaves dead sockets behind.
    fn reset_connections(&self) {}

    /// How long the engine waits between looks at the change feed. `None`
    /// keeps the engine's own interval.
    fn poll_interval(&self) -> Option<Duration>;

    /// Resolves when the account should look at its Inbox: the server said
    /// something changed there, or its watch failed and a minute passed.
    /// A server that never says so never resolves this.
    fn watch(&self) -> impl Future<Output = ()> + Send;

    /// One look at the server for new mail, at the engine's poll. A
    /// service whose mail lives only in the store, as a POP3 account's
    /// does, downloads and stores it here and answers [`Look::Done`].
    /// Every other service answers [`Look::Replay`].
    fn look_for_mail(&self) -> impl Future<Output = Look> + Send {
        async { Look::Replay }
    }

    /// The keywords of the window's messages in `mailbox` with a UID in
    /// `uids`, as they stand on the server now, for a
    /// [`RemoteChange::CompareKeywords`]. It answers the lowest part of
    /// `uids` the server takes in one go; the caller asks again above
    /// [`KeywordsPage::covered`]. An empty page with nothing covered means
    /// the mailbox's UIDs no longer belong to `uidvalidity`, or `uids`
    /// was empty. A server that names its flag changes never asks for it.
    fn keywords_in(
        &self,
        mailbox: &str,
        uidvalidity: u32,
        uids: RangeInclusive<u32>,
    ) -> impl Future<Output = Result<KeywordsPage, BackendError>> + Send;

    /// The UIDVALIDITY the UIDs of `mailbox` belong to now, on a server
    /// that names a message by mailbox and UID; `None` on one that names
    /// it by an id of its own, as Gmail does.
    fn uidvalidity(
        &self,
        mailbox: &str,
    ) -> impl Future<Output = Result<Option<u32>, BackendError>> + Send;

    /// The keywords the server stores on messages in `mailbox`. On IMAP
    /// each mailbox's PERMANENTFLAGS decide, read with a SELECT the first
    /// time this session asks; a server that stores the same everywhere
    /// answers [`MailCapabilities::keywords`].
    fn keywords_stored(
        &self,
        mailbox: &str,
    ) -> impl Future<Output = Result<&'static [&'static str], BackendError>> + Send;

    /// One page of the sync window, newest first: the last `days` days of
    /// mail and everything in the inbox. `cursor` is the page before's
    /// `next`. Answers `BackendError::StateLost` when the server no longer
    /// takes that cursor, and the caller lists the window from the top.
    fn backfill(
        &self,
        days: i64,
        cursor: Option<&str>,
    ) -> impl Future<Output = Result<Backfill, BackendError>> + Send;

    /// Every message in the sync window, or the ones of it in `mailbox`,
    /// ids only. A backend that caps its listings answers `Unsupported`
    /// past the cap rather than a cut list, which a caller would read as
    /// mail gone from the server.
    fn window_ids(
        &self,
        days: i64,
        mailbox: Option<&str>,
    ) -> impl Future<Output = Result<Vec<RemoteRef>, BackendError>> + Send;

    /// Every message in the inbox, whatever its age, ids only.
    /// `Unsupported` when the inbox is too large to list whole, which
    /// leaves nothing to compare.
    fn inbox_ids(&self) -> impl Future<Output = Result<Vec<RemoteRef>, BackendError>> + Send;

    /// The complete number of matching messages, without fetching their bodies.
    /// A capped or unsupported search must fail rather than return a partial count.
    fn count_query(
        &self,
        _query: &mailrs_domain::query::Query,
    ) -> impl Future<Output = Result<i64, BackendError>> + Send {
        async { Err(BackendError::Unsupported) }
    }

    /// At most `limit` messages `query` matches, newest first.
    fn search(
        &self,
        query: &SearchQuery,
        limit: usize,
    ) -> impl Future<Output = Result<Vec<RemoteRef>, BackendError>> + Send;

    /// One page of an explicit server mailbox, outside the sync window.
    /// The cursor belongs only to this mailbox and becomes `StateLost`
    /// when its message names no longer hold. Interactive listings use this
    /// only with `paged_mailboxes`; Empty Trash uses it for every remote account.
    fn mailbox_page(
        &self,
        _mailbox: &str,
        _cursor: Option<&str>,
        _limit: usize,
    ) -> impl Future<Output = Result<Backfill, BackendError>> + Send {
        async { Err(BackendError::Unsupported) }
    }

    /// One page of the unread mail in an explicit server mailbox, paged
    /// as [`Self::mailbox_page`] pages all of it. Mark All as Read lists
    /// each inbox this way.
    fn unread_page(
        &self,
        _mailbox: &str,
        _cursor: Option<&str>,
        _limit: usize,
    ) -> impl Future<Output = Result<Backfill, BackendError>> + Send {
        async { Err(BackendError::Unsupported) }
    }

    /// The sent message carrying the `Message-ID` header `message_id`, when
    /// the server holds one.
    fn find_sent(
        &self,
        message_id: &str,
    ) -> impl Future<Output = Result<Option<String>, BackendError>> + Send;

    /// Metadata for `wants` at the least cost the server allows. A message
    /// the server no longer has comes back among the gone, not as an error.
    fn fetch(&self, wants: Vec<Want>) -> impl Future<Output = Result<Found, BackendError>> + Send;

    /// Every message of each thread.
    fn fetch_whole(
        &self,
        threads: Vec<String>,
    ) -> impl Future<Output = Result<Found, BackendError>> + Send;

    /// The messages as they arrived, by the server's ids, in order.
    fn fetch_raw(
        &self,
        ids: &[String],
    ) -> impl Future<Output = Result<Vec<RawMessage>, BackendError>> + Send;

    /// Files a copy of `raw` in `mailbox`, for a server that does not file
    /// what it sends. Returns the copy's id.
    fn append(
        &self,
        raw: &[u8],
        mailbox: &str,
    ) -> impl Future<Output = Result<String, BackendError>> + Send;

    /// Files `raw`, a message carried in from another account, so it
    /// reads at home: filed in `at.mailboxes`, keeping `at.keywords` and
    /// the hour it arrived. Answers the copy's name on this server, the
    /// name that destroys it again. A server that cannot take a copy of
    /// another account's mail says so; the person then hears it before
    /// anything moves.
    fn land_copy(
        &self,
        raw: &[u8],
        at: &Landing<'_>,
    ) -> impl Future<Output = Result<String, BackendError>> + Send {
        // No default server can do this. Each protocol that can says so
        // over it, and `lands_copies` tells the window beforehand.
        let _ = (raw, at);
        async { Err(BackendError::Unsupported) }
    }

    /// Whether this server takes another account's mail through
    /// [`Self::land_copy`], so the window can refuse an impossible drop
    /// before it moves anything.
    fn lands_copies(&self) -> bool {
        false
    }

    /// The message's parts with the bytes of the text parts its body
    /// needs, and without its files: for a message too large to fetch
    /// raw.
    fn fetch_structure(&self, id: &str)
    -> impl Future<Output = Result<Parts, BackendError>> + Send;

    /// One part of a message, by part path, without the rest of it.
    fn fetch_part(
        &self,
        id: &str,
        path: &str,
    ) -> impl Future<Output = Result<Vec<u8>, BackendError>> + Send;

    /// The server's id for its mailbox with `role`, where it has one.
    fn mailbox_for(&self, role: Role) -> Option<String>;

    /// The mail set the mailbox `id` stands for. A server that lists a
    /// flag, unread mail or a category among its mailboxes, as Gmail lists
    /// `STARRED`, `UNREAD` and `CATEGORY_SOCIAL`, says so here; any other
    /// mailbox is itself, or the mailbox with its role.
    fn set_of(&self, id: &str) -> MailSet;

    /// Applies `ops` to `messages`, in order. On a refusal it says how
    /// many messages from the front went through. `MailOp::Destroy`
    /// comes alone and answers `BackendError::NeedsPermission` until the
    /// account grants the delete permission. Answers where the server put
    /// each message it moved, on a server that renames what it moves.
    fn apply(
        &self,
        messages: &[String],
        ops: &[MailOp],
    ) -> impl Future<Output = Result<Vec<Relocated>, Unapplied>> + Send;

    /// Destroys a freshly checked batch, with one result per message in input order.
    /// Adapters with conditional writes also reject a server-side change between
    /// the check and the write. Successes can follow a refusal in the same batch.
    fn destroy_checked(
        &self,
        messages: &[String],
        _mailbox: &str,
    ) -> impl Future<Output = Vec<Result<(), BackendError>>> + Send {
        async move {
            // shortcut: Without a server precondition, mail can move after the check; add one when the provider supports it.
            match self.apply(messages, &[MailOp::Destroy]).await {
                Ok(_) => vec![Ok(()); messages.len()],
                Err(Unapplied { taken, error, .. }) => (0..messages.len())
                    .map(|at| {
                        if at < taken {
                            Ok(())
                        } else {
                            Err(error.clone())
                        }
                    })
                    .collect(),
            }
        }
    }

    /// Destroys a copy a carry landed here, and only while it still
    /// sits in `mailbox`, the mailbox it landed in. This is Undo's way
    /// of erasing, and it keeps its guard to itself: an Empty Trash
    /// works off a listing and answers by batch, and must not be
    /// rerouted through a per-copy read because an Undo needs one.
    /// Adapters without a conditional write take the shortcut their
    /// checked destroy already takes.
    fn destroy_landing(
        &self,
        messages: &[String],
        mailbox: &str,
    ) -> impl Future<Output = Vec<Result<(), BackendError>>> + Send {
        self.destroy_checked(messages, mailbox)
    }

    /// Whether the message a carry landed is still filed in
    /// `mailbox`, the mailbox it landed in. Undo asks before restoring
    /// the erased original: a copy the person has moved on is left
    /// alone where they put it, and its original stays gone rather
    /// than meeting it as a duplicate. Adapters without a cheap read
    /// answer true here and leave the word to their checked destroy.
    fn still_in(
        &self,
        _message: &str,
        _mailbox: &str,
    ) -> impl Future<Output = Result<bool, BackendError>> + Send {
        // shortcut: Without a cheap read the copy's new home cannot be
        // seen; the checked destroy still refuses to delete mail that
        // has moved.
        async { Ok(true) }
    }

    /// Sends raw RFC 822 bytes. Returns the new message id.
    fn send(
        &self,
        raw: &[u8],
        thread_id: Option<&str>,
    ) -> impl Future<Output = Result<String, BackendError>> + Send;

    /// Creates a draft, or replaces draft `draft_id`.
    fn save_draft(
        &self,
        draft_id: Option<&str>,
        raw: &[u8],
        thread_id: Option<&str>,
    ) -> impl Future<Output = Result<SavedDraft, BackendError>> + Send;

    /// Sends a draft as the server holds it. Returns the sent message's id.
    fn send_draft(
        &self,
        draft_id: &str,
    ) -> impl Future<Output = Result<String, BackendError>> + Send;

    fn delete_draft(&self, draft_id: &str)
    -> impl Future<Output = Result<(), BackendError>> + Send;

    /// Every draft in the account, each with the message inside it.
    fn list_drafts(&self) -> impl Future<Output = Result<Vec<DraftRef>, BackendError>> + Send;

    /// Hands `raw` to the server to send at `at`, for a server that holds
    /// mail itself. `Unsupported` leaves the message to the app's queue.
    ///
    /// The error says what the caller may assume. `Refused` means the
    /// server did not take the hold. `Offline` means no answer came back,
    /// so the server may hold the message anyway (the JMAP adapter maps
    /// `JmapError::HoldUnknown` here); look in Drafts before queueing a
    /// second copy locally.
    fn schedule(
        &self,
        raw: &[u8],
        at: EpochMillis,
    ) -> impl Future<Output = Result<Held, BackendError>> + Send {
        let _ = (raw, at);
        async { Err(BackendError::Unsupported) }
    }

    /// The hold the server keeps for the message whose `Message-ID` header
    /// is `message_id`, for a `schedule` whose answer never came back.
    /// `None` when the server holds no copy of it. An error that is not
    /// transient means the server's answer cannot settle whether it holds
    /// the message.
    fn find_hold(
        &self,
        message_id: &str,
    ) -> impl Future<Output = Result<Option<Held>, BackendError>> + Send {
        let _ = message_id;
        async { Ok(None) }
    }

    /// The hold whose copy in Drafts is the message `email_id`, found by
    /// the copy alone, for a hold this install has no row for. `None` when
    /// the server holds nothing for it.
    fn hold_of_copy(
        &self,
        email_id: &str,
    ) -> impl Future<Output = Result<Option<Claimed>, BackendError>> + Send {
        let _ = email_id;
        async { Ok(None) }
    }

    /// Calls the hold `handle` back. `message_id` is the copy the hold
    /// left in Drafts and `send_at` the hour it was held for, which say
    /// what happened once the server forgets the hold.
    fn unschedule(
        &self,
        handle: &str,
        message_id: &str,
        send_at: EpochMillis,
    ) -> impl Future<Output = Result<Unheld, BackendError>> + Send {
        let _ = (handle, message_id, send_at);
        async { Err(BackendError::Unsupported) }
    }

    /// Where the hold `handle` stands now, with its copy and hour as for
    /// `unschedule`. A sent one is filed in Sent.
    fn settle(
        &self,
        handle: &str,
        message_id: &str,
        send_at: EpochMillis,
    ) -> impl Future<Output = Result<Settled, BackendError>> + Send {
        let _ = (handle, message_id, send_at);
        async { Err(BackendError::Unsupported) }
    }

    /// How full the account's space on its server is, `None` when the
    /// server does not say.
    fn storage(&self) -> impl Future<Output = Result<Option<Storage>, BackendError>> + Send {
        async { Ok(None) }
    }

    /// Sends `receipt` the server's own way. `Unsupported` has it go as
    /// ordinary mail instead.
    fn send_receipt(
        &self,
        receipt: &ReceiptOut,
    ) -> impl Future<Output = Result<(), BackendError>> + Send {
        let _ = receipt;
        async { Err(BackendError::Unsupported) }
    }
}

/// The account's calendar, as the local copy reads and writes it. Every
/// call answers `BackendError::NeedsPermission` until the account grants
/// the calendar permission. Nothing outside `CalendarCopy` and the
/// calendar file import calls it: every other reader goes through the
/// copy.
pub trait CalendarService: Send + Sync + 'static {
    /// Every calendar on the account, for the local copy.
    fn calendars(&self) -> impl Future<Output = Result<Vec<model::Calendar>, BackendError>> + Send;

    /// One page of changes to `calendar` since `token`, or of the whole
    /// calendar from `from` without one.
    fn event_changes(
        &self,
        calendar: &str,
        token: Option<&str>,
        page: Option<&str>,
        from: EpochMillis,
    ) -> impl Future<Output = Result<model::EventPage, BackendError>> + Send;

    /// One page of the events of `calendar` that overlap `from` to `to`,
    /// for a range older than the copy reaches. It is a read apart from
    /// the sync token and leaves the token alone.
    fn event_range(
        &self,
        calendar: &str,
        from: EpochMillis,
        to: EpochMillis,
        page: Option<&str>,
    ) -> impl Future<Output = Result<model::EventPage, BackendError>> + Send;

    /// Creates `event` under its own id when `create`, or changes it to
    /// match, and mails its guests when `notify` says so. `etag` refuses
    /// the write with `BackendError::Changed` when the event moved on
    /// since.
    fn put_event(
        &self,
        event: &model::Event,
        etag: Option<&str>,
        create: bool,
        notify: model::Notify,
    ) -> impl Future<Output = Result<model::Event, BackendError>> + Send;

    /// Deletes an event on `calendar`, and mails its guests when `notify`
    /// says so.
    fn remove_event(
        &self,
        calendar: &str,
        id: &str,
        etag: Option<&str>,
        notify: model::Notify,
    ) -> impl Future<Output = Result<(), BackendError>> + Send;

    /// Imports `event` into its calendar under its iCalendar UID, for a
    /// file the person chose to keep, and invites nobody. Importing a UID
    /// the calendar already holds updates that event rather than making a
    /// second one. Answers the event as the provider now holds it.
    fn import_event(
        &self,
        event: &model::Event,
    ) -> impl Future<Output = Result<model::Event, BackendError>> + Send;

    /// Whether the server holds an event under `uid` on `calendar`. A
    /// service that cannot tell says yes, so nothing is added over it.
    fn holds_uid(
        &self,
        _calendar: &str,
        _uid: &str,
    ) -> impl Future<Output = Result<bool, BackendError>> + Send {
        async { Ok(true) }
    }

    /// Uploads a file waiting on this computer (`file.waiting` names its
    /// path) to the provider's file store, and answers it as an
    /// attachment an event can link to. `sent` counts the bytes as they go
    /// out. A file no longer at its path answers
    /// `BackendError::FileMissing`.
    fn upload_attachment(
        &self,
        file: &model::Attachment,
        sent: std::sync::Arc<std::sync::atomic::AtomicU64>,
    ) -> impl Future<Output = Result<model::Attachment, BackendError>> + Send;

    /// Lets `email` open the file `file_id` the app uploaded, without the
    /// provider mailing them.
    fn share_file(
        &self,
        file_id: &str,
        email: &str,
    ) -> impl Future<Output = Result<(), BackendError>> + Send;

    /// Deletes the file `file_id` the app uploaded.
    fn delete_file(&self, file_id: &str) -> impl Future<Output = Result<(), BackendError>> + Send;

    /// Moves `event` from its calendar to `destination` on the same
    /// account, a series with its changed occurrences, and mails its
    /// guests when `notify` says so. Answers the event on `destination`.
    fn move_event(
        &self,
        event: &model::Event,
        destination: &str,
        notify: model::Notify,
    ) -> impl Future<Output = Result<model::Event, BackendError>> + Send;

    /// Answers event `id` on `calendar` as the guest `me`: a series'
    /// own id answers every occurrence, an occurrence's id that one
    /// alone. `note` goes with the answer for the organizer to read;
    /// `None` leaves an earlier one as it was. Answers the event as the
    /// server now holds it.
    fn answer_event(
        &self,
        calendar: &str,
        id: &str,
        me: &str,
        answer: Answer,
        note: Option<&str>,
    ) -> impl Future<Output = Result<model::Event, BackendError>> + Send;

    /// Makes `edit` true of the calendar `calendar` on the account's
    /// list. An edit that puts a calendar on the list answers it under
    /// the server's own id; the others answer `None`, or the calendar as
    /// the server now lists it.
    fn edit_list(
        &self,
        calendar: &str,
        edit: &model::list::ListEdit,
    ) -> impl Future<Output = Result<Option<model::Calendar>, BackendError>> + Send;
}

/// The account's address book.
pub trait ContactsService: Send + Sync + 'static {
    /// Address book ids and display names for choosing where to create a contact.
    fn address_books(
        &self,
    ) -> impl Future<Output = Result<Vec<(String, String)>, BackendError>> + Send {
        async { Ok(Vec::new()) }
    }

    fn edits_details(&self) -> bool {
        false
    }

    /// Whether the server drops the groups of a card, so a contact's groups
    /// are held on this computer beside it instead.
    fn keeps_groups_here(&self) -> bool {
        false
    }

    fn delete_contact(
        &self,
        resource: &str,
        revision: Option<&str>,
    ) -> impl Future<Output = Result<(), BackendError>> + Send {
        let _ = (resource, revision);
        async { Err(BackendError::Unsupported) }
    }

    /// One page of the contacts. `sync_token` from the last read asks for
    /// changes alone. Answers `BackendError::NeedsPermission` until the
    /// account grants the contacts permission.
    fn connections(
        &self,
        page_token: Option<&str>,
        sync_token: Option<&str>,
    ) -> impl Future<Output = Result<ConnectionsPage, BackendError>> + Send;

    /// The bytes of one contact photo.
    fn contact_photo(
        &self,
        url: &str,
    ) -> impl Future<Output = Result<Vec<u8>, BackendError>> + Send;

    /// Adds a contact. Answers `BackendError::NeedsPermission` until the
    /// account grants the permission to change contacts.
    fn create_contact(
        &self,
        fields: &ContactFields,
    ) -> impl Future<Output = Result<Person, BackendError>> + Send;

    /// Changes the fields `fields` names on the contact `resource`.
    fn update_contact(
        &self,
        resource: &str,
        fields: &ContactFields,
    ) -> impl Future<Output = Result<Person, BackendError>> + Send;
}

/// The rules the server runs on arriving mail.
pub trait RulesService: Send + Sync + 'static {
    fn filters(&self) -> impl Future<Output = Result<Vec<Filter>, BackendError>> + Send;

    fn create_filter(
        &self,
        filter: &Filter,
    ) -> impl Future<Output = Result<Filter, BackendError>> + Send;

    fn delete_filter(&self, id: &str) -> impl Future<Output = Result<(), BackendError>> + Send;

    /// Replaces rule `old_id` with `new`, in place so it keeps its turn.
    /// An adapter that cannot answers `Unsupported`, and the caller
    /// creates the new rule and deletes the old one instead.
    fn replace_filter(
        &self,
        old_id: &str,
        new: &Filter,
    ) -> impl Future<Output = Result<Filter, BackendError>> + Send {
        let _ = (old_id, new);
        async { Err(BackendError::Unsupported) }
    }

    /// Lets the next write replace rules the person wrote elsewhere. Only
    /// a ManageSieve account holds such rules; the default does nothing.
    fn take_over(&self) -> impl Future<Output = ()> + Send {
        async {}
    }

    /// Whether a change made while the server is down waits in the rule
    /// queue and goes out when it answers. Only ManageSieve does this.
    fn queues_offline(&self) -> bool {
        false
    }
}

/// The automatic reply the server sends while the person is away.
pub trait AutoReplyService: Send + Sync + 'static {
    fn vacation(&self) -> impl Future<Output = Result<Vacation, BackendError>> + Send;

    fn set_vacation(
        &self,
        vacation: &Vacation,
    ) -> impl Future<Output = Result<(), BackendError>> + Send;

    /// Whether the reply has a subject of its own. Graph keeps only the
    /// message.
    fn keeps_subject(&self) -> bool;

    /// Whether the reply can go to the person's contacts only. Sieve's
    /// vacation action has no way to say it (RFC 5230).
    fn limits_to_contacts(&self) -> bool;
}

/// The addresses the account sends as.
pub trait IdentityService: Send + Sync + 'static {
    /// Every address the account may send from, its own included, each
    /// with its display name and signature. An address the server would
    /// refuse to send from is left out.
    fn identities(&self) -> impl Future<Output = Result<Vec<SendAsAddress>, BackendError>> + Send;
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use mailrs_domain::Filter;

    use super::*;
    use crate::fake::FakeGmail;

    #[test]
    fn a_zero_limit_reads_as_no_storage() {
        assert_eq!(Storage::new(10, 0, None), None);
        let full = Storage::new(12, 10, None).unwrap();
        assert_eq!(
            full.percent(),
            100,
            "usage past the limit reads as full, not past it"
        );
        assert!(full.full() && full.past_warning());
    }

    #[test]
    fn the_warning_comes_at_the_servers_mark_or_at_ninety_percent() {
        assert!(!Storage::new(89, 100, None).unwrap().past_warning());
        assert!(Storage::new(90, 100, None).unwrap().past_warning());
        assert!(Storage::new(80, 100, Some(75)).unwrap().past_warning());
        assert!(!Storage::new(10, 100, Some(75)).unwrap().past_warning());
    }

    #[tokio::test]
    async fn gmail_storage_comes_from_drive_and_needs_its_permission() {
        let fake = FakeGmail::new();
        fake.with(|s| {
            s.drive_storage = Some(mailrs_gmail::DriveStorage {
                usage: 90,
                limit: Some(100),
            })
        });
        let services = AccountServices::google(Arc::new(fake));
        assert_eq!(
            services.mail.storage().await.unwrap(),
            Storage::new(90, 100, None)
        );

        let withheld = FakeGmail::new();
        withheld.with(|s| {
            s.drive_storage = Some(mailrs_gmail::DriveStorage {
                usage: 90,
                limit: Some(100),
            })
        });
        withheld.withhold(mailrs_gmail::DRIVE_FILE_SCOPE);
        let services = AccountServices::google(Arc::new(withheld));
        assert_eq!(
            services.mail.storage().await.unwrap(),
            None,
            "no Drive permission, no number"
        );
    }

    #[tokio::test]
    async fn an_adapter_that_holds_nothing_says_so() {
        let services = AccountServices::google(Arc::new(FakeGmail::new()));
        assert!(matches!(
            services.mail.schedule(b"raw", 0).await,
            Err(BackendError::Unsupported)
        ));
        assert!(matches!(
            services.mail.unschedule("S1", "M1", 0).await,
            Err(BackendError::Unsupported)
        ));
        assert!(matches!(
            services.mail.settle("S1", "M1", 0).await,
            Err(BackendError::Unsupported)
        ));
        let receipt = ReceiptOut {
            message_id: "m".into(),
            from: "a@x".into(),
            to: "b@x".into(),
            subject: "s".into(),
            text: "t".into(),
        };
        assert!(matches!(
            services.mail.send_receipt(&receipt).await,
            Err(BackendError::Unsupported)
        ));
    }

    #[test]
    fn a_google_account_has_every_service() {
        let services = AccountServices::google(Arc::new(FakeGmail::new()));
        assert!(services.calendar.is_some());
        assert!(services.contacts.is_some());
        assert!(services.auto_reply.is_some());
        assert_eq!(
            services.capabilities(),
            MailCapabilities {
                fetches_raw_together: false,
                labels: true,
                server_threads: true,
                files_sent_mail: true,
                categories: true,
                delete_forever: true,
                keywords: &["$seen", "$flagged", "$muted"],
                native_search: true,
                paged_mailboxes: true,
                batch_limit: 1000,
                renames: false,
                restates: false,
                tags: false,
                focus: false,
                local_mailboxes: false,
                files_muted_replies: true,
            }
        );
    }

    /// A rules adapter that says nothing about replacing or taking over
    /// answers `Unsupported` to the first and does nothing for the second.
    #[tokio::test]
    async fn rules_replace_and_take_over_have_defaults() {
        struct Bare;
        impl RulesService for Bare {
            async fn filters(&self) -> Result<Vec<Filter>, BackendError> {
                Ok(Vec::new())
            }
            async fn create_filter(&self, filter: &Filter) -> Result<Filter, BackendError> {
                Ok(filter.clone())
            }
            async fn delete_filter(&self, _id: &str) -> Result<(), BackendError> {
                Ok(())
            }
        }
        let replaced = Bare.replace_filter("a", &Filter::default()).await;
        assert!(matches!(replaced, Err(BackendError::Unsupported)));
        Bare.take_over().await;
    }

    #[test]
    fn gmail_offers_everything() {
        let gmail = Arc::new(FakeGmail::new());
        // A personal account: Workspace adds out of office and focus time.
        gmail.with(|s| s.email = "dana@gmail.com".into());
        let services = AccountServices::google(gmail);
        assert_eq!(services.offers(), Offers::EVERYTHING);
        assert!(services.offers().missing().is_empty());
        assert!(services.serves_mail());
    }

    #[test]
    fn offers_read_tags_and_focus_from_the_capabilities() {
        let gmail = Arc::new(FakeGmail::new());
        let caps = MailCapabilities {
            labels: false,
            tags: true,
            focus: true,
            local_mailboxes: false,
            ..AccountServices::google(Arc::clone(&gmail)).capabilities()
        };
        let offers = AccountServices::fake_with_capabilities(gmail, caps).offers();
        assert!(offers.tags && offers.focused && !offers.labels);
        assert_eq!(
            (Offers::EVERYTHING.tags, Offers::EVERYTHING.focused),
            (false, false)
        );
    }

    #[test]
    fn gmail_offers_all_three_calendar_gates_and_imap_none() {
        let gmail = AccountServices::google(Arc::new(FakeGmail::new())).offers();
        assert!(
            gmail.event_files && gmail.moves_events && gmail.calendar_list && gmail.quiet_changes
        );
        let imap =
            AccountServices::fake_imap(Arc::new(FakeImap::new()), Arc::new(FakeSmtp::default()))
                .offers();
        assert!(
            !imap.event_files && !imap.moves_events && !imap.calendar_list && !imap.quiet_changes
        );
    }

    #[test]
    fn an_account_says_what_it_lacks() {
        let mut services = AccountServices::google(Arc::new(FakeGmail::new()));
        services.calendar = None;
        services.rules = None;
        assert_eq!(
            services.offers().missing(),
            [Missing::Calendar, Missing::Rules]
        );
    }

    #[test]
    fn an_account_searches_on_its_server_unless_its_mailboxes_are_local() {
        let gmail = Arc::new(FakeGmail::new());
        assert!(AccountServices::google(Arc::clone(&gmail)).offers().search);
        let imap = AccountServices::fake_imap(
            Arc::new(crate::fake::FakeImap::new()),
            Arc::new(crate::fake::FakeSmtp::default()),
        );
        assert!(
            imap.offers().search,
            "IMAP answers native_search false and still searches on the server"
        );
        let caps = MailCapabilities {
            local_mailboxes: true,
            ..AccountServices::google(Arc::clone(&gmail)).capabilities()
        };
        assert!(
            !AccountServices::fake_with_capabilities(gmail, caps)
                .offers()
                .search
        );
    }

    #[tokio::test]
    async fn every_service_reaches_the_one_mailbox() {
        let gmail = Arc::new(FakeGmail::new());
        let services = AccountServices::google(Arc::clone(&gmail));
        let rules = services.rules.as_ref().expect("Gmail has rules");
        rules
            .create_filter(&Filter::block("pest@example.com"))
            .await
            .unwrap();
        assert_eq!(gmail.with(|s| s.filters.len()), 1);
        let mailboxes = services.mail.mailboxes().await.unwrap();
        assert!(
            mailboxes
                .iter()
                .any(|m| m.id == "INBOX" && m.role == Some(mailrs_domain::Role::Inbox))
        );
        let identities = services.identities.identities().await.unwrap();
        assert_eq!(identities[0].email, "me@example.com");
        let calendar = services.calendar.as_ref().expect("Gmail has a calendar");
        assert!(calendar.calendars().await.unwrap().is_empty());
    }
}
