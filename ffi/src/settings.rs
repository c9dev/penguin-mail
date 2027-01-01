//! The person's settings through `PenguinMail`: what Swift reads and
//! changes, with every change going through `Owned::change_settings` so
//! the core carries out what it brings.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};

use futures::future::LocalBoxFuture;
use mailrs_client::preferences::{self, hours, keyboard, pane};
use mailrs_client::settings::{ColorScheme, Settings, ShortcutOverride};
use mailrs_client::shortcuts::mac::Press;
use mailrs_domain::translate::{fill, fill_plural, gettext};

use crate::PenguinMail;
use crate::error::FfiError;
use crate::owner::Owned;

mod accounts;
mod ai;
pub(crate) mod panes;
mod servers;

pub use accounts::{
    AccountListRow, AccountPane, AccountsPane, CalendarRowData, ContactsData, GmailLineData,
    GmailSignatureImport, GrantData, MissingData, PickerData, ReadMoreLink, SenderData,
    SenderListRow, SenderSignatureData, SendersData, ServerLineData, ServersData, ServiceKindData,
    SharedData, SubscribedData,
};
pub use ai::{
    AddressFieldData, AiConversationData, AiLanguageData, AiNoteData, AiPageData, AiValue,
    AllowedData, AllowedToolData, ConnectionRowData, ConnectionsData, EnteredData, FoundData,
    FoundRowData, KeyFieldData, McpData, McpEditorData, McpInputData, McpKindData, McpRowData,
    McpTokenData, McpValuesData, ModelPickerData, OutsideData, PickRowData, ProviderFieldData,
    RoundsData, SkillNetworkData, SkillRowData, SkillsData, TestedData, UseRowData, UsedForData,
    WebData, WebKeyData, WebShowsData,
};
pub use panes::{
    DayData, HourData, ImageSenderRow, ImageSenders, KeyPlanData, KeyPressData, KeyRowData,
    KeySectionData, KeyboardPane, NeverRowData, PaneGroup, PaneKind, PaneRow, SettingsHit,
    TemplateData, TemplateRow, TemplateSaved, TemplatesWords, WorkingHoursData,
};
pub use panes::{PrivacyCounts, PrivacyRow, StorageQuestion};
pub use servers::{TypedServerGroupData, TypedServerInput, TypedServersData, TypedServersOutcome};

/// Lets this crate's tests hold an answer back until the handle closed.
#[cfg(feature = "fake")]
pub trait SettingsHold: Send + Sync {
    /// Awaited once a read is done and before its answer leaves the owner.
    fn answered(&self) -> Option<futures::future::BoxFuture<'static, ()>>;
}

#[cfg(feature = "fake")]
type Holding = Arc<dyn SettingsHold>;
#[cfg(not(feature = "fake"))]
type Holding = std::convert::Infallible;

static NEXT_SETTINGS: AtomicU64 = AtomicU64::new(0);

/// What the owner keeps for one open Settings window.
pub(crate) struct OpenSettings {
    closed: Cell<bool>,
    /// What the last look for servers and tools on this computer found,
    /// which Use picks from by its place in the list.
    found: RefCell<Vec<mailrs_client::preferences::ai::connections::Detected>>,
    /// The list that swaps two keys, while the person is asked.
    pending_swap: RefCell<Option<Vec<ShortcutOverride>>>,
    #[cfg(feature = "fake")]
    hold: Option<Holding>,
}

/// Light, dark, or the system's own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum SchemeKind {
    System,
    Light,
    Dark,
}

impl From<ColorScheme> for SchemeKind {
    fn from(scheme: ColorScheme) -> SchemeKind {
        match scheme {
            ColorScheme::System => SchemeKind::System,
            ColorScheme::Light => SchemeKind::Light,
            ColorScheme::Dark => SchemeKind::Dark,
        }
    }
}

/// How the app dresses: what Swift applies to its windows at start and
/// whenever `SettingsChanged` names the theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct AppearanceData {
    pub scheme: SchemeKind,
}

#[uniffi::export]
impl PenguinMail {
    /// The style the person chose.
    pub async fn appearance(&self) -> Result<AppearanceData, FfiError> {
        self.run(|owned| -> LocalBoxFuture<'static, AppearanceData> {
            Box::pin(async move {
                AppearanceData {
                    scheme: owned.settings.settings().color_scheme.into(),
                }
            })
        })
        .await
    }
}

/// How full an account's server says it is.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SpaceData {
    /// The row's second line: the amount, or why there is none.
    pub line: String,
    /// How full, from 0 to 1. None draws no gauge.
    pub fraction: Option<f64>,
    /// The word at the gauge's end: "Full" or "42%".
    pub end: Option<String>,
    pub full: bool,
    pub nearly_full: bool,
}

