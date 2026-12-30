//! The calendar list and the mini month, as plain data: what each account's
//! row says, which calendars hide under Hidden Calendars, what a row's menu
//! offers, and how the mini month's days look. The account's offers and its
//! consent decide all of it, not a widget; the window and the Mac app draw
//! what this says.

use std::collections::{HashMap, HashSet};

use chrono::{Datelike, Days, NaiveDate};
use mailrs_domain::calendar::list;
use mailrs_domain::calendar::{Access, Calendar};
use mailrs_domain::translate::{date_locale, fill, gettext};
use mailrs_domain::{Account, AccountId, AccountState, Provider};
use mailrs_store::services::Miss;
use mailrs_sync::{Missing, Offers, Withheld};

use super::range::{Range, ViewKind};

/// How far an account's calendars reach into the sidebar, worked out
/// from what its provider offers and what its own consent withheld.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CalendarReach {
    /// Every calendar the account offers.
    Calendars(Vec<Calendar>),
    /// The primary calendar only: the person granted `calendar.events`
    /// but not the list scope.
    PrimaryOnly(Vec<Calendar>),
    /// The person left the calendar scope unticked, or has never been
    /// asked: no calendars, a line saying so, and Grant Access.
    Withheld,
    /// The provider keeps no calendar Penguin Mail can reach, with the
    /// reason from `offered::reason`.
    NotOffered(String),
    /// A Gmail account that holds no calendar token yet, or whose token
    /// Google refused: a line saying so and Connect.
    NotConnected,
}

/// One account's row in the calendar list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidebarAccount {
    pub id: AccountId,
    pub address: String,
    pub reach: CalendarReach,
    /// The calendars the person took off the list, which the "Hidden
    /// Calendars" menu at its foot offers to put back.
    pub hidden: Vec<Calendar>,
    /// Whether the account lets the list change (`Offers::calendar_list`).
    /// When it does not, the rows keep Hide from the List and lose Color,
    /// Rename, Delete and Unsubscribe, and Add Calendar skips the account.
    pub changeable: bool,
    /// Whether the account subscribes to calendars by address and adds
    /// holiday calendars (`Offers::subscriptions`). When it does not, Add
    /// Calendar offers only New Calendar and the rows lose Unsubscribe.
    pub subscribes: bool,
    pub provider: Provider,
    /// Added for its calendar and contacts beside a mail account at the
    /// same address.
    pub mail_off: bool,
    pub state: AccountState,
    /// Why a subscription's last read failed, by calendar id. The rows
    /// carry a quiet mark and the reason.
    pub problems: HashMap<String, String>,
}

impl SidebarAccount {
    /// The holder of the calendars subscribed to by link, which the list
    /// shows as its own group rather than as an account.
    pub fn is_feeds(&self) -> bool {
        self.provider == Provider::Feeds
    }

    /// What the account's heading says: its address, or for the holder of
    /// subscriptions, their group's name.
    pub fn title(&self) -> String {
        match self.is_feeds() {
            true => gettext("Subscriptions"),
            false => self.address.clone(),
        }
    }

    /// The account holds calendars and no mail. The mail sidebar has no
    /// heading for it, so its heading here carries Sign In Again and
    /// Remove Account.
    pub fn calendar_only(&self) -> bool {
        !self.provider.serves_mail() || self.mail_off
    }

    /// A calendar account whose server stopped taking its password: the
    /// calendars the copy still holds stay listed, with a line saying so
    /// and Sign In Again under them. A mail account in that state is asked
    /// in the mail window.
    pub fn needs_sign_in(&self) -> bool {
        self.calendar_only() && self.state == AccountState::NeedsReauth
    }

    /// A calendar account one of whose servers shows a certificate nobody
    /// accepted, asked here for the same reason.
    pub fn needs_certificate(&self) -> bool {
        self.calendar_only() && self.state == AccountState::NeedsCertificate
    }
}

/// The sidebar's rows from each account's provider offers, its own
/// consent, and the calendars the local copy actually holds for it. An
/// account not yet started passes `Offers::EVERYTHING`/`Withheld::NONE`
/// (`offered::offers_for`/`withheld_for`), so it reads as `Calendars`
/// until a read says otherwise, as every other feature treats an
/// account before it starts.
pub fn sidebar_accounts(
    accounts: &[(Account, Offers, Withheld, Vec<Calendar>)],
    missed: impl Fn(AccountId) -> Option<Miss>,
) -> Vec<SidebarAccount> {
    accounts
        .iter()
        .map(|(account, offers, withheld, calendars)| {
            let reach = if crate::offered::calendar_link(account, *offers).shows_connect() {
                CalendarReach::NotConnected
            } else if !offers.calendar {
                CalendarReach::NotOffered(crate::offered::reason(
                    account,
                    Missing::Calendar,
                    missed(account.id),
                ))
            } else if withheld.calendar {
                CalendarReach::Withheld
            } else if withheld.calendar_list {
                CalendarReach::PrimaryOnly(calendars.clone())
            } else {
                CalendarReach::Calendars(calendars.clone())
            };
            SidebarAccount {
                id: account.id,
                address: account.email.clone(),
                reach,
                hidden: Vec::new(),
                changeable: offers.calendar_list,
                subscribes: offers.subscriptions,
                provider: account.provider,
                mail_off: account.mail_off,
                // The state follows the calendar; the contacts beside it
                // can wait on a certificate of their own.
                state: match account.state {
                    AccountState::NeedsReauth => AccountState::NeedsReauth,
                    _ if crate::certificate::waits(account) => AccountState::NeedsCertificate,
                    state => state,
                },
                problems: HashMap::new(),
            }
        })
        .collect()
}

/// Puts on each account why its subscriptions' last reads failed, from
/// the copy's `problems` by account and calendar.
pub fn with_problems(
    mut rows: Vec<SidebarAccount>,
    problems: &HashMap<AccountId, HashMap<String, String>>,
) -> Vec<SidebarAccount> {
    for row in &mut rows {
        row.problems = problems.get(&row.id).cloned().unwrap_or_default();
    }
    rows
}

/// Moves each calendar in `unlisted`, by account, from the list to the
/// account's hidden calendars. The list stays in its own order.
pub fn take_off_the_list(
    mut rows: Vec<SidebarAccount>,
    unlisted: &HashMap<AccountId, HashSet<String>>,
) -> Vec<SidebarAccount> {
    for row in &mut rows {
        let Some(ids) = unlisted.get(&row.id) else {
            continue;
        };
        if let CalendarReach::Calendars(list) | CalendarReach::PrimaryOnly(list) = &mut row.reach {
            let (hidden, kept) = std::mem::take(list)
                .into_iter()
                .partition(|calendar| ids.contains(&calendar.id));
            *list = kept;
            row.hidden = hidden;
        }
    }
    rows
}

/// Whether an account keeps its heading in the list: not once every
/// calendar it has is off the list, since the heading would stand over
/// nothing. Hidden Calendars still brings them back. A calendar account
/// keeps its heading all the same: Sign In Again and Remove Account are
/// nowhere else.
pub fn shows_heading(account: &SidebarAccount) -> bool {
    // The subscriptions' group has nothing to say without a subscription.
    if account.is_feeds() {
        return match &account.reach {
            CalendarReach::Calendars(list) | CalendarReach::PrimaryOnly(list) => {
                !list.is_empty() || !account.hidden.is_empty()
            }
            _ => false,
        };
    }
    account.calendar_only()
        || !matches!(&account.reach, CalendarReach::Calendars(list) if list.is_empty() && !account.hidden.is_empty())
}

/// Whether `change` alters what the next-event card at the foot of the
/// mail sidebar shows: which calendars count, or their colour. A choice
/// that opens a dialog changes nothing yet.
pub fn redraws_next_event(change: &ListChange) -> bool {
    matches!(
        change,
        ListChange::Shown { .. } | ListChange::Listed { .. } | ListChange::Color { .. }
    )
}

