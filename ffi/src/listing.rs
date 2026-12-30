//! The thread list, as Swift shows it: `client`'s listing run, with this
//! crate's adapters of its two ports.
//!
//! Each list Swift opens is a [`ListHandle`]. Its run, and both adapters,
//! live on the owner's thread in what the owner keeps there, and the
//! handle reaches them through the same path as every other call; nothing
//! of theirs crosses a thread. The [`ListSink`] is called on the owner's
//! thread.
//!
//! An answer for a mailbox that left the screen never reaches the sink:
//! the run hands every answer through its feed's ticket, which a newer
//! mailbox made stale, and drops it there, as it does for the GTK window.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;

use futures::future::LocalBoxFuture;
use mailrs_client::core::Core;
use mailrs_client::listing::core_lists::CoreLists;
use mailrs_client::listing::feed::{Named, Refresh};
use mailrs_client::listing::navigation::{Navigation, neighbour};
use mailrs_client::listing::on_screen::{Redraw, Revealed};
use mailrs_client::listing::row::{self, RowContext};
use mailrs_client::listing::{ListingRun, Lists, Pane};
use mailrs_client::listing::{header, selected};
use mailrs_client::press::aftermath::{Aftermath, Cause, covers};
use mailrs_client::press::row_buttons::{RowButtons, offered};
use mailrs_client::seasonal::look::is_inbox_zero;
use mailrs_client::seasonal::play::inbox_emptied;
use mailrs_client::sending::Clock;
use mailrs_domain::security::Level;
use mailrs_domain::translate::{gettext, with_reason};
use mailrs_domain::{
    Account, AccountId, Category, ChangeEvent, FlagColor, Label, ListFilter, ListSort, SortBy,
    Target, ThreadSummary,
};
use mailrs_sync::{Listing, Loaded, Mailbox, Outcome, Scope, View};

use mailrs_client::settings::{ListDensity, ListLayout};

use crate::PenguinMail;
use crate::accounts::{self, MailboxKey};
use crate::categories::{CategoryBarData, CategoryKind};
use crate::error::FfiError;
use crate::events::{EngineEvent, EngineListener};
use crate::owner::{Owned, Preferences, TaskSpawner};

#[cfg(feature = "fake")]
mod held;

/// A thread, as Swift names it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Record)]
pub struct ThreadKey {
    pub account: i64,
    pub thread_id: String,
    /// The one message a row stands for when the list does not group
    /// conversations; None for the whole thread.
    pub message_id: Option<String>,
}

/// One of the seven colors a flag takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum FlagColorKind {
    Red,
    Orange,
    Yellow,
    Green,
    Blue,
    Purple,
    Gray,
}

impl From<FlagColor> for FlagColorKind {
    fn from(color: FlagColor) -> FlagColorKind {
        match color {
            FlagColor::Red => FlagColorKind::Red,
            FlagColor::Orange => FlagColorKind::Orange,
            FlagColor::Yellow => FlagColorKind::Yellow,
            FlagColor::Green => FlagColorKind::Green,
            FlagColor::Blue => FlagColorKind::Blue,
            FlagColor::Purple => FlagColorKind::Purple,
            FlagColor::Gray => FlagColorKind::Gray,
        }
    }
}

impl From<FlagColorKind> for FlagColor {
    fn from(kind: FlagColorKind) -> FlagColor {
        match kind {
            FlagColorKind::Red => FlagColor::Red,
            FlagColorKind::Orange => FlagColor::Orange,
            FlagColorKind::Yellow => FlagColor::Yellow,
            FlagColorKind::Green => FlagColor::Green,
            FlagColorKind::Blue => FlagColor::Blue,
            FlagColorKind::Purple => FlagColor::Purple,
            FlagColorKind::Gray => FlagColor::Gray,
        }
    }
}

/// A row's face: which of the palette's hues its initials sit on, the
/// initials, and the lower-cased address a photo or a logo is looked up by.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AvatarData {
    pub hue: u32,
    pub initials: String,
    pub face_email: Option<String>,
    /// DMARC passed for this row's mail: a logo may stand in for the face.
    pub dmarc_passed: bool,
}

/// What the sender checks add up to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ShieldKind {
    Full,
    Partial,
    Warning,
}

/// The shield on a row: its level, and the summary and one line a check,
/// for the tooltip and the screen reader.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ShieldData {
    pub level: ShieldKind,
    pub line: String,
}

/// A booking's line on a row.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct BookingLineData {
    /// The name of the mark's SF Symbol-like icon, which Swift maps.
    pub icon: String,
    pub kind: String,
    pub fact: String,
    /// What a screen reader says ahead of the row.
    pub spoken: String,
}

/// One row of the thread list. Rust words every line of it and decides
/// which marks show; Swift draws.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ThreadRow {
    pub account: i64,
    pub thread_id: String,
    /// Set when the row stands for one message, as it does when the list
    /// does not group conversations.
    pub message_id: Option<String>,
    /// The subject, or "(no subject)".
    pub subject: String,
    /// Who sent the newest message, or "Unknown sender".
    pub from: String,
    /// The preview as one paragraph, or the hour a held row goes at.
    pub snippet: String,
    /// The line the server sends a held row by, under the hour.
    pub note: Option<String>,
    /// How many lines of preview the row has; none means no preview.
    pub snippet_lines: u8,
    /// When the newest message came, in milliseconds since the epoch.
    pub date: i64,
    /// The date in words: the hour, "Yesterday", a weekday or a day.
    pub date_words: String,
    pub unread: bool,
    pub flagged: bool,
    /// The flag's color, for a flagged row.
    pub flag: Option<FlagColorKind>,
    pub attachments: bool,
    /// How many messages the thread holds.
    pub count: u32,
    /// Whose face the row shows: the recipient on a row named after who it
    /// went to, else the sender.
    pub person: String,
    pub person_email: String,
    /// What a screen reader says for the row.
    pub spoken: String,
    /// None while Show Avatars is off.
    pub avatar: Option<AvatarData>,
    pub vip: bool,
    /// Which of the account colors the row's dot has, with several accounts.
    pub account_dot: Option<u32>,
    /// Whose account the dot stands for, by the name the sidebar shows.
    pub account_name: Option<String>,
    pub muted: bool,
    pub invitation: bool,
    /// The wrapper's word, while the marks are on.
    pub protection: Option<String>,
    pub shield: Option<ShieldData>,
    pub booking: Option<BookingLineData>,
    /// A Send Later row: it shows no date of its own.
    pub scheduled: bool,
    /// A Send Later row the server holds.
    pub held: bool,
    pub outbox: bool,
    /// The buttons the row shows under the pointer, in the date's place.
    /// `PenguinMail::press_row` presses one.
    pub buttons: RowButtonsData,
}

