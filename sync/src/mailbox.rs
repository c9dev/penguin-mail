//! What a mailbox shows: its rows, its unread count, and what an empty list
//! says. The window and the assistant both read mail through this module, so
//! only one place knows which mailboxes come from the local store and which
//! from a Gmail search, that categories narrow an inbox, and how Follow Up,
//! Remind Me, Send Later, and the Outbox build their rows.

use std::borrow::Borrow;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::{DateTime, Local, TimeZone};
use mailrs_domain::translate::{date_locale, fill, fill_plural, gettext, pgettext};
use mailrs_domain::{
    Account, AccountId, Address, Category, EpochMillis, FlagColor, Folder, MailSet, MessageMeta,
    Role, SmartMailbox, Target, ThreadSummary,
};
use mailrs_store::threads::ThreadFilter;
use mailrs_store::{Db, flags, follow_ups, messages, outbox, reminders, threads};

use crate::{Accounts, MailBackend, MovedFrom, SearchQuery, SyncError};

mod browse;
mod smart_counts;

/// Rows in one page of a stored mailbox.
pub const PAGE: usize = 500;

/// Rows a Gmail search brings back for a folder or a smart mailbox.
const REMOTE_LIMIT: usize = 100;

/// Rows a Gmail search brings back for what the user typed.
const SEARCH_LIMIT: usize = 50;

/// Rows of a Gmail search whose metadata is fetched at once. Gmail charges
/// 20 units a message for it, so a folder pays for the screenful it shows
/// and leaves the rest until the reader scrolls.
const REMOTE_PAGE: usize = 25;

/// How long a Gmail search answers again without asking Gmail. The engine
/// polls every 30 seconds, so a folder is at most one poll behind.
const REMOTE_FRESH: Duration = Duration::from_secs(60);

const DAY: EpochMillis = 24 * 60 * 60 * 1000;

/// Inbox, Flagged, Sent, Drafts or Muted: the five mailboxes the sidebar
/// shows for all accounts together and for each one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Standard {
    Inbox,
    Flagged,
    Sent,
    Drafts,
    Muted,
}

impl Standard {
    /// In the order the sidebar lists them.
    pub const ALL: [Standard; 5] = [
        Standard::Inbox,
        Standard::Flagged,
        Standard::Sent,
        Standard::Drafts,
        Standard::Muted,
    ];

    /// The stored mail this mailbox lists.
    pub fn set(self) -> MailSet {
        match self {
            Standard::Inbox => MailSet::Role(Role::Inbox),
            Standard::Flagged => MailSet::flagged(),
            Standard::Sent => MailSet::Role(Role::Sent),
            Standard::Drafts => MailSet::Role(Role::Drafts),
            Standard::Muted => MailSet::muted(),
        }
    }

    /// The name under one account.
    pub fn name(self) -> String {
        match self {
            Standard::Inbox => gettext("Inbox"),
            Standard::Flagged => gettext("Flagged"),
            Standard::Sent => gettext("Sent"),
            Standard::Drafts => gettext("Drafts"),
            Standard::Muted => gettext("Muted"),
        }
    }

    /// The name for all accounts together.
    pub fn unified_name(self) -> String {
        match self {
            Standard::Inbox => gettext("All Inboxes"),
            other => other.name(),
        }
    }

    /// The icon its sidebar row shows.
    pub fn icon(self) -> &'static str {
        match self {
            Standard::Inbox => "penguin-mail-inbox-symbolic",
            Standard::Flagged => "penguin-mail-flag-symbolic",
            Standard::Sent => "mail-send-symbolic",
            Standard::Drafts => "document-edit-symbolic",
            Standard::Muted => "audio-volume-muted-symbolic",
        }
    }

    /// The word the CLI takes for it.
    pub fn key(self) -> &'static str {
        match self {
            Standard::Inbox => "inbox",
            Standard::Flagged => "flagged",
            Standard::Sent => "sent",
            Standard::Drafts => "drafts",
            Standard::Muted => "muted",
        }
    }

    /// The mailbox `key` names, ignoring case, with the words Gmail used
    /// for the same mailboxes, so `INBOX` and `starred` still work.
    pub fn from_key(key: &str) -> Option<Standard> {
        match key.to_ascii_lowercase().as_str() {
            "inbox" => Some(Standard::Inbox),
            "flagged" | "starred" => Some(Standard::Flagged),
            "sent" => Some(Standard::Sent),
            "drafts" | "draft" => Some(Standard::Drafts),
            "muted" | "mute" => Some(Standard::Muted),
            _ => None,
        }
    }
}

/// What the thread list shows.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Mailbox {
    /// One standard mailbox across every account.
    Unified(Standard),
    /// One standard mailbox of one account.
    Standard {
        account_id: AccountId,
        which: Standard,
    },
    /// A person's own label or folder in one account.
    Label {
        account_id: AccountId,
        label_id: String,
        name: String,
    },
    /// Mail in one set of one account that has no sidebar row of its own,
    /// such as unread mail or one inbox category. The assistant reaches
    /// these by the name the server gives them.
    Set {
        account_id: AccountId,
        set: MailSet,
        name: String,
    },
    Search {
        query: String,
        account_id: Option<AccountId>,
    },
    /// Messages waiting to go out at a set time, across all accounts.
    Scheduled,
    /// Messages that could not go out and are waiting here to be tried
    /// again, across all accounts.
    Outbox,
    /// Conversations set aside with Remind Me, across all accounts.
    Reminders,
    /// Sent mail nobody has answered for a few days, across all accounts.
    FollowUp,
    /// Flagged mail of one colour, across all accounts.
    Flag(FlagColor),
    /// Mail from VIPs: all of them under "VIPs", or one person.
    Vips { emails: Vec<String>, name: String },
    /// A saved search from Preferences' smart mailboxes.
    Smart(SmartMailbox),
    /// Mail Gmail keeps out of the regular listing, fetched on demand.
    Folder {
        account_id: Option<AccountId>,
        folder: Folder,
    },
}

impl Mailbox {
    /// Whether the place for imported mail can hold this standard mailbox
    /// or folder: it has no Inbox, Sent, Drafts or All Mail.
    pub fn holds_imported(&self) -> bool {
        matches!(
            self,
            Mailbox::Standard {
                which: Standard::Flagged,
                ..
            } | Mailbox::Folder {
                folder: Folder::Archive | Folder::Junk | Folder::Trash,
                ..
            }
        )
    }

    pub fn title(&self) -> String {
        match self {
            Mailbox::Unified(which) => which.unified_name(),
            Mailbox::Standard { which, .. } => which.name(),
            Mailbox::Label { name, .. } | Mailbox::Set { name, .. } => name.clone(),
            Mailbox::Search { .. } => gettext("Search"),
            Mailbox::Folder { folder, .. } => folder_name(*folder),
            Mailbox::Scheduled => gettext("Send Later"),
            Mailbox::Outbox => gettext("Outbox"),
            Mailbox::Reminders => gettext("Remind Me"),
            Mailbox::FollowUp => gettext("Follow Up"),
            Mailbox::Flag(color) => fill(&gettext("{color} Flag"), &[("color", &color.name())]),
            Mailbox::Vips { name, .. } => name.clone(),
            Mailbox::Smart(smart) => smart.name.clone(),
        }
    }

    /// Whether the list mixes folders, so each of its rows says which one
    /// the mail is in. A list of one folder says it in its title, and the
    /// lists of mail waiting on something say that instead.
    pub fn shows_folders(&self) -> bool {
        let marked = |which: &Standard| match which {
            Standard::Flagged | Standard::Muted => true,
            Standard::Inbox | Standard::Sent | Standard::Drafts => false,
        };
        match self {
            Mailbox::Search { .. }
            | Mailbox::Flag(_)
            | Mailbox::Vips { .. }
            | Mailbox::Smart(_)
            | Mailbox::Set { .. } => true,
            Mailbox::Unified(which) | Mailbox::Standard { which, .. } => marked(which),
            Mailbox::Folder { folder, .. } => match folder {
                Folder::AllMail => true,
                Folder::Archive | Folder::Junk | Folder::Trash => false,
            },
            Mailbox::Label { .. }
            | Mailbox::Scheduled
            | Mailbox::Outbox
            | Mailbox::Reminders
            | Mailbox::FollowUp => false,
        }
    }

    /// The one account this mailbox belongs to, or `None` for a unified one.
    pub fn account(&self) -> Option<AccountId> {
        match self {
            Mailbox::Unified(_)
            | Mailbox::Scheduled
            | Mailbox::Outbox
            | Mailbox::Reminders
            | Mailbox::FollowUp
            | Mailbox::Flag(_)
            | Mailbox::Vips { .. }
            | Mailbox::Smart(_) => None,
            Mailbox::Standard { account_id, .. }
            | Mailbox::Label { account_id, .. }
            | Mailbox::Set { account_id, .. } => Some(*account_id),
            Mailbox::Search { account_id, .. } | Mailbox::Folder { account_id, .. } => *account_id,
        }
    }

    /// The server folder Mark All as Read can empty of unread mail from this
    /// row, and its account (`None` for every account): a role mailbox or
    /// one of the person's own labels and folders. Marks, searches, smart
    /// mailboxes and All Mail name no one folder to list.
    pub fn read_all_scope(&self) -> Option<(Option<AccountId>, MailSet)> {
        let role = |set: MailSet| matches!(set, MailSet::Role(_)).then_some(set);
        match self {
            Mailbox::Unified(which) => role(which.set()).map(|set| (None, set)),
            Mailbox::Standard { account_id, which } => {
                role(which.set()).map(|set| (Some(*account_id), set))
            }
            Mailbox::Label {
                account_id,
                label_id,
                ..
            } => Some((Some(*account_id), MailSet::Mailbox(label_id.clone()))),
            Mailbox::Folder { account_id, folder } => match folder {
                Folder::Archive => Some(Role::Archive),
                Folder::Junk => Some(Role::Junk),
                Folder::Trash => Some(Role::Trash),
                Folder::AllMail => None,
            }
            .map(|role| (*account_id, MailSet::Role(role))),
            _ => None,
        }
    }

