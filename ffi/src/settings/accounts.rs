//! The Accounts pane for Swift: the defaults and the order of the accounts,
//! then one account's signature, addresses, servers, contacts and the
//! lines that say what its sign-in gives. `client::preferences` builds
//! every word; this carries them and the changes back.

use mailrs_client::preferences::{account as page, defaults};
use mailrs_client::settings::{Change, Settings};
use mailrs_domain::translate::{fill, gettext};
use mailrs_domain::{Account, AccountId, MailRoute};
use mailrs_store::services::ServiceKind;
use mailrs_sync::{Offers, Withheld};

use crate::owner::Owned;

/// One Defaults picker.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct PickerData {
    pub title: String,
    pub explain: Option<String>,
    pub labels: Vec<String>,
    pub selected: u32,
    pub enabled: bool,
}

/// An account in the list, with where it may move.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AccountListRow {
    pub id: i64,
    pub email: String,
    /// The first line of its signature.
    pub preview: String,
    pub move_up_name: String,
    pub move_down_name: String,
    pub can_move_up: bool,
    pub can_move_down: bool,
}

/// The pane's list: the defaults and the accounts.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct AccountsPane {
    pub defaults_title: String,
    pub general: PickerData,
    pub use_for_all_title: String,
    pub use_for_all: bool,
    pub use_for_all_enabled: bool,
    pub tasks_title: String,
    pub tasks_help: String,
    pub tasks_enabled: bool,
    pub tasks: Vec<PickerData>,
    pub title: String,
    pub description: String,
    pub rows: Vec<AccountListRow>,
    /// Said above an empty list.
    pub empty_title: String,
    pub empty: Option<String>,
}

/// A line with a link to read more.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ReadMoreLink {
    pub text: String,
    pub url: String,
    pub label: String,
}

/// An address an account sends from.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SenderData {
    pub email: String,
    pub name: String,
    pub is_default: bool,
    pub plus: bool,
    pub dot: bool,
}

/// An address in the list.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SenderListRow {
    pub sender: SenderData,
    pub subtitle: String,
    /// The account's own address: it cannot be removed and takes its
    /// signature from the account.
    pub own: bool,
    pub signature_name: String,
}

/// Addresses You Send From.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SendersData {
    pub editable: bool,
    pub summary: String,
    pub gmail_line: Option<ReadMoreLink>,
    pub rows: Vec<SenderListRow>,
}

/// Which kind of server a line is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ServiceKindData {
    CalDav,
    CardDav,
    Sieve,
}

impl From<ServiceKind> for ServiceKindData {
    fn from(kind: ServiceKind) -> Self {
        match kind {
            ServiceKind::CalDav => Self::CalDav,
            ServiceKind::CardDav => Self::CardDav,
            ServiceKind::Sieve => Self::Sieve,
        }
    }
}

impl From<ServiceKindData> for ServiceKind {
    fn from(kind: ServiceKindData) -> Self {
        match kind {
            ServiceKindData::CalDav => Self::CalDav,
            ServiceKindData::CardDav => Self::CardDav,
            ServiceKindData::Sieve => Self::Sieve,
        }
    }
}

/// A server the account looks for, and what it found.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ServerLineData {
    pub title: String,
    pub subtitle: String,
    /// Use It, for a server found outside the address's domain.
    pub ask: Option<ServiceKindData>,
    pub ask_name: String,
}

/// The Calendar, Contacts and Rules Servers rows.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ServersData {
    pub title: String,
    pub line: String,
    pub lines: Vec<ServerLineData>,
    pub use_it: String,
    /// The Edit button: the account's calendar and contacts servers can be
    /// typed. Every account that lists servers takes them.
    pub can_edit: bool,
}

/// What the contacts control shows.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum ContactsData {
    Shared {
        line: String,
    },
    Grant {
        title: String,
        line: String,
        button: String,
    },
    NotOffered {
        line: String,
    },
    Switch {
        title: String,
        on: bool,
        explain: String,
    },
}

/// The calendar row of an account.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum CalendarRowData {
    Connect,
    Grant { line: String },
    NotOffered { line: String },
    Reads,
}

