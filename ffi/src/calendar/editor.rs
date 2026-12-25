//! The event editor for Swift. Rust keeps the draft and answers the form
//! after every change (`mailrs_client::calendar::editor`); Swift draws the
//! rows and hands each pick back. The form carries `closed` so a form that
//! was on its way when the sheet went away is never drawn.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};

use mailrs_client::calendar::changes as rules;
use mailrs_client::calendar::draft::{Draft, Part};
use mailrs_client::calendar::editor::{Choices, CustomForm, Editor, Form, FormZone, unit_titles};
use mailrs_client::calendar::files::{self, FileRow, FileState, Finish};
use mailrs_client::calendar::quick;
use mailrs_client::settings::{AccountUse, Change};
use mailrs_domain::calendar::repeat::{Custom, Ends, Frequency, Repeat};
use mailrs_domain::translate::{fill, gettext};

use mailrs_client::calendar::draft::local_zone;
use super::page::{CalendarHandle, Closable, OpenCalendar};
use super::records::{EventSpotData, EventTypeData, EventTypeKind};
use crate::{FfiError, PenguinMail};

static NEXT_EDITOR: AtomicU64 = AtomicU64::new(0);

/// Lets this crate's tests hold an editor's answer back until it closed.
#[cfg(feature = "fake")]
pub trait EventEditorHold: Send + Sync {
    /// Awaited once the work is done and before the answer is sent.
    fn answering(&self, what: &str) -> Option<futures::future::BoxFuture<'static, ()>>;
}

#[cfg(feature = "fake")]
type Holding = Arc<dyn EventEditorHold>;
#[cfg(not(feature = "fake"))]
type Holding = std::convert::Infallible;

/// An editor Swift has open, on the owner.
pub(crate) struct OpenEditor {
    key: u64,
    /// What stops each upload still going, by its number.
    aborts: RefCell<std::collections::HashMap<u64, tokio::task::AbortHandle>>,
    /// The key of the calendar it opened from, which takes it down when it
    /// closes.
    calendar: u64,
    editor: RefCell<Editor>,
    closed: Cell<bool>,
    #[cfg_attr(not(feature = "fake"), allow(dead_code))]
    hold: Option<Holding>,
}

impl OpenEditor {
    /// Starts uploading the file at `path`: the row joins the list now, and
    /// what Drive answers joins the event, unless the sheet has closed or
    /// the upload was stopped by then.
    fn start_upload(self: &Rc<Self>, owned: &Rc<crate::owner::Owned>, path: &str) {
        let file_path = std::path::Path::new(path);
        let name = file_path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let size = match std::fs::metadata(file_path) {
            Ok(meta) if meta.is_file() => meta.len(),
            Ok(_) => {
                self.editor.borrow_mut().say_file_problem(gettext(
                    "Penguin Mail can attach only a file saved on this computer.",
                ));
                return;
            }
            Err(err) => {
                self.editor.borrow_mut().say_file_problem(fill(
                    &gettext("Could not attach {file}: {reason}"),
                    &[("file", &name), ("reason", &err.to_string())],
                ));
                return;
            }
        };
        let file = mailrs_domain::calendar::Attachment {
            title: name.clone(),
            mime_type: crate::compose::guessed_mime(&name).to_string(),
            waiting: Some(path.to_string()),
            share: Some(true),
            ..mailrs_domain::calendar::Attachment::default()
        };
        let account = self.editor.borrow().account();
        let (id, sent) = self.editor.borrow_mut().begin_upload(file.clone(), size);
        let copy = owned.core.calendar_copy();
        let handle = owned
            .core
            .runtime()
            .spawn(async move { files::uploaded(copy.upload(account, file, sent).await) });
        self.aborts.borrow_mut().insert(id, handle.abort_handle());
        let (open, work) = (Rc::clone(self), Rc::clone(owned));
        owned.tasks.spawner().spawn(Box::pin(async move {
            // An aborted upload answers an error here: Cancel, Save and
            // the sheet closing each stopped it on purpose.
            let Ok(answer) = handle.await else { return };
            let answer = open.held("upload", answer).await;
            // A sheet that closed while the upload ran has no list to put
            // the answer in, and asks for nothing.
            if !open.live() {
                return;
            }
            open.aborts.borrow_mut().remove(&id);
            let done = open.editor.borrow_mut().upload_finished(id, answer);
            if done == Finish::Ask {
                super::changes::needs_permission_for(
                    &work,
                    account,
                    mailrs_client::permission::Permission::Drive,
                );
            }
        }));
    }

    fn live(&self) -> bool {
        !self.closed.get()
    }

    /// Stops the uploads still going: the sheet closed, or Save handed
    /// them to the queue.
    fn stop_uploads(&self) {
        for (_, abort) in self.aborts.borrow_mut().drain() {
            abort.abort();
        }
    }

    /// Holds `answer` back for a test until the editor closed.
    async fn held<T: 'static>(&self, what: &'static str, value: T) -> T {
        #[cfg(feature = "fake")]
        if let Some(hold) = self.hold.clone()
            && let Some(wait) = hold.answering(what)
        {
            wait.await;
        }
        let _ = what;
        value
    }
}