    /// The place this mailbox's mail sits in, which a move on a folder
    /// account takes it out of: a folder, or a role mailbox such as the
    /// Inbox or the Trash, in its account or in every account; the Remind
    /// Me list names the Archive, where Remind Me put its mail. Mail
    /// listed by a mark, a search, a smart mailbox or what waits to go out
    /// sits anywhere, and so does Archive and All Mail's, which list what
    /// lies outside some roles; those name no place.
    pub fn moved_from(&self) -> MovedFrom {
        let place = |set: MailSet| match set {
            MailSet::Role(_) | MailSet::Mailbox(_) => Some(set),
            MailSet::Keyword(_) | MailSet::Unseen | MailSet::Category(_) => None,
        };
        let (account_id, set) = match self {
            Mailbox::Unified(which) => (None, place(which.set())),
            Mailbox::Standard { account_id, which } => (Some(*account_id), place(which.set())),
            Mailbox::Label {
                account_id,
                label_id,
                ..
            } => (Some(*account_id), Some(MailSet::Mailbox(label_id.clone()))),
            Mailbox::Set {
                account_id, set, ..
            } => (Some(*account_id), place(set.clone())),
            Mailbox::Folder { account_id, folder } => {
                let role = match folder {
                    Folder::Junk => Some(Role::Junk),
                    Folder::Trash => Some(Role::Trash),
                    Folder::Archive | Folder::AllMail => None,
                };
                (*account_id, role.map(MailSet::Role))
            }
            // Remind Me put the mail this list shows in the Archive.
            Mailbox::Reminders => (None, Some(MailSet::Role(Role::Archive))),
            Mailbox::Search { .. }
            | Mailbox::Scheduled
            | Mailbox::Outbox
            | Mailbox::FollowUp
            | Mailbox::Flag(_)
            | Mailbox::Vips { .. }
            | Mailbox::Smart(_) => (None, None),
        };
        match (account_id, set) {
            (_, None) => MovedFrom::nowhere(),
            (Some(account_id), Some(set)) => MovedFrom::one(account_id, set),
            (None, Some(set)) => MovedFrom::every(set),
        }
    }

    pub fn folder(&self) -> Option<Folder> {
        match self {
            Mailbox::Folder { folder, .. } => Some(*folder),
            _ => None,
        }
    }

    /// The standard mailbox this is, for all accounts or for one.
    pub fn standard(&self) -> Option<Standard> {
        match self {
            Mailbox::Unified(which) | Mailbox::Standard { which, .. } => Some(*which),
            _ => None,
        }
    }

    /// Mailboxes show unread counts; drafts keep their total.
    pub fn counts_unread(&self) -> bool {
        self.standard()
            .is_some_and(|which| which != Standard::Drafts)
            || matches!(
                self,
                Mailbox::Vips { .. }
                    | Mailbox::Label { .. }
                    | Mailbox::Folder { .. }
                    | Mailbox::Smart(_)
            )
    }

    /// Whether this mailbox splits into inbox categories.
    pub fn takes_categories(&self) -> bool {
        self.standard() == Some(Standard::Inbox)
    }

    /// Whether the rows come from a Gmail search rather than the store.
    pub fn is_remote(&self) -> bool {
        matches!(
            self,
            Mailbox::Search { .. } | Mailbox::Folder { .. } | Mailbox::Smart(_)
        )
    }

    /// What an empty list says: a title, an icon, and for a list that
    /// fills through something the person does, a line saying what.
    pub fn empty(&self) -> Empty {
        let empty = |title: String, icon| Empty {
            title,
            icon,
            description: String::new(),
        };
        let with = |title: String, icon, description: String| Empty {
            title,
            icon,
            description,
        };
        match self {
            Mailbox::Unified(_)
            | Mailbox::Standard { .. }
            | Mailbox::Label { .. }
            | Mailbox::Set { .. } => {}
            Mailbox::Search { .. } => {
                return with(
                    gettext("No Results"),
                    "system-search-symbolic",
                    gettext("Try other words, or fewer of them."),
                );
            }
            Mailbox::Scheduled => {
                return empty(gettext("Nothing Scheduled"), "mail-send-symbolic");
            }
            Mailbox::Outbox => {
                return empty(gettext("Outbox Is Empty"), "penguin-mail-outgoing-symbolic");
            }
            Mailbox::Reminders => {
                return with(
                    gettext("No Reminders"),
                    "alarm-symbolic",
                    gettext("Choose Remind Me on a conversation to bring it back here later."),
                );
            }
            Mailbox::FollowUp => {
                return empty(gettext("No Follow-Ups"), "mail-reply-sender-symbolic");
            }
            Mailbox::Flag(_) => {
                return empty(gettext("No Flagged Mail"), "penguin-mail-flag-symbolic");
            }
            Mailbox::Vips { .. } => return empty(gettext("No Mail from VIPs"), "starred-symbolic"),
            Mailbox::Smart(_) => {
                return empty(gettext("No Matching Mail"), "folder-saved-search-symbolic");
            }
            Mailbox::Folder { folder, .. } => {
                let icon = folder_icon(*folder);
                return match folder {
                    Folder::Archive => empty(gettext("No Archived Mail"), icon),
                    Folder::Junk => empty(gettext("No Junk"), icon),
                    Folder::Trash => empty(gettext("Trash Is Empty"), icon),
                    Folder::AllMail => empty(gettext("No Mail"), icon),
                };
            }
        }
        match self.standard() {
            Some(Standard::Inbox) => empty(gettext("Inbox Zero"), "penguin-mail-inbox-symbolic"),
            Some(Standard::Flagged) => empty(gettext("No Starred Mail"), "starred-symbolic"),
            Some(Standard::Sent) => empty(gettext("No Sent Mail"), "mail-send-symbolic"),
            Some(Standard::Drafts) => with(
                gettext("No Drafts"),
                "document-edit-symbolic",
                gettext("Close a message without sending it and Penguin Mail keeps it here."),
            ),
            Some(Standard::Muted) => empty(gettext("No Muted Mail"), "audio-volume-muted-symbolic"),
            None => empty(gettext("No Mail"), "penguin-mail-tag-symbolic"),
        }
    }

    /// The store query behind this mailbox, before categories narrow it.
    /// `None` for the mailboxes the store cannot list.
    fn filter(&self) -> Option<ThreadFilter> {
        match self {
            Mailbox::Unified(which) => Some(ThreadFilter::unified(which.set())),
            Mailbox::Standard { account_id, which } => {
                Some(ThreadFilter::account(*account_id, which.set()))
            }
            Mailbox::Label {
                account_id,
                label_id,
                ..
            } => Some(ThreadFilter::account(
                *account_id,
                MailSet::Mailbox(label_id.clone()),
            )),
            Mailbox::Set {
                account_id, set, ..
            } => Some(ThreadFilter::account(*account_id, set.clone())),
            Mailbox::Flag(color) => Some(ThreadFilter::everything().with_flag(*color)),
            Mailbox::Vips { emails, .. } => {
                Some(ThreadFilter::everything().from_senders(emails.clone()))
            }
            Mailbox::Search { .. }
            | Mailbox::Folder { .. }
            | Mailbox::Scheduled
            | Mailbox::Outbox
            | Mailbox::Reminders
            | Mailbox::FollowUp
            | Mailbox::Smart(_) => None,
        }
    }
}

fn load_notice(account: &str, err: &SyncError) -> String {
    fill(
        &gettext("Could not load mail for {account}: {reason}"),
        &[("account", account), ("reason", &err.to_string())],
    )
}

pub fn folder_name(folder: Folder) -> String {
    match folder {
        Folder::Archive => pgettext("mailbox", "Archive"),
        Folder::Junk => gettext("Junk"),
        Folder::Trash => gettext("Trash"),
        Folder::AllMail => gettext("All Mail"),
    }
}

pub fn folder_icon(folder: Folder) -> &'static str {
    match folder {
        Folder::Archive => "penguin-mail-archive-symbolic",
        Folder::Junk => "mail-mark-junk-symbolic",
        Folder::Trash => "user-trash-symbolic",
        Folder::AllMail => "penguin-mail-all-mail-symbolic",
    }
}

/// What an empty list shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Empty {
    pub title: String,
    pub icon: &'static str,
    /// The line under the title, empty for none.
    pub description: String,
}

impl Default for Empty {
    fn default() -> Self {
        Empty {
            title: gettext("No Mail"),
            icon: "penguin-mail-inbox-symbolic",
            description: String::new(),
        }
    }
}

/// The accounts a listing may read, in the order the sidebar shows them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Scope(Vec<Account>);

impl Scope {
    /// Those of `accounts` that have mail ([`mailrs_domain::mail_accounts`]).
    /// A calendar account has none to list or to search, and asking it
    /// would only add a line saying where its results come from.
    pub fn of_mail_accounts(accounts: &[Account]) -> Scope {
        Scope(mailrs_domain::mail_accounts(accounts))
    }

    /// The account with this address, ignoring case.
    pub fn id_of(&self, email: &str) -> Option<AccountId> {
        self.0
            .iter()
            .find(|a| a.email.eq_ignore_ascii_case(email))
            .map(|a| a.id)
    }

    /// The accounts to search: `only` alone, or every one in scope.
    fn searched(&self, only: Option<AccountId>) -> Vec<&Account> {
        self.0
            .iter()
            .filter(|a| only.is_none_or(|id| a.id == id))
            .collect()
    }
}

/// The settings that change what a mailbox lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct View {
    pub filter: mailrs_domain::ListFilter,
    /// Group a thread's messages into one row.
    pub threading: bool,
    /// The slice of an inbox to show, or `None` when categories are off.
    /// Mailboxes that are not inboxes ignore it.
    pub category: Option<Category>,
    /// Count and list sent mail nobody has answered.
    pub follow_ups: bool,
    /// The clock the rows read against, in milliseconds since the epoch.
    pub now: EpochMillis,
    /// Most rows to return. `None` asks for one page of a stored mailbox,
    /// or as much as a Gmail search brings back. For an explicit paged
    /// server mailbox this bounds new metadata per page, not the prefix.
    pub limit: Option<usize>,
    /// The order of a stored mailbox. Lists that a server pages in its own
    /// order ignore it; their `Listing` says `sorted` is false.
    pub sort: mailrs_domain::ListSort,
}

impl Default for View {
    fn default() -> Self {
        View {
            filter: mailrs_domain::ListFilter::default(),
            threading: true,
            category: None,
            follow_ups: true,
            now: 0,
            limit: None,
            sort: mailrs_domain::ListSort::default(),
        }
    }
}

impl View {
    fn empty(&self, mailbox: &Mailbox) -> Empty {
        if self.filter.active() {
            Empty {
                title: gettext("No Matching Mail"),
                description: gettext("Change the filters or load more messages if available."),
                icon: "system-search-symbolic",
            }
        } else {
            mailbox.empty()
        }
    }

    fn local_now(&self) -> DateTime<Local> {
        Local
            .timestamp_millis_opt(self.now)
            .single()
            .unwrap_or_else(Local::now)
    }
}

/// One page of a mailbox, with everything the list header needs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Listing {
    /// Pagination before quick filters remove rows from a server page.
    pub next: Option<Loaded>,
    pub rows: Vec<ThreadSummary>,
    /// Unread rows in the whole mailbox, not only in this page.
    pub unread: i64,
    pub title: String,
    pub subtitle: String,
    pub empty: Empty,
    /// More rows follow this page.
    pub more: bool,
    /// This page replaces the loaded prefix rather than appending rows.
    /// Local threading can join messages across server page boundaries.
    pub replace: bool,
    /// Lines to tell the user: an account whose search failed, or a smart
    /// mailbox nobody has given conditions yet.
    pub notices: Vec<String>,
    /// The rows come from the store in the view's sort order, so a change
    /// of order re-reads them. A list that a server orders is false.
    pub sorted: bool,
}

