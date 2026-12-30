//! What the engine tells Swift, through one listener.
//!
//! The events are `ffi`'s own, converted from `mailrs_domain::ChangeEvent`,
//! the accounts that start and the unread counts going stale, so a change
//! in `domain` does not change the Swift interface without a change here.

use std::rc::Rc;
use std::sync::Arc;

use mailrs_client::settings::Effect;
use mailrs_domain::{AccountId, AccountState, ChangeEvent};

use crate::owner::Owned;

/// Hears every engine event. Swift implements it; it is called on the
/// owner's thread, so an implementation hops to its own actor. `changed`
/// must not block on a thread that is closing the handle, and a listener
/// that holds a strong `PenguinMail` makes a cycle only `close` breaks.
#[uniffi::export(with_foreign)]
pub trait EngineListener: Send + Sync {
    fn changed(&self, event: EngineEvent);
}

/// One thing the engine says.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum EngineEvent {
    AccountState {
        account: i64,
        state: AccountStateKind,
    },
    /// The account's mailboxes changed: read them again.
    LabelsChanged { account: i64 },
    /// These threads changed or went. Read them again to see which.
    ThreadsChanged {
        account: i64,
        thread_ids: Vec<String>,
    },
    /// Unread mail arrived in an inbox.
    NewMail {
        account: i64,
        message_ids: Vec<String>,
    },
    /// A change could not be written, in words for the person.
    WriteFailed { message: String },
    /// The toast an action's Undo token names counts something else now,
    /// because quick actions of one kind joined it or one changed fewer
    /// than it asked to. `line` is None when it changed nothing and the
    /// toast goes.
    ToastChanged { token: u64, line: Option<String> },
    /// A server answered, so the unread counts may be out of date.
    CountsStale,
    /// Unread mail in All Inboxes, which the Dock badge shows.
    UnreadChanged { all_inboxes: u32 },
    /// An account's sync started.
    AccountStarted { account: i64 },
    /// The accounts, or how the sidebar shows them, changed: read the
    /// accounts and the mailboxes again.
    AccountsChanged,
    /// A setting changed. These are the parts of it that only the windows
    /// can do, in the order they are applied.
    SettingsChanged { effects: Vec<EffectKind> },
    /// Reading an account's contacts needs the person to grant a
    /// permission Google withheld.
    ContactsNeedPermission { account: i64 },
    /// The People API is switched off in the person's Google project:
    /// the service and the page that turns it on. Contacts says so in a
    /// banner; `ContactsChanged` takes it down again.
    ContactsApiOff { service: String, enable_url: String },
    /// An address book was read, or the banner for a switched-off API
    /// changed: Contacts, the composers' suggestions and the contact
    /// photos read again.
    ContactsChanged,
    /// A task or a list of tasks changed: the marks in the list and the
    /// strips over a conversation read again.
    TasksChanged,
    /// Something outside the Tasks page changed tasks: the assistant, a
    /// reply that went out or a ring in the calendar. The main window says
    /// `line` with Undo, which is `undo_tasks` with `token`.
    TasksSaid { line: String, token: u64 },
    /// An account's reported space on the server changed.
    StorageChanged,
    /// The calendar copy changed: a read of a provider found events, or
    /// an answer or a change here wrote one. A calendar on screen, the
    /// next-event card and a card open in a conversation read again.
    CalendarChanged,
    /// The next-event card changed: read it again.
    NextEventChanged,
    /// The check for a newer release went on: read `update_status` again.
    UpdateChanged,
    /// The daily check found a release the person has not heard of: a
    /// notification says `title` and `body`, and a click opens the About
    /// window.
    UpdateFound {
        title: String,
        body: String,
    },
    /// The switch between spaces may read differently: an account came or
    /// went, a calendar became available, the counts on the toggles moved.
    SpacesChanged,
    /// A line for the main window's toast that no press asked for: Gmail
    /// holding an action up, an Archive folder an archive made, a rule
    /// change a server refused after it waited.
    Notice { line: String },
    /// A rule change that waited would take the place of the person's own
    /// script on `account`'s server. Ask, in these words, and answer Yes
    /// with `replace_waiting_rules`. Asked once a run for each account.
    RulesWouldReplace {
        account: i64,
        heading: String,
        body: String,
    },
}

