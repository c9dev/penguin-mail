//! Quick create for Swift: the small popover N and a drag across empty
//! time open. Rust decides the slot, the calendars it offers, the types
//! each takes, the time line and the draft a save writes; Swift draws the
//! popover and hands the title and the choices back by the token an open
//! gave it.

use mailrs_client::calendar::changes as rules;
use mailrs_client::calendar::draft::TypeChoice;
use mailrs_client::calendar::quick::{self, Quick};
use mailrs_client::settings::{AccountUse, Change};
use mailrs_domain::translate::{fill, gettext};

use super::changes::{EventChangeOutcome, outcome};
use mailrs_client::calendar::draft::local_zone;
use super::drag::EventSpanData;
use super::page::{CalendarHandle, Closable, OpenCalendar};
use super::records::{EventSpotData, EventTypeData, EventTypeKind};
use crate::FfiError;

impl From<EventTypeKind> for TypeChoice {
    fn from(kind: EventTypeKind) -> Self {
        match kind {
            EventTypeKind::Event => TypeChoice::Event,
            EventTypeKind::FocusTime => TypeChoice::Focus,
            EventTypeKind::OutOfOffice => TypeChoice::OutOfOffice,
        }
    }
}

/// One quick create popover, kept for the token its open gave Swift.
pub(crate) struct Open {
    pub(super) quick: Quick,
}

/// A calendar the popover offers.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct QuickCalendarData {
    pub name: String,
    /// The account's address, where the choices span several accounts.
    pub account: Option<String>,
    pub color: String,
    /// What a screen reader says of it.
    pub spoken: String,
    /// The types its switch offers; none for a calendar that takes events
    /// alone, where the switch stays hidden.
    pub types: Vec<EventTypeData>,
}

/// What the popover shows when it opens.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct QuickEventData {
    pub token: u64,
    /// The time line.
    pub when: String,
    /// The span a ghost card marks on the grid.
    pub ghost: Option<EventSpanData>,
    pub calendars: Vec<QuickCalendarData>,
    /// The calendar the draft starts on.
    pub picked: u32,
    /// What the empty title field says.
    pub placeholder: String,
}

/// The time line and ghost for a type.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct QuickWhenData {
    pub words: String,
    pub ghost: Option<EventSpanData>,
}

impl Closable for Option<QuickEventData> {
    fn closed() -> Self {
        None
    }
}

impl Closable for QuickWhenData {
    fn closed() -> Self {
        QuickWhenData {
            words: String::new(),
            ghost: None,
        }
    }
}

fn ghost_of(ghost: Option<(i64, i64)>) -> Option<EventSpanData> {
    ghost.map(|(start, end)| EventSpanData {
        start,
        end,
        all_day: false,
    })
}

fn today() -> chrono::NaiveDate {
    chrono::Local::now().date_naive()
}

/// The title the field shows after the type changes from `from` to `to`,
/// or none to keep what the person typed.
#[uniffi::export]
pub fn quick_retitle(text: String, from: EventTypeKind, to: EventTypeKind) -> Option<String> {
    quick::retitled(&text, from.into(), to.into())
}

/// `kind` when the calendar's switch still offers it, else an ordinary
/// event, for a change of calendar.
#[uniffi::export]
pub fn quick_kept_type(kind: EventTypeKind, types: Vec<EventTypeKind>) -> EventTypeKind {
    let types: Vec<TypeChoice> = types.into_iter().map(Into::into).collect();
    mailrs_client::calendar::draft::kept_type(kind.into(), &types).into()
}

impl OpenCalendar {
    /// The calendars quick create offers: writable ones the person did not
    /// take off the list.
    fn quick_choices(&self) -> Vec<quick::Choice> {
        mailrs_client::calendar::bar::offered(
            &self.accounts.borrow(),
            &self.calendars.borrow(),
            &self.hidden.borrow(),
        )
    }

    fn offers_for(&self, account: mailrs_domain::AccountId) -> mailrs_sync::Offers {
        mailrs_client::calendar::bar::offers_of(&self.accounts.borrow(), account)
    }

    /// What the popover for `quick` shows, kept under a fresh token.
    fn quick_data(&self, quick: Quick) -> QuickEventData {
        let (when, ghost) = quick.when(TypeChoice::Event, today(), local_zone());
        let lines = quick::choice_lines(&quick.choices);
        let calendars = quick
            .choices
            .iter()
            .zip(&lines)
            .zip(&quick.types)
            .map(
                |(((_, _, calendar), (name, account)), types)| QuickCalendarData {
                    name: name.clone(),
                    account: account.clone(),
                    color: calendar.color.clone(),
                    spoken: quick::spoken_choice(name, account.as_deref()),
                    types: types
                        .iter()
                        .flatten()
                        .map(|choice| EventTypeData {
                            kind: (*choice).into(),
                            title: quick::type_label(*choice),
                        })
                        .collect(),
                },
            )
            .collect();
        let picked = u32::try_from(quick.current).unwrap_or(0);
        let token = self.next_quick.get() + 1;
        self.next_quick.set(token);
        self.quicks.borrow_mut().insert(token, Open { quick });
        QuickEventData {
            token,
            when,
            ghost: ghost_of(ghost),
            calendars,
            picked,
            placeholder: gettext("Add title"),
        }
    }
}

