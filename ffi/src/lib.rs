//! The Swift-facing interface to `client::core::Core`, through UniFFI.
//!
//! Nothing here names GTK or GLib: Swift sees async calls, plain records
//! and one listener for engine events. The core runs on a thread of
//! `ffi`'s own, opened by [`PenguinMail::open_on_own_thread`].

use std::rc::Rc;
use std::sync::{Arc, Mutex};

use futures::future::{Either, LocalBoxFuture, select};
#[cfg(feature = "fake")]
use mailrs_client::core::Core;

mod about;
mod account_menu;
mod accounts;
mod actions;
mod assistant;
mod auto_reply;
mod autosave;
mod body;
mod calendar;
mod calendar_file;
mod categories;
mod commands;
mod compose;
mod contacts;
mod customize;
mod drafts;
mod error;
mod events;
mod export;
mod faces;
mod filing;
mod follow_up;
mod hidden;
mod keys;
mod listing;
mod loose;
mod menus;
mod message_actions;
mod message_menus;
mod notify;
mod organize;
mod owner;
mod protection;
mod protection_settings;
mod pull;
mod queued;
mod recipients;
mod relay;
mod rules;
mod seasonal;
mod settings;
mod setup;
mod shared;
mod signature;
mod smart;
mod spelling;
mod storage_bands;
mod switch;
mod tasks;
mod templates;
mod thread;
mod unread;
mod unsubscribe_page;
mod update;
mod words;