#[uniffi::export]
impl PenguinMail {
    /// Space on the Server for `account`, as the last successful read left
    /// it. `EngineEvent::StorageChanged` says when to ask again.
    pub async fn space(&self, account: i64) -> Result<SpaceData, FfiError> {
        self.run(
            move |owned| -> LocalBoxFuture<'static, Result<SpaceData, FfiError>> {
                Box::pin(async move {
                    let found = owned.core.read(mailrs_store::accounts::list_accounts).await;
                    let provider = found
                        .map_err(FfiError::failed)?
                        .into_iter()
                        .find(|a| a.id == account)
                        .map(|a| a.provider)
                        .ok_or_else(|| FfiError::failed("no such account"))?;
                    let gauge = mailrs_client::preferences::space::gauge(
                        owned.storage.snapshot().get(&account).copied(),
                        provider,
                    );
                    Ok(SpaceData {
                        line: gauge.line,
                        fraction: gauge.fraction,
                        end: gauge.end,
                        full: gauge.full,
                        nearly_full: gauge.nearly_full,
                    })
                })
            },
        )
        .await?
    }
}

/// A Settings window Swift has open. Dropping it closes the window, and
/// every answer still on its way is dropped.
#[derive(uniffi::Object)]
pub struct SettingsHandle {
    mail: Weak<PenguinMail>,
    key: u64,
}

#[uniffi::export]
impl PenguinMail {
    /// Opens the Settings window's side of the core.
    pub async fn open_settings(self: Arc<Self>) -> Result<Arc<SettingsHandle>, FfiError> {
        self.open_settings_with(None).await
    }
}

impl PenguinMail {
    /// [`PenguinMail::open_settings`], with `hold` deciding when each
    /// answer leaves the owner, for this crate's tests.
    #[cfg(feature = "fake")]
    pub async fn open_settings_holding(
        self: Arc<Self>,
        hold: Arc<dyn SettingsHold>,
    ) -> Result<Arc<SettingsHandle>, FfiError> {
        self.open_settings_with(Some(hold)).await
    }

    async fn open_settings_with(
        self: Arc<Self>,
        hold: Option<Holding>,
    ) -> Result<Arc<SettingsHandle>, FfiError> {
        let key = NEXT_SETTINGS.fetch_add(1, Ordering::Relaxed);
        self.run(move |owned| -> LocalBoxFuture<'static, ()> {
            Box::pin(async move {
                #[cfg(not(feature = "fake"))]
                let _ = hold;
                owned.settings_open.borrow_mut().insert(
                    key,
                    Rc::new(OpenSettings {
                        closed: Cell::new(false),
                        found: RefCell::default(),
                        pending_swap: RefCell::default(),
                        #[cfg(feature = "fake")]
                        hold,
                    }),
                );
            })
        })
        .await?;
        Ok(Arc::new(SettingsHandle {
            mail: Arc::downgrade(&self),
            key,
        }))
    }
}

impl SettingsHandle {
    fn mail(&self) -> Result<Arc<PenguinMail>, FfiError> {
        self.mail.upgrade().ok_or(FfiError::Closed)
    }

    /// Runs `job` on the owner for this window. Its answer is dropped, and
    /// the call ends Closed, when the window closed meanwhile; a change the
    /// job made still stands.
    pub(crate) async fn ask<T: Send + 'static>(
        &self,
        job: impl FnOnce(Rc<Owned>, Rc<OpenSettings>) -> LocalBoxFuture<'static, T> + Send + 'static,
    ) -> Result<T, FfiError> {
        let key = self.key;
        self.mail()?
            .run(
                move |owned| -> LocalBoxFuture<'static, Result<T, FfiError>> {
                    Box::pin(async move {
                        let Some(open) = owned.settings_open.borrow().get(&key).cloned() else {
                            return Err(FfiError::Closed);
                        };
                        let value = job(Rc::clone(&owned), Rc::clone(&open)).await;
                        #[cfg(feature = "fake")]
                        if let Some(hold) = &open.hold
                            && let Some(wait) = hold.answered()
                        {
                            wait.await;
                        }
                        if open.closed.get() {
                            Err(FfiError::Closed)
                        } else {
                            Ok(value)
                        }
                    })
                },
            )
            .await?
    }
}

fn working_hours(settings: &Settings) -> WorkingHoursData {
    let day_names = hours::days();
    let worked = settings.working_hours;
    WorkingHoursData {
        title: gettext("Working Hours"),
        words: hours::words(&worked),
        start: u32::from(worked.start_minutes / 60),
        end: u32::from(worked.end_minutes / 60),
        starts: hours::start_hours()
            .into_iter()
            .map(|value| HourData {
                value,
                label: hours::hour_label(value),
            })
            .collect(),
        ends: hours::end_hours()
            .into_iter()
            .map(|value| HourData {
                value,
                label: hours::hour_label(value),
            })
            .collect(),
        days: day_names
            .into_iter()
            .zip(worked.days)
            .map(|(day, on)| DayData {
                initial: day.initial,
                name: day.name,
                on,
            })
            .collect(),
    }
}