/// Which of Move to Trash and Flag a row offers under the pointer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, uniffi::Record)]
pub struct RowButtonsData {
    pub trash: bool,
    pub flag: bool,
}

fn thread_row(row: ThreadSummary, context: &RowContext, mailbox: Option<&Mailbox>) -> ThreadRow {
    let shown = row::shown(&row, context);
    let buttons = mailbox.map_or_else(RowButtons::default, |mailbox| offered(mailbox, &row));
    ThreadRow {
        buttons: RowButtonsData {
            trash: buttons.trash,
            flag: buttons.flag,
        },
        account: row.account_id,
        outbox: mailrs_sync::mailbox::outbox_id(&row.id).is_some(),
        thread_id: row.id,
        message_id: row.message_id,
        subject: shown.subject,
        from: shown.from,
        snippet: shown.snippet,
        note: shown.note,
        snippet_lines: shown.snippet_lines,
        date: row.last_message_at,
        date_words: shown.date_words,
        unread: row.unread,
        flagged: row.starred,
        flag: shown.flag.map(FlagColorKind::from),
        attachments: row.has_attachments,
        count: u32::try_from(row.message_count).unwrap_or(0),
        person: shown.person,
        person_email: shown.person_email,
        spoken: shown.spoken,
        avatar: shown.avatar.map(|face| AvatarData {
            hue: u32::try_from(face.hue).unwrap_or(0),
            initials: face.initials,
            face_email: face.face_email,
            dmarc_passed: face.dmarc_passed,
        }),
        vip: shown.vip,
        account_dot: shown
            .account_dot
            .map(|index| u32::try_from(index).unwrap_or(0)),
        account_name: shown.account_name,
        muted: row.muted,
        invitation: row.invitation && shown.booking.is_none(),
        protection: shown.protection,
        shield: shown.shield.map(|(level, line)| ShieldData {
            level: match level {
                Level::Full => ShieldKind::Full,
                Level::Partial => ShieldKind::Partial,
                Level::Warning => ShieldKind::Warning,
            },
            line,
        }),
        booking: shown.booking.map(|line| BookingLineData {
            icon: line.icon.to_owned(),
            kind: line.kind,
            fact: line.fact,
            spoken: line.spoken,
        }),
        scheduled: row.scheduled,
        held: row.held,
    }
}

/// What a mailbox list sorts on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SortByKind {
    Date,
    /// By the newest message that came in, past the replies sent since.
    Received,
    From,
    Subject,
}

impl From<SortBy> for SortByKind {
    fn from(by: SortBy) -> SortByKind {
        match by {
            SortBy::Date => SortByKind::Date,
            SortBy::Received => SortByKind::Received,
            SortBy::From => SortByKind::From,
            SortBy::Subject => SortByKind::Subject,
        }
    }
}

impl From<SortByKind> for SortBy {
    fn from(by: SortByKind) -> SortBy {
        match by {
            SortByKind::Date => SortBy::Date,
            SortByKind::Received => SortBy::Received,
            SortByKind::From => SortBy::From,
            SortByKind::Subject => SortBy::Subject,
        }
    }
}

/// How a list is ordered: the field, and whether the order is the second
/// of its two.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct SortData {
    pub by: SortByKind,
    pub reversed: bool,
}

/// The quick conditions on a list, which hold together.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct ListFilterData {
    pub unread: bool,
    pub flagged: bool,
    pub attachments: bool,
}

/// What an empty list shows: its title, the name of the icon GTK draws
/// (Swift maps it to a symbol) and the line under the title.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct EmptyData {
    pub title: String,
    pub icon: String,
    pub description: String,
    /// An inbox with nothing in it, which a season dresses.
    pub inbox: bool,
}

/// What stands over a list of rows.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ListHeader {
    pub title: String,
    /// The line under the title, such as how many are unread.
    pub subtitle: Option<String>,
    /// The rows come in the sort's order, so the sort button works.
    pub sorted: bool,
    pub empty: EmptyData,
    /// Lines to tell the person, such as an account whose search failed.
    pub notices: Vec<String>,
}

/// One field of the sort menu with its two orders.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SortField {
    pub by: SortByKind,
    pub name: String,
    pub first: String,
    pub second: String,
}

/// The words of the list's sort menu and filter popover.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ListWords {
    pub sort_title: String,
    pub sort_by: String,
    pub order: String,
    pub cannot_sort: String,
    pub fields: Vec<SortField>,
    pub filter_title: String,
    pub filter_active_title: String,
    pub unread_only: String,
    pub flagged_only: String,
    pub with_attachments: String,
    pub match_all: String,
    pub clear_filters: String,
}

/// The words over the list, in the language the app is bound to.
#[uniffi::export]
pub fn list_words() -> ListWords {
    let filter = header::filter_words();
    ListWords {
        sort_title: gettext("Sort Messages"),
        sort_by: gettext("Sort By"),
        order: gettext("Order"),
        cannot_sort: header::cannot_sort(),
        fields: [SortBy::Date, SortBy::From, SortBy::Subject]
            .into_iter()
            .map(|by| {
                let [first, second] = header::order_names(by);
                SortField {
                    by: by.into(),
                    name: header::field_name(by),
                    first,
                    second,
                }
            })
            .collect(),
        filter_title: filter.title,
        filter_active_title: filter.active_title,
        unread_only: filter.unread,
        flagged_only: filter.flagged,
        with_attachments: filter.attachments,
        match_all: filter.match_all,
        clear_filters: filter.clear,
    }
}

