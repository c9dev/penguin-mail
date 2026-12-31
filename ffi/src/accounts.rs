//! The accounts and the mailboxes the sidebar lists, as Swift reads them.
//!
//! The order is the GTK sidebar's: the mailboxes of every account at once
//! first, then each account's own, the accounts in the order the person
//! chose (`Settings::account_rank`). Rows the person hid in the GTK
//! sidebar stay hidden here. What a `MailboxKey` cannot name yet, such as
//! the smart mailboxes and the Outbox, is left out, and so is Muted, whose
//! actions the native window does not offer yet. A server folder that only
//! holds other folders has no row: the GTK sidebar shows it as a heading
//! that lists nothing.

use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;
use std::sync::Arc;

use futures::future::LocalBoxFuture;
use mailrs_client::account_status;
use mailrs_client::core::Core;
use mailrs_client::settings::Settings;
use mailrs_client::sidebar;
use mailrs_domain::{Account, AccountId, Category, Folder, Label, LabelKind};
use mailrs_sync::mailbox::Standard;
use mailrs_sync::{Mailbox, View};

use crate::events::AccountStateKind;
use crate::{FfiError, PenguinMail};

/// An account, as the sidebar heads its mailboxes.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AccountRow {
    pub id: i64,
    pub email: String,
    /// The name the person gave the account, or its address.
    pub name: String,
    /// The account's colour, as `#rrggbb`.
    pub color: String,
    pub state: AccountStateKind,
    /// Why the account is not syncing as it should, in the reader's
    /// words, or nothing while it is.
    pub status: Option<AccountStatus>,
    /// A look found a JMAP session this IMAP account could switch to.
    pub can_switch_to_jmap: bool,
    /// Hide My Email works for it: a server that makes masked addresses,
    /// or rules and labels on the server.
    pub hides_addresses: bool,
    /// A Microsoft 365 sign-in, which can attach shared mailboxes.
    pub takes_shared_mailboxes: bool,
    /// The server keeps rules: Rules is in the account's menu.
    pub has_rules: bool,
    /// The server keeps an automatic reply: Automatic Reply is in the menu.
    pub has_auto_reply: bool,
}

/// What sort of symbol suits an account's status line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum StatusKindData {
    Warning,
    Offline,
    Keyring,
    Downloading,
}

/// The line beside an account's name for its state.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AccountStatus {
    pub kind: StatusKindData,
    pub line: String,
}

impl From<account_status::Status> for AccountStatus {
    fn from(status: account_status::Status) -> AccountStatus {
        AccountStatus {
            kind: match status.kind {
                account_status::StatusKind::Warning => StatusKindData::Warning,
                account_status::StatusKind::Offline => StatusKindData::Offline,
                account_status::StatusKind::Keyring => StatusKindData::Keyring,
                account_status::StatusKind::Downloading => StatusKindData::Downloading,
            },
            line: status.line,
        }
    }
}

/// What a banner's button does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FixKind {
    SignInAgain,
    ReviewCertificate,
}

/// A banner over the mail list: an account that needs the person.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct BannerRow {
    pub account: i64,
    pub title: String,
    pub button: String,
    pub fix: FixKind,
}

/// One of the mailboxes every account has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum StandardBox {
    Inbox,
    Flagged,
    Sent,
    Drafts,
    /// Conversations the person muted.
    Muted,
}

/// Mail a server keeps out of the stored mailboxes, which it lists itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum FolderKind {
    Archive,
    Junk,
    Trash,
    AllMail,
}

