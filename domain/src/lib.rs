//! Types shared by every Penguin Mail crate. Conversions only, no I/O.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::mailbox::keyword;
use crate::translate::gettext;

pub mod alike;
pub mod booking;
pub mod calendar;
pub mod category;
pub mod contact;
pub mod files;
mod folder;
pub mod invitation;
mod location;
pub mod mailbox;
pub mod net;
pub mod query;
pub mod security;
pub mod sign_in_page;
pub mod smart;
pub mod subject;
mod target;
pub mod translate;

pub use category::Category;
pub use folder::Folder;
pub use invitation::Invitation;
pub use location::Location;
pub use mailbox::{
    Applied, MailSet, MailboxKind, Membership, Memberships, Provider, RemoteMailbox, RemoveSetting,
    Role,
};
pub use smart::SmartMailbox;
pub use target::Target;

/// Local database id of an account. Gmail has no account id of its own.
pub type AccountId = i64;

/// Milliseconds since the Unix epoch, the unit of Gmail's `internalDate`.
pub type EpochMillis = i64;

/// A stored or typed string that names no known variant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnknownVariant(pub String);

impl fmt::Display for UnknownVariant {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "unknown variant: {}", self.0)
    }
}

impl std::error::Error for UnknownVariant {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AccountState {
    Ok,
    Bootstrapping,
    NeedsReauth,
    BackingOff,
    Offline,
    /// The account's sync loop crashed twice in a row, and the engine gave
    /// up on it until the app starts again.
    Stopped,
    /// Starting the account gave up on a keyring read that did not
    /// answer, and tries again later. The provider is not at fault.
    WaitingForKeyring,
    /// A Gmail account on the IMAP route that downloaded as much as Gmail
    /// allows in a day. It tries again later.
    DownloadLimit,
    /// A server showed a certificate the system does not trust. The
    /// account waits for the person to review it.
    NeedsCertificate,
}

impl AccountState {
    pub const ALL: [AccountState; 9] = [
        AccountState::Ok,
        AccountState::Bootstrapping,
        AccountState::NeedsReauth,
        AccountState::BackingOff,
        AccountState::Offline,
        AccountState::Stopped,
        AccountState::WaitingForKeyring,
        AccountState::DownloadLimit,
        AccountState::NeedsCertificate,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            AccountState::Ok => "ok",
            AccountState::Bootstrapping => "bootstrapping",
            AccountState::NeedsReauth => "needs_reauth",
            AccountState::BackingOff => "backing_off",
            AccountState::Offline => "offline",
            AccountState::Stopped => "stopped",
            AccountState::WaitingForKeyring => "waiting_for_keyring",
            AccountState::DownloadLimit => "download_limit",
            AccountState::NeedsCertificate => "needs_certificate",
        }
    }
}

impl FromStr for AccountState {
    type Err = UnknownVariant;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        AccountState::ALL
            .into_iter()
            .find(|state| state.as_str() == s)
            .ok_or_else(|| UnknownVariant(s.to_string()))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    pub id: AccountId,
    pub email: String,
    pub state: AccountState,
    /// Who serves the account's mail. An account saved before providers
    /// existed was a Gmail account.
    #[serde(default)]
    pub provider: Provider,
    /// Who runs the account's server as the person knows them, such as
    /// "Fastmail". Only an IMAP, Microsoft or POP3 account has one; a Gmail account's name
    /// comes from its provider.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_name: Option<String>,
    /// A Google account added for its calendar and contacts beside a mail
    /// account at the same address. It never reads or sends mail, so every
    /// mail path leaves it out and a lookup by address finds the other one.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mail_off: bool,
}

impl Account {
    /// Whether the account reads and sends mail: its provider carries mail
    /// and the person did not add it for its calendar alone.
    pub fn serves_mail(&self) -> bool {
        self.provider.serves_mail() && !self.mail_off
    }

    /// Whether mail can go out from the account.
    pub fn sends_mail(&self) -> bool {
        self.serves_mail() && self.provider.sends_mail()
    }

    /// What a setting kept for this account is filed under: its address.
    /// The place for imported mail shows its name there, in the person's
    /// language, so it has a fixed key of its own.
    pub fn key(&self) -> &str {
        match self.provider {
            Provider::Local => PLACE_ADDRESS,
            _ => &self.email,
        }
    }

    /// Who serves the account's mail, in the words the window and the
    /// assistant use: "Gmail", or the provider an IMAP account was added
    /// under. A brand, so it is not translated.
    pub fn provider_name(&self) -> &str {
        self.provider_name
            .as_deref()
            .unwrap_or(self.provider.name())
    }
}

/// The accounts with mail, in the order given: what every mail path
/// reads, from the mail sidebar and the From list to the assistant's mail
/// tools and the command line. A calendar account has none
/// ([`Provider::serves_mail`]); the calendar is built from every account.
pub fn mail_accounts(accounts: &[Account]) -> Vec<Account> {
    accounts
        .iter()
        .filter(|account| account.serves_mail())
        .cloned()
        .collect()
}

/// The accounts mail can go out from: From, the default account and what
/// writes or sends mail read these.
pub fn sending_accounts(accounts: &[Account]) -> Vec<Account> {
    accounts
        .iter()
        .filter(|account| account.sends_mail())
        .cloned()
        .collect()
}

/// `accounts` without the place for imported mail, which has no calendar,
/// contacts, tasks or settings to show.
pub fn without_place(accounts: &[Account]) -> Vec<Account> {
    accounts
        .iter()
        .filter(|account| account.provider != Provider::Local)
        .cloned()
        .collect()
}