/// What the reading pane says while several rows are selected.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SelectionData {
    pub title: String,
    pub any_unread: bool,
    pub all_flagged: bool,
    pub all_muted: bool,
    pub read_title: String,
    pub flag_title: String,
    pub mute_title: String,
}

impl From<selected::Many> for SelectionData {
    fn from(many: selected::Many) -> SelectionData {
        SelectionData {
            title: many.title,
            any_unread: many.any_unread,
            all_flagged: many.all_flagged,
            all_muted: many.all_muted,
            read_title: many.read_title,
            flag_title: many.flag_title,
            mute_title: many.mute_title,
        }
    }
}

/// Where a list's rows go. Swift implements it; every call comes on the
/// owner's thread, so an implementation hops to its own actor. Each call
/// says what the rows are now, so the list on screen never has to work
/// out what changed.
#[uniffi::export(with_foreign)]
pub trait ListSink: Send + Sync {
    /// The list takes up the mailbox a `show` named: what comes after this
    /// is that mailbox's. It comes once for every `show`, in their order,
    /// so a window that counts both drops what an earlier mailbox still had
    /// on its way.
    fn opening(&self);
    /// The first page of the mailbox, in place of every row, with the
    /// list's title. `more` says a next page follows.
    fn set_rows(&self, rows: Vec<ThreadRow>, title: String, more: bool);
    /// The next page, after the rows there.
    fn append(&self, rows: Vec<ThreadRow>, more: bool);
    /// Every row, as the list holds them now that some threads changed.
    fn replace(&self, rows: Vec<ThreadRow>);
    /// These rows left the mailbox. `next` is the row to open when the one
    /// the list was told is selected is among them, chosen as the GTK
    /// window does: the one after, or the one before when the reader was
    /// moving up and the setting follows their direction.
    fn drop_rows(&self, gone: Vec<ThreadKey>, next: Option<ThreadKey>);
    /// What stands over the page `set_rows` just gave: its subtitle, what
    /// an empty list says, and whether the sort applies.
    fn header(&self, header: ListHeader);
    /// A mailbox is on its way: the spinner in place of the rows.
    fn loading(&self);
    /// The last row of an inbox just left it, which a season marks with
    /// confetti.
    fn emptied(&self);
    /// Listing failed, in words for the person.
    fn failed(&self, reason: String);
    /// The list now shows `mailbox`: a search it started, or the mailbox
    /// it went back to when the search ended. Mail actions name it as the
    /// mailbox they were picked from.
    fn showing(&self, mailbox: MailboxKey);
}

/// Lets this crate's tests make a listing's answer arrive late: what
/// `listed` gives back is awaited after the core answered for `mailbox`
/// and before the run hears the answer. A search's stored rows are held
/// under its `Mailbox::Search`.
#[cfg(feature = "fake")]
pub trait Hold: Send + Sync {
    fn listed(&self, mailbox: &Mailbox) -> Option<futures::future::BoxFuture<'static, ()>>;
}

static NEXT_LIST: AtomicU64 = AtomicU64::new(0);

/// A thread list Swift has open. Dropping it closes the list.
#[derive(uniffi::Object)]
pub struct ListHandle {
    /// Weak, so an open list does not keep the core alive.
    mail: Weak<PenguinMail>,
    key: u64,
}

/// How dense the list's rows are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum DensityKind {
    Comfortable,
    Compact,
}

/// How the list looks, as the person set it: what a row's own words do not
/// carry.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ListLookData {
    pub density: DensityKind,
    /// How many lines of preview a row has, none to two.
    pub preview_lines: u8,
    pub show_avatars: bool,
    pub bold_unread: bool,
    pub bold_senders: bool,
    /// The list takes the whole window until a conversation opens.
    pub one_at_a_time: bool,
    /// The colors, as `#rrggbb`, that an avatar's hue and an account's dot
    /// index.
    pub palette: Vec<String>,
    /// The order the person chose.
    pub sort: SortData,
    /// A pull past the top of the list checks for mail.
    pub pull_to_check: bool,
}

#[uniffi::export]
impl PenguinMail {
    /// How the list looks, from Settings.
    pub async fn list_look(&self) -> Result<ListLookData, FfiError> {
        self.run(|owned| -> LocalBoxFuture<'static, ListLookData> {
            let settings = owned.settings.settings();
            Box::pin(async move {
                ListLookData {
                    density: match settings.list_density {
                        ListDensity::Comfortable => DensityKind::Comfortable,
                        ListDensity::Compact => DensityKind::Compact,
                    },
                    preview_lines: u8::try_from(settings.preview_lines.count()).unwrap_or(0),
                    show_avatars: settings.show_avatars,
                    bold_unread: settings.bold_unread,
                    bold_senders: settings.bold_senders,
                    one_at_a_time: settings.list_layout == ListLayout::FullWidth,
                    pull_to_check: settings.pull_to_refresh,
                    sort: SortData {
                        by: settings.list_sort.by.into(),
                        reversed: settings.list_sort.reversed,
                    },
                    palette: mailrs_client::format::PALETTE
                        .iter()
                        .map(|hex| (*hex).to_owned())
                        .collect(),
                }
            })
        })
        .await
    }

    /// Opens a thread list that hands its rows to `sink`. It lists
    /// nothing until a mailbox is shown.
    pub fn open_list(self: Arc<Self>, sink: Arc<dyn ListSink>) -> Arc<ListHandle> {
        self.open_list_with(sink, None)
    }
}

impl PenguinMail {
    /// [`PenguinMail::open_list`], with `hold` deciding when each listing's
    /// answer reaches the run, for this crate's tests.
    #[cfg(feature = "fake")]
    pub fn open_list_holding(
        mail: &Arc<PenguinMail>,
        sink: Arc<dyn ListSink>,
        hold: Arc<dyn Hold>,
    ) -> Arc<ListHandle> {
        Arc::clone(mail).open_list_with(sink, Some(hold))
    }

    fn open_list_with(
        self: Arc<Self>,
        sink: Arc<dyn ListSink>,
        hold: Option<Holding>,
    ) -> Arc<ListHandle> {
        let key = NEXT_LIST.fetch_add(1, Ordering::Relaxed);
        self.post(move |owned| {
            let list = OpenList::new(owned, sink, hold);
            owned.lists.borrow_mut().insert(key, Rc::clone(&list));
            list.start();
        });
        Arc::new(ListHandle {
            mail: Arc::downgrade(&self),
            key,
        })
    }
}