fn template_row(template: &mailrs_store::templates::Template) -> TemplateRow {
    TemplateRow {
        id: template.id,
        name: template.name.clone(),
        summary: mailrs_client::templates::summary(template),
        edit_name: fill(&gettext("Edit {template}"), &[("template", &template.name)]),
        delete_name: fill(
            &gettext("Delete {template}"),
            &[("template", &template.name)],
        ),
    }
}

#[uniffi::export]
impl SettingsHandle {
    /// The Reading pane's rows.
    pub async fn reading(&self) -> Result<Vec<PaneGroup>, FfiError> {
        self.ask(|owned, _| {
            Box::pin(async move { panes::groups(pane::reading(&owned.settings.settings())) })
        })
        .await
    }

    /// The Appearance pane's rows.
    pub async fn appearance_rows(&self) -> Result<Vec<PaneGroup>, FfiError> {
        self.ask(|owned, _| {
            Box::pin(async move { panes::groups(pane::appearance(&owned.settings.settings())) })
        })
        .await
    }

    /// The Notifications pane's rows.
    pub async fn notifications(&self) -> Result<Vec<PaneGroup>, FfiError> {
        self.ask(|owned, _| {
            Box::pin(async move { panes::groups(pane::notifications(&owned.settings.settings())) })
        })
        .await
    }

    /// The Calendar pane's own settings; the working hours and the
    /// accounts' rows come separately.
    pub async fn calendar(&self) -> Result<Vec<PaneGroup>, FfiError> {
        self.ask(|owned, _| {
            Box::pin(async move { panes::groups(pane::calendar(&owned.settings.settings())) })
        })
        .await
    }

    /// The Writing pane's New Messages rows.
    pub async fn writing(&self) -> Result<Vec<PaneGroup>, FfiError> {
        self.ask(|owned, _| {
            Box::pin(async move { panes::groups(pane::writing(&owned.settings.settings())) })
        })
        .await
    }

    /// The Startup rows, which the Sync pane shows under its own.
    pub async fn startup(&self) -> Result<Vec<PaneGroup>, FfiError> {
        self.ask(|owned, _| {
            Box::pin(async move {
                let settings = owned.settings.settings();
                panes::groups(pane::startup(&settings, owned.updates.can_check()))
            })
        })
        .await
    }

    /// The Sync pane's rows.
    pub async fn sync(&self) -> Result<Vec<PaneGroup>, FfiError> {
        self.ask(|owned, _| {
            Box::pin(async move { panes::groups(pane::sync(&owned.core.sync_config())) })
        })
        .await
    }

    /// The Storage pane's choices about keeping mail.
    pub async fn storage(&self) -> Result<Vec<PaneGroup>, FfiError> {
        self.ask(|owned, _| {
            Box::pin(async move { panes::groups(pane::storage(&owned.core.sync_config())) })
        })
        .await
    }

    /// The question to ask before `index` of the choice `key` applies, or
    /// nothing when it takes no mail away.
    pub async fn storage_question(
        &self,
        key: String,
        index: u32,
    ) -> Result<Option<StorageQuestion>, FfiError> {
        self.ask(move |owned, _| {
            Box::pin(async move {
                if key != "window" {
                    return None;
                }
                let now = owned.core.sync_config();
                let next = pane::set_sync(&now, &key, index as usize)?;
                let days = |c: &mailrs_sync::config::SyncConfig| {
                    c.window_days.unwrap_or(mailrs_sync::DEFAULT_WINDOW_DAYS)
                };
                let question = preferences::storage::shorter(days(&now), days(&next))?;
                Some(StorageQuestion {
                    title: question.title,
                    body: question.body,
                    confirm: question.confirm,
                    cancel: gettext("Cancel"),
                })
            })
        })
        .await
    }

    /// The Privacy pane's own settings.
    pub async fn privacy(&self) -> Result<Vec<PaneGroup>, FfiError> {
        self.ask(|owned, _| {
            Box::pin(async move { panes::groups(pane::privacy(&owned.settings.settings())) })
        })
        .await
    }

    /// The counts of what was kept from senders.
    pub async fn privacy_counts(&self) -> Result<PrivacyCounts, FfiError> {
        self.ask(|owned, _| Box::pin(async move { privacy_counts(&owned).await }))
            .await?
    }

    /// Sets the counts to zero and starts them again today.
    pub async fn start_privacy_again(&self) -> Result<PrivacyCounts, FfiError> {
        self.ask(|owned, _| {
            Box::pin(async move {
                let now = chrono::Utc::now().timestamp_millis();
                owned
                    .core
                    .write(move |c| mailrs_store::privacy::start_again(c, now))
                    .await
                    .map_err(FfiError::failed)?;
                privacy_counts(&owned).await
            })
        })
        .await?
    }