/// The rows of a mailbox a caller already holds, so that a listing answers
/// with the page after them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Loaded {
    /// How many rows. A Gmail search and the short lists of Send Later,
    /// the Outbox, Remind Me and Follow Up skip this many.
    pub count: usize,
    /// The last row. A stored mailbox starts its page after this row
    /// rather than after `count` rows, so mail that arrives or leaves
    /// while the reader scrolls neither shows a row twice nor skips one.
    pub last: Option<ThreadSummary>,
}

impl Loaded {
    /// No rows yet: the listing answers with the first page.
    pub fn nothing() -> Loaded {
        Loaded::default()
    }

    /// The rows a list shows, in the order the mailbox gave them.
    pub fn rows<R: Borrow<ThreadSummary>>(rows: &[R]) -> Loaded {
        Loaded {
            count: rows.len(),
            last: rows.last().map(|row| row.borrow().clone()),
        }
    }
}

/// The rows a change event touched, ready to splice into a list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Changed {
    /// The named threads' rows, for the ones that still belong here.
    pub rows: Vec<ThreadSummary>,
    /// Unread rows in the whole mailbox.
    pub unread: i64,
    /// The header's subtitle, now that the count moved.
    pub subtitle: String,
}

/// What the sidebar and the category switcher show.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Counts {
    pub mailboxes: HashMap<Mailbox, i64>,
    /// Unread mail in each category of the inbox on screen.
    pub categories: HashMap<Category, i64>,
    pub smart: HashMap<Mailbox, SmartCountState>,
}

/// The source or availability of a smart mailbox's unread message count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SmartCountState {
    Local,
    Server,
    Pending,
    Unavailable,
}

/// What one Gmail search returned, so the folder it fills does not ask
/// again on every refresh. Gmail hands back every id in one 5-unit call
/// but charges 20 units for each message's metadata, so the ids are kept
/// and the metadata is fetched a screen at a time.
struct RemoteListing {
    queries: Vec<SearchQuery>,
    accounts: Vec<AccountId>,
    /// Each account's count of mail changes when the search went out. A
    /// change since, such as mail trashed from this folder or into it,
    /// leaves the search answering for mail as it was.
    changes: Vec<Option<u64>>,
    at: Instant,
    /// Per account: the ids the search returned, newest first, and the
    /// metadata fetched so far.
    pages: Vec<RemotePage>,
    notices: Vec<String>,
}

#[derive(Default)]
struct RemotePage {
    /// Whether the search has run for this account yet.
    listed: bool,
    /// The messages the search returned, with their threads.
    ids: Vec<crate::RemoteRef>,
    metas: Vec<MessageMeta>,
    /// Ids whose metadata has been asked for, from the front of `ids`.
    fetched: usize,
}

impl RemoteListing {
    /// Whether this is still the search the caller wants, and recent
    /// enough to answer from.
    fn answers(
        &self,
        queries: &[SearchQuery],
        accounts: &[AccountId],
        changes: &[Option<u64>],
    ) -> bool {
        self.queries == queries
            && self.accounts == accounts
            && self.changes == changes
            && self.at.elapsed() < REMOTE_FRESH
    }

    /// Whether every account has metadata for `wanted` distinct messages, or
    /// has no more ids to fetch.
    fn complete(&self, wanted: usize) -> bool {
        !self.pages.is_empty()
            && self
                .pages
                .iter()
                .all(|p| p.done() || p.metas.len() >= wanted)
    }
}

impl RemotePage {
    /// Whether Gmail has no more ids to fetch metadata for.
    fn done(&self) -> bool {
        self.listed && self.fetched >= self.ids.len()
    }
}

/// Set by whoever started a server search once they no longer want its
/// answer, such as the window when the person types on. The listing asks
/// the servers nothing more after that.
#[derive(Debug, Clone, Default)]
pub struct Stop(Arc<AtomicBool>);

impl Stop {
    pub fn stop(&self) {
        self.0.store(true, Ordering::Relaxed);
    }

    pub fn stopped(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// Where a page of a server search starts, and what stops it.
struct Reading<'a> {
    from: usize,
    stop: &'a Stop,
}

/// What a count reads.
#[derive(Clone, Copy)]
enum CountMode {
    /// Everything the sidebar shows; `refresh` lets it ask the servers.
    Full { refresh: bool },
    /// The inboxes only, from what is kept, for the tray and the Dock.
    InboxesOnly,
}

/// A server count expires after a mail change or a minute.
struct UnreadCounts {
    at: tokio::time::Instant,
    changes: u64,
    counts: HashMap<MailSet, i64>,
    pending: bool,
    request: u64,
    task: tokio::task::AbortHandle,
}

impl Drop for UnreadCounts {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Whether Archive is what no other mailbox holds, as on Gmail, which has
/// no Archive label. Every other server has an Archive folder to list.
pub(crate) fn archive_is_computed<A: Accounts>(accounts: &A, account_id: AccountId) -> bool {
    accounts
        .services(account_id)
        .is_some_and(|services| services.capabilities().native_search)
}

/// Reads mailboxes. One instance serves the window and the assistant.
pub struct Mailboxes<A: Accounts> {
    accounts: Arc<A>,
    db: Db,
    /// The last Gmail search, kept so a folder that reloads a second later
    /// costs nothing.
    remote: Mutex<Option<RemoteListing>>,
    browsed: Mutex<browse::Browser>,
    unread: Arc<Mutex<HashMap<AccountId, UnreadCounts>>>,
    smart_unread: Arc<Mutex<HashMap<(SmartMailbox, AccountId), smart_counts::Cached>>>,
    unread_request: AtomicU64,
    unread_changed: tokio::sync::watch::Sender<()>,
}

impl<A: Accounts> Mailboxes<A> {
    pub fn new(accounts: Arc<A>, db: Db) -> Self {
        Mailboxes {
            accounts,
            db,
            remote: Mutex::new(None),
            browsed: Mutex::new(browse::Browser::default()),
            unread: Arc::new(Mutex::new(HashMap::new())),
            smart_unread: Arc::new(Mutex::new(HashMap::new())),
            unread_request: AtomicU64::new(0),
            unread_changed: tokio::sync::watch::channel(()).0,
        }
    }

    /// A caller's own listing cursors over the same accounts and store.
    /// A first page from the assistant must not reset a window's next page.
    pub fn reader(&self) -> Self {
        Self::new(Arc::clone(&self.accounts), self.db.clone())
    }

    /// Throws away the kept Gmail search, so the next listing asks Gmail
    /// again. The window calls this when the reader asks for a refresh.
    pub fn forget_remote(&self) {
        *self.remote.lock().expect("remote listing poisoned") = None;
        self.unread.lock().expect("unread counts poisoned").clear();
        self.smart_unread
            .lock()
            .expect("smart counts poisoned")
            .clear();
    }

    /// Whether this listing needs a server, including an explicit mailbox
    /// on a service that offers paged browsing. Local mailboxes and other
    /// providers' labels keep their existing store queries.
    pub fn is_remote(&self, mailbox: &Mailbox) -> bool {
        mailbox.is_remote()
            || match mailbox {
                Mailbox::Label { account_id, .. } => self.paged_account(*account_id),
                Mailbox::Standard {
                    account_id,
                    which: Standard::Sent | Standard::Drafts,
                } => self.paged_account(*account_id),
                _ => false,
            }
    }

    /// Unified Sent and Drafts need server pages when an included account
    /// offers them. Other accounts keep their stored listings.
    pub fn is_remote_in(&self, mailbox: &Mailbox, scope: &Scope) -> bool {
        self.is_remote(mailbox)
            || matches!(mailbox, Mailbox::Unified(Standard::Sent | Standard::Drafts))
                && scope
                    .searched(None)
                    .iter()
                    .any(|a| self.paged_account(a.id))
    }

    /// Fills the preview of one visible row. IMAP headers carry no preview,
    /// so only IMAP, with or without Gmail's extensions, reads a missing body, through its unread-safe
    /// cache. Callers queue visible rows rather than whole mailbox pages.
    pub async fn preview(&self, target: Target) -> Result<Option<String>, SyncError> {
        self.preview_up_to(target, 140).await
    }

    /// A notification can request more text without lengthening stored list previews.
    pub async fn preview_up_to(
        &self,
        target: Target,
        characters: usize,
    ) -> Result<Option<String>, SyncError> {
        let wanted = target.clone();
        let Some((id, snippet)) = self
            .db
            .read(move |c| messages::preview_source(c, &wanted))
            .await?
        else {
            return Ok(None);
        };
        if !snippet.is_empty() && (characters <= 140 || snippet.chars().count() >= characters) {
            return Ok(Some(mailrs_mime::preview_up_to(Some(&snippet), characters)));
        }
        let (account, message_id) = (target.account_id, id.clone());
        let cached = self
            .db
            .read(move |c| mailrs_store::bodies::peek_body(c, account, &message_id))
            .await?;
        let body = if let Some(body) = cached {
            body
        } else {
            let Some(sync) = self.accounts.account(target.account_id) else {
                return Ok((!snippet.is_empty()).then_some(snippet));
            };
            if !matches!(
                &sync.services().mail,
                crate::AnyMail::Imap(_) | crate::AnyMail::GmailImap(_)
            ) {
                return Ok((!snippet.is_empty()).then_some(snippet));
            }
            sync.body(&id).await?
        };
        // Never turn encrypted mail's cached text into a persistent preview.
        if matches!(
            body.protection,
            Some(mailrs_domain::Protection::Encrypted | mailrs_domain::Protection::SmimeEnveloped)
        ) {
            return Ok(Some(String::new()));
        }
        let text = mailrs_mime::preview_text(&body)
            .filter(|text| !text.trim().is_empty())
            .or_else(|| body.html.map(|html| mailrs_mime::html::html_to_text(&html)));
        let text = text
            .as_deref()
            .filter(|text| !text.trim().is_empty())
            .unwrap_or(&snippet);
        let preview = mailrs_mime::preview_up_to(Some(text), characters);
        let snippet = mailrs_mime::preview(Some(text));
        let account = target.account_id;
        self.db
            .write(move |c| {
                messages::apply(
                    c,
                    account,
                    &[messages::Change::Preview {
                        message_id: id.clone(),
                        snippet,
                    }],
                )?;
                // Sync may have changed the conversation while its body arrived.
                Ok(messages::preview_source(c, &target)?
                    .filter(|(current, _)| current == &id)
                    .map(|_| preview))
            })
            .await
            .map_err(Into::into)
    }

    /// The page of `mailbox` that follows the rows the caller holds.
    pub async fn list(
        &self,
        mailbox: &Mailbox,
        scope: &Scope,
        view: &View,
        held: Loaded,
    ) -> Result<Listing, SyncError> {
        self.list_until(mailbox, scope, view, held, &Stop::default())
            .await
    }

