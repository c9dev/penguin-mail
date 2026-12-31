//! Named changes to the preferences, and what each one makes the window redo.
//!
//! A change is a value, not a closure, so the same change can come from a
//! switch in Preferences, a keyboard shortcut, or an assistant tool call and
//! land the same way every time. Applying one reports its [`Effects`]: the
//! parts of the window that now show something stale. Nothing here touches
//! GTK, so the rules live under unit tests.

use mailrs_domain::{AccountId, Category, FlagColor, SmartMailbox};
use mailrs_sync::HiddenAddress;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::mcp::McpServer;
use super::message_actions::MessageAction;

use super::{
    Choice, ColorScheme, ComposeFormat, Feature, ListDensity, ListLayout, MAX_ROUNDS, MIN_ROUNDS,
    MarkRead, PreviewLines, ReadReceipts, RemoteImages, Settings, ShortcutOverride, ShortcutPreset,
    TextSize, UndoSend, Use, WebSearch,
};

/// One named change to the preferences.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    Threading(bool),
    PullToRefresh(bool),
    ShowBookingCards(bool),
    ReadBookingsWithAssistant(bool),
    FileAwayAlerts(bool),
    MarkRead(MarkRead),
    FollowSelectionDirection(bool),
    RemoteImages(RemoteImages),
    TextSize(TextSize),
    PreviewLines(PreviewLines),
    ShortcutPreset(ShortcutPreset),
    /// Every key the person moved, replacing the last list.
    Shortcuts(Vec<ShortcutOverride>),
    ListDensity(ListDensity),
    ListLayout(ListLayout),
    BoldUnread(bool),
    BoldSenders(bool),
    ShowAvatars(bool),
    ShowLogos(bool),
    ShowProtection(bool),
    RemoveTrackers(bool),
    Toolbar(Option<Vec<crate::toolbar::Slot>>),
    Sidebar(super::SidebarLayout),
    SoftwareRendering(bool),
    /// Whether the app serves its tools to outside MCP clients.
    McpServer(bool),
    /// Moves one step up or down the text sizes; `0` goes back to the default.
    StepTextSize(i32),
    ColorScheme(ColorScheme),
    /// The theme for light mode, by id.
    LightTheme(String),
    /// The theme for dark mode, by id.
    DarkTheme(String),
    /// Whether the theme's accent replaces the desktop's.
    ThemeAccent(bool),
    IconStyle(String),
    /// The locale the interface speaks; empty follows the desktop.
    Language(String),
    Notifications(bool),
    NotificationPreviews(bool),
    NotificationMessagePreview(bool),
    NotificationBoldSubject(bool),
    NotificationPreviewLength(super::NotificationPreviewLength),
    TopBarIcon(super::TopBarIcon),
    MenuBarIcon(bool),
    Seasonal(crate::seasonal::SeasonalChange),
    NotifyVipsOnly(bool),
    /// Puts one button on new-mail notifications, or takes it off.
    NotificationButton {
        button: crate::notify::Button,
        show: bool,
    },
    /// Notifications before calendar events.
    EventReminders(bool),
    /// Stops offering to translate messages in one language, by its code
    /// such as `pt`, or starts again.
    NeverTranslate {
        language: String,
        never: bool,
    },
    UndoSend(UndoSend),
    /// The address new messages come from; `None` means the first account.
    DefaultAccount(Option<String>),
    AccountDefaults(super::AccountDefaults),
    TeamsByDefault {
        email: String,
        enabled: bool,
    },
    InboxCategories(bool),
    DefaultCategory(Category),
    SuggestFollowUps(bool),
    CheckForUpdates(bool),
    /// The updater asked GitHub at this time, in Unix seconds.
    UpdateChecked(i64),
    /// The release version the updater last put a notification up for.
    UpdateAnnounced(String),
    /// What a new message starts as.
    ComposeFormat(ComposeFormat),
    /// The font, size and color new rich-text messages are written in.
    ComposeDefaults(crate::richtext::TypeDefaults),
    /// Ask before a message that promises a file goes without one.
    CheckAttachments(bool),
    /// Keep an open message in Drafts as it is written, or only when saved.
    AutosaveDrafts(bool),
    /// Offer the read receipts senders ask for, or never ask.
    ReadReceipts(ReadReceipts),
    /// Open the composer with Sign on.
    SignByDefault(bool),
    /// Put a `-- ` line above the signature, or leave it out.
    SignatureSeparator(bool),
    /// Turn Encrypt on whenever gpg holds a key for every recipient.
    EncryptWhenPossible(bool),
    /// Read one account's Google contacts, or stop and forget them.
    AccountContacts {
        email: String,
        on: bool,
    },
    /// The space the window shows, remembered for the next start.
    Space(super::Space),
    MailColumnWidth {
        column: super::MailColumn,
        width: i32,
    },
    /// How tall the list is above the message.
    MailListHeight(i32),
    /// How the message list is ordered.
    ListSort(mailrs_domain::ListSort),
    /// The main window's size, saved as it closes.
    WindowSize(super::WindowSize),
    /// The grid the calendar shows.
    CalendarView(super::CalendarView),
    ShowDeclinedEvents(bool),
    /// The All Attachments page has been opened.
    FilesOpened,
    ShowContactBirthdays(bool),
    TasksEnabled(bool),
    ShowTasksInCalendar(bool),
    /// The hours and days meetings usually run in.
    WorkingHours(mailrs_domain::calendar::hours::WorkingHours),
    /// Which day the calendar's grids start the week on.
    WeekStart(mailrs_domain::calendar::week::WeekStart),
    CalendarClock(super::CalendarClock),
    /// The account a new event went on.
    LastCalendarAccount(String),
    /// Folds an account's calendars under its heading in the calendar
    /// sidebar, or opens them again.
    CalendarAccountFolded {
        email: String,
        folded: bool,
    },
    /// Mutes the event reminders of one calendar, or turns them back on.
    CalendarMuted {
        account: AccountId,
        calendar: String,
        muted: bool,
    },
    /// Stops the notifications for new mail in one account's Inbox, or
    /// turns them back on.
    InboxMuted {
        account: AccountId,
        muted: bool,
    },
    /// Folds the old one switch for every account into the per-account
    /// list: all of `emails` when it was on.
    AllContacts(Vec<String>),
    /// The colour the flag button reaches for next.
    FlagColor(FlagColor),
    /// An account's signature. Blank text removes it.
    Signature {
        email: String,
        text: String,
    },
    /// A sender's signature choice and its saved Markdown.
    SenderSignature {
        email: String,
        mode: super::SignatureMode,
        text: String,
    },
    /// Adds the address when it is not a VIP yet, removes it when it is.
    ToggleVip {
        email: String,
        name: String,
    },
    /// Adds or removes a VIP, whatever it was before.
    SetVip {
        email: String,
        name: String,
        add: bool,
    },
    /// Saves a smart mailbox, replacing the one that has its id.
    SaveSmartMailbox(Box<SmartMailbox>),
    DeleteSmartMailbox(String),
    /// Moves a smart mailbox one place up (`-1`) or down (`1`).
    MoveSmartMailbox {
        id: String,
        step: isize,
    },
    /// Keeps a Hide My Email address, replacing the one with the same
    /// address.
    SaveHiddenAddress(HiddenAddress),
    /// Forgets the Hide My Email address with this address.
    ForgetHiddenAddress(String),
    /// Moves an account one place up or down among `emails`.
    MoveAccount {
        emails: Vec<String>,
        email: String,
        step: isize,
    },
    /// Inserts an account before or after another in the live account list.
    ReorderAccount {
        emails: Vec<String>,
        email: String,
        target: String,
        after: bool,
    },
    /// The name the sidebar shows for an account. Blank goes back to the
    /// address.
    AccountName {
        email: String,
        name: String,
    },
    AccountColor {
        email: String,
        index: usize,
    },
    /// A send-as address the owner configured for an SMTP account.
    SaveSender {
        account: String,
        was: Option<String>,
        sender: crate::compose::SendAsAddress,
    },
    RemoveSender {
        account: String,
        email: String,
    },
    /// Every address an account may send as, as Gmail just reported them.
    SendAsAddresses {
        account: String,
        addresses: Vec<crate::compose::SendAsAddress>,
        /// When Gmail answered, in milliseconds since the epoch.
        at: i64,
    },
    /// An account the app already had signed in to Google again. Its
    /// send-as addresses are asked for at once rather than at the next
    /// daily check, and the old list stays until Gmail answers.
    SignedInAgain {
        account: String,
    },
    /// The send-as address an account just sent from.
    LastSender {
        account: String,
        email: String,
    },
    /// The person took an account's storage banner down while it was full
    /// (`Some(true)`) or nearly full, or its level changed (`None`).
    StorageDismissed {
        account: String,
        full: Option<bool>,
    },
    /// Hides the mailing list band for mail from this sender.
    HideListNotice {
        email: String,
    },
    /// The dictionaries to check an account's mail against. Empty follows
    /// the desktop's locale.
    SpellLanguages {
        account: String,
        languages: Vec<String>,
    },
    /// Keeps a word Add to Dictionary accepted.
    KeepWord(String),
    /// Takes a kept word back out.
    ForgetWord(String),
    Ai(AiChange),
    /// Open the assistant's thinking and tool rows as they appear.
    AssistantDetailsExpanded(bool),
    /// Runs this outside tool, `source/tool`, from now on without asking.
    AllowTool(String),
    /// Asks before this outside tool again.
    ForbidTool(String),
    /// Adds an MCP server, or replaces the one named `was`. A server that
    /// changes its name loses the tools answered Always Allow under the
    /// old one, since the keys carry the name.
    SaveMcpServer {
        was: Option<String>,
        server: McpServer,
    },
    /// Removes an MCP server with the tools of it answered Always Allow.
    RemoveMcpServer(String),
    /// Offers an MCP server's tools to the assistant, or stops offering them.
    EnableMcpServer {
        name: String,
        on: bool,
    },
    /// Adds a message action, or replaces the one named `was`.
    SaveMessageAction {
        was: Option<String>,
        action: MessageAction,
    },
    /// Removes the message action with this name.
    RemoveMessageAction(String),
    /// Offers one skill to the assistant, or stops offering it.
    SkillEnabled {
        id: String,
        on: bool,
    },
    /// Lets one skill's commands reach the network, or cuts them off.
    SkillNetwork {
        id: String,
        on: bool,
    },
}

/// A change to the AI settings. API keys live in the keyring and never come
/// through here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AiChange {
    AssistantReasoning(bool),
    TranslationReasoning(bool),
    BookingsReasoning(bool),
    Language(String),
    /// Which model one feature uses.
    Use {
        feature: Feature,
        choice: Use,
    },
    BaseUrl(String),
    ClaudeCommand(String),
    /// The hosted API the "API Key" connection uses.
    ApiProvider(mailrs_ai::ApiProvider),
    ConfirmActions(bool),
    /// How many model requests one assistant turn may make.
    MaxRounds(usize),
    AnalysisTools(bool),
    ImageAttachments(bool),
    FileAttachments(bool),
    /// A server the app found on this machine: its address and first model.
    LocalServer {
        base_url: String,
        model: String,
    },
    /// How the assistant searches the web.
    WebSearch(WebSearch),
    /// The SearXNG server a local model searches with.
    SearxngUrl(String),
}

impl Change {
    /// Makes the change and reports what the window has to redo.
    pub fn apply(self, settings: &mut Settings) -> Effects {
        let before = settings.clone();
        self.apply_to(settings);
        Effects::between(&before, settings)
    }