/// One item of a calendar row's menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowItem {
    Hide,
    Color,
    Rename,
    Delete,
    Unsubscribe,
    /// Read a subscription again now.
    Refresh,
}

/// What a calendar row's menu offers: hiding and a colour for every
/// calendar, and renaming and deleting for one the account owns
/// ([`list::allows`]), and unsubscribing for one it does not own.
/// Whether the account granted the permission for
/// them is asked when the person picks one, so an item that needs it
/// says why rather than going missing.
pub fn row_menu(calendar: &Calendar, changeable: bool, subscribes: bool) -> Vec<RowItem> {
    let mut items = vec![RowItem::Hide];
    if !changeable {
        return items;
    }
    let allows = list::allows(calendar);
    items.push(RowItem::Color);
    if allows.rename {
        items.push(RowItem::Rename);
    }
    if allows.delete {
        items.push(RowItem::Delete);
    }
    if allows.unsubscribe && subscribes {
        items.push(RowItem::Unsubscribe);
    }
    if calendar.access == Access::Feed {
        items.push(RowItem::Refresh);
    }
    items
}

/// The accounts Add Calendar offers, with their addresses: every one
/// whose calendars the sidebar lists.
pub fn adding_accounts(rows: &[SidebarAccount]) -> Vec<(AccountId, String)> {
    rows.iter()
        .filter(|row| row.changeable && !row.is_feeds())
        .filter(|row| {
            matches!(
                row.reach,
                CalendarReach::Calendars(_) | CalendarReach::PrimaryOnly(_)
            )
        })
        .map(|row| (row.id, row.address.clone()))
        .collect()
}

/// How many calendars every account together took off the list.
pub fn hidden_count(rows: &[SidebarAccount]) -> usize {
    rows.iter().map(|row| row.hidden.len()).sum()
}

/// The first and last day the grid shows, for the mini month's band: a
/// week's seven days, or a view of days' own. A single day gets no band, since the selected day
/// already marks it, and nor does a month, which the mini month itself
/// already shows; a band over all of it said nothing.
pub fn in_view(kind: ViewKind, day: NaiveDate) -> Option<(NaiveDate, NaiveDate)> {
    match kind {
        ViewKind::Day | ViewKind::Agenda | ViewKind::Month => None,
        ViewKind::Week | ViewKind::Days(_) => {
            let range = Range::around(kind, day);
            Some((
                range.first,
                range.first + Days::new(u64::from(range.days) - 1),
            ))
        }
    }
}

/// How one mini month day looks. `today` fills it with the accent,
/// `selected` rings it, and a day `in_view` sits on the faint band, which
/// rounds off at `band_start` and `band_end`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DayLook {
    pub today: bool,
    pub selected: bool,
    pub outside: bool,
    pub in_view: bool,
    pub band_start: bool,
    pub band_end: bool,
}

/// How `date`, in `column` of the mini month (0 to 6), looks while the
/// month starting on `month` shows, the view sits on `selected`, and the
/// grid shows `band` ([`in_view`]). The band rounds off where the range
/// starts or ends and at each row's edges.
pub fn day_look(
    date: NaiveDate,
    column: usize,
    today: NaiveDate,
    selected: NaiveDate,
    month: NaiveDate,
    band: Option<(NaiveDate, NaiveDate)>,
) -> DayLook {
    let in_view = band.is_some_and(|(first, last)| (first..=last).contains(&date));
    DayLook {
        today: date == today,
        selected: date == selected,
        outside: date.month() != month.month() || date.year() != month.year(),
        in_view,
        band_start: in_view && (column == 0 || band.is_some_and(|(first, _)| first == date)),
        band_end: in_view && (column == 6 || band.is_some_and(|(_, last)| last == date)),
    }
}

/// The accounts whose invitations "Waiting for your answer" lists: those
/// whose provider offers a calendar the person has not withheld. The
/// copy keeps an account's events after it withdraws the calendar
/// permission, and a card for one of them would lead to an event the
/// person cannot answer here.
pub fn waiting_accounts(accounts: &[(Account, Offers, Withheld)]) -> Vec<AccountId> {
    accounts
        .iter()
        .filter(|(_, offers, withheld)| offers.calendar && !withheld.calendar)
        .map(|(account, _, _)| account.id)
        .collect()
}

/// The first day, on or before `day`, of the week
/// [`crate::locale_time::week_start_weekday`] starts: the mini month's
/// own copy of `range::week_start_of` (private there).
pub fn week_start_of(day: NaiveDate) -> NaiveDate {
    mailrs_domain::calendar::week::week_start_on_or_before(
        day,
        crate::locale_time::week_start_weekday(),
    )
}

/// The 1st of the month `step` months from the one `month` falls in, for
/// the mini month's arrows. Counted from the month shown, not from the
/// grid's first cell, which sits in the month before whenever the 1st is
/// not a Monday.
pub fn adjacent_month(month: NaiveDate, step: i32) -> NaiveDate {
    let first = month.with_day(1).unwrap_or(month);
    let moved = match step >= 0 {
        true => first.checked_add_months(chrono::Months::new(step.unsigned_abs())),
        false => first.checked_sub_months(chrono::Months::new(step.unsigned_abs())),
    };
    moved.unwrap_or(first)
}

/// How many weeks the mini month shows for the month starting on
/// `first`: only those holding one of its days, as the mockup draws
/// September 2026 in five rows.
pub fn weeks_shown(first: NaiveDate) -> usize {
    let last = adjacent_month(first, 1) - Days::new(1);
    let days = (last - week_start_of(first)).num_days() as usize + 1;
    days.div_ceil(7)
}

/// "M", "T", "W", … for the mini month's weekday row, starting on
/// [`crate::locale_time::week_start_weekday`], from a known Monday so
/// the locale's own weekday names decide the letter.
pub fn weekday_initials() -> Vec<String> {
    let monday = NaiveDate::from_ymd_opt(2024, 1, 1).expect("2024-01-01 is a Monday");
    mailrs_domain::calendar::week::week_columns(crate::locale_time::week_start_weekday())
        .into_iter()
        .map(|day| {
            (monday + Days::new(u64::from(day.num_days_from_monday())))
                .format_localized(&gettext("%a"), date_locale())
                .to_string()
                .chars()
                .next()
                .map(|c| c.to_string())
                .unwrap_or_default()
        })
        .collect()
}

/// What Add Calendar adds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddKind {
    /// A new calendar the account owns.
    New,
    /// A calendar someone publishes at an address.
    Subscribe,
    /// A public holiday calendar.
    Holidays,
}

/// What the person chose in the calendar list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListChange {
    Birthdays(bool),
    /// Showed or hid the tasks with a date.
    Tasks(bool),
    /// Ticked or unticked a calendar's check.
    Shown {
        account: AccountId,
        calendar: String,
        shown: bool,
    },
    /// Took a calendar off the list, or put it back.
    Listed {
        account: AccountId,
        calendar: String,
        listed: bool,
    },
    /// Gave a calendar a colour of its own, or `None` for the provider's.
    Color {
        account: AccountId,
        calendar: String,
        color: Option<String>,
    },
    /// Muted a calendar's event reminders, or turned them back on.
    Muted {
        account: AccountId,
        calendar: String,
        muted: bool,
    },
    /// Folded an account's calendars under its heading, or opened them.
    Folded {
        address: String,
        folded: bool,
    },
    /// Asked to rename a calendar, which opens a dialog.
    Rename {
        account: AccountId,
        calendar: String,
    },
    /// Asked to delete a calendar, which asks first.
    Delete {
        account: AccountId,
        calendar: String,
    },
    /// Asked to unsubscribe from a calendar, which asks first.
    Unsubscribe {
        account: AccountId,
        calendar: String,
    },
    /// Asked to add a calendar to an account, which opens a dialog.
    Add {
        account: AccountId,
        kind: AddKind,
    },
    /// Asked to read a subscription again now.
    Refresh {
        account: AccountId,
        calendar: String,
    },
    /// Asked to subscribe to a calendar by its link, which opens a dialog.
    /// It belongs to no account.
    Link,
}

