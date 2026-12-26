//! Managing calendars: the sheets and questions each menu item opens, and
//! the edit each answer sends to the copy. The words and the order are
//! client's ([`mailrs_client::calendar::manage`]); this runs them on the
//! owner's thread and says how it went.

use std::future::Future;
use std::rc::Rc;

use mailrs_client::calendar::holidays;
use mailrs_client::calendar::manage::{self, Afterwards, FIRST_COLOR};
use mailrs_domain::AccountId;
use mailrs_domain::translate::{fill, gettext};
use mailrs_sync::{Permitted, SyncError};

use super::page::{CalendarHandle, OpenCalendar};
use super::records::{CalendarAskData, CalendarEditOutcome, CalendarSheetData, HolidayRegionData};
use crate::FfiError;
use crate::PenguinMail;
use crate::owner::Owned;

impl OpenCalendar {
    fn address_of(&self, account: AccountId) -> String {
        self.accounts
            .borrow()
            .iter()
            .find(|(a, _, _)| a.id == account)
            .map(|(a, _, _)| a.email.clone())
            .unwrap_or_default()
    }

    fn withheld_of(&self, account: AccountId) -> mailrs_sync::Withheld {
        self.accounts
            .borrow()
            .iter()
            .find(|(a, _, _)| a.id == account)
            .map_or(mailrs_sync::Withheld::NONE, |(_, _, withheld)| *withheld)
    }

    fn calendar_name(&self, account: AccountId, calendar: &str) -> Option<String> {
        self.calendars
            .borrow()
            .get(&(account, calendar.to_string()))
            .map(|c| c.name.clone())
    }

    /// Whether the account lets the calendar list change: it does, until a
    /// read says its provider keeps no such list.
    fn changeable(&self, account: AccountId) -> bool {
        self.accounts
            .borrow()
            .iter()
            .find(|(a, _, _)| a.id == account)
            .is_none_or(|(_, offers, _)| offers.calendar_list)
    }

    fn subscribes(&self, account: AccountId) -> bool {
        self.accounts
            .borrow()
            .iter()
            .find(|(a, _, _)| a.id == account)
            .is_none_or(|(_, offers, _)| offers.subscriptions)
    }
}

/// Runs one edit to the calendar list and says how it went: the copy took
/// it (then the pages read again and the queue goes out, so Google hears
/// it now when the network allows), the account lacks the permission, or
/// it failed with `failed`'s reason.
async fn edit<T: Send + 'static>(
    owned: &Rc<Owned>,
    open: &Rc<OpenCalendar>,
    said: Option<String>,
    failed: String,
    done: impl Future<Output = Result<Permitted<T>, SyncError>> + Send + 'static,
) -> CalendarEditOutcome {
    let done = owned.core.call(done).await;
    // A test holds the answer here to close the calendar under it.
    let done = open.held("edit", Box::pin(async move { done })).await;
    // The calendar may have closed while the copy worked: the change stands,
    // and nothing is drawn.
    let gone = !open.live();
    match manage::afterwards(done, said, &failed) {
        Afterwards::Done(_) if gone => CalendarEditOutcome::Closed,
        Afterwards::Done(line) => {
            if let Some(run) = open.run() {
                run.reload();
            }
            owned.calendars_now();
            owned.refresh_next_event();
            CalendarEditOutcome::Done { line }
        }
        Afterwards::NeedsPermission => CalendarEditOutcome::NeedsPermission,
        Afterwards::Failed(line) => CalendarEditOutcome::Failed { line },
    }
}

/// How a subscription by link went. The list reads again either way: a
/// first read that failed still leaves the subscription on it.
fn linked(
    owned: &Rc<Owned>,
    open: &Rc<OpenCalendar>,
    done: Result<Option<String>, String>,
) -> CalendarEditOutcome {
    if !open.live() {
        return CalendarEditOutcome::Closed;
    }
    if let Some(run) = open.run() {
        run.reload();
    }
    owned.calendars_now();
    owned.refresh_next_event();
    match done {
        Ok(line) => CalendarEditOutcome::Done { line },
        Err(line) => CalendarEditOutcome::Failed { line },
    }
}