/// Whether the message with this store id was imported, so nothing it says
/// about itself is acted on: no unsubscribe, no invitation to answer.
pub fn is_imported(message_id: &str) -> bool {
    message_id.starts_with(IMPORTED_PREFIX)
}

/// The address column of the one [`Provider::Local`] row. It has no `@`,
/// so no account can collide with it.
pub const PLACE_ADDRESS: &str = "local";

/// What an imported message's store id starts with.
pub const IMPORTED_PREFIX: &str = "import/";

/// The file that marks a folder as an export of imported mail.
pub const EXPORT_MARKER: &str = ".penguin-mail-export";

/// The accounts the person signed in to: every one but the holder of the
/// calendars subscribed to by link ([`Provider::Feeds`]) and the imported
/// mail ([`Provider::Local`]). Preferences, the
/// account pickers and the assistant list these.
pub fn signed_in_accounts(accounts: &[Account]) -> Vec<Account> {
    accounts
        .iter()
        .filter(|account| account.provider.is_account())
        .cloned()
        .collect()
}

/// Which Google client issued an account's Google token. A refresh token
/// only works with the client that issued it, so an account keeps the one
/// it signed in through until it signs in again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SignInClient {
    /// A client the person made in their own Google Cloud project.
    Own,
    /// The project's client, compiled into the build.
    BuiltIn,
}

impl SignInClient {
    pub fn as_str(self) -> &'static str {
        match self {
            SignInClient::Own => "own",
            SignInClient::BuiltIn => "built_in",
        }
    }
}

impl FromStr for SignInClient {
    type Err = UnknownVariant;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "own" => Ok(SignInClient::Own),
            "built_in" => Ok(SignInClient::BuiltIn),
            other => Err(UnknownVariant(other.to_string())),
        }
    }
}

/// The ways a Gmail account signs in: where its mail comes from, how that
/// mail signs in, and which client issued the Google token its calendar,
/// contacts and Drive refresh through. The store reads and writes it as
/// one value, so the route, the client and the Online Accounts link cannot
/// disagree.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum GmailSignIn {
    /// The Gmail API through the client built into Penguin Mail, as every
    /// Gmail account signed in before routes existed. It signs in again
    /// through the person's own Google project.
    BuiltInApi,
    /// The Gmail API through the person's own Google project.
    OwnProject,
    /// Gmail's IMAP and SMTP with an app password. `google` issued the
    /// token the calendar, contacts and Drive refresh through.
    AppPassword { google: SignInClient },
    /// Gmail's IMAP and SMTP with the token the desktop's Online Accounts
    /// hands out for `goa_id`, which carries the calendar and contacts too.
    /// A token of the built-in client takes those over once the person
    /// connects one, and adds Drive.
    OnlineAccounts { goa_id: String },
}

impl GmailSignIn {
    /// Where the account's mail comes from.
    pub fn route(&self) -> MailRoute {
        match self {
            GmailSignIn::BuiltInApi | GmailSignIn::OwnProject => MailRoute::GmailApi,
            GmailSignIn::AppPassword { .. } | GmailSignIn::OnlineAccounts { .. } => MailRoute::Imap,
        }
    }

    /// The client the account's Google token refreshes through.
    pub fn client(&self) -> SignInClient {
        match self {
            GmailSignIn::OwnProject => SignInClient::Own,
            GmailSignIn::AppPassword { google } => *google,
            GmailSignIn::BuiltInApi | GmailSignIn::OnlineAccounts { .. } => SignInClient::BuiltIn,
        }
    }

    /// The Online Accounts account the mail reads through, if it does.
    pub fn goa_id(&self) -> Option<&str> {
        match self {
            GmailSignIn::OnlineAccounts { goa_id } => Some(goa_id),
            _ => None,
        }
    }

    pub fn on_online_accounts(&self) -> bool {
        matches!(self, GmailSignIn::OnlineAccounts { .. })
    }

    /// The sign-in after a browser sign-in through `client` brought the
    /// account a Google token. The mail route stays, and an account on
    /// Online Accounts leaves it.
    pub fn with_google_token(&self, client: SignInClient) -> GmailSignIn {
        match (self.route(), client) {
            (MailRoute::GmailApi, SignInClient::Own) => GmailSignIn::OwnProject,
            (MailRoute::GmailApi, SignInClient::BuiltIn) => GmailSignIn::BuiltInApi,
            (MailRoute::Imap, google) => GmailSignIn::AppPassword { google },
        }
    }

    /// The mail signs in with an app password the keyring keeps beside a
    /// servers row.
    pub fn on_app_password(&self) -> bool {
        matches!(self, GmailSignIn::AppPassword { .. })
    }
}

/// Where a Gmail account's mail comes from. The account stays a Gmail
/// account either way; [`SignInClient`] still names who issued its token,
/// and [`GmailSignIn`] says both together.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MailRoute {
    /// The Gmail API, as every Gmail account read before routes existed.
    #[default]
    GmailApi,
    /// Gmail's IMAP and SMTP servers.
    Imap,
}

impl MailRoute {
    pub fn as_str(self) -> &'static str {
        match self {
            MailRoute::GmailApi => "gmail_api",
            MailRoute::Imap => "imap",
        }
    }
}