/// A mailbox Swift can show: one standard mailbox of every account at
/// once, one of a single account, one of an account's own labels or
/// folders, a server folder of one account or, with no account, of
/// every account at once, or a search of one account or of all.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum MailboxKey {
    Unified {
        standard: StandardBox,
    },
    Standard {
        account: i64,
        standard: StandardBox,
    },
    Label {
        account: i64,
        id: String,
    },
    Folder {
        account: Option<i64>,
        folder: FolderKind,
    },
    /// What a search found, on this computer and on the servers. The list
    /// names one when a search starts; Swift does not make them.
    Search {
        query: String,
        account: Option<i64>,
    },
    /// Every VIP's mail at once.
    Vips,
    /// One VIP's mail.
    Vip {
        email: String,
    },
    /// Mail flagged in one color.
    FlagColor {
        color: crate::listing::FlagColorKind,
    },
    /// Messages waiting to send, or that failed to.
    Outbox,
    /// Messages set to send later.
    Scheduled,
    /// Conversations set aside with Remind Me.
    Reminders,
    /// Conversations waiting on an answer.
    FollowUp,
    /// A smart mailbox, by its id.
    Smart {
        id: String,
    },
}

/// What a sidebar row stands for, for its icon. A standard mailbox's own
/// kind is in its key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum MailboxKind {
    Standard,
    /// Archive, Junk, Trash or All Mail, as its key says.
    Folder,
    /// A label, or a folder the person made.
    Label,
    /// An Outlook category, which a message carries beside its folder.
    Tag,
}

/// One row of the sidebar.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MailboxRow {
    pub key: MailboxKey,
    /// The mailbox's name, in the reader's language.
    pub title: String,
    pub unread: u32,
    pub kind: MailboxKind,
}

impl StandardBox {
    /// The sidebar's standard mailboxes, in its order.
    const ALL: [StandardBox; 4] = [
        StandardBox::Inbox,
        StandardBox::Flagged,
        StandardBox::Sent,
        StandardBox::Drafts,
    ];
}

impl StandardBox {
    /// The standard mailbox `standard` is, when Swift can show it.
    fn of(standard: Standard) -> Option<StandardBox> {
        StandardBox::ALL
            .into_iter()
            .chain([StandardBox::Muted])
            .find(|shown| Standard::from(*shown) == standard)
    }
}

impl From<StandardBox> for Standard {
    fn from(standard: StandardBox) -> Standard {
        match standard {
            StandardBox::Inbox => Standard::Inbox,
            StandardBox::Flagged => Standard::Flagged,
            StandardBox::Sent => Standard::Sent,
            StandardBox::Drafts => Standard::Drafts,
            StandardBox::Muted => Standard::Muted,
        }
    }
}

impl From<Folder> for FolderKind {
    fn from(folder: Folder) -> FolderKind {
        match folder {
            Folder::Archive => FolderKind::Archive,
            Folder::Junk => FolderKind::Junk,
            Folder::Trash => FolderKind::Trash,
            Folder::AllMail => FolderKind::AllMail,
        }
    }
}

impl From<FolderKind> for Folder {
    fn from(folder: FolderKind) -> Folder {
        match folder {
            FolderKind::Archive => Folder::Archive,
            FolderKind::Junk => Folder::Junk,
            FolderKind::Trash => Folder::Trash,
            FolderKind::AllMail => Folder::AllMail,
        }
    }
}