    /// Changes a switch. False for a key that is no switch.
    pub async fn set_switch(&self, key: String, on: bool) -> Result<bool, FfiError> {
        self.ask(move |owned, _| {
            Box::pin(async move {
                let Some(change) = pane::switch_change(&key, on) else {
                    return false;
                };
                owned.change_settings(change);
                true
            })
        })
        .await
    }

    /// Changes a choice. False for a key or index that names nothing.
    pub async fn set_choice(&self, key: String, index: u32) -> Result<bool, FfiError> {
        self.ask(move |owned, _| {
            Box::pin(async move {
                let settings = owned.settings.settings();
                let Some(change) = pane::choice_change(&settings, &key, index as usize) else {
                    return false;
                };
                owned.change_settings(change);
                true
            })
        })
        .await
    }

    /// Changes a sync choice at once and restarts the accounts' loops
    /// with it. False for a key or index that names nothing, or when the
    /// settings could not be saved.
    pub async fn set_sync(&self, key: String, index: u32) -> Result<bool, FfiError> {
        self.ask(move |owned, _| {
            Box::pin(async move {
                let Some(next) = pane::set_sync(&owned.core.sync_config(), &key, index as usize)
                else {
                    return false;
                };
                owned.core.update_sync(next).is_ok()
            })
        })
        .await
    }

    /// The working day.
    pub async fn working_hours(&self) -> Result<WorkingHoursData, FfiError> {
        self.ask(|owned, _| Box::pin(async move { working_hours(&owned.settings.settings()) }))
            .await
    }

    /// Starts the day at `hour`; an end at or before it moves an hour after.
    pub async fn set_working_start(&self, hour: u32) -> Result<WorkingHoursData, FfiError> {
        self.ask(move |owned, _| {
            Box::pin(async move {
                let now = owned.settings.settings().working_hours;
                owned.change_settings(mailrs_client::settings::Change::WorkingHours(
                    hours::starting_at(now, hour),
                ));
                working_hours(&owned.settings.settings())
            })
        })
        .await
    }

    /// Ends the day at `hour`; a start at or after it moves an hour before.
    pub async fn set_working_end(&self, hour: u32) -> Result<WorkingHoursData, FfiError> {
        self.ask(move |owned, _| {
            Box::pin(async move {
                let now = owned.settings.settings().working_hours;
                owned.change_settings(mailrs_client::settings::Change::WorkingHours(
                    hours::ending_at(now, hour),
                ));
                working_hours(&owned.settings.settings())
            })
        })
        .await
    }

    /// Works or rests on weekday `index`, Monday first.
    pub async fn set_working_day(
        &self,
        index: u32,
        on: bool,
    ) -> Result<WorkingHoursData, FfiError> {
        self.ask(move |owned, _| {
            Box::pin(async move {
                let mut now = owned.settings.settings().working_hours;
                if let Some(day) = now.days.get_mut(index as usize) {
                    *day = on;
                    owned.change_settings(mailrs_client::settings::Change::WorkingHours(now));
                }
                working_hours(&owned.settings.settings())
            })
        })
        .await
    }

    /// The languages Never Translate lists.
    pub async fn never_translate(&self) -> Result<Vec<NeverRowData>, FfiError> {
        self.ask(|owned, _| {
            Box::pin(async move {
                preferences::never_translate(&owned.settings.settings())
                    .into_iter()
                    .map(|row| NeverRowData {
                        code: row.code,
                        name: row.name,
                        never: row.never,
                    })
                    .collect()
            })
        })
        .await
    }

    /// Offers or stops offering a translation of `code`.
    pub async fn set_never_translate(&self, code: String, never: bool) -> Result<(), FfiError> {
        self.ask(move |owned, _| {
            Box::pin(async move {
                owned.change_settings(mailrs_client::settings::Change::NeverTranslate {
                    language: code,
                    never,
                });
            })
        })
        .await
    }

    /// The senders whose images load without asking.
    pub async fn image_senders(&self) -> Result<ImageSenders, FfiError> {
        self.ask(|owned, _| Box::pin(async move { image_senders(&owned).await }))
            .await
    }

    /// Stops loading images from `sender`, and answers the list as it stands.
    pub async fn forget_image_sender(&self, sender: String) -> Result<ImageSenders, FfiError> {
        self.ask(move |owned, _| {
            Box::pin(async move {
                let _ = owned
                    .core
                    .write(move |c| mailrs_store::image_senders::forget(c, &sender))
                    .await;
                image_senders(&owned).await
            })
        })
        .await
    }

    /// The saved templates.
    pub async fn templates(&self) -> Result<Vec<TemplateRow>, FfiError> {
        self.ask(|owned, _| {
            Box::pin(async move {
                owned
                    .core
                    .read(mailrs_store::templates::list)
                    .await
                    .map(|list| list.iter().map(template_row).collect())
                    .unwrap_or_default()
            })
        })
        .await
    }