impl FromStr for MailRoute {
    type Err = UnknownVariant;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "gmail_api" => Ok(MailRoute::GmailApi),
            "imap" => Ok(MailRoute::Imap),
            other => Err(UnknownVariant(other.to_string())),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LabelKind {
    System,
    User,
    /// A server folder that holds only other folders.
    Group,
    /// A mark a folder server keeps beside the one folder a message sits
    /// in: an Outlook category. A message carries any number of them, and
    /// moving it to another folder keeps them.
    Tag,
}

impl LabelKind {
    pub fn as_str(self) -> &'static str {
        match self {
            LabelKind::System => "system",
            LabelKind::User => "user",
            LabelKind::Group => "group",
            LabelKind::Tag => "tag",
        }
    }
}

impl FromStr for LabelKind {
    type Err = UnknownVariant;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "system" => Ok(LabelKind::System),
            "user" => Ok(LabelKind::User),
            "group" => Ok(LabelKind::Group),
            "tag" => Ok(LabelKind::Tag),
            other => Err(UnknownVariant(other.to_string())),
        }
    }
}

/// Apple Mail's flag colours. Gmail keeps only whether mail is starred, so
/// the colour lives on this computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FlagColor {
    Red,
    Orange,
    Yellow,
    Green,
    Blue,
    Purple,
    Gray,
}

impl FlagColor {
    pub const ALL: [FlagColor; 7] = [
        FlagColor::Red,
        FlagColor::Orange,
        FlagColor::Yellow,
        FlagColor::Green,
        FlagColor::Blue,
        FlagColor::Purple,
        FlagColor::Gray,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            FlagColor::Red => "red",
            FlagColor::Orange => "orange",
            FlagColor::Yellow => "yellow",
            FlagColor::Green => "green",
            FlagColor::Blue => "blue",
            FlagColor::Purple => "purple",
            FlagColor::Gray => "gray",
        }
    }

    /// The colour's name, as a menu or a sidebar row shows it.
    pub fn name(self) -> String {
        match self {
            FlagColor::Red => gettext("Red"),
            FlagColor::Orange => gettext("Orange"),
            FlagColor::Yellow => gettext("Yellow"),
            FlagColor::Green => gettext("Green"),
            FlagColor::Blue => gettext("Blue"),
            FlagColor::Purple => gettext("Purple"),
            FlagColor::Gray => gettext("Gray"),
        }
    }
}

impl FromStr for FlagColor {
    type Err = UnknownVariant;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        FlagColor::ALL
            .into_iter()
            .find(|c| c.as_str() == s)
            .ok_or_else(|| UnknownVariant(s.to_string()))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Label {
    /// The server mailbox role, independent of its name or id.
    #[serde(default)]
    pub role: Option<Role>,
    pub account_id: AccountId,
    pub id: String,
    pub name: String,
    pub kind: LabelKind,
    /// Gmail's background colour for the label, as `#rrggbb`.
    #[serde(default)]
    pub color: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Address {
    pub name: Option<String>,
    pub email: String,
}

impl Address {
    /// The display name when there is one, otherwise the address.
    pub fn display(&self) -> &str {
        self.name.as_deref().unwrap_or(&self.email)
    }
}

/// What the list views need about one message. Bodies live in [`MessageBody`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageMeta {
    pub account_id: AccountId,
    pub id: String,
    pub thread_id: String,
    pub rfc822_msgid: Option<String>,
    pub from: Option<Address>,
    pub to: Vec<Address>,
    pub cc: Vec<Address>,
    pub subject: String,
    pub date: EpochMillis,
    pub snippet: String,
    pub size: i64,
    pub has_attachments: bool,
    /// The server mailboxes the message sits in, its keywords and its
    /// categories.
    #[serde(default)]
    pub held: Memberships,
    /// The roles of the mailboxes in `held`, for the questions below. The
    /// store fills them when it reads a message and ignores them when it
    /// writes one; a mailbox's role comes from the server's listing.
    #[serde(default)]
    pub roles: Vec<Role>,
    /// The `List-Unsubscribe` header as it arrived, angle brackets and
    /// all. Every metadata fetch asks for it, so the newsletters list
    /// answers without fetching a single body.
    #[serde(default)]
    pub list_unsubscribe: Option<String>,
    /// The sender promised RFC 8058 one-click through
    /// `List-Unsubscribe-Post`.
    #[serde(default)]
    pub one_click: bool,
}

impl MessageMeta {
    /// The message lacks `$seen`.
    pub fn is_unread(&self) -> bool {
        !self.has_keyword(keyword::SEEN)
    }

    pub fn is_flagged(&self) -> bool {
        self.has_keyword(keyword::FLAGGED)
    }

    pub fn is_draft(&self) -> bool {
        self.has_keyword(keyword::DRAFT)
    }

    pub fn is_muted(&self) -> bool {
        self.has_keyword(keyword::MUTED)
    }

    /// The message sits in its account's mailbox with `role`.
    pub fn in_role(&self, role: Role) -> bool {
        self.roles.contains(&role)
    }

    /// The message sits in the server mailbox `id`.
    pub fn in_mailbox(&self, id: &str) -> bool {
        self.held.mailboxes.iter().any(|m| m == id)
    }

    /// The message is among the mail `set` names.
    pub fn in_set(&self, set: &MailSet) -> bool {
        match set {
            MailSet::Role(role) => self.in_role(*role),
            MailSet::Mailbox(id) => self.in_mailbox(id),
            MailSet::Keyword(k) => self.has_keyword(k),
            MailSet::Unseen => self.is_unread(),
            MailSet::Category(c) => self.held.categories.iter().any(|h| h == c),
        }
    }