pub use about::{AboutData, AboutLinkData};
pub use account_menu::{AccountLook, ColorChoice, RemoveAnswer, RemoveQuestion};
pub use accounts::{
    AccountBlockData, AccountHeadingData, CountData, SidebarData, SidebarRowData,
    SidebarSectionData,
};
pub use accounts::{
    AccountRow, AccountStatus, BannerRow, FixKind, FolderKind, MailboxKey, MailboxKind, MailboxRow,
    StandardBox, StatusKindData,
};
pub use actions::{
    ActOutcome, CallOffKind, CommandId, CommandState, MailCommand, PresetData, QuestionData,
    RowButtonKind,
};
pub use assistant::{
    AnalysisKind, AssistantChange, AssistantHandle, AssistantMenuData, AssistantSink,
    AssistantState, AssistantWords, AttachmentChipData, BlockData, CardData, ItemData,
    ModelMenuData, ModelRowData, OnScreenData, OpenConversationData, RowData, SpanData,
    StarterData, StarterKind, ToolStateData, ToolSwitchData, TurnData, TurnMarkData, VerdictData,
};
#[cfg(feature = "fake")]
pub use auto_reply::AutoReplyHold;
pub use auto_reply::{
    AutoReplyFields, AutoReplyHandle, AutoReplyInput, AutoReplyLoad, AutoReplySaved,
};
pub use autosave::{AutosaveState, CloseQuestionData};
pub use body::{
    BodyAlign, BodyFont, BodyKind, BodyLine, BodySpan, BodyTable, ColorPick, FontPick,
    InlinePictureData, QuotedPartData, SizePick, TextPicks, body_html, body_lines, text_picks,
};
#[cfg(feature = "fake")]
pub use calendar::CalendarHold;
#[cfg(feature = "fake")]
pub use calendar::EventEditorHold;
pub use calendar::{
    AddCalendarData, AddCalendarKind, AgendaChange, AgendaDayData, AgendaRowData,
    CalendarAccountData, CalendarAskData, CalendarBarData, CalendarColorData, CalendarCommandData,
    CalendarCommandKind, CalendarConnectData, CalendarEditOutcome, CalendarEmptyData,
    CalendarFixData, CalendarFixKind, CalendarHandle, CalendarKeyKind, CalendarListRowData,
    CalendarListener, CalendarMetricsData, CalendarPageData, CalendarRowItemData,
    CalendarRowItemKind, CalendarSheetData, CalendarSidebarData, CalendarSink, CalendarUndoData,
    CalendarViewKind, CustomRepeatData, DayHeadingData, DetailsFocusKind, DetailsGuestData,
    DetailsLinkData, DragEdgeKind, DragGrabData, DragHandleKind, EventAnswerData, EventAnswersData,
    EventBlockData, EventChangeOutcome, EventDetailsData, EventEditorHandle, EventFileData,
    EventFormData, EventLookKind, EventPartKind, EventQuestionData, EventResponseData,
    EventResponseLook, EventScopeData, EventSpanData, EventSpotData, EventStateKind, EventTypeData,
    EventTypeKind, FormCalendarData, FormColorData, FormDayData, FormDeclinesData, FormFileData,
    FormGuestData, FormReminderData, FormTimeData, FormVideoData, FormZoneData, GridKeyKind,
    GuestsAnswer, HiddenCalendarData, HolidayRegionData, MiniDayData, MiniMonthData, MonthBarData,
    MonthDayData, MonthWeekData, MoreCardData, NewEventData, NextEventData, NoteRunData,
    NowLineData, QuickCalendarData, QuickEventData, QuickWhenData, ReminderButtonData,
    ReminderButtonKind, ReminderNoticeData, ReminderOutcome, ReminderPoster, RepeatEndKind,
    RepeatUnitKind, SpaceKind, SpaceSwitchData, SpaceToggleData, StripCardData, TaskLaneDayData,
    TaskRingData, TimedBlockData, UploadStateKind, ViewChoiceData, WaitingCardData,
    WorkingBandData, custom_repeat_units, custom_repeat_words, drag_all_day_on, drag_banded,
    drag_by_days, drag_click_slot, drag_edge_at, drag_follow, drag_grab, drag_handle_at,
    drag_instant, drag_is_click, drag_month_day_at, drag_resize_days, drag_selection, drag_settle,
    drag_strip_landing, drag_timed_at,
};
pub use calendar_file::{
    CalendarFileHandle, CalendarFilePlan, CalendarFileSink, FileStampData, ReopenKind,
    calendar_file_plan,
};
pub use categories::{CategorizeAnswer, CategoryBarData, CategoryChipData, CategoryKind};
pub use commands::{
    DockRowData, DockRowKind, KeyEquivalentData, LetterAction, MenuBarMenuData, MenuBarRowData,
    MenuBarRowKind, MenuCommandData, MenuKind,
};
pub use compose::{
    AttachmentFile, BodyLinkData, DraftData, EditedDraft, FromRowData, Identity, LaterChoice,
    LockedData, QuitOutcome, RedirectData, ReplyKindData, SavedDraftData, SendAnswer, SendListener,
    SendOutcome, SendQuestion, SendQuestionKind, SendWhenData, WritingFormat, file_size,
    files_line, new_body_link, picture_small_enough, quit_patience_seconds, redirect_line,
    scheduled_line,
};
pub use compose::{
    WritingItem, WritingMenu, WritingReview, WritingStop, writing_apply_problem,
    writing_held_problem,
};
#[cfg(feature = "fake")]
pub use contacts::ContactsHold;
pub use contacts::{
    AccountChipData, ContactAccountLineData, ContactAccountState, ContactActionsData,
    ContactAskData, ContactCardData, ContactChoiceData, ContactFaceData, ContactFieldData,
    ContactFormData, ContactGroupLineData, ContactIconKind, ContactKeyData, ContactLaneData,
    ContactLineData, ContactLinkData, ContactListData, ContactListLineData, ContactLocalData,
    ContactManyData, ContactPageData, ContactRowData, ContactRowKind, ContactSectionData,
    ContactStatusData, ContactSwitchData, ContactValuesData, ContactVipData, ContactsBannerData,
    ContactsCommandData, ContactsCommandKind, ContactsHandle, ContactsKeyKind,
    ContactsQuestionData, ContactsSidebarData, ContactsSink, FormSectionData, FormSectionKind,
    FormShapeKind, FromPageData, LinkPageData, MergePageData, PersonPageData, PhotoChangeData,
    PhotoRefusalData, SaveOutcome, SenderAddressData, SenderContactData, SquareData, TextSpan,
};
pub use customize::{
    CustomizeChange, CustomizeChoiceData, CustomizeData, CustomizeFavoriteData, CustomizeGroupData,
    CustomizeRowData,
};
pub use error::FfiError;
pub use events::{AccountStateKind, EffectKind, EngineEvent, EngineListener};
pub use faces::FaceData;
#[cfg(feature = "fake")]
pub use filing::LabelPickerHold;
pub use filing::{
    CreateAsk, LabelPickOutcome, LabelPickRow, LabelPickerData, LabelPickerHandle, PickMarkKind,
};
pub use hidden::{
    AccountChoice, HiddenOutcome, HiddenRow, HideMyEmailList, MaskedRow, MaskedStateKind, UnreadRow,
};
pub use keys::{ImportLineData, ImportPickerData, ImportReportData, KeyKind};
#[cfg(feature = "fake")]
pub use listing::Hold;
pub use listing::{
    AvatarData, BookingLineData, DensityKind, EmptyData, FlagColorKind, ListFilterData, ListHandle,
    ListHeader, ListLookData, ListSink, ListWords, RowButtonsData, SelectionData, ShieldData,
    ShieldKind, SortByKind, SortData, SortField, SuggestionData, ThreadKey, ThreadRow,
};
pub use loose::{LooseFileData, TitleData};
pub use menus::{FailingData, MenuChoiceData, MenuItemData, MenuItemKind};
pub use message_actions::{
    ActionAnswer, ActionRun, ActionTest, MessageActionInput, MessageActionRow, MessageActionsData,
};
pub use message_menus::{
    LinkItemData, LinkItemKind, LinkMenuData, LinkPreviewData, MessageItemData, MessageItemKind,
    MessageMenuData, PageRequestData, PageScriptsData,
};
pub use notify::{NoticeButtonData, NoticeButtonKind, NoticeData, NoticeOutcome, Notifier};
pub use organize::{
    DropZone, FolderCheckKind, FolderLineData, FoldersPageData, ManageFoldersHandle, NameFormData,
    OrganizeAnswer, OrganizeHandle, SubscriptionAnswer,
};
#[cfg(feature = "fake")]
pub use organize::{ManageFoldersHold, OrganizeHold};
#[cfg(feature = "fake")]
pub use protection::KeysHold;
pub use protection::{ProtectionData, ProtectionShield};
pub use protection_settings::ProtectionSettingsData;
pub use pull::{PullData, PullGesture};
pub use queued::{CancelData, QueuedButtonData, QueuedButtonKind, QueuedCardData};
pub use recipients::{
    ChipData, MoveData, OfferEndData, OfferTimes, RecipientField, RecipientSuggestion,
    SaveOfferData, SavedData,
};
pub use relay::{is_mcp_relay, run_mcp_relay};
#[cfg(feature = "fake")]
pub use rules::RulesHold;
pub use rules::{
    BannerData, RuleFormData, RuleFormInput, RuleFromData, RuleLabelData, RuleRowData, RuleSaved,
    RuleSourceData, RulesHandle, RulesLoad, RulesPageData, RunCheck, RunOutcome, RunRowData,
};
pub use seasonal::{
    HolidayKind, HolidayTileData, HolidaysData, SeasonAccentData, SeasonClip, SeasonCornerData,
    SeasonData, SeasonFrame, SeasonGreetingData, SeasonMatrix, SeasonRect, SeasonScene,
    SeasonSheet, SeasonStep, SeasonWordsData, season_corner, season_corner_sunk, season_icon,
    season_scene,
};
#[cfg(feature = "fake")]
pub use settings::SettingsHold;
pub use settings::{
    AccountListRow, AccountPane, AccountsPane, AddressFieldData, AiConversationData,
    AiLanguageData, AiNoteData, AiPageData, AiValue, AllowedData, AllowedToolData, AppearanceData,
    CalendarRowData, ConnectionRowData, ConnectionsData, ContactsData, DayData, EnteredData,
    FoundData, FoundRowData, GmailLineData, GmailSignatureImport, GrantData, HourData,
    ImageSenderRow, ImageSenders, KeyFieldData, KeyPlanData, KeyPressData, KeyRowData,
    KeySectionData, KeyboardPane, McpData, McpEditorData, McpInputData, McpKindData, McpRowData,
    McpTokenData, McpValuesData, MissingData, ModelPickerData, NeverRowData, OutsideData,
    PaneGroup, PaneKind, PaneRow, PickRowData, PickerData, ProviderFieldData, ReadMoreLink,
    RoundsData, SchemeKind, SenderData, SenderListRow, SenderSignatureData, SendersData,
    ServerLineData, ServersData, ServiceKindData, SettingsHandle, SettingsHit, SharedData,
    SkillNetworkData, SkillRowData, SkillsData, SpaceData, SubscribedData, TemplateData,
    TemplateRow, TemplateSaved, TemplatesWords, TypedServerGroupData, TypedServerInput,
    TypedServersData, TypedServersOutcome, UseRowData, UsedForData, WebData, WebKeyData,
    WebShowsData, WorkingHoursData,
};
#[cfg(feature = "fake")]
pub use setup::SetupHold;
pub use setup::{
    AddedElsewhere, AddedPageData, AdviceData, AgainRoute, AgreeData, AppPasswordAction,
    AppPasswordButton, AppPasswordResult, BrowserKind, BrowserPageData, BrowserResult,
    BrowserRoute, ByHandData, ByHandKind, CalendarChoicePage, CertificateReview, CertificateRow,
    EnteredServers, FailureCard, FolderRow, GrantFeature, LinkData, LookedUp, OwnBackData,
    OwnKeyResult, OwnStepKind, OwnStepPage, PasswordPageData, PickPage, ProtocolKind, RemovalKind,
    RouteKind, RouteNextKind, RouteRowData, RoutesPage, RunStyle, SecurityKind, ServerChange,
    ServerFields, ServerForm, ServerRow, SetupHandle, SetupSink, SignInForm, SignedIn, StampData,
    TextRun, TileData, TileKind, browser_wait_seconds, time_left,
};
#[cfg(feature = "fake")]
pub use shared::SharedHold;
pub use shared::{SharedHandle, SharedResult, SharedSink};
pub use signature::{MarkedSignature, SignatureMark, mark_signature, signature_preview_page};
#[cfg(feature = "fake")]
pub use smart::SmartEditorHold;
pub use smart::{
    SenderCardData, SmartChoicesData, SmartConditionData, SmartEditorData, SmartEditorHandle,
    SmartFieldData, SmartFormData, SmartPickData, SmartSaved, UnreadModeData,
};
pub use spelling::{SpellingAccountData, SpellingData, SpellingForData};
pub use storage_bands::StorageBandData;
#[cfg(feature = "fake")]
pub use switch::SwitchHold;
pub use switch::{SwitchHandle, SwitchHelp, SwitchOffer, SwitchResult, SwitchRowData, SwitchSink};
pub use tasks::{
    NewTaskData, TaskChoiceData, TaskColorData, TaskDayData, TaskEditData, TaskFilterKind,
    TaskHeadingData, TaskListChoiceData, TaskListQuestionData, TaskMarkData, TaskMarkKind,
    TaskMessageData, TaskNavData, TaskPaneData, TaskRowData, TaskStepData, TaskStripData,
    TaskThreadData, TasksEmptyData, TasksHandle, TasksKeyKind, TasksLaneData, TasksPageData,
    TasksSink,
};
#[cfg(feature = "fake")]
pub use templates::TemplatesHold;
pub use templates::{ComposerTemplate, SavedTemplate};
#[cfg(feature = "fake")]
pub use thread::ThreadHold;
pub use thread::{
    AddTargetData, ApiOffData, ArticlePatch, AttachmentRow, BlockOutcome, CalendarButtonKind,
    CardAnswer, DayStripData, FindWordsData, GuestRowData, GuestsData, ImageOffer, InlinePicture,
    InvitationAnswerData, InvitationAnswerKind, InvitationAnswerOutcome, InvitationCardData,
    JoinData, NeverTranslateData, NeverTranslated, NewsData, NewsTone, PassLegData,
    PermissionAskData, PreviewData, ProposalData, RememberData, RequestData, SavedAll, Scaler,
    SealData, SealTone, SourceData, StripBlockData, StripHourData, ThemeKind, ThreadHandle,
    ThreadSink, TranslationCardData, UnsubscribeLineData, UnsubscribeStep,
};
pub use unsubscribe_page::{UnsubscribeHost, UnsubscribePage};
pub use update::{UpdateButtonData, UpdateRestart, UpdateStatusData, UpdateStep, finish_update};
pub use words::{Pair, fill, tr, tr_plural};