    /// The words around the list of templates.
    pub fn templates_words(&self) -> TemplatesWords {
        TemplatesWords {
            title: gettext("Templates"),
            description: gettext(
                "Saved bodies the composer's Templates menu drops into a message. \
                 Markdown works, and {{first_name}}, {{name}}, {{email}}, {{subject}} \
                 and {{date}} fill in when you use one.",
            ),
            add: gettext("Add Template"),
            delete_title: gettext("Delete Template"),
            delete_body: gettext("This computer keeps the only copy."),
            delete_confirm: gettext("Delete"),
        }
    }

    /// The words of the question before a template goes.
    pub fn delete_template_question(&self, name: String) -> String {
        fill(&gettext("Delete {name}?"), &[("name", &name)])
    }

    /// One template for the editor.
    pub async fn template(&self, id: i64) -> Result<Option<TemplateData>, FfiError> {
        self.ask(move |owned, _| {
            Box::pin(async move {
                owned
                    .core
                    .read(mailrs_store::templates::list)
                    .await
                    .ok()?
                    .into_iter()
                    .find(|t| t.id == id)
                    .map(|t| TemplateData {
                        id: t.id,
                        name: t.name,
                        subject: t.subject,
                        markdown: t.markdown,
                    })
            })
        })
        .await
    }

    /// Saves a template, or says what it needs.
    pub async fn save_template(&self, template: TemplateData) -> Result<TemplateSaved, FfiError> {
        self.ask(move |owned, _| {
            Box::pin(async move {
                let id = (template.id != 0).then_some(template.id);
                let written = match mailrs_client::templates::checked(
                    id,
                    &template.name,
                    &template.subject,
                    &template.markdown,
                ) {
                    Ok(written) => written,
                    Err(line) => return TemplateSaved::Problem { line },
                };
                let saved = owned
                    .core
                    .write(move |c| match id {
                        Some(_) => mailrs_store::templates::update(c, &written),
                        None => mailrs_store::templates::add(c, &written).map(|_| ()),
                    })
                    .await;
                match saved {
                    Ok(()) => TemplateSaved::Saved,
                    Err(err) => TemplateSaved::Problem {
                        line: err.to_string(),
                    },
                }
            })
        })
        .await
    }

    /// Deletes a template.
    pub async fn delete_template(&self, id: i64) -> Result<(), FfiError> {
        self.ask(move |owned, _| {
            Box::pin(async move {
                let _ = owned
                    .core
                    .write(move |c| mailrs_store::templates::remove(c, id))
                    .await;
            })
        })
        .await
    }

    /// The Keyboard pane.
    pub async fn keyboard(&self) -> Result<KeyboardPane, FfiError> {
        self.ask(|owned, _| {
            Box::pin(async move { keyboard::pane(&owned.settings.settings()).into() })
        })
        .await
    }

    /// Records a key press for row `row` of the Keyboard pane.
    pub async fn record_key(&self, row: u32, press: KeyPressData) -> Result<KeyPlanData, FfiError> {
        self.ask(move |owned, open| {
            Box::pin(async move {
                let settings = owned.settings.settings();
                let press = Press {
                    key_code: press.key_code,
                    characters: press.characters,
                    command: press.command,
                    shift: press.shift,
                    option: press.option,
                    control: press.control,
                };
                match keyboard::record(&settings, row as usize, &press) {
                    keyboard::Recorded::Ignored => KeyPlanData::Ignored,
                    keyboard::Recorded::Cancel => KeyPlanData::Cancel,
                    keyboard::Recorded::Set(list) => {
                        owned.change_settings(mailrs_client::settings::Change::Shortcuts(list));
                        KeyPlanData::Set
                    }
                    keyboard::Recorded::Refused(body) => KeyPlanData::Refused { body },
                    keyboard::Recorded::Taken { body, swap } => {
                        let can_swap = swap.is_some();
                        open.pending_swap.replace(swap);
                        KeyPlanData::Taken { body, can_swap }
                    }
                }
            })
        })
        .await
    }

    /// Swaps the two keys the last recording offered to swap.
    pub async fn swap_keys(&self) -> Result<(), FfiError> {
        self.ask(|owned, open| {
            Box::pin(async move {
                if let Some(list) = open.pending_swap.take() {
                    owned.change_settings(mailrs_client::settings::Change::Shortcuts(list));
                }
            })
        })
        .await
    }

    /// Puts row `row` back on its default keys.
    pub async fn restore_key(&self, row: u32) -> Result<(), FfiError> {
        self.ask(move |owned, _| {
            Box::pin(async move {
                if let Some(change) = keyboard::restore(&owned.settings.settings(), row as usize) {
                    owned.change_settings(change);
                }
            })
        })
        .await
    }