    /// The inbox category the message is sorted into. `None` for Primary,
    /// the default a caller has no reason to name.
    pub fn category(&self) -> Option<Category> {
        [Category::Updates, Category::Promotions, Category::Social]
            .into_iter()
            .find(|category| {
                let (any, _) = category.categories();
                any.iter()
                    .any(|id| self.in_set(&MailSet::Category((*id).into())))
            })
    }

    fn has_keyword(&self, k: &str) -> bool {
        self.held.keywords.iter().any(|h| h == k)
    }
}

/// One row of a thread list, aggregated from the thread's local messages.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadSummary {
    pub account_id: AccountId,
    /// The thread id. A single-message row still names its thread.
    pub id: String,
    /// Set when the row stands for one message rather than a whole thread,
    /// as it does with conversation grouping turned off.
    pub message_id: Option<String>,
    /// The message whose sender and preview this row shows. Search and
    /// folder rows may show a match older than the conversation's latest.
    /// This does not narrow actions on a grouped conversation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview_message_id: Option<String>,
    pub last_message_at: EpochMillis,
    /// Subject of the earliest local message, so replies don't show "Re:".
    pub subject: String,
    /// Snippet of the newest message.
    pub snippet: String,
    /// Display name of the newest message's sender.
    pub from: String,
    pub message_count: i64,
    pub unread: bool,
    pub starred: bool,
    pub has_attachments: bool,
    /// The thread carries Gmail's mute label, so replies skip the inbox.
    #[serde(default)]
    pub muted: bool,
    /// The server ids of the mailboxes the row's mail sits in, with no
    /// names, to keep a row small. An empty string among them says some of
    /// that mail is outside the Inbox, Sent, Drafts, Junk and Trash, which
    /// is what Gmail's Archive lists. Empty altogether when the store does
    /// not hold the mail.
    #[serde(default, skip_serializing_if = "<[String]>::is_empty")]
    pub mailboxes: Box<[String]>,
    /// The flag colour chosen here for a starred row, if one was.
    #[serde(default)]
    pub flag_color: Option<FlagColor>,
    /// Address of the newest message's sender, for marking VIPs.
    #[serde(default)]
    pub from_email: String,
    /// A message of the thread carried an invitation that is still on.
    /// The store learns it when the message is opened, since the list's
    /// metadata does not say whether a message has a calendar part.
    #[serde(default)]
    pub invitation: bool,
    /// The newest booking of the thread, as a list row shows it. Boxed, so
    /// a row with none pays one pointer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub booking: Option<Box<booking::Brief>>,
    /// The wrapper the thread's newest message arrived in,
    /// as the store learned it when that message's body was first read. A
    /// message nobody has opened has none yet, since the list's metadata
    /// does not say how a message is wrapped. The wrapper is not checked.
    #[serde(default)]
    pub protection: Option<Protection>,
    /// What the receiving server's headers said about that message's
    /// transport and sender, as learned with the wrapper. Those are the
    /// server's word; the message itself proves none of it.
    #[serde(default)]
    pub security: Option<security::Security>,
    /// A Send Later row: its preview says when it goes, so the row shows
    /// no date of its own.
    #[serde(default)]
    pub scheduled: bool,
    /// A Send Later row whose message the server holds and sends at its
    /// hour, whether or not this app is running.
    #[serde(default)]
    pub held: bool,
    /// For a row named after who its message goes to ("To Theo Brandt"
    /// in Outbox, Send Later and Follow Up), the first recipient, whose
    /// face, colour and VIP star the row shows. Boxed, so the other rows
    /// pay one pointer for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recipient: Option<Box<Address>>,
}

/// Quick conditions applied together to the rows of the current mailbox.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ListFilter {
    pub unread: bool,
    pub flagged: bool,
    pub attachments: bool,
}

impl ListFilter {
    pub fn active(self) -> bool {
        self.unread || self.flagged || self.attachments
    }

    pub fn matches(self, row: &ThreadSummary) -> bool {
        (!self.unread || row.unread)
            && (!self.flagged || row.starred)
            && (!self.attachments || row.has_attachments)
    }
}

/// What a mailbox list sorts on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SortBy {
    /// The newest message, sent or received.
    #[default]
    Date,
    /// The newest message received, so a reply of one's own leaves the
    /// conversation where it was.
    Received,
    From,
    Subject,
}

impl SortBy {
    /// Whether the order is by a date rather than a text.
    pub fn dated(self) -> bool {
        matches!(self, SortBy::Date | SortBy::Received)
    }
}

/// How a stored mailbox is ordered. `reversed` puts the other end first:
/// oldest instead of newest, or Z to A instead of A to Z. Keeping the
/// flag, not a direction, means changing the field keeps the choice
/// "first option" or "second option" under Order.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ListSort {
    pub by: SortBy,
    pub reversed: bool,
}

impl ListSort {
    /// Newest first, the order every list had before sorting existed.
    pub fn is_default(self) -> bool {
        self == ListSort::default()
    }

    /// Whether the first row has the largest key: newest first, or Z to A.
    pub fn descending(self) -> bool {
        self.by.dated() != self.reversed
    }

    /// Whether ties on the key go by ascending account and id. Reversing
    /// the list reverses its ties too, so the store can read the date
    /// index backwards and compare the text orders as one row value.
    pub fn ids_ascending(self) -> bool {
        !self.reversed
    }

    /// The row's sort key for the text orders: the text in lowercase,
    /// compared as UTF-8 bytes. "Ana" and "ana" tie, but an accented
    /// letter sorts after "z": "élia" comes after "zed".
    pub fn text(self, row: &ThreadSummary) -> String {
        match self.by {
            SortBy::Date | SortBy::Received => String::new(),
            SortBy::From => row.from.to_lowercase(),
            SortBy::Subject => row.subject.to_lowercase(),
        }
    }