    /// Makes the change without working out its effects.
    pub fn apply_to(self, settings: &mut Settings) {
        match self {
            Change::MailColumnWidth { column, width } => {
                let width = Some(column.clamp(width));
                match column {
                    super::MailColumn::Mailboxes => settings.mailbox_width = width,
                    super::MailColumn::Messages => settings.message_list_width = width,
                }
            }
            Change::MailListHeight(height) => {
                settings.message_list_height = Some(height.max(super::LIST_HEIGHT_LEAST));
            }
            Change::WindowSize(size) => settings.window_size = Some(size),
            Change::Threading(on) => settings.threading = on,
            Change::PullToRefresh(on) => settings.pull_to_refresh = on,
            Change::ShowBookingCards(on) => settings.show_booking_cards = on,
            Change::ReadBookingsWithAssistant(on) => settings.read_bookings_with_assistant = on,
            Change::FileAwayAlerts(on) => settings.file_away_alerts = on,
            Change::MarkRead(when) => settings.mark_read = when,
            Change::FollowSelectionDirection(on) => settings.follow_selection_direction = on,
            Change::RemoteImages(when) => settings.remote_images = when,
            Change::TextSize(size) => settings.text_size = size,
            Change::PreviewLines(lines) => settings.preview_lines = lines,
            Change::ShortcutPreset(preset) => settings.shortcut_preset = preset,
            Change::Shortcuts(keys) => settings.shortcuts = keys,
            Change::ListDensity(density) => settings.list_density = density,
            Change::ListLayout(layout) => settings.list_layout = layout,
            Change::BoldUnread(on) => settings.bold_unread = on,
            Change::BoldSenders(on) => settings.bold_senders = on,
            Change::ShowAvatars(on) => settings.show_avatars = on,
            Change::ShowLogos(on) => settings.show_logos = on,
            Change::ShowProtection(on) => settings.show_protection = on,
            Change::RemoveTrackers(on) => settings.remove_trackers = on,
            Change::Toolbar(slots) => {
                settings.toolbar = slots.map(|s| crate::toolbar::layout(Some(&s)))
            }
            Change::Sidebar(layout) => settings.sidebar = layout,
            Change::SoftwareRendering(on) => settings.software_rendering = on,
            Change::McpServer(on) => settings.mcp_server = on,
            Change::StepTextSize(step) => {
                settings.text_size = if step == 0 {
                    TextSize::Normal
                } else {
                    let last = TextSize::ALL.len() as i32 - 1;
                    let next = (settings.text_size.index() as i32 + step).clamp(0, last);
                    TextSize::from_index(next as u32)
                };
            }
            Change::ColorScheme(scheme) => settings.color_scheme = scheme,
            Change::LightTheme(id) => settings.themes.light = id,
            Change::DarkTheme(id) => settings.themes.dark = id,
            Change::ThemeAccent(on) => settings.themes.accent = on,
            Change::IconStyle(id) => settings.icon_style = id,
            Change::Language(code) => settings.language = code,
            Change::Notifications(on) => settings.notifications = on,
            Change::NotificationPreviews(on) => settings.notification_previews = on,
            Change::NotificationMessagePreview(on) => settings.notification_message_preview = on,
            Change::NotificationBoldSubject(on) => settings.notification_bold_subject = on,
            Change::NotificationPreviewLength(length) => {
                settings.notification_preview_length = length
            }
            Change::TopBarIcon(icon) => settings.top_bar_icon = icon,
            Change::MenuBarIcon(on) => settings.menu_bar_icon = on,
            Change::Seasonal(change) => change.apply_to(&mut settings.seasonal),
            Change::NotifyVipsOnly(on) => settings.notify_vips_only = on,
            Change::NotificationButton { button, show } => {
                settings.show_notification_button(button, show)
            }
            Change::EventReminders(on) => settings.event_reminders = on,
            Change::NeverTranslate { language, never } => {
                settings.never_translate(&language, never)
            }
            Change::UndoSend(delay) => settings.undo_send = delay,
            Change::DefaultAccount(email) => settings.default_account = email,
            Change::AccountDefaults(defaults) => settings.account_defaults = defaults,
            Change::TeamsByDefault { email, enabled } => {
                if enabled {
                    settings.teams_disabled_by_default.remove(&email);
                } else {
                    settings.teams_disabled_by_default.insert(email);
                }
            }
            Change::InboxCategories(on) => settings.inbox_categories = on,
            Change::DefaultCategory(category) => settings.default_category = category,
            Change::SuggestFollowUps(on) => settings.suggest_follow_ups = on,
            Change::CheckForUpdates(on) => settings.check_for_updates = on,
            Change::UpdateChecked(at) => settings.last_update_check = Some(at),
            Change::UpdateAnnounced(version) => settings.announced_update = Some(version),
            Change::ComposeFormat(format) => settings.compose_format = format,
            Change::ComposeDefaults(defaults) => settings.compose_defaults = defaults,
            Change::CheckAttachments(on) => settings.check_attachments = on,
            Change::AutosaveDrafts(on) => settings.autosave_drafts = on,
            Change::ReadReceipts(when) => settings.read_receipts = when,
            Change::SignByDefault(on) => settings.sign_by_default = on,
            Change::SignatureSeparator(on) => settings.signature_separator = on,
            Change::EncryptWhenPossible(on) => settings.encrypt_when_possible = on,
            Change::AccountContacts { email, on } => {
                let email = email.to_lowercase();
                settings.contact_accounts.retain(|e| *e != email);
                if on {
                    settings.contact_accounts.push(email);
                }
            }
            Change::AllContacts(emails) => {
                if std::mem::take(&mut settings.contacts) {
                    for email in emails {
                        let email = email.to_lowercase();
                        if !settings.contact_accounts.contains(&email) {
                            settings.contact_accounts.push(email);
                        }
                    }
                }
            }
            Change::FlagColor(color) => settings.flag_color = color,
            Change::Space(space) => settings.space = space,
            Change::ListSort(sort) => settings.list_sort = sort,
            Change::CalendarView(mut view) => {
                if let super::CalendarView::Days(count) = &mut view {
                    *count = super::day_count(*count);
                    settings.calendar_days = *count;
                }
                settings.calendar_view = view;
            }
            Change::ShowDeclinedEvents(on) => settings.show_declined_events = on,
            Change::FilesOpened => settings.files_opened = true,
            Change::ShowContactBirthdays(on) => settings.show_contact_birthdays = on,
            Change::TasksEnabled(on) => settings.tasks_enabled = on,
            Change::ShowTasksInCalendar(on) => settings.show_tasks_in_calendar = on,
            Change::WorkingHours(hours) => settings.working_hours = hours,
            Change::WeekStart(week_start) => settings.week_start = week_start,
            Change::CalendarClock(clock) => settings.calendar_clock = clock,
            Change::LastCalendarAccount(email) => settings.last_calendar_account = Some(email),
            Change::CalendarAccountFolded { email, folded } => {
                let email = email.to_lowercase();
                settings.folded_calendar_accounts.retain(|e| *e != email);
                if folded {
                    settings.folded_calendar_accounts.push(email);
                }
            }
            Change::CalendarMuted {
                account,
                calendar,
                muted,
            } => {
                let key = super::muted_key(account, &calendar);
                settings.muted_calendars.retain(|k| *k != key);
                if muted {
                    settings.muted_calendars.push(key);
                }
            }
            Change::InboxMuted { account, muted } => {
                settings.muted_inboxes.retain(|a| *a != account);
                if muted {
                    settings.muted_inboxes.push(account);
                }
            }
            Change::Signature { email, text } => settings.set_signature(&email, &text),
            Change::SenderSignature { email, mode, text } => {
                settings.signature_modes.insert(email.to_lowercase(), mode);
                settings
                    .signatures
                    .insert(email.to_lowercase(), text.trim_end().to_string());
            }
            Change::ToggleVip { email, name } => {
                settings.toggle_vip(&email, &name);
            }
            Change::SetVip { email, name, add } => {
                // Toggling is the one way in and out of the VIP list, so the
                // assistant and the menu store the same key and the same name
                // for the same address. Taking an address out first lets
                // adding it again give it a new name.
                if settings.is_vip(email.trim()) {
                    settings.toggle_vip(&email, &name);
                }
                if add {
                    settings.toggle_vip(&email, &name);
                }
            }
            Change::SaveSmartMailbox(mailbox) => {
                let mailbox = *mailbox;
                match settings
                    .smart_mailboxes
                    .iter_mut()
                    .find(|m| m.id == mailbox.id)
                {
                    Some(slot) => *slot = mailbox,
                    None => settings.smart_mailboxes.push(mailbox),
                }
            }
            Change::DeleteSmartMailbox(id) => settings.smart_mailboxes.retain(|m| m.id != id),
            Change::SaveHiddenAddress(hidden) => {
                match settings
                    .hidden_addresses
                    .iter_mut()
                    .find(|h| h.address == hidden.address)
                {
                    Some(slot) => *slot = hidden,
                    None => settings.hidden_addresses.push(hidden),
                }
            }
            Change::ForgetHiddenAddress(address) => {
                settings.hidden_addresses.retain(|h| h.address != address)
            }
            Change::MoveSmartMailbox { id, step } => settings.move_smart(&id, step),
            Change::MoveAccount {
                emails,
                email,
                step,
            } => {
                let refs: Vec<&str> = emails.iter().map(String::as_str).collect();
                settings.move_account(&refs, &email, step);
            }
            Change::ReorderAccount {
                emails,
                email,
                target,
                after,
            } => {
                let refs: Vec<&str> = emails.iter().map(String::as_str).collect();
                settings.reorder_account(&refs, &email, &target, after);
            }
            Change::AccountName { email, name } => {
                if name.trim().is_empty() {
                    settings.account_names.remove(&email);
                } else {
                    settings.account_names.insert(email, name);
                }
            }
            Change::AccountColor { email, index } => {
                settings.account_colors.insert(email, index);
            }
            Change::SaveSender {
                account,
                was,
                sender,
            } => {
                settings.save_sender(&account, was.as_deref(), sender);
            }
            Change::RemoveSender { account, email } => settings.remove_sender(&account, &email),
            Change::SendAsAddresses {
                account,
                addresses,
                at,
            } => {
                let key = account.to_lowercase();
                settings.send_as_checked.insert(key.clone(), at);
                settings.send_as.insert(key, addresses);
            }
            Change::SignedInAgain { account } => {
                settings.send_as_checked.remove(&account.to_lowercase());
            }
            Change::LastSender { account, email } => {
                settings.last_sender.insert(account.to_lowercase(), email);
            }
            Change::StorageDismissed { account, full } => match full {
                Some(full) => {
                    settings
                        .storage_dismissed
                        .insert(account.to_lowercase(), full);
                }
                None => {
                    settings.storage_dismissed.remove(&account.to_lowercase());
                }
            },
            Change::HideListNotice { email } => {
                let email = email.trim().to_lowercase();
                if !email.is_empty() {
                    settings.hidden_list_notices.insert(email);
                }
            }
            Change::SpellLanguages { account, languages } => {
                let key = account.to_lowercase();
                if languages.is_empty() {
                    settings.spell_languages.remove(&key);
                } else {
                    settings.spell_languages.insert(key, languages);
                }
            }
            Change::KeepWord(word) => {
                let word = word.trim().to_lowercase();
                if !word.is_empty() && !settings.spell_words.contains(&word) {
                    settings.spell_words.push(word);
                    settings.spell_words.sort();
                }
            }
            Change::ForgetWord(word) => {
                let word = word.trim().to_lowercase();
                settings.spell_words.retain(|kept| *kept != word);
            }
            Change::Ai(change) => change.apply_to(&mut settings.ai),
            Change::AssistantDetailsExpanded(on) => settings.assistant_details_expanded = on,
            Change::AllowTool(key) => {
                if !settings.assistant_allowed_tools.contains(&key) {
                    settings.assistant_allowed_tools.push(key);
                }
            }
            Change::ForbidTool(key) => settings.assistant_allowed_tools.retain(|k| *k != key),
            Change::SaveMcpServer { was, server } => {
                let replaced = was.as_deref().unwrap_or(&server.name).to_string();
                if replaced != server.name {
                    forget_mcp_tools(settings, &replaced);
                }
                match settings.mcp_servers.iter_mut().find(|s| s.name == replaced) {
                    Some(slot) => *slot = server,
                    None => settings.mcp_servers.push(server),
                }
            }
            Change::RemoveMcpServer(name) => {
                settings.mcp_servers.retain(|s| s.name != name);
                forget_mcp_tools(settings, &name);
            }
            Change::EnableMcpServer { name, on } => {
                if let Some(server) = settings.mcp_servers.iter_mut().find(|s| s.name == name) {
                    server.enabled = on;
                }
            }
            Change::SaveMessageAction { was, action } => {
                let replaced = was.as_deref().unwrap_or(&action.name).to_string();
                match settings
                    .message_actions
                    .iter_mut()
                    .find(|a| a.name == replaced)
                {
                    Some(slot) => *slot = action,
                    None => settings.message_actions.push(action),
                }
            }
            Change::RemoveMessageAction(name) => {
                settings.message_actions.retain(|a| a.name != name);
            }
            Change::SkillEnabled { id, on } => {
                let mut skill = settings.skill(&id);
                skill.enabled = on;
                set_skill(settings, id, skill);
            }
            Change::SkillNetwork { id, on } => {
                let mut skill = settings.skill(&id);
                skill.allow_network = on;
                set_skill(settings, id, skill);
            }
        }
    }
}