    /// A preview of a server-listed mailbox from the store. It never
    /// advances a server cursor, and its size stays near the remote page.
    pub async fn cached_page(
        &self,
        mailbox: &Mailbox,
        scope: &Scope,
        view: &View,
    ) -> Result<Listing, SyncError> {
        let limit = view.limit.unwrap_or(REMOTE_PAGE).clamp(1, REMOTE_PAGE);
        let candidate_limit = if view.filter.active() {
            view.limit.unwrap_or(REMOTE_LIMIT).max(limit)
        } else {
            limit
        };
        let view = View {
            limit: Some(limit),
            sort: Default::default(),
            ..view.clone()
        };
        let mut page = Listing {
            title: mailbox.title(),
            empty: view.empty(mailbox),
            ..Listing::default()
        };
        match mailbox {
            Mailbox::Label { account_id, .. } | Mailbox::Standard { account_id, .. } => {
                if !scope.searched(Some(*account_id)).is_empty() {
                    page = self.stored(mailbox, &view, page, None).await?;
                }
            }
            Mailbox::Unified(which) => {
                for account in scope.searched(None) {
                    let individual = Mailbox::Standard {
                        account_id: account.id,
                        which: *which,
                    };
                    let stored = self
                        .stored(&individual, &view, Listing::default(), None)
                        .await?;
                    page.rows.extend(stored.rows);
                }
                page.rows.sort_by(|a, b| view.sort.cmp(a, b));
            }
            Mailbox::Folder { .. } | Mailbox::Smart(_) => {
                let queries = self
                    .folder_queries(mailbox, scope)
                    .into_iter()
                    .map(|(account, query)| (account.id, query))
                    .collect::<Vec<_>>();
                let page_size = limit.saturating_mul(queries.len());
                let now = view.local_now();
                let hits = self
                    .db
                    .read(move |c| {
                        let mut hits = Vec::new();
                        for (account, query) in queries {
                            let matched = mailrs_store::query::matching(
                                c,
                                account,
                                &query,
                                &now,
                                candidate_limit,
                            )?;
                            let ids: Vec<_> =
                                matched.into_iter().map(|hit| hit.message_id).collect();
                            hits.extend(messages::by_ids(c, account, &ids)?);
                        }
                        Ok(hits)
                    })
                    .await?;
                page.rows = summarize_search(hits, view.threading);
                page.rows.retain(|row| view.filter.matches(row));
                page.rows.truncate(page_size);
                page.rows = self.filed(page.rows).await?;
            }
            _ => {}
        }
        page.more = false;
        page.sorted = false;
        Ok(page)
    }

    /// The same account and folder conditions drive cached and remote rows.
    fn folder_queries<'a>(
        &self,
        mailbox: &Mailbox,
        scope: &'a Scope,
    ) -> Vec<(&'a Account, mailrs_domain::query::Query)> {
        match mailbox {
            Mailbox::Folder { account_id, folder } => scope
                .searched(*account_id)
                .into_iter()
                .map(|account| {
                    let query = folder.query_on(archive_is_computed(&*self.accounts, account.id));
                    (account, query)
                })
                .collect(),
            Mailbox::Smart(smart) => scope
                .searched(None)
                .into_iter()
                .filter_map(|account| smart.query_for(account.key()).map(|query| (account, query)))
                .collect(),
            _ => Vec::new(),
        }
    }

    /// The stored mail a search typed as `query` finds, newest first, in
    /// the accounts in scope or only in `only`. It asks no server, so the
    /// window can show it while the person is still typing and the
    /// servers' answer is on its way.
    pub async fn stored_search(
        &self,
        query: &str,
        only: Option<AccountId>,
        scope: &Scope,
        view: &View,
    ) -> Result<Listing, SyncError> {
        let mailbox = Mailbox::Search {
            query: query.to_string(),
            account_id: only,
        };
        let accounts: Vec<AccountId> = scope.searched(only).iter().map(|a| a.id).collect();
        let (text, now) = (query.to_string(), Local::now());
        let hits = self
            .db
            .read(move |c| {
                let mut hits = Vec::new();
                for account_id in accounts {
                    let names: Vec<String> = mailrs_store::labels::list_labels(c, account_id)?
                        .into_iter()
                        .map(|label| label.name)
                        .collect();
                    let tree = mailrs_domain::query::resolve_names(
                        mailrs_domain::query::parse(&text),
                        &names,
                    );
                    let matched =
                        mailrs_store::query::matching(c, account_id, &tree, &now, SEARCH_LIMIT)?;
                    let ids: Vec<String> = matched.into_iter().map(|m| m.message_id).collect();
                    hits.extend(mailrs_store::messages::by_ids(c, account_id, &ids)?);
                }
                Ok(hits)
            })
            .await?;
        let mut rows = summarize_search(hits, view.threading);
        rows.retain(|row| view.filter.matches(row));
        rows.truncate(SEARCH_LIMIT);
        let rows = self.filed(rows).await?;
        Ok(Listing {
            title: mailbox.title(),
            subtitle: query.to_string(),
            empty: view.empty(&mailbox),
            rows,
            ..Listing::default()
        })
    }

    /// `rows` made from single messages, with the folders the store has
    /// their mail in. Read on every listing, so a move shows in the folder
    /// a row names.
    async fn filed(&self, mut rows: Vec<ThreadSummary>) -> Result<Vec<ThreadSummary>, SyncError> {
        let filed = self.db.read(move |c| {
            threads::add_mailboxes(c, &mut rows)?;
            Ok(rows)
        });
        Ok(filed.await?)
    }

    /// [`Mailboxes::list`], giving up on a server search once `stop` is
    /// set: no request goes out after that, and one already out finishes
    /// so its connection stays usable. What came back by then is kept for
    /// the next listing of the same search.
    pub async fn list_until(
        &self,
        mailbox: &Mailbox,
        scope: &Scope,
        view: &View,
        held: Loaded,
        stop: &Stop,
    ) -> Result<Listing, SyncError> {
        let mut listing = self
            .list_unfiltered(mailbox, scope, view, held.clone(), stop)
            .await?;
        if view.filter.active() {
            let mut next = Loaded::rows(&listing.rows);
            if !listing.replace {
                next.count += held.count;
                if next.last.is_none() {
                    next.last = held.last;
                }
            }
            listing.next = Some(next);
            listing.rows.retain(|row| view.filter.matches(row));
        }
        Ok(listing)
    }

    async fn list_unfiltered(
        &self,
        mailbox: &Mailbox,
        scope: &Scope,
        view: &View,
        held: Loaded,
        stop: &Stop,
    ) -> Result<Listing, SyncError> {
        let from = held.count;
        let base = Listing {
            title: mailbox.title(),
            empty: view.empty(mailbox),
            ..Listing::default()
        };
        match mailbox {
            Mailbox::Label { account_id, .. } if self.is_remote(mailbox) => {
                if scope.searched(Some(*account_id)).is_empty() {
                    return Ok(base);
                }
                self.browse(
                    browse::Browse {
                        shown: mailbox,
                        mailbox,
                        revision: None,
                    },
                    scope,
                    view,
                    base,
                    held,
                    stop,
                )
                .await
            }
            Mailbox::Standard {
                account_id,
                which: which @ (Standard::Sent | Standard::Drafts),
            } if self.is_remote(mailbox) => {
                if scope.searched(Some(*account_id)).is_empty() {
                    return Ok(base);
                }
                if let Some(label) = self.standard_label(*account_id, *which) {
                    self.browse(
                        browse::Browse {
                            shown: mailbox,
                            mailbox: &label,
                            revision: None,
                        },
                        scope,
                        view,
                        base,
                        held,
                        stop,
                    )
                    .await
                } else {
                    self.stored(mailbox, view, base, held.last).await
                }
            }
            Mailbox::Unified(Standard::Sent | Standard::Drafts)
                if scope.searched(None).is_empty() =>
            {
                Ok(base)
            }
            Mailbox::Unified(which @ (Standard::Sent | Standard::Drafts))
                if self.is_remote_in(mailbox, scope) =>
            {
                self.browse_unified(*which, scope, view, base, held, stop)
                    .await
            }
            Mailbox::Search { query, account_id } => {
                let limit = view.limit.unwrap_or(SEARCH_LIMIT);
                let found = self
                    .remote(
                        &SearchQuery::Native(query.clone()),
                        *account_id,
                        scope,
                        &View {
                            limit: Some(limit),
                            ..view.clone()
                        },
                        base,
                        Reading { from, stop },
                    )
                    .await?;
                Ok(Listing {
                    subtitle: query.clone(),
                    ..found
                })
            }
            Mailbox::Smart(smart) if smart.query().is_none() => Ok(Listing {
                notices: vec![gettext("This smart mailbox has no conditions")],
                ..base
            }),
            Mailbox::Folder { .. } | Mailbox::Smart(_) => {
                let (targets, queries): (Vec<_>, Vec<_>) = self
                    .folder_queries(mailbox, scope)
                    .into_iter()
                    .map(|(account, query)| (account, SearchQuery::Tree(query)))
                    .unzip();
                self.remote_queries(queries, targets, view, base, Reading { from, stop })
                    .await
            }
            Mailbox::Scheduled => self.scheduled(view, base, from).await,
            Mailbox::Outbox => self.outbox(view, base, from).await,
            Mailbox::Reminders => self.reminders(view, base, from).await,
            Mailbox::FollowUp => self.follow_ups(view, base, from).await,
            _ => self.stored(mailbox, view, base, held.last).await,
        }
    }

    /// Wakes the window when a background account count is ready or expires.
    pub fn counts_changed(&self) -> tokio::sync::watch::Receiver<()> {
        self.unread_changed.subscribe()
    }