/// The parts of the form the person may not change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum EventPartKind {
    Title,
    When,
    Repeat,
    Calendar,
    Place,
    Guests,
    Reminders,
    Notes,
    Zone,
    Busy,
    Private,
    Color,
    Meet,
}

impl From<Part> for EventPartKind {
    fn from(part: Part) -> Self {
        match part {
            Part::Title => EventPartKind::Title,
            Part::When => EventPartKind::When,
            Part::Repeat => EventPartKind::Repeat,
            Part::Calendar => EventPartKind::Calendar,
            Part::Place => EventPartKind::Place,
            Part::Guests => EventPartKind::Guests,
            Part::Reminders => EventPartKind::Reminders,
            Part::Notes => EventPartKind::Notes,
            Part::Zone => EventPartKind::Zone,
            Part::Busy => EventPartKind::Busy,
            Part::Private => EventPartKind::Private,
            Part::Color => EventPartKind::Color,
            Part::Meet => EventPartKind::Meet,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FormTimeData {
    pub minutes: u32,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FormZoneData {
    pub id: String,
    pub title: String,
}

impl From<FormZone> for FormZoneData {
    fn from(zone: FormZone) -> Self {
        FormZoneData {
            id: zone.id,
            title: zone.title,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FormDeclinesData {
    pub titles: Vec<String>,
    pub picked: u32,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FormCalendarData {
    pub name: String,
    /// The account's address, to tell two calendars of one name apart.
    pub detail: String,
    pub color: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FormGuestData {
    pub name: String,
    pub email: String,
    pub detail: String,
    /// What a screen reader says of the row.
    pub spoken: String,
    pub removable: bool,
    /// What a screen reader says of the Remove button, none for the
    /// organizer.
    pub remove_title: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FormVideoData {
    pub title: String,
    pub on: bool,
    /// Whether the switch can be pressed.
    pub enabled: bool,
    /// The link once the event has one: then the row only shows it.
    pub link: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FormReminderData {
    pub minutes: u32,
    pub choices: Vec<FormTimeData>,
    pub by_email: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FormColorData {
    pub name: String,
    /// `#rrggbb`, empty for the calendar's own.
    pub hex: String,
}

/// Everything Swift draws of the editor.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct EventFormData {
    /// The editor closed before this answer: draw nothing.
    pub closed: bool,
    pub heading: String,
    pub can_save: bool,
    /// The line over a limited event, which names who organizes it.
    pub organizer: Option<String>,
    pub title: String,
    pub title_placeholder: String,
    pub kinds: Vec<EventTypeData>,
    pub kind: Option<u32>,
    pub kind_enabled: bool,
    pub kind_note: Option<String>,
    /// Out of office and focus time hide the rows Google refuses on them.
    pub typed: bool,
    pub declines: Option<FormDeclinesData>,
    pub all_day: bool,
    /// `2026-09-24`.
    pub start_day: String,
    pub start_minutes: u32,
    pub end_day: String,
    pub end_minutes: u32,
    pub times: Vec<FormTimeData>,
    pub zone: Option<FormZoneData>,
    pub start_tag: Option<String>,
    pub end_tag: Option<String>,
    pub repeats: Vec<String>,
    pub repeat: u32,
    /// What a repeat none of the choices shows reads in full.
    pub repeat_note: Option<String>,
    pub calendars: Vec<FormCalendarData>,
    pub calendar: u32,
    pub calendar_locked: bool,
    pub calendar_name: String,
    pub place: String,
    pub guests: Vec<FormGuestData>,
    pub video: Option<FormVideoData>,
    pub reminders: Vec<FormReminderData>,
    pub reminders_note: Option<String>,
    pub notes: String,
    pub colors: Vec<FormColorData>,
    pub color: Option<u32>,
    pub busy: bool,
    pub private: bool,
    pub locked: Vec<EventPartKind>,
    /// The event's files, then the uploads still going.
    pub files: Vec<FormFileData>,
    /// "Attach File…", absent where the event takes no files.
    pub attach: Option<String>,
    /// What went wrong with the last file.
    pub files_note: Option<String>,
}

/// Where a file in the list stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum UploadStateKind {
    Attached,
    Uploading,
    Waiting,
    Failed,
}

impl From<FileState> for UploadStateKind {
    fn from(state: FileState) -> Self {
        match state {
            FileState::Attached => UploadStateKind::Attached,
            FileState::Uploading => UploadStateKind::Uploading,
            FileState::Waiting => UploadStateKind::Waiting,
            FileState::Failed => UploadStateKind::Failed,
        }
    }
}

/// One row of the Attachments list.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct FormFileData {
    pub title: String,
    pub note: Option<String>,
    pub mime: String,
    pub state: UploadStateKind,
    /// How far an upload got, from 0 to 1, or -1 while its size is not
    /// known.
    pub sent: f64,
    /// The upload's number, for Cancel.
    pub upload: Option<u64>,
    /// Whether the guests may open it; none where the file has no switch.
    pub share: Option<bool>,
    pub share_title: Option<String>,
    pub remove_title: Option<String>,
    pub cancel_title: Option<String>,
    /// What the button says for a file waiting on Drive access.
    pub grant_title: Option<String>,
    pub url: Option<String>,
}

impl From<FileRow> for FormFileData {
    fn from(row: FileRow) -> Self {
        FormFileData {
            title: row.title,
            note: row.note,
            mime: row.mime,
            state: row.state.into(),
            sent: row.sent,
            upload: row.upload,
            share: row.share,
            share_title: row.share_title,
            remove_title: row.remove_title,
            cancel_title: row.cancel_title,
            grant_title: row.grant_title,
            url: row.url,
        }
    }
}

impl From<Form> for EventFormData {
    fn from(form: Form) -> Self {
        EventFormData {
            closed: false,
            heading: form.heading,
            can_save: form.can_save,
            organizer: form.organizer,
            title: form.title,
            title_placeholder: form.title_placeholder,
            kinds: form
                .kinds
                .into_iter()
                .map(|(choice, title)| EventTypeData {
                    kind: choice.into(),
                    title,
                })
                .collect(),
            kind: form.kind,
            kind_enabled: form.kind_enabled,
            kind_note: form.kind_note,
            typed: form.typed,
            declines: form.declines.map(|d| FormDeclinesData {
                titles: d.titles,
                picked: d.picked,
                message: d.message,
            }),
            all_day: form.all_day,
            start_day: form.start_day,
            start_minutes: form.start_minutes,
            end_day: form.end_day,
            end_minutes: form.end_minutes,
            times: form
                .times
                .into_iter()
                .map(|t| FormTimeData {
                    minutes: t.minutes,
                    title: t.title,
                })
                .collect(),
            zone: form.zone.map(Into::into),
            start_tag: form.start_tag,
            end_tag: form.end_tag,
            repeats: form.repeats,
            repeat: form.repeat,
            repeat_note: form.repeat_note,
            calendars: form
                .calendars
                .into_iter()
                .map(|c| FormCalendarData {
                    name: c.name,
                    detail: c.detail,
                    color: c.color,
                })
                .collect(),
            calendar: form.calendar,
            calendar_locked: form.calendar_locked,
            calendar_name: form.calendar_name,
            place: form.place,
            guests: form
                .guests
                .into_iter()
                .map(|g| FormGuestData {
                    name: g.name,
                    email: g.email,
                    detail: g.detail,
                    spoken: g.spoken,
                    removable: g.removable,
                    remove_title: g.remove_title,
                })
                .collect(),
            video: form.video.map(|v| FormVideoData {
                title: v.title,
                on: v.on,
                enabled: v.enabled,
                link: v.link,
            }),
            reminders: form
                .reminders
                .into_iter()
                .map(|r| FormReminderData {
                    minutes: r.minutes,
                    choices: r
                        .choices
                        .into_iter()
                        .map(|c| FormTimeData {
                            minutes: c.minutes,
                            title: c.title,
                        })
                        .collect(),
                    by_email: r.by_email,
                })
                .collect(),
            reminders_note: form.reminders_note,
            notes: form.notes,
            colors: form
                .colors
                .into_iter()
                .map(|c| FormColorData {
                    name: c.name,
                    hex: c.hex,
                })
                .collect(),
            color: form.color,
            busy: form.busy,
            private: form.private,
            locked: form.locked.into_iter().map(Into::into).collect(),
            files: form.files.into_iter().map(Into::into).collect(),
            attach: form.attach,
            files_note: form.files_note,
        }
    }
}

impl EventFormData {
    /// What an editor that closed answers.
    fn gone() -> EventFormData {
        EventFormData {
            closed: true,
            heading: String::new(),
            can_save: false,
            organizer: None,
            title: String::new(),
            title_placeholder: String::new(),
            kinds: Vec::new(),
            kind: None,
            kind_enabled: false,
            kind_note: None,
            typed: false,
            declines: None,
            all_day: false,
            start_day: String::new(),
            start_minutes: 0,
            end_day: String::new(),
            end_minutes: 0,
            times: Vec::new(),
            zone: None,
            start_tag: None,
            end_tag: None,
            repeats: Vec::new(),
            repeat: 0,
            repeat_note: None,
            calendars: Vec::new(),
            calendar: 0,
            calendar_locked: true,
            calendar_name: String::new(),
            place: String::new(),
            guests: Vec::new(),
            video: None,
            reminders: Vec::new(),
            reminders_note: None,
            notes: String::new(),
            colors: Vec::new(),
            color: None,
            busy: false,
            private: false,
            locked: Vec::new(),
            files: Vec::new(),
            attach: None,
            files_note: None,
        }
    }
}

/// The unit a custom repeat counts in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum RepeatUnitKind {
    Day,
    Week,
    Month,
    Year,
}

/// How a custom repeat stops.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum RepeatEndKind {
    Never,
    OnDate,
    AfterTimes,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FormDayData {
    /// The weekday in full, for a screen reader.
    pub title: String,
    pub letter: String,
    pub on: bool,
}

/// The Custom repeat page.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CustomRepeatData {
    pub every: u32,
    pub unit: RepeatUnitKind,
    pub unit_titles: Vec<String>,
    pub days: Vec<FormDayData>,
    pub ends: RepeatEndKind,
    /// The end date, as `2026-09-24`, once the rule stops on one.
    pub until: Option<String>,
    pub times: u32,
    /// Rust's sentence for the rule.
    pub words: String,
}

/// What adding the guests the field holds did.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct GuestsAnswer {
    /// What stays in the field: the parts that are not addresses.
    pub left: String,
    /// What the field says is wrong with them.
    pub wrong: Option<String>,
    pub form: EventFormData,
}

fn unit_of(frequency: Frequency) -> RepeatUnitKind {
    match frequency {
        Frequency::Daily => RepeatUnitKind::Day,
        Frequency::Weekly => RepeatUnitKind::Week,
        Frequency::Monthly => RepeatUnitKind::Month,
        Frequency::Yearly => RepeatUnitKind::Year,
    }
}

fn custom_data(page: CustomForm, custom: &Custom) -> CustomRepeatData {
    CustomRepeatData {
        every: page.every,
        unit: unit_of(custom.frequency),
        unit_titles: page.unit_titles,
        days: page
            .days
            .into_iter()
            .map(|(title, letter, on)| FormDayData { title, letter, on })
            .collect(),
        ends: match custom.ends {
            Ends::Never => RepeatEndKind::Never,
            Ends::On(_) => RepeatEndKind::OnDate,
            Ends::After(_) => RepeatEndKind::AfterTimes,
        },
        until: matches!(custom.ends, Ends::On(_)).then_some(page.until),
        times: page.times,
        words: page.words,
    }
}

/// The rule `data` says, with `start_day` for an end date it names none of.
fn custom_of(data: &CustomRepeatData, start_day: chrono::NaiveDate) -> Custom {
    let frequency = match data.unit {
        RepeatUnitKind::Day => Frequency::Daily,
        RepeatUnitKind::Week => Frequency::Weekly,
        RepeatUnitKind::Month => Frequency::Monthly,
        RepeatUnitKind::Year => Frequency::Yearly,
    };
    let ends = match data.ends {
        RepeatEndKind::Never => 0,
        RepeatEndKind::OnDate => 1,
        RepeatEndKind::AfterTimes => 2,
    };
    CustomForm {
        every: data.every,
        unit: mailrs_client::calendar::editor::frequency_index(frequency),
        unit_titles: Vec::new(),
        days: data
            .days
            .iter()
            .map(|d| (d.title.clone(), d.letter.clone(), d.on))
            .collect(),
        ends,
        until: data
            .until
            .clone()
            .unwrap_or_else(|| start_day.format("%Y-%m-%d").to_string()),
        times: data.times,
        words: String::new(),
    }
    .custom(start_day)
}

/// Rust's sentence for a custom rule, as the page's fields change.
#[uniffi::export]
pub fn custom_repeat_words(custom: CustomRepeatData) -> String {
    let today = chrono::Local::now().date_naive();
    let rule = custom_of(&custom, today);
    mailrs_client::calendar_words::repeat_words(&Repeat::Custom(rule))
}

/// The unit names for "every `every`": day or days, and so on.
#[uniffi::export]
pub fn custom_repeat_units(every: u32) -> Vec<String> {
    unit_titles(every)
}

impl Closable for EventFormData {
    fn closed() -> Self {
        EventFormData::gone()
    }
}

impl Closable for Option<u64> {
    fn closed() -> Self {
        None
    }
}

impl Closable for GuestsAnswer {
    fn closed() -> Self {
        GuestsAnswer {
            left: String::new(),
            wrong: None,
            form: EventFormData::gone(),
        }
    }
}

impl Closable for CustomRepeatData {
    fn closed() -> Self {
        CustomRepeatData {
            every: 1,
            unit: RepeatUnitKind::Week,
            unit_titles: Vec::new(),
            days: Vec::new(),
            ends: RepeatEndKind::Never,
            until: None,
            times: 1,
            words: String::new(),
        }
    }
}

impl Closable for Vec<FormZoneData> {
    fn closed() -> Self {
        Vec::new()
    }
}

impl Closable for bool {
    fn closed() -> Self {
        false
    }
}

impl OpenCalendar {
    /// What the editor needs around the draft: the calendars, which of them
    /// take a moved event, what each provider keeps and where Teams is on.
    fn editor_choices(&self, teams_off: &std::collections::HashSet<String>) -> Choices {
        let accounts = self.accounts.borrow();
        let calendars = self.calendars.borrow();
        Choices {
            writable: mailrs_client::calendar::bar::writable(&accounts, &calendars),
            hidden: self.hidden.borrow().clone(),
            calendars: calendars.clone(),
            moving: accounts
                .iter()
                .filter(|(_, offers, _)| offers.moves_events)
                .map(|(account, _, _)| account.id)
                .collect(),
            offers: accounts
                .iter()
                .map(|(account, offers, _)| (account.id, *offers))
                .collect(),
            teams_defaults: accounts
                .iter()
                .filter(|(account, _, _)| !teams_off.contains(&account.email))
                .map(|(account, _, _)| account.id)
                .collect(),
        }
    }

    /// Opens an editor on `draft`, kept under a fresh key.
    fn open_editor(
        &self,
        owned: &Rc<crate::owner::Owned>,
        draft: Draft,
        hold: Option<Holding>,
    ) -> u64 {
        let teams_off = owned
            .settings
            .settings()
            .teams_disabled_by_default
            .iter()
            .cloned()
            .collect();
        let choices = self.editor_choices(&teams_off);
        let editor = Editor::new(draft, choices, local_zone());
        let key = NEXT_EDITOR.fetch_add(1, Ordering::Relaxed);
        owned.editors.borrow_mut().insert(
            key,
            Rc::new(OpenEditor {
                key,
                aborts: RefCell::default(),
                calendar: self.key,
                editor: RefCell::new(editor),
                closed: Cell::new(false),
                hold,
            }),
        );
        key
    }

    /// Remembers the account a new event went on, so the next one defaults
    /// to it.
    fn remember_account(&self, owned: &Rc<crate::owner::Owned>, account: mailrs_domain::AccountId) {
        if let Some((account, _, _)) = self
            .accounts
            .borrow()
            .iter()
            .find(|(a, _, _)| a.id == account)
        {
            owned.change_settings(Change::LastCalendarAccount(account.email.clone()));
        }
    }
}

#[uniffi::export]
impl CalendarHandle {
    /// The editor on the event `spot` names: its own rules, or a changed
    /// occurrence's series row's. None once the copy has lost it.
    pub async fn edit(
        &self,
        spot: EventSpotData,
    ) -> Result<Option<Arc<EventEditorHandle>>, FfiError> {
        self.edit_with(spot, None).await
    }

    /// The editor on a new event of `kind` at the slot, with the type's
    /// defaults: on the default calendar when it takes the type, else the
    /// first that does. None while no calendar takes new events, and then,
    /// when an account has not granted the calendar, the listener is asked
    /// to take the person to Grant Access.
    pub async fn new_event(
        &self,
        kind: Option<EventTypeKind>,
    ) -> Result<Option<Arc<EventEditorHandle>>, FfiError> {
        self.new_event_with(kind, None).await
    }

    /// The editor on the entry quick create's popover `token` holds, with
    /// the title and choices typed so far.
    pub async fn quick_more(
        &self,
        token: u64,
        title: String,
        calendar: u32,
        kind: EventTypeKind,
    ) -> Result<Option<Arc<EventEditorHandle>>, FfiError> {
        self.quick_more_with(token, title, calendar, kind, None)
            .await
    }
}

impl CalendarHandle {
    async fn edit_with(
        &self,
        spot: EventSpotData,
        hold: Option<Holding>,
    ) -> Result<Option<Arc<EventEditorHandle>>, FfiError> {
        let found = self
            .on_open(move |owned, open| {
                Box::pin(async move {
                    let o = open.occurrence_of(&spot).await?;
                    let rules = open.core_calendar()?.series_rules(&o).await;
                    if !open.live() {
                        return None;
                    }
                    let draft = Draft::open(&o, &rules, local_zone());
                    Some(open.open_editor(&owned, draft, hold))
                })
            })
            .await?;
        Ok(self.handed(found))
    }

    async fn new_event_with(
        &self,
        kind: Option<EventTypeKind>,
        hold: Option<Holding>,
    ) -> Result<Option<Arc<EventEditorHandle>>, FfiError> {
        let found = self
            .on_open(move |owned, open| {
                Box::pin(async move {
                    let (start, end) = quick::slot(
                        open.effective_kind(),
                        open.day.get(),
                        None,
                        None,
                        mailrs_sync::now_millis(),
                        &chrono::Local,
                    );
                    let offered = mailrs_client::calendar::bar::offered(
                        &open.accounts.borrow(),
                        &open.calendars.borrow(),
                        &open.hidden.borrow(),
                    );
                    let settings = owned.settings.settings();
                    let choice = kind.map_or(
                        mailrs_client::calendar::draft::TypeChoice::Event,
                        Into::into,
                    );
                    let draft = quick::typed_draft(
                        choice,
                        &offered,
                        |id| mailrs_client::calendar::bar::offers_of(&open.accounts.borrow(), id),
                        settings.preferred_account(AccountUse::Calendar),
                        settings.last_calendar_account.as_deref(),
                        start,
                        end,
                        chrono::Local::now().date_naive(),
                        local_zone(),
                    );
                    let Some(draft) = draft else {
                        // An account waiting on the calendar permission is why
                        // there is no calendar to write to.
                        let waiting = open
                            .accounts
                            .borrow()
                            .iter()
                            .find(|(_, offers, withheld)| offers.calendar && withheld.calendar)
                            .map(|(account, _, _)| account.id);
                        if let Some(account) = waiting {
                            super::changes::needs_permission(&owned, account);
                        }
                        return None;
                    };
                    Some(open.open_editor(&owned, draft, hold))
                })
            })
            .await?;
        Ok(self.handed(found))
    }

    async fn quick_more_with(
        &self,
        token: u64,
        title: String,
        calendar: u32,
        kind: EventTypeKind,
        hold: Option<Holding>,
    ) -> Result<Option<Arc<EventEditorHandle>>, FfiError> {
        let found = self
            .on_open(move |owned, open| {
                Box::pin(async move {
                    let held = open.quicks.borrow_mut().remove(&token)?;
                    let draft = held.quick.drafted(
                        usize::try_from(calendar).unwrap_or(0),
                        title.trim().to_string(),
                        kind.into(),
                        chrono::Local::now().date_naive(),
                        local_zone(),
                    );
                    Some(open.open_editor(&owned, draft, hold))
                })
            })
            .await?;
        Ok(self.handed(found))
    }

    /// The handle for the editor a job opened under `key`.
    fn handed(&self, key: Option<u64>) -> Option<Arc<EventEditorHandle>> {
        key.map(|key| {
            Arc::new(EventEditorHandle {
                mail: self.mail_weak(),
                key,
            })
        })
    }
}

#[cfg(feature = "fake")]
impl CalendarHandle {
    /// [`CalendarHandle::edit`], with `hold` deciding when each of the
    /// editor's answers is sent, for this crate's tests.
    pub async fn edit_holding(
        &self,
        spot: EventSpotData,
        hold: Arc<dyn EventEditorHold>,
    ) -> Result<Option<Arc<EventEditorHandle>>, FfiError> {
        self.edit_with(spot, Some(hold)).await
    }

    /// [`CalendarHandle::new_event`], with `hold`.
    pub async fn new_event_holding(
        &self,
        kind: Option<EventTypeKind>,
        hold: Arc<dyn EventEditorHold>,
    ) -> Result<Option<Arc<EventEditorHandle>>, FfiError> {
        self.new_event_with(kind, Some(hold)).await
    }
}

/// An event editor Swift has open. Dropping it closes it.
#[derive(uniffi::Object)]
pub struct EventEditorHandle {
    mail: Weak<PenguinMail>,
    key: u64,
}

impl EventEditorHandle {
    /// Runs `job` on the owner's thread with this editor, unless it has
    /// closed: then nothing runs and the answer says so.
    async fn on_editor<T: Closable + Send + 'static>(
        &self,
        job: impl FnOnce(
            Rc<crate::owner::Owned>,
            Rc<OpenEditor>,
        ) -> futures::future::LocalBoxFuture<'static, T>
        + Send
        + 'static,
    ) -> Result<T, FfiError> {
        let Some(mail) = self.mail.upgrade() else {
            return Ok(T::closed());
        };
        let key = self.key;
        mail.run(
            move |owned| -> futures::future::LocalBoxFuture<'static, T> {
                let open = owned
                    .editors
                    .borrow()
                    .get(&key)
                    .cloned()
                    .filter(|open| open.live());
                match open {
                    Some(open) => job(owned, open),
                    None => Box::pin(async { T::closed() }),
                }
            },
        )
        .await
    }

    /// Changes the editor with `change`, then answers the form it leaves.
    async fn changing(
        &self,
        change: impl FnOnce(&mut Editor) + Send + 'static,
    ) -> Result<EventFormData, FfiError> {
        self.on_editor(move |_, open| {
            Box::pin(async move {
                change(&mut open.editor.borrow_mut());
                let form = EventFormData::from(open.editor.borrow().form());
                let form = open.held("form", form).await;
                if open.live() {
                    form
                } else {
                    EventFormData::gone()
                }
            })
        })
        .await
    }
}

#[uniffi::export]
impl EventEditorHandle {
    /// The form as it stands.
    pub async fn form(&self) -> Result<EventFormData, FfiError> {
        self.changing(|_| {}).await
    }

    /// Sets the title and says whether the event can be saved.
    pub async fn set_title(&self, text: String) -> Result<bool, FfiError> {
        self.on_editor(move |_, open| {
            Box::pin(async move {
                open.editor.borrow_mut().set_title(&text);
                let can = open.editor.borrow().draft().can_save();
                open.held("title", can).await
            })
        })
        .await
    }

    pub async fn set_place(&self, text: String) -> Result<(), FfiError> {
        self.on_editor(move |_, open| {
            Box::pin(async move { open.editor.borrow_mut().set_place(&text) })
        })
        .await
    }

    pub async fn set_notes(&self, text: String) -> Result<(), FfiError> {
        self.on_editor(move |_, open| {
            Box::pin(async move { open.editor.borrow_mut().set_notes(&text) })
        })
        .await
    }

    pub async fn set_decline_message(&self, text: String) -> Result<(), FfiError> {
        self.on_editor(move |_, open| {
            Box::pin(async move { open.editor.borrow_mut().set_decline_message(&text) })
        })
        .await
    }

    /// Picks the Type row's entry at `index` of the form's `kinds`.
    pub async fn set_type(&self, index: u32) -> Result<EventFormData, FfiError> {
        self.changing(move |e| e.set_kind(index as usize)).await
    }

    pub async fn set_declines(&self, index: u32) -> Result<EventFormData, FfiError> {
        self.changing(move |e| e.set_declines(index as usize)).await
    }

    pub async fn set_all_day(&self, on: bool) -> Result<EventFormData, FfiError> {
        self.changing(move |e| e.set_all_day(on)).await
    }

    /// Moves the start to `minutes` into `day` (`2026-09-24`); the end
    /// follows. A day that is not one changes nothing.
    pub async fn set_start(&self, day: String, minutes: u32) -> Result<EventFormData, FfiError> {
        self.changing(move |e| {
            if let Ok(day) = chrono::NaiveDate::parse_from_str(&day, "%Y-%m-%d") {
                e.set_start(day, minutes);
            }
        })
        .await
    }

    pub async fn set_end(&self, day: String, minutes: u32) -> Result<EventFormData, FfiError> {
        self.changing(move |e| {
            if let Ok(day) = chrono::NaiveDate::parse_from_str(&day, "%Y-%m-%d") {
                e.set_end(day, minutes);
            }
        })
        .await
    }

    /// Reads the times in the zone `id` names.
    pub async fn set_zone(&self, id: String) -> Result<EventFormData, FfiError> {
        self.changing(move |e| e.set_zone(&id)).await
    }

    /// The zones whose names hold `search`.
    pub async fn zones(&self, search: String) -> Result<Vec<FormZoneData>, FfiError> {
        self.on_editor(move |_, _| {
            Box::pin(async move { Editor::zones(&search).into_iter().map(Into::into).collect() })
        })
        .await
    }

    /// Picks the Repeats row's entry at `index`. The entry after the
    /// presets is Custom…, which changes nothing until the page is done.
    pub async fn set_repeat(&self, index: u32) -> Result<EventFormData, FfiError> {
        self.changing(move |e| e.set_repeat(index as usize)).await
    }

    /// The Custom page, seeded from the draft's own rule.
    pub async fn custom_repeat(&self) -> Result<CustomRepeatData, FfiError> {
        self.on_editor(move |_, open| {
            Box::pin(async move {
                let editor = open.editor.borrow();
                let custom = editor.custom_repeat();
                custom_data(CustomForm::of(&custom, editor.start_day()), &custom)
            })
        })
        .await
    }

    /// Takes the Custom page's rule as the draft's repeat.
    pub async fn set_custom_repeat(
        &self,
        custom: CustomRepeatData,
    ) -> Result<EventFormData, FfiError> {
        self.changing(move |e| {
            let rule = custom_of(&custom, e.start_day());
            e.set_custom_repeat(rule);
        })
        .await
    }

    /// Picks the calendar at `index` of the form's `calendars`.
    pub async fn set_calendar(&self, index: u32) -> Result<EventFormData, FfiError> {
        self.changing(move |e| e.set_calendar(index as usize)).await
    }

    /// Adds the guests the field's `text` names. What is no address stays
    /// in the field, with Rust's words for what is wrong with it.
    pub async fn add_guests(&self, text: String) -> Result<GuestsAnswer, FfiError> {
        self.on_editor(move |_, open| {
            Box::pin(async move {
                let left = open.editor.borrow_mut().take_guests(&text);
                let wrong = (!left.is_empty())
                    .then(|| fill(&gettext("Not an address: {text}"), &[("text", &left)]));
                let form = EventFormData::from(open.editor.borrow().form());
                let form = open.held("form", form).await;
                if open.live() {
                    GuestsAnswer { left, wrong, form }
                } else {
                    GuestsAnswer::closed()
                }
            })
        })
        .await
    }

    pub async fn remove_guest(&self, index: u32) -> Result<EventFormData, FfiError> {
        self.changing(move |e| e.remove_guest(index as usize)).await
    }

    pub async fn set_video_call(&self, on: bool) -> Result<EventFormData, FfiError> {
        self.changing(move |e| e.set_video_call(on)).await
    }

    pub async fn add_reminder(&self) -> Result<EventFormData, FfiError> {
        self.changing(|e| e.add_reminder()).await
    }

    pub async fn set_reminder(
        &self,
        index: u32,
        minutes: u32,
        by_email: bool,
    ) -> Result<EventFormData, FfiError> {
        self.changing(move |e| e.set_reminder(index as usize, minutes, by_email))
            .await
    }

    pub async fn remove_reminder(&self, index: u32) -> Result<EventFormData, FfiError> {
        self.changing(move |e| e.remove_reminder(index as usize))
            .await
    }

    /// Picks the colour at `index` of the form's `colors`, or the
    /// calendar's own for the first, which has none.
    pub async fn set_color(&self, index: Option<u32>) -> Result<EventFormData, FfiError> {
        self.changing(move |e| e.set_color(index.and_then(|i| (i as usize).checked_sub(1))))
            .await
    }

    pub async fn set_busy(&self, on: bool) -> Result<EventFormData, FfiError> {
        self.changing(move |e| e.set_busy(on)).await
    }

    pub async fn set_private(&self, on: bool) -> Result<EventFormData, FfiError> {
        self.changing(move |e| e.set_private(on)).await
    }

    /// Attaches the file at `path`: it goes up to the account's Drive with a
    /// row that shows how far it got (`uploads` reads it), and joins the
    /// event once Drive answers. An account without Drive access gets the
    /// listener's `needs_permission` and no file.
    pub async fn attach(&self, path: String) -> Result<EventFormData, FfiError> {
        self.on_editor(move |owned, open| {
            Box::pin(async move {
                if open.editor.borrow().can_attach() {
                    open.start_upload(&owned, &path);
                }
                let form = EventFormData::from(open.editor.borrow().form());
                let form = open.held("form", form).await;
                if open.live() {
                    form
                } else {
                    EventFormData::gone()
                }
            })
        })
        .await
    }

    /// Stops upload `id` and takes its row off the list.
    pub async fn cancel_upload(&self, id: u64) -> Result<EventFormData, FfiError> {
        self.on_editor(move |_, open| {
            Box::pin(async move {
                if open.editor.borrow_mut().cancel_upload(id)
                    && let Some(abort) = open.aborts.borrow_mut().remove(&id)
                {
                    abort.abort();
                }
                EventFormData::from(open.editor.borrow().form())
            })
        })
        .await
    }

    /// Takes the file at `index` off the event. The file itself stays where
    /// it is, on Drive or on this computer.
    pub async fn detach(&self, index: u32) -> Result<EventFormData, FfiError> {
        self.changing(move |e| e.detach(index as usize)).await
    }

    /// Whether the guests may open the file at `index`.
    pub async fn set_share(&self, index: u32, on: bool) -> Result<EventFormData, FfiError> {
        self.changing(move |e| e.set_share(index as usize, on))
            .await
    }

    /// The form as the uploads stand now, for Swift to read while a file
    /// goes up.
    pub async fn uploads(&self) -> Result<EventFormData, FfiError> {
        self.form().await
    }

    /// Asks the listener to take the person to Grant Access for Drive, from
    /// a waiting file's button.
    pub async fn grant_access(&self) -> Result<(), FfiError> {
        self.on_editor(move |owned, open| {
            Box::pin(async move {
                let account = open.editor.borrow().account();
                super::changes::needs_permission_for(
                    &owned,
                    account,
                    mailrs_client::permission::Permission::Drive,
                );
            })
        })
        .await
    }

    /// Hands the draft over to be written and answers true. The copy's
    /// question and the outcome go to the calendar listener, as GTK's
    /// dialog closes before its question. False for an event with no
    /// title, or an editor or calendar that had closed.
    pub async fn save(&self) -> Result<bool, FfiError> {
        self.on_editor(move |owned, open| {
            Box::pin(async move {
                if !open.editor.borrow().draft().can_save() {
                    return false;
                }
                // A file still going up joins the event as waiting, for the
                // queue to upload with it.
                let stopped = open.editor.borrow_mut().hand_uploads_to_queue();
                open.stop_uploads();
                let _ = stopped;
                let draft = open.editor.borrow().draft().clone();
                let calendar = owned.calendars_open.borrow().get(&open.calendar).cloned();
                let Some(calendar) = calendar.filter(|c| c.live()) else {
                    return false;
                };
                let Some(run) = calendar.run() else {
                    return false;
                };
                // The editor goes with the save: the write belongs to the
                // calendar, which outlives the sheet.
                open.closed.set(true);
                owned.editors.borrow_mut().remove(&open.key);
                let work = Rc::clone(&owned);
                owned.tasks.spawner().spawn(Box::pin(async move {
                    let account = draft.account_id;
                    let is_new = draft.is_new();
                    let done = run.change(rules::saving(&draft, local_zone())).await;
                    if done == mailrs_client::calendar::run::Outcome::Done && is_new {
                        calendar.remember_account(&work, account);
                    }
                }));
                true
            })
        })
        .await
    }

    /// Closes the editor: answers still on their way are dropped.
    pub fn close(&self) {
        let Some(mail) = self.mail.upgrade() else {
            return;
        };
        let key = self.key;
        mail.post(move |owned| {
            if let Some(open) = owned.editors.borrow_mut().remove(&key) {
                open.closed.set(true);
                open.stop_uploads();
            }
        });
    }
}

impl Drop for EventEditorHandle {
    fn drop(&mut self) {
        self.close();
    }
}

/// Takes down the editors a closing calendar opened.
pub(super) fn close_for(owned: &crate::owner::Owned, calendar: u64) {
    owned.editors.borrow_mut().retain(|_, open| {
        if open.calendar == calendar {
            open.closed.set(true);
            open.stop_uploads();
            false
        } else {
            true
        }
    });
}