/// One line under a Gmail account's address.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct GmailLineData {
    /// The row's title, when the line has a value beside it.
    pub title: Option<String>,
    pub text: String,
    pub link: Option<ReadMoreLink>,
}

/// What a shared mailbox or a Microsoft 365 account shows.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum SharedData {
    /// This is a shared mailbox, signed in through its owner.
    Owner {
        title: String,
        line: String,
    },
    /// A Microsoft 365 account: Teams, and Add Shared Mailbox.
    Offer {
        teams_title: String,
        teams: bool,
    },
    Nothing,
}

/// The reasons an account lacks features.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MissingData {
    pub title: String,
    pub lines: Vec<String>,
    pub name: String,
}

/// Show Only Subscribed Folders.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SubscribedData {
    pub title: String,
    pub line: String,
    pub only: bool,
}

/// One account's page.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct AccountPane {
    pub id: i64,
    pub email: String,
    pub signature_title: String,
    pub signature: String,
    pub signature_help: String,
    /// "Import from Gmail", on a Gmail account's page.
    pub gmail_import: Option<String>,
    pub senders_title: String,
    pub senders: SendersData,
    pub servers: Option<ServersData>,
    pub contacts_title: String,
    pub contacts: ContactsData,
    pub calendar: CalendarRowData,
    pub space_title: String,
    pub subscribed: Option<SubscribedData>,
    pub gmail: Vec<GmailLineData>,
    pub shared: SharedData,
    pub missing: Option<MissingData>,
    /// Calendar for Invitations, then Save New Contacts To.
    pub destinations: Vec<PickerData>,
}

/// How Import from Gmail went: the signature to put in the box, when Gmail
/// had one, and the line to show either way.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct GmailSignatureImport {
    pub text: Option<String>,
    pub line: String,
}

/// A sender's signature choice, as its sheet opens.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SenderSignatureData {
    pub title: String,
    pub help: String,
    pub modes: Vec<String>,
    pub selected: u32,
    pub text: String,
}

/// What Grant Access does for an account.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum GrantData {
    /// The calendar consent adds the Gmail account's calendar.
    ConnectCalendar,
    /// Any other signs in again.
    SignInAgain,
}

fn picker(p: defaults::Picker) -> PickerData {
    PickerData {
        title: p.title,
        explain: p.explain,
        labels: p.labels,
        selected: u32::try_from(p.selected).unwrap_or(0),
        enabled: p.enabled,
    }
}

fn link(link: page::Link) -> ReadMoreLink {
    ReadMoreLink {
        text: link.text,
        url: link.url.to_string(),
        label: link.label,
    }
}

/// What `id` offers and withholds, as its running account says.
fn offers_of(owned: &Owned, id: AccountId) -> (Offers, Withheld) {
    let running = owned.core.account(id);
    let services = running.as_ref().map(|sync| sync.services());
    (
        mailrs_client::offered::offers_for(services),
        mailrs_client::offered::withheld_for(services),
    )
}

/// The accounts the store lists, in the order the person put them in.
async fn ordered(owned: &Owned) -> Vec<Account> {
    let settings = owned.settings.settings();
    let mut accounts = owned
        .core
        .read(mailrs_store::accounts::list_accounts)
        .await
        .unwrap_or_default();
    accounts.sort_by_key(|a| settings.account_rank(&a.email));
    accounts
}