#[cfg(feature = "fake")]
type Holding = Arc<dyn Hold>;
#[cfg(not(feature = "fake"))]
type Holding = std::convert::Infallible;

#[uniffi::export]
impl ListHandle {
    /// Puts `mailbox` on screen and lists it.
    pub fn show(&self, mailbox: MailboxKey) {
        self.on_list(move |list| list.ask(Asked::Show(mailbox)));
    }

    /// Lists the next page, when there is one and none is on its way.
    pub fn more(&self) {
        self.on_list(|list| list.ask(Asked::More));
    }

    /// The inbox's category tabs, or none where the mailbox shows no bar.
    /// The tab Rust has chosen comes with them: a mailbox that has the
    /// other kind of bar moves to that bar's first tab, as the GTK window
    /// does, and lists again.
    pub async fn category_bar(&self) -> Result<Option<CategoryBarData>, FfiError> {
        let mail = self.mail.upgrade().ok_or(FfiError::Closed)?;
        let key = self.key;
        mail.run(
            move |owned| -> LocalBoxFuture<'static, Option<CategoryBarData>> {
                let list = owned.lists.borrow().get(&key).cloned();
                Box::pin(async move { list?.category_bar(&owned).await })
            },
        )
        .await
    }

    /// The reader chose a tab of the category bar.
    pub fn show_category(&self, category: CategoryKind) {
        self.on_list(move |list| {
            let category = category.into();
            list.run.change(|screen| screen.choose_category(category));
        });
    }

    /// Lists the mailbox on screen again, leaving its rows up until the
    /// new ones land.
    pub fn reload(&self) {
        self.on_list(|list| list.ask(Asked::Reload));
    }

    /// Says which row the reader has open, or none. `by_reader` is true
    /// when the reader moved to it, which tells the list which way they
    /// are going, and false when the window moved the selection itself.
    /// The list uses the direction to choose the row to open when this
    /// one leaves.
    pub fn selected(&self, key: Option<ThreadKey>, by_reader: bool) {
        self.on_list(move |list| list.shared.select(key, by_reader));
    }

    /// The search field's text changed to `text`, as the GTK window's
    /// search entry says: a pause in typing searches the mail on this
    /// computer, and from three letters on the servers too, in the
    /// account on screen or in every account when the mailbox spans
    /// them. Empty text puts the mailbox back. An answer for text since
    /// changed never reaches the sink.
    pub fn typed(&self, text: String) {
        self.on_list(move |list| list.ask(Asked::Typed(text)));
    }

    /// Enter in the search field: searches for `text` at once, as far as
    /// the servers.
    pub fn search(&self, text: String) {
        self.on_list(move |list| list.ask(Asked::Search(text)));
    }

    /// The quick conditions changed: the mailbox on screen lists again with
    /// them, and keeps them while the reader moves between mailboxes.
    pub fn set_filter(&self, filter: ListFilterData) {
        self.on_list(move |list| {
            list.ask(Asked::Filter(ListFilter {
                unread: filter.unread,
                flagged: filter.flagged,
                attachments: filter.attachments,
            }))
        });
    }

    /// The order changed: it is saved, as Preferences would, and the
    /// mailbox on screen lists again in it.
    pub fn set_sort(&self, sort: SortData) {
        let Some(mail) = self.mail.upgrade() else {
            return;
        };
        let key = self.key;
        mail.post(move |owned| {
            owned.change_settings(mailrs_client::settings::Change::ListSort(ListSort {
                by: sort.by.into(),
                reversed: sort.reversed,
            }));
            let list = owned.lists.borrow().get(&key).cloned();
            if let Some(list) = list {
                list.ask(Asked::Reload);
            }
        });
    }

    /// What the reading pane says while `keys` are selected: its title and
    /// what each button does.
    pub async fn selection(&self, keys: Vec<ThreadKey>) -> Result<SelectionData, FfiError> {
        let Some(mail) = self.mail.upgrade() else {
            return Err(FfiError::Closed);
        };
        let key = self.key;
        mail.run(move |owned| {
            let list = owned.lists.borrow().get(&key).cloned();
            Box::pin(async move {
                let rows: Vec<ThreadSummary> = match &list {
                    Some(list) => list
                        .shared
                        .rows
                        .borrow()
                        .iter()
                        .filter(|row| keys.contains(&key_of(row)))
                        .cloned()
                        .collect(),
                    None => Vec::new(),
                };
                let threading = owned.settings.settings().threading;
                selected::many(&rows, threading).into()
            })
        })
        .await
    }

    /// The day turned over: every row's date is worded again, so
    /// "Yesterday" does not go stale at midnight.
    pub fn day_changed(&self) {
        self.on_list(|list| {
            let rows = list.shared.rows.borrow().clone();
            if !rows.is_empty() {
                list.shared.sink.replace(list.shared.shown(rows));
            }
        });
    }

    /// What to offer under the search field for `text`: the subject, people
    /// it could be from or to, and labels it could name. Choosing one
    /// searches its `query`.
    pub async fn suggestions(&self, text: String) -> Result<Vec<SuggestionData>, FfiError> {
        let mail = self.mail.upgrade().ok_or(FfiError::Closed)?;
        mail.run(
            move |owned| -> LocalBoxFuture<'static, Vec<SuggestionData>> {
                Box::pin(async move {
                    let found = owned
                        .core
                        .read(|c| {
                            let people = mailrs_store::contacts::suggestions(c)?;
                            let mut labels = Vec::new();
                            for account in mailrs_store::accounts::list_accounts(c)? {
                                labels.extend(
                                    mailrs_client::rules::run::user_labels(
                                        mailrs_store::labels::list_labels(c, account.id)?,
                                    )
                                    .into_iter()
                                    .map(|l| l.name),
                                );
                            }
                            labels.sort();
                            labels.dedup();
                            Ok((people, labels))
                        })
                        .await
                        .unwrap_or_default();
                    mailrs_client::search::suggestions(&text, &found.0, &found.1)
                        .into_iter()
                        .map(|s| SuggestionData {
                            label: s.label,
                            query: s.query,
                        })
                        .collect()
                })
            },
        )
        .await
    }

    /// The search field closed: a search still out stops, and the mailbox
    /// the search started from comes back.
    pub fn end_search(&self) {
        self.on_list(|list| list.ask(Asked::EndSearch));
    }
}

