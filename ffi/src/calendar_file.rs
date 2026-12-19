//! A calendar file opened with the app: its card, the calendars its
//! events can go on, and adding them.
//!
//! `client::calendar_file` reads the file, words what it gives and says
//! whether a window already open for it is raised or replaced;
//! `client::invitation` holds the card. This keeps the card between the
//! calls Swift makes and drops an answer for a window that closed.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::Weak;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, UNIX_EPOCH};

use chrono::Local;
use mailrs_client::calendar_file::{
    Calendars, CoreCalendars, Opened, Reopen, Stamp, needs_permission_line, no_calendar_note,
    offer, read, reopen, showing,
};
use mailrs_client::invitation::answers::{Imported, add_failed_line, import};
use mailrs_client::invitation::card::Held;
use mailrs_domain::translate::gettext;

use crate::compose::accounts;
use crate::owner::Owned;
use crate::{FfiError, InvitationCardData, PenguinMail};

/// Where an open calendar file goes. Swift implements it; every call
/// comes on the owner's thread, so an implementation hops to its own
/// actor.
#[uniffi::export(with_foreign)]
pub trait CalendarFileSink: Send + Sync {
    /// The card for the file's events, or None to take it away. It comes
    /// again as the calendars arrive and after an add.
    fn card(&self, card: Option<InvitationCardData>);
    /// The file gave no events: the window's title and what it says.
    fn problem(&self, title: String, why: String);
    /// A line under the card, or None to take it away.
    fn note(&self, note: Option<String>);
    /// Something to say at the bottom of the window.
    fn toast(&self, text: String);
}

/// What a file looked like when it was read, for telling whether a
/// window already open for it is still its own.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FileStampData {
    /// The file could not be statted: it is gone or unreadable.
    pub missing: bool,
    /// When it was last written, in milliseconds since 1970.
    pub modified_ms: Option<i64>,
    pub len: u64,
}

impl From<Option<Stamp>> for FileStampData {
    fn from(stamp: Option<Stamp>) -> FileStampData {
        match stamp {
            None => FileStampData {
                missing: true,
                modified_ms: None,
                len: 0,
            },
            Some(stamp) => FileStampData {
                missing: false,
                modified_ms: stamp.modified.and_then(|at| {
                    let since = at.duration_since(UNIX_EPOCH).ok()?;
                    i64::try_from(since.as_millis()).ok()
                }),
                len: stamp.len,
            },
        }
    }
}

impl FileStampData {
    fn stamp(&self) -> Option<Stamp> {
        (!self.missing).then(|| Stamp {
            modified: self
                .modified_ms
                .and_then(|ms| u64::try_from(ms).ok())
                .map(|ms| UNIX_EPOCH + Duration::from_millis(ms)),
            len: self.len,
        })
    }
}

/// What to do with a window already open for a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ReopenKind {
    /// No window holds the file: open one.
    Fresh,
    /// A window holds the file as it is: bring it forward.
    Raise,
    /// A window holds an older read of it: close that one, open a fresh
    /// one.
    Replace,
}

/// How to open a file, and what to remember about the window that does.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CalendarFilePlan {
    /// The path the file is known by, with links resolved, so one file
    /// opened by two names is one file.
    pub path: String,
    /// The stamp to keep with the window, and to hand back next time.
    pub stamp: FileStampData,
    pub reopen: ReopenKind,
}

/// Says what opening `path` should do, given the stamp `held` that a
/// window already open for it keeps, if one is.
#[uniffi::export]
pub fn calendar_file_plan(path: String, held: Option<FileStampData>) -> CalendarFilePlan {
    let known = std::fs::canonicalize(&path).unwrap_or_else(|_| PathBuf::from(&path));
    let now = Stamp::of(&known);
    let reopen = reopen(held.map(|held| held.stamp()), now);
    CalendarFilePlan {
        path: known.to_string_lossy().into_owned(),
        stamp: now.into(),
        reopen: match reopen {
            Reopen::Fresh => ReopenKind::Fresh,
            Reopen::Raise => ReopenKind::Raise,
            Reopen::Replace => ReopenKind::Replace,
        },
    }
}