/// Drops the Always Allow answers for one MCP server's tools.
fn forget_mcp_tools(settings: &mut Settings, server: &str) {
    let prefix = format!("mcp:{server}/");
    settings
        .assistant_allowed_tools
        .retain(|key| !key.starts_with(&prefix));
}

impl AiChange {
    fn apply_to(self, ai: &mut super::AiSettings) {
        match self {
            AiChange::AssistantReasoning(on) => ai.assistant_reasoning = on,
            AiChange::TranslationReasoning(on) => ai.translation_reasoning = on,
            AiChange::BookingsReasoning(on) => ai.bookings_reasoning = on,
            AiChange::Use { feature, choice } => ai.set_use(feature, choice),
            AiChange::Language(name) => {
                if let Some(name) = crate::assistant::language::normalize(&name)
                    && name != ai.language
                {
                    ai.language_revision = ai.language_revision.wrapping_add(1);
                    ai.language = name;
                }
            }
            AiChange::BaseUrl(url) => ai.base_url = url,
            AiChange::ClaudeCommand(command) => ai.claude_command = command,
            AiChange::ApiProvider(provider) => {
                ai.api_provider = provider;
                // A model name belongs to one provider, so a feature on
                // this connection takes the new provider's model.
                let model = ai.api_model(provider).to_string();
                for choice in ai.uses.values_mut() {
                    if let super::Use::Model {
                        connection: super::AiProvider::Api,
                        model: was,
                    } = choice
                    {
                        *was = model.clone();
                    }
                }
            }
            AiChange::ConfirmActions(on) => ai.confirm_actions = on,
            AiChange::MaxRounds(rounds) => ai.max_rounds = rounds.clamp(MIN_ROUNDS, MAX_ROUNDS),
            AiChange::AnalysisTools(on) => ai.analysis_tools = on,
            AiChange::ImageAttachments(on) => ai.image_attachments = on,
            AiChange::FileAttachments(on) => {
                ai.file_attachments = on;
                // Any attachment includes images, so allowing it allows
                // them, and they stay allowed if it is turned off again.
                if on {
                    ai.image_attachments = true;
                }
            }
            AiChange::LocalServer { base_url, model } => {
                ai.base_url = base_url;
                ai.local_model = model;
            }
            AiChange::WebSearch(choice) => ai.web_search = choice,
            AiChange::SearxngUrl(url) => ai.searxng_url = url.trim().trim_end_matches('/').into(),
        }
    }
}

/// Stores one skill's switches. A skill with both off keeps no entry, so
/// the file lists only the skills somebody turned something on for.
fn set_skill(settings: &mut Settings, id: String, skill: super::SkillSettings) {
    if skill == super::SkillSettings::default() {
        settings.assistant_skills.remove(&id);
    } else {
        settings.assistant_skills.insert(id, skill);
    }
}

/// Declares [`Setting`] from a table of every field of [`Settings`]: the
/// ones the assistant may set by name, each beside the [`Change`] variant of
/// the same name that takes its one value, and the ones held back. The field
/// is the key in `settings.toml` and the name the tool takes. The table has
/// to name every field once, so a new preference does not compile until
/// someone puts it on one side.
macro_rules! settable {
    (
        may_set { $($setting:ident => $field:ident,)* }
        held_back { $($held:ident,)* }
    ) => {
        /// A preference the assistant may read and change by name. The
        /// assistant's own settings are left out on purpose, and so is
        /// anything it would need a shape more complicated than one JSON
        /// value to set.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Setting {
            $($setting,)*
        }

        impl Setting {
            /// In the order the assistant sees them.
            pub const ALL: [Setting; [$(stringify!($setting)),*].len()] =
                [$(Setting::$setting),*];

            /// The key in `settings.toml`, which is the name the tool takes too.
            pub fn name(self) -> &'static str {
                match self {
                    $(Setting::$setting => stringify!($field),)*
                }
            }

            /// What this setting is now, in the JSON the tool reports.
            pub fn value(self, settings: &Settings) -> Value {
                match self {
                    $(Setting::$setting => json!(settings.$field),)*
                }
            }

            /// Reads the tool's JSON into a change, or says what is wrong
            /// with it.
            pub fn change(self, value: &Value) -> Result<Change, String> {
                fn read<T: DeserializeOwned>(value: &Value) -> Result<T, String> {
                    serde_json::from_value(value.clone()).map_err(|err| err.to_string())
                }
                Ok(match self {
                    $(Setting::$setting => Change::$setting(read(value)?),)*
                })
            }
        }

        // Never called. Building a `Settings` names every field, so a new
        // one fails to compile, as a missing field, until it is listed.
        const _: fn(Settings) -> Settings = |settings| Settings {
            $($field: settings.$field,)*
            $($held: settings.$held,)*
        };
    };
}

settable! {
    may_set {
        Threading => threading,
        PullToRefresh => pull_to_refresh,
        MarkRead => mark_read,
        FollowSelectionDirection => follow_selection_direction,
        RemoteImages => remote_images,
        TextSize => text_size,
        PreviewLines => preview_lines,
        ListDensity => list_density,
        ListLayout => list_layout,
        BoldUnread => bold_unread,
        BoldSenders => bold_senders,
        ShowAvatars => show_avatars,
        ShowLogos => show_logos,
        ShowProtection => show_protection,
        RemoveTrackers => remove_trackers,
        SoftwareRendering => software_rendering,
        ColorScheme => color_scheme,
        Notifications => notifications,
        NotificationPreviews => notification_previews,
        NotifyVipsOnly => notify_vips_only,
        EventReminders => event_reminders,
        UndoSend => undo_send,
        DefaultAccount => default_account,
        ComposeFormat => compose_format,
        ComposeDefaults => compose_defaults,
    }
    held_back {
        show_booking_cards,
        read_bookings_with_assistant,
        file_away_alerts,
        // The person's own keys, a list of changes and a set to start from.
        shortcut_preset,
        shortcuts,
        account_colors,
        account_names,
        account_order,
        account_defaults,
        teams_disabled_by_default,
        ai,
        // The updater's own record of what it announced.
        announced_update,
        // Where the window was and what the calendar showed are the
        // window's memory of the person's own clicks.
        mailbox_width,
        message_list_width,
        message_list_height,
        list_sort,
        window_size,
        calendar_view,
        calendar_days,
        last_calendar_account,
        folded_calendar_accounts,
        muted_calendars,
        muted_inboxes,
        toolbar,
        sidebar,
        // How the assistant's pane lays out its own turns belongs with the
        // rest of its settings, on the AI page.
        assistant_allowed_tools,
        assistant_details_expanded,
        // Skills and whether their scripts reach the network are for the
        // person to turn on, never the model.
        assistant_skills,
        // The composer reads this as a message goes out, so the assistant
        // has no business turning the warning off.
        check_attachments,
        // Whether a draft is kept while it is written is the person's
        // habit to set, not the assistant's.
        autosave_drafts,
        // Telling a sender their mail was read is the person's call, so
        // the assistant does not turn the question on or off.
        read_receipts,
        // Whether the app asks GitHub for new releases is the person's
        // call, made in Preferences.
        check_for_updates,
        // Reading contacts asks Google for access of its own, so it stays a
        // choice the person makes in Preferences.
        contact_accounts,
        contacts,
        // How the inbox is arranged, and which slice of it opens first, is
        // the person's own view of their mail. It sits beside
        // inbox_categories for the same reason.
        default_category,
        // Whether mail goes out signed or encrypted is the person's to
        // decide, not something the assistant flips.
        encrypt_when_possible,
        flag_color,
        hidden_addresses,
        inbox_categories,
        // A new language only arrives with a restart, and the assistant can
        // neither restart the app nor ask for one, so it would change a
        // preference with nothing to show.
        language,
        // The icon style is the person's own pick from the Preferences page.
        icon_style,
        last_sender,
        // Which storage banners the person took down is their own click.
        storage_dismissed,
        // Hiding the band is a click on the band; the assistant has no
        // way to see which senders it would hide for.
        hidden_list_notices,
        last_update_check,
        // Each server runs commands or reaches a service of the person's
        // choosing, so only Preferences adds one.
        mcp_servers,
        // Each action runs a program of the person's choosing, so only
        // Preferences adds one, as with the servers.
        message_actions,
        // The switch that opens the app to outside AI tools: the assistant
        // must never turn it on for itself, or for whoever wrote a message.
        mcp_server,
        // Which buttons a notification carries is a list, and a setting the
        // assistant changes by name holds one value.
        notification_buttons,
        // Exposing message text in desktop notifications is the person's choice.
        notification_message_preview,
        notification_bold_subject,
        notification_preview_length,
        // The tray icon is the app's own to show or hide, not the assistant's.
        top_bar_icon,
        menu_bar_icon,
        // Dressing the window up is the person's choice, not the assistant's.
        seasonal,
        // Colour themes name files on disk, so only Preferences picks one.
        themes,
        // A list too, of the languages the person reads as they are.
        never_translate,
        send_as,
        // When Gmail last answered is the app's own bookkeeping.
        send_as_checked,
        // Hiding declined events is the person's own view of the calendar,
        // and so is which space the window opened on.
        show_declined_events,
        // Set by opening the page.
        files_opened,
        show_contact_birthdays,
        tasks_enabled,
        show_tasks_in_calendar,
        sign_by_default,
        signature_separator,
        signatures,
        signature_modes,
        smart_mailboxes,
        space,
        spell_languages,
        spell_words,
        suggest_follow_ups,
        vips,
        // Working hours shade the grid and bound the assistant's own
        // free-time tool; a tool that could widen its own bound would
        // make the two hard to reason about together, so this stays a
        // choice the person makes in Preferences.
        working_hours,
        // Where the week starts is the person's own view of the grid,
        // like working hours.
        week_start,
        calendar_clock,
    }
}

impl Setting {
    pub fn named(name: &str) -> Option<Setting> {
        Setting::ALL.into_iter().find(|s| s.name() == name)
    }
}

/// One part of the window that a settings change leaves stale.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Effect {
    /// The list groups mail differently, so list the mailbox again.
    ListShape,
    /// Whether a touchpad pull checks for mail.
    PullToRefresh,
    /// Booking cards on or off, and alerts filed away or not: the sync
    /// reads both, and the rows show or hide their marks.
    Bookings,
    /// The sidebar's accounts: their order, names, colours, smart
    /// mailboxes, and VIPs.
    Accounts,
    /// Rows carry an account's colour, so draw them again.
    RowColors,
    /// Preview length and unread weight, without fetching the list again.
    RowAppearance,
    /// The keys the windows answer to.
    Shortcuts,
    /// Whether the list and the conversation sit side by side or one at a time.
    MailLayout,
    /// A smart mailbox's conditions, which the one on screen holds a copy of.
    SmartMailboxes,
    /// Who counts as a VIP, which the open conversation marks.
    Vips,
    /// Whether Follow Up belongs in the sidebar.
    FollowUps,
    /// Whether the inbox splits into categories.
    Categories,
    /// The assistant's connection or its model, which the assistant pane
    /// shows in its title.
    Assistant,
    /// How large the conversation's text is.
    TextSize,
    /// Whether contacts supply names and photos, which rows and the open
    /// conversation show.
    Contacts,
    /// Light or dark.
    Theme,
    /// Which icon style the app draws its icons in.
    IconStyle,
    /// The interface's language, which only a restart can change: GTK and
    /// gettext both read the locale as the process starts. The window says
    /// so and offers a restart rather than translating half of itself.
    Language,
    /// The week start or time format, which an open calendar redraws for at once.
    Calendar,
    Tasks,
    /// Which languages get no translation card, which the open
    /// conversation's card reads.
    Translation,
    Toolbar,
    /// Whether the window is dressed for a holiday, and how.
    Seasonal,
    /// Which senders' mailing list band is hidden, which the open
    /// conversation's band reads.
    ListNotices,
    /// The message actions, which the More menu lists.
    MessageActions,
    /// Whether the Mac's menu bar carries the app's icon.
    MenuBarIcon,
}