pub(crate) async fn list(owned: &std::rc::Rc<Owned>) -> AccountsPane {
    let settings = owned.settings.settings();
    let accounts = ordered(owned).await;
    // The pane shows the signature the server keeps for an account that has
    // none here, and a composer may not have asked for it yet.
    owned.refresh_send_as(accounts.clone());
    let pickers = defaults::pickers(&settings, &accounts);
    let count = accounts.len();
    let rows = accounts
        .iter()
        .enumerate()
        .map(|(index, a)| AccountListRow {
            id: a.id,
            email: a.email.clone(),
            preview: mailrs_client::preferences::signature_preview(
                settings.signature_text(&a.email, &a.email),
            ),
            move_up_name: fill(&gettext("Move {account} Up"), &[("account", &a.email)]),
            move_down_name: fill(&gettext("Move {account} Down"), &[("account", &a.email)]),
            can_move_up: index > 0,
            can_move_down: index + 1 < count,
        })
        .collect();
    AccountsPane {
        defaults_title: gettext("Defaults"),
        general: picker(pickers.general),
        use_for_all_title: gettext("Use Default Account for All Tasks"),
        use_for_all: pickers.use_for_all,
        use_for_all_enabled: pickers.use_for_all_enabled,
        tasks_title: gettext("Defaults by Task"),
        tasks_help: gettext(
            "Automatic follows this task's context. Use Default Account follows the choice above.",
        ),
        tasks_enabled: pickers.tasks_enabled,
        tasks: pickers.tasks.into_iter().map(picker).collect(),
        title: gettext("Accounts"),
        description: gettext(
            "Signature, addresses you send from, servers, contacts, and the space the server reports.",
        ),
        rows,
        empty_title: gettext("No Accounts Yet"),
        empty: accounts_empty(count),
    }
}

fn accounts_empty(count: usize) -> Option<String> {
    (count == 0).then(|| gettext("Add an account to choose a sender and write signatures."))
}

/// The change a Defaults choice makes: `task` is the task's number in the
/// pane's list, or none for the general default.
pub(crate) async fn pick(owned: &Owned, task: Option<u32>, index: u32) -> Option<Change> {
    let settings = owned.settings.settings();
    let accounts = ordered(owned).await;
    let pickers = defaults::pickers(&settings, &accounts);
    let chosen = match task {
        None => &pickers.general,
        Some(n) => pickers.tasks.get(n as usize)?,
    };
    let value = chosen.values.get(index as usize)?.clone();
    Some(defaults::pick(&settings, chosen.task, value))
}

pub(crate) fn use_for_all(owned: &Owned, on: bool) -> Change {
    defaults::use_for_all(&owned.settings.settings(), on)
}

/// The change that moves `id` one place up (`-1`) or down (`1`).
pub(crate) async fn mover(owned: &Owned, id: AccountId, step: isize) -> Option<Change> {
    let accounts = ordered(owned).await;
    let account = accounts.iter().find(|a| a.id == id)?;
    Some(Change::MoveAccount {
        emails: accounts.iter().map(|a| a.email.clone()).collect(),
        email: account.email.clone(),
        step,
    })
}