static NEXT_FILE: AtomicU64 = AtomicU64::new(0);

/// A calendar file Swift has open. Dropping it closes the file.
#[derive(uniffi::Object)]
pub struct CalendarFileHandle {
    /// Weak, so an open file does not keep the core alive.
    mail: Weak<PenguinMail>,
    key: u64,
}

#[uniffi::export]
impl PenguinMail {
    /// Opens the calendar file at `path`. The card, or the reason there is
    /// none, comes through `sink`.
    pub fn open_calendar_file(
        self: Arc<Self>,
        path: String,
        sink: Arc<dyn CalendarFileSink>,
    ) -> Arc<CalendarFileHandle> {
        let key = NEXT_FILE.fetch_add(1, Ordering::Relaxed);
        self.post(move |owned| {
            let open = Rc::new(OpenFile {
                sink,
                card: RefCell::new(None),
                closed: Cell::new(false),
            });
            owned
                .calendar_files
                .borrow_mut()
                .insert(key, Rc::clone(&open));
            let owned = Rc::clone(owned);
            let tasks = owned.tasks.spawner();
            tasks.spawn(Box::pin(open.show(owned, PathBuf::from(path))));
        });
        Arc::new(CalendarFileHandle {
            mail: Arc::downgrade(&self),
            key,
        })
    }
}

#[uniffi::export]
impl CalendarFileHandle {
    /// Adds the file's events to `calendar` of `account`, one of the
    /// card's `targets`. `picked` names the events by their place on the
    /// card, and none means every one. Says what to tell the person, which
    /// is empty when nothing needs saying, or fails with words for a toast.
    pub async fn add(
        &self,
        account: i64,
        calendar: String,
        picked: Vec<u32>,
    ) -> Result<String, FfiError> {
        let mail = self.mail.upgrade().ok_or(FfiError::Closed)?;
        let key = self.key;
        mail.run(move |owned| {
            let open = owned.calendar_files.borrow().get(&key).cloned();
            Box::pin(async move {
                match open {
                    Some(open) => open.add(&owned, account, calendar, picked).await,
                    None => Err(FfiError::Closed),
                }
            })
        })
        .await?
    }

    /// Shows the calendar on the first event of the file, once added.
    /// False when the card has no place for it or no calendar is open.
    pub async fn show_in_calendar(&self) -> Result<bool, FfiError> {
        let mail = self.mail.upgrade().ok_or(FfiError::Closed)?;
        let key = self.key;
        mail.run(move |owned| {
            let open = owned.calendar_files.borrow().get(&key).cloned();
            Box::pin(async move {
                let Some(open) = open else {
                    return Err(FfiError::Closed);
                };
                let spot = open
                    .card
                    .borrow()
                    .as_ref()
                    .and_then(|held| held.showing().on_calendar.clone());
                let Some(spot) = spot else {
                    return Ok(false);
                };
                let spot = crate::calendar::EventSpotData {
                    account: spot.account_id,
                    calendar: spot.calendar,
                    id: spot.id,
                    start: spot.start,
                };
                Ok(owned.show_calendar_on(&spot).await)
            })
        })
        .await?
    }
}

impl Drop for CalendarFileHandle {
    fn drop(&mut self) {
        let Some(mail) = self.mail.upgrade() else {
            return;
        };
        let key = self.key;
        mail.post(move |owned| {
            if let Some(gone) = owned.calendar_files.borrow_mut().remove(&key) {
                gone.closed.set(true);
            }
        });
    }
}

/// One open calendar file on the owner.
pub(crate) struct OpenFile {
    sink: Arc<dyn CalendarFileSink>,
    /// The card the file makes, once its events are read.
    card: RefCell<Option<Held>>,
    /// Set when Swift let go of the handle: nothing more is said.
    closed: Cell<bool>,
}