use owner::{Command, Owned, Owner};

uniffi::setup_scaffolding!();

/// The mail core, as Swift reaches it.
#[derive(uniffi::Object)]
pub struct PenguinMail {
    owner: Arc<Owner>,
    /// Dropped by `close`. Every job races `gone` beside its own work, so
    /// a call still waiting then ends with Closed rather than hang.
    closing: Mutex<Option<async_channel::Sender<()>>>,
    gone: async_channel::Receiver<()>,
    /// Swift's listener, which an action tells what the engine's events
    /// alone do not say.
    listener: Arc<dyn EngineListener>,
}

#[uniffi::export]
impl PenguinMail {
    /// Opens the store, the demo's when `demo` says so, on a thread of its
    /// own, and starts syncing every account.
    #[uniffi::constructor]
    pub fn open_on_own_thread(
        demo: bool,
        listener: Arc<dyn EngineListener>,
    ) -> Result<Arc<PenguinMail>, FfiError> {
        bind_language();
        mailrs_client::seasonal::look::init(demo);
        // A new owner starts on mail, whatever the last one was showing.
        calendar::start_on_mail();
        let owner = Owner::own_thread(demo, Arc::clone(&listener))?;
        Ok(Arc::new(PenguinMail::new(owner, listener)))
    }

    /// The line saying the preferences file could not be read, so the app
    /// started from the defaults, the first time a window asks after the
    /// core opened. None after that, and when the file read well.
    pub async fn settings_notice(&self) -> Result<Option<String>, FfiError> {
        self.run(|owned| -> LocalBoxFuture<'static, Option<String>> {
            let line = owned
                .settings
                .take_broken()
                .map(|aside| mailrs_client::notices::settings_broken(&aside));
            Box::pin(async move { line })
        })
        .await
    }

    /// Whether the settings showed the icon in the menu bar as the core
    /// opened. It answers at once, since the app decides with it which
    /// windows to open. A `SettingsChanged` naming `MenuBarIcon` and
    /// `menu_bar_menu` say what comes after.
    pub fn menu_bar_icon_at_start(&self) -> bool {
        self.owner.menu_bar_icon
    }

    /// Shows the icon in the menu bar, or takes it away, as dragging it out
    /// of the menu bar does.
    pub fn show_menu_bar_icon(&self, on: bool) {
        self.post(move |owned| {
            owned.change_settings(mailrs_client::settings::Change::MenuBarIcon(on));
        });
    }

    /// Says Swift's main window opened (`true`) or closed. Sync looks at
    /// mailboxes other than the inbox less often while no window is open.
    pub fn main_window_shown(&self, shown: bool) {
        self.post(move |owned| owned.core.set_window_open(shown));
    }

    /// Says whether the computer has a network, as the system's network
    /// watch last said. With none, every account waits and says it is
    /// offline; when it returns, each account checks for mail at once
    /// rather than at the end of its backoff. Every answer after the first
    /// also resets every account's connections once its burst has settled,
    /// as the GTK app does on GIO's `network-changed`; the first only says
    /// where things stand. A network that returned also has a mailbox
    /// listed from the server asked for again, and the outbox tried now
    /// rather than after the wait a failed send left it.
    pub fn network_changed(&self, available: bool) {
        self.post(move |owned| {
            let change = owned.network_heard.replace(Some(available)).is_some();
            if change {
                owned.stir();
            }
            owned.core.set_network(available);
            if change && available {
                owned.core.forget_remote();
                owned.sending.wake_outbox();
            }
            owned.calendars_bar();
            if available {
                owned.calendars_now();
            }
        });
    }

    /// Says the computer woke up, or its network changed in a way
    /// `network_changed` did not hear. A suspend leaves each account's
    /// sockets dead, and the network's availability often stays true across
    /// it, so nothing else says to sign in again. Every account's
    /// connections are dropped and checked once for a burst of these and
    /// of `network_changed` calls.
    pub fn connections_stirred(&self) {
        self.post(|owned| owned.stir());
    }

    /// Says the accounts, or how the sidebar shows them, changed: an
    /// account added or removed, renamed, recolored or moved, or the
    /// sidebar's rows hidden or reordered. The engine has no event for
    /// these. The settings and every open list are read again on the
    /// owner, and Swift's listener hears `AccountsChanged` after that, so
    /// what Swift reads then is current.
    pub fn accounts_changed(&self) {
        self.post(move |owned| {
            owned.accounts_changed();
            owned.listener.changed(EngineEvent::AccountsChanged);
        });
    }

    /// Lets the core go. Every call still waiting, and every call after,
    /// ends with Closed. Dropping the last handle does the same.
    ///
    /// It sends nothing that still waits out its Undo: a held calendar
    /// change or a deleted contact is dropped. An app about to quit awaits
    /// `prepare_to_quit` first, which sends them.
    pub fn close(&self) {
        let Some(closing) = owner::lock(&self.closing).take() else {
            return;
        };
        drop(closing);
        // Nothing else would stop them once the process ends.
        mailrs_client::message_actions::stop_all();
        self.owner.stop();
    }
}