fn sheet_of(sheet: manage::Sheet) -> CalendarSheetData {
    CalendarSheetData {
        heading: sheet.heading,
        body: sheet.body,
        text: sheet.text,
        color: u32::try_from(sheet.color).unwrap_or_default(),
    }
}

fn ask_of(ask: manage::Ask) -> CalendarAskData {
    CalendarAskData {
        heading: ask.heading,
        body: ask.body,
        verb: ask.verb,
        destructive: ask.destructive,
    }
}

/// The hex of the color at `index`, or Blue.
fn hex_of(index: u32) -> String {
    let colors = mailrs_client::format::LABEL_COLORS;
    colors
        .get(index as usize)
        .unwrap_or(&colors[FIRST_COLOR])
        .0
        .to_string()
}

#[uniffi::export]
impl PenguinMail {
    /// Whether what a person typed is an address Subscribe takes.
    pub fn can_subscribe(&self, address: String) -> bool {
        mailrs_domain::calendar::list::subscription_address(&address).is_some()
    }

    /// The line over the holiday regions of the account at `address`.
    pub fn holidays_body(&self, address: String) -> String {
        manage::holidays_body(&address)
    }
}

#[uniffi::export]
impl CalendarHandle {
    /// The New Calendar sheet for `account`, or none while the account
    /// withheld the permission it needs.
    pub async fn new_calendar_page(
        &self,
        account: i64,
    ) -> Result<Option<CalendarSheetData>, FfiError> {
        self.on_open(move |_, open| {
            Box::pin(async move {
                let withheld = open.withheld_of(account);
                if !open.changeable(account) || withheld.calendars || withheld.change_calendar_list
                {
                    return None;
                }
                Some(sheet_of(manage::new_sheet(&open.address_of(account))))
            })
        })
        .await
    }

    /// Makes a calendar of `name` in the color at index `color`.
    pub async fn new_calendar(
        &self,
        account: i64,
        name: String,
        color: u32,
    ) -> Result<CalendarEditOutcome, FfiError> {
        self.on_open(move |owned, open| {
            Box::pin(async move {
                let copy = owned.core.calendar_copy();
                let (name, hex) = (name.trim().to_string(), hex_of(color));
                edit(
                    &owned,
                    &open,
                    None,
                    gettext("Could not make the calendar: {reason}"),
                    async move { copy.new_calendar(account, &name, &hex).await },
                )
                .await
            })
        })
        .await
    }

    /// The Rename sheet for a calendar, with its name in the field.
    pub async fn rename_page(
        &self,
        account: i64,
        calendar: String,
    ) -> Result<Option<CalendarSheetData>, FfiError> {
        self.on_open(move |_, open| {
            Box::pin(async move {
                let name = open.calendar_name(account, &calendar)?;
                if !open.changeable(account) || open.withheld_of(account).calendars {
                    return None;
                }
                Some(sheet_of(manage::rename_sheet(&name)))
            })
        })
        .await
    }

    pub async fn rename_calendar(
        &self,
        account: i64,
        calendar: String,
        name: String,
    ) -> Result<CalendarEditOutcome, FfiError> {
        self.on_open(move |owned, open| {
            Box::pin(async move {
                let copy = owned.core.calendar_copy();
                let name = name.trim().to_string();
                edit(
                    &owned,
                    &open,
                    None,
                    gettext("Could not rename the calendar: {reason}"),
                    async move { copy.rename_calendar(account, &calendar, &name).await },
                )
                .await
            })
        })
        .await
    }