impl OpenFile {
    /// Reads the file, puts up its card, and fills the card's calendars in
    /// when they arrive.
    async fn show(self: Rc<Self>, owned: Rc<Owned>, path: PathBuf) {
        let reading = path.clone();
        let opened = match owned
            .core
            .runtime()
            .spawn_blocking(move || read(Path::new(&reading)))
            .await
        {
            Ok(opened) => opened,
            Err(err) => Opened::Problem {
                title: gettext("Could Not Open This File"),
                why: err.to_string(),
            },
        };
        let events = match opened {
            Opened::Events(events) => events,
            Opened::Problem { title, why } => {
                if !self.closed.get() {
                    self.sink.problem(title, why);
                }
                return;
            }
        };
        let settings = owned.settings.settings();
        let all = match accounts(&owned, &settings).await {
            Ok(all) => all,
            Err(err) => {
                tracing::info!(error = %err, "could not read the accounts for a calendar file");
                Vec::new()
            }
        };
        let calendars = CoreCalendars {
            core: &owned.core,
            accounts: &all,
        };
        let usable = calendars.accounts();
        let me = usable.iter().map(|(_, email)| email.clone()).collect();
        let Some(showing) = showing(events, me) else {
            return;
        };
        let uid = showing.invitation.uid.clone();
        self.card.replace(Some(Held::new(showing).file_owned()));
        if self.closed.get() {
            return;
        }
        self.draw();
        if usable.is_empty() {
            // The card would only hand the file to the desktop, which is
            // not what Add to Calendar means here.
            self.sink.note(Some(no_calendar_note()));
            return;
        }
        let targets = offer(&calendars).await;
        if self.closed.get() {
            return;
        }
        if let Some(held) = self.card.borrow_mut().as_mut() {
            held.set_targets(&uid, targets);
        }
        self.draw();
    }

    fn draw(&self) {
        let card = self
            .card
            .borrow()
            .as_ref()
            .map(|held| InvitationCardData::from(held.card(Local::now())));
        self.sink.card(card);
    }

    async fn add(
        &self,
        owned: &Rc<Owned>,
        account: i64,
        calendar: String,
        picked: Vec<u32>,
    ) -> Result<String, FfiError> {
        let held = self.card.borrow().as_ref().map(|held| {
            let showing = held.showing();
            let target = held
                .targets()
                .iter()
                .find(|t| t.account_id == account && t.calendar == calendar)
                .cloned();
            let all: Vec<_> = std::iter::once(&showing.invitation)
                .chain(&showing.also)
                .cloned()
                .collect();
            (showing.invitation.uid.clone(), target, all)
        });
        let Some((uid, Some(target), all)) = held else {
            return Err(FfiError::failed("the card offers no such calendar"));
        };
        let events: Vec<_> = match picked.is_empty() {
            true => all,
            false => all
                .into_iter()
                .enumerate()
                .filter(|(index, _)| picked.contains(&(*index as u32)))
                .map(|(_, event)| event)
                .collect(),
        };
        let done = import(&owned.core, target, events)
            .await
            .map_err(|reason| FfiError::Failed {
                reason: add_failed_line(&reason),
            })?;
        // The calendar reads its copy again whatever became of the window.
        owned.calendar_changed();
        owned.calendars_now();
        match done {
            Imported::Nothing(line) => Ok(line),
            Imported::NeedsPermission => Ok(needs_permission_line()),
            Imported::Added {
                calendar,
                spots,
                toast,
            } => {
                if self.closed.get() {
                    return Ok(String::new());
                }
                if let Some(held) = self.card.borrow_mut().as_mut() {
                    held.set_added(&uid, &calendar, &spots);
                }
                self.draw();
                Ok(toast.unwrap_or_default())
            }
        }
    }
}