impl MailboxKey {
    /// The mailbox this key names. A label takes its name from `labels`,
    /// the accounts' labels as last read, as the sidebar names it.
    pub(crate) fn mailbox(&self, labels: &[(Account, Vec<Label>)], settings: &Settings) -> Mailbox {
        match self {
            MailboxKey::Vips => Mailbox::Vips {
                emails: settings.vips.keys().cloned().collect(),
                name: mailrs_domain::translate::gettext("VIPs"),
            },
            MailboxKey::Vip { email } => Mailbox::Vips {
                emails: vec![email.clone()],
                name: settings
                    .vips
                    .get(email)
                    .cloned()
                    .unwrap_or_else(|| email.clone()),
            },
            MailboxKey::FlagColor { color } => Mailbox::Flag((*color).into()),
            MailboxKey::Outbox => Mailbox::Outbox,
            MailboxKey::Scheduled => Mailbox::Scheduled,
            MailboxKey::Reminders => Mailbox::Reminders,
            MailboxKey::FollowUp => Mailbox::FollowUp,
            MailboxKey::Smart { id } => settings
                .smart_mailboxes
                .iter()
                .find(|smart| &smart.id == id)
                .map_or_else(
                    || Mailbox::Unified(Standard::Inbox),
                    |smart| Mailbox::Smart(smart.clone()),
                ),
            MailboxKey::Unified { standard } => Mailbox::Unified((*standard).into()),
            MailboxKey::Standard { account, standard } => Mailbox::Standard {
                account_id: *account,
                which: (*standard).into(),
            },
            MailboxKey::Label { account, id } => {
                let name = labels
                    .iter()
                    .filter(|(a, _)| a.id == *account)
                    .flat_map(|(_, labels)| labels)
                    .find(|label| label.id == *id)
                    .map_or_else(|| id.clone(), |label| label_name(&label.name));
                Mailbox::Label {
                    account_id: *account,
                    label_id: id.clone(),
                    name,
                }
            }
            MailboxKey::Folder { account, folder } => Mailbox::Folder {
                account_id: *account,
                folder: (*folder).into(),
            },
            MailboxKey::Search { query, account } => Mailbox::Search {
                query: query.clone(),
                account_id: *account,
            },
        }
    }

    /// The key that names `mailbox`, when Swift can show it.
    pub(crate) fn of(mailbox: &Mailbox) -> Option<MailboxKey> {
        Some(match mailbox {
            Mailbox::Unified(standard) => MailboxKey::Unified {
                standard: StandardBox::of(*standard)?,
            },
            Mailbox::Standard { account_id, which } => MailboxKey::Standard {
                account: *account_id,
                standard: StandardBox::of(*which)?,
            },
            Mailbox::Label {
                account_id,
                label_id,
                ..
            } => MailboxKey::Label {
                account: *account_id,
                id: label_id.clone(),
            },
            Mailbox::Folder { account_id, folder } => MailboxKey::Folder {
                account: *account_id,
                folder: (*folder).into(),
            },
            Mailbox::Search { query, account_id } => MailboxKey::Search {
                query: query.clone(),
                account: *account_id,
            },
            // The row of everyone and the row of one person differ by name
            // even while there is a single VIP.
            Mailbox::Vips { emails, name }
                if emails.len() == 1 && *name != mailrs_domain::translate::gettext("VIPs") =>
            {
                MailboxKey::Vip {
                    email: emails[0].clone(),
                }
            }
            Mailbox::Vips { .. } => MailboxKey::Vips,
            Mailbox::Flag(color) => MailboxKey::FlagColor {
                color: (*color).into(),
            },
            Mailbox::Outbox => MailboxKey::Outbox,
            Mailbox::Scheduled => MailboxKey::Scheduled,
            Mailbox::Reminders => MailboxKey::Reminders,
            Mailbox::FollowUp => MailboxKey::FollowUp,
            Mailbox::Smart(smart) => MailboxKey::Smart {
                id: smart.id.clone(),
            },
            // A saved set of messages the sidebar has no row for.
            Mailbox::Set { .. } => return None,
        })
    }
}

/// A label's name as the sidebar puts it on the list: its path, with
/// each level after an arrow.
fn label_name(name: &str) -> String {
    name.replace('/', " › ")
}

/// The accounts as the sidebar reads them.
pub(crate) struct Read {
    /// The accounts with mail and all their labels, in the order the
    /// person chose.
    pub(crate) mail: Vec<(Account, Vec<Label>)>,
    /// The labels the sidebar shows of each of `mail`, in its order.
    shown: HashMap<AccountId, Vec<Label>>,
    /// Every account, a calendar account too.
    pub(crate) every: Vec<Account>,
    /// The accounts with mail and the labels the sidebar may show of
    /// each, which are all but the ones the person hid.
    pub(crate) visible: Vec<(Account, Vec<Label>)>,
    /// Where the person put each account's labels among their siblings.
    pub(crate) positions: HashMap<AccountId, HashMap<String, i64>>,
}