/// One thing the search field offers while typing.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SuggestionData {
    /// What the list shows.
    pub label: String,
    /// The whole search to run when picked.
    pub query: String,
}

impl ListHandle {
    fn on_list(&self, job: impl FnOnce(&Rc<OpenList>) + Send + 'static) {
        let Some(mail) = self.mail.upgrade() else {
            return;
        };
        let key = self.key;
        mail.post(move |owned| {
            let list = owned.lists.borrow().get(&key).cloned();
            if let Some(list) = list {
                job(&list);
            }
        });
    }
}

impl Drop for ListHandle {
    fn drop(&mut self) {
        let Some(mail) = self.mail.upgrade() else {
            return;
        };
        let key = self.key;
        mail.post(move |owned| {
            owned.lists.borrow_mut().remove(&key);
        });
    }
}

/// What Swift asked a list for.
enum Asked {
    Show(MailboxKey),
    Filter(ListFilter),
    Typed(String),
    Search(String),
    EndSearch,
    More,
    Reload,
}

/// One open list on the owner: its run, and what both adapters share.
pub(crate) struct OpenList {
    run: Rc<ListingRun>,
    shared: Rc<Shared>,
    /// What Swift asked for before the accounts were first read, which a
    /// listing needs: kept in order until then. None once they were read.
    waiting: RefCell<Option<Vec<Asked>>>,
    /// The newest read of the accounts, so an older one that answers
    /// last changes nothing.
    reads: Cell<u64>,
    /// A read since the last one landed asked to list again.
    relist: Cell<bool>,
}

/// What the window holds in the GTK app, as both adapters read it.
struct Shared {
    core: Rc<Core>,
    settings: Rc<dyn Preferences>,
    sink: Arc<dyn ListSink>,
    /// Swift's listener, told when the sidebar's counts are stale.
    listener: Arc<dyn EngineListener>,
    tasks: TaskSpawner,
    /// The accounts with mail and their labels, in the sidebar's order.
    accounts: RefCell<Vec<(Account, Vec<Label>)>>,
    /// The rows Swift holds, in the list's order.
    rows: RefCell<Vec<ThreadSummary>>,
    /// What stands over those rows, as Swift last heard it, so a change of
    /// the unread count can send the header again.
    header: RefCell<Option<ListHeader>>,
    /// The quick conditions the reader chose, kept across mailboxes.
    filter: Cell<ListFilter>,
    /// The row the reader has open, as Swift last said.
    selection: RefCell<Option<ThreadKey>>,
    /// Which way the reader has been moving between rows.
    navigation: RefCell<Navigation>,
    /// The run, which says what the list shows once a search starts or
    /// ends. Weak, since the run holds this.
    run: RefCell<std::rc::Weak<ListingRun>>,
}

/// Where `key` stands among `rows`.
fn position_of(rows: &[ThreadSummary], key: Option<&ThreadKey>) -> Option<usize> {
    let key = key?;
    rows.iter().position(|row| key_of(row) == *key)
}

fn key_of(row: &ThreadSummary) -> ThreadKey {
    ThreadKey {
        account: row.account_id,
        thread_id: row.id.clone(),
        message_id: row.message_id.clone(),
    }
}

impl Shared {
    /// `rows`, worded for Swift with the settings and the accounts now.
    fn shown(&self, rows: Vec<ThreadSummary>) -> Vec<ThreadRow> {
        let settings = self.settings.settings();
        let context = RowContext {
            settings: &settings,
            now: chrono::Local::now(),
            several_accounts: self.accounts.borrow().len() > 1,
            // The Mac app draws no folder line yet.
            folders: None,
        };
        let mailbox = self.run.borrow().upgrade().map(|run| run.mailbox());
        rows.into_iter()
            .map(|row| thread_row(row, &context, mailbox.as_ref()))
            .collect()
    }

    /// Tells Swift that the inbox lost the last of its `before` rows.
    fn say_emptied(&self, before: usize) {
        let inbox = (self.header.borrow().as_ref()).is_some_and(|header| header.empty.inbox);
        if inbox_emptied(before == 0, self.rows.borrow().is_empty(), inbox) {
            self.sink.emptied();
        }
    }

    /// Where the open row is now: rows that arrived above it, or left, move
    /// it, and the direction the reader is going is read against that.
    fn reposition(&self) {
        let at = position_of(&self.rows.borrow(), self.selection.borrow().as_ref());
        self.navigation.borrow_mut().position = at;
    }

    fn select(&self, key: Option<ThreadKey>, by_reader: bool) {
        let position = key.as_ref().and_then(|key| {
            self.rows
                .borrow()
                .iter()
                .position(|row| key_of(row) == *key)
        });
        // Advancing the selection is not a navigation gesture.
        match by_reader {
            true => self.navigation.borrow_mut().selected(position),
            false => self.navigation.borrow_mut().position = position,
        }
        *self.selection.borrow_mut() = key;
    }

    /// The row to open once `gone` leave, when the open one is among them:
    /// the one below, or the one above when the reader was moving up and
    /// the setting says to follow their direction, and the other side at
    /// the end of the list. The rule is the GTK list's.
    fn next_after(&self, gone: &[ThreadKey]) -> Option<ThreadKey> {
        let selected = self.selection.borrow().clone()?;
        if !gone.contains(&selected) {
            return None;
        }
        let keys: Vec<ThreadKey> = self.rows.borrow().iter().map(key_of).collect();
        let hole = keys.iter().position(|key| *key == selected)?;
        let remaining: Vec<&ThreadKey> = keys.iter().filter(|key| !gone.contains(key)).collect();
        let at = keys[..hole]
            .iter()
            .filter(|key| !gone.contains(key))
            .count();
        let follow = self.settings.settings().follow_selection_direction;
        let backwards = follow && self.navigation.borrow().backwards;
        // The leaving rows count as one row in the list the rule reads.
        let chosen = neighbour(remaining.len() + 1, at, at, backwards)?;
        remaining
            .get(if chosen < at { chosen } else { chosen - 1 })
            .map(|key| (*key).clone())
    }
}