/// What a screen reader hears after a calendar's name: its account's
/// address, and for one the account only reads, that it does. One string
/// with the address in it, so a translator can place it.
pub fn calendar_detail(address: &str, writable: bool) -> String {
    match writable {
        true => address.to_string(),
        false => fill(
            &gettext("{address}. You can only read this calendar"),
            &[("address", address)],
        ),
    }
}

/// What a screen reader hears after the name of `calendar` in `account`'s
/// list. A subscription by link says it is one, and why its last read
/// failed when it did.
pub fn row_detail(account: &SidebarAccount, calendar: &Calendar) -> String {
    match (calendar.access, account.problems.get(&calendar.id)) {
        (Access::Feed, Some(why)) => fill(
            &gettext("Subscription. You can only read this calendar. {reason}"),
            &[("reason", why)],
        ),
        (Access::Feed, None) => gettext("Subscription. You can only read this calendar"),
        _ => calendar_detail(&account.address, calendar.access.can_write()),
    }
}

/// What Add Calendar's item for a calendar link says.
pub fn link_title() -> String {
    gettext("Subscribe to Calendar Link…")
}

/// The heading over the calendar link in Add Calendar: a link belongs to
/// no account, and says so once accounts' own items stand above it.
pub fn link_heading(adding: usize) -> Option<String> {
    (adding > 0).then(|| gettext("Without an Account"))
}

/// One Connect button on the empty calendar page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectOffer {
    pub account: AccountId,
    /// "Connect dana@example.com".
    pub title: String,
}

/// The page that stands in for the grid while no account reaches a
/// calendar: a Connect button for each Gmail account whose calendar waits
/// for the person, then a calendar link and Add Calendar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmptyCalendar {
    pub title: String,
    pub body: String,
    pub connect: Vec<ConnectOffer>,
    /// "Subscribe to Calendar Link…".
    pub link: String,
    /// With nothing to connect, the link is the button to press.
    pub link_suggested: bool,
    /// "Add Calendar", which adds a calendar account.
    pub add: String,
}

/// The empty page for `accounts`, or none while any account reaches a
/// calendar.
pub fn empty_page(accounts: &[(Account, Offers, Withheld)]) -> Option<EmptyCalendar> {
    let connect = crate::offered::no_calendar(accounts)?;
    let (title, body) = match connect.is_empty() {
        true => (
            gettext("No Calendars Yet"),
            gettext("Subscribe to a public calendar by its link, or add a calendar account."),
        ),
        false => (
            gettext("Connect your Google calendar"),
            gettext("Your browser opens once so you can allow it."),
        ),
    };
    Some(EmptyCalendar {
        title,
        body,
        link_suggested: connect.is_empty(),
        connect: connect
            .into_iter()
            .map(|(account, address)| ConnectOffer {
                account,
                title: fill(&gettext("Connect {account}"), &[("account", &address)]),
            })
            .collect(),
        link: link_title(),
        add: gettext("Add Calendar"),
    })
}

/// What Add Calendar offers an account: a new calendar, and a
/// subscription and the holiday calendars where the provider takes them.
pub fn add_items(subscribes: bool) -> Vec<AddKind> {
    match subscribes {
        true => vec![AddKind::New, AddKind::Subscribe, AddKind::Holidays],
        false => vec![AddKind::New],
    }
}

// ---- The sidebar as data ----------------------------------------------

/// One day of the mini month.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MiniDay {
    pub day: NaiveDate,
    pub number: u32,
    pub in_month: bool,
    pub today: bool,
    /// The day the page is on.
    pub picked: bool,
    /// Under the week the grid shows.
    pub in_view: bool,
    pub busy: bool,
    pub spoken: String,
}

/// The mini month: only the weeks that hold the month's days.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mini {
    /// "December 2026".
    pub title: String,
    /// The first of the month shown.
    pub month: NaiveDate,
    pub weekdays: Vec<String>,
    pub days: Vec<MiniDay>,
}

/// The mini month of the month that holds `month`, marking `picked` (the
/// day the page is on), the week in view `band` and the days with events.
pub fn mini_month(
    month: NaiveDate,
    picked: NaiveDate,
    band: Option<(NaiveDate, NaiveDate)>,
    today: NaiveDate,
    busy_days: &HashSet<NaiveDate>,
) -> Mini {
    let first = month.with_day(1).unwrap_or(month);
    let start = week_start_of(first);
    let days = (0..weeks_shown(first) * 7)
        .map(|index| {
            let day = start + Days::new(index as u64);
            let look = day_look(day, index % 7, today, picked, first, band);
            let busy = busy_days.contains(&day);
            MiniDay {
                day,
                number: day.day(),
                in_month: !look.outside,
                today: look.today,
                picked: look.selected,
                in_view: look.in_view,
                busy,
                spoken: crate::calendar_words::mini_day_words(day, busy),
            }
        })
        .collect();
    Mini {
        title: first
            .format_localized(&gettext("%B %Y"), date_locale())
            .to_string(),
        month: first,
        weekdays: weekday_initials(),
        days,
    }
}

/// What an account's calendars need from the person before they show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FixKind {
    Connect,
    GrantAccess,
    SignInAgain,
    ReviewCertificate,
}

/// A button under an account's calendars.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fix {
    pub kind: FixKind,
    pub title: String,
    /// What a screen reader says: the title alone names no account.
    pub spoken: String,
}

/// One entry of a calendar row's menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemKind {
    Hide,
    MuteReminders,
    Color,
    Rename,
    Delete,
    Unsubscribe,
    /// Read a subscription by link again now.
    Refresh,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuItem {
    pub kind: ItemKind,
    pub title: String,
    /// Reminders are muted: the entry says Unmute.
    pub checked: bool,
}

/// One calendar in the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarRow {
    pub account: AccountId,
    pub calendar: String,
    pub name: String,
    /// What a screen reader says after the name.
    pub detail: String,
    pub color: String,
    pub shown: bool,
    pub muted: bool,
    /// Why a subscription's last read failed: a quiet mark on the row.
    pub problem: Option<String>,
    pub menu: Vec<MenuItem>,
}

/// One account's part of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountList {
    pub account: AccountId,
    pub address: String,
    /// What the heading says: the address, or "Subscriptions" for the
    /// calendars subscribed to by link.
    pub title: String,
    /// Whether the account has a heading: not once every calendar is off
    /// the list.
    pub heading: bool,
    pub folded: bool,
    pub line: Option<String>,
    pub fix: Option<Fix>,
    pub calendar_only: bool,
    pub rows: Vec<CalendarRow>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HiddenCalendar {
    pub account: AccountId,
    pub calendar: String,
    /// "Show Holidays".
    pub title: String,
}

/// What Add Calendar offers one account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddAccount {
    pub account: AccountId,
    pub address: String,
    pub kinds: Vec<AddKind>,
}

/// One color a calendar can take, by its hex, with its name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColorChoice {
    pub hex: String,
    pub name: String,
}

/// The whole calendar sidebar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sidebar {
    pub mini: Mini,
    pub accounts: Vec<AccountList>,
    pub birthdays: bool,
    /// "Hidden Calendars", while any calendar is off the list.
    pub hidden_title: Option<String>,
    pub hidden: Vec<HiddenCalendar>,
    pub add: Vec<AddAccount>,
    /// Add Calendar's item for a calendar link, which needs no account.
    pub link_title: String,
    /// The heading over it, when accounts' own items stand above it.
    pub link_heading: Option<String>,
    pub colors: Vec<ColorChoice>,
    pub original_color: String,
}