/// Sets the names and colors `accounts` wear in a row, a chip or a toast,
/// for the owner's thread. Whoever draws them calls it with the accounts
/// it read itself, as the GTK window does: a read of its own elsewhere can
/// answer after the first rows are drawn.
pub(crate) fn carry_words(accounts: &[Account], settings: &Settings) {
    mailrs_client::format::set_account_labels(crate::recipients::labels(accounts, settings));
    mailrs_client::format::set_account_colors(
        accounts
            .iter()
            .filter_map(|account| Some((account.id, chosen_color(account, settings)?)))
            .collect(),
    );
}

/// The color the person chose for `account`, if any.
fn chosen_color(account: &Account, settings: &Settings) -> Option<usize> {
    settings
        .account_colors
        .iter()
        .find(|(email, _)| email.eq_ignore_ascii_case(&account.email))
        .map(|(_, index)| *index)
}

/// Reads the accounts and their labels and puts them in the order
/// `settings` gives.
pub(crate) async fn read(core: &Core, settings: &Settings) -> anyhow::Result<Read> {
    let mut read = core
        .read(|c| {
            let mut out = Vec::new();
            for account in mailrs_store::accounts::list_accounts(c)? {
                let labels = mailrs_store::labels::list_labels(c, account.id)?;
                let hidden = mailrs_store::labels::hidden_ids(c, account.id)?;
                let positions = mailrs_store::labels::positions(c, account.id)?;
                out.push((account, labels, hidden, positions));
            }
            Ok(out)
        })
        .await?;
    // Stable, so accounts the person never placed keep the store's order.
    // Imported mail goes last, after the accounts.
    read.sort_by_key(|(account, ..)| {
        let place = account.provider == mailrs_domain::Provider::Local;
        (place, settings.account_rank(&account.email))
    });
    let every = read.iter().map(|(account, ..)| account.clone()).collect();
    let mut shown = HashMap::new();
    let mut visible = Vec::new();
    let mut placed = HashMap::new();
    let mail = read
        .into_iter()
        .filter(|(account, ..)| account.provider.serves_mail())
        .map(|(account, labels, hidden, positions)| {
            let sidebar = shown_labels(&account, &labels, &hidden, &positions, settings);
            shown.insert(account.id, sidebar);
            visible.push((
                account.clone(),
                labels
                    .iter()
                    .filter(|label| !hidden.contains(&label.id))
                    .cloned()
                    .collect(),
            ));
            placed.insert(account.id, positions);
            (account, labels)
        })
        .collect();
    Ok(Read {
        mail,
        shown,
        every,
        visible,
        positions: placed,
    })
}

/// The account's labels the sidebar shows, in the sidebar's order: the
/// order the person dragged them into in the sidebar, else the place the
/// store keeps for each, else by name, which puts a label's children
/// after it.
fn shown_labels(
    account: &Account,
    labels: &[Label],
    hidden: &BTreeSet<String>,
    positions: &HashMap<String, i64>,
    settings: &Settings,
) -> Vec<Label> {
    let root = root(account);
    let dragged: Option<HashMap<&str, usize>> =
        settings.sidebar.label_order.get(&root).map(|ids| {
            ids.iter()
                .enumerate()
                .map(|(at, id)| (id.as_str(), at))
                .collect()
        });
    let place = |label: &Label| -> i64 {
        let placed = match &dragged {
            Some(dragged) => dragged.get(label.id.as_str()).map(|at| *at as i64),
            None => positions.get(&label.id).copied(),
        };
        placed.unwrap_or(i64::MAX)
    };
    let mut shown: Vec<Label> = labels
        .iter()
        .filter(|label| matches!(label.kind, LabelKind::User | LabelKind::Tag))
        .filter(|label| !hidden.contains(&label.id))
        .cloned()
        .collect();
    // Tags follow the folders, as in the sidebar.
    shown.sort_by(|a, b| {
        (a.kind == LabelKind::Tag, place(a), &a.name).cmp(&(
            b.kind == LabelKind::Tag,
            place(b),
            &b.name,
        ))
    });
    shown
}