/// What a settings change leaves for the windows to redo, as
/// `mailrs_client::settings::Effect` says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum EffectKind {
    ListShape,
    PullToRefresh,
    Bookings,
    Accounts,
    RowColors,
    RowAppearance,
    Shortcuts,
    MailLayout,
    SmartMailboxes,
    Vips,
    FollowUps,
    Categories,
    Assistant,
    TextSize,
    Contacts,
    Theme,
    Language,
    Calendar,
    Tasks,
    Translation,
    Toolbar,
    ListNotices,
    Seasonal,
    IconStyle,
    MessageActions,
    MenuBarIcon,
}

impl From<Effect> for EffectKind {
    fn from(effect: Effect) -> EffectKind {
        match effect {
            Effect::ListShape => EffectKind::ListShape,
            Effect::PullToRefresh => EffectKind::PullToRefresh,
            Effect::Bookings => EffectKind::Bookings,
            Effect::Accounts => EffectKind::Accounts,
            Effect::RowColors => EffectKind::RowColors,
            Effect::RowAppearance => EffectKind::RowAppearance,
            Effect::Shortcuts => EffectKind::Shortcuts,
            Effect::MailLayout => EffectKind::MailLayout,
            Effect::SmartMailboxes => EffectKind::SmartMailboxes,
            Effect::Vips => EffectKind::Vips,
            Effect::FollowUps => EffectKind::FollowUps,
            Effect::Categories => EffectKind::Categories,
            Effect::Assistant => EffectKind::Assistant,
            Effect::TextSize => EffectKind::TextSize,
            Effect::Contacts => EffectKind::Contacts,
            Effect::Theme => EffectKind::Theme,
            Effect::Language => EffectKind::Language,
            Effect::Tasks => EffectKind::Tasks,
            Effect::Calendar => EffectKind::Calendar,
            Effect::Translation => EffectKind::Translation,
            Effect::Toolbar => EffectKind::Toolbar,
            Effect::ListNotices => EffectKind::ListNotices,
            Effect::Seasonal => EffectKind::Seasonal,
            Effect::IconStyle => EffectKind::IconStyle,
            Effect::MessageActions => EffectKind::MessageActions,
            Effect::MenuBarIcon => EffectKind::MenuBarIcon,
        }
    }
}

/// Where an account's sync stands, as `mailrs_domain::AccountState` says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum AccountStateKind {
    Ok,
    Bootstrapping,
    NeedsReauth,
    BackingOff,
    Offline,
    Stopped,
    WaitingForKeyring,
    DownloadLimit,
    NeedsCertificate,
}

impl From<AccountState> for AccountStateKind {
    fn from(state: AccountState) -> AccountStateKind {
        match state {
            AccountState::Ok => AccountStateKind::Ok,
            AccountState::Bootstrapping => AccountStateKind::Bootstrapping,
            AccountState::NeedsReauth => AccountStateKind::NeedsReauth,
            AccountState::BackingOff => AccountStateKind::BackingOff,
            AccountState::Offline => AccountStateKind::Offline,
            AccountState::Stopped => AccountStateKind::Stopped,
            AccountState::WaitingForKeyring => AccountStateKind::WaitingForKeyring,
            AccountState::DownloadLimit => AccountStateKind::DownloadLimit,
            AccountState::NeedsCertificate => AccountStateKind::NeedsCertificate,
        }
    }
}

impl EngineEvent {
    /// The event Swift hears for `event`, if any. A placed label counts as
    /// changed labels. Gmail asking an action to wait is a notice. A new
    /// Archive mailbox needs its account's name, so `everything` words it;
    /// its mailbox comes with its own `LabelsChanged`.
    pub(crate) fn of(event: &ChangeEvent) -> Option<EngineEvent> {
        Some(match event {
            ChangeEvent::AccountStateChanged { account_id, state } => EngineEvent::AccountState {
                account: *account_id,
                state: (*state).into(),
            },
            // The Mac app has no All Attachments page.
            ChangeEvent::FilesChanged { .. } => return None,
            ChangeEvent::LabelsChanged { account_id }
            | ChangeEvent::LabelsPlaced { account_id, .. } => EngineEvent::LabelsChanged {
                account: *account_id,
            },
            ChangeEvent::ThreadsChanged {
                account_id,
                thread_ids,
            } => EngineEvent::ThreadsChanged {
                account: *account_id,
                thread_ids: thread_ids.clone(),
            },
            ChangeEvent::NewMail {
                account_id,
                message_ids,
            } => EngineEvent::NewMail {
                account: *account_id,
                message_ids: message_ids.clone(),
            },
            ChangeEvent::WriteFailed { message, .. } => EngineEvent::WriteFailed {
                message: message.clone(),
            },
            ChangeEvent::WaitingOnGmail { message, .. } => EngineEvent::Notice {
                line: message.clone(),
            },
            ChangeEvent::ArchiveMade { .. } => return None,
        })
    }