    /// Where `a` sits against `b` in a list in this order, ties broken
    /// as the store breaks them.
    pub fn cmp(self, a: &ThreadSummary, b: &ThreadSummary) -> std::cmp::Ordering {
        let id = |row: &ThreadSummary| row.message_id.clone().unwrap_or_else(|| row.id.clone());
        let key = match self.by {
            // The store dates a row by the message its order goes by.
            SortBy::Date | SortBy::Received => a.last_message_at.cmp(&b.last_message_at),
            _ => self.text(a).cmp(&self.text(b)),
        };
        let key = if self.descending() {
            key.reverse()
        } else {
            key
        };
        let ids = a
            .account_id
            .cmp(&b.account_id)
            .then_with(|| id(a).cmp(&id(b)));
        key.then(if self.ids_ascending() {
            ids
        } else {
            ids.reverse()
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attachment {
    pub part_id: String,
    pub filename: String,
    pub mime_type: String,
    pub size: i64,
    /// Gmail's handle for downloading the content with `messages.attachments.get`.
    pub attachment_id: Option<String>,
    /// `Content-ID` without angle brackets, for resolving `cid:` URLs.
    pub content_id: Option<String>,
}

/// What a message's headers say about where it came from, beyond the From
/// line the sender wrote. `mailrs_mime::provenance` reads it; the details
/// panel under a message shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Provenance {
    /// Delivery addresses from transport headers, newest hop first within
    /// each header kind. None means an older cache has not read them yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivered_to: Option<Vec<String>>,
    /// The addresses of the `Reply-To` header, which a reply goes to in
    /// place of the sender. `None` means an older cache has not read it
    /// yet; `Some` with nothing in it means the header named no address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<Vec<Address>>,
    /// The domain that handed the message over, from the envelope sender
    /// or from SPF.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mailed_by: Option<String>,
    /// The domain whose DKIM key signed it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signed_by: Option<String>,
    /// Whether the last hop to the mail server used TLS. None when the
    /// message says nothing either way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encrypted: Option<bool>,
    /// What the receiving provider's own `Authentication-Results` header
    /// said. `None` means a cache from before this was read; `Some` with
    /// nothing in it means the message had no such header.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authentication: Option<Authentication>,
    /// The newest `Received` lines, topmost first. Read when a body is
    /// fetched and judged against the account's server then; not stored
    /// with the body.
    #[serde(skip)]
    pub hops: Vec<Hop>,
    /// Whether the message came through a mailing list, and whether a
    /// server or a person forwarded it on. `None` from a cache that
    /// predates reading them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub list: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forwarded: Option<bool>,
}

/// One `Received` line: the server that wrote it and whether it says the
/// hop used TLS. `None` when its protocol says nothing either way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hop {
    pub by: String,
    pub tls: Option<bool>,
}

/// The part of `Authentication-Results` that says who signed a message:
/// the server that wrote the header and the domains whose DKIM passed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Authentication {
    pub server: Option<String>,
    pub dkim: Vec<String>,
    /// A `dkim=fail` clause, and no pass, was in the header.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dkim_failed: bool,
    /// What the header says of SPF and DMARC: `Some(true)` for a pass,
    /// `Some(false)` for a fail or softfail, `None` for anything else.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spf: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dmarc: Option<bool>,
}

impl Provenance {
    pub fn delivery_addresses(&self) -> &[String] {
        self.delivered_to.as_deref().unwrap_or_default()
    }

    /// Whether the outer headers a cache may predate, the delivery
    /// addresses and `Reply-To`, were read.
    pub fn outer_headers_read(&self) -> bool {
        self.delivered_to.is_some() && self.reply_to.is_some()
    }

    /// Whether a cached body should be asked for again, whole. A body kept
    /// before lists were noted is, when the sender check failed, since list
    /// mail fails it often and is not warned about.
    pub fn wants_refresh(&self) -> bool {
        let failed = self
            .authentication
            .as_ref()
            .is_some_and(|auth| auth.dmarc == Some(false));
        !self.outer_headers_read() || self.list.is_none() && failed
    }

    /// Takes those headers from `fresh`, which read them from the whole
    /// message, and keeps the rest.
    pub fn take_outer_headers(&mut self, fresh: &Provenance) {
        self.delivered_to.clone_from(&fresh.delivered_to);
        self.reply_to.clone_from(&fresh.reply_to);
        self.list = fresh.list;
        self.forwarded = fresh.forwarded;
    }