    fn server_counts(
        &self,
        sidebar: &[Mailbox],
        refresh: bool,
    ) -> HashMap<AccountId, HashMap<MailSet, i64>> {
        let ids: std::collections::BTreeSet<_> =
            sidebar.iter().filter_map(Mailbox::account).collect();
        let mut cached = self.unread.lock().expect("unread counts poisoned");
        cached.retain(|id, _| ids.contains(id));
        let mut counts = HashMap::new();
        for id in ids {
            let Some(sync) = self.accounts.account(id) else {
                cached.remove(&id);
                continue;
            };
            let changes = sync.mail_changes();
            if let Some(kept) = cached.get(&id) {
                if kept.changes == changes {
                    counts.insert(id, kept.counts.clone());
                }
                if kept.changes == changes && (kept.pending || kept.at.elapsed() < REMOTE_FRESH) {
                    continue;
                }
            }
            if !refresh {
                continue;
            }
            let request = self.unread_request.fetch_add(1, Ordering::Relaxed);
            let state = Arc::downgrade(&self.unread);
            let changed = self.unread_changed.clone();
            // Each account updates on its own; no network await holds up local badges.
            let mut moved = sync.watch_mail_changes();
            let task = tokio::spawn(async move {
                let answer = sync
                    .services()
                    .mail
                    .unread_counts()
                    .await
                    .unwrap_or_default();
                // The wait below runs a minute. An account that stops in
                // that time must not stay alive, with its connections and
                // caches, for the sake of this task.
                drop(sync);
                let Some(current) = state.upgrade() else {
                    return;
                };
                let saved = {
                    let mut cached = current.lock().expect("unread counts poisoned");
                    if let Some(kept) = cached.get_mut(&id)
                        && kept.request == request
                    {
                        kept.counts = answer;
                        kept.at = tokio::time::Instant::now();
                        kept.pending = false;
                        true
                    } else {
                        false
                    }
                };
                if !saved {
                    return;
                }
                changed.send_replace(());
                // An unopened folder can change without a local mail event,
                // and a write the server takes after the store showed it
                // sends none either, though the answer kept may have come
                // before the write. Wake the counts when this answer needs
                // another read.
                drop(current);
                tokio::select! {
                    () = tokio::time::sleep(REMOTE_FRESH) => {}
                    Ok(()) = moved.changed() => {}
                }
                let Some(current) = state.upgrade() else {
                    return;
                };
                let cached = current.lock().expect("unread counts poisoned");
                if cached.get(&id).is_some_and(|kept| kept.request == request) {
                    drop(cached);
                    changed.send_replace(());
                }
            });
            cached.insert(
                id,
                UnreadCounts {
                    at: tokio::time::Instant::now(),
                    changes,
                    counts: counts.get(&id).cloned().unwrap_or_default(),
                    pending: true,
                    request,
                    task: task.abort_handle(),
                },
            );
        }
        counts
    }

    /// Counts for every sidebar mailbox, plus the categories of the inbox
    /// on screen. Grouped queries cover the labels, the flags and the VIPs,
    /// so this costs a handful of queries rather than one per mailbox.
    pub async fn counts(
        &self,
        sidebar: &[Mailbox],
        shown: &Mailbox,
        view: &View,
    ) -> Result<Counts, SyncError> {
        self.counts_with(sidebar, shown, view, CountMode::Full { refresh: true })
            .await
    }

    /// Reads local mail and cached server counts without starting network work.
    /// Expired answers remain useful until mail changes invalidate them.
    pub async fn cached_counts(
        &self,
        sidebar: &[Mailbox],
        shown: &Mailbox,
        view: &View,
    ) -> Result<Counts, SyncError> {
        self.counts_with(sidebar, shown, view, CountMode::Full { refresh: false })
            .await
    }

    /// What the tray and the Dock show when no window is open: the counts
    /// of `inboxes` alone, from the store and the server answers already
    /// kept. It reads no folder, flag, reminder or outbox counts, and
    /// starts no network work. The numbers equal those of
    /// [`Mailboxes::counts`] for the same mailboxes.
    pub async fn inbox_counts(&self, inboxes: &[Mailbox]) -> Result<Counts, SyncError> {
        let shown = Mailbox::Unified(Standard::Inbox);
        self.counts_with(inboxes, &shown, &View::default(), CountMode::InboxesOnly)
            .await
    }

    async fn counts_with(
        &self,
        sidebar: &[Mailbox],
        shown: &Mailbox,
        view: &View,
        reading: CountMode,
    ) -> Result<Counts, SyncError> {
        let (refresh, light) = match reading {
            CountMode::Full { refresh } => (refresh, false),
            CountMode::InboxesOnly => (false, true),
        };
        let sidebar = sidebar.to_vec();
        let accounts = Arc::clone(&self.accounts);
        let remote_counts = self.server_counts(&sidebar, refresh);
        let (smart_counts, smart) = self
            .smart_counts(&sidebar, refresh && !light, view.local_now())
            .await?;
        let category_base = view
            .category
            .is_some()
            .then(|| shown.filter())
            .flatten()
            .filter(|_| shown.takes_categories());
        let (follow_ups, now, threading) = (view.follow_ups, view.now, view.threading);
        Ok(self
            .db
            .read(move |c| {
                let labels = threads::mail_counts(c)?;
                let mut folders = HashMap::new();
                for folder in Folder::ALL.into_iter().filter(|_| !light) {
                    folders.insert(folder, mailrs_store::query::folder_unread(c, folder)?);
                }
                let unread = |account, set: &MailSet| {
                    remote_counts
                        .get(&account)
                        .and_then(|counts| counts.get(set))
                        .copied()
                        .unwrap_or_else(|| labels.account(account, set).unread)
                };
                let flagged = match light {
                    true => HashMap::new(),
                    false => flags::mailbox_counts(c)?,
                };
                let waiting = if follow_ups && !light {
                    follow_ups::waiting_count(c, now)?
                } else {
                    0
                };
                let (scheduled, stuck) = match light {
                    true => (0, 0),
                    false => outbox::counts(c)?,
                };
                let reminders = match light {
                    true => 0,
                    false => reminders::count(c)?,
                };
                let vips: Vec<String> = sidebar
                    .iter()
                    .filter_map(|m| match m {
                        Mailbox::Vips { emails, .. } => Some(emails.iter().cloned()),
                        _ => None,
                    })
                    .flatten()
                    .collect();
                let from_vips = threads::sender_counts(c, &vips)?;
                let mut mailboxes = smart_counts;
                if !light {
                    mailboxes.insert(Mailbox::FollowUp, waiting);
                    mailboxes.insert(Mailbox::Scheduled, scheduled);
                    mailboxes.insert(Mailbox::Outbox, stuck);
                    mailboxes.insert(Mailbox::Reminders, reminders);
                }
                for mailbox in sidebar {
                    let count = match &mailbox {
                        Mailbox::Unified(which) => {
                            let count = labels.unified(&which.set());
                            if mailbox.counts_unread() {
                                count.unread
                                    + remote_counts
                                        .iter()
                                        .filter_map(|(id, counts)| {
                                            counts.get(&which.set()).map(|remote| {
                                                remote - labels.account(*id, &which.set()).unread
                                            })
                                        })
                                        .sum::<i64>()
                            } else {
                                count.threads
                            }
                        }
                        Mailbox::Standard { account_id, which } => {
                            let count = labels.account(*account_id, &which.set());
                            if mailbox.counts_unread() {
                                unread(*account_id, &which.set())
                            } else {
                                count.threads
                            }
                        }
                        Mailbox::Label {
                            account_id,
                            label_id,
                            ..
                        } => {
                            let count =
                                labels.account(*account_id, &MailSet::Mailbox(label_id.clone()));
                            if mailbox.counts_unread() {
                                unread(*account_id, &MailSet::Mailbox(label_id.clone()))
                            } else {
                                count.threads
                            }
                        }
                        Mailbox::Folder { .. } | Mailbox::Flag(_) | Mailbox::Vips { .. }
                            if light =>
                        {
                            continue;
                        }
                        Mailbox::Folder { account_id, folder } => {
                            let role = match folder {
                                Folder::Archive => Role::Archive,
                                Folder::Junk => Role::Junk,
                                Folder::Trash => Role::Trash,
                                Folder::AllMail => Role::All,
                            };
                            let local = &folders[folder];
                            let one = |id| {
                                remote_counts
                                    .get(&id)
                                    .and_then(|counts| counts.get(&MailSet::Role(role)))
                                    .copied()
                                    .unwrap_or_else(|| match archive_is_computed(&*accounts, id) {
                                        true => local.get(&id).copied().unwrap_or(0),
                                        // The folder's own unread threads.
                                        false => unread(id, &MailSet::Role(role)),
                                    })
                            };
                            match account_id {
                                Some(id) => one(*id),
                                None => local
                                    .keys()
                                    .chain(remote_counts.keys())
                                    .copied()
                                    .collect::<std::collections::BTreeSet<_>>()
                                    .into_iter()
                                    .map(one)
                                    .sum(),
                            }
                        }
                        Mailbox::Flag(color) => flagged.get(color).copied().unwrap_or(0),
                        Mailbox::Vips { emails, .. } => from_vips.unread(emails),
                        _ => continue,
                    };
                    mailboxes.insert(mailbox, count);
                }
                let categories = match category_base {
                    Some(filter) if threading => threads::category_unread_threads(c, &filter)?,
                    Some(filter) => threads::category_unread_messages(c, &filter)?,
                    None => HashMap::new(),
                };
                Ok(Counts {
                    mailboxes,
                    categories,
                    smart,
                })
            })
            .await?)
    }

    /// The rows for the threads a change event named, as they are now, with
    /// the mailbox's unread count so the header keeps up. A thread that left
    /// the mailbox is simply missing from `rows`, so a caller drops every row
    /// of a named thread before splicing these in. An account-specific
    /// mailbox ignores changes from other accounts. `None` when the mailbox
    /// has to be listed again from scratch.
    pub async fn changed(
        &self,
        mailbox: &Mailbox,
        changed: &[(AccountId, String)],
        view: &View,
    ) -> Result<Option<Changed>, SyncError> {
        if self.is_remote(mailbox)
            || matches!(mailbox, Mailbox::Unified(Standard::Sent | Standard::Drafts))
                && changed.iter().any(|(id, _)| self.paged_account(*id))
        {
            return Ok(None);
        }
        let Some(filter) = self.filter_of(mailbox, view) else {
            return Ok(None);
        };
        if changed.is_empty() {
            return Ok(None);
        }
        // Mailbox IDs and roles can match in different accounts. Preserve
        // the mailbox's account restriction before narrowing each query.
        // Unified lists have no account restriction and accept every thread.
        let account = mailbox.account();
        let mut per_account: HashMap<AccountId, Vec<String>> = HashMap::new();
        for (account_id, thread_id) in changed {
            if account.is_some_and(|here| *account_id != here) {
                continue;
            }
            per_account
                .entry(*account_id)
                .or_default()
                .push(thread_id.clone());
        }
        let threading = view.threading;
        let category = shown_category(mailbox, view);
        Ok(Some(
            self.db
                .read(move |c| {
                    let mut rows = Vec::new();
                    for (account_id, thread_ids) in per_account {
                        let limit = thread_ids.len() as i64;
                        let narrowed = filter
                            .clone()
                            .in_account(account_id)
                            .with_threads(thread_ids);
                        rows.extend(if threading {
                            threads::list_threads(c, &narrowed, 0, limit)?
                        } else {
                            // A thread can hold many messages, so ask for
                            // more rows than threads.
                            threads::list_messages(c, &narrowed, 0, limit * 100)?
                        });
                    }
                    name_recipients(&mut rows);
                    let unread = if threading {
                        threads::unread_threads(c, &filter)?
                    } else {
                        threads::unread_messages(c, &filter)?
                    };
                    Ok(Changed {
                        rows,
                        unread,
                        subtitle: unread_subtitle(unread, category),
                    })
                })
                .await?,
        ))
    }