pub(crate) async fn read_account(owned: &Owned, id: AccountId) -> Option<AccountPane> {
    let (account, owner, sign_in) = owned
        .core
        .read(move |c| {
            let Some(account) = mailrs_store::accounts::account(c, id)? else {
                return Ok(None);
            };
            let owner = mailrs_store::accounts::microsoft_owner(c, id)?
                .map(|owner| mailrs_store::accounts::account(c, owner))
                .transpose()?
                .flatten();
            let facts = mailrs_client::account_status::read_facts(c)?;
            Ok(Some((account, owner, facts.google.get(&id).cloned())))
        })
        .await
        .ok()
        .flatten()?;
    let settings: Settings = owned.settings.settings();
    let route: Option<MailRoute> = sign_in.as_ref().map(|s| s.route());
    let (offers, withheld) = offers_of(owned, id);
    let shared = owner.is_some();
    let senders = page::senders(&settings, &account, route);
    let saved = settings.senders(&account.email);
    let senders = SendersData {
        editable: senders.editable,
        summary: senders.summary,
        gmail_line: senders.gmail_line.map(link),
        rows: saved
            .into_iter()
            .zip(senders.rows)
            .map(|(s, shown)| SenderListRow {
                sender: SenderData {
                    email: s.email,
                    name: s.name.unwrap_or_default(),
                    is_default: s.default,
                    plus: s.suffixes.plus,
                    dot: s.suffixes.dot,
                },
                subtitle: shown.subtitle,
                own: shown.own,
                signature_name: shown.signature_name,
            })
            .collect(),
    };
    let servers = if page::shows_servers(&account) {
        let found = owned.core.services_found(id).await.unwrap_or_default();
        let (calendar, contacts) = owned.core.login_refusals(id);
        let rules_here = owned.core.rules_here(id);
        let lines = mailrs_client::servers::lines(
            &found,
            calendar.as_deref(),
            contacts.as_deref(),
            rules_here,
        );
        Some(ServersData {
            title: gettext("Calendar, Contacts and Rules Servers"),
            line: gettext(
                "Penguin Mail looks for these when you add an account, and signs in with the account's password, or the app password you gave for its calendar.",
            ),
            use_it: gettext("Use It"),
            can_edit: true,
            lines: lines
                .into_iter()
                .map(|line| ServerLineData {
                    ask_name: line
                        .ask
                        .map(|kind| {
                            let host = found
                                .iter()
                                .find(|f| f.kind == kind)
                                .map(|f| f.url.clone())
                                .unwrap_or_default();
                            fill(
                                &gettext("Use {host} for {account}"),
                                &[("host", &host), ("account", &account.email)],
                            )
                        })
                        .unwrap_or_default(),
                    ask: line.ask.map(Into::into),
                    title: line.title,
                    subtitle: line.subtitle,
                })
                .collect(),
        })
    } else {
        None
    };
    let missed = |missing| owned.core.missed(id, missing);
    let contacts = match page::contacts(
        &settings,
        &account,
        offers,
        withheld,
        missed(mailrs_sync::Missing::Contacts),
        shared,
    ) {
        page::ContactsControl::SharedMailbox(line) => ContactsData::Shared { line },
        page::ContactsControl::Grant => ContactsData::Grant {
            title: gettext("Contacts"),
            line: page::not_allowed_line(),
            button: gettext("Grant Access"),
        },
        page::ContactsControl::NotOffered(line) => ContactsData::NotOffered { line },
        page::ContactsControl::Switch { on, explain } => ContactsData::Switch {
            title: gettext("Contacts"),
            on,
            explain,
        },
    };
    let calendar = match page::calendar(
        &account,
        offers,
        withheld,
        missed(mailrs_sync::Missing::Calendar),
    ) {
        page::CalendarRow::Connect => CalendarRowData::Connect,
        page::CalendarRow::Grant => CalendarRowData::Grant {
            line: page::not_allowed_line(),
        },
        page::CalendarRow::NotOffered(line) => CalendarRowData::NotOffered { line },
        page::CalendarRow::Reads => CalendarRowData::Reads,
    };
    let subscribed = if page::shows_subscribed(&account) {
        Some(SubscribedData {
            title: gettext("Show Only Subscribed Folders"),
            line: gettext(
                "Folders you do not subscribe to stay out of the sidebar. Choose them in Manage Folders, in the account's menu.",
            ),
            only: !owned.core.all_folders(id).await,
        })
    } else {
        None
    };
    let gmail = sign_in
        .as_ref()
        .map(page::gmail_lines)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|line| match line {
            page::GmailLine::Features { every } => Some(GmailLineData {
                title: Some(gettext("Gmail features")),
                text: if every {
                    gettext("Every feature")
                } else {
                    gettext("Mail, calendar and contacts")
                },
                link: None,
            }),
            page::GmailLine::Limits { text } => Some(GmailLineData {
                title: None,
                text,
                link: None,
            }),
            page::GmailLine::OwnProject => Some(GmailLineData {
                title: None,
                text: gettext("Signed in through your own Google project"),
                link: Some(ReadMoreLink {
                    text: String::new(),
                    url: mailrs_client::own_project::PROJECT_PAGE.to_string(),
                    label: gettext("Open Google Cloud"),
                }),
            }),
            // The gaps are the Rules and Automatic Reply rows' to say.
            page::GmailLine::Gap { .. } => None,
        })
        .collect();
    let shared_data = if let Some(owner) = &owner {
        SharedData::Owner {
            title: gettext("Shared Mailbox"),
            line: page::shared_line(owner),
        }
    } else if page::shows_teams(&account, shared) {
        SharedData::Offer {
            teams_title: gettext("Add Microsoft Teams to New Calendar Invitations"),
            teams: !settings.teams_disabled_by_default.contains(&account.email),
        }
    } else {
        SharedData::Nothing
    };
    let missing = if shared {
        None
    } else {
        let all = [(account.clone(), offers)];
        mailrs_client::offered::missing_lines(&all, |id, m| owned.core.missed(id, m), |_| route)
            .into_iter()
            .find(|(email, _)| email == &account.email)
            .map(|(email, reasons)| MissingData {
                title: gettext("Not Available"),
                name: mailrs_client::offered::missing_name(&email, &reasons),
                lines: reasons,
            })
    };
    Some(AccountPane {
        id,
        signature_title: gettext("Signature"),
        signature: settings
            .signature_text(&account.email, &account.email)
            .to_string(),
        signature_help: gettext(
            "Used by this account and addresses without their own signature. Markdown or HTML works. <email> becomes the sending address, including its suffix; <domain> becomes its domain.",
        ),
        gmail_import: (account.provider == mailrs_domain::Provider::Gmail)
            .then(|| gettext("Import from Gmail")),
        senders_title: gettext("Addresses You Send From"),
        senders,
        servers,
        contacts_title: gettext("Contacts"),
        contacts,
        calendar,
        space_title: gettext("Space on the Server"),
        subscribed,
        gmail,
        shared: shared_data,
        missing,
        destinations: destinations(owned, id)
            .await
            .map(|choices| {
                [choices.invitations, choices.contacts]
                    .into_iter()
                    .map(|row| PickerData {
                        title: row.title,
                        explain: Some(row.subtitle),
                        labels: row.labels,
                        selected: row.selected,
                        enabled: true,
                    })
                    .collect()
            })
            .unwrap_or_default(),
        email: account.email,
    })
}