    /// Whether there is no provenance or delivery-header cache state to store.
    pub fn is_empty(&self) -> bool {
        self.mailed_by.is_none()
            && self.signed_by.is_none()
            && self.encrypted.is_none()
            && self.delivered_to.is_none()
            && self.reply_to.is_none()
            && self.authentication.is_none()
            && self.list.is_none()
            && self.forwarded.is_none()
    }
}

/// A read receipt that arrived (RFC 8098): who it came from, and whether
/// their mail program showed the message or got rid of it unread.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadReport {
    pub by: String,
    pub displayed: bool,
    /// The `Original-Message-ID` the report answers, without its angle
    /// brackets: the message of the person's it says was read.
    #[serde(default)]
    pub original: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageBody {
    pub html: Option<String>,
    pub text: Option<String>,
    pub attachments: Vec<Attachment>,
    /// The `List-Unsubscribe` header: `<mailto:…>` and `<https:…>` links.
    #[serde(default)]
    pub list_unsubscribe: Option<String>,
    /// `List-Unsubscribe-Post: List-Unsubscribe=One-Click` was present, so
    /// a single POST to the https link unsubscribes (RFC 8058).
    #[serde(default)]
    pub one_click_unsubscribe: bool,
    /// The `text/calendar` part as it arrived, when the message carries
    /// one. `mailrs_domain::invitation::read` turns it into an event.
    #[serde(default)]
    pub calendar: Option<String>,
    /// Who really sent it, read off the headers.
    #[serde(default)]
    pub provenance: Provenance,
    /// The wrapper the message arrived in, when it arrived in one, and
    /// which standard wrote it. The parts themselves are not here: a
    /// signature covers the bytes as they were sent, and these ones have
    /// been through Gmail's decoding, so whoever checks a signature fetches
    /// the raw message instead.
    #[serde(default)]
    pub protection: Option<Protection>,
    /// The address `Disposition-Notification-To` names: the sender asked
    /// for a read receipt there.
    #[serde(default)]
    pub receipt_to: Option<String>,
    /// The receipt this message is, when it is one.
    #[serde(default)]
    pub read_report: Option<ReadReport>,
}

impl MessageBody {
    /// The places in `attachments` of the files a forward or a reopened
    /// draft sends on. A file inside an attached message (its part path
    /// starts with that message's and a dot) travels in the message's own
    /// file, so listing it again would send it twice.
    pub fn files_to_carry(&self) -> Vec<usize> {
        let messages: Vec<&str> = self
            .attachments
            .iter()
            .filter(|a| a.mime_type == "message/rfc822")
            .map(|a| a.part_id.as_str())
            .collect();
        (0..self.attachments.len())
            .filter(|&i| {
                let part = self.attachments[i].part_id.as_str();
                !messages.iter().any(|m| {
                    part.strip_prefix(m)
                        .is_some_and(|rest| rest.starts_with('.'))
                })
            })
            .collect()
    }
}

/// What a message arrived wrapped in: a signature beside the message, or
/// the message inside ciphertext, under OpenPGP or under S/MIME. The two
/// standards are read by different engines, so the wrapper names which.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Protection {
    /// `multipart/signed` with `protocol="application/pgp-signature"`.
    Signed,
    /// `multipart/encrypted` with `protocol="application/pgp-encrypted"`.
    Encrypted,
    /// `multipart/signed` with `protocol="application/pkcs7-signature"`.
    SmimeSigned,
    /// `application/pkcs7-mime` with `smime-type=signed-data`: the message
    /// inside the signature rather than beside it, which is what Outlook
    /// sends unless somebody told it not to.
    SmimeOpaque,
    /// `application/pkcs7-mime` with `smime-type=enveloped-data`.
    SmimeEnveloped,
}

impl Protection {
    pub const ALL: [Protection; 5] = [
        Protection::Signed,
        Protection::Encrypted,
        Protection::SmimeSigned,
        Protection::SmimeOpaque,
        Protection::SmimeEnveloped,
    ];

    /// The stored form.
    pub fn as_str(self) -> &'static str {
        match self {
            Protection::Signed => "signed",
            Protection::Encrypted => "encrypted",
            Protection::SmimeSigned => "smime-signed",
            Protection::SmimeOpaque => "smime-opaque",
            Protection::SmimeEnveloped => "smime-enveloped",
        }
    }

    /// Whether S/MIME wrote this wrapper, which says which engine opens it.
    pub fn is_smime(self) -> bool {
        matches!(
            self,
            Protection::SmimeSigned | Protection::SmimeOpaque | Protection::SmimeEnveloped
        )
    }
}

impl FromStr for Protection {
    type Err = UnknownVariant;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Protection::ALL
            .into_iter()
            .find(|protection| protection.as_str() == s)
            .ok_or_else(|| UnknownVariant(s.to_string()))
    }
}

/// A server rule: mail matching `criteria` gets `action`. `mailrs_gmail`
/// carries this to and from Gmail's own shape.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Filter {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default)]
    pub criteria: FilterCriteria,
    #[serde(default)]
    pub action: FilterAction,
    /// The server holds a rule this shape cannot say, such as an Outlook
    /// rule with an exception or an action Penguin Mail has no word for.
    /// The Rules dialog lists it and never rewrites or deletes it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub read_only: bool,
    /// The rule is kept but does not run. A switch to JMAP turns off a
    /// local rule that names a mailbox the server lacks, and deleting a
    /// folder turns off the Sieve rules that file into it; saving the rule
    /// again from the Rules dialog turns it back on.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub off: bool,
    /// Rules after this one leave a message it matched alone. Only
    /// Outlook's "stop processing more rules" says so; no other kind of
    /// rule stops the ones after it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stop_processing: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FilterCriteria {
    /// A sender's domain, matched on its label boundary rather than as text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sender_domain: Option<SenderDomain>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
    /// Words the mail must contain, in Gmail search syntax.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub query: Option<String>,
    /// Words the mail must not contain.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub negated_query: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub has_attachment: bool,
    /// Leave chat messages out of the match, as Gmail's own filter editor
    /// can.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub exclude_chats: bool,
    /// A message size in bytes that `size_comparison` compares against.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    /// Gmail's word for how `size` compares: `larger` or `smaller`. Kept
    /// as Gmail sends it, since the app only carries it over on an edit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_comparison: Option<String>,
}

/// A sender domain and whether its child domains also match.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SenderDomain {
    pub domain: String,
    pub include_subdomains: bool,
}