    /// Puts every key back.
    pub async fn reset_keys(&self) -> Result<(), FfiError> {
        self.ask(|owned, _| {
            Box::pin(async move {
                owned.change_settings(keyboard::reset_all());
            })
        })
        .await
    }

    /// What Settings has that `query` names, in the panes' words: each
    /// hit says the pane to open. Nothing for an empty query.
    pub async fn search(&self, query: String) -> Result<Vec<SettingsHit>, FfiError> {
        self.ask(move |owned, _| {
            Box::pin(async move {
                use mailrs_client::preferences::search::{Place, find, index};
                let engines = owned.core.has_gpg() || owned.core.has_gpgsm();
                let settings = owned.settings.settings();
                let all = index(
                    &settings,
                    &owned.core.sync_config(),
                    engines,
                    owned.updates.can_check(),
                );
                find(&all, &query)
                    .into_iter()
                    .map(|hit| SettingsHit {
                        pane: match hit.place {
                            Place::Accounts => PaneKind::Accounts,
                            Place::Reading => PaneKind::Reading,
                            Place::Writing => PaneKind::Writing,
                            Place::Notifications => PaneKind::Notifications,
                            Place::Calendar => PaneKind::Calendar,
                            Place::Appearance => PaneKind::Appearance,
                            Place::Keyboard => PaneKind::Keyboard,
                            Place::Sync => PaneKind::Sync,
                            Place::Storage => PaneKind::Storage,
                            Place::Privacy => PaneKind::Privacy,
                            Place::Rules => PaneKind::Rules,
                            Place::Ai => PaneKind::Ai,
                        },
                        title: hit.title,
                        line: hit.line,
                    })
                    .collect()
            })
        })
        .await
    }

    /// The Accounts pane's list: the defaults and the accounts in order.
    pub async fn accounts_pane(&self) -> Result<AccountsPane, FfiError> {
        self.ask(|owned, _| Box::pin(async move { accounts::list(&owned).await }))
            .await
    }

    /// One account's page, or nothing when it is gone.
    pub async fn account(&self, id: i64) -> Result<Option<AccountPane>, FfiError> {
        self.ask(move |owned, _| Box::pin(async move { accounts::read_account(&owned, id).await }))
            .await
    }

    /// Chooses the account for `task`, the task's number in the pane, or
    /// for the general default when none. False for a choice that is none.
    pub async fn set_default(&self, task: Option<u32>, index: u32) -> Result<bool, FfiError> {
        self.ask(move |owned, _| {
            Box::pin(async move {
                let Some(change) = accounts::pick(&owned, task, index).await else {
                    return false;
                };
                owned.change_settings(change);
                true
            })
        })
        .await
    }

    /// Import from Gmail: the signature Gmail holds for the account's
    /// default address. Put its text in the signature box, which saves it,
    /// and show its line.
    pub async fn import_gmail_signature(
        &self,
        account: i64,
    ) -> Result<GmailSignatureImport, FfiError> {
        self.ask(move |owned, _| {
            Box::pin(async move {
                let imported =
                    mailrs_client::preferences::gmail_signature::import(&owned.core, account).await;
                GmailSignatureImport {
                    text: imported.text,
                    line: imported.line,
                }
            })
        })
        .await
    }

    /// Find Again: looks for the account's calendar, contacts and rules
    /// servers once more. Read the account again after; a search that
    /// failed leaves its lines as they were.
    pub async fn find_servers_again(&self, account: i64) -> Result<(), FfiError> {
        self.ask(move |owned, _| {
            Box::pin(async move {
                let Some(found) = account_of(&owned, account).await else {
                    return;
                };
                if let Err(err) = owned.core.find_services(found).await {
                    tracing::info!(account, %err, "the search for servers failed");
                }
            })
        })
        .await
    }

    /// Calendar for Invitations: keeps the calendar its label `index`
    /// names, Default for 0. `label` is the label the person picked; a list
    /// that changed since it was read refuses the choice.
    pub async fn set_invitation_calendar(
        &self,
        account: i64,
        index: u32,
        label: String,
    ) -> Result<(), FfiError> {
        self.ask(move |owned, _| {
            Box::pin(async move {
                let Some(choices) = accounts::destinations(&owned, account).await else {
                    return Err(FfiError::failed("the account is gone"));
                };
                if !choices.invitations.still(index, &label) {
                    return Err(FfiError::failed("the list changed; read the account again"));
                }
                choices
                    .choose_calendar(&owned.core, index)
                    .await
                    .map_err(FfiError::failed)
            })
        })
        .await?
    }