    pub(crate) fn started(account: AccountId) -> EngineEvent {
        EngineEvent::AccountStarted { account }
    }
}

/// Hands every engine event, account start and stale count to `listener`,
/// and the engine events to the open lists too, for an owner that reads
/// the core's receivers itself. Ends when the core's channels close.
pub(crate) async fn everything(owned: Rc<Owned>, listener: Arc<dyn EngineListener>) {
    let core = &owned.core;
    let changes = async {
        while let Ok(event) = core.events.recv().await {
            owned.unread.heard(&event);
            owned.notices_hear(&event);
            owned.heard(&event);
            if let ChangeEvent::ArchiveMade { account_id, name } = &event {
                archive_made(&owned, &listener, *account_id, name).await;
            }
            if let Some(event) = EngineEvent::of(&event) {
                listener.changed(event);
            }
        }
    };
    let starts = async {
        while let Ok(account) = core.started.recv().await {
            owned.unread.started(account);
            listener.changed(EngineEvent::started(account));
        }
    };
    futures::join!(changes, starts, counts(&owned, &listener));
}

/// Says that archiving made the account's Archive folder, because its
/// server had none, as the GTK window's toast does.
async fn archive_made(
    owned: &Owned,
    listener: &Arc<dyn EngineListener>,
    account: AccountId,
    name: &str,
) {
    let read = owned
        .core
        .read(move |c| mailrs_store::accounts::account(c, account))
        .await;
    if let Ok(Some(account)) = read {
        listener.changed(EngineEvent::Notice {
            line: mailrs_client::notices::archive_made(&account, name),
        });
    }
}

/// Says the unread counts are stale after each server answer.
pub(crate) async fn counts(owned: &Owned, listener: &Arc<dyn EngineListener>) {
    let mut answered = owned.core.lists().counts_changed();
    while answered.changed().await.is_ok() {
        owned.unread.answered();
        listener.changed(EngineEvent::CountsStale);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_account_state_has_its_own_kind() {
        let kinds: std::collections::HashSet<AccountStateKind> = AccountState::ALL
            .into_iter()
            .map(AccountStateKind::from)
            .collect();
        assert_eq!(kinds.len(), AccountState::ALL.len());
    }

    #[test]
    fn placed_labels_count_as_changed_and_gmail_waiting_is_a_notice() {
        let placed = ChangeEvent::LabelsPlaced {
            account_id: 4,
            moved: vec![],
            order: vec![],
        };
        assert_eq!(
            EngineEvent::of(&placed),
            Some(EngineEvent::LabelsChanged { account: 4 })
        );
        let waiting = ChangeEvent::WaitingOnGmail {
            account_id: 4,
            message: "wait".into(),
        };
        assert_eq!(
            EngineEvent::of(&waiting),
            Some(EngineEvent::Notice {
                line: "wait".into()
            })
        );
        let made = ChangeEvent::ArchiveMade {
            account_id: 4,
            name: "Archive".into(),
        };
        assert_eq!(EngineEvent::of(&made), None);
    }

    #[test]
    fn every_effect_has_its_own_kind() {
        let kinds: std::collections::HashSet<EffectKind> =
            Effect::ALL.into_iter().map(EffectKind::from).collect();
        assert_eq!(kinds.len(), Effect::ALL.len());
    }

    #[test]
    fn new_mail_names_its_messages() {
        let new = ChangeEvent::NewMail {
            account_id: 1,
            message_ids: vec!["a".into(), "b".into()],
        };
        assert_eq!(
            EngineEvent::of(&new),
            Some(EngineEvent::NewMail {
                account: 1,
                message_ids: vec!["a".into(), "b".into()]
            })
        );
    }
}