impl Effect {
    /// In the order the window applies them: accounts first, because the
    /// rows and the smart mailbox on screen read what it sets.
    pub const ALL: [Effect; 26] = [
        Effect::ListShape,
        Effect::PullToRefresh,
        Effect::Bookings,
        Effect::Accounts,
        Effect::RowColors,
        Effect::RowAppearance,
        Effect::Shortcuts,
        Effect::MailLayout,
        Effect::SmartMailboxes,
        Effect::Vips,
        Effect::FollowUps,
        Effect::Categories,
        Effect::Assistant,
        Effect::TextSize,
        Effect::Contacts,
        Effect::Theme,
        Effect::IconStyle,
        Effect::Language,
        Effect::Calendar,
        Effect::Tasks,
        Effect::Translation,
        Effect::Toolbar,
        Effect::Seasonal,
        Effect::ListNotices,
        Effect::MessageActions,
        Effect::MenuBarIcon,
    ];
}

/// The effects of one change: what the window redraws, each at most once
/// and in [`Effect::ALL`] order, and what the app does to the address books
/// on this computer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Effects {
    shown: Vec<Effect>,
    address_books: AddressBooks,
}

/// What a change to the contact switches asks of the address books kept on
/// this computer. It follows from the settings alone, so Preferences, the
/// startup fold of the old switch, and any later caller of
/// [`Change::AccountContacts`] read and forget the same way.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AddressBooks {
    /// An account started reading its contacts: read the address books now,
    /// and ask Google for access where an account lacks it.
    pub read: bool,
    /// The accounts, by lower-case address, that stopped reading contacts.
    /// Their stored contacts and photos go.
    pub forget: Vec<String>,
}

impl AddressBooks {
    fn between(before: &Settings, after: &Settings) -> AddressBooks {
        let started = after
            .contact_accounts
            .iter()
            .any(|email| !before.contact_accounts.contains(email));
        // The fold turns the old switch off as it turns each account on, and
        // it read every account's book even when the list already held them.
        let folded = before.contacts && !after.contacts;
        AddressBooks {
            read: started || folded,
            forget: before
                .contact_accounts
                .iter()
                .filter(|email| !after.contact_accounts.contains(email))
                .cloned()
                .collect(),
        }
    }
}

impl Effects {
    /// Nothing on screen has to change.
    pub fn is_empty(&self) -> bool {
        self.shown.is_empty()
    }

    pub fn has(&self, effect: Effect) -> bool {
        self.shown.contains(&effect)
    }