    /// The store query for `mailbox`, narrowed to the chosen category when
    /// the mailbox is an inbox and categories are on.
    fn filter_of(&self, mailbox: &Mailbox, view: &View) -> Option<ThreadFilter> {
        let filter = mailbox
            .filter()?
            .with_list_filter(view.filter)
            .with_sort(view.sort);
        match view.category.filter(|_| mailbox.takes_categories()) {
            Some(category) => {
                let (any, none) = category.categories();
                Some(filter.with_categories(any, none))
            }
            None => Some(filter),
        }
    }

    /// A mailbox the store holds, from the row after `last`, or from the
    /// top when there is none. The page is read from where `last` sits in
    /// the order, so a deep page costs what the first one does.
    async fn stored(
        &self,
        mailbox: &Mailbox,
        view: &View,
        base: Listing,
        last: Option<ThreadSummary>,
    ) -> Result<Listing, SyncError> {
        let Some(filter) = self.filter_of(mailbox, view) else {
            return Ok(base);
        };
        let limit = view.limit.unwrap_or(PAGE);
        let (threading, first) = (view.threading, last.is_none());
        // One row past the page says whether another page follows.
        let asked = limit as i64 + 1;
        let (mut rows, unread) = self
            .db
            .read(move |c| {
                let rows = if threading {
                    threads::list_threads_after(c, &filter, last.as_ref(), asked)?
                } else {
                    threads::list_messages_after(c, &filter, last.as_ref(), asked)?
                };
                let unread = match (first, threading) {
                    (true, true) => threads::unread_threads(c, &filter)?,
                    (true, false) => threads::unread_messages(c, &filter)?,
                    (false, _) => 0,
                };
                Ok((rows, unread))
            })
            .await?;
        name_recipients(&mut rows);
        let more = rows.len() > limit;
        rows.truncate(limit);
        Ok(Listing {
            rows,
            unread,
            subtitle: if first {
                unread_subtitle(unread, shown_category(mailbox, view))
            } else {
                String::new()
            },
            more,
            sorted: true,
            ..base
        })
    }

    /// Lists a Gmail search across the accounts in scope, one row per
    /// conversation when threading is on, skipping the `from` rows the
    /// caller already has.
    ///
    /// The ids come from one 5-unit call per account and are kept for
    /// [`REMOTE_FRESH`]; metadata costs 20 units a message, so it is fetched
    /// [`REMOTE_PAGE`] rows at a time as the reader scrolls. Opening Junk
    /// with 100 messages in it costs 505 units rather than 2,005, and opening
    /// it again a moment later costs nothing.
    async fn remote(
        &self,
        query: &SearchQuery,
        only: Option<AccountId>,
        scope: &Scope,
        view: &View,
        base: Listing,
        Reading { from, stop }: Reading<'_>,
    ) -> Result<Listing, SyncError> {
        let targets = scope.searched(only);
        let queries = vec![query.clone(); targets.len()];
        self.remote_queries(queries, targets, view, base, Reading { from, stop })
            .await
    }

    async fn remote_queries(
        &self,
        queries: Vec<SearchQuery>,
        targets: Vec<&Account>,
        view: &View,
        base: Listing,
        Reading { from, stop }: Reading<'_>,
    ) -> Result<Listing, SyncError> {
        if targets.is_empty() {
            return Ok(base);
        }
        let limit = view.limit.unwrap_or(REMOTE_LIMIT);
        let many = targets.len() > 1;
        let ids: Vec<AccountId> = targets.iter().map(|a| a.id).collect();
        // Read before the search goes out, so a change made while it runs
        // leaves the next listing asking again.
        let changes: Vec<Option<u64>> = ids
            .iter()
            .map(|id| self.accounts.account(*id).map(|sync| sync.mail_changes()))
            .collect();

        let kept = {
            let mut held = self.remote.lock().expect("remote listing poisoned");
            match held.take() {
                Some(listing) if listing.answers(&queries, &ids, &changes) => Some(listing),
                _ => None,
            }
        };
        let mut listing = kept.unwrap_or_else(|| RemoteListing {
            queries,
            accounts: ids,
            changes,
            at: Instant::now(),
            pages: Vec::new(),
            notices: Vec::new(),
        });

        // Grouping messages into conversations can leave a page with fewer
        // rows than it fetched messages, so keep asking until the page the
        // reader wants has rows in it or Gmail has no more ids.
        let mut wanted = (from + REMOTE_PAGE).min(limit);
        let mut rows = Self::rows(&listing, view, limit);
        while rows.len() <= from && !listing.complete(wanted) && !stop.stopped() {
            self.fetch_page(&mut listing, &targets, limit, wanted, stop)
                .await;
            rows = Self::rows(&listing, view, limit);
            wanted = (wanted + REMOTE_PAGE).min(limit);
            if wanted >= limit && listing.complete(wanted) {
                break;
            }
        }

        let more = rows.len() < limit && !listing.complete(limit);
        let notices = listing.notices.clone();
        *self.remote.lock().expect("remote listing poisoned") = Some(listing);
        // With several accounts the rows the second page fetches sort above
        // rows the first one gave, so the whole merged list answers, as
        // `browse_unified` does, and the window replaces what it holds. One
        // account's rows keep their order, and a page holds the new ones.
        let replace = many;
        if !replace {
            rows = rows.split_off(from.min(rows.len()));
        }
        let rows = self.filed(rows).await?;
        Ok(Listing {
            rows,
            notices,
            more,
            replace,
            ..base
        })
    }

    /// Fetches metadata toward `wanted` distinct messages per account, listing
    /// the ids first for an account that has none yet. An account whose
    /// server did not run the search says so once, when it is listed.
    async fn fetch_page(
        &self,
        listing: &mut RemoteListing,
        targets: &[&Account],
        limit: usize,
        wanted: usize,
        stop: &Stop,
    ) {
        if listing.pages.is_empty() {
            listing.pages = targets.iter().map(|_| RemotePage::default()).collect();
        }
        let loads = targets
            .iter()
            .zip(listing.pages.drain(..))
            .zip(&listing.queries)
            .map(|((account, mut page), query)| {
                let sync = self.accounts.account(account.id);
                async move {
                    let Some(sync) = sync else {
                        return Ok((page, false));
                    };
                    let mut store_only = false;
                    if stop.stopped() {
                        return Ok((page, store_only));
                    }
                    if !page.listed {
                        let found = sync.search_listing(query, limit).await?;
                        page.ids = found.refs;
                        store_only = found.store_only;
                        page.listed = true;
                    }
                    let take = (page.fetched + wanted.saturating_sub(page.metas.len()))
                        .min(page.ids.len());
                    if take > page.fetched && !stop.stopped() {
                        let next = sync.metadata_of(&page.ids[page.fetched..take]).await?;
                        // An alias on this page can resolve to a message an earlier
                        // page already holds. Keep row offsets based on unique mail.
                        let mut held: HashSet<String> =
                            page.metas.iter().map(|meta| meta.id.clone()).collect();
                        page.metas
                            .extend(next.into_iter().filter(|meta| held.insert(meta.id.clone())));
                        page.fetched = take;
                    }
                    Ok((page, store_only))
                }
            });
        let results: Vec<Result<(RemotePage, bool), SyncError>> =
            futures::future::join_all(loads).await;
        for (account, result) in targets.iter().zip(results) {
            match result {
                Ok((page, store_only)) => {
                    if store_only {
                        listing.notices.push(fill(
                            &gettext(
                                "Results for {account} come from the mail on this computer alone",
                            ),
                            &[("account", &account.email)],
                        ));
                    }
                    listing.pages.push(page);
                }
                // The account is done for this listing: a page left
                // unlisted would be asked again at once, and an account
                // whose search keeps failing would keep the loop going.
                Err(err) => {
                    listing.notices.push(load_notice(&account.email, &err));
                    listing.pages.push(RemotePage {
                        listed: true,
                        ..RemotePage::default()
                    });
                }
            }
        }
    }

    /// The rows of a kept search, merged across its accounts and newest
    /// first.
    fn rows(listing: &RemoteListing, view: &View, limit: usize) -> Vec<ThreadSummary> {
        let hits: Vec<MessageMeta> = listing
            .pages
            .iter()
            .flat_map(|p| p.metas.iter().cloned())
            .collect();
        let mut rows = summarize_search(hits, view.threading);
        rows.truncate(limit);
        rows
    }

    async fn scheduled(
        &self,
        view: &View,
        mut base: Listing,
        from: usize,
    ) -> Result<Listing, SyncError> {
        if from > 0 {
            return Ok(base);
        }
        let mut items = self
            .db
            .read(|c| {
                outbox::scheduled(c)?
                    .into_iter()
                    .map(|item| {
                        let has_attachments = queued_has_attachments(c, &item)?;
                        Ok((item, has_attachments))
                    })
                    .collect::<mailrs_store::Result<Vec<_>>>()
            })
            .await?;
        self.fill_queued_attachments(&mut items, &mut base.notices)
            .await;
        let now = view.local_now();
        let rows: Vec<ThreadSummary> = items
            .iter()
            .map(|(item, has_attachments)| ThreadSummary {
                account_id: item.account_id,
                id: item
                    .thread_id
                    .clone()
                    .unwrap_or_else(|| outbox_row(item.id)),
                message_id: item.message_id.clone(),
                last_message_at: item.send_at,
                subject: item.subject.clone(),
                snippet: waiting_line(item, now),
                from: recipients_of(item),
                recipient: first_recipient(item).map(Box::new),
                message_count: 1,
                has_attachments: has_attachments.unwrap_or(false),
                scheduled: true,
                held: crate::outbox::server_holds(item),
                ..ThreadSummary::default()
            })
            .collect();
        Ok(Listing {
            subtitle: counted(rows.len()),
            rows,
            ..base
        })
    }

    /// The Outbox: what could not go out, why, and when the next try is.
    /// A row is named after its own place in the table rather than after a
    /// Gmail thread, because a message that never reached Gmail has none.
    async fn outbox(
        &self,
        view: &View,
        mut base: Listing,
        from: usize,
    ) -> Result<Listing, SyncError> {
        if from > 0 {
            return Ok(base);
        }
        let mut items = self
            .db
            .read(|c| {
                outbox::stuck(c)?
                    .into_iter()
                    .map(|item| {
                        let has_attachments = queued_has_attachments(c, &item)?;
                        Ok((item, has_attachments))
                    })
                    .collect::<mailrs_store::Result<Vec<_>>>()
            })
            .await?;
        self.fill_queued_attachments(&mut items, &mut base.notices)
            .await;
        let now = view.local_now();
        let rows: Vec<ThreadSummary> = items
            .iter()
            .map(|(item, has_attachments)| ThreadSummary {
                account_id: item.account_id,
                id: outbox_row(item.id),
                last_message_at: item.send_at,
                subject: item.subject.clone(),
                snippet: waiting_line(item, now),
                from: recipients_of(item),
                recipient: first_recipient(item).map(Box::new),
                message_count: 1,
                has_attachments: has_attachments.unwrap_or(false),
                ..ThreadSummary::default()
            })
            .collect();
        Ok(Listing {
            subtitle: counted(rows.len()),
            rows,
            ..base
        })
    }