impl OpenList {
    /// Lists the mailbox on screen again, leaving its rows up until the
    /// new ones land.
    pub(crate) fn reload(&self) {
        self.ask(Asked::Reload);
    }

    /// The rows this list holds for `keys`, in the list's order.
    pub(crate) fn rows_for(&self, keys: &[ThreadKey]) -> Vec<ThreadSummary> {
        self.shared
            .rows
            .borrow()
            .iter()
            .filter(|row| keys.contains(&key_of(row)))
            .cloned()
            .collect()
    }

    /// Where to land when `gone` leave; see [`Shared::next_after`].
    pub(crate) fn next_after(&self, gone: &[ThreadKey]) -> Option<ThreadKey> {
        self.shared.next_after(gone)
    }
}

impl OpenList {
    /// Lists the mailbox on screen again from the servers.
    pub(crate) fn reload_remote(&self) {
        if self.waiting.borrow().is_none() {
            self.run.reload_remote();
        }
    }

    /// See [`ListHandle::category_bar`].
    async fn category_bar(&self, owned: &Rc<Owned>) -> Option<CategoryBarData> {
        if self.waiting.borrow().is_some() {
            return None;
        }
        let settings = owned.settings.settings();
        let mailbox = self.run.mailbox();
        let ids: Vec<AccountId> = self
            .shared
            .accounts
            .borrow()
            .iter()
            .map(|(account, _)| account.id)
            .collect();
        let pane = ListPane(Rc::clone(&self.shared));
        let bar =
            mailrs_client::offered::inbox_bar(settings.inbox_categories, &mailbox, &ids, |id| {
                pane.offers(id)
            })?;
        let current = self.run.category();
        let next = mailrs_client::offered::category_after(bar, current, settings.default_category);
        if next != current {
            self.run.change(|screen| screen.choose_category(next));
        }
        let view = accounts::view(&settings, Some(next));
        let lists = owned.core.lists();
        let shown = mailbox.clone();
        let counts = owned
            .core
            .call(async move { lists.cached_counts(&[], &shown, &view).await })
            .await
            .ok()?;
        Some(CategoryBarData {
            chips: mailrs_client::categories::chips(bar, &counts.categories)
                .into_iter()
                .map(Into::into)
                .collect(),
            selected: next.into(),
        })
    }

    fn new(owned: &Rc<Owned>, sink: Arc<dyn ListSink>, hold: Option<Holding>) -> Rc<OpenList> {
        let shared = Rc::new(Shared {
            core: Rc::clone(&owned.core),
            settings: Rc::clone(&owned.settings),
            sink,
            listener: Arc::clone(&owned.listener),
            tasks: owned.tasks.spawner(),
            accounts: RefCell::default(),
            rows: RefCell::default(),
            header: RefCell::default(),
            filter: Cell::default(),
            selection: RefCell::default(),
            navigation: RefCell::default(),
            run: RefCell::default(),
        });
        let clock = OwnerClock {
            core: Rc::clone(&owned.core),
            tasks: owned.tasks.spawner(),
        };
        let lists = CoreLists::new(Rc::clone(&owned.core), Rc::new(clock));
        let lists: Rc<dyn Lists> = match hold {
            #[cfg(feature = "fake")]
            Some(hold) => Rc::new(held::HeldLists { lists, hold }),
            _ => Rc::new(lists),
        };
        let category = owned.settings.settings().default_category;
        let run = Rc::new(ListingRun::new(
            category,
            Rc::new(ListPane(Rc::clone(&shared))),
            lists,
        ));
        *shared.run.borrow_mut() = Rc::downgrade(&run);
        Rc::new(OpenList {
            run,
            shared,
            waiting: RefCell::new(Some(Vec::new())),
            reads: Cell::new(0),
            relist: Cell::new(false),
        })
    }

    /// Reads the accounts, then does what Swift asked for meanwhile.
    fn start(self: &Rc<Self>) {
        self.read_accounts(false);
    }

    fn ask(&self, asked: Asked) {
        if let Some(waiting) = self.waiting.borrow_mut().as_mut() {
            waiting.push(asked);
            return;
        }
        match asked {
            Asked::Show(key) => {
                self.shared.sink.opening();
                let mailbox = key.mailbox(
                    &self.shared.accounts.borrow(),
                    &self.shared.settings.settings(),
                );
                self.run.change(|screen| Some(screen.show(mailbox, false)));
            }
            Asked::Typed(text) => self.run.typed(&text),
            Asked::Search(text) => self.run.entered(&text),
            Asked::EndSearch => self.run.search_bar_closed(),
            Asked::Filter(filter) => {
                if self.shared.filter.replace(filter) != filter {
                    self.run.reload();
                }
            }
            Asked::More => self.run.scrolled_to_end(),
            Asked::Reload => self.run.reload(),
        }
    }

    /// Hands an engine event to the run, as the GTK window does.
    pub(crate) fn heard(self: &Rc<Self>, event: &ChangeEvent) {
        if self.waiting.borrow().is_some() {
            // Nothing is listed yet, and the first read sees the change.
            return;
        }
        match event {
            // An account going offline and back changes the sidebar, not
            // the rows.
            ChangeEvent::AccountStateChanged { .. } => self.read_accounts(false),
            ChangeEvent::LabelsChanged { .. } => self.read_accounts(true),
            ChangeEvent::FilesChanged { .. } => {}
            ChangeEvent::ThreadsChanged {
                account_id,
                thread_ids,
            } => self.run.changed(
                thread_ids
                    .iter()
                    .map(|id| (*account_id, id.clone()))
                    .collect(),
            ),
            ChangeEvent::NewMail { .. } => self.run.everything(),
            ChangeEvent::LabelsPlaced { .. }
            | ChangeEvent::WriteFailed { .. }
            | ChangeEvent::WaitingOnGmail { .. }
            | ChangeEvent::ArchiveMade { .. } => {}
        }
    }