    /// Gives a calendar the color at index `color`, or its provider's own
    /// for none.
    pub async fn recolor_calendar(
        &self,
        account: i64,
        calendar: String,
        color: Option<u32>,
    ) -> Result<CalendarEditOutcome, FfiError> {
        self.on_open(move |owned, open| {
            Box::pin(async move {
                if !open.changeable(account) {
                    return CalendarEditOutcome::Closed;
                }
                let copy = owned.core.calendar_copy();
                let hex = color.map(hex_of);
                edit(
                    &owned,
                    &open,
                    None,
                    gettext("Could not change the color: {reason}"),
                    async move { copy.recolor_calendar(account, &calendar, hex).await },
                )
                .await
            })
        })
        .await
    }

    /// What Delete asks, with how many events go; none while the account
    /// withheld the permission.
    pub async fn delete_question(
        &self,
        account: i64,
        calendar: String,
    ) -> Result<Option<CalendarAskData>, FfiError> {
        self.on_open(move |owned, open| {
            Box::pin(async move {
                let name = open.calendar_name(account, &calendar)?;
                if !open.changeable(account) || open.withheld_of(account).calendars {
                    return None;
                }
                let copy = owned.core.calendar_copy();
                let events = owned
                    .core
                    .call(async move { copy.event_count(account, &calendar).await })
                    .await
                    .unwrap_or(0);
                Some(ask_of(manage::delete_ask(&name, events)))
            })
        })
        .await
    }

    pub async fn delete_calendar(
        &self,
        account: i64,
        calendar: String,
    ) -> Result<CalendarEditOutcome, FfiError> {
        self.on_open(move |owned, open| {
            Box::pin(async move {
                let said = open
                    .calendar_name(account, &calendar)
                    .map(|name| manage::deleted_said(&name));
                let copy = owned.core.calendar_copy();
                edit(
                    &owned,
                    &open,
                    said,
                    gettext("Could not delete the calendar: {reason}"),
                    async move { copy.delete_calendar(account, &calendar).await },
                )
                .await
            })
        })
        .await
    }

    pub async fn unsubscribe_question(
        &self,
        account: i64,
        calendar: String,
    ) -> Result<Option<CalendarAskData>, FfiError> {
        self.on_open(move |_, open| {
            Box::pin(async move {
                let name = open.calendar_name(account, &calendar)?;
                if !open.subscribes(account) || open.withheld_of(account).change_calendar_list {
                    return None;
                }
                Some(ask_of(manage::unsubscribe_ask(&name)))
            })
        })
        .await
    }

    pub async fn unsubscribe(
        &self,
        account: i64,
        calendar: String,
    ) -> Result<CalendarEditOutcome, FfiError> {
        self.on_open(move |owned, open| {
            Box::pin(async move {
                let copy = owned.core.calendar_copy();
                edit(
                    &owned,
                    &open,
                    None,
                    gettext("Could not unsubscribe: {reason}"),
                    async move { copy.unsubscribe(account, &calendar).await },
                )
                .await
            })
        })
        .await
    }

    pub async fn subscribe_page(
        &self,
        account: i64,
    ) -> Result<Option<CalendarSheetData>, FfiError> {
        self.on_open(move |_, open| {
            Box::pin(async move {
                if !open.subscribes(account) || open.withheld_of(account).change_calendar_list {
                    return None;
                }
                Some(sheet_of(manage::subscribe_sheet()))
            })
        })
        .await
    }

    /// Subscribes to the calendar at `address`. Its events arrive once the
    /// provider has read it, which the line says.
    pub async fn subscribe(
        &self,
        account: i64,
        address: String,
    ) -> Result<CalendarEditOutcome, FfiError> {
        self.on_open(move |owned, open| {
            Box::pin(async move {
                let copy = owned.core.calendar_copy();
                edit(
                    &owned,
                    &open,
                    Some(manage::subscribed_said()),
                    gettext("Could not subscribe: {reason}"),
                    async move { copy.subscribe(account, &address).await },
                )
                .await
            })
        })
        .await
    }