    /// Save New Contacts To: keeps the account its label `index` names,
    /// This Account for 0. `label` is checked as for the calendar.
    pub async fn set_contacts_destination(
        &self,
        account: i64,
        index: u32,
        label: String,
    ) -> Result<(), FfiError> {
        self.ask(move |owned, _| {
            Box::pin(async move {
                let Some(choices) = accounts::destinations(&owned, account).await else {
                    return Err(FfiError::failed("the account is gone"));
                };
                if !choices.contacts.still(index, &label) {
                    return Err(FfiError::failed("the list changed; read the account again"));
                }
                choices
                    .choose_contacts(&owned.core, index)
                    .await
                    .map_err(FfiError::failed)
            })
        })
        .await?
    }

    /// Use Default Account for All Tasks.
    pub async fn set_use_for_all(&self, on: bool) -> Result<(), FfiError> {
        self.ask(move |owned, _| {
            Box::pin(async move {
                let change = accounts::use_for_all(&owned, on);
                owned.change_settings(change);
            })
        })
        .await
    }

    /// Moves an account one place up (`-1`) or down (`1`).
    pub async fn move_account(&self, account: i64, step: i32) -> Result<(), FfiError> {
        self.ask(move |owned, _| {
            Box::pin(async move {
                if let Some(change) = accounts::mover(&owned, account, step as isize).await {
                    owned.change_settings(change);
                }
            })
        })
        .await
    }

    /// The account's signature. Blank text removes it.
    pub async fn set_signature(&self, account: i64, text: String) -> Result<(), FfiError> {
        self.ask(move |owned, _| {
            Box::pin(async move {
                let found = owned
                    .core
                    .read(move |c| mailrs_store::accounts::account(c, account))
                    .await
                    .ok()
                    .flatten();
                if let Some(found) = found {
                    owned.change_settings(mailrs_client::settings::Change::Signature {
                        email: found.email,
                        text,
                    });
                }
            })
        })
        .await
    }

    /// Whether the account may keep this address as `was` (none for a new
    /// one): a real address, not listed already. The sheet's Save waits on it.
    pub async fn sender_ready(
        &self,
        account: i64,
        was: Option<String>,
        sender: SenderData,
    ) -> Result<bool, FfiError> {
        self.ask(move |owned, _| {
            Box::pin(async move {
                let Some(found) = account_of(&owned, account).await else {
                    return false;
                };
                let kept = was.as_deref().and_then(|w| {
                    owned
                        .settings
                        .settings()
                        .senders(&found.email)
                        .into_iter()
                        .find(|s| s.email.eq_ignore_ascii_case(w))
                });
                owned.settings.settings().save_sender(
                    &found.email,
                    was.as_deref(),
                    accounts::send_as(&sender, kept),
                )
            })
        })
        .await
    }

    /// Saves an address the account sends from, replacing `was`.
    pub async fn save_sender(
        &self,
        account: i64,
        was: Option<String>,
        sender: SenderData,
    ) -> Result<(), FfiError> {
        self.ask(move |owned, _| {
            Box::pin(async move {
                let Some(found) = account_of(&owned, account).await else {
                    return;
                };
                let kept = was.as_deref().and_then(|w| {
                    owned
                        .settings
                        .settings()
                        .senders(&found.email)
                        .into_iter()
                        .find(|s| s.email.eq_ignore_ascii_case(w))
                });
                owned.change_settings(mailrs_client::settings::Change::SaveSender {
                    account: found.email,
                    was,
                    sender: accounts::send_as(&sender, kept),
                });
            })
        })
        .await
    }

    /// Stops sending from `email`.
    pub async fn remove_sender(&self, account: i64, email: String) -> Result<(), FfiError> {
        self.ask(move |owned, _| {
            Box::pin(async move {
                if let Some(found) = account_of(&owned, account).await {
                    owned.change_settings(mailrs_client::settings::Change::RemoveSender {
                        account: found.email,
                        email,
                    });
                }
            })
        })
        .await
    }

    /// An address's signature choice.
    pub async fn sender_signature(
        &self,
        account: i64,
        email: String,
    ) -> Result<Option<SenderSignatureData>, FfiError> {
        self.ask(move |owned, _| {
            Box::pin(async move {
                let found = account_of(&owned, account).await?;
                Some(accounts::sender_signature(&owned, &found.email, &email))
            })
        })
        .await
    }

    /// Chooses an address's signature: the mode's number in its list.
    pub async fn set_sender_signature(
        &self,
        account: i64,
        email: String,
        mode: u32,
        text: String,
    ) -> Result<(), FfiError> {
        self.ask(move |owned, _| {
            Box::pin(async move {
                let Some(found) = account_of(&owned, account).await else {
                    return;
                };
                if let Some(change) =
                    accounts::signature_change(&owned, &found.email, &email, mode, text)
                {
                    owned.change_settings(change);
                }
            })
        })
        .await
    }

    /// Reads the account's contacts, or stops and forgets them.
    pub async fn set_contacts(&self, account: i64, on: bool) -> Result<(), FfiError> {
        self.ask(move |owned, _| {
            Box::pin(async move {
                if let Some(found) = account_of(&owned, account).await {
                    owned.change_settings(mailrs_client::settings::Change::AccountContacts {
                        email: found.email,
                        on,
                    });
                }
            })
        })
        .await
    }