/// The key the sidebar's settings name an account's rows under.
fn root(account: &Account) -> String {
    format!("account:{}", account.email.to_ascii_lowercase())
}

/// The settings that change what a mailbox lists, with `category` chosen
/// in an inbox that splits into categories.
pub(crate) fn view(settings: &Settings, category: Option<Category>) -> View {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as i64);
    View {
        filter: Default::default(),
        threading: settings.threading,
        category,
        follow_ups: settings.suggest_follow_ups,
        now,
        limit: None,
        sort: settings.list_sort,
    }
}

/// The sidebar's rows, without their counts.
fn rows(read: &Read, settings: &Settings) -> Vec<(MailboxKey, Mailbox, MailboxKind)> {
    let mut rows: Vec<(MailboxKey, Mailbox, MailboxKind)> = StandardBox::ALL
        .into_iter()
        .map(|standard| {
            let mailbox = Mailbox::Unified(standard.into());
            (
                MailboxKey::Unified { standard },
                mailbox,
                MailboxKind::Standard,
            )
        })
        .chain(Folder::ALL.into_iter().map(|folder| {
            let key = MailboxKey::Folder {
                account: None,
                folder: folder.into(),
            };
            let mailbox = Mailbox::Folder {
                account_id: None,
                folder,
            };
            (key, mailbox, MailboxKind::Folder)
        }))
        .collect();
    for (account, _) in &read.mail {
        let labels = read.shown.get(&account.id).map_or(&[][..], Vec::as_slice);
        let root = root(account);
        if !settings.sidebar.visible(&root, true) {
            continue;
        }
        // Each standard mailbox and folder under its sidebar key, in the
        // order the person dragged them into, as the GTK sidebar puts them.
        let mut roots: Vec<(String, MailboxKey, Mailbox, MailboxKind)> = StandardBox::ALL
            .into_iter()
            .map(|standard| {
                let which: Standard = standard.into();
                let key = MailboxKey::Standard {
                    account: account.id,
                    standard,
                };
                let mailbox = Mailbox::Standard {
                    account_id: account.id,
                    which,
                };
                let name = format!("{root}:{}", which.key());
                (name, key, mailbox, MailboxKind::Standard)
            })
            .chain(Folder::ALL.into_iter().map(|folder| {
                let key = MailboxKey::Folder {
                    account: Some(account.id),
                    folder: folder.into(),
                };
                let mailbox = Mailbox::Folder {
                    account_id: Some(account.id),
                    folder,
                };
                (
                    format!("{root}:{folder:?}"),
                    key,
                    mailbox,
                    MailboxKind::Folder,
                )
            }))
            .collect();
        if account.provider == mailrs_domain::Provider::Local {
            roots.retain(|(_, _, mailbox, _)| mailbox.holds_imported());
        }
        if let Some(order) = settings.sidebar.account_roots.get(&root) {
            roots.sort_by_key(|(name, ..)| order.iter().position(|item| item == name));
        }
        for (name, key, mailbox, kind) in roots {
            if settings.sidebar.visible(&name, true) {
                rows.push((key, mailbox, kind));
            }
        }
        for label in labels {
            if !settings
                .sidebar
                .visible(&format!("{root}:label:{}", label.id), true)
            {
                continue;
            }
            let key = MailboxKey::Label {
                account: account.id,
                id: label.id.clone(),
            };
            let kind = match label.kind {
                LabelKind::Tag => MailboxKind::Tag,
                _ => MailboxKind::Label,
            };
            rows.push((key, label_mailbox(account, label), kind));
        }
    }
    rows
}