    /// The Subscribe to Calendar Link sheet. A link needs no account, so
    /// it always opens; `can_subscribe` says when the link will do.
    pub async fn link_page(&self) -> Result<Option<CalendarSheetData>, FfiError> {
        self.on_open(move |_, _| Box::pin(async move { Some(sheet_of(manage::link_sheet())) }))
            .await
    }

    /// Subscribes to the public calendar at `link`, named `name` or, when
    /// that is blank, by the calendar itself. Penguin Mail reads it at
    /// once. A first read that fails keeps the subscription, which the
    /// list shows with the reason; the line says it too.
    pub async fn subscribe_to_link(
        &self,
        link: String,
        name: String,
    ) -> Result<CalendarEditOutcome, FfiError> {
        self.on_open(move |owned, open| {
            Box::pin(async move {
                let done = owned.core.subscribe_to_link(link, name).await;
                linked(
                    &owned,
                    &open,
                    done.map(|_| Some(manage::link_said()))
                        .map_err(|err| manage::subscribe_failed(&err)),
                )
            })
        })
        .await
    }

    /// Reads a subscription by link again now.
    pub async fn refresh_link(
        &self,
        account: i64,
        calendar: String,
    ) -> Result<CalendarEditOutcome, FfiError> {
        self.on_open(move |owned, open| {
            Box::pin(async move {
                let done = owned.core.refresh_link(account, calendar).await;
                linked(
                    &owned,
                    &open,
                    done.map(|()| None)
                        .map_err(|err| manage::refresh_failed(&err)),
                )
            })
        })
        .await
    }

    /// Every holiday region, and whether `account` has its calendar.
    pub async fn holidays(&self, account: i64) -> Result<Vec<HolidayRegionData>, FfiError> {
        self.on_open(move |_, open| {
            Box::pin(async move {
                if !open.subscribes(account) || open.withheld_of(account).change_calendar_list {
                    return Vec::new();
                }
                let held = open.calendars.borrow();
                holidays::regions()
                    .into_iter()
                    .map(|region| HolidayRegionData {
                        added: held.iter().any(|((owner, id), calendar)| {
                            *owner == account
                                && (region.owns(id) || calendar.name == region.calendar_name())
                        }),
                        spoken: fill(
                            &gettext("Add holidays in {region}"),
                            &[("region", &region.name)],
                        ),
                        id: region.key.to_string(),
                        title: region.name,
                    })
                    .collect()
            })
        })
        .await
    }

    /// Adds a region's holiday calendar to `account`, or takes it off.
    pub async fn set_holiday(
        &self,
        account: i64,
        region: String,
        on: bool,
    ) -> Result<CalendarEditOutcome, FfiError> {
        self.on_open(move |owned, open| {
            Box::pin(async move {
                let Some(region) = holidays::regions().into_iter().find(|r| r.key == region) else {
                    return CalendarEditOutcome::Closed;
                };
                let copy = owned.core.calendar_copy();
                if on {
                    let (id, name) = (region.calendar_id(), region.calendar_name());
                    return edit(
                        &owned,
                        &open,
                        None,
                        gettext("Could not add the holidays: {reason}"),
                        async move { copy.add_public(account, &id, &name).await },
                    )
                    .await;
                }
                let held: Vec<String> = open
                    .calendars
                    .borrow()
                    .iter()
                    .filter(|((owner, id), calendar)| {
                        *owner == account
                            && (region.owns(id) || calendar.name == region.calendar_name())
                    })
                    .map(|((_, id), _)| id.clone())
                    .collect();
                let Some(id) = held.into_iter().next() else {
                    return CalendarEditOutcome::Done { line: None };
                };
                edit(
                    &owned,
                    &open,
                    None,
                    gettext("Could not take the holidays off: {reason}"),
                    async move { copy.unsubscribe(account, &id).await },
                )
                .await
            })
        })
        .await
    }
}