impl SenderDomain {
    pub fn parse(domain: &str, include_subdomains: bool) -> Option<Self> {
        let domain = domain.trim().to_ascii_lowercase();
        let valid = !domain.is_empty()
            && domain.len() <= 253
            && domain.split('.').all(|label| {
                !label.is_empty()
                    && label.len() <= 63
                    && !label.starts_with('-')
                    && !label.ends_with('-')
                    && label
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || c == b'-')
            });
        valid.then_some(Self {
            domain,
            include_subdomains,
        })
    }

    pub fn matches(&self, email: &str) -> bool {
        let Some(wanted) = Self::parse(&self.domain, self.include_subdomains) else {
            return false;
        };
        let Some((_, domain)) = email.rsplit_once('@') else {
            return false;
        };
        let domain = domain.to_ascii_lowercase();
        domain == wanted.domain
            || (wanted.include_subdomains && domain.ends_with(&format!(".{}", wanted.domain)))
    }
}

/// What a rule does to the mail it matches, in mail sets: the sets it
/// adds the mail to and the ones it takes the mail out of. Taking mail
/// out of the inbox role skips the inbox; out of `MailSet::Unseen` marks
/// it read; out of the junk role keeps it out of Spam.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilterAction {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub add: Vec<MailSet>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remove: Vec<MailSet>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forward: Option<String>,
}

impl Filter {
    /// A filter that sends mail from `email` straight to the Trash.
    pub fn block(email: &str) -> Filter {
        Filter {
            id: None,
            criteria: FilterCriteria {
                from: Some(email.to_string()),
                ..FilterCriteria::default()
            },
            action: FilterAction {
                add: vec![MailSet::Role(Role::Trash)],
                remove: vec![MailSet::Role(Role::Inbox)],
                forward: None,
            },
            read_only: false,
            off: false,
            stop_processing: false,
        }
    }
}

/// Gmail's automatic reply ("vacation responder") for one account.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Vacation {
    pub enabled: bool,
    pub subject: String,
    /// Plain text. Gmail gets an HTML copy with the same lines.
    pub body: String,
    /// Reply only to people in the account's contacts.
    pub contacts_only: bool,
    /// Reply only to people in the account's Workspace domain.
    pub domain_only: bool,
    pub start: Option<EpochMillis>,
    pub end: Option<EpochMillis>,
}

#[cfg(test)]
pub(crate) mod tests {
    use crate::MailRoute;

    #[test]
    fn mail_routes_round_trip_through_their_names() {
        for route in [MailRoute::GmailApi, MailRoute::Imap] {
            assert_eq!(route.as_str().parse::<MailRoute>(), Ok(route));
        }
        assert_eq!(MailRoute::default(), MailRoute::GmailApi);
        assert!("pigeon".parse::<MailRoute>().is_err());
    }

    #[test]
    fn sign_in_clients_round_trip_through_their_names() {
        use crate::SignInClient;
        for client in [SignInClient::Own, SignInClient::BuiltIn] {
            assert_eq!(client.as_str().parse::<SignInClient>(), Ok(client));
        }
        assert!("goa".parse::<SignInClient>().is_err());
    }

    #[test]
    fn an_online_accounts_sign_in_refreshes_its_google_token_through_the_built_in_client() {
        use crate::{GmailSignIn, SignInClient};
        let goa = GmailSignIn::OnlineAccounts {
            goa_id: "account_1_0".into(),
        };
        assert_eq!(
            (goa.route(), goa.client(), goa.goa_id()),
            (MailRoute::Imap, SignInClient::BuiltIn, Some("account_1_0"))
        );
    }

    #[test]
    fn a_read_only_rule_says_so_in_json_and_an_ordinary_one_says_nothing() {
        let plain = crate::Filter::block("pest@example.com");
        assert!(!serde_json::to_string(&plain).unwrap().contains("readOnly"));
        let held = crate::Filter {
            read_only: true,
            ..plain
        };
        let text = serde_json::to_string(&held).unwrap();
        assert!(text.contains("\"readOnly\":true"));
        let back: crate::Filter = serde_json::from_str(&text).unwrap();
        assert!(back.read_only);
    }

    use crate::mailbox::keyword::{FLAGGED, MUTED, SEEN};
    use crate::{Category, MailSet, Memberships, MessageMeta, Role, category};

    /// A message in account 1 in `mailboxes`, which have `roles`, and
    /// carrying `keywords`.
    pub(crate) fn message(
        id: &str,
        mailboxes: &[&str],
        roles: &[Role],
        keywords: &[&str],
    ) -> MessageMeta {
        MessageMeta {
            account_id: 1,
            id: id.into(),
            thread_id: "t1".into(),
            rfc822_msgid: None,
            from: None,
            to: vec![],
            cc: vec![],
            subject: String::new(),
            date: 0,
            snippet: String::new(),
            size: 0,
            has_attachments: false,
            held: Memberships {
                mailboxes: owned(mailboxes),
                keywords: owned(keywords),
                categories: vec![],
            },
            roles: roles.to_vec(),
            list_unsubscribe: None,
            one_click: false,
        }
    }

    fn owned(items: &[&str]) -> Vec<String> {
        items.iter().map(|i| i.to_string()).collect()
    }

    /// A read message in the inbox, sorted into `category`.
    fn in_category(id: &str, category: &str) -> MessageMeta {
        let mut m = message(id, &["INBOX"], &[Role::Inbox], &[SEEN]);
        m.held.categories = vec![category.into()];
        m
    }