fn label_mailbox(account: &Account, label: &Label) -> Mailbox {
    Mailbox::Label {
        account_id: account.id,
        label_id: label.id.clone(),
        name: label_name(&label.name),
    }
}

/// The colour the sidebar gives `account`: the one chosen for it, or one
/// by the order accounts were added.
fn color(account: &Account, settings: &Settings) -> String {
    let index = mailrs_client::format::color_index(account.id, chosen_color(account, settings));
    mailrs_client::format::PALETTE[index].to_string()
}

#[uniffi::export]
impl PenguinMail {
    /// The accounts with mail, in the sidebar's order.
    pub async fn accounts(&self) -> Result<Vec<AccountRow>, FfiError> {
        self.run(
            |owned| -> LocalBoxFuture<'static, Result<Vec<AccountRow>, FfiError>> {
                Box::pin(async move {
                    let settings = owned.settings.settings();
                    let read = read(&owned.core, &settings)
                        .await
                        .map_err(FfiError::failed)?;
                    // Each IMAP account is looked at once a run for a JMAP
                    // session; finding one says the accounts changed, so
                    // its row offers Switch to JMAP.
                    let imap: Vec<_> = read.mail.iter().map(|(a, _)| a.clone()).collect();
                    look_for_switches(&owned, imap);
                    let switchable = owned.core.switchable();
                    Ok(read
                        .mail
                        .iter()
                        .map(|(account, _)| AccountRow {
                            id: account.id,
                            email: account.email.clone(),
                            name: settings
                                .account_names
                                .get(&account.email)
                                .filter(|name| !name.trim().is_empty())
                                .cloned()
                                .unwrap_or_else(|| account.email.clone()),
                            color: color(account, &settings),
                            state: account.state.into(),
                            status: account_status::status(account).map(Into::into),
                            can_switch_to_jmap: switchable.contains(&account.id),
                            hides_addresses: crate::hidden::hides_addresses(&owned, account.id),
                            takes_shared_mailboxes:
                                mailrs_client::add_account::shared::takes_shared_mailboxes(account),
                            has_rules: menu(&owned, account.id, "rules"),
                            has_auto_reply: menu(&owned, account.id, "vacation"),
                        })
                        .collect())
                })
            },
        )
        .await?
    }

    /// The banners over the mail list, for every account, a calendar
    /// account too. `EngineEvent::AccountState` says when to read them
    /// again.
    pub async fn banners(&self) -> Result<Vec<BannerRow>, FfiError> {
        self.run(
            |owned| -> LocalBoxFuture<'static, Result<Vec<BannerRow>, FfiError>> {
                Box::pin(async move {
                    let (accounts, facts) = owned
                        .core
                        .read(|c| {
                            Ok((
                                mailrs_store::accounts::list_accounts(c)?,
                                account_status::read_facts(c)?,
                            ))
                        })
                        .await
                        .map_err(FfiError::failed)?;
                    Ok(account_status::banners(&accounts, &facts)
                        .into_iter()
                        .map(|banner| BannerRow {
                            account: banner.account,
                            title: banner.title,
                            button: banner.button,
                            fix: match banner.fix {
                                account_status::Fix::SignInAgain => FixKind::SignInAgain,
                                account_status::Fix::ReviewCertificate => {
                                    FixKind::ReviewCertificate
                                }
                            },
                        })
                        .collect())
                })
            },
        )
        .await?
    }

    /// The sidebar's mailboxes with their unread counts, as the store and
    /// the server answers already kept have them: the mailboxes of every
    /// account at once, then each account's own, in the sidebar's order.
    /// `EngineEvent::CountsStale` says when to read them again.
    pub async fn mailboxes(&self) -> Result<Vec<MailboxRow>, FfiError> {
        self.run(
            |owned| -> LocalBoxFuture<'static, Result<Vec<MailboxRow>, FfiError>> {
                Box::pin(async move { mailboxes(&owned.core, &owned.settings.settings()).await })
            },
        )
        .await?
    }
}