    /// Brings the list in line after `cause`, as the GTK window's
    /// `after_mail` does for its own: what [`Aftermath`] says the store's
    /// change events leave stale. Answers it, for what the owner does
    /// once for every list; None while nothing is listed yet.
    pub(crate) fn after_mail(
        self: &Rc<Self>,
        cause: Cause,
        outcome: &Outcome,
    ) -> Option<Aftermath> {
        if self.waiting.borrow().is_some() {
            return None;
        }
        let after = Aftermath::of(cause, &self.run.mailbox(), outcome);
        let done = &outcome.done;
        if after.drop_rows {
            ListPane(Rc::clone(&self.shared)).drop_rows(done);
        }
        if after.read {
            ListPane(Rc::clone(&self.shared)).show_read(done);
        }
        if after.prune {
            self.run.prune(done.to_vec());
        }
        if after.relist_remote {
            self.shared.core.forget_remote();
            self.run.reload_remote();
        }
        if after.refresh {
            self.run.everything();
        }
        Some(after)
    }

    /// The mailbox on screen.
    pub(crate) fn mailbox(&self) -> Mailbox {
        self.run.mailbox()
    }

    /// Lists the mailbox on screen again.
    pub(crate) fn everything(self: &Rc<Self>) {
        if self.waiting.borrow().is_none() {
            self.run.everything();
        }
    }

    /// The accounts, or how the sidebar shows them, changed. The order
    /// they are listed in and the settings a listing reads may be new, so
    /// the mailbox on screen lists again.
    pub(crate) fn accounts_changed(self: &Rc<Self>) {
        self.read_accounts(true);
    }

    /// Reads the accounts and their labels and lets the run know which
    /// are still there, as the GTK window's `read_accounts` does. With
    /// `relist`, the mailbox on screen lists again.
    fn read_accounts(self: &Rc<Self>, relist: bool) {
        let read = self.reads.get() + 1;
        self.reads.set(read);
        self.relist.set(self.relist.get() || relist);
        let this = Rc::clone(self);
        self.shared.tasks.spawn(Box::pin(async move {
            let settings = this.shared.settings.settings();
            let answer = accounts::read(&this.shared.core, &settings).await;
            if this.reads.get() != read {
                return;
            }
            match answer {
                Ok(read) => this.accounts_read(read),
                Err(err) => {
                    tracing::warn!(error = %err, "could not read the accounts for a list");
                    // A list still waiting lists with what it has.
                    this.ready();
                }
            }
        }));
    }

    fn accounts_read(self: &Rc<Self>, read: accounts::Read) {
        let relist = self.relist.replace(false);
        self.run
            .accounts_live(&read.every.iter().map(|account| account.id).collect());
        accounts::carry_words(&read.every, &self.shared.settings.settings());
        let labels: HashSet<(AccountId, String)> = read
            .mail
            .iter()
            .flat_map(|(account, labels)| labels.iter().map(|l| (account.id, l.id.clone())))
            .collect();
        self.run.mailboxes_live(&labels);
        let still = mailrs_client::listing::on_screen::still_there(&self.run.mailbox(), &read.mail);
        *self.shared.accounts.borrow_mut() = read.mail;
        if self.waiting.borrow().is_some() {
            return self.ready();
        }
        match self.run.transition(|screen| screen.accounts_read(still)) {
            // Showing the inbox lists it.
            Some(redraw) => self.run.carry(redraw),
            None if relist => self.run.reload(),
            None => {}
        }
    }

    /// The accounts were read once: what Swift asked for runs now, in
    /// the order it asked.
    fn ready(&self) {
        let Some(waiting) = self.waiting.borrow_mut().take() else {
            return;
        };
        for asked in waiting {
            self.ask(asked);
        }
    }
}

/// The list, as the listing run reads and changes it. Reads answer from
/// what the list holds; changes go to the sink.
struct ListPane(Rc<Shared>);

impl ListPane {
    fn accounts(&self) -> Vec<Account> {
        self.0
            .accounts
            .borrow()
            .iter()
            .map(|(account, _)| account.clone())
            .collect()
    }

    fn offers(&self, account_id: AccountId) -> mailrs_sync::Offers {
        let running = self.0.core.account(account_id);
        mailrs_client::offered::offers_for(running.as_ref().map(|sync| sync.services()))
    }

    /// Draws the rows of `read` as read, where they stand.
    fn show_read(&self, read: &[Target]) {
        let mut changed = false;
        let held = {
            let mut held = self.0.rows.borrow_mut();
            for row in held.iter_mut().filter(|row| row.unread) {
                if read.iter().any(|target| covers(target, row)) {
                    row.unread = false;
                    changed = true;
                }
            }
            held.clone()
        };
        if changed {
            self.0.sink.replace(self.0.shown(held));
        }
    }
}

impl Pane for ListPane {
    fn scope(&self) -> Scope {
        Scope::of_mail_accounts(&self.accounts())
    }

    fn view(&self, mailbox: &Mailbox, category: Category) -> View {
        let settings = self.0.settings.settings();
        let ids: Vec<AccountId> = self.accounts().iter().map(|a| a.id).collect();
        let splits =
            mailrs_client::offered::inbox_bar(settings.inbox_categories, mailbox, &ids, |id| {
                self.offers(id)
            })
            .is_some();
        let mut view = accounts::view(&settings, splits.then_some(category));
        view.filter = self.0.filter.get();
        view
    }

    fn follows(&self, mailbox: &Mailbox) -> Option<(AccountId, String)> {
        // A folder on an account whose mail sits in one mailbox at a time
        // is followed once listed, as in the GTK window.
        match mailbox {
            Mailbox::Label {
                account_id,
                label_id,
                ..
            } if !self.offers(*account_id).labels => Some((*account_id, label_id.clone())),
            _ => None,
        }
    }

    fn loaded(&self) -> Loaded {
        Loaded::rows(&self.0.rows.borrow())
    }