    #[test]
    fn a_message_answers_for_its_roles_and_keywords() {
        let m = message(
            "m1",
            &["INBOX", "Label_2"],
            &[Role::Inbox],
            &[FLAGGED, MUTED],
        );
        assert!(m.is_unread() && m.is_flagged() && m.is_muted());
        assert!(m.in_role(Role::Inbox));
        assert!(!m.in_role(Role::Sent));
        assert!(m.in_mailbox("Label_2"));
        assert!(!m.in_mailbox("Label_3"));
        let read = message("m2", &["SENT"], &[Role::Sent], &[SEEN]);
        assert!(!read.is_unread() && !read.is_flagged() && !read.is_muted());
        assert!(read.in_role(Role::Sent));
    }

    #[test]
    fn a_message_is_in_each_set_it_holds() {
        let mut m = message("m1", &["INBOX", "Label_2"], &[Role::Inbox], &[FLAGGED]);
        m.held.categories = vec![category::SOCIAL.into()];
        assert!(m.in_set(&MailSet::Role(Role::Inbox)));
        assert!(!m.in_set(&MailSet::Role(Role::Trash)));
        assert!(m.in_set(&MailSet::Mailbox("Label_2".into())));
        assert!(m.in_set(&MailSet::flagged()));
        assert!(!m.in_set(&MailSet::muted()));
        assert!(m.in_set(&MailSet::Unseen));
        assert!(m.in_set(&MailSet::Category(category::SOCIAL.into())));
        assert!(!m.in_set(&MailSet::Category(category::UPDATES.into())));
    }

    #[test]
    fn a_message_names_its_category() {
        let primary = in_category("m1", category::PERSONAL);
        assert_eq!(
            primary.category(),
            None,
            "Primary carries no category worth naming"
        );
        let social = in_category("m2", category::SOCIAL);
        assert_eq!(social.category(), Some(Category::Social));
        let forums = in_category("m3", category::FORUMS);
        assert_eq!(
            forums.category(),
            Some(Category::Social),
            "Forums reads as Social"
        );
    }

    #[test]
    fn an_account_names_who_serves_it() {
        let gmail = crate::Account {
            mail_off: false,
            id: 1,
            email: "me@gmail.com".into(),
            state: crate::AccountState::Ok,
            provider: crate::Provider::Gmail,
            provider_name: None,
        };
        let fastmail = crate::Account {
            provider: crate::Provider::Imap,
            provider_name: Some("Fastmail".into()),
            ..gmail.clone()
        };
        let unnamed = crate::Account {
            provider: crate::Provider::Imap,
            ..gmail.clone()
        };
        assert_eq!(gmail.provider_name(), "Gmail");
        assert_eq!(fastmail.provider_name(), "Fastmail");
        assert_eq!(unnamed.provider_name(), "IMAP");
    }

    #[test]
    fn mail_accounts_leave_out_a_calendar_account_and_keep_the_order() {
        let account = |id, provider| crate::Account {
            mail_off: false,
            id,
            email: format!("{id}@example.org"),
            state: crate::AccountState::Ok,
            provider,
            provider_name: None,
        };
        let all = [
            account(1, crate::Provider::Imap),
            account(2, crate::Provider::CalDav),
            account(3, crate::Provider::Gmail),
        ];
        let ids = |accounts: Vec<crate::Account>| accounts.iter().map(|a| a.id).collect::<Vec<_>>();
        assert_eq!(ids(crate::mail_accounts(&all)), [1, 3]);
        assert!(crate::mail_accounts(&all[1..2]).is_empty());
    }
}

/// What the sync engine reports to the UI. Views re-query the store in response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChangeEvent {
    AccountStateChanged {
        account_id: AccountId,
        state: AccountState,
    },
    LabelsChanged {
        account_id: AccountId,
    },
    /// The look through older mail found more files or finished more
    /// messages.
    FilesChanged {
        account_id: AccountId,
    },
    /// A local rename or move committed these mailbox IDs and sibling positions.
    LabelsPlaced {
        account_id: AccountId,
        moved: Vec<(String, String)>,
        order: Vec<String>,
    },
    /// Threads whose summary changed or that disappeared. Re-query to find out which.
    ThreadsChanged {
        account_id: AccountId,
        thread_ids: Vec<String>,
    },
    /// Unread mail that arrived in INBOX since the last poll.
    NewMail {
        account_id: AccountId,
        message_ids: Vec<String>,
    },
    WriteFailed {
        account_id: AccountId,
        message: String,
    },
    /// Gmail asked a mail action to slow down and the action is waiting it
    /// out. Says so once per action, so the window can show that the work
    /// is still going instead of looking stuck.
    WaitingOnGmail {
        account_id: AccountId,
        message: String,
    },
    /// The server had no Archive mailbox, so archiving made one, which the
    /// server lists as `name`.
    ArchiveMade {
        account_id: AccountId,
        name: String,
    },
}

#[cfg(test)]
mod refresh_tests {
    use super::*;

    #[test]
    fn a_body_from_before_lists_were_noted_is_asked_for_again_only_if_it_failed() {
        let mut kept = Provenance {
            delivered_to: Some(Vec::new()),
            reply_to: Some(Vec::new()),
            authentication: Some(Authentication {
                dmarc: Some(false),
                ..Default::default()
            }),
            ..Default::default()
        };
        assert!(kept.wants_refresh());
        kept.list = Some(false);
        assert!(!kept.wants_refresh());
        kept.list = None;
        kept.authentication = Some(Authentication::default());
        assert!(!kept.wants_refresh());
        kept.reply_to = None;
        assert!(kept.wants_refresh());
    }
}