/// The Calendar for Invitations and Save New Contacts To rows of `id`,
/// from every account and what each offers.
pub(crate) async fn destinations(
    owned: &Owned,
    id: AccountId,
) -> Option<mailrs_client::preferences::destinations::Choices> {
    let everyone: Vec<(Account, Offers)> = ordered(owned)
        .await
        .into_iter()
        .map(|account| {
            let (offers, _) = offers_of(owned, account.id);
            (account, offers)
        })
        .collect();
    let named: std::collections::HashMap<String, String> = owned
        .settings
        .settings()
        .account_names
        .iter()
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    mailrs_client::preferences::destinations::read(&owned.core, id, &everyone, &named)
        .await
        .ok()
}

pub(crate) fn sender_signature(owned: &Owned, account: &str, email: &str) -> SenderSignatureData {
    let choice = page::sender_signature(&owned.settings.settings(), account, email);
    SenderSignatureData {
        title: choice.title,
        help: choice.help,
        modes: choice.modes.into_iter().map(|(_, label)| label).collect(),
        selected: u32::try_from(choice.selected).unwrap_or(0),
        text: choice.text,
    }
}

pub(crate) fn signature_change(
    owned: &Owned,
    account: &str,
    email: &str,
    mode: u32,
    text: String,
) -> Option<Change> {
    let modes = page::sender_signature(&owned.settings.settings(), account, email).modes;
    let (mode, _) = modes.get(mode as usize)?;
    Some(Change::SenderSignature {
        email: email.to_string(),
        mode: *mode,
        text,
    })
}

/// A send-as address the form made, as the settings keep it.
pub(crate) fn send_as(
    sender: &SenderData,
    kept: Option<mailrs_client::compose::SendAsAddress>,
) -> mailrs_client::compose::SendAsAddress {
    mailrs_client::compose::SendAsAddress {
        email: sender.email.trim().to_string(),
        name: Some(sender.name.clone()),
        suffixes: mailrs_client::compose::Suffixes {
            plus: sender.plus,
            dot: sender.dot,
        },
        default: sender.is_default,
        signature: kept.map(|k| k.signature).unwrap_or_default(),
    }
}

pub(crate) fn grant_of(account: &Account, route: Option<MailRoute>, offers: Offers) -> GrantData {
    match page::grant(account, route, offers) {
        page::Grant::ConnectCalendar => GrantData::ConnectCalendar,
        page::Grant::SignInAgain => GrantData::SignInAgain,
    }
}

pub(crate) fn offers_for_grant(owned: &Owned, id: AccountId) -> Offers {
    offers_of(owned, id).0
}