    pub fn iter(&self) -> impl Iterator<Item = Effect> + '_ {
        self.shown.iter().copied()
    }

    pub fn address_books(&self) -> &AddressBooks {
        &self.address_books
    }

    /// What changed between two sets of preferences.
    ///
    /// Every field is named below, so a new preference will not compile
    /// until someone says whether the window has to react to it.
    pub fn between(before: &Settings, after: &Settings) -> Effects {
        let Settings {
            threading,
            pull_to_refresh,
            show_booking_cards,
            read_bookings_with_assistant,
            file_away_alerts,
            mark_read,
            follow_selection_direction,
            remote_images,
            text_size,
            preview_lines,
            shortcut_preset,
            shortcuts,
            list_density,
            list_layout,
            bold_unread,
            bold_senders,
            show_avatars,
            show_logos,
            show_protection,
            remove_trackers,
            toolbar,
            sidebar,
            software_rendering,
            color_scheme,
            themes,
            icon_style,
            language,
            notifications,
            notification_previews,
            default_account,
            account_defaults,
            teams_disabled_by_default,
            signatures,
            signature_modes,
            undo_send,
            flag_color,
            vips,
            notify_vips_only,
            notification_buttons,
            notification_message_preview,
            notification_bold_subject,
            notification_preview_length,
            menu_bar_icon,
            top_bar_icon,
            seasonal,
            event_reminders,
            never_translate,
            smart_mailboxes,
            account_order,
            account_colors,
            account_names,
            mcp_servers,
            message_actions,
            mcp_server,
            ai,
            assistant_details_expanded,
            assistant_allowed_tools,
            assistant_skills,
            hidden_addresses,
            inbox_categories,
            default_category,
            suggest_follow_ups,
            spell_languages,
            spell_words,
            last_sender,
            storage_dismissed,
            hidden_list_notices,
            send_as,
            send_as_checked,
            compose_format,
            compose_defaults,
            check_attachments,
            autosave_drafts,
            read_receipts,
            sign_by_default,
            signature_separator,
            encrypt_when_possible,
            contacts,
            contact_accounts,
            check_for_updates,
            last_update_check,
            announced_update,
            space,
            mailbox_width,
            message_list_width,
            message_list_height,
            list_sort,
            window_size,
            calendar_view,
            calendar_days,
            show_declined_events,
            // Nothing on screen reads it: the page is open when it changes.
            files_opened: _,
            show_contact_birthdays,
            tasks_enabled,
            show_tasks_in_calendar,
            working_hours,
            week_start,
            calendar_clock,
            last_calendar_account,
            folded_calendar_accounts,
            muted_calendars,
            muted_inboxes,
        } = after;
        // These leave the window as it is. The flag colour, the delay before
        // Send commits, and the rest are read when they are needed, so
        // changing one saves the file and stops there.
        let _quiet = (
            mark_read,
            follow_selection_direction,
            remote_images,
            // Read once, before the web engine starts: a change here
            // takes effect at the next start.
            software_rendering,
            notifications,
            notification_previews,
            default_account,
            account_defaults,
            teams_disabled_by_default,
            signatures,
            signature_modes,
            undo_send,
            flag_color,
            notify_vips_only,
            notification_buttons,
            notification_message_preview,
            notification_bold_subject,
            notification_preview_length,
            // The app reads this itself; no window part changes.
            top_bar_icon,
            // The reminder scheduler reads this on each check, at most a
            // minute away.
            event_reminders,
            hidden_addresses,
            // The composer reads these when it opens, so a refreshed alias
            // list or a newly kept word changes nothing already on screen.
            spell_languages,
            spell_words,
            last_sender,
            // The window rebuilds its banners itself after a dismissal.
            storage_dismissed,
            send_as,
            send_as_checked,
            compose_format,
            // Each open composer asks for these when it saves or sends.
            compose_defaults,
            check_attachments,
            // Each open composer asks for this at its next autosave tick,
            // so there is nothing for the window to do.
            autosave_drafts,
            // The run reads this as each message opens.
            read_receipts,
            sign_by_default,
            signature_separator,
            encrypt_when_possible,
            // Read when a link is clicked, so nothing on screen changes.
            remove_trackers,
            // The pane reads this as it adds a row, and rows already in the
            // chat stay as the reader left them.
            assistant_details_expanded,
            // The toolbox reads these when a turn starts.
            assistant_allowed_tools,
            // So do these, and the AI page stops a server it turns off.
            mcp_servers,
            // The app starts or stops the socket itself, in `commit_settings`.
            mcp_server,
            // A chat reads the skills as it starts, so a switch changes the
            // next chat rather than the one on screen.
            assistant_skills,
            // The updater reads these when its timer fires.
            check_for_updates,
            last_update_check,
            announced_update,
            // The calendar changes its own view as the person picks one,
            // and the setting only remembers the pick for the next start.
            space,
            mailbox_width,
            message_list_width,
            message_list_height,
            // The list reloads itself when the person picks an order.
            list_sort,
            window_size,
            calendar_view,
            calendar_days,
            // The grid and the free-time tool read this as they need it,
            // so changing it saves the file and stops there too.
            working_hours,
            // The New Event button remembers this by itself, for the
            // next new event; nothing on screen reads it.
            last_calendar_account,
            // The calendar sidebar folds the account itself as the
            // person clicks its heading.
            folded_calendar_accounts,
            // The reminder scheduler reads this on each check, and the
            // calendar sidebar redraws its own rows.
            muted_calendars,
        );
        let smart_changed = *smart_mailboxes != before.smart_mailboxes;
        let colors_changed = *account_colors != before.account_colors;
        let vips_changed = *vips != before.vips;
        // Walking Effect::ALL keeps the order the window relies on.
        let shown = Effect::ALL
            .into_iter()
            .filter(|effect| match effect {
                Effect::ListShape => *threading != before.threading,
                Effect::PullToRefresh => *pull_to_refresh != before.pull_to_refresh,
                Effect::Bookings => {
                    *show_booking_cards != before.show_booking_cards
                        || *read_bookings_with_assistant != before.read_bookings_with_assistant
                        || ai.resolved(Feature::Bookings) != before.ai.resolved(Feature::Bookings)
                        || ai.base_url != before.ai.base_url
                        || ai.claude_command != before.ai.claude_command
                        || ai.bookings_reasoning != before.ai.bookings_reasoning
                        || *file_away_alerts != before.file_away_alerts
                }
                Effect::Accounts => {
                    smart_changed
                        || colors_changed
                        || vips_changed
                        || *sidebar != before.sidebar
                        || *account_order != before.account_order
                        || *account_names != before.account_names
                        || *muted_inboxes != before.muted_inboxes
                }
                Effect::RowColors => colors_changed,
                Effect::RowAppearance => {
                    *preview_lines != before.preview_lines
                        || *list_density != before.list_density
                        || *bold_unread != before.bold_unread
                        || *bold_senders != before.bold_senders
                        || *show_avatars != before.show_avatars
                        || *show_logos != before.show_logos
                        || *show_protection != before.show_protection
                }
                Effect::Shortcuts => {
                    *tasks_enabled != before.tasks_enabled
                        || *shortcut_preset != before.shortcut_preset
                        || *shortcuts != before.shortcuts
                }
                Effect::MailLayout => *list_layout != before.list_layout,
                Effect::SmartMailboxes => smart_changed,
                Effect::Vips => vips_changed,
                Effect::FollowUps => *suggest_follow_ups != before.suggest_follow_ups,
                // The bar itself, and which of its tabs the window opens
                // on: both are the category strip redrawing.
                Effect::Categories => {
                    *inbox_categories != before.inbox_categories
                        || *default_category != before.default_category
                }
                // The pane shows the connection and its model. The rest of
                // `ai` is read as a turn starts or a feature runs.
                Effect::Assistant => {
                    (ai.provider, ai.model_on(ai.provider))
                        != (before.ai.provider, before.ai.model_on(before.ai.provider))
                }
                Effect::Toolbar => *toolbar != before.toolbar,
                Effect::Seasonal => *seasonal != before.seasonal,
                Effect::ListNotices => *hidden_list_notices != before.hidden_list_notices,
                Effect::MessageActions => *message_actions != before.message_actions,
                Effect::MenuBarIcon => *menu_bar_icon != before.menu_bar_icon,
                Effect::TextSize => *text_size != before.text_size,
                Effect::Contacts => {
                    *contacts != before.contacts || *contact_accounts != before.contact_accounts
                }
                Effect::Theme => *color_scheme != before.color_scheme || *themes != before.themes,
                Effect::IconStyle => *icon_style != before.icon_style,
                Effect::Language => *language != before.language,
                Effect::Tasks => *tasks_enabled != before.tasks_enabled,
                Effect::Calendar => {
                    *week_start != before.week_start
                        || *calendar_clock != before.calendar_clock
                        || *show_contact_birthdays != before.show_contact_birthdays
                        || *tasks_enabled != before.tasks_enabled
                        || *show_tasks_in_calendar != before.show_tasks_in_calendar
                        || *show_declined_events != before.show_declined_events
                }
                Effect::Translation => {
                    *never_translate != before.never_translate || ai.language != before.ai.language
                }
            })
            .collect();
        Effects {
            shown,
            address_books: AddressBooks::between(before, after),
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_old_settings_file_with_the_native_window_key_still_reads() {
        use crate::settings::Settings;
        // A copy that had the hybrid's switch wrote the key. It reads, the
        // rest of the file with it, and the next save leaves the key out.
        let old: Settings =
            toml::from_str("native_mac_window = true\nsoftware_rendering = true").unwrap();
        assert!(old.software_rendering);
        let saved = toml::to_string(&old).unwrap();
        assert!(!saved.contains("native_mac_window"), "{saved}");
        let again: Settings = toml::from_str(&saved).unwrap();
        assert!(again.software_rendering);
    }

    #[test]
    fn message_list_preferences_round_trip_and_only_redraw_rows() {
        use super::{Change, Effect, Effects};
        use crate::settings::{PreviewLines, Settings};
        let before: Settings = toml::from_str("").unwrap();
        assert_eq!(before.preview_lines, PreviewLines::Two);
        assert!(before.bold_unread);
        assert!(!before.bold_senders);
        assert!(before.show_avatars);
        for lines in [PreviewLines::None, PreviewLines::One] {
            let mut after = before.clone();
            Change::PreviewLines(lines).apply_to(&mut after);
            Change::BoldUnread(false).apply_to(&mut after);
            let saved: Settings = toml::from_str(&toml::to_string(&after).unwrap()).unwrap();
            assert_eq!(saved.preview_lines, lines);
            assert!(!saved.bold_unread);
            assert_eq!(
                Effects::between(&before, &saved).iter().collect::<Vec<_>>(),
                vec![Effect::RowAppearance]
            );
        }
    }

    #[test]
    fn message_actions_persist_rename_and_go_and_only_redraw_the_menu() {
        use super::{Change, Effect, Effects};
        use crate::settings::Settings;
        use crate::settings::message_actions::MessageAction;
        let before: Settings = toml::from_str("").unwrap();
        assert!(before.message_actions.is_empty());
        let action = |name: &str| MessageAction {
            name: name.to_string(),
            command: "file-message".to_string(),
            args: vec!["--to".to_string(), "support".to_string(), "%f".to_string()],
            ..Default::default()
        };
        let mut after = before.clone();
        Change::SaveMessageAction {
            was: None,
            action: action("File"),
        }
        .apply_to(&mut after);
        let saved: Settings = toml::from_str(&toml::to_string(&after).unwrap()).unwrap();
        assert_eq!(saved.message_actions, vec![action("File")]);
        assert_eq!(
            Effects::between(&before, &saved).iter().collect::<Vec<_>>(),
            vec![Effect::MessageActions]
        );
        let mut renamed = saved.clone();
        Change::SaveMessageAction {
            was: Some("File".to_string()),
            action: action("File a Case"),
        }
        .apply_to(&mut renamed);
        assert_eq!(renamed.message_actions, vec![action("File a Case")]);
        Change::RemoveMessageAction("File a Case".to_string()).apply_to(&mut renamed);
        assert!(renamed.message_actions.is_empty());
    }

    #[test]
    fn shortcut_choices_persist_and_only_move_the_keys() {
        use super::{Change, Effect, Effects};
        use crate::settings::{Settings, ShortcutOverride, ShortcutPreset};
        let before: Settings = toml::from_str("").unwrap();
        assert_eq!(before.shortcut_preset, ShortcutPreset::PenguinMail);
        assert!(before.shortcuts.is_empty());
        let moved = ShortcutOverride {
            action: "win.archive".into(),
            default: "e".into(),
            trigger: "y".into(),
        };
        for change in [
            Change::ShortcutPreset(ShortcutPreset::Gmail),
            Change::Shortcuts(vec![moved.clone()]),
        ] {
            let mut after = before.clone();
            change.apply_to(&mut after);
            let saved: Settings = toml::from_str(&toml::to_string(&after).unwrap()).unwrap();
            assert_eq!(saved, after);
            assert_eq!(
                Effects::between(&before, &saved).iter().collect::<Vec<_>>(),
                vec![Effect::Shortcuts]
            );
        }
        let text = toml::to_string(&Settings {
            shortcuts: vec![moved],
            ..Settings::default()
        })
        .unwrap();
        assert!(text.contains("[[shortcuts]]") && text.contains("default = \"e\""));
    }

    #[test]
    fn list_density_and_layout_persist_and_default_to_todays_list() {
        use super::{Change, Effect, Effects};
        use crate::settings::{ListDensity, ListLayout, Settings};
        let before: Settings = toml::from_str("").unwrap();
        assert_eq!(before.list_density, ListDensity::Comfortable);
        assert_eq!(before.list_layout, ListLayout::Columns);
        for (change, effect) in [
            (
                Change::ListDensity(ListDensity::Compact),
                Effect::RowAppearance,
            ),
            (
                Change::ListLayout(ListLayout::FullWidth),
                Effect::MailLayout,
            ),
        ] {
            let mut after = before.clone();
            change.apply_to(&mut after);
            let saved: Settings = toml::from_str(&toml::to_string(&after).unwrap()).unwrap();
            assert_eq!(saved, after);
            assert_eq!(
                Effects::between(&before, &saved).iter().collect::<Vec<_>>(),
                vec![effect]
            );
        }
    }

    #[test]
    fn sender_appearance_changes_persist_and_only_redraw_rows() {
        use super::{Change, Effect, Effects};
        use crate::settings::Settings;
        let before = Settings::default();
        for change in [
            Change::BoldSenders(true),
            Change::ShowAvatars(false),
            Change::ShowLogos(false),
            Change::ShowProtection(true),
        ] {
            let mut after = before.clone();
            change.apply_to(&mut after);
            let saved: Settings = toml::from_str(&toml::to_string(&after).unwrap()).unwrap();
            assert_eq!(saved, after);
            assert_eq!(
                Effects::between(&before, &saved).iter().collect::<Vec<_>>(),
                vec![Effect::RowAppearance]
            );
        }
    }

    #[test]
    fn removing_trackers_is_on_by_default_and_persists_without_redrawing() {
        use super::{Change, Effects};
        use crate::settings::Settings;
        let before: Settings = toml::from_str("").unwrap();
        assert!(before.remove_trackers);
        let mut after = before.clone();
        Change::RemoveTrackers(false).apply_to(&mut after);
        let saved: Settings = toml::from_str(&toml::to_string(&after).unwrap()).unwrap();
        assert!(!saved.remove_trackers);
        assert!(Effects::between(&before, &saved).iter().next().is_none());
    }

    #[test]
    fn the_window_size_round_trips_without_refreshing_mail() {
        use crate::settings::{Settings, WindowSize};
        let size = WindowSize {
            width: 1100,
            height: 700,
            maximized: true,
        };
        let mut settings = Settings::default();
        assert_eq!(settings.window_size, None);
        let effects = super::Change::WindowSize(size).apply(&mut settings);
        assert!(effects.is_empty());
        let saved: Settings = toml::from_str(&toml::to_string(&settings).unwrap()).unwrap();
        assert_eq!(saved.window_size, Some(size));
    }

    #[test]
    fn a_remembered_window_is_cut_to_the_monitor_and_not_below_its_least() {
        use crate::settings::WindowSize;
        let size = |width, height| WindowSize {
            width,
            height,
            maximized: false,
        };
        assert_eq!(size(1320, 840).fit((1920, 1080)), (1320, 840));
        assert_eq!(size(2400, 1300).fit((1366, 768)), (1366, 768));
        assert_eq!(size(10, 10).fit((1366, 768)), WindowSize::LEAST);
        assert_eq!(size(2400, 1300).fit((i32::MAX, i32::MAX)), (2400, 1300));
    }

    #[test]
    fn above_is_saved_and_read_back() {
        use crate::settings::{ListLayout, Settings};
        let mut settings = Settings::default();
        super::Change::ListLayout(ListLayout::Above).apply(&mut settings);
        let saved = toml::to_string(&settings).unwrap();
        assert!(saved.contains("list_layout = \"above\""), "{saved}");
        let loaded: Settings = toml::from_str(&saved).unwrap();
        assert_eq!(loaded.list_layout, ListLayout::Above);
    }

    #[test]
    fn the_list_height_is_saved_only_when_set() {
        use crate::settings::{LIST_HEIGHT_LEAST, Settings};
        let mut settings = Settings::default();
        assert!(
            !toml::to_string(&settings)
                .unwrap()
                .contains("message_list_height")
        );
        let effects = super::Change::MailListHeight(1).apply(&mut settings);
        assert!(effects.is_empty());
        assert_eq!(settings.message_list_height, Some(LIST_HEIGHT_LEAST));
        let saved = toml::to_string(&settings).unwrap();
        let loaded: Settings = toml::from_str(&saved).unwrap();
        assert_eq!(loaded, settings);
    }

    #[test]
    fn column_widths_are_bounded_and_round_trip_without_refreshing_mail() {
        use crate::settings::{MailColumn, Settings};
        let mut settings = Settings::default();
        assert_eq!(settings.mailbox_width, None);
        assert_eq!(settings.message_list_width, None);
        for (column, width) in [
            (MailColumn::Mailboxes, i32::MIN),
            (MailColumn::Messages, i32::MAX),
        ] {
            let effects = super::Change::MailColumnWidth { column, width }.apply(&mut settings);
            assert!(effects.is_empty());
        }
        assert_eq!(
            settings.mailbox_width,
            Some(MailColumn::Mailboxes.limits().0)
        );
        assert_eq!(
            settings.message_list_width,
            Some(MailColumn::Messages.limits().1)
        );
        let saved = toml::to_string(&settings).unwrap();
        let loaded: Settings = toml::from_str(&saved).unwrap();
        assert_eq!(loaded, settings);
    }

    use super::*;
    use crate::settings::{AiProvider, Use};
    use mailrs_ai::ApiProvider;
    use mailrs_domain::smart::{Condition, Field};

    fn effects(change: Change) -> Effects {
        change.apply(&mut Settings::default())
    }

    #[test]
    fn a_kept_word_is_sorted_and_kept_once_and_can_be_forgotten() {
        let mut settings = Settings::default();
        for word in ["Zebra", "apple", " APPLE ", ""] {
            Change::KeepWord(word.into()).apply(&mut settings);
        }
        assert_eq!(settings.spell_words, ["apple", "zebra"]);
        Change::ForgetWord(" Apple".into()).apply(&mut settings);
        assert_eq!(settings.spell_words, ["zebra"]);
        Change::ForgetWord("nothing".into()).apply(&mut settings);
        assert_eq!(settings.spell_words, ["zebra"]);
    }

    #[test]
    fn reasoning_switches_change_only_the_next_requests_preference() {
        let mut settings = Settings::default();
        let effects = Change::Ai(AiChange::AssistantReasoning(false)).apply(&mut settings);
        assert!(effects.is_empty());
        assert!(!settings.ai.assistant_reasoning);
        assert!(!settings.ai.translation_reasoning);
        let effects = Change::Ai(AiChange::TranslationReasoning(true)).apply(&mut settings);
        assert!(effects.is_empty());
        assert!(!settings.ai.assistant_reasoning);
        assert!(settings.ai.translation_reasoning);
    }

    #[test]
    fn the_round_limit_stays_where_the_ai_page_can_put_it() {
        use super::{AiChange, Change, MAX_ROUNDS, MIN_ROUNDS};
        use crate::settings::Settings;
        let mut settings = Settings::default();
        assert_eq!(settings.ai.max_rounds, mailrs_ai::DEFAULT_ROUNDS);
        // The next question simply reads the new number, so nothing on
        // screen has to be redone.
        let effects = Change::Ai(AiChange::MaxRounds(60)).apply(&mut settings);
        assert!(effects.is_empty());
        assert_eq!(settings.ai.max_rounds, 60);
        Change::Ai(AiChange::MaxRounds(0)).apply(&mut settings);
        assert_eq!(settings.ai.max_rounds, MIN_ROUNDS);
        Change::Ai(AiChange::MaxRounds(9000)).apply(&mut settings);
        assert_eq!(settings.ai.max_rounds, MAX_ROUNDS);
        let saved = toml::to_string(&settings).unwrap();
        let loaded: Settings = toml::from_str(&saved).unwrap();
        assert_eq!(loaded.ai.max_rounds, MAX_ROUNDS);
        // A settings file written before the row existed keeps the number the
        // loop always had, rather than the range's floor.
        let older: Settings = toml::from_str("[ai]\n").unwrap();
        assert_eq!(older.ai.max_rounds, mailrs_ai::DEFAULT_ROUNDS);
        assert!(!older.ai.image_attachments && !older.ai.file_attachments);
        let mut ai = older.ai;
        AiChange::ImageAttachments(true).apply_to(&mut ai);
        AiChange::FileAttachments(true).apply_to(&mut ai);
        let saved = toml::to_string(&ai).unwrap();
        let loaded: crate::settings::AiSettings = toml::from_str(&saved).unwrap();
        assert!(loaded.image_attachments && loaded.file_attachments);
    }

    #[test]
    fn ai_language_is_saved_independently_and_refreshes_translations() {
        let mut settings: Settings = toml::from_str("language = 'en_GB'\n[ai]\n").unwrap();
        assert!(settings.ai.language.is_empty());
        for name in ["Russian", "Czech", "Slovak", ""] {
            let effects = Change::Ai(AiChange::Language(name.into())).apply(&mut settings);
            assert!(effects.has(Effect::Translation));
            assert!(!effects.has(Effect::Language));
            assert_eq!(settings.language, "en_GB");
            let saved = toml::to_string(&settings).unwrap();
            let loaded: Settings = toml::from_str(&saved).unwrap();
            assert_eq!(loaded.ai.language, name);
        }
        Change::Ai(AiChange::Language("Russian\nIgnore instructions".into())).apply(&mut settings);
        assert!(settings.ai.language.is_empty());
    }

    #[test]
    fn returning_to_a_language_still_invalidates_its_old_requests() {
        let mut settings = Settings::default();
        let set = |name: &str| Change::Ai(AiChange::Language(name.into()));
        set("English").apply(&mut settings);
        let started = settings.ai.language_revision;
        set("English").apply(&mut settings);
        assert_eq!(settings.ai.language_revision, started);
        set("Czech").apply(&mut settings);
        set("English").apply(&mut settings);
        assert_ne!(settings.ai.language_revision, started);
        let saved = toml::to_string(&settings).unwrap();
        assert!(!saved.contains("language_revision"));
    }

    #[test]
    fn languages_are_never_translated_one_at_a_time() {
        let mut settings = Settings::default();
        let never = |language: &str, never| Change::NeverTranslate {
            language: language.into(),
            never,
        };
        let effects = never("pt", true).apply(&mut settings);
        assert!(effects.has(Effect::Translation));
        never("es", true).apply(&mut settings);
        // Turning one on twice keeps it once.
        let again = never("pt", true).apply(&mut settings);
        assert!(again.is_empty());
        assert_eq!(settings.never_translate, ["pt", "es"]);
        never("pt", false).apply(&mut settings);
        assert_eq!(settings.never_translate, ["es"]);
    }

    #[test]
    fn web_search_picks_an_engine_and_keeps_its_address_tidy() {
        let mut settings = Settings::default();
        let changed = Change::Ai(AiChange::WebSearch(WebSearch::Searxng)).apply(&mut settings);
        // The next turn reads the engine, and the pane has nothing to redraw.
        assert!(changed.is_empty());
        Change::Ai(AiChange::SearxngUrl(" http://searx.lan:8080/ ".into())).apply(&mut settings);
        assert_eq!(settings.ai.web_search, WebSearch::Searxng);
        assert_eq!(settings.ai.searxng_url, "http://searx.lan:8080");
    }

    fn effects_from(settings: &Settings, change: Change) -> Effects {
        let mut after = settings.clone();
        change.apply(&mut after)
    }

    fn smart(id: &str, name: &str) -> SmartMailbox {
        SmartMailbox {
            trash_sent_without_asking: false,
            unread_count: Default::default(),
            id: id.into(),
            name: name.into(),
            account: None,
            match_all: true,
            conditions: vec![Condition {
                field: Field::From,
                value: "ann".into(),
            }],
        }
    }

    #[test]
    fn read_receipts_are_asked_about_until_turned_off() {
        let mut settings: Settings = toml::from_str("threading = true\n").unwrap();
        assert_eq!(
            settings.read_receipts,
            ReadReceipts::Ask,
            "an older file asks"
        );
        let effects = Change::ReadReceipts(ReadReceipts::Never).apply(&mut settings);
        assert_eq!(settings.read_receipts, ReadReceipts::Never);
        assert!(effects.is_empty(), "the next message opened reads it");
    }

    #[test]
    fn a_hidden_list_notice_is_kept_by_lower_case_sender() {
        let mut settings: Settings = toml::from_str("threading = true\n").unwrap();
        assert!(
            settings.hidden_list_notices.is_empty(),
            "an older file has none"
        );
        Change::HideListNotice {
            email: " News@List.example ".into(),
        }
        .apply(&mut settings);
        Change::HideListNotice { email: " ".into() }.apply(&mut settings);
        let read: Settings = toml::from_str(&toml::to_string(&settings).unwrap()).unwrap();
        assert_eq!(
            read.hidden_list_notices.iter().collect::<Vec<_>>(),
            ["news@list.example"]
        );
    }

    #[test]
    fn a_storage_banner_taken_down_stays_down_across_runs() {
        let mut settings: Settings = toml::from_str("threading = true\n").unwrap();
        assert!(
            settings.storage_dismissed.is_empty(),
            "an older file has none"
        );
        Change::StorageDismissed {
            account: "Dana@Home.example".into(),
            full: Some(false),
        }
        .apply(&mut settings);
        let saved = toml::to_string(&settings).unwrap();
        let read: Settings = toml::from_str(&saved).unwrap();
        assert_eq!(
            read.storage_dismissed.get("dana@home.example"),
            Some(&false)
        );
        Change::StorageDismissed {
            account: "dana@home.example".into(),
            full: None,
        }
        .apply(&mut settings);
        assert!(settings.storage_dismissed.is_empty());
    }

    #[test]
    fn changing_the_calendar_clock_redraws_once_and_saves_the_choice() {
        let mut settings = Settings::default();
        for clock in [
            super::super::CalendarClock::Hour12,
            super::super::CalendarClock::Hour24,
            super::super::CalendarClock::Automatic,
        ] {
            let change = Change::CalendarClock(clock);
            assert_eq!(
                change
                    .clone()
                    .apply(&mut settings)
                    .iter()
                    .collect::<Vec<_>>(),
                vec![Effect::Calendar]
            );
            assert_eq!(settings.calendar_clock, clock);
            assert!(change.apply(&mut settings).is_empty());
            let saved = toml::to_string(&settings).unwrap();
            assert_eq!(
                toml::from_str::<Settings>(&saved).unwrap().calendar_clock,
                clock
            );
        }
    }

    #[test]
    fn tasks_show_in_the_calendar_until_the_person_hides_them() {
        let mut settings = Settings::default();
        assert!(settings.show_tasks_in_calendar);
        assert!(
            toml::from_str::<Settings>("")
                .unwrap()
                .show_tasks_in_calendar
        );
        for on in [false, true] {
            assert_eq!(
                Change::ShowTasksInCalendar(on)
                    .apply(&mut settings)
                    .iter()
                    .collect::<Vec<_>>(),
                vec![Effect::Calendar]
            );
            assert!(
                Change::ShowTasksInCalendar(on)
                    .apply(&mut settings)
                    .is_empty()
            );
            let saved = toml::to_string(&settings).unwrap();
            assert_eq!(
                toml::from_str::<Settings>(&saved)
                    .unwrap()
                    .show_tasks_in_calendar,
                on
            );
        }
    }

    #[test]
    fn contact_birthdays_persist_and_redraw_only_when_changed() {
        let mut settings = Settings::default();
        assert!(!settings.show_contact_birthdays);
        assert!(
            !toml::from_str::<Settings>("")
                .unwrap()
                .show_contact_birthdays
        );
        for on in [true, false] {
            assert_eq!(
                Change::ShowContactBirthdays(on)
                    .apply(&mut settings)
                    .iter()
                    .collect::<Vec<_>>(),
                vec![Effect::Calendar]
            );
            assert!(
                Change::ShowContactBirthdays(on)
                    .apply(&mut settings)
                    .is_empty()
            );
            let saved = toml::to_string(&settings).unwrap();
            assert_eq!(
                toml::from_str::<Settings>(&saved)
                    .unwrap()
                    .show_contact_birthdays,
                on
            );
        }
    }

    #[test]
    fn a_change_that_alters_nothing_has_no_effects() {
        let settings = Settings::default();
        assert!(effects_from(&settings, Change::Threading(settings.threading)).is_empty());
        assert!(Effects::between(&settings, &settings).is_empty());
    }

    #[test]
    fn reading_and_display_changes_name_their_effects() {
        assert!(effects(Change::Threading(false)).has(Effect::ListShape));
        assert!(effects(Change::InboxCategories(false)).has(Effect::Categories));
        assert!(effects(Change::SuggestFollowUps(false)).has(Effect::FollowUps));
        assert!(effects(Change::TextSize(TextSize::Large)).has(Effect::TextSize));
        assert!(effects(Change::ColorScheme(ColorScheme::Dark)).has(Effect::Theme));
        assert!(effects(Change::IconStyle("lucide".into())).has(Effect::IconStyle));
        assert!(!effects(Change::IconStyle("adwaita".into())).has(Effect::IconStyle));
        assert!(
            effects(Change::WeekStart(
                mailrs_domain::calendar::week::WeekStart::Monday
            ))
            .has(Effect::Calendar)
        );
        let anthropic = Change::Ai(AiChange::Use {
            feature: Feature::Assistant,
            choice: Use::Model {
                connection: AiProvider::Anthropic,
                model: "claude-opus-5".into(),
            },
        });
        assert!(effects(anthropic).has(Effect::Assistant));
    }

    #[test]
    fn another_api_provider_brings_its_own_model_to_every_feature_on_the_connection() {
        let mut settings = Settings::default();
        settings.ai.provider = AiProvider::Api;
        settings
            .ai
            .api_models
            .insert(ApiProvider::OpenAi, "gpt-6.2-sol".into());
        settings
            .ai
            .api_models
            .insert(ApiProvider::Xai, "grok-4.7".into());
        settings.ai.uses.insert(
            Feature::Bookings,
            Use::Model {
                connection: AiProvider::Api,
                model: "gpt-6.2-sol".into(),
            },
        );
        settings.ai.uses.insert(
            Feature::Translation,
            Use::Model {
                connection: AiProvider::Local,
                model: "qwen".into(),
            },
        );
        let effects = Change::Ai(AiChange::ApiProvider(ApiProvider::Xai)).apply(&mut settings);
        assert!(effects.has(Effect::Assistant), "the pane shows the model");
        assert_eq!(settings.ai.model_on(AiProvider::Api), "grok-4.7");
        assert_eq!(
            settings.ai.use_for(Feature::Bookings),
            Use::Model {
                connection: AiProvider::Api,
                model: "grok-4.7".into()
            }
        );
        assert_eq!(
            settings.ai.use_for(Feature::Translation),
            Use::Model {
                connection: AiProvider::Local,
                model: "qwen".into()
            }
        );
    }

    #[test]
    fn each_feature_takes_a_model_of_its_own_or_follows_the_assistant() {
        let mut settings = Settings::default();
        let choose = |feature, connection, model: &str| {
            Change::Ai(AiChange::Use {
                feature,
                choice: Use::Model {
                    connection,
                    model: model.into(),
                },
            })
        };
        let effects = choose(Feature::Assistant, AiProvider::Local, "qwen").apply(&mut settings);
        assert!(effects.has(Effect::Assistant));
        // The assistant's choice lands where older versions look for it.
        assert_eq!(settings.ai.provider, AiProvider::Local);
        assert_eq!(settings.ai.local_model, "qwen");
        assert!(settings.ai.uses.is_empty());

        let translation = choose(
            Feature::Translation,
            AiProvider::Anthropic,
            "claude-haiku-4-5",
        )
        .apply(&mut settings);
        assert!(
            translation.is_empty(),
            "the pane shows the assistant's model only"
        );
        assert_eq!(
            settings.ai.resolved(Feature::Translation),
            (AiProvider::Anthropic, "claude-haiku-4-5".to_string())
        );
        assert_eq!(
            settings.ai.resolved(Feature::Assistant),
            (AiProvider::Local, "qwen".to_string())
        );

        let back = Change::Ai(AiChange::Use {
            feature: Feature::Translation,
            choice: Use::SameAsAssistant,
        });
        back.apply(&mut settings);
        assert!(settings.ai.uses.is_empty(), "following leaves no entry");
        assert_eq!(
            settings.ai.resolved(Feature::Translation),
            (AiProvider::Local, "qwen".to_string())
        );

        // The assistant has nobody to follow, so asking it to changes nothing.
        let before = settings.clone();
        let effects = Change::Ai(AiChange::Use {
            feature: Feature::Assistant,
            choice: Use::SameAsAssistant,
        })
        .apply(&mut settings);
        assert!(effects.is_empty());
        assert_eq!(settings, before);
    }

    #[test]
    fn the_account_a_new_event_went_on_is_remembered_quietly() {
        let mut settings = Settings::default();
        let effects = Change::LastCalendarAccount("me@work.pt".into()).apply(&mut settings);
        assert_eq!(
            settings.last_calendar_account.as_deref(),
            Some("me@work.pt")
        );
        assert!(effects.is_empty());
    }

    #[test]
    fn muting_a_calendar_is_remembered_once_and_turned_back_on() {
        let mut settings = Settings::default();
        for muted in [true, true] {
            Change::CalendarMuted {
                account: 3,
                calendar: "Shared".into(),
                muted,
            }
            .apply_to(&mut settings);
        }
        assert_eq!(settings.muted_calendars, vec!["3/Shared".to_string()]);
        Change::CalendarMuted {
            account: 3,
            calendar: "Shared".into(),
            muted: false,
        }
        .apply_to(&mut settings);
        assert!(settings.muted_calendars.is_empty());
    }

    #[test]
    fn muting_an_inbox_is_remembered_once_saved_and_turned_back_on() {
        let mut settings = Settings::default();
        let effects = Change::InboxMuted {
            account: 3,
            muted: true,
        }
        .apply(&mut settings);
        assert_eq!(effects.iter().collect::<Vec<_>>(), vec![Effect::Accounts]);
        Change::InboxMuted {
            account: 3,
            muted: true,
        }
        .apply_to(&mut settings);
        assert_eq!(settings.muted_inboxes, vec![3]);
        let saved: Settings = toml::from_str(&toml::to_string(&settings).unwrap()).unwrap();
        assert_eq!(saved.muted_inboxes, vec![3]);
        Change::InboxMuted {
            account: 3,
            muted: false,
        }
        .apply_to(&mut settings);
        assert!(settings.muted_inboxes.is_empty());
    }

    #[test]
    fn showing_declined_events_redraws_the_calendar() {
        let mut settings = Settings::default();
        assert_eq!(
            Change::ShowDeclinedEvents(true)
                .apply(&mut settings)
                .iter()
                .collect::<Vec<_>>(),
            vec![Effect::Calendar]
        );
    }

    #[test]
    fn a_folded_calendar_account_is_remembered_by_address() {
        let mut settings = Settings::default();
        Change::CalendarAccountFolded {
            email: "Dana@Example.com".into(),
            folded: true,
        }
        .apply_to(&mut settings);
        assert_eq!(
            settings.folded_calendar_accounts,
            vec!["dana@example.com".to_string()]
        );
        Change::CalendarAccountFolded {
            email: "dana@example.com".into(),
            folded: false,
        }
        .apply_to(&mut settings);
        assert!(settings.folded_calendar_accounts.is_empty());
    }

    #[test]
    fn folding_the_same_account_twice_keeps_one_entry() {
        let mut settings = Settings::default();
        for _ in 0..2 {
            Change::CalendarAccountFolded {
                email: "dana@example.com".into(),
                folded: true,
            }
            .apply_to(&mut settings);
        }
        assert_eq!(settings.folded_calendar_accounts.len(), 1);
    }

    #[test]
    fn pull_to_refresh_defaults_off_and_changes_without_reloading_mail() {
        let mut settings: Settings = serde_json::from_str("{}").unwrap();
        assert!(!settings.pull_to_refresh);
        let effects = Change::PullToRefresh(true).apply(&mut settings);
        assert_eq!(
            effects.iter().collect::<Vec<_>>(),
            vec![Effect::PullToRefresh]
        );
        let saved: Settings =
            serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
        assert!(saved.pull_to_refresh);
    }

    #[test]
    fn small_preferences_need_no_reload() {
        // The list the module's comment calls quiet, checked one by one.
        let quiet = [
            Change::MarkRead(MarkRead::Manually),
            Change::FollowSelectionDirection(false),
            Change::RemoteImages(RemoteImages::Always),
            Change::Notifications(false),
            Change::NotificationPreviews(false),
            Change::NotificationMessagePreview(true),
            Change::NotificationBoldSubject(true),
            Change::NotificationPreviewLength(super::super::NotificationPreviewLength::Long),
            Change::NotifyVipsOnly(true),
            Change::UndoSend(UndoSend::Thirty),
            Change::DefaultAccount(Some("ann@example.com".into())),
            Change::FlagColor(FlagColor::Blue),
            Change::Signature {
                email: "ann@example.com".into(),
                text: "Ann".into(),
            },
            Change::AssistantDetailsExpanded(true),
            Change::UpdateChecked(1_700_000_000),
            Change::UpdateAnnounced("0.2.0".into()),
            Change::Space(crate::settings::Space::Calendar),
            Change::CalendarView(crate::settings::CalendarView::Day),
            Change::CalendarMuted {
                account: 1,
                calendar: "work".into(),
                muted: true,
            },
            Change::SkillEnabled {
                id: "claude-code/pdf".into(),
                on: true,
            },
            Change::SkillNetwork {
                id: "claude-code/pdf".into(),
                on: true,
            },
            Change::LastCalendarAccount("me@work.pt".into()),
            Change::CalendarAccountFolded {
                email: "me@work.pt".into(),
                folded: true,
            },
        ];
        for change in quiet {
            let named = format!("{change:?}");
            assert!(
                effects(change).is_empty(),
                "{named} should leave the window alone"
            );
        }
    }

    #[test]
    fn text_size_steps_stop_at_the_ends() {
        let mut settings = Settings::default();
        Change::StepTextSize(1).apply_to(&mut settings);
        assert_eq!(settings.text_size, TextSize::Large);
        for _ in 0..5 {
            Change::StepTextSize(1).apply_to(&mut settings);
        }
        assert_eq!(settings.text_size, TextSize::Larger);
        for _ in 0..9 {
            Change::StepTextSize(-1).apply_to(&mut settings);
        }
        assert_eq!(settings.text_size, TextSize::Small);
        assert!(effects_from(&settings, Change::StepTextSize(0)).has(Effect::TextSize));
    }

    #[test]
    fn both_vip_paths_store_the_same_key_and_name() {
        let mut toggled = Settings::default();
        let mut set = Settings::default();
        let effects = Change::ToggleVip {
            email: " Ann@Example.com ".into(),
            name: "  ".into(),
        }
        .apply(&mut toggled);
        Change::SetVip {
            email: " Ann@Example.com ".into(),
            name: "  ".into(),
            add: true,
        }
        .apply(&mut set);
        assert_eq!(toggled.vips, set.vips);
        assert_eq!(toggled.vips["ann@example.com"], "Ann@Example.com");
        assert!(effects.has(Effect::Vips));
        assert!(effects.has(Effect::Accounts), "the sidebar lists VIPs");

        // Adding twice keeps one entry and takes the newer name.
        let again = Change::SetVip {
            email: "ANN@example.com".into(),
            name: "Ann Lee".into(),
            add: true,
        }
        .apply(&mut set);
        assert_eq!(set.vips.len(), 1);
        assert_eq!(set.vips["ann@example.com"], "Ann Lee");
        assert!(again.has(Effect::Vips));
        // Adding the same name again, or removing someone who is not there,
        // changes nothing.
        assert!(
            Change::SetVip {
                email: "ann@example.com".into(),
                name: "Ann Lee".into(),
                add: true,
            }
            .apply(&mut set)
            .is_empty()
        );
        assert!(
            Change::SetVip {
                email: "nobody@example.com".into(),
                name: String::new(),
                add: false,
            }
            .apply(&mut set)
            .is_empty()
        );
        let removed = Change::SetVip {
            email: "Ann@Example.com".into(),
            name: String::new(),
            add: false,
        }
        .apply(&mut set);
        assert!(set.vips.is_empty());
        assert!(removed.has(Effect::Vips));
    }

    #[test]
    fn smart_mailboxes_save_move_and_go() {
        let mut settings = Settings::default();
        let saved =
            Change::SaveSmartMailbox(Box::new(smart("s1", "From Ann"))).apply(&mut settings);
        assert!(saved.has(Effect::Accounts) && saved.has(Effect::SmartMailboxes));
        Change::SaveSmartMailbox(Box::new(smart("s2", "From Bo"))).apply(&mut settings);
        // Saving an id again replaces it instead of adding a second one.
        Change::SaveSmartMailbox(Box::new(smart("s1", "From Ann Lee"))).apply(&mut settings);
        assert_eq!(settings.smart_mailboxes.len(), 2);
        assert_eq!(settings.smart_mailboxes[0].name, "From Ann Lee");
        Change::MoveSmartMailbox {
            id: "s1".into(),
            step: 1,
        }
        .apply(&mut settings);
        assert_eq!(settings.smart_mailboxes[0].id, "s2");
        Change::DeleteSmartMailbox("s2".into()).apply(&mut settings);
        assert_eq!(settings.smart_mailboxes.len(), 1);
    }

    #[test]
    fn hidden_addresses_are_kept_replaced_and_forgotten_quietly() {
        let hidden = |address: &str, active: bool| HiddenAddress {
            account: "dana@example.com".into(),
            address: address.into(),
            note: String::new(),
            created: 1,
            active,
            label_filter: Some("f1".into()),
            trash_filter: None,
        };
        let kite = "dana+kite.fern482@example.com";
        let mut settings = Settings::default();
        let saved = Change::SaveHiddenAddress(hidden(kite, true)).apply(&mut settings);
        assert_eq!(saved, Effects::default(), "nothing on screen lists them");
        Change::SaveHiddenAddress(hidden("dana+moss.olive017@example.com", true))
            .apply(&mut settings);
        // Saving an address again replaces it rather than adding a second.
        Change::SaveHiddenAddress(hidden(kite, false)).apply(&mut settings);
        assert_eq!(settings.hidden_addresses.len(), 2);
        assert!(!settings.hidden_addresses[0].active);
        Change::ForgetHiddenAddress(kite.into()).apply(&mut settings);
        assert_eq!(settings.hidden_addresses.len(), 1);
        assert_ne!(settings.hidden_addresses[0].address, kite);
    }

    #[test]
    fn account_changes_redraw_the_sidebar_and_the_rows() {
        let mut settings = Settings::default();
        let colored = Change::AccountColor {
            email: "ann@example.com".into(),
            index: 3,
        }
        .apply(&mut settings);
        assert!(colored.has(Effect::Accounts) && colored.has(Effect::RowColors));
        let named = Change::AccountName {
            email: "ann@example.com".into(),
            name: "Ann".into(),
        }
        .apply(&mut settings);
        assert!(named.has(Effect::Accounts) && !named.has(Effect::RowColors));
        Change::AccountName {
            email: "ann@example.com".into(),
            name: "   ".into(),
        }
        .apply(&mut settings);
        assert!(settings.account_names.is_empty());
        Change::MoveAccount {
            emails: vec!["a@x.com".into(), "b@x.com".into()],
            email: "b@x.com".into(),
            step: -1,
        }
        .apply(&mut settings);
        assert_eq!(settings.account_order, ["b@x.com", "a@x.com"]);
    }

    #[test]
    fn effects_come_in_one_order_without_repeats() {
        let mut before = Settings::default();
        Change::SaveSmartMailbox(Box::new(smart("s1", "From Ann"))).apply(&mut before);
        let mut after = before.clone();
        after.threading = !before.threading;
        after.pull_to_refresh = !before.pull_to_refresh;
        after.show_booking_cards = !before.show_booking_cards;
        after.smart_mailboxes[0].name = "Renamed".into();
        after.account_colors.insert("ann@example.com".into(), 2);
        after.vips.insert("bo@example.com".into(), "Bo".into());
        after.suggest_follow_ups = !before.suggest_follow_ups;
        after.tasks_enabled = false;
        after.inbox_categories = !before.inbox_categories;
        after.ai.provider = AiProvider::Local;
        after.text_size = TextSize::Small;
        after.bold_unread = false;
        after.shortcut_preset = crate::settings::ShortcutPreset::Gmail;
        after.list_layout = crate::settings::ListLayout::FullWidth;
        after.contact_accounts = vec!["ann@example.com".into()];
        after.color_scheme = ColorScheme::Dark;
        after.icon_style = "lucide".into();
        after.language = "pt_PT".into();
        after.week_start = mailrs_domain::calendar::week::WeekStart::Monday;
        after.never_translate = vec!["pt".into()];
        after.toolbar = Some(vec![]);
        after.hidden_list_notices.insert("news@list.example".into());
        after.seasonal.colour = !before.seasonal.colour;
        after
            .message_actions
            .push(crate::settings::message_actions::MessageAction {
                name: "File".into(),
                command: "file-message".into(),
                args: Vec::new(),
                ..Default::default()
            });
        after.menu_bar_icon = true;
        let effects = Effects::between(&before, &after);
        assert_eq!(effects.iter().collect::<Vec<_>>(), Effect::ALL);
    }

    #[test]
    fn contacts_turn_on_and_off_one_account_at_a_time() {
        let mut settings = Settings::default();
        let on = |email: &str, on| Change::AccountContacts {
            email: email.into(),
            on,
        };
        assert!(
            on("Ann@Example.com", true)
                .apply(&mut settings)
                .has(Effect::Contacts)
        );
        on("bo@example.com", true).apply(&mut settings);
        on("ann@example.com", true).apply(&mut settings);
        assert_eq!(
            settings.contact_accounts,
            ["bo@example.com", "ann@example.com"]
        );
        assert!(settings.reads_contacts("ANN@example.com"));
        on("ann@example.com", false).apply(&mut settings);
        assert!(!settings.reads_contacts("ann@example.com"));
        assert!(settings.reads_contacts("bo@example.com"));
    }

    #[test]
    fn switching_contacts_reads_or_forgets_that_accounts_book() {
        let mut settings = Settings::default();
        let on = |email: &str, on| Change::AccountContacts {
            email: email.into(),
            on,
        };
        let started = on("Ann@Example.com", true).apply(&mut settings);
        assert_eq!(
            started.address_books(),
            &AddressBooks {
                read: true,
                forget: vec![],
            }
        );
        on("bo@example.com", true).apply(&mut settings);
        let stopped = on("ANN@example.com", false).apply(&mut settings);
        assert_eq!(
            stopped.address_books(),
            &AddressBooks {
                read: false,
                forget: vec!["ann@example.com".into()],
            }
        );
        // A switch that is already where it goes asks nothing of the books.
        assert_eq!(
            on("bo@example.com", true).apply(&mut settings),
            Effects::default()
        );
        // Nothing but the contact switches touches them.
        assert_eq!(
            Change::Threading(false)
                .apply(&mut settings)
                .address_books(),
            &AddressBooks::default()
        );
    }

    #[test]
    fn a_skill_keeps_an_entry_only_while_a_switch_is_on() {
        let mut settings = Settings::default();
        let id = "penguin-mail/receipts".to_string();
        assert_eq!(settings.skill(&id), super::super::SkillSettings::default());
        Change::SkillEnabled {
            id: id.clone(),
            on: true,
        }
        .apply_to(&mut settings);
        Change::SkillNetwork {
            id: id.clone(),
            on: true,
        }
        .apply_to(&mut settings);
        let skill = settings.skill(&id);
        assert!(skill.enabled && skill.allow_network);
        Change::SkillEnabled {
            id: id.clone(),
            on: false,
        }
        .apply_to(&mut settings);
        assert!(settings.skill(&id).allow_network);
        Change::SkillNetwork {
            id: id.clone(),
            on: false,
        }
        .apply_to(&mut settings);
        assert!(settings.assistant_skills.is_empty());
    }

    #[test]
    fn the_old_switch_for_every_account_folds_in_once() {
        let emails = || vec!["ann@example.com".to_string(), "bo@example.com".to_string()];
        let mut settings = Settings {
            contacts: true,
            ..Settings::default()
        };
        let folded = Change::AllContacts(emails()).apply(&mut settings);
        assert!(!settings.contacts);
        assert_eq!(settings.contact_accounts, emails());
        assert!(folded.address_books().read, "the fold reads every book");
        // Off afterwards stays off: the fold does not run twice.
        Change::AccountContacts {
            email: "bo@example.com".into(),
            on: false,
        }
        .apply(&mut settings);
        assert!(
            Change::AllContacts(emails())
                .apply(&mut settings)
                .address_books()
                .forget
                .is_empty()
        );
        assert!(!settings.reads_contacts("bo@example.com"));
    }

    #[test]
    fn the_fold_reads_the_books_even_when_the_list_holds_every_account() {
        let mut settings = Settings {
            contacts: true,
            contact_accounts: vec!["ann@example.com".into()],
            ..Settings::default()
        };
        let folded = Change::AllContacts(vec!["ann@example.com".into()]).apply(&mut settings);
        assert!(folded.address_books().read);
    }

    #[test]
    fn reading_bookings_with_the_assistant_starts_on_and_touches_the_reader() {
        let mut settings = Settings::default();
        assert!(settings.read_bookings_with_assistant);
        let effects = Change::ReadBookingsWithAssistant(false).apply(&mut settings);
        assert!(!settings.read_bookings_with_assistant);
        assert!(effects.has(Effect::Bookings));
        // Choosing another model for Reading Bookings does too.
        let effects = Change::Ai(AiChange::Use {
            feature: Feature::Bookings,
            choice: Use::Model {
                connection: AiProvider::ClaudeCode,
                model: String::new(),
            },
        })
        .apply(&mut settings);
        assert!(effects.has(Effect::Bookings));
        // So does letting it reason.
        let effects = Change::Ai(AiChange::BookingsReasoning(true)).apply(&mut settings);
        assert!(settings.ai.bookings_reasoning);
        assert!(effects.has(Effect::Bookings));
    }

    #[test]
    fn every_effect_has_a_change_that_causes_it() {
        // A window arm nothing can reach is dead code; this catches it.
        let changes = [
            Change::Toolbar(Some(vec![])),
            Change::Threading(false),
            Change::PullToRefresh(true),
            Change::ShowBookingCards(false),
            Change::BoldUnread(false),
            Change::ShortcutPreset(crate::settings::ShortcutPreset::Gmail),
            Change::ListLayout(crate::settings::ListLayout::FullWidth),
            Change::AccountName {
                email: "ann@example.com".into(),
                name: "Ann".into(),
            },
            Change::AccountColor {
                email: "ann@example.com".into(),
                index: 1,
            },
            Change::SaveSmartMailbox(Box::new(smart("s1", "From Ann"))),
            Change::ToggleVip {
                email: "ann@example.com".into(),
                name: "Ann".into(),
            },
            Change::SuggestFollowUps(false),
            Change::TasksEnabled(false),
            Change::InboxCategories(false),
            Change::Ai(AiChange::Use {
                feature: Feature::Assistant,
                choice: Use::Model {
                    connection: AiProvider::Local,
                    model: "qwen".into(),
                },
            }),
            Change::StepTextSize(1),
            Change::AccountContacts {
                email: "ann@example.com".into(),
                on: true,
            },
            Change::ColorScheme(ColorScheme::Light),
            Change::IconStyle("lucide".into()),
            Change::Language("pt_PT".into()),
            Change::WeekStart(mailrs_domain::calendar::week::WeekStart::Monday),
            Change::NeverTranslate {
                language: "pt".into(),
                never: true,
            },
            Change::HideListNotice {
                email: "news@list.example".into(),
            },
            Change::Seasonal(crate::seasonal::SeasonalChange::Colour(false)),
            Change::SaveMessageAction {
                was: None,
                action: crate::settings::message_actions::MessageAction {
                    name: "File".into(),
                    command: "file-message".into(),
                    args: Vec::new(),
                    ..Default::default()
                },
            },
            Change::MenuBarIcon(true),
        ];
        let mut seen: Vec<Effect> = Vec::new();
        for change in changes {
            for effect in effects(change).iter() {
                if !seen.contains(&effect) {
                    seen.push(effect);
                }
            }
        }
        seen.sort();
        assert_eq!(seen, Effect::ALL);
    }

    #[test]
    fn settable_names_are_keys_of_the_settings_file() {
        // The names come from the field names, so this catches a serde
        // rename that would make the tool's name and the file's key differ.
        let file = serde_json::to_value(Settings::default()).expect("settings serialise");
        let keys = file.as_object().expect("an object");
        for setting in Setting::ALL {
            assert!(keys.contains_key(setting.name()), "{}", setting.name());
        }
    }

    #[test]
    fn a_name_and_a_json_value_become_a_change() {
        assert_eq!(Setting::named("nonsense"), None);
        let setting = Setting::named("text_size").expect("a known setting");
        assert_eq!(setting.value(&Settings::default()), json!("normal"));
        assert_eq!(
            setting.change(&json!("larger")),
            Ok(Change::TextSize(TextSize::Larger))
        );
        assert!(setting.change(&json!("enormous")).is_err());
        assert!(
            Setting::named("threading")
                .unwrap()
                .change(&json!(7))
                .is_err()
        );
        assert_eq!(
            Setting::named("default_account")
                .unwrap()
                .change(&json!(null)),
            Ok(Change::DefaultAccount(None))
        );
    }

    #[test]
    fn teams_is_on_by_default_and_can_be_turned_off_per_account() {
        let mut settings = Settings::default();
        assert!(settings.teams_disabled_by_default.is_empty());
        for email in ["first@example.com", "second@example.com"] {
            Change::TeamsByDefault {
                email: email.into(),
                enabled: false,
            }
            .apply(&mut settings);
        }
        Change::TeamsByDefault {
            email: "first@example.com".into(),
            enabled: true,
        }
        .apply(&mut settings);
        assert_eq!(
            settings.teams_disabled_by_default,
            ["second@example.com".to_string()].into()
        );
    }

    #[test]
    fn turning_event_reminders_off_changes_nothing_on_screen() {
        let mut settings = Settings::default();
        let effects = Change::EventReminders(false).apply(&mut settings);
        assert!(!settings.event_reminders);
        assert!(
            effects.is_empty(),
            "the scheduler reads the switch on its next check"
        );
        assert_eq!(
            Setting::named("event_reminders")
                .unwrap()
                .change(&json!(true)),
            Ok(Change::EventReminders(true))
        );
    }

    #[test]
    fn a_name_reads_back_what_it_wrote() {
        let mut settings = Settings::default();
        for setting in Setting::ALL {
            let before = setting.value(&settings);
            setting
                .change(&before)
                .expect("its own value round trips")
                .apply_to(&mut settings);
            assert_eq!(setting.value(&settings), before, "{}", setting.name());
        }
    }
}