/// What a row's menu says, from what [`row_menu`] offers.
fn menu_items(calendar: &Calendar, account: &SidebarAccount, muted: bool) -> Vec<MenuItem> {
    let offered = row_menu(calendar, account.changeable, account.subscribes);
    let mut items = vec![
        MenuItem {
            kind: ItemKind::Hide,
            title: gettext("Hide from the List"),
            checked: false,
        },
        MenuItem {
            kind: ItemKind::MuteReminders,
            title: match muted {
                true => gettext("Unmute Reminders"),
                false => gettext("Mute Reminders"),
            },
            checked: muted,
        },
    ];
    for (item, kind, title) in [
        (RowItem::Color, ItemKind::Color, gettext("Color")),
        (RowItem::Refresh, ItemKind::Refresh, gettext("Refresh")),
        (RowItem::Rename, ItemKind::Rename, gettext("Rename…")),
        (RowItem::Delete, ItemKind::Delete, gettext("Delete…")),
        (
            RowItem::Unsubscribe,
            ItemKind::Unsubscribe,
            gettext("Unsubscribe…"),
        ),
    ] {
        if offered.contains(&item) {
            items.push(MenuItem {
                kind,
                title,
                checked: false,
            });
        }
    }
    items
}

fn fix_of(kind: FixKind, title: String, account: &str) -> Fix {
    let spoken = match kind {
        FixKind::Connect => fill(
            &gettext("Connect the calendar for {account}"),
            &[("account", account)],
        ),
        FixKind::GrantAccess => fill(
            &gettext("Grant Access for {account}"),
            &[("account", account)],
        ),
        FixKind::SignInAgain => fill(
            &gettext("Sign in again to {account}"),
            &[("account", account)],
        ),
        FixKind::ReviewCertificate => crate::certificate::banner_title(account),
    };
    Fix {
        kind,
        title,
        spoken,
    }
}