async fn mailboxes(core: &Rc<Core>, settings: &Settings) -> Result<Vec<MailboxRow>, FfiError> {
    let read = read(core, settings).await.map_err(FfiError::failed)?;
    let rows = rows(&read, settings);
    let sidebar: Vec<Mailbox> = rows.iter().map(|(_, mailbox, _)| mailbox.clone()).collect();
    let lists = core.lists();
    let view = view(settings, None);
    let counts = core
        .call(async move {
            lists
                .cached_counts(&sidebar, &Mailbox::Unified(Standard::Inbox), &view)
                .await
        })
        .await
        .map_err(FfiError::failed)?;
    Ok(rows
        .into_iter()
        .map(|(key, mailbox, kind)| MailboxRow {
            title: mailbox.title(),
            unread: counts
                .mailboxes
                .get(&mailbox)
                .map_or(0, |n| u32::try_from(*n).unwrap_or(u32::MAX)),
            key,
            kind,
        })
        .collect())
}

/// The number at the end of a sidebar row.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CountData {
    /// What the badge shows: the number, or "…" or "?" for a smart
    /// mailbox still counting or unable to.
    pub shown: String,
    /// What a smart mailbox's count is, in words; empty for any other.
    pub help: String,
}

/// One row of the sidebar, as Rust words it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SidebarRowData {
    pub key: MailboxKey,
    pub title: String,
    /// The account a favorite belongs to, shown after its title when there
    /// are several accounts; empty otherwise.
    pub account: String,
    /// What a screen reader says: the title with its count.
    pub spoken: String,
    /// 0 for the unified views, 1 for an account's mailboxes, and one more
    /// per level of nesting.
    pub depth: u32,
    /// The icon's name in GTK's icon theme, which Swift maps to a symbol.
    pub icon: String,
    /// A label's own color, as `#rrggbb`.
    pub color: Option<String>,
    /// A group of folders holds no mail and cannot be opened.
    pub selectable: bool,
    pub count: Option<CountData>,
    /// Notifications for this account's Inbox are muted.
    pub muted: bool,
    /// The Outbox holds a message that failed to send.
    pub warning: bool,
}

/// A heading between runs of rows: Favorites, Mailboxes and the rest.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SidebarSectionData {
    pub title: String,
    pub rows: Vec<SidebarRowData>,
}

/// An account's heading.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AccountHeadingData {
    pub account: i64,
    pub title: String,
    /// What a screen reader says, with the unread mail behind it.
    pub spoken: String,
    pub unread: u32,
    /// Open on first sight: the one account of a person who has one.
    pub expanded_by_default: bool,
    pub tooltip: String,
    /// The account's color as a hex string, for the dot beside its name.
    pub color: String,
}

/// One account's heading and the rows under it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AccountBlockData {
    pub heading: AccountHeadingData,
    pub rows: Vec<SidebarRowData>,
}

/// Everything the sidebar shows.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SidebarData {
    pub sections: Vec<SidebarSectionData>,
    pub accounts: Vec<AccountBlockData>,
}

fn row_data(row: sidebar::rows::Row) -> Option<SidebarRowData> {
    Some(SidebarRowData {
        key: MailboxKey::of(&row.mailbox)?,
        title: row.title,
        account: row.account,
        spoken: row.spoken,
        depth: row.depth,
        icon: row.icon,
        color: row.color,
        selectable: row.selectable,
        count: row.count.map(|count| CountData {
            shown: count.shown,
            help: row.count_help.unwrap_or_default(),
        }),
        muted: row.muted,
        warning: row.warning,
    })
}