impl PenguinMail {
    /// Makes a burst of wake and network signals gather for `ms`
    /// milliseconds instead of the usual few seconds, for this crate's
    /// tests.
    #[cfg(feature = "fake")]
    pub fn settle_for_tests(&self, ms: u64) {
        self.post(move |owned| owned.set_settle(std::time::Duration::from_millis(ms)));
    }

    /// How many times every account's connections were reset, for this
    /// crate's tests.
    #[cfg(feature = "fake")]
    pub async fn connection_resets_for_tests(&self) -> Result<u32, FfiError> {
        self.run(|owned| -> LocalBoxFuture<'static, u32> {
            Box::pin(async move { owned.resets() })
        })
        .await
    }

    /// Runs `job` on the owner, for this crate's tests.
    #[cfg(feature = "fake")]
    pub async fn on_owner<T: Send + 'static>(
        &self,
        job: impl FnOnce(Rc<Core>) -> LocalBoxFuture<'static, T> + Send + 'static,
    ) -> Result<T, FfiError> {
        self.run(move |owned| job(Rc::clone(&owned.core))).await
    }

    fn new(owner: Owner, listener: Arc<dyn EngineListener>) -> PenguinMail {
        let (closing, gone) = async_channel::bounded(1);
        PenguinMail {
            owner: Arc::new(owner),
            closing: Mutex::new(Some(closing)),
            gone,
            listener,
        }
    }

    fn open(&self) -> bool {
        !self.gone.is_closed()
    }

    /// Runs `job` on the owner with what the owner keeps there, the core
    /// among it, and brings its answer back to whichever thread awaits.
    /// Every exported call goes through here. The answer is Closed when
    /// the handle closes before `job` answers, whether the job runs, waits
    /// in the owner's queue or never runs, and when the owner drops the
    /// job unanswered.
    async fn run<T: Send + 'static>(
        &self,
        job: impl FnOnce(Rc<Owned>) -> LocalBoxFuture<'static, T> + Send + 'static,
    ) -> Result<T, FfiError> {
        let answered = self.dispatch(job)?;
        // The caller races `gone` too, not only the job: a host may keep a
        // command it never runs nor drops, as GLib keeps what `invoke`
        // queued after its loop quit, and `close` must end this call then.
        let gone = self.gone.clone();
        match select(answered, std::pin::pin!(gone.recv())).await {
            Either::Left((Ok(value), _)) => Ok(value),
            Either::Left((Err(_), _)) | Either::Right(_) => Err(FfiError::Closed),
        }
    }

    /// Runs `job` on the owner without waiting for it, for a call Swift
    /// makes and forgets, such as showing a mailbox. Nothing runs once the
    /// handle closed.
    fn post(&self, job: impl FnOnce(&Rc<Owned>) + Send + 'static) {
        let _ = self.dispatch(move |owned| {
            job(&owned);
            Box::pin(async {})
        });
    }

    /// Sends `job` to the owner, racing `gone` there, and gives back where
    /// its answer arrives.
    fn dispatch<T: Send + 'static>(
        &self,
        job: impl FnOnce(Rc<Owned>) -> LocalBoxFuture<'static, T> + Send + 'static,
    ) -> Result<futures::channel::oneshot::Receiver<T>, FfiError> {
        if !self.open() {
            return Err(FfiError::Closed);
        }
        let (answer, answered) = futures::channel::oneshot::channel();
        let gone = self.gone.clone();
        let command: Command = Box::new(move |owned| {
            Box::pin(async move {
                let work = job(owned);
                if let Either::Left((value, _)) = select(work, std::pin::pin!(gone.recv())).await {
                    let _ = answer.send(value);
                }
            })
        });
        self.owner.send(command)?;
        Ok(answered)
    }
}

impl Drop for PenguinMail {
    fn drop(&mut self) {
        self.close();
    }
}

/// Binds gettext to the person's chosen language, as the GTK app does at
/// the top of `main`, before Swift looks up its first word. Only the first
/// opening binds, so a host that opens the core again does not change the
/// environment under threads already running.
fn bind_language() {
    static BOUND: std::sync::Once = std::sync::Once::new();
    BOUND.call_once(|| {
        // The person's own preference even for the demo, as the app does:
        // it is their copy of the app they are looking at.
        let early = mailrs_client::settings::Settings::load(
            &mailrs_client::settings::Settings::default_path(),
        );
        mailrs_client::language::bind(&early.language);
    });
}