    fn redraw(&self, redraw: &Redraw) {
        // Another mailbox, or another shape of the same one: its rows
        // are not there yet. The GTK window keeps the old rows up for the
        // moment a stored mailbox takes; Swift is told outright.
        if redraw.leave && redraw.list.is_some() {
            self.loading();
        }
        // The GTK window moves its sidebar's row, or clears it for a
        // search; Swift hears the mailbox the run now shows.
        if redraw.sidebar.is_some() {
            let run = self.0.run.borrow().upgrade();
            if let Some(key) = run.and_then(|run| MailboxKey::of(&run.mailbox())) {
                self.0.sink.showing(key);
            }
        }
    }

    fn refreshing(&self, _refresh: &Refresh) {
        // The GTK window reads its counts again whenever the store's
        // changes list it again; Swift reads them when told they are
        // stale. The changes reach the open conversations themselves.
        self.0.listener.changed(EngineEvent::CountsStale);
    }

    fn set_rows(&self, listing: Listing) {
        // Whether a next page follows, which `more` lists. The GTK list
        // shows its More button on a narrower rule, but asks for the next
        // page on scrolling whenever there is one.
        let more = listing.more;
        // A new mailbox starts without a direction, as the GTK list does.
        *self.0.navigation.borrow_mut() = Navigation::default();
        // Another mailbox cleared the rows on its way in, so rows here are
        // this one's.
        let before = self.0.rows.replace(listing.rows.clone()).len();
        let header = ListHeader {
            title: listing.title.clone(),
            subtitle: (!listing.subtitle.is_empty()).then(|| listing.subtitle.clone()),
            sorted: listing.sorted,
            empty: EmptyData {
                title: listing.empty.title.clone(),
                icon: listing.empty.icon.to_owned(),
                description: listing.empty.description.clone(),
                inbox: is_inbox_zero(&listing.empty.title),
            },
            notices: listing.notices.clone(),
        };
        self.0
            .sink
            .set_rows(self.0.shown(listing.rows), listing.title, more);
        *self.0.header.borrow_mut() = Some(header.clone());
        self.0.sink.header(header);
        self.0.say_emptied(before);
    }

    fn append(&self, listing: Listing) {
        let more = listing.more;
        self.0
            .rows
            .borrow_mut()
            .extend(listing.rows.iter().cloned());
        self.0.sink.append(self.0.shown(listing.rows), more);
    }

    fn replace(&self, changed: &[Named], fresh: Vec<ThreadSummary>, _title: &str, subtitle: &str) {
        // As the GTK list does: the changed threads' rows go, and their
        // fresh rows go in where the list's order puts them.
        let sort = self.0.settings.settings().list_sort;
        let before = self.0.rows.borrow().len();
        let held = {
            let mut held = self.0.rows.borrow_mut();
            held.retain(|row| {
                !changed
                    .iter()
                    .any(|(account_id, id)| *account_id == row.account_id && *id == row.id)
            });
            for row in fresh {
                let at = held.partition_point(|kept| sort.cmp(kept, &row).is_lt());
                held.insert(at, row);
            }
            held.clone()
        };
        self.0.reposition();
        self.0.sink.replace(self.0.shown(held));
        // The unread count under the title moves with the rows: a thread
        // read, or one that arrived, changes it without a new first page.
        let subtitle = (!subtitle.is_empty()).then(|| subtitle.to_owned());
        let moved = self.0.header.borrow_mut().as_mut().and_then(|header| {
            (header.subtitle != subtitle).then(|| {
                header.subtitle = subtitle;
                header.clone()
            })
        });
        if let Some(header) = moved {
            self.0.sink.header(header);
        }
        self.0.say_emptied(before);
    }

    fn drop_rows(&self, gone: &[Target]) {
        // Chosen before the rows go, while the open one still has its place.
        let leaving: Vec<ThreadKey> = gone
            .iter()
            .map(|target| ThreadKey {
                account: target.account_id,
                thread_id: target.thread_id.clone(),
                message_id: target.message_id.clone(),
            })
            .collect();
        let next = self.0.next_after(&leaving);
        let before = self.0.rows.borrow().len();
        self.0
            .rows
            .borrow_mut()
            .retain(|row| !gone.contains(&Target::from_row(row)));
        self.0.reposition();
        self.0.sink.drop_rows(leaving, next);
        self.0.say_emptied(before);
    }

    fn preview_arrived(&self, _target: &Target, _text: &str) {
        // Swift asks for no previews yet.
    }

    fn loading(&self) {
        self.0.rows.borrow_mut().clear();
        self.0.sink.loading();
    }

    fn select(&self, _revealed: Revealed) {
        // Nothing opens a thread from outside the native window yet.
    }

    fn failed(&self, err: &anyhow::Error) {
        self.0.sink.failed(with_reason(
            &gettext("Could not load mail: {reason}"),
            err,
            &[],
        ));
    }
}

/// The owner's main loop, as the listing run's and the thread run's
/// clock: waits run on the core's runtime, and work starts among the
/// owner's tasks.
#[derive(Clone)]
pub(crate) struct OwnerClock {
    pub(crate) core: Rc<Core>,
    pub(crate) tasks: TaskSpawner,
}

impl Clock for OwnerClock {
    fn sleep(&self, time: Duration) -> LocalBoxFuture<'static, ()> {
        let timer = self
            .core
            .runtime()
            .spawn(async move { tokio::time::sleep(time).await });
        Box::pin(async move {
            let _ = timer.await;
        })
    }

    fn spawn(&self, work: LocalBoxFuture<'static, ()>) {
        self.tasks.spawn(work);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str) -> ThreadSummary {
        ThreadSummary {
            account_id: 1,
            id: id.into(),
            ..Default::default()
        }
    }

    fn key(id: &str) -> ThreadKey {
        ThreadKey {
            account: 1,
            thread_id: id.into(),
            message_id: None,
        }
    }

    #[test]
    fn navigation_follows_a_row_that_arrived_above() {
        let key = key("b");
        let before = [row("a"), row("b")];
        assert_eq!(position_of(&before, Some(&key)), Some(1));
        let after = [row("new"), row("a"), row("b")];
        assert_eq!(position_of(&after, Some(&key)), Some(2));
        let gone = [row("a")];
        assert_eq!(position_of(&gone, Some(&key)), None);
        assert_eq!(position_of(&after, None), None);
    }
}