#[uniffi::export]
impl PenguinMail {
    /// What the sidebar shows, section by section: the rows, their order,
    /// depth, words and counts, as the GTK sidebar builds them. A flag
    /// color shows only while it holds mail, or while it is `selected`.
    /// `EngineEvent::CountsStale` says when to read it again.
    pub async fn sidebar(&self, selected: Option<MailboxKey>) -> Result<SidebarData, FfiError> {
        self.run(
            move |owned| -> LocalBoxFuture<'static, Result<SidebarData, FfiError>> {
                Box::pin(async move { sidebar_of(&owned, selected).await })
            },
        )
        .await?
    }
}

async fn sidebar_of(
    owned: &Rc<crate::owner::Owned>,
    selected: Option<MailboxKey>,
) -> Result<SidebarData, FfiError> {
    let settings = owned.settings.settings();
    let read = read(&owned.core, &settings)
        .await
        .map_err(FfiError::failed)?;
    carry_words(&read.every, &settings);
    let offers: HashMap<AccountId, mailrs_sync::Offers> = read
        .visible
        .iter()
        .map(|(account, _)| {
            let running = owned.core.account(account.id);
            (
                account.id,
                mailrs_client::offered::offers_for(running.as_ref().map(|sync| sync.services())),
            )
        })
        .collect();
    let offered = |id| {
        offers
            .get(&id)
            .copied()
            .unwrap_or(mailrs_sync::Offers::EVERYTHING)
    };
    let selected = selected.map(|key| key.mailbox(&read.mail, &settings));
    let source = sidebar::rows::Source {
        accounts: &read.visible,
        positions: &read.positions,
        offers: &offered,
        selected: selected.as_ref(),
    };
    // The rows say which mailboxes to count, and then the counts say what
    // the rows show.
    let listed = sidebar::rows::rows(&source, &settings, &Default::default()).mailboxes();
    let lists = owned.core.lists();
    let view = view(&settings, None);
    let counts = owned
        .core
        .call(async move {
            lists
                .cached_counts(&listed, &Mailbox::Unified(Standard::Inbox), &view)
                .await
        })
        .await
        .map_err(FfiError::failed)?;
    let built = sidebar::rows::rows(&source, &settings, &counts);
    Ok(SidebarData {
        sections: built
            .sections
            .into_iter()
            .map(|(section, rows)| SidebarSectionData {
                title: section.title(),
                rows: rows.into_iter().filter_map(row_data).collect(),
            })
            .collect(),
        accounts: built
            .accounts
            .into_iter()
            .map(|(heading, rows)| AccountBlockData {
                heading: AccountHeadingData {
                    account: heading.account,
                    title: heading.title,
                    spoken: heading.spoken,
                    unread: u32::try_from(heading.unread).unwrap_or(u32::MAX),
                    expanded_by_default: heading.expanded_by_default,
                    tooltip: heading.tooltip,
                    color: heading.color,
                },
                rows: rows.into_iter().filter_map(row_data).collect(),
            })
            .collect(),
    })
}

/// Looks for a JMAP session for each of `accounts` not looked at yet, on
/// the owner's tasks, and says `AccountsChanged` when one turned up.
pub(crate) fn look_for_switches(owned: &Rc<crate::owner::Owned>, accounts: Vec<Account>) {
    let (core, listener) = (Rc::clone(&owned.core), Arc::clone(&owned.listener));
    owned.tasks.spawner().spawn(Box::pin(async move {
        if core.look_for_jmap(accounts).await {
            listener.changed(crate::events::EngineEvent::AccountsChanged);
        }
    }));
}

/// Whether the account's menu offers `action`, as its running account's
/// offers say.
fn menu(owned: &crate::owner::Owned, id: mailrs_domain::AccountId, action: &str) -> bool {
    let running = owned.core.account(id);
    let offers = mailrs_client::offered::offers_for(running.as_ref().map(|sync| sync.services()));
    mailrs_client::offered::account_menu_actions(offers)
        .into_iter()
        .any(|(name, on)| name == action && on)
}