    // Gmail can hold a draft before history has brought its metadata here.
    // Fetch only those missing messages, keeping local bytes authoritative.
    async fn fill_queued_attachments(
        &self,
        items: &mut [(outbox::Queued, Option<bool>)],
        notices: &mut Vec<String>,
    ) {
        let mut missing = HashMap::<AccountId, Vec<String>>::new();
        for (item, attachments) in items.iter() {
            if attachments.is_none()
                && let Some(id) = &item.message_id
            {
                missing.entry(item.account_id).or_default().push(id.clone());
            }
        }
        for (account_id, ids) in missing {
            let found = match self.accounts.account(account_id) {
                Some(sync) => sync.fetch_metadata(&ids).await,
                None => Err(SyncError::UnknownAccount(account_id)),
            };
            match found {
                Ok(metas) => {
                    let files: HashMap<_, _> = metas
                        .into_iter()
                        .map(|meta| (meta.id, meta.has_attachments))
                        .collect();
                    for (item, attachments) in items.iter_mut() {
                        if item.account_id == account_id && attachments.is_none() {
                            *attachments = item
                                .message_id
                                .as_ref()
                                .and_then(|id| files.get(id))
                                .copied();
                        }
                    }
                }
                Err(err) => notices.push(err.to_string()),
            }
        }
    }

    async fn reminders(
        &self,
        view: &View,
        base: Listing,
        from: usize,
    ) -> Result<Listing, SyncError> {
        if from > 0 {
            return Ok(base);
        }
        let waiting = self
            .db
            .read(|c| {
                let mut rows = Vec::new();
                for item in reminders::list(c)? {
                    let stored = threads::get_thread(c, item.account_id, &item.thread_id)?;
                    rows.push((item, stored));
                }
                Ok(rows)
            })
            .await?;
        let now = view.local_now();
        let rows = waiting
            .into_iter()
            .map(|(item, stored)| {
                let mut row = stored.unwrap_or_else(|| ThreadSummary {
                    account_id: item.account_id,
                    id: item.thread_id.clone(),
                    subject: item.subject.clone(),
                    message_count: 1,
                    ..ThreadSummary::default()
                });
                row.snippet = fill(
                    &gettext("Returns {when}"),
                    &[("when", &future_date(item.remind_at, now))],
                );
                row.last_message_at = item.remind_at;
                row
            })
            .collect();
        Ok(Listing { rows, ..base })
    }

    async fn follow_ups(
        &self,
        view: &View,
        base: Listing,
        from: usize,
    ) -> Result<Listing, SyncError> {
        if from > 0 || !view.follow_ups {
            return Ok(base);
        }
        let now = view.now;
        let waiting = self
            .db
            .read(move |c| {
                let mut rows = Vec::new();
                for item in follow_ups::waiting(c, now)? {
                    let stored = threads::get_thread(c, item.account_id, &item.thread_id)?;
                    rows.push((item, stored));
                }
                Ok(rows)
            })
            .await?;
        let rows: Vec<ThreadSummary> = waiting
            .into_iter()
            .map(|(item, stored)| {
                let mut row = stored.unwrap_or_else(|| ThreadSummary {
                    account_id: item.account_id,
                    id: item.thread_id.clone(),
                    subject: item.subject.clone(),
                    message_count: 1,
                    ..ThreadSummary::default()
                });
                let names: Vec<&str> = item.to.iter().map(|a| a.display()).collect();
                row.from = if names.is_empty() {
                    gettext("No recipients")
                } else {
                    fill(
                        &gettext("To {recipients}"),
                        &[("recipients", &names.join(", "))],
                    )
                };
                row.recipient = item.to.first().cloned().map(Box::new);
                row.snippet = waited(now - item.sent_at);
                row.last_message_at = item.sent_at;
                row
            })
            .collect();
        let subtitle = match rows.len() {
            0 => String::new(),
            count => fill_plural(
                "{count} conversation",
                "{count} conversations",
                count,
                &[("count", &count.to_string())],
            ),
        };
        Ok(Listing {
            rows,
            subtitle,
            ..base
        })
    }
}

/// The inbox category the list is narrowed to, if any.
fn shown_category(mailbox: &Mailbox, view: &View) -> Option<Category> {
    view.category.filter(|_| mailbox.takes_categories())
}

/// "3 unread · Primary": the unread count, then the inbox category on
/// screen. Either part drops out when it has nothing to say.
fn unread_subtitle(unread: i64, category: Option<Category>) -> String {
    let category = category.filter(|c| *c != Category::All).map(Category::name);
    if unread <= 0 {
        return category.unwrap_or_default();
    }
    let count = unread.to_string();
    let n = unread as usize;
    match category {
        Some(category) => fill_plural(
            "{count} unread · {category}",
            "{count} unread · {category}",
            n,
            &[("count", &count), ("category", &category)],
        ),
        None => fill_plural("{count} unread", "{count} unread", n, &[("count", &count)]),
    }
}

/// "Sent 5 days ago, no reply yet".
fn waited(elapsed: EpochMillis) -> String {
    match elapsed / DAY {
        1 => gettext("Sent yesterday, no reply yet"),
        days => fill_plural(
            "Sent {days} day ago, no reply yet",
            "Sent {days} days ago, no reply yet",
            days.max(0) as usize,
            &[("days", &days.to_string())],
        ),
    }
}

/// What an Outbox row is named, since a message that never reached Gmail
/// has no thread to be named after. The window reads its place in the
/// table back out with [`outbox_id`].
pub fn outbox_row(id: i64) -> String {
    format!("outbox:{id}")
}

/// The message an Outbox row stands for, or `None` for an ordinary row.
pub fn outbox_id(row_id: &str) -> Option<i64> {
    row_id.strip_prefix("outbox:")?.parse().ok()
}

// Local bytes describe the queued version; once the server holds it,
// only that draft's metadata applies, not the rest of its conversation.
// None means history has not supplied the metadata yet.
fn queued_has_attachments(
    conn: &rusqlite::Connection,
    item: &outbox::Queued,
) -> mailrs_store::Result<Option<bool>> {
    if let Some(raw) = &item.raw {
        return Ok(Some(mailrs_mime::summary(raw).has_files));
    }
    let Some(id) = &item.message_id else {
        return Ok(Some(false));
    };
    Ok(
        messages::by_ids(conn, item.account_id, std::slice::from_ref(id))?
            .first()
            .map(|message| message.has_attachments),
    )
}

/// Who a waiting message goes to, as its row shows it.
fn recipients_of(message: &outbox::Queued) -> String {
    if message.recipients.is_empty() {
        return gettext("No recipients");
    }
    fill(
        &gettext("To {recipients}"),
        &[("recipients", &message.recipients)],
    )
}

/// The first person a waiting message goes to, for its row's avatar.
/// Read from the message's own To header, so a name holding a comma
/// stays whole. A message the server holds has no bytes here, and its
/// row takes the list's words as the name.
fn first_recipient(message: &outbox::Queued) -> Option<Address> {
    if let Some(found) = message
        .raw
        .as_deref()
        .and_then(mailrs_mime::first_recipient)
    {
        return Some(found);
    }
    (!message.recipients.is_empty()).then(|| Address {
        name: Some(message.recipients.clone()),
        email: String::new(),
    })
}

/// What a queued message's row says under the subject, and what the
/// conversation pane says above the message. A Send Later message says
/// when it goes; one in the Outbox says why it has not gone and when the
/// next try is.
pub fn waiting_line(message: &outbox::Queued, now: DateTime<Local>) -> String {
    // A server that still holds a message a quarter of an hour after its
    // hour is late, and the row says so rather than an hour long gone.
    const LATE: i64 = 15 * 60_000;
    if message.problem.is_none()
        && message.held.is_some()
        && now.timestamp_millis() >= message.send_at.saturating_add(LATE)
    {
        // A hold whose answer was lost may never have reached the server,
        // so the row says only what is known.
        return match crate::outbox::server_holds(message) {
            true => gettext("The server has not sent this message yet."),
            false => gettext("Penguin Mail has not confirmed that the server took this message."),
        };
    }
    let Some(problem) = message.problem.as_deref() else {
        let when = sending_date(message.send_at, now);
        return match crate::outbox::server_holds(message) {
            // The server sends it at the hour whether or not this computer
            // is on. The list row shows the second line under the first.
            true => format!(
                "{}\n{}",
                fill(&gettext("Sends {when}."), &[("when", &when)]),
                gettext("The server sends it even if Penguin Mail is closed."),
            ),
            false => fill(&gettext("Sends {when}"), &[("when", &when)]),
        };
    };
    // A hold whose fate nobody could learn: the app never tried to send
    // it, so neither "trying again" nor "stopped trying" is true. The
    // preview holds two lines, so what to do comes first.
    if message.held.is_some() {
        return gettext("Check Sent. Penguin Mail could not confirm it went out.");
    }
    if crate::outbox::canceled_elsewhere_row(message) {
        return gettext("Canceled in another app.");
    }
    let unsent = gettext("Not sent");
    let problem = match problem.trim_end_matches(['.', ' ']) {
        "" => unsent.as_str(),
        said => said,
    };
    match crate::backoff::retry_delay(message.attempts) {
        Some(_) => fill(
            &gettext("{problem}. Trying again {when}"),
            &[
                ("problem", problem),
                ("when", &future_date(message.send_at, now)),
            ],
        ),
        None => fill(
            &gettext("{problem}. Penguin Mail stopped trying"),
            &[("problem", problem)],
        ),
    }
}

/// How many messages a waiting list holds, for its header.
fn counted(rows: usize) -> String {
    match rows {
        0 => String::new(),
        count => fill_plural(
            "{count} message",
            "{count} messages",
            count,
            &[("count", &count.to_string())],
        ),
    }
}

/// When a scheduled message goes out or a reminder returns: "today at
/// 21:00", "tomorrow at 08:00", "Monday at 08:00" within the week, then
/// "Tue 3 Nov at 08:00".
pub fn future_date(ts: EpochMillis, now: DateTime<Local>) -> String {
    date_words(ts, now, true)
}

/// When a Send Later message goes: "today at 21:00", "tomorrow at
/// 08:00", then "Fri 16 Oct at 09:00", since a weekday alone reads as
/// this week's on a row that may wait longer.
fn sending_date(ts: EpochMillis, now: DateTime<Local>) -> String {
    date_words(ts, now, false)
}

/// `future_date`, with or without the bare weekday for the coming week.
fn date_words(ts: EpochMillis, now: DateTime<Local>, weekdays: bool) -> String {
    use chrono::Datelike;
    let Some(when) = Local.timestamp_millis_opt(ts).single() else {
        return String::new();
    };
    // The patterns are translated whole, so a language that puts the
    // time first can, and the names come in the interface's language.
    let pattern = match (when.date_naive() - now.date_naive()).num_days() {
        ..=0 => gettext("today at %H:%M"),
        1 => gettext("tomorrow at %H:%M"),
        2..=6 if weekdays => gettext("%A at %H:%M"),
        _ if when.year() == now.year() => gettext("%a %-d %b at %H:%M"),
        _ => gettext("%-d %b %Y at %H:%M"),
    };
    when.format_localized(&pattern, date_locale()).to_string()
}

/// Names a row whose newest message the account sent after the person it
/// went to ("To Ana"), the way Outbox and Follow Up rows read. The store
/// fills `recipient` for those rows; the row's face follows it.
pub fn name_recipients(rows: &mut [ThreadSummary]) {
    for row in rows {
        if let Some(to) = &row.recipient {
            row.from = fill(&gettext("To {recipients}"), &[("recipients", to.display())]);
        }
    }
}

/// Turns search hits into list rows, newest first: one per thread when
/// `grouped`, one per message otherwise.
pub fn summarize_search(mut hits: Vec<MessageMeta>, grouped: bool) -> Vec<ThreadSummary> {
    hits.sort_by_key(|m| std::cmp::Reverse(m.date));
    if !grouped {
        return hits.into_iter().map(|hit| row_of(&hit, true)).collect();
    }
    let mut rows: Vec<(ThreadSummary, EpochMillis)> = Vec::new();
    // A browsed mailbox has no total row cap. Find each conversation by
    // key rather than scanning the whole loaded prefix for every reply.
    let mut positions = HashMap::<_, usize>::new();
    for hit in hits {
        let key = (hit.account_id, hit.thread_id.clone());
        if let Some(&at) = positions.get(&key) {
            let (row, oldest) = &mut rows[at];
            row.message_count += 1;
            row.unread |= hit.is_unread();
            row.starred |= hit.is_flagged();
            row.has_attachments |= hit.has_attachments;
            row.muted |= hit.is_muted();
            if hit.date <= *oldest {
                *oldest = hit.date;
                row.subject = hit.subject.clone();
            }
            continue;
        }
        let date = hit.date;
        positions.insert(key, rows.len());
        rows.push((row_of(&hit, false), date));
    }
    rows.into_iter().map(|(row, _)| row).collect()
}

/// One search hit as a list row. With `alone` the row stands for the one
/// message rather than for its whole thread.
fn row_of(hit: &MessageMeta, alone: bool) -> ThreadSummary {
    // A message in Sent went from the account: the row names who it went to.
    let recipient = hit
        .in_role(Role::Sent)
        .then(|| hit.to.first().cloned().map(Box::new))
        .flatten();
    let mut row = ThreadSummary {
        account_id: hit.account_id,
        id: hit.thread_id.clone(),
        message_id: alone.then(|| hit.id.clone()),
        preview_message_id: Some(hit.id.clone()),
        last_message_at: hit.date,
        subject: hit.subject.clone(),
        snippet: hit.snippet.clone(),
        from: hit
            .from
            .as_ref()
            .map(|a| a.display().to_string())
            .unwrap_or_default(),
        message_count: 1,
        unread: hit.is_unread(),
        starred: hit.is_flagged(),
        has_attachments: hit.has_attachments,
        muted: hit.is_muted(),
        flag_color: None,
        from_email: hit
            .from
            .as_ref()
            .map(|a| a.email.clone())
            .unwrap_or_default(),
        invitation: false,
        booking: None,
        protection: None,
        security: None,
        scheduled: false,
        held: false,
        recipient,
        mailboxes: Box::default(),
    };
    name_recipients(std::slice::from_mut(&mut row));
    row
}

#[cfg(test)]
mod tests {
    use mailrs_domain::{Address, Folder, MailSet, MessageMeta, Role, ThreadSummary};