    /// Adds Microsoft Teams to new invitations from this account.
    pub async fn set_teams(&self, account: i64, on: bool) -> Result<(), FfiError> {
        self.ask(move |owned, _| {
            Box::pin(async move {
                if let Some(found) = account_of(&owned, account).await {
                    owned.change_settings(mailrs_client::settings::Change::TeamsByDefault {
                        email: found.email,
                        enabled: on,
                    });
                }
            })
        })
        .await
    }

    /// Show Only Subscribed Folders. The answer is the line to show when it
    /// failed, and the switch goes back.
    pub async fn set_only_subscribed(
        &self,
        account: i64,
        only: bool,
    ) -> Result<Option<String>, FfiError> {
        self.ask(move |owned, _| {
            Box::pin(async move {
                let found = account_of(&owned, account).await?;
                match owned.core.set_all_folders(found, !only).await {
                    Ok(()) => None,
                    Err(err) => Some(fill(
                        &gettext("Could not change the folders: {reason}"),
                        &[("reason", &err.to_string())],
                    )),
                }
            })
        })
        .await
    }

    /// Takes the server found outside the address's domain for the account.
    /// The answer is the line to show when it failed.
    pub async fn use_server(
        &self,
        account: i64,
        kind: ServiceKindData,
    ) -> Result<Option<String>, FfiError> {
        self.ask(move |owned, _| {
            Box::pin(async move {
                let found = account_of(&owned, account).await?;
                let used = owned.core.confirm_server(found, kind.into()).await;
                used.err()
                    .map(|err| mailrs_client::preferences::typed_servers::problem(&err))
            })
        })
        .await
    }

    /// What Grant Access does for the account.
    pub async fn grant(&self, account: i64) -> Result<Option<GrantData>, FfiError> {
        self.ask(move |owned, _| Box::pin(async move { grant_for(&owned, account).await }))
            .await
    }

    /// Closes the window: every answer still on its way is dropped.
    pub fn close(&self) {
        let Some(mail) = self.mail.upgrade() else {
            return;
        };
        let key = self.key;
        mail.post(move |owned| {
            if let Some(open) = owned.settings_open.borrow_mut().remove(&key) {
                open.closed.set(true);
            }
        });
    }
}

impl Drop for SettingsHandle {
    fn drop(&mut self) {
        self.close();
    }
}

/// What Grant Access does for the account, for a window or a mail action
/// that found the account lacking a permission.
pub(crate) async fn grant_for(owned: &Owned, account: i64) -> Option<GrantData> {
    account_of(owned, account).await?;
    let route = owned
        .core
        .read(mailrs_client::account_status::read_facts)
        .await
        .ok()
        .and_then(|facts| facts.google.get(&account).map(|s| s.route()));
    Some(accounts::grant_of(route))
}

pub(crate) async fn account_of(owned: &Owned, id: i64) -> Option<mailrs_domain::Account> {
    owned
        .core
        .read(move |c| mailrs_store::accounts::account(c, id))
        .await
        .ok()
        .flatten()
}

async fn privacy_counts(owned: &Owned) -> Result<PrivacyCounts, FfiError> {
    let now = chrono::Local::now();
    let at = now.timestamp_millis();
    let counts = owned
        .core
        .write(move |c| mailrs_store::privacy::counts(c, at))
        .await
        .map_err(FfiError::failed)?;
    Ok(PrivacyCounts {
        since: preferences::privacy::since(&counts, now),
        rows: preferences::privacy::rows(&counts)
            .into_iter()
            .map(|row| PrivacyRow {
                title: row.title,
                line: row.line,
                count: row.count,
            })
            .collect(),
        note: gettext("Counted on this computer. Nothing is sent anywhere."),
        start_again: gettext("Start Again"),
    })
}

async fn image_senders(owned: &Owned) -> ImageSenders {
    let list = owned
        .core
        .read(mailrs_store::image_senders::list)
        .await
        .unwrap_or_default();
    ImageSenders {
        title: gettext("Senders who may load images"),
        summary: match list.len() {
            0 => gettext("Nobody yet"),
            count => fill_plural(
                "{count} sender",
                "{count} senders",
                count,
                &[("count", &count.to_string())],
            ),
        },
        remove_tip: gettext("Stop Loading Images from This Sender"),
        rows: list
            .into_iter()
            .map(|entry| ImageSenderRow {
                line: if entry.whole_domain {
                    gettext("Anyone at this domain")
                } else {
                    gettext("This address")
                },
                remove_name: fill(
                    &gettext("Stop loading images from {sender}"),
                    &[("sender", &entry.sender)],
                ),
                sender: entry.sender,
            })
            .collect(),
    }
}