/// The sidebar the accounts, the mini month and the settings call for.
/// `folded` holds the lower-case addresses whose calendars are folded,
/// `muted` the keys of [`crate::settings::muted_key`].
pub fn sidebar(
    accounts: &[SidebarAccount],
    mini: Mini,
    folded: &HashSet<String>,
    muted: &HashSet<String>,
    birthdays: bool,
) -> Sidebar {
    // The subscriptions are no account's, so their group closes the list.
    let ordered = accounts
        .iter()
        .filter(|a| !a.is_feeds())
        .chain(accounts.iter().filter(|a| a.is_feeds()));
    let lists = ordered
        .map(|account| {
            let (calendars, line, mut fix) = match &account.reach {
                CalendarReach::Calendars(list) => (list.as_slice(), None, None),
                CalendarReach::PrimaryOnly(list) => (
                    list.as_slice(),
                    None,
                    Some(fix_of(
                        FixKind::GrantAccess,
                        gettext("Grant Access to show shared calendars"),
                        &account.address,
                    )),
                ),
                CalendarReach::Withheld => (
                    [].as_slice(),
                    Some(gettext("Penguin Mail cannot see this account's calendars")),
                    Some(fix_of(
                        FixKind::GrantAccess,
                        gettext("Grant Access"),
                        &account.address,
                    )),
                ),
                CalendarReach::NotOffered(reason) => ([].as_slice(), Some(reason.clone()), None),
                CalendarReach::NotConnected => (
                    [].as_slice(),
                    Some(gettext("Not connected")),
                    Some(fix_of(
                        FixKind::Connect,
                        gettext("Connect"),
                        &account.address,
                    )),
                ),
            };
            let mut line = line;
            if account.needs_sign_in() {
                line = Some(gettext("The server refused the password"));
                fix = Some(fix_of(
                    FixKind::SignInAgain,
                    gettext("Sign In Again"),
                    &account.address,
                ));
            } else if account.needs_certificate() {
                line = Some(crate::certificate::waiting_line());
                fix = Some(fix_of(
                    FixKind::ReviewCertificate,
                    gettext("Review Certificate"),
                    &account.address,
                ));
            }
            let rows = calendars
                .iter()
                .map(|calendar| {
                    let is_muted =
                        muted.contains(&crate::settings::muted_key(account.id, &calendar.id));
                    CalendarRow {
                        account: account.id,
                        calendar: calendar.id.clone(),
                        name: calendar.name.clone(),
                        detail: row_detail(account, calendar),
                        color: calendar.color.clone(),
                        shown: calendar.shown,
                        muted: is_muted,
                        problem: account.problems.get(&calendar.id).cloned(),
                        menu: menu_items(calendar, account, is_muted),
                    }
                })
                .collect();
            AccountList {
                account: account.id,
                address: account.address.clone(),
                title: account.title(),
                heading: shows_heading(account),
                folded: folded.contains(&account.address.to_lowercase()),
                line,
                fix,
                // The subscriptions' group has no account to sign in to
                // or remove.
                calendar_only: account.calendar_only() && !account.is_feeds(),
                rows,
            }
        })
        .collect();
    let hidden: Vec<HiddenCalendar> = accounts
        .iter()
        .flat_map(|account| {
            account.hidden.iter().map(|calendar| HiddenCalendar {
                account: account.id,
                calendar: calendar.id.clone(),
                title: fill(&gettext("Show {calendar}"), &[("calendar", &calendar.name)]),
            })
        })
        .collect();
    let adding = adding_accounts(accounts);
    let link_heading = link_heading(adding.len());
    let add = adding
        .into_iter()
        .map(|(account, address)| AddAccount {
            kinds: add_items(accounts.iter().any(|a| a.id == account && a.subscribes)),
            account,
            address,
        })
        .collect();
    Sidebar {
        mini,
        accounts: lists,
        birthdays,
        hidden_title: (!hidden.is_empty()).then(|| gettext("Hidden Calendars")),
        hidden,
        add,
        link_title: link_title(),
        link_heading,
        colors: crate::format::LABEL_COLORS
            .iter()
            .enumerate()
            .map(|(index, (hex, _))| ColorChoice {
                hex: (*hex).to_string(),
                name: crate::format::label_color_name(index),
            })
            .collect(),
        original_color: gettext("Original Color"),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use mailrs_domain::calendar::Access;
    use mailrs_domain::{AccountState, Provider};

    use super::*;

    fn account(id: AccountId, email: &str) -> Account {
        Account {
            mail_off: false,
            id,
            email: email.into(),
            state: AccountState::Ok,
            provider: Provider::Gmail,
            provider_name: None,
        }
    }

    fn imap(id: AccountId, email: &str) -> Account {
        Account {
            provider: Provider::Imap,
            ..account(id, email)
        }
    }

    fn calendar(id: &str) -> Calendar {
        Calendar {
            id: id.into(),
            name: id.into(),
            color: "#3584e4".into(),
            access: Access::Owner,
            shown: true,
            ..Calendar::default()
        }
    }

    #[test]
    fn the_mini_month_shows_only_the_weeks_that_hold_the_month() {
        crate::locale_time::set_first_weekday_for_test(chrono::Weekday::Mon);
        let d = |y, m, day| NaiveDate::from_ymd_opt(y, m, day).unwrap();
        // September 2026 starts on a Tuesday and ends on a Wednesday.
        assert_eq!(weeks_shown(d(2026, 9, 1)), 5);
        // August 2026 starts on a Saturday: six weeks.
        assert_eq!(weeks_shown(d(2026, 8, 1)), 6);
        // February 2027 starts on a Monday and has 28 days.
        assert_eq!(weeks_shown(d(2027, 2, 1)), 4);
    }

    #[test]
    fn the_weekday_row_starts_on_the_locales_own_first_weekday() {
        crate::locale_time::set_first_weekday_for_test(chrono::Weekday::Sun);
        assert_eq!(weekday_initials(), vec!["S", "M", "T", "W", "T", "F", "S"]);
        crate::locale_time::set_first_weekday_for_test(chrono::Weekday::Mon);
        assert_eq!(weekday_initials(), vec!["M", "T", "W", "T", "F", "S", "S"]);
    }

    #[test]
    fn the_mini_month_arrows_reach_the_first_of_the_next_and_previous_month() {
        let d = |y, m, day| NaiveDate::from_ymd_opt(y, m, day).unwrap();
        // The grid of October 2026 starts on Monday 28 September, which
        // must not pull the arrows a month further back.
        assert_eq!(adjacent_month(d(2026, 10, 14), -1), d(2026, 9, 1));
        assert_eq!(adjacent_month(d(2026, 10, 31), 1), d(2026, 11, 1));
        assert_eq!(adjacent_month(d(2026, 12, 5), 1), d(2027, 1, 1));
    }

    #[test]
    fn a_fully_granted_account_lists_every_calendar() {
        let rows = sidebar_accounts(
            &[(
                account(1, "dana@example.com"),
                Offers::EVERYTHING,
                Withheld::NONE,
                vec![calendar("primary"), calendar("team")],
            )],
            |_| None,
        );
        assert_eq!(
            rows,
            vec![SidebarAccount {
                id: 1,
                address: "dana@example.com".into(),
                reach: CalendarReach::Calendars(vec![calendar("primary"), calendar("team")]),
                hidden: Vec::new(),
                changeable: true,
                subscribes: true,
                provider: Provider::Gmail,
                mail_off: false,
                state: AccountState::Ok,
                problems: HashMap::new(),
            }]
        );
    }

    #[test]
    fn a_calendar_account_carries_the_account_menu_and_says_when_it_needs_to_sign_in() {
        let calendar_account = |id, name| Account {
            provider: Provider::CalDav,
            ..account(id, name)
        };
        let refused = |account| Account {
            state: AccountState::NeedsReauth,
            ..account
        };
        let row = |account, held: &str| {
            (
                account,
                Offers::EVERYTHING,
                Withheld::NONE,
                vec![calendar(held)],
            )
        };
        let rows = sidebar_accounts(
            &[
                row(refused(account(1, "dana@example.com")), "primary"),
                row(calendar_account(4, "dana@cloud.example.org"), "family"),
                row(
                    refused(calendar_account(5, "robin@cloud.example.org")),
                    "personal",
                ),
            ],
            |_| None,
        );
        assert_eq!(
            rows.iter()
                .map(SidebarAccount::calendar_only)
                .collect::<Vec<_>>(),
            [false, true, true]
        );
        assert_eq!(
            rows.iter()
                .map(SidebarAccount::needs_sign_in)
                .collect::<Vec<_>>(),
            [false, false, true],
            "the mail window asks a mail account"
        );
        // What the copy holds stays on the list, to show or hide as before.
        assert_eq!(
            rows[2].reach,
            CalendarReach::Calendars(vec![calendar("personal")])
        );
        let unlisted = HashMap::from([(5, HashSet::from(["personal".to_string()]))]);
        let hidden = take_off_the_list(rows, &unlisted);
        assert_eq!(hidden[2].reach, CalendarReach::Calendars(Vec::new()));
        assert_eq!(hidden[2].hidden, vec![calendar("personal")]);
        assert!(shows_heading(&hidden[2]), "Sign In Again stays reachable");
    }

    #[test]
    fn a_calendar_account_whose_contacts_wait_for_a_review_is_drawn_again() {
        use mailrs_sync::certificate::{Part, note, settle};
        // Which certificates wait is kept for the whole process.
        const ID: i64 = 78_001;
        let read = || {
            let account = Account {
                provider: Provider::CalDav,
                ..account(ID, "dana@cloud.example.org")
            };
            let held = vec![calendar("family")];
            sidebar_accounts(
                &[(account, Offers::EVERYTHING, Withheld::NONE, held)],
                |_| None,
            )
        };
        let before = read();
        let issue = mailrs_tls::CertIssue {
            host: "book.example.org".into(),
            port: 443,
            der: vec![1],
            reason: mailrs_tls::Reason::UnknownIssuer,
            pinned: None,
        };
        note(ID, Part::Contacts, std::sync::Arc::new(issue));
        let waiting = read();
        assert!(waiting[0].needs_certificate());
        assert_ne!(waiting, before, "the sidebar redraws a list that changed");
        settle(ID, Part::Contacts);
        assert_eq!(read(), before);
    }

    #[test]
    fn an_account_that_withheld_the_calendar_shows_no_calendars() {
        let withheld = Withheld {
            calendar: true,
            ..Withheld::NONE
        };
        let rows = sidebar_accounts(
            &[(
                account(1, "dana@example.com"),
                Offers::EVERYTHING,
                withheld,
                vec![calendar("primary")],
            )],
            |_| None,
        );
        assert_eq!(rows[0].reach, CalendarReach::Withheld);
    }

    #[test]
    fn an_account_that_withheld_only_the_list_keeps_its_primary() {
        let withheld = Withheld {
            calendar_list: true,
            ..Withheld::NONE
        };
        let rows = sidebar_accounts(
            &[(
                account(1, "dana@example.com"),
                Offers::EVERYTHING,
                withheld,
                vec![calendar("primary")],
            )],
            |_| None,
        );
        assert_eq!(
            rows[0].reach,
            CalendarReach::PrimaryOnly(vec![calendar("primary")])
        );
    }

    #[test]
    fn an_imap_account_names_why_it_has_no_calendars() {
        let offers = Offers {
            calendar: false,
            ..Offers::EVERYTHING
        };
        let rows = sidebar_accounts(
            &[(
                imap(1, "dana@fastmail.example"),
                offers,
                Withheld::NONE,
                Vec::new(),
            )],
            |_| None,
        );
        assert_eq!(
            rows[0].reach,
            CalendarReach::NotOffered(crate::offered::reason(
                &imap(1, "dana@fastmail.example"),
                Missing::Calendar,
                None
            ))
        );
    }

    #[test]
    fn a_gmail_account_without_a_calendar_token_asks_to_connect() {
        let offers = Offers {
            calendar: false,
            ..Offers::EVERYTHING
        };
        let rows = sidebar_accounts(
            &[(
                account(1, "maria.costa@gmail.com"),
                offers,
                Withheld::NONE,
                Vec::new(),
            )],
            |_| None,
        );
        assert_eq!(rows[0].reach, CalendarReach::NotConnected);
    }

    #[test]
    fn an_account_not_started_yet_reads_as_fully_granted() {
        let rows = sidebar_accounts(
            &[(
                account(1, "dana@example.com"),
                crate::offered::offers_for(None),
                crate::offered::withheld_for(None),
                Vec::new(),
            )],
            |_| None,
        );
        assert_eq!(rows[0].reach, CalendarReach::Calendars(Vec::new()));
    }

    fn listed_ids(reach: &CalendarReach) -> Vec<String> {
        match reach {
            CalendarReach::Calendars(list) | CalendarReach::PrimaryOnly(list) => {
                list.iter().map(|c| c.id.clone()).collect()
            }
            _ => Vec::new(),
        }
    }

    #[test]
    fn a_calendar_taken_off_the_list_moves_to_hidden_calendars() {
        let rows = sidebar_accounts(
            &[(
                account(1, "dana@example.com"),
                Offers::EVERYTHING,
                Withheld::NONE,
                vec![calendar("primary"), calendar("holidays")],
            )],
            |_| None,
        );
        let unlisted = HashMap::from([(1, HashSet::from(["holidays".to_string()]))]);
        let rows = take_off_the_list(rows, &unlisted);
        assert_eq!(listed_ids(&rows[0].reach), vec!["primary"]);
        assert_eq!(rows[0].hidden, vec![calendar("holidays")]);
    }

    #[test]
    fn an_account_with_nothing_unlisted_hides_nothing() {
        let rows = sidebar_accounts(
            &[(
                account(1, "dana@example.com"),
                Offers::EVERYTHING,
                Withheld::NONE,
                vec![calendar("primary")],
            )],
            |_| None,
        );
        let rows = take_off_the_list(rows, &HashMap::new());
        assert_eq!(listed_ids(&rows[0].reach), vec!["primary"]);
        assert!(rows[0].hidden.is_empty());
    }

    #[test]
    fn hidden_calendars_list_every_accounts_own() {
        let rows = sidebar_accounts(
            &[
                (
                    account(1, "dana@example.com"),
                    Offers::EVERYTHING,
                    Withheld::NONE,
                    vec![calendar("a")],
                ),
                (
                    account(2, "d.reyes@uni.example"),
                    Offers::EVERYTHING,
                    Withheld::NONE,
                    vec![calendar("b")],
                ),
            ],
            |_| None,
        );
        let unlisted = HashMap::from([
            (1, HashSet::from(["a".to_string()])),
            (2, HashSet::from(["b".to_string()])),
        ]);
        let rows = take_off_the_list(rows, &unlisted);
        assert_eq!(hidden_count(&rows), 2);
    }

    #[test]
    fn an_account_with_every_calendar_hidden_loses_its_heading() {
        let rows = sidebar_accounts(
            &[(
                account(1, "dana@example.com"),
                Offers::EVERYTHING,
                Withheld::NONE,
                vec![calendar("primary")],
            )],
            |_| None,
        );
        let rows = take_off_the_list(
            rows,
            &HashMap::from([(1, HashSet::from(["primary".to_string()]))]),
        );
        assert!(!shows_heading(&rows[0]));
        assert_eq!(
            hidden_count(&rows),
            1,
            "Hidden Calendars still brings it back"
        );
    }

    #[test]
    fn a_calendar_account_with_every_calendar_hidden_keeps_its_heading() {
        let dana = Account {
            provider: Provider::CalDav,
            ..account(4, "dana@cloud.example.org")
        };
        let rows = sidebar_accounts(
            &[(
                dana,
                Offers::EVERYTHING,
                Withheld::NONE,
                vec![calendar("family")],
            )],
            |_| None,
        );
        let rows = take_off_the_list(
            rows,
            &HashMap::from([(4, HashSet::from(["family".to_string()]))]),
        );
        assert_eq!(hidden_count(&rows), 1);
        assert!(
            shows_heading(&rows[0]),
            "Sign In Again and Remove Account are nowhere else"
        );
    }

    #[test]
    fn an_account_with_a_calendar_left_keeps_its_heading() {
        let rows = sidebar_accounts(
            &[(
                account(1, "dana@example.com"),
                Offers::EVERYTHING,
                Withheld::NONE,
                vec![calendar("primary"), calendar("team")],
            )],
            |_| None,
        );
        let rows = take_off_the_list(
            rows,
            &HashMap::from([(1, HashSet::from(["team".to_string()]))]),
        );
        assert!(shows_heading(&rows[0]));
    }

    #[test]
    fn an_account_not_synced_yet_keeps_its_heading() {
        let rows = sidebar_accounts(
            &[(
                account(1, "dana@example.com"),
                Offers::EVERYTHING,
                Withheld::NONE,
                Vec::new(),
            )],
            |_| None,
        );
        assert!(shows_heading(&rows[0]));
    }

    #[test]
    fn a_change_to_what_shows_or_its_colour_redraws_the_next_event() {
        let (account, calendar) = (1, "team".to_string());
        assert!(redraws_next_event(&ListChange::Color {
            account,
            calendar: calendar.clone(),
            color: None
        }));
        assert!(redraws_next_event(&ListChange::Listed {
            account,
            calendar: calendar.clone(),
            listed: false
        }));
        assert!(redraws_next_event(&ListChange::Shown {
            account,
            calendar,
            shown: false
        }));
        assert!(!redraws_next_event(&ListChange::Folded {
            address: "dana@example.com".into(),
            folded: true
        }));
    }

    #[test]
    fn an_owned_calendar_can_be_renamed_and_deleted_from_its_menu() {
        assert_eq!(
            row_menu(&calendar("team"), true, true),
            [
                RowItem::Hide,
                RowItem::Color,
                RowItem::Rename,
                RowItem::Delete
            ]
        );
    }

    #[test]
    fn a_subscription_by_link_offers_refresh_rename_and_unsubscribe_but_never_delete() {
        let mut feed = calendar("feed");
        feed.access = Access::Feed;
        let items = row_menu(&feed, true, true);
        for item in [RowItem::Refresh, RowItem::Rename, RowItem::Unsubscribe] {
            assert!(items.contains(&item), "{item:?}");
        }
        assert!(!items.contains(&RowItem::Delete));
    }

    #[test]
    fn the_subscriptions_group_shows_only_while_it_holds_a_calendar() {
        let group = |list: Vec<Calendar>| SidebarAccount {
            id: 9,
            address: "holder".into(),
            reach: CalendarReach::Calendars(list),
            hidden: Vec::new(),
            changeable: true,
            subscribes: true,
            provider: Provider::Feeds,
            mail_off: false,
            state: AccountState::Ok,
            problems: HashMap::new(),
        };
        assert!(!shows_heading(&group(Vec::new())));
        assert!(shows_heading(&group(vec![calendar("feed")])));
        assert_eq!(group(Vec::new()).title(), "Subscriptions");
        assert!(adding_accounts(&[group(vec![calendar("feed")])]).is_empty());
    }

    #[test]
    fn the_primary_calendar_is_renamed_but_never_deleted() {
        let primary = Calendar {
            primary: true,
            ..calendar("primary")
        };
        assert_eq!(
            row_menu(&primary, true, true),
            [RowItem::Hide, RowItem::Color, RowItem::Rename]
        );
    }

    #[test]
    fn a_subscribed_or_shared_calendar_offers_unsubscribe_in_place_of_delete() {
        for access in [Access::Reader, Access::Writer, Access::FreeBusy] {
            let other = Calendar {
                access,
                ..calendar("fixtures")
            };
            assert_eq!(
                row_menu(&other, true, true),
                [RowItem::Hide, RowItem::Color, RowItem::Unsubscribe],
                "{access:?}"
            );
        }
    }

    #[test]
    fn an_account_that_cannot_change_its_list_keeps_hide_and_nothing_else() {
        for access in [Access::Owner, Access::Reader] {
            let held = Calendar {
                access,
                ..calendar("team")
            };
            assert_eq!(row_menu(&held, false, true), [RowItem::Hide], "{access:?}");
        }
    }

    #[test]
    fn calendars_are_not_added_to_an_account_that_cannot_change_its_list() {
        let fixed = Offers {
            calendar_list: false,
            ..Offers::EVERYTHING
        };
        let rows = sidebar_accounts(
            &[
                (
                    account(1, "dana@example.com"),
                    Offers::EVERYTHING,
                    Withheld::NONE,
                    vec![calendar("primary")],
                ),
                (
                    account(2, "ana@outlook.example"),
                    fixed,
                    Withheld::NONE,
                    vec![calendar("primary")],
                ),
            ],
            |_| None,
        );
        assert_eq!(
            adding_accounts(&rows),
            [(1, "dana@example.com".to_string())]
        );
    }

    #[test]
    fn a_read_only_calendar_says_its_address_and_that_it_only_reads() {
        assert_eq!(
            calendar_detail("dana@example.com", true),
            "dana@example.com"
        );
        assert_eq!(
            calendar_detail("dana@example.com", false),
            "dana@example.com. You can only read this calendar"
        );
    }

    #[test]
    fn add_calendar_offers_subscriptions_only_where_the_provider_takes_them() {
        assert_eq!(
            add_items(true),
            [AddKind::New, AddKind::Subscribe, AddKind::Holidays]
        );
        assert_eq!(add_items(false), [AddKind::New]);
    }

    #[test]
    fn an_account_with_no_subscriptions_offers_no_unsubscribe() {
        let other = Calendar {
            access: Access::Reader,
            ..calendar("team")
        };
        assert_eq!(
            row_menu(&other, true, false),
            [RowItem::Hide, RowItem::Color]
        );
    }

    #[test]
    fn calendars_are_added_to_accounts_that_have_a_calendar() {
        let rows = sidebar_accounts(
            &[
                (
                    account(1, "dana@example.com"),
                    Offers::EVERYTHING,
                    Withheld::NONE,
                    vec![calendar("primary")],
                ),
                (
                    account(2, "old@example.com"),
                    Offers::EVERYTHING,
                    Withheld {
                        calendar_list: true,
                        ..Withheld::NONE
                    },
                    vec![calendar("primary")],
                ),
                (
                    account(3, "no@example.com"),
                    Offers::EVERYTHING,
                    Withheld {
                        calendar: true,
                        ..Withheld::NONE
                    },
                    vec![],
                ),
                (
                    imap(4, "imap@example.com"),
                    Offers {
                        calendar: false,
                        ..Offers::EVERYTHING
                    },
                    Withheld::NONE,
                    vec![],
                ),
            ],
            |_| None,
        );
        assert_eq!(
            adding_accounts(&rows),
            [
                (1, "dana@example.com".to_string()),
                (2, "old@example.com".to_string())
            ]
        );
    }

    #[test]
    fn a_choice_that_only_opens_a_dialog_redraws_nothing() {
        let (account, calendar) = (1, "team".to_string());
        assert!(!redraws_next_event(&ListChange::Rename {
            account,
            calendar: calendar.clone()
        }));
        assert!(!redraws_next_event(&ListChange::Delete {
            account,
            calendar
        }));
        assert!(!redraws_next_event(&ListChange::Add {
            account,
            kind: AddKind::Holidays
        }));
    }

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    #[test]
    fn the_week_in_view_runs_from_the_week_start_for_seven_days() {
        crate::locale_time::set_first_weekday_for_test(chrono::Weekday::Mon);
        assert_eq!(
            in_view(ViewKind::Week, d(2026, 9, 30)),
            Some((d(2026, 9, 28), d(2026, 10, 4)))
        );
    }

    #[test]
    fn a_month_marks_no_band_since_the_mini_month_already_shows_it() {
        assert_eq!(in_view(ViewKind::Month, d(2026, 9, 30)), None);
    }

    #[test]
    fn a_single_day_marks_no_band() {
        assert_eq!(in_view(ViewKind::Day, d(2026, 9, 30)), None);
    }

    #[test]
    fn today_and_the_selected_day_read_apart() {
        let look = day_look(
            d(2026, 9, 29),
            1,
            d(2026, 9, 23),
            d(2026, 9, 29),
            d(2026, 9, 1),
            None,
        );
        assert!(look.selected && !look.today);
        let look = day_look(
            d(2026, 9, 23),
            2,
            d(2026, 9, 23),
            d(2026, 9, 29),
            d(2026, 9, 1),
            None,
        );
        assert!(look.today && !look.selected);
    }

    #[test]
    fn a_day_outside_the_month_shown_is_outside() {
        let look = day_look(
            d(2026, 8, 31),
            0,
            d(2026, 9, 23),
            d(2026, 9, 23),
            d(2026, 9, 1),
            None,
        );
        assert!(look.outside);
    }

    #[test]
    fn the_band_rounds_off_at_the_ends_of_the_week_in_view() {
        let week = Some((d(2026, 9, 28), d(2026, 10, 4)));
        let first = day_look(
            d(2026, 9, 28),
            0,
            d(2026, 9, 23),
            d(2026, 9, 30),
            d(2026, 9, 1),
            week,
        );
        assert!(first.in_view && first.band_start && !first.band_end);
        let middle = day_look(
            d(2026, 9, 30),
            2,
            d(2026, 9, 23),
            d(2026, 9, 30),
            d(2026, 9, 1),
            week,
        );
        assert!(middle.in_view && !middle.band_start && !middle.band_end);
        let last = day_look(
            d(2026, 10, 4),
            6,
            d(2026, 9, 23),
            d(2026, 9, 30),
            d(2026, 9, 1),
            week,
        );
        assert!(last.in_view && last.band_end);
        let after = day_look(
            d(2026, 10, 5),
            0,
            d(2026, 9, 23),
            d(2026, 9, 30),
            d(2026, 9, 1),
            week,
        );
        assert!(!after.in_view);
    }

    #[test]
    fn a_month_band_rounds_off_at_each_rows_edges() {
        let month = Some((d(2026, 9, 1), d(2026, 9, 30)));
        let sunday = day_look(
            d(2026, 9, 13),
            6,
            d(2026, 9, 23),
            d(2026, 9, 23),
            d(2026, 9, 1),
            month,
        );
        assert!(sunday.band_end && !sunday.band_start);
        let monday = day_look(
            d(2026, 9, 14),
            0,
            d(2026, 9, 23),
            d(2026, 9, 23),
            d(2026, 9, 1),
            month,
        );
        assert!(monday.band_start && !monday.band_end);
    }

    #[test]
    fn only_accounts_that_can_answer_on_their_calendar_list_waiting_invitations() {
        let no_calendar = Offers {
            calendar: false,
            ..Offers::EVERYTHING
        };
        let withheld = Withheld {
            calendar: true,
            ..Withheld::NONE
        };
        let accounts = [
            (
                account(1, "dana@example.com"),
                Offers::EVERYTHING,
                Withheld::NONE,
            ),
            (
                imap(2, "dana@fastmail.example"),
                no_calendar,
                Withheld::NONE,
            ),
            (
                account(3, "d.reyes@uni.example"),
                Offers::EVERYTHING,
                withheld,
            ),
        ];
        assert_eq!(waiting_accounts(&accounts), vec![1]);
    }

    #[test]
    fn the_mini_month_marks_the_week_on_screen() {
        let day = d(2026, 12, 18);
        let band = in_view(ViewKind::Week, day);
        let busy: HashSet<NaiveDate> = [d(2026, 12, 16)].into();
        let mini = mini_month(day, day, band, day, &busy);
        assert_eq!(mini.month, d(2026, 12, 1));
        assert!(mini.days.len().is_multiple_of(7) && mini.days.len() >= 28);
        let picked: Vec<_> = mini.days.iter().filter(|d| d.picked).collect();
        assert_eq!(picked.len(), 1);
        assert_eq!(picked[0].day, day);
        assert_eq!(mini.days.iter().filter(|d| d.today).count(), 1);
        let in_view: Vec<_> = mini
            .days
            .iter()
            .filter(|d| d.in_view)
            .map(|d| d.day)
            .collect();
        assert_eq!(in_view.len(), 7);
        assert!(in_view.contains(&day));
        assert!(
            mini.days
                .iter()
                .any(|d| d.day == d2(2026, 12, 16) && d.busy)
        );
        assert_eq!(mini.weekdays.len(), 7);
    }

    fn d2(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    #[test]
    fn a_calendar_row_carries_its_menu_and_its_muted_state() {
        let account = SidebarAccount {
            id: 1,
            address: "a@example.com".into(),
            reach: CalendarReach::Calendars(vec![calendar("work")]),
            hidden: vec![calendar("old")],
            changeable: true,
            subscribes: true,
            provider: Provider::Gmail,
            mail_off: false,
            state: AccountState::Ok,
            problems: HashMap::new(),
        };
        let muted: HashSet<String> = [crate::settings::muted_key(1, "work")].into();
        let day = d2(2026, 12, 18);
        let bar = sidebar(
            &[account],
            mini_month(day, day, None, day, &HashSet::new()),
            &HashSet::new(),
            &muted,
            true,
        );
        let list = &bar.accounts[0];
        assert!(list.heading && !list.folded && list.line.is_none() && list.fix.is_none());
        let row = &list.rows[0];
        assert!(row.muted);
        assert_eq!(row.detail, "a@example.com");
        let kinds: Vec<ItemKind> = row.menu.iter().map(|i| i.kind).collect();
        assert_eq!(
            kinds,
            [
                ItemKind::Hide,
                ItemKind::MuteReminders,
                ItemKind::Color,
                ItemKind::Rename,
                ItemKind::Delete
            ]
        );
        assert!(row.menu[1].checked && row.menu[1].title == "Unmute Reminders");
        assert_eq!(bar.hidden.len(), 1);
        assert_eq!(bar.hidden[0].title, "Show old");
        assert_eq!(bar.hidden_title.as_deref(), Some("Hidden Calendars"));
        assert_eq!(
            bar.add[0].kinds,
            [AddKind::New, AddKind::Subscribe, AddKind::Holidays]
        );
        assert!(bar.birthdays);
        assert_eq!(bar.colors.len(), crate::format::LABEL_COLORS.len());
    }

    #[test]
    fn the_empty_page_offers_connect_for_each_waiting_gmail_account_then_a_link() {
        let gmail = account(1, "dana@example.com");
        let no_calendar = Offers {
            calendar: false,
            ..Offers::EVERYTHING
        };
        let reaching = [(gmail.clone(), Offers::EVERYTHING, Withheld::NONE)];
        assert_eq!(empty_page(&reaching), None, "a calendar is reached");
        let waiting = empty_page(&[(gmail, no_calendar, Withheld::NONE)]).unwrap();
        assert_eq!(waiting.title, "Connect your Google calendar");
        assert_eq!(
            waiting.connect,
            [ConnectOffer {
                account: 1,
                title: "Connect dana@example.com".into()
            }]
        );
        assert!(!waiting.link_suggested, "Connect is the button to press");
        let none =
            empty_page(&[(imap(2, "robin@example.org"), no_calendar, Withheld::NONE)]).unwrap();
        assert_eq!(none.title, "No Calendars Yet");
        assert!(none.connect.is_empty() && none.link_suggested);
        assert_eq!(none.link, "Subscribe to Calendar Link…");
        assert_eq!(none.add, "Add Calendar");
        assert!(empty_page(&[]).is_some(), "no account at all");
    }

    #[test]
    fn subscriptions_by_link_close_the_list_and_say_why_a_read_failed() {
        let mut feed = calendar("feed:team");
        feed.name = "Team".into();
        feed.access = Access::Feed;
        let mut quiet = calendar("feed:quiet");
        quiet.access = Access::Feed;
        let holder = SidebarAccount {
            id: 9,
            address: "subscriptions".into(),
            reach: CalendarReach::Calendars(vec![feed, quiet]),
            hidden: Vec::new(),
            changeable: true,
            subscribes: true,
            provider: Provider::Feeds,
            mail_off: false,
            state: AccountState::Ok,
            problems: HashMap::new(),
        };
        let gmail = SidebarAccount {
            id: 1,
            provider: Provider::Gmail,
            address: "a@example.com".into(),
            reach: CalendarReach::Calendars(vec![calendar("work")]),
            ..holder.clone()
        };
        let problems = HashMap::from([(
            9,
            HashMap::from([("feed:team".to_string(), "The server said 404".to_string())]),
        )]);
        let accounts = with_problems(vec![holder, gmail], &problems);
        let day = d2(2026, 12, 18);
        let bar = sidebar(
            &accounts,
            mini_month(day, day, None, day, &HashSet::new()),
            &HashSet::new(),
            &HashSet::new(),
            false,
        );
        assert_eq!(bar.accounts[0].title, "a@example.com");
        let group = &bar.accounts[1];
        assert_eq!(group.title, "Subscriptions", "the group closes the list");
        assert!(!group.calendar_only, "no account to sign in to or remove");
        let team = &group.rows[0];
        assert_eq!(team.problem.as_deref(), Some("The server said 404"));
        assert_eq!(
            team.detail,
            "Subscription. You can only read this calendar. The server said 404"
        );
        assert!(
            team.menu
                .iter()
                .any(|i| i.kind == ItemKind::Refresh && i.title == "Refresh")
        );
        assert_eq!(group.rows[1].problem, None);
        assert_eq!(
            group.rows[1].detail,
            "Subscription. You can only read this calendar"
        );
        assert_eq!(bar.link_title, "Subscribe to Calendar Link…");
        assert_eq!(bar.link_heading.as_deref(), Some("Without an Account"));
        assert_eq!(link_heading(0), None, "alone, the link needs no heading");
    }

    #[test]
    fn an_account_that_needs_something_says_so_and_offers_the_fix() {
        let base = SidebarAccount {
            id: 1,
            address: "a@example.com".into(),
            reach: CalendarReach::Withheld,
            hidden: vec![],
            changeable: true,
            subscribes: true,
            provider: Provider::Gmail,
            mail_off: false,
            state: AccountState::Ok,
            problems: HashMap::new(),
        };
        let day = d2(2026, 12, 18);
        let mini = || mini_month(day, day, None, day, &HashSet::new());
        let none = HashSet::new();
        let fix_for = |reach, state| {
            let account = SidebarAccount {
                reach,
                state,
                ..base.clone()
            };
            let bar = sidebar(&[account], mini(), &none, &none, false);
            let list = bar.accounts[0].clone();
            (list.line, list.fix.map(|f| (f.kind, f.title, f.spoken)))
        };
        let (line, fix) = fix_for(CalendarReach::Withheld, AccountState::Ok);
        assert_eq!(
            line.as_deref(),
            Some("Penguin Mail cannot see this account's calendars")
        );
        assert_eq!(fix.unwrap().0, FixKind::GrantAccess);
        let (line, fix) = fix_for(CalendarReach::NotConnected, AccountState::Ok);
        assert_eq!(line.as_deref(), Some("Not connected"));
        let fix = fix.unwrap();
        assert_eq!(fix.0, FixKind::Connect);
        assert!(fix.2.contains("a@example.com"));
        let (line, fix) = fix_for(CalendarReach::PrimaryOnly(vec![]), AccountState::Ok);
        assert!(line.is_none());
        assert_eq!(fix.unwrap().1, "Grant Access to show shared calendars");
        // The mail window asks about a mail account's certificate.
        let shown = || CalendarReach::Calendars(vec![calendar("family")]);
        assert_eq!(fix_for(shown(), AccountState::NeedsCertificate).1, None);
        let calendar_only = SidebarAccount {
            provider: Provider::CalDav,
            reach: shown(),
            state: AccountState::NeedsCertificate,
            ..base.clone()
        };
        let bar = sidebar(&[calendar_only], mini(), &none, &none, false);
        assert_eq!(
            bar.accounts[0].line,
            Some(crate::certificate::waiting_line())
        );
        assert_eq!(
            bar.accounts[0].fix.as_ref().unwrap().kind,
            FixKind::ReviewCertificate
        );
    }

    #[test]
    fn birthdays_list_only_for_accounts_whose_contacts_are_read() {
        let settings = crate::settings::Settings {
            show_contact_birthdays: true,
            contact_accounts: vec!["a@example.com".into()],
            ..crate::settings::Settings::default()
        };
        let (reads, other) = (account(1, "A@example.com"), account(2, "b@example.com"));
        let accounts = [reads, other];
        assert_eq!(
            crate::calendar::core_calendar::birthday_accounts(&settings, accounts.iter(), false),
            vec![1]
        );
        let off = crate::settings::Settings {
            show_contact_birthdays: false,
            ..settings
        };
        assert!(
            crate::calendar::core_calendar::birthday_accounts(&off, accounts.iter(), false)
                .is_empty()
        );
    }
}