    use mailrs_domain::Category;

    use super::{Mailbox, Standard, summarize_search, unread_subtitle, waited};

    #[test]
    fn read_all_scope_names_the_folder_a_row_lists() {
        let scope = |mailbox: Mailbox| mailbox.read_all_scope();
        let inbox = MailSet::Role(Role::Inbox);
        assert_eq!(
            scope(Mailbox::Unified(Standard::Inbox)),
            Some((None, inbox.clone()))
        );
        assert_eq!(
            scope(Mailbox::Standard {
                account_id: 3,
                which: Standard::Inbox
            }),
            Some((Some(3), inbox))
        );
        assert_eq!(
            scope(Mailbox::Folder {
                account_id: Some(3),
                folder: Folder::Junk
            }),
            Some((Some(3), MailSet::Role(Role::Junk)))
        );
        let own = Mailbox::Label {
            account_id: 3,
            label_id: "L1".into(),
            name: "Bills".into(),
        };
        assert_eq!(scope(own), Some((Some(3), MailSet::Mailbox("L1".into()))));
        // Flagged and Muted are marks, not folders; All Mail lists no one folder.
        assert_eq!(scope(Mailbox::Unified(Standard::Flagged)), None);
        assert_eq!(
            scope(Mailbox::Folder {
                account_id: None,
                folder: Folder::AllMail
            }),
            None
        );
        assert_eq!(scope(Mailbox::Outbox), None);
    }

    #[test]
    fn a_row_sent_by_the_account_reads_to_its_recipient() {
        let mut rows = vec![
            ThreadSummary {
                from: "Me".into(),
                recipient: Some(Box::new(Address {
                    name: Some("Ana Lima".into()),
                    email: "ana@example.com".into(),
                })),
                ..ThreadSummary::default()
            },
            ThreadSummary {
                from: "Ines Duarte".into(),
                ..ThreadSummary::default()
            },
        ];
        super::name_recipients(&mut rows);
        assert_eq!(rows[0].from, "To Ana Lima");
        assert_eq!(rows[1].from, "Ines Duarte");
    }

    #[test]
    fn a_waiting_message_is_drawn_for_its_first_recipient() {
        let message = super::outbox::Queued {
            recipients: "Doe, Jane, Ines Duarte".into(),
            raw: Some(b"To: \"Doe, Jane\" <jane@example.org>, ines@example.org\r\n\r\nHi".to_vec()),
            ..Default::default()
        };
        let jane = super::first_recipient(&message).expect("a recipient");
        assert_eq!(
            (jane.name.as_deref(), jane.email.as_str()),
            (Some("Doe, Jane"), "jane@example.org")
        );
        // Held on the server, with no bytes here: the list's words, whole.
        let held = super::outbox::Queued {
            recipients: "Theo Brandt".into(),
            ..Default::default()
        };
        assert_eq!(
            super::first_recipient(&held).and_then(|a| a.name),
            Some("Theo Brandt".into())
        );
        assert!(super::first_recipient(&super::outbox::Queued::default()).is_none());
    }

    #[test]
    fn an_empty_search_says_what_to_try_next() {
        let search = super::Mailbox::Search {
            query: "kites".into(),
            account_id: None,
        };
        assert_eq!(
            search.empty().description,
            "Try other words, or fewer of them."
        );
    }

    #[test]
    fn empty_reminders_say_how_one_gets_there() {
        assert!(
            super::Mailbox::Reminders
                .empty()
                .description
                .contains("Remind Me")
        );
    }

    #[test]
    fn an_empty_outbox_shows_the_outbox_tray() {
        assert_eq!(
            super::Mailbox::Outbox.empty().icon,
            "penguin-mail-outgoing-symbolic"
        );
    }

    #[test]
    fn the_subtitle_names_the_chosen_category() {
        assert_eq!(
            unread_subtitle(6, Some(Category::Primary)),
            "6 unread · Primary"
        );
        assert_eq!(unread_subtitle(0, Some(Category::Social)), "Social");
    }

    #[test]
    fn the_subtitle_without_a_category_is_the_count() {
        assert_eq!(unread_subtitle(6, None), "6 unread");
        assert_eq!(unread_subtitle(0, None), "");
        assert_eq!(unread_subtitle(6, Some(Category::All)), "6 unread");
    }

    const DAY: i64 = 24 * 60 * 60 * 1000;

    fn hit(id: &str, thread: &str, date: i64, subject: &str, labels: &[&str]) -> MessageMeta {
        let mut meta = MessageMeta {
            account_id: 1,
            id: id.into(),
            thread_id: thread.into(),
            rfc822_msgid: None,
            from: Some(Address {
                name: Some(format!("Sender {id}")),
                email: format!("{id}@example.com"),
            }),
            to: vec![],
            cc: vec![],
            subject: subject.into(),
            date,
            snippet: format!("snippet {id}"),
            size: 0,
            has_attachments: false,
            held: Default::default(),
            roles: vec![],
            list_unsubscribe: None,
            one_click: false,
        };
        let labels: Vec<String> = labels.iter().map(|l| l.to_string()).collect();
        mailrs_gmail::labels::set_label_ids(&mut meta, &labels);
        meta
    }

    #[test]
    fn hits_group_by_thread_newest_first() {
        let rows = summarize_search(
            vec![
                hit("a1", "ta", 100, "Plans", &[]),
                hit("b1", "tb", 300, "Other", &["STARRED"]),
                hit("a2", "ta", 200, "Re: Plans", &["UNREAD"]),
            ],
            true,
        );
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].id, "tb");
        assert!(rows[0].starred);
        let plans = &rows[1];
        assert_eq!(
            (
                plans.message_count,
                plans.subject.as_str(),
                plans.from.as_str()
            ),
            (2, "Plans", "Sender a2")
        );
        assert!(plans.unread);
        assert_eq!(plans.last_message_at, 200);
        assert_eq!(plans.preview_message_id.as_deref(), Some("a2"));
        assert!(plans.message_id.is_none());
    }

    #[test]
    fn a_hit_in_sent_reads_to_its_first_recipient() {
        let mut sent = hit("s1", "ts", 100, "Hello", &[]);
        sent.roles = vec![Role::Sent];
        sent.to = vec![Address {
            name: None,
            email: "ana@example.com".into(),
        }];
        let rows = summarize_search(vec![sent, hit("r1", "tr", 50, "Hi", &[])], true);
        assert_eq!(rows[0].from, "To ana@example.com");
        assert_eq!(rows[1].from, "Sender r1");
    }

    #[test]
    fn ungrouped_hits_stay_separate() {
        let rows = summarize_search(
            vec![
                hit("a1", "ta", 100, "Plans", &[]),
                hit("a2", "ta", 200, "Re: Plans", &[]),
            ],
            false,
        );
        let ids: Vec<Option<&str>> = rows.iter().map(|r| r.message_id.as_deref()).collect();
        assert_eq!(ids, [Some("a2"), Some("a1")]);
        assert_eq!(rows[0].subject, "Re: Plans");
    }

    #[test]
    fn the_wait_reads_in_whole_days() {
        assert_eq!(waited(5 * DAY + 3), "Sent 5 days ago, no reply yet");
        assert_eq!(waited(DAY), "Sent yesterday, no reply yet");
    }
}