#[uniffi::export]
impl CalendarHandle {
    /// Opens quick create. `span` is where a drag across empty time or a
    /// click ended; else `day` is a Month cell, which starts at nine; else
    /// the slot after the event `focused` names, or where the pointer last
    /// was (`cursor`), or near now. None while no calendar takes new
    /// events.
    pub async fn quick_open(
        &self,
        focused: Option<EventSpotData>,
        cursor: Option<i64>,
        day: Option<String>,
        span: Option<EventSpanData>,
    ) -> Result<Option<QuickEventData>, FfiError> {
        self.on_open(move |owned, open| {
            Box::pin(async move {
                let zone = local_zone();
                let (start, end) = match (span, day.as_deref()) {
                    (Some(span), _) => (span.start, span.end),
                    (None, Some(day)) => {
                        let day = chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d").ok()?;
                        quick::nine_on(day, &chrono::Local)
                    }
                    (None, None) => {
                        let after = match &focused {
                            Some(spot) => open.occurrence_of(spot).await.map(|o| (o.start, o.end)),
                            None => None,
                        };
                        open.slot(after, cursor)
                    }
                };
                let offered = open.quick_choices();
                let settings = owned.settings.settings();
                let draft = quick::fresh_draft(
                    &offered,
                    settings.preferred_account(AccountUse::Calendar),
                    settings.last_calendar_account.as_deref(),
                    start,
                    end,
                    zone,
                )?;
                let quick = Quick::new(draft, offered, |id| open.offers_for(id));
                Some(open.quick_data(quick))
            })
        })
        .await
    }

    /// The time line and the ghost for an entry of type `kind`.
    pub async fn quick_when(
        &self,
        token: u64,
        kind: EventTypeKind,
    ) -> Result<QuickWhenData, FfiError> {
        self.on_open(move |_, open| {
            Box::pin(async move {
                let quicks = open.quicks.borrow();
                let Some(held) = quicks.get(&token) else {
                    return QuickWhenData::closed();
                };
                let (words, ghost) = held.quick.when(kind.into(), today(), local_zone());
                QuickWhenData {
                    words,
                    ghost: ghost_of(ghost),
                }
            })
        })
        .await
    }

    /// Saves the titled event on the calendar at `calendar` among the ones
    /// the popover offered. A new event remembers its account for the next.
    pub async fn quick_save(
        &self,
        token: u64,
        title: String,
        calendar: u32,
        kind: EventTypeKind,
    ) -> Result<EventChangeOutcome, FfiError> {
        self.on_open(move |owned, open| {
            Box::pin(async move {
                let Some(held) = open.quicks.borrow_mut().remove(&token) else {
                    return EventChangeOutcome::Failed;
                };
                let zone = local_zone();
                let draft = held.quick.drafted(
                    usize::try_from(calendar).unwrap_or(0),
                    title.trim().to_string(),
                    kind.into(),
                    today(),
                    zone,
                );
                let Some(run) = open.run() else {
                    return EventChangeOutcome::Closed;
                };
                let account = draft.account_id;
                let done = run.change(rules::saving(&draft, zone)).await;
                let done = open.held("quick_save", Box::pin(async move { done })).await;
                if done == mailrs_client::calendar::run::Outcome::Done
                    && let Some((account, _, _)) = open
                        .accounts
                        .borrow()
                        .iter()
                        .find(|(a, _, _)| a.id == account)
                {
                    owned.change_settings(Change::LastCalendarAccount(account.email.clone()));
                }
                if !open.live() {
                    return EventChangeOutcome::Closed;
                }
                outcome(done)
            })
        })
        .await
    }

    /// Drops the popover `token` named: it closed without saving.
    pub fn quick_close(&self, token: u64) {
        self.post(move |open| {
            open.quicks.borrow_mut().remove(&token);
        });
    }
}

impl OpenCalendar {
    /// The span N and the + button start from.
    fn slot(&self, focused: Option<(i64, i64)>, cursor: Option<i64>) -> (i64, i64) {
        quick::slot(
            self.effective_kind(),
            self.day.get(),
            focused,
            cursor,
            mailrs_sync::now_millis(),
            &chrono::Local,
        )
    }
}

/// How the popover words a calendar the person picked, for the button.
#[uniffi::export]
pub fn quick_calendar_label(name: String) -> String {
    fill(&gettext("Calendar: {name}"), &[("name", &name)])
}
