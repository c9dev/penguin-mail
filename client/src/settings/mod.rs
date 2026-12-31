//! App preferences, kept in `~/.config/penguin-mail/settings.toml`. Sync options
//! stay in `config.toml`, which the command-line tool reads too.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use mailrs_ai::{ApiProvider, CliTool};
use mailrs_domain::calendar::week::WeekStart;
use mailrs_domain::translate::{fill_plural, gettext, pgettext};
use mailrs_domain::{AccountId, Category};
use serde::{Deserialize, Serialize};

mod accounts;
pub mod carry;
mod change;
mod file;
pub mod mcp;
pub mod message_actions;
mod sidebar;
mod signatures;

pub use accounts::{AccountChoice, AccountDefaults, AccountUse, accounts_for, preferred_calendar};
pub use change::{AddressBooks, AiChange, Change, Effect, Effects, Setting};
pub use file::{Opened, Saver};
pub(crate) use file::write_private;
pub use sidebar::reorder_siblings;
pub use sidebar::{FavoriteMailbox, SidebarLayout};
pub use signatures::SignatureMode;

/// Which colour theme Penguin Mail wears in light and in dark, by id. An id
/// that no theme answers to (a deleted file) shows the default.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Themes {
    pub light: String,
    pub dark: String,
    /// The theme's accent in place of the desktop's and the season's.
    pub accent: bool,
}

impl Default for Themes {
    fn default() -> Self {
        Themes {
            light: "adwaita".into(),
            dark: "adwaita-dark".into(),
            accent: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Group replies into conversations instead of listing each message.
    pub threading: bool,
    pub pull_to_refresh: bool,
    /// Whether booking and account cards show in messages and marks in the
    /// list, and arriving mail is read for them.
    pub show_booking_cards: bool,
    /// Whether the assistant reads mail that looks like a booking and has
    /// no markup, once it has a model.
    pub read_bookings_with_assistant: bool,
    /// Whether a sign-in alert and a code that has stopped working are
    /// archived as they are read.
    pub file_away_alerts: bool,
    pub mark_read: MarkRead,
    pub follow_selection_direction: bool,
    pub remote_images: RemoteImages,
    pub text_size: TextSize,
    pub preview_lines: PreviewLines,
    /// Which set of single-letter keys the main window answers.
    pub shortcut_preset: ShortcutPreset,
    /// The keys the person changed, and only those.
    pub shortcuts: Vec<ShortcutOverride>,
    /// One line per message, as Gmail draws it, or the two-line rows.
    pub list_density: ListDensity,
    /// Whether the list sits beside the open conversation or takes the
    /// whole window until a conversation opens.
    pub list_layout: ListLayout,
    pub bold_unread: bool,
    pub bold_senders: bool,
    pub show_avatars: bool,
    /// Look up a sender's logo, once per sender domain, for mail that
    /// passed the sender checks.
    pub show_logos: bool,
    /// Mark a message that arrived encrypted or signed in the message list.
    pub show_protection: bool,
    /// Open a clicked web link without the tracking parameters senders add.
    pub remove_trackers: bool,
    /// None keeps the default toolbar; an empty list hides all optional buttons.
    pub toolbar: Option<Vec<crate::toolbar::Slot>>,
    /// Visible sidebar rows and favorites.
    pub sidebar: SidebarLayout,
    /// Draw messages on the CPU rather than through the GPU, for a
    /// computer whose graphics driver leaves them blank. Read once at
    /// startup, before the web engine starts.
    pub software_rendering: bool,
    pub color_scheme: ColorScheme,
    /// The colour themes for light and dark, and whether they set the accent.
    pub themes: Themes,
    /// The icon style's id: `adwaita`, `system` or a bundled set's, such as
    /// `lucide`. An id the app does not know draws as Adwaita.
    pub icon_style: String,
    /// The locale the interface speaks, such as `pt_PT`. Empty follows the
    /// desktop. Read once at startup, since GTK reads its own locale then
    /// and never again.
    pub language: String,
    pub notifications: bool,
    /// Show sender and subject in notifications, not just a count.
    pub notification_previews: bool,
    /// Include a short extract below the subject in mail notifications.
    pub notification_message_preview: bool,
    pub notification_bold_subject: bool,
    pub notification_preview_length: NotificationPreviewLength,
    /// What the top bar's tray icon shows, if the desktop has one.
    pub top_bar_icon: TopBarIcon,
    /// Whether the Mac app shows its icon in the menu bar.
    pub menu_bar_icon: bool,
    /// Holiday dress for the sidebar's penguin, the empty panes and the icon.
    pub seasonal: crate::seasonal::Seasonal,
    /// The general default account; each task can follow it or keep its context.
    pub default_account: Option<String>,
    /// Per-task choices, preserving context unless the person overrides it.
    pub account_defaults: AccountDefaults,
    /// Account addresses that leave Teams off for new invitations by default.
    pub teams_disabled_by_default: BTreeSet<String>,
    /// Markdown signature per account address.
    pub signatures: BTreeMap<String, String>,
    /// Whether a sender uses the account signature, its own, or none.
    pub signature_modes: BTreeMap<String, SignatureMode>,
    /// How long Undo stays available after Send.
    pub undo_send: UndoSend,
    /// The colour a new flag gets: the last one chosen.
    pub flag_color: mailrs_domain::FlagColor,
    /// Very important people: lower-case address to display name.
    pub vips: BTreeMap<String, String>,
    /// Notify only about mail from VIPs.
    pub notify_vips_only: bool,
    /// The buttons a new-mail notification carries, in the order it shows
    /// them. Empty leaves a notification with nothing but its body to click.
    pub notification_buttons: Vec<crate::notify::Button>,
    /// Put up a notification before calendar events, at the times each
    /// event or its calendar sets.
    pub event_reminders: bool,
    /// Languages, by code such as `pt`, whose messages get no translation
    /// card: the person reads them as they are.
    pub never_translate: Vec<String>,
    pub smart_mailboxes: Vec<mailrs_domain::SmartMailbox>,
    /// Account addresses in sidebar order; accounts not listed follow.
    pub account_order: Vec<String>,
    /// A colour from the palette per account address.
    pub account_colors: BTreeMap<String, usize>,
    /// A name shown instead of the address in the sidebar.
    pub account_names: BTreeMap<String, String>,
    /// MCP servers whose tools the assistant may use, in the order the AI
    /// page lists them.
    pub mcp_servers: Vec<mcp::McpServer>,
    /// Programs a message can be handed to from its menu, in the order the
    /// menu lists them.
    pub message_actions: Vec<message_actions::MessageAction>,
    /// Lets outside AI tools (Claude Desktop, Claude Code) read and change
    /// mail, calendar and contacts through a socket only this user can
    /// reach, with no question asked per action. Off until switched on.
    pub mcp_server: bool,
    pub ai: AiSettings,
    /// Open the assistant's thinking and tool rows as they appear, rather
    /// than folded to one line each.
    pub assistant_details_expanded: bool,
    /// Tools from outside sources the person answered Always Allow for, as
    /// `source/tool`, such as `mcp:github/github__list_issues`. A skill's
    /// command is kept whole, as `shell:skill/command`.
    #[serde(deserialize_with = "allowed_tools")]
    pub assistant_allowed_tools: Vec<String>,
    /// What the person turned on for each skill, keyed by skill id such as
    /// `claude-code/pdf`. A skill with no entry is off.
    pub assistant_skills: BTreeMap<String, SkillSettings>,
    /// Plus addresses made with Hide My Email, oldest first.
    pub hidden_addresses: Vec<mailrs_sync::hidden::HiddenAddress>,
    /// Split inboxes into Primary, Updates, Promotions, and Social, from
    /// Gmail's category labels.
    pub inbox_categories: bool,
    /// The category the window opens on. All shows the whole inbox, which
    /// is what a mail client does when nobody has asked it to hide
    /// anything.
    pub default_category: Category,
    /// Show Follow Up for sent mail nobody has answered.
    pub suggest_follow_ups: bool,
    /// Dictionary languages per account address, such as `["en_US",
    /// "pt_PT"]`. Empty follows the desktop's locale.
    pub spell_languages: BTreeMap<String, Vec<String>>,
    /// Words Add to Dictionary kept, lower case.
    pub spell_words: Vec<String>,
    /// The send-as address each account last sent from, so the composer
    /// opens where the writer left it.
    pub last_sender: BTreeMap<String, String>,
    /// The storage banners the person took down, by the account's address:
    /// whether the account was full then. One stays down until the
    /// account's level changes.
    pub storage_dismissed: BTreeMap<String, bool>,
    /// Senders whose "This message is from a mailing list" band the person
    /// hid, as lower-case addresses. Unsubscribe stays in the sender menu.
    pub hidden_list_notices: BTreeSet<String>,
    /// Send-as addresses keyed by the account's own address. Gmail refreshes
    /// its list in the background; SMTP accounts keep the owner's choices.
    pub send_as: BTreeMap<String, Vec<crate::compose::SendAsAddress>>,
    /// When Gmail last reported each account's send-as addresses, in
    /// milliseconds since the epoch, keyed as `send_as` is. The app asks
    /// again once a day, so a restart does not cost a call per account.
    pub send_as_checked: BTreeMap<String, i64>,
    /// What a new message starts as: styled text, or Markdown source.
    pub compose_format: ComposeFormat,
    /// The font, size and color new rich-text messages are written in.
    pub compose_defaults: crate::richtext::TypeDefaults,
    /// Ask before sending a message that promises a file and carries none.
    pub check_attachments: bool,
    /// Keep an open message in Drafts as it is written, so closing the
    /// window or the laptop early loses nothing.
    pub autosave_drafts: bool,
    /// Whether a message that asks for a read receipt shows the card that
    /// offers to send one. Never ask leaves every such request unanswered.
    pub read_receipts: ReadReceipts,
    /// Open the composer with Sign on. It does nothing without a gpg.
    pub sign_by_default: bool,
    /// Put a `-- ` line above the signature. Off, the signature follows
    /// the words with a blank line between.
    pub signature_separator: bool,
    /// Turn Encrypt on as soon as gpg holds a key for every recipient.
    pub encrypt_when_possible: bool,
    /// Ask GitHub once a day whether a newer release is out.
    pub check_for_updates: bool,
    /// When the last timed check ran, in seconds since the Unix epoch. The
    /// app restarts itself after its window closes, so without this it
    /// would check on every start.
    pub last_update_check: Option<i64>,
    /// The newest release already announced in a notification, so each one
    /// is announced once.
    pub announced_update: Option<String>,
    /// Which space the window opened on last: mail or the calendar.
    pub space: Space,
    /// Preferred pane widths in pixels; absent keeps the responsive defaults.
    pub mailbox_width: Option<i32>,
    pub message_list_width: Option<i32>,
    /// The list's height when it sits above the message.
    pub message_list_height: Option<i32>,
    /// The order of the message list, for every mailbox the store lists.
    /// One choice for all of them: a per-mailbox key would have to survive
    /// an account signing in again under a new id.
    pub list_sort: mailrs_domain::ListSort,
    /// The main window's size and whether it was maximized when it closed;
    /// absent opens at the default size.
    pub window_size: Option<WindowSize>,
    /// The view the calendar shows: a day, a week, a month or the agenda.
    pub calendar_view: CalendarView,
    /// The count of the view of days, kept while another view shows.
    pub calendar_days: u8,
    /// Show events the person said No to, faded and struck through,
    /// rather than leaving them out.
    pub show_declined_events: bool,
    /// Set the first time the All Attachments page opens. Only then does
    /// the app look through older mail for the names of its files.
    pub files_opened: bool,
    /// Show a local calendar derived from contact birthdays.
    pub show_contact_birthdays: bool,
    /// Offer the Tasks space and its actions.
    pub tasks_enabled: bool,
    /// Show tasks with a date in the calendar.
    pub show_tasks_in_calendar: bool,
    /// The hours meetings usually run in, and the days they run on: the
    /// Day and Week grid shades what falls outside them, Month shades a
    /// day that is not one of them, and the assistant's free-time tool
    /// defaults to them. Defaults to 09:00 to 18:00, Monday to Friday.
    pub working_hours: mailrs_domain::calendar::hours::WorkingHours,
    /// Which day the Week grid, the Month grid and the mini month start
    /// on: the locale's own first weekday, or a fixed weekday. Defaults
    /// to Automatic.
    pub week_start: WeekStart,
    /// How calendar times are displayed; Automatic follows the system clock.
    pub calendar_clock: CalendarClock,
    /// The address of the account the last new event went on. A new
    /// event goes on that account's primary calendar.
    pub last_calendar_account: Option<String>,
    /// The accounts, by lower-case address, whose calendars the calendar
    /// sidebar keeps folded under their heading.
    pub folded_calendar_accounts: Vec<String>,
    /// The calendars whose event reminders stay down, each as
    /// [`muted_key`]. A calendar shared with the person is the usual case:
    /// its events are worth seeing and not worth a notification.
    pub muted_calendars: Vec<String>,
    /// The accounts whose Inbox sends no notification for new mail. The
    /// mail still arrives and counts as unread.
    pub muted_inboxes: Vec<AccountId>,
    /// Before contacts were chosen per account, one switch for all of them.
    /// True folds into `contact_accounts` as every account the first time
    /// the accounts load, and goes back to false.
    pub contacts: bool,
    /// The accounts whose Google contacts Penguin Mail reads, for names,
    /// photos, and recipient suggestions, by lower-case address. Each is off
    /// until the owner turns it on, because each asks Google for more
    /// access.
    pub contact_accounts: Vec<String>,
}

/// One skill's switches on the AI page. Both start off: a skill is text
/// the model follows, and scripts reaching the internet is a second choice
/// on top of that.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SkillSettings {
    pub enabled: bool,
    /// Lets this skill's commands reach the network from the sandbox.
    pub allow_network: bool,
}

/// A connection: where a model runs. `Off` is no connection, which turns a
/// feature off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AiProvider {
    // Codex was never released; a file that names it reads as off, not as an error.
    #[serde(alias = "codex")]
    Off,
    /// A local or self-hosted server with OpenAI's API: LM Studio, Ollama,
    /// Unsloth, llama.cpp, vLLM, or OpenAI itself.
    Local,
    Anthropic,
    /// The user's Claude subscription, through Claude Code.
    ClaudeCode,
    /// The user's own login on another coding-agent CLI.
    Grok,
    Copilot,
    #[serde(rename = "opencode")]
    OpenCode,
    /// A hosted API with the user's key. Which one is `AiSettings::api_provider`.
    Api,
}

impl Choice for AiProvider {
    const ALL: &'static [Self] = &[
        AiProvider::Off,
        AiProvider::Local,
        AiProvider::Anthropic,
        AiProvider::ClaudeCode,
        AiProvider::Grok,
        AiProvider::Copilot,
        AiProvider::OpenCode,
        AiProvider::Api,
    ];
    fn label(self) -> String {
        match self {
            AiProvider::Off => gettext("Off"),
            AiProvider::Local => gettext("Local Server"),
            AiProvider::Anthropic => gettext("Anthropic API"),
            AiProvider::ClaudeCode => gettext("Claude Subscription"),
            AiProvider::Grok => "Grok".to_string(),
            AiProvider::Copilot => "GitHub Copilot".to_string(),
            AiProvider::OpenCode => "OpenCode".to_string(),
            AiProvider::Api => gettext("API Key"),
        }
    }
}

impl AiProvider {
    /// The connection that runs on a coding-agent CLI.
    pub fn of_cli(tool: CliTool) -> AiProvider {
        match tool {
            CliTool::Grok => AiProvider::Grok,
            CliTool::Copilot => AiProvider::Copilot,
            CliTool::OpenCode => AiProvider::OpenCode,
        }
    }

    /// The coding-agent CLI behind this connection, if it is one.
    pub fn cli(self) -> Option<CliTool> {
        match self {
            AiProvider::Grok => Some(CliTool::Grok),
            AiProvider::Copilot => Some(CliTool::Copilot),
            AiProvider::OpenCode => Some(CliTool::OpenCode),
            _ => None,
        }
    }
}

/// Something in the app that sends words to a model. Each one has a row
/// under Used For on the AI page, and each can run on a model of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Feature {
    Assistant,
    Translation,
    Unsubscribe,
    Bookings,
}

impl Feature {
    /// In the order the AI page lists them.
    pub const ALL: [Feature; 4] = [
        Feature::Assistant,
        Feature::Translation,
        Feature::Unsubscribe,
        Feature::Bookings,
    ];

    pub fn label(self) -> String {
        match self {
            Feature::Assistant => gettext("Assistant"),
            Feature::Translation => gettext("Translation"),
            // The assistant's running label says "Unsubscribing" too, and
            // means the act rather than the feature, which Portuguese
            // words differently.
            Feature::Unsubscribe => pgettext("ai feature", "Unsubscribing"),
            Feature::Bookings => gettext("Reading Bookings"),
        }
    }

    pub fn description(self) -> String {
        match self {
            Feature::Assistant => gettext("Answers questions and acts on your mail"),
            Feature::Translation => gettext("Translates a message when you ask"),
            Feature::Unsubscribe => {
                gettext("Reads a newsletter's unsubscribe page when the rules cannot")
            }
            Feature::Bookings => {
                gettext("Fills in a card for booking mail that has no details built in")
            }
        }
    }

    /// What this feature's row offers, in order. `SameAsAssistant` comes
    /// first for every feature but the assistant, which has no one else to
    /// follow. The model in each `Use::Model` is left empty: the row fills
    /// it in.
    pub fn choices(self) -> Vec<Use> {
        let follow = (self != Feature::Assistant).then_some(Use::SameAsAssistant);
        follow
            .into_iter()
            .chain(AiProvider::ALL.iter().map(|&connection| Use::Model {
                connection,
                model: String::new(),
            }))
            .collect()
    }
}

/// Which model a feature uses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Use {
    /// Whatever the assistant uses, including nothing when it is off.
    SameAsAssistant,
    /// A model on one connection. `AiProvider::Off` turns the feature off.
    Model {
        connection: AiProvider,
        model: String,
    },
}

impl Use {
    /// The label a feature's row shows for this choice.
    pub fn label(&self) -> String {
        match self {
            Use::SameAsAssistant => gettext("Same as the Assistant"),
            Use::Model { connection, .. } => connection.label(),
        }
    }

    /// Whether two uses are the same row in the drop-down, whatever model
    /// each names.
    pub fn same_choice(&self, other: &Use) -> bool {
        match (self, other) {
            (Use::SameAsAssistant, Use::SameAsAssistant) => true,
            (Use::Model { connection: a, .. }, Use::Model { connection: b, .. }) => a == b,
            _ => false,
        }
    }
}

/// The AI features' models and how careful the assistant is. API keys live
/// in the keyring, not here.
///
/// The assistant's choice stays in the fields it always had: `provider` and
/// one model per connection. An old settings file therefore loads with the
/// assistant where it was and every other feature following it, and a file
/// written now still reads the same way to an older version. Other features
/// that pick a model of their own keep it in `uses`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AiSettings {
    /// Allow reasoning in assistant requests where the provider supports it.
    pub assistant_reasoning: bool,
    /// Allow reasoning in email translation requests independently of chats.
    pub translation_reasoning: bool,
    /// Allow reasoning when a model reads booking mail for its cards.
    pub bookings_reasoning: bool,
    /// Language of answers, summaries and translations. Empty follows the interface.
    pub language: String,
    /// Invalidates in-flight translations without persisting a request lifetime.
    #[serde(skip)]
    pub language_revision: u64,
    /// The assistant's connection.
    pub provider: AiProvider,
    /// The local server's API address, ending in `/v1`.
    pub base_url: String,
    /// The assistant's model on a local server, and the one another feature
    /// starts from when it moves there.
    pub local_model: String,
    /// The same, with Anthropic's API.
    pub anthropic_model: String,
    /// The same, as a Claude Code model alias such as `sonnet`; empty uses
    /// its default.
    pub claude_model: String,
    /// The `claude` command; empty finds it automatically.
    pub claude_command: String,
    /// The model on each coding-agent CLI. Empty uses the CLI's default.
    pub cli_models: BTreeMap<AiProvider, String>,
    /// The hosted API the "API Key" connection talks to.
    pub api_provider: ApiProvider,
    /// The model on each hosted API, since a model name belongs to one.
    pub api_models: BTreeMap<ApiProvider, String>,
    /// Ask before the assistant sends mail or changes Gmail settings.
    pub confirm_actions: bool,
    /// Model requests one assistant turn may make before it gives up. Each
    /// tool call costs a request of its own, so a wide job wants room and a
    /// model that wanders wants cutting short.
    pub max_rounds: usize,
    /// Allow tools in chats started by Summarize or Explain.
    pub analysis_tools: bool,
    pub image_attachments: bool,
    pub file_attachments: bool,
    /// Features other than the assistant that do not follow it. A feature
    /// missing here uses the assistant's model.
    pub uses: BTreeMap<Feature, Use>,
    /// How the assistant searches the web and reads pages.
    pub web_search: WebSearch,
    /// The SearXNG server web search asks, such as `http://localhost:8080`.
    pub searxng_url: String,
}

/// The fewest model requests one assistant turn may be allowed. Zero would
/// answer nothing at all, so the assistant always asks the model once.
pub const MIN_ROUNDS: usize = 1;

/// The most a turn may be allowed, which covers a job that works through a
/// hundred messages one at a time. Beyond this a model is looping rather
/// than working, and Stop is the answer.
pub const MAX_ROUNDS: usize = 100;

impl Default for AiSettings {
    fn default() -> Self {
        AiSettings {
            assistant_reasoning: true,
            translation_reasoning: false,
            bookings_reasoning: false,
            language: String::new(),
            language_revision: 0,
            provider: AiProvider::Off,
            base_url: "http://localhost:1234/v1".into(),
            local_model: String::new(),
            anthropic_model: "claude-opus-5".into(),
            claude_model: String::new(),
            claude_command: String::new(),
            cli_models: BTreeMap::new(),
            api_provider: ApiProvider::OpenAi,
            api_models: BTreeMap::new(),
            confirm_actions: true,
            max_rounds: mailrs_ai::DEFAULT_ROUNDS,
            analysis_tools: false,
            image_attachments: false,
            file_attachments: false,
            uses: BTreeMap::new(),
            web_search: WebSearch::Claude,
            searxng_url: String::new(),
        }
    }
}

/// How the assistant reaches the web. Claude, through the API or a
/// subscription, always uses Anthropic's own search once this is on; the
/// engines are for a local model, which has no search of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WebSearch {
    /// No web tools for any model.
    Off,
    /// Claude searches with Anthropic's tools. A local model can read a
    /// page it is given but has nothing to search with.
    Claude,
    /// A local model searches with the Brave Search API.
    Brave,
    /// A local model searches with a SearXNG server.
    Searxng,
    /// A local model searches with the Keenable API, which takes a key
    /// but does not need one.
    Keenable,
}

impl Choice for WebSearch {
    const ALL: &'static [Self] = &[
        WebSearch::Off,
        WebSearch::Claude,
        WebSearch::Brave,
        WebSearch::Searxng,
        WebSearch::Keenable,
    ];
    fn label(self) -> String {
        match self {
            WebSearch::Off => gettext("Off"),
            WebSearch::Claude => gettext("Claude's own only"),
            WebSearch::Brave => gettext("Brave Search"),
            WebSearch::Searxng => gettext("SearXNG"),
            WebSearch::Keenable => gettext("Keenable"),
        }
    }
}

impl AiSettings {
    /// The assistant's model on one connection.
    pub fn model_on(&self, connection: AiProvider) -> &str {
        match connection {
            AiProvider::Off => "",
            AiProvider::Local => &self.local_model,
            AiProvider::Anthropic => &self.anthropic_model,
            AiProvider::ClaudeCode => &self.claude_model,
            AiProvider::Api => self.api_model(self.api_provider),
            cli => self.cli_models.get(&cli).map_or("", String::as_str),
        }
    }

    /// The model on one hosted API.
    pub fn api_model(&self, provider: ApiProvider) -> &str {
        self.api_models.get(&provider).map_or("", String::as_str)
    }

    /// What a feature's row shows: the assistant's connection and model,
    /// or another feature's own choice.
    pub fn use_for(&self, feature: Feature) -> Use {
        match feature {
            Feature::Assistant => Use::Model {
                connection: self.provider,
                model: self.model_on(self.provider).to_string(),
            },
            _ => self
                .uses
                .get(&feature)
                .cloned()
                .unwrap_or(Use::SameAsAssistant),
        }
    }

    /// The connection and model a feature runs on, following the assistant
    /// where the feature says to.
    pub fn resolved(&self, feature: Feature) -> (AiProvider, String) {
        match self.use_for(feature) {
            Use::SameAsAssistant => (self.provider, self.model_on(self.provider).to_string()),
            Use::Model { connection, model } => (connection, model),
        }
    }

    /// Chooses a feature's model. The assistant cannot follow itself, so
    /// `SameAsAssistant` leaves it as it was.
    pub fn set_use(&mut self, feature: Feature, choice: Use) {
        match (feature, choice) {
            (Feature::Assistant, Use::SameAsAssistant) => {}
            (Feature::Assistant, Use::Model { connection, model }) => {
                self.provider = connection;
                match connection {
                    AiProvider::Off => {}
                    AiProvider::Local => self.local_model = model,
                    AiProvider::Anthropic => self.anthropic_model = model,
                    AiProvider::ClaudeCode => self.claude_model = model,
                    AiProvider::Api => {
                        self.api_models.insert(self.api_provider, model);
                    }
                    cli => {
                        self.cli_models.insert(cli, model);
                    }
                }
            }
            // Following the assistant is what a missing entry means, so the
            // file keeps no line for it.
            (feature, Use::SameAsAssistant) => {
                self.uses.remove(&feature);
            }
            (feature, choice) => {
                self.uses.insert(feature, choice);
            }
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            threading: true,
            pull_to_refresh: false,
            show_booking_cards: true,
            read_bookings_with_assistant: true,
            file_away_alerts: false,
            mark_read: MarkRead::Immediately,
            follow_selection_direction: true,
            remote_images: RemoteImages::Ask,
            text_size: TextSize::Normal,
            preview_lines: PreviewLines::Two,
            shortcut_preset: ShortcutPreset::PenguinMail,
            shortcuts: Vec::new(),
            list_density: ListDensity::Comfortable,
            list_layout: ListLayout::Columns,
            bold_unread: true,
            bold_senders: false,
            show_avatars: true,
            show_logos: true,
            show_protection: false,
            remove_trackers: true,
            toolbar: None,
            sidebar: SidebarLayout::default(),
            software_rendering: false,
            color_scheme: ColorScheme::System,
            themes: Themes::default(),
            icon_style: "adwaita".to_owned(),
            language: String::new(),
            notifications: true,
            notification_previews: true,
            notification_message_preview: false,
            notification_bold_subject: false,
            notification_preview_length: NotificationPreviewLength::Medium,
            top_bar_icon: TopBarIcon::default(),
            menu_bar_icon: false,
            seasonal: crate::seasonal::Seasonal::default(),
            never_translate: Vec::new(),
            default_account: None,
            account_defaults: AccountDefaults::default(),
            teams_disabled_by_default: BTreeSet::new(),
            signatures: BTreeMap::new(),
            signature_modes: BTreeMap::new(),
            undo_send: UndoSend::Ten,
            flag_color: mailrs_domain::FlagColor::Red,
            vips: BTreeMap::new(),
            notify_vips_only: false,
            notification_buttons: crate::notify::Button::DEFAULT.to_vec(),
            event_reminders: true,
            smart_mailboxes: Vec::new(),
            account_order: Vec::new(),
            account_colors: BTreeMap::new(),
            account_names: BTreeMap::new(),
            mcp_servers: Vec::new(),
            message_actions: Vec::new(),
            mcp_server: false,
            ai: AiSettings::default(),
            assistant_details_expanded: false,
            assistant_allowed_tools: Vec::new(),
            assistant_skills: BTreeMap::new(),
            hidden_addresses: Vec::new(),
            inbox_categories: true,
            default_category: Category::All,
            suggest_follow_ups: true,
            spell_languages: BTreeMap::new(),
            spell_words: Vec::new(),
            last_sender: BTreeMap::new(),
            storage_dismissed: BTreeMap::new(),
            hidden_list_notices: BTreeSet::new(),
            send_as: BTreeMap::new(),
            send_as_checked: BTreeMap::new(),
            compose_format: ComposeFormat::Rich,
            compose_defaults: Default::default(),
            check_attachments: true,
            autosave_drafts: true,
            read_receipts: ReadReceipts::Ask,
            sign_by_default: false,
            signature_separator: true,
            encrypt_when_possible: false,
            contacts: false,
            contact_accounts: Vec::new(),
            check_for_updates: true,
            last_update_check: None,
            announced_update: None,
            space: Space::Mail,
            mailbox_width: None,
            message_list_width: None,
            message_list_height: None,
            list_sort: mailrs_domain::ListSort::default(),
            window_size: None,
            calendar_view: CalendarView::Week,
            calendar_days: DEFAULT_DAYS,
            show_declined_events: false,
            files_opened: false,
            show_contact_birthdays: false,
            tasks_enabled: true,
            show_tasks_in_calendar: true,
            working_hours: mailrs_domain::calendar::hours::WorkingHours::default(),
            week_start: WeekStart::default(),
            calendar_clock: CalendarClock::default(),
            last_calendar_account: None,
            folded_calendar_accounts: Vec::new(),
            muted_calendars: Vec::new(),
            muted_inboxes: Vec::new(),
        }
    }
}

/// What the main window remembers between starts. The position is left out:
/// Wayland gives an app no way to place its window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowSize {
    pub width: i32,
    pub height: i32,
    pub maximized: bool,
}

impl WindowSize {
    /// The window opens at least this big: its own width and height request.
    pub const LEAST: (i32, i32) = (360, 480);

    /// The size to open at: this one, cut down to fit the monitor so a
    /// window saved on a large screen is not larger than a small one, and
    /// never below [`WindowSize::LEAST`].
    pub fn fit(self, monitor: (i32, i32)) -> (i32, i32) {
        let (least_width, least_height) = Self::LEAST;
        (
            self.width.min(monitor.0).max(least_width),
            self.height.min(monitor.1).max(least_height),
        )
    }
}

/// The two columns whose dividers remember the width the person chose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MailColumn {
    Mailboxes,
    Messages,
}

impl MailColumn {
    pub fn limits(self) -> (i32, i32) {
        match self {
            Self::Mailboxes => (180, 480),
            Self::Messages => (300, 720),
        }
    }

    pub fn clamp(self, width: i32) -> i32 {
        let (least, most) = self.limits();
        width.clamp(least, most)
    }
}

/// The least height the list takes when it sits above the message.
pub const LIST_HEIGHT_LEAST: i32 = 208;
/// The least height the message keeps under the list.
pub const MESSAGE_HEIGHT_LEAST: i32 = 240;

/// How the composer holds a message while it is being written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ComposeFormat {
    /// Bold shows as bold: the formatting bar styles the text itself.
    Rich,
    /// The writer types Markdown and sees its marks.
    Markdown,
}

impl Choice for ComposeFormat {
    const ALL: &'static [Self] = &[ComposeFormat::Rich, ComposeFormat::Markdown];
    fn label(self) -> String {
        match self {
            ComposeFormat::Rich => gettext("Rich text"),
            ComposeFormat::Markdown => gettext("Markdown"),
        }
    }
}

/// The inbox category a fresh window opens on. The name is the one the
/// category bar shows, so it reads the same in both places.
impl Choice for Category {
    const ALL: &'static [Self] = &Category::ALL;
    fn label(self) -> String {
        self.name()
    }
}

/// The "Week Starts On" row in Preferences.
impl Choice for WeekStart {
    const ALL: &'static [Self] = &[WeekStart::Automatic, WeekStart::Monday, WeekStart::Sunday];
    fn label(self) -> String {
        match self {
            WeekStart::Automatic => gettext("Automatic"),
            WeekStart::Monday => gettext("Monday"),
            WeekStart::Sunday => gettext("Sunday"),
        }
    }
}

/// The calendar's clock preference, independent of the interface language.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CalendarClock {
    #[default]
    Automatic,
    Hour12,
    Hour24,
}

impl Choice for CalendarClock {
    const ALL: &'static [Self] = &[Self::Automatic, Self::Hour12, Self::Hour24];

    fn label(self) -> String {
        match self {
            Self::Automatic => gettext("Automatic"),
            Self::Hour12 => gettext("12-hour (AM/PM)"),
            Self::Hour24 => gettext("24-hour"),
        }
    }
}

/// A preference with a fixed set of choices, shown as a combo row.
pub trait Choice: Sized + Copy + PartialEq + 'static {
    const ALL: &'static [Self];
    fn label(self) -> String;

    fn index(self) -> u32 {
        Self::ALL.iter().position(|c| *c == self).unwrap_or(0) as u32
    }

    fn from_index(index: u32) -> Self {
        Self::ALL
            .get(index as usize)
            .copied()
            .unwrap_or(Self::ALL[0])
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MarkRead {
    Immediately,
    AfterDelay,
    Manually,
}

impl Choice for MarkRead {
    const ALL: &'static [Self] = &[
        MarkRead::Immediately,
        MarkRead::AfterDelay,
        MarkRead::Manually,
    ];
    fn label(self) -> String {
        match self {
            MarkRead::Immediately => gettext("When opened"),
            MarkRead::AfterDelay => gettext("After 2 seconds"),
            MarkRead::Manually => gettext("Only when I choose"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RemoteImages {
    Ask,
    Always,
}

impl Choice for RemoteImages {
    const ALL: &'static [Self] = &[RemoteImages::Ask, RemoteImages::Always];
    fn label(self) -> String {
        match self {
            RemoteImages::Ask => gettext("Ask each time"),
            RemoteImages::Always => gettext("Always load"),
        }
    }
}

/// Whether to offer the read receipts senders ask for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReadReceipts {
    Ask,
    Never,
}

impl Choice for ReadReceipts {
    const ALL: &'static [Self] = &[ReadReceipts::Ask, ReadReceipts::Never];
    fn label(self) -> String {
        match self {
            ReadReceipts::Ask => gettext("Ask each time"),
            ReadReceipts::Never => gettext("Never ask"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PreviewLines {
    None,
    One,
    Two,
}

impl PreviewLines {
    pub fn count(self) -> i32 {
        match self {
            Self::None => 0,
            Self::One => 1,
            Self::Two => 2,
        }
    }
}

impl Choice for PreviewLines {
    const ALL: &'static [Self] = &[Self::None, Self::One, Self::Two];
    fn label(self) -> String {
        match self {
            Self::None => gettext("No Preview"),
            Self::One => gettext("1 Line"),
            Self::Two => gettext("2 Lines"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ShortcutPreset {
    PenguinMail,
    Gmail,
}

impl Choice for ShortcutPreset {
    const ALL: &'static [Self] = &[Self::PenguinMail, Self::Gmail];
    fn label(self) -> String {
        match self {
            Self::PenguinMail => gettext("Penguin Mail"),
            Self::Gmail => gettext("Gmail"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ListDensity {
    Comfortable,
    Compact,
}

impl Choice for ListDensity {
    const ALL: &'static [Self] = &[Self::Comfortable, Self::Compact];
    fn label(self) -> String {
        match self {
            Self::Comfortable => gettext("Comfortable"),
            Self::Compact => gettext("Compact"),
        }
    }
}

/// One key the person moved: the action it runs, the key the table gives
/// it, and the key it answers to now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShortcutOverride {
    pub action: String,
    pub default: String,
    pub trigger: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ListLayout {
    Columns,
    /// The list on top of the open message.
    Above,
    FullWidth,
}

impl Choice for ListLayout {
    const ALL: &'static [Self] = &[Self::Columns, Self::Above, Self::FullWidth];
    fn label(self) -> String {
        match self {
            Self::Columns => gettext("Beside the Message"),
            Self::Above => gettext("Above the Message"),
            Self::FullWidth => gettext("Full Window Width"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NotificationPreviewLength {
    Short,
    Medium,
    Long,
}

impl NotificationPreviewLength {
    pub fn characters(self) -> usize {
        match self {
            Self::Short => 80,
            Self::Medium => 140,
            Self::Long => 280,
        }
    }
}

impl Choice for NotificationPreviewLength {
    const ALL: &'static [Self] = &[Self::Short, Self::Medium, Self::Long];
    fn label(self) -> String {
        match self {
            Self::Short => gettext("Short (80 Characters)"),
            Self::Medium => gettext("Medium (140 Characters)"),
            Self::Long => gettext("Long (280 Characters)"),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TopBarIcon {
    #[default]
    WithCount,
    IconOnly,
    Hidden,
}

impl Choice for TopBarIcon {
    const ALL: &'static [Self] = &[Self::WithCount, Self::IconOnly, Self::Hidden];
    fn label(self) -> String {
        match self {
            Self::WithCount => gettext("With Unread Count"),
            Self::IconOnly => gettext("Icon Only"),
            Self::Hidden => gettext("Hidden"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TextSize {
    Small,
    Normal,
    Large,
    Larger,
}

impl TextSize {
    pub fn zoom(self) -> f64 {
        match self {
            TextSize::Small => 0.9,
            TextSize::Normal => 1.0,
            TextSize::Large => 1.15,
            TextSize::Larger => 1.3,
        }
    }
}

impl Choice for TextSize {
    const ALL: &'static [Self] = &[
        TextSize::Small,
        TextSize::Normal,
        TextSize::Large,
        TextSize::Larger,
    ];
    fn label(self) -> String {
        match self {
            TextSize::Small => gettext("Small"),
            TextSize::Normal => gettext("Default"),
            TextSize::Large => gettext("Large"),
            TextSize::Larger => gettext("Larger"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum UndoSend {
    Off,
    Five,
    Ten,
    Twenty,
    Thirty,
}

impl UndoSend {
    pub fn seconds(self) -> u32 {
        match self {
            UndoSend::Off => 0,
            UndoSend::Five => 5,
            UndoSend::Ten => 10,
            UndoSend::Twenty => 20,
            UndoSend::Thirty => 30,
        }
    }
}

impl Choice for UndoSend {
    const ALL: &'static [Self] = &[
        UndoSend::Off,
        UndoSend::Five,
        UndoSend::Ten,
        UndoSend::Twenty,
        UndoSend::Thirty,
    ];
    fn label(self) -> String {
        match self {
            UndoSend::Off => gettext("Off"),
            UndoSend::Five => gettext("5 seconds"),
            UndoSend::Ten => gettext("10 seconds"),
            UndoSend::Twenty => gettext("20 seconds"),
            UndoSend::Thirty => gettext("30 seconds"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ColorScheme {
    System,
    Light,
    Dark,
}

impl Choice for ColorScheme {
    const ALL: &'static [Self] = &[ColorScheme::System, ColorScheme::Light, ColorScheme::Dark];
    fn label(self) -> String {
        match self {
            ColorScheme::System => gettext("Follow system"),
            ColorScheme::Light => gettext("Light"),
            ColorScheme::Dark => gettext("Dark"),
        }
    }
}

/// What the window shows beside the sidebar: the mail, the calendar, the
/// tasks or the contacts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Space {
    #[default]
    Mail,
    Calendar,
    Tasks,
    Contacts,
}

/// Which grid the calendar page shows. Lives here, not in `ui`, because
/// settings imports nothing from it; `mailrs::ui::calendar::range` uses
/// this type as its `ViewKind`.
///
/// The file holds one word, such as "week" or "3-days": a variant with a
/// count would otherwise be written as a table of its own.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum CalendarView {
    Day,
    /// The next few days, today first; one of [`DAY_CHOICES`].
    Days(u8),
    #[default]
    Week,
    Month,
    /// The upcoming days as a list, which a narrow window shows for Week
    /// and Month as well.
    Agenda,
}

impl From<CalendarView> for String {
    fn from(view: CalendarView) -> String {
        match view {
            CalendarView::Day => "day".into(),
            CalendarView::Days(count) => format!("{count}-days"),
            CalendarView::Week => "week".into(),
            CalendarView::Month => "month".into(),
            CalendarView::Agenda => "agenda".into(),
        }
    }
}

impl TryFrom<String> for CalendarView {
    type Error = String;

    fn try_from(word: String) -> Result<Self, String> {
        match word.as_str() {
            "day" => Ok(CalendarView::Day),
            "week" => Ok(CalendarView::Week),
            "month" => Ok(CalendarView::Month),
            "agenda" => Ok(CalendarView::Agenda),
            // Any count, a bad one too, is a view of days, not the week.
            other => other
                .strip_suffix("-days")
                .map(|count| CalendarView::Days(count.parse().map_or(DEFAULT_DAYS, day_count)))
                .ok_or_else(|| format!("unknown calendar view {other:?}")),
        }
    }
}

/// How many days a view of the next few days can show.
pub const DAY_CHOICES: [u8; 5] = [2, 3, 4, 5, 7];

/// The count until the person picks one.
pub const DEFAULT_DAYS: u8 = 3;

/// `count` if it is one of [`DAY_CHOICES`], else [`DEFAULT_DAYS`], so a
/// hand-edited file never makes a view of no days.
pub fn day_count(count: u8) -> u8 {
    if DAY_CHOICES.contains(&count) {
        count
    } else {
        DEFAULT_DAYS
    }
}

/// How often each account checks Gmail, in seconds. These say "every so
/// often" the way an event's repeat rule does, and share its words.
pub fn poll_choices() -> Vec<(i64, String)> {
    let seconds = |count: usize| {
        fill_plural(
            "Every second",
            "Every {count} seconds",
            count,
            &[("count", &count.to_string())],
        )
    };
    let minutes = |count: usize| {
        fill_plural(
            "Every minute",
            "Every {count} minutes",
            count,
            &[("count", &count.to_string())],
        )
    };
    vec![
        (30, seconds(30)),
        (60, minutes(1)),
        (300, minutes(5)),
        (900, minutes(15)),
    ]
}

/// How many days of mail stay on this computer, the last choice all of it.
pub fn window_choices() -> Vec<(i64, String)> {
    vec![
        (14, gettext("2 weeks")),
        (30, gettext("30 days")),
        (90, gettext("90 days")),
        (180, gettext("6 months")),
        (365, gettext("1 year")),
        (730, gettext("2 years")),
        (1825, gettext("5 years")),
        (mailrs_sync::ALL_MAIL, gettext("All mail")),
    ]
}

/// The index of the window choice closest to `days`. All mail reaches
/// further than any count of days, so a short count is not taken for it.
pub fn nearest_window(choices: &[(i64, String)], days: i64) -> u32 {
    let reach = |days: i64| mailrs_sync::window_reach(days).unwrap_or(i64::MAX);
    let wanted = reach(days);
    choices
        .iter()
        .enumerate()
        .min_by_key(|(_, (choice, _))| reach(*choice).abs_diff(wanted))
        .map_or(0, |(i, _)| i as u32)
}

/// The line under the window row: what all mail costs, or what any other
/// window keeps besides the days it names.
pub fn window_note(days: i64) -> String {
    match mailrs_sync::window_reach(days) {
        None => gettext(
            "Every message stays on this computer. A large account takes a lot of disk space and memory, and its older mail downloads in the background.",
        ),
        Some(_) => gettext("Your whole inbox stays. Older mail stays on the server."),
    }
}

/// Body cache limit in megabytes.
pub fn cache_choices() -> Vec<(i64, String)> {
    vec![
        (256, gettext("256 MB")),
        (1024, gettext("1 GB")),
        (4096, gettext("4 GB")),
    ]
}

/// The index of the choice closest to `value`.
pub fn nearest<T: Copy + Into<i64>>(choices: &[(T, String)], value: T) -> u32 {
    let value: i64 = value.into();
    choices
        .iter()
        .enumerate()
        .min_by_key(|(_, (c, _))| ((*c).into() - value).abs())
        .map_or(0, |(i, _)| i as u32)
}

/// A day, in the milliseconds the settings keep times in.
pub const DAY_MILLIS: i64 = 24 * 60 * 60 * 1000;

/// Reads the Always Allow answers and drops `shell/run_command`. Earlier
/// versions stored that one key for every command a skill could run, while
/// the assistant promises to ask about each command.
fn allowed_tools<'de, D: serde::Deserializer<'de>>(read: D) -> Result<Vec<String>, D::Error> {
    let mut keys = Vec::<String>::deserialize(read)?;
    keys.retain(|key| key != "shell/run_command");
    Ok(keys)
}

/// How `muted_calendars` names a calendar: its account's id and its own id.
pub fn muted_key(account: AccountId, calendar: &str) -> String {
    format!("{account}/{calendar}")
}

impl Settings {
    /// Whether Penguin Mail reads this account's Google contacts.
    pub fn reads_contacts(&self, email: &str) -> bool {
        let email = email.to_lowercase();
        self.contact_accounts.contains(&email)
    }

    /// The switches for one skill, off when the file has no entry for it.
    pub fn skill(&self, id: &str) -> SkillSettings {
        self.assistant_skills.get(id).copied().unwrap_or_default()
    }

    /// Reads the file, falling back to defaults when it is missing or
    /// invalid, and leaves the file as it is. The app opens it with
    /// [`Settings::open`] instead, which keeps a broken file safe.
    pub fn load(path: &Path) -> Settings {
        match std::fs::read_to_string(path) {
            Ok(text) => file::parse(&text).unwrap_or_else(|err| {
                tracing::warn!(path = %path.display(), error = %err, "ignoring unreadable settings");
                Settings::default()
            }),
            Err(_) => Settings::default(),
        }
    }

    /// Reads the file for the app: a file that does not parse moves aside
    /// so the next save cannot overwrite it, and the answer says where.
    pub fn open(path: &Path) -> Opened {
        file::open(path)
    }

    /// Writes the file whole or not at all. The app saves through a
    /// [`Saver`], which calls this off the main thread.
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let text = toml::to_string(self).map_err(std::io::Error::other)?;
        file::write_atomic(path, &text)
    }

    /// Where a core whose demo folder is `demo_folder` keeps its settings.
    /// The demo keeps its own, in that folder, so it never changes the
    /// person's preferences, unless `$MAILRS_SETTINGS` names a file.
    pub fn path_for(demo_folder: Option<&Path>) -> PathBuf {
        match demo_folder.filter(|_| std::env::var_os("MAILRS_SETTINGS").is_none()) {
            Some(folder) => folder.join("settings.toml"),
            None => Settings::default_path(),
        }
    }

    /// `$MAILRS_SETTINGS`, else next to `config.toml`.
    pub fn default_path() -> PathBuf {
        if let Some(path) = std::env::var_os("MAILRS_SETTINGS") {
            return PathBuf::from(path);
        }
        mailrs_sync::config::config_path()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .unwrap_or_else(std::env::temp_dir)
            .join("settings.toml")
    }

    pub fn signature(&self, email: &str) -> &str {
        self.signatures
            .get(&email.to_lowercase())
            .map_or("", String::as_str)
    }

    /// `emails` in the order the user chose; unlisted ones keep theirs, last.
    pub fn ordered<'a>(&self, emails: &[&'a str]) -> Vec<&'a str> {
        let mut sorted = emails.to_vec();
        sorted.sort_by_key(|e| self.account_rank(e));
        sorted
    }

    /// Moves `email` one place up (`-1`) or down (`1`) among `emails`, the
    /// accounts the list on screen shows. The others keep their places.
    pub fn move_account(&mut self, emails: &[&str], email: &str, step: isize) {
        let mut order: Vec<String> = self.ordered(emails).iter().map(|e| e.to_string()).collect();
        let Some(at) = order.iter().position(|e| e.eq_ignore_ascii_case(email)) else {
            return;
        };
        let to = at as isize + step;
        if to < 0 || to as usize >= order.len() {
            return;
        }
        order.swap(at, to as usize);
        self.place_shown(emails, order);
    }

    /// Moves smart mailbox `id` one place up or down.
    pub fn move_smart(&mut self, id: &str, step: isize) {
        let Some(at) = self.smart_mailboxes.iter().position(|m| m.id == id) else {
            return;
        };
        let to = at as isize + step;
        if to >= 0 && (to as usize) < self.smart_mailboxes.len() {
            self.smart_mailboxes.swap(at, to as usize);
        }
    }

    pub fn is_vip(&self, email: &str) -> bool {
        self.vips.contains_key(&email.to_lowercase())
    }

    /// Adds or removes a VIP. Returns whether the address is a VIP now.
    pub fn toggle_vip(&mut self, email: &str, name: &str) -> bool {
        let key = email.trim().to_lowercase();
        if self.vips.remove(&key).is_some() {
            return false;
        }
        let name = if name.trim().is_empty() {
            email.trim()
        } else {
            name.trim()
        };
        self.vips.insert(key, name.to_string());
        true
    }

    /// Puts `button` on new-mail notifications, or takes it off. The
    /// buttons stay in `Button::ALL` order however they were turned on.
    pub fn show_notification_button(&mut self, button: crate::notify::Button, show: bool) {
        self.notification_buttons = crate::notify::Button::ALL
            .into_iter()
            .filter(|b| {
                if *b == button {
                    show
                } else {
                    self.notification_buttons.contains(b)
                }
            })
            .collect();
    }

    /// Stops offering to translate messages in `language`, or starts again.
    /// The list keeps each code once, in the order they were added.
    pub fn never_translate(&mut self, language: &str, never: bool) {
        let listed = self.never_translate.iter().any(|code| code == language);
        match (never, listed) {
            (true, false) => self.never_translate.push(language.to_string()),
            (false, true) => self.never_translate.retain(|code| code != language),
            _ => {}
        }
    }

    /// Whether the account's send-as addresses are a day old or were
    /// never read.
    pub fn send_as_due(&self, account: &str, now: i64) -> bool {
        self.send_as_checked
            .get(&account.to_lowercase())
            .is_none_or(|at| now.saturating_sub(*at) >= DAY_MILLIS || *at > now)
    }

    /// The name the account sends as from its own address, as Gmail last
    /// reported it. The app shows this without asking Gmail at start.
    pub fn display_name(&self, account: &str) -> Option<String> {
        self.send_as
            .get(&account.to_lowercase())?
            .iter()
            .find(|a| a.email.eq_ignore_ascii_case(account))?
            .name
            .clone()
            .filter(|n| !n.trim().is_empty())
    }

    /// Every address `account` may send from, its own address first when
    /// Gmail reported nothing. Gmail's default comes before the rest.
    pub fn senders(&self, account: &str) -> Vec<crate::compose::SendAsAddress> {
        let stored = self.send_as.get(&account.to_lowercase());
        let mut addresses: Vec<crate::compose::SendAsAddress> = stored.cloned().unwrap_or_default();
        if !addresses
            .iter()
            .any(|a| a.email.eq_ignore_ascii_case(account))
        {
            addresses.insert(
                0,
                crate::compose::SendAsAddress {
                    email: account.to_string(),
                    default: addresses.is_empty(),
                    ..Default::default()
                },
            );
        }
        addresses.sort_by_key(|a| !a.default);
        addresses
    }

    /// Keeps locally configured addresses separate from credentials and server setup.
    pub fn save_sender(
        &mut self,
        account: &str,
        was: Option<&str>,
        mut sender: crate::compose::SendAsAddress,
    ) -> bool {
        sender.email = sender.email.trim().to_string();
        if !crate::compose::sender_address(&sender.email)
            || sender
                .name
                .as_ref()
                .is_some_and(|n| n.contains(['\r', '\n']))
            || was.is_some_and(|old| {
                old.eq_ignore_ascii_case(account) && !sender.email.eq_ignore_ascii_case(account)
            })
        {
            return false;
        }
        let mut senders = self.senders(account);
        if senders.iter().any(|a| {
            a.email.eq_ignore_ascii_case(&sender.email)
                && !was.is_some_and(|old| old.eq_ignore_ascii_case(&a.email))
        }) {
            return false;
        }
        if let Some(old) = was {
            let Some(at) = senders
                .iter()
                .position(|a| a.email.eq_ignore_ascii_case(old))
            else {
                return false;
            };
            senders.remove(at);
        }
        if let Some(old) = was.filter(|old| !old.eq_ignore_ascii_case(&sender.email)) {
            if let Some(text) = self.signatures.get(&old.to_lowercase()).cloned() {
                self.signatures
                    .entry(sender.email.to_lowercase())
                    .or_insert(text);
            }
            if let Some(mode) = self.signature_modes.get(&old.to_lowercase()).copied() {
                self.signature_modes
                    .entry(sender.email.to_lowercase())
                    .or_insert(mode);
            }
        }
        sender.name = sender
            .name
            .map(|n| n.trim().to_string())
            .filter(|n| !n.is_empty());
        if sender.default {
            for other in &mut senders {
                other.default = false;
            }
        }
        senders.push(sender);
        ensure_default(&mut senders, account);
        self.send_as.insert(account.to_lowercase(), senders);
        true
    }

    pub fn remove_sender(&mut self, account: &str, email: &str) {
        if account.eq_ignore_ascii_case(email) {
            return;
        }
        let mut senders = self.senders(account);
        senders.retain(|a| !a.email.eq_ignore_ascii_case(email));
        ensure_default(&mut senders, account);
        self.send_as.insert(account.to_lowercase(), senders);
    }

    pub fn set_signature(&mut self, email: &str, signature: &str) {
        let key = email.to_lowercase();
        if signature.trim().is_empty() {
            // Removing the local text would bring the server's back, so
            // an empty text stays when the server has a signature.
            let theirs = self
                .send_as
                .values()
                .flatten()
                .any(|s| s.email.eq_ignore_ascii_case(email) && !s.signature.is_empty());
            if theirs {
                self.signatures.insert(key, String::new());
            } else {
                self.signatures.remove(&key);
            }
        } else {
            self.signatures
                .insert(key, signature.trim_end().to_string());
        }
    }
}

fn ensure_default(senders: &mut [crate::compose::SendAsAddress], account: &str) {
    if !senders.iter().any(|s| s.default)
        && let Some(own) = senders
            .iter_mut()
            .find(|s| s.email.eq_ignore_ascii_case(account))
    {
        own.default = true;
    }
}

#[cfg(test)]
mod tests {
    // The category bar itself cannot be tested here: the harness gives
    // every test its own thread, GTK refuses a second init from a
    // different one, and `richbuffer` already spends this binary's one
    // GTK test. So what is tested is the setting the bar is built from.
    #[test]
    fn local_senders_keep_defaults_suffixes_and_signatures_across_restarts() {
        use crate::compose::{SendAsAddress, Suffixes};
        let mut settings = Settings::default();
        let own = "user@example.com";
        let extra = SendAsAddress {
            email: "user@second.example".into(),
            name: Some("User".into()),
            default: true,
            suffixes: Suffixes {
                plus: true,
                dot: true,
            },
            ..Default::default()
        };
        assert!(settings.save_sender(own, None, extra.clone()));
        assert_eq!(settings.senders(own)[0], extra);
        assert_eq!(
            settings.senders(own).iter().filter(|s| s.default).count(),
            1
        );
        assert!(
            !settings.save_sender(own, None, extra.clone()),
            "no duplicates"
        );
        assert!(
            !settings.save_sender(own, Some(own), extra.clone()),
            "cannot rename the account address"
        );
        settings.set_signature(&extra.email, "Second domain");
        assert_eq!(
            settings.signature_for(own, "user+Shop@second.example"),
            "Second domain"
        );
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        settings.save(&path).unwrap();
        assert_eq!(Settings::load(&path), settings);
        settings.remove_sender(own, own);
        assert_eq!(settings.senders(own).len(), 2);
        settings.remove_sender(own, &extra.email);
        assert_eq!(settings.senders(own).len(), 1);
        assert!(settings.senders(own)[0].default);
        let legacy: SendAsAddress =
            serde_json::from_str(r#"{"email":"user@example.com"}"#).unwrap();
        assert!(!legacy.suffixes.enabled());
    }

    #[test]
    fn the_inbox_opens_on_everything_until_somebody_says_otherwise() {
        assert_eq!(Settings::default().default_category, Category::All);
    }

    #[test]
    fn choosing_a_category_survives_the_settings_file() {
        for category in Category::ALL {
            let mut settings = Settings::default();
            Change::DefaultCategory(category).apply(&mut settings);
            let written = serde_json::to_string(&settings).expect("settings serialise");
            let read: Settings = serde_json::from_str(&written).expect("and come back");
            assert_eq!(read.default_category, category, "{category:?}");
        }
    }

    #[test]
    fn a_file_from_before_the_calendar_opens_on_mail_and_the_week() {
        let read: Settings = toml::from_str("threading = false\n").expect("an old file reads");
        assert_eq!(
            (read.space, read.calendar_view, read.show_declined_events),
            (Space::Mail, CalendarView::Week, false)
        );
    }

    #[test]
    fn a_file_that_remembers_the_gnome_offer_reads_and_forgets_it() {
        // The event card no longer offers GNOME Online Accounts, so the
        // accounts it asked about need no remembering.
        let old = "threading = false\noffered_to_gnome = [\"dana@example.com\"]\n";
        let read: Settings = toml::from_str(old).expect("an old file reads");
        assert!(!read.threading);
        let written = toml::to_string(&read).expect("settings serialise");
        assert!(!written.contains("offered_to_gnome"), "{written}");
    }

    #[test]
    fn the_list_order_survives_the_settings_file() {
        use mailrs_domain::{ListSort, SortBy};
        let sort = ListSort {
            by: SortBy::Subject,
            reversed: true,
        };
        let mut settings = Settings::default();
        assert!(settings.list_sort.is_default());
        Change::ListSort(sort).apply(&mut settings);
        let written = toml::to_string(&settings).expect("settings serialise");
        let read: Settings = toml::from_str(&written).expect("and come back");
        assert_eq!(read.list_sort, sort);
        let old: Settings = toml::from_str("threading = false\n").expect("an old file reads");
        assert!(old.list_sort.is_default());
    }

    #[test]
    fn the_calendar_choices_survive_the_settings_file() {
        let mut settings = Settings::default();
        Change::Space(Space::Calendar).apply(&mut settings);
        Change::CalendarView(CalendarView::Agenda).apply(&mut settings);
        Change::ShowDeclinedEvents(true).apply(&mut settings);
        let written = toml::to_string(&settings).expect("settings serialise");
        assert!(written.contains("space = \"calendar\""), "{written}");
        let read: Settings = toml::from_str(&written).expect("and come back");
        assert_eq!(
            (read.space, read.calendar_view, read.show_declined_events),
            (Space::Calendar, CalendarView::Agenda, true)
        );
    }

    #[test]
    fn the_categories_redraw_when_the_one_they_open_on_changes() {
        let before = Settings::default();
        let mut after = before.clone();
        after.default_category = Category::Promotions;
        assert!(Effects::between(&before, &after).has(Effect::Categories));
    }

    use super::*;

    #[test]
    fn a_missing_file_gives_defaults() {
        let settings = Settings::load(Path::new("/nonexistent/settings.toml"));
        assert_eq!(settings, Settings::default());
        assert!(settings.threading);
        assert_eq!(settings.mark_read, MarkRead::Immediately);
    }

    #[test]
    fn settings_round_trip_and_tolerate_missing_keys() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        let mut settings = Settings {
            threading: false,
            text_size: TextSize::Large,
            follow_selection_direction: false,
            calendar_clock: CalendarClock::Hour12,
            ..Settings::default()
        };
        settings.set_signature("Me@Example.com", "Dana\n\n");
        settings.save(&path).unwrap();
        let loaded = Settings::load(&path);
        assert_eq!(loaded, settings);
        assert_eq!(loaded.signature("me@example.com"), "Dana");
        std::fs::write(&path, "threading = false\nmark_read = \"after-delay\"\n").unwrap();
        let partial = Settings::load(&path);
        assert!(!partial.threading);
        assert_eq!(partial.mark_read, MarkRead::AfterDelay);
        assert!(partial.follow_selection_direction);
        assert!(partial.notifications, "missing keys take their defaults");
        assert_eq!(partial.calendar_clock, CalendarClock::Automatic);
    }

    #[test]
    fn notification_message_preview_is_opt_in_and_survives_restart() {
        let mut settings: Settings = serde_json::from_str("{}").unwrap();
        assert!(!settings.notification_message_preview);
        assert!(!settings.notification_bold_subject);
        assert_eq!(
            settings.notification_preview_length,
            NotificationPreviewLength::Medium
        );
        Change::NotificationMessagePreview(true).apply(&mut settings);
        Change::NotificationBoldSubject(true).apply(&mut settings);
        Change::NotificationPreviewLength(NotificationPreviewLength::Long).apply(&mut settings);
        let saved = serde_json::to_string(&settings).unwrap();
        let restored: Settings = serde_json::from_str(&saved).unwrap();
        assert!(restored.notification_message_preview);
        assert!(restored.notification_bold_subject);
        assert_eq!(
            restored.notification_preview_length,
            NotificationPreviewLength::Long
        );
    }

    #[test]
    fn the_top_bar_icon_shows_the_count_until_changed_and_survives_restart() {
        let mut settings: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(settings.top_bar_icon, TopBarIcon::WithCount);
        Change::TopBarIcon(TopBarIcon::Hidden).apply(&mut settings);
        let restored: Settings =
            serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
        assert_eq!(restored.top_bar_icon, TopBarIcon::Hidden);
    }

    #[test]
    fn analysis_tools_require_an_explicit_preference() {
        let mut settings: Settings = serde_json::from_str("{}").unwrap();
        assert!(!settings.ai.analysis_tools);
        Change::Ai(AiChange::AnalysisTools(true)).apply(&mut settings);
        let saved = serde_json::to_string(&settings).unwrap();
        let restored: Settings = serde_json::from_str(&saved).unwrap();
        assert!(restored.ai.analysis_tools);
    }

    #[test]
    fn event_reminders_are_on_unless_the_file_says_otherwise() {
        assert!(Settings::default().event_reminders);
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        std::fs::write(&path, "threading = false\n").unwrap();
        assert!(
            Settings::load(&path).event_reminders,
            "a file from before this change"
        );
        std::fs::write(&path, "event_reminders = false\n").unwrap();
        assert!(!Settings::load(&path).event_reminders);
    }

    #[test]
    fn an_always_answer_for_every_skill_command_is_dropped_on_reading() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        std::fs::write(
            &path,
            "assistant_allowed_tools = [\"shell/run_command\", \"mcp:files/files__read\"]\n",
        )
        .unwrap();
        assert_eq!(
            Settings::load(&path).assistant_allowed_tools,
            ["mcp:files/files__read"]
        );
        assert_eq!(
            Settings::open(&path).settings.assistant_allowed_tools,
            ["mcp:files/files__read"]
        );
    }

    #[test]
    fn reasoning_preferences_survive_saving_independently() {
        let settings: Settings = serde_json::from_value(serde_json::json!({
            "ai": {"assistant_reasoning": false, "translation_reasoning": true, "bookings_reasoning": true}
        }))
        .unwrap();
        let saved = toml::to_string(&settings).unwrap();
        let restored: Settings = toml::from_str(&saved).unwrap();
        let restored = serde_json::to_value(restored).unwrap();
        assert_eq!(restored["ai"]["assistant_reasoning"], false);
        assert_eq!(restored["ai"]["translation_reasoning"], true);
        assert_eq!(restored["ai"]["bookings_reasoning"], true);
    }

    #[test]
    fn a_file_from_before_models_per_feature_keeps_every_feature_where_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        std::fs::write(
            &path,
            "[ai]\nprovider = \"local\"\nbase_url = \"http://127.0.0.1:1234/v1\"\n\
             local_model = \"qwen3\"\nanthropic_model = \"claude-opus-5\"\n\
             confirm_actions = false\n",
        )
        .unwrap();
        let ai = Settings::load(&path).ai;
        assert_eq!(
            ai.use_for(Feature::Assistant),
            Use::Model {
                connection: AiProvider::Local,
                model: "qwen3".into()
            }
        );
        assert_eq!(ai.use_for(Feature::Translation), Use::SameAsAssistant);
        assert_eq!(
            ai.resolved(Feature::Translation),
            (AiProvider::Local, "qwen3".to_string())
        );
        // Web search came later, and an older file starts on Claude's own.
        assert_eq!(ai.web_search, WebSearch::Claude);
        assert!(!ai.confirm_actions, "the rest of the section survives");
    }

    #[test]
    fn the_new_connections_survive_the_settings_file_and_old_ones_still_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        let mut settings = Settings::default();
        settings.ai.set_use(
            Feature::Assistant,
            Use::Model {
                connection: AiProvider::Grok,
                model: "grok-4.7".into(),
            },
        );
        settings.ai.api_provider = ApiProvider::Groq;
        settings.ai.set_use(
            Feature::Bookings,
            Use::Model {
                connection: AiProvider::Api,
                model: "llama".into(),
            },
        );
        settings.ai.set_use(
            Feature::Translation,
            Use::Model {
                connection: AiProvider::OpenCode,
                model: "openai/gpt-5.6-luna".into(),
            },
        );
        settings.save(&path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("provider = \"grok\""), "{text}");
        assert!(text.contains("api_provider = \"groq\""), "{text}");
        assert!(text.contains("connection = \"opencode\""), "{text}");
        assert_eq!(Settings::load(&path), settings);
        assert_eq!(settings.ai.model_on(AiProvider::Grok), "grok-4.7");
        assert_eq!(
            settings.ai.use_for(Feature::Bookings),
            Use::Model {
                connection: AiProvider::Api,
                model: "llama".into()
            }
        );
        // A name from an older file keeps its meaning.
        std::fs::write(
            &path,
            "[ai]\nprovider = \"claude-code\"\nclaude_model = \"sonnet\"\n",
        )
        .unwrap();
        let ai = Settings::load(&path).ai;
        assert_eq!(ai.provider, AiProvider::ClaudeCode);
        assert_eq!(ai.api_provider, ApiProvider::OpenAi);
        assert!(ai.cli_models.is_empty());
        // Codex was never released; its name reads as off and the rest loads.
        std::fs::write(
            &path,
            "[ai]\nprovider = \"codex\"\nclaude_model = \"sonnet\"\n",
        )
        .unwrap();
        let ai = Settings::load(&path).ai;
        assert_eq!(ai.provider, AiProvider::Off);
        assert_eq!(ai.claude_model, "sonnet");
    }

    #[test]
    fn a_feature_with_its_own_model_survives_the_settings_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        let mut settings = Settings::default();
        settings.ai.set_use(
            Feature::Assistant,
            Use::Model {
                connection: AiProvider::ClaudeCode,
                model: "sonnet".into(),
            },
        );
        settings.ai.set_use(
            Feature::Translation,
            Use::Model {
                connection: AiProvider::Local,
                model: "gemma-3".into(),
            },
        );
        settings.save(&path).unwrap();
        assert_eq!(Settings::load(&path), settings);
    }

    #[test]
    fn every_feature_has_a_row_offering_every_connection() {
        // The AI page draws one row per entry in Feature::ALL. This match
        // stops compiling when a feature is added, until it is listed.
        for feature in Feature::ALL {
            match feature {
                Feature::Assistant
                | Feature::Translation
                | Feature::Unsubscribe
                | Feature::Bookings => {}
            }
        }
        assert_eq!(Feature::ALL.len(), 4);
        assert_eq!(AiProvider::ALL.len(), 8);
        for feature in Feature::ALL {
            assert!(!feature.label().is_empty());
            assert!(!feature.description().is_empty());
            let choices = feature.choices();
            for connection in AiProvider::ALL {
                assert!(
                    choices.iter().any(|choice| matches!(
                        choice,
                        Use::Model { connection: c, .. } if c == connection
                    )),
                    "{feature:?} offers {connection:?}"
                );
            }
            // Only the assistant has no one to follow.
            assert_eq!(
                choices.first() == Some(&Use::SameAsAssistant),
                feature != Feature::Assistant,
                "{feature:?}"
            );
            // The row shows the choice the settings hold.
            let current = Settings::default().ai.use_for(feature);
            assert!(choices.iter().any(|c| c.same_choice(&current)));
        }
    }

    #[test]
    fn send_as_is_asked_again_only_once_a_day() {
        let mut settings = Settings::default();
        let now = 100 * DAY_MILLIS;
        assert!(settings.send_as_due("Me@example.com", now));
        Change::SendAsAddresses {
            account: "Me@example.com".into(),
            addresses: vec![crate::compose::SendAsAddress {
                email: "me@example.com".into(),
                name: Some("Dana Reis".into()),
                default: true,
                ..Default::default()
            }],
            at: now - DAY_MILLIS / 2,
        }
        .apply_to(&mut settings);
        assert!(!settings.send_as_due("me@example.com", now));
        assert!(settings.send_as_due("me@example.com", now + DAY_MILLIS));
        assert_eq!(
            settings.display_name("ME@example.com").as_deref(),
            Some("Dana Reis")
        );
        assert_eq!(settings.display_name("you@example.com"), None);
    }

    #[test]
    fn signing_in_again_asks_for_send_as_at_once_and_keeps_the_old_list_meanwhile() {
        let mut settings = Settings::default();
        let now = 100 * DAY_MILLIS;
        Change::SendAsAddresses {
            account: "me@example.com".into(),
            addresses: vec![crate::compose::SendAsAddress {
                email: "me@example.com".into(),
                name: Some("Dana Reis".into()),
                default: true,
                ..Default::default()
            }],
            at: now - 60_000,
        }
        .apply_to(&mut settings);
        assert!(!settings.send_as_due("me@example.com", now));
        Change::SignedInAgain {
            account: "Me@Example.com".into(),
        }
        .apply_to(&mut settings);
        assert!(settings.send_as_due("me@example.com", now));
        // Composers open on the old addresses until Gmail answers.
        assert_eq!(
            settings.display_name("me@example.com").as_deref(),
            Some("Dana Reis")
        );
    }

    #[test]
    fn a_broken_file_is_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        std::fs::write(&path, "threading = maybe").unwrap();
        assert_eq!(Settings::load(&path), Settings::default());
    }

    #[test]
    fn choices_map_to_and_from_rows() {
        assert_eq!(
            TextSize::from_index(TextSize::Larger.index()),
            TextSize::Larger
        );
        assert_eq!(MarkRead::from_index(99), MarkRead::Immediately);
        assert_eq!(nearest(&poll_choices(), 45), 0);
        assert_eq!(nearest(&window_choices(), 100), 2);
        assert_eq!(nearest(&window_choices(), 170), 3);
    }

    #[test]
    fn the_window_reaches_two_years_five_years_and_all_mail() {
        let days: Vec<i64> = window_choices().iter().map(|(days, _)| *days).collect();
        assert_eq!(
            days,
            [14, 30, 90, 180, 365, 730, 1825, mailrs_sync::ALL_MAIL]
        );
        assert_eq!(window_choices()[7].1, "All mail");
    }

    #[test]
    fn a_window_value_picks_its_row_and_all_mail_is_furthest() {
        let choices = window_choices();
        assert_eq!(nearest_window(&choices, 0), 7);
        assert_eq!(
            nearest_window(&choices, -1),
            7,
            "any count below one day is all mail"
        );
        assert_eq!(
            nearest_window(&choices, 5),
            0,
            "five days is near two weeks, not all mail"
        );
        assert_eq!(nearest_window(&choices, 800), 5);
        assert_eq!(nearest_window(&choices, 100_000), 6);
    }

    #[test]
    fn all_mail_says_what_it_costs() {
        assert_eq!(
            window_note(mailrs_sync::ALL_MAIL),
            "Every message stays on this computer. A large account takes a lot of disk space and memory, and its older mail downloads in the background."
        );
        assert_eq!(
            window_note(30),
            "Your whole inbox stays. Older mail stays on the server."
        );
    }

    #[test]
    fn a_new_copy_shows_three_buttons_with_reply_among_them() {
        use crate::notify::Button;
        let buttons = Settings::default().notification_buttons;
        assert_eq!(buttons.len(), 3, "GNOME Shell shows no more than three");
        assert!(buttons.contains(&Button::Reply));
        assert!(!buttons.contains(&Button::Archive));
    }

    #[test]
    fn notification_buttons_keep_their_order_however_they_come_on() {
        use crate::notify::Button;
        let mut settings = Settings::default();
        for button in Button::ALL {
            settings.show_notification_button(button, false);
        }
        assert!(settings.notification_buttons.is_empty());
        settings.show_notification_button(Button::Reply, true);
        settings.show_notification_button(Button::Archive, true);
        assert_eq!(
            settings.notification_buttons,
            [Button::Archive, Button::Reply]
        );
        settings.show_notification_button(Button::Archive, true);
        assert_eq!(
            settings.notification_buttons.len(),
            2,
            "turning one on twice lists it once"
        );
    }

    #[test]
    fn accounts_move_within_the_chosen_order() {
        let mut settings = Settings::default();
        let emails = ["a@x.com", "b@x.com", "c@x.com"];
        settings.move_account(&emails, "c@x.com", -1);
        assert_eq!(settings.ordered(&emails), ["a@x.com", "c@x.com", "b@x.com"]);
        settings.move_account(&emails, "a@x.com", -1);
        assert_eq!(settings.ordered(&emails), ["a@x.com", "c@x.com", "b@x.com"]);
        // An account added later goes last.
        assert_eq!(
            settings.ordered(&["d@x.com", "b@x.com", "a@x.com", "c@x.com"]),
            ["a@x.com", "c@x.com", "b@x.com", "d@x.com"]
        );
    }

    #[test]
    fn vips_toggle_by_address_in_any_case() {
        let mut settings = Settings::default();
        assert!(settings.toggle_vip("Ann@Example.com", "Ann Lee"));
        assert!(settings.is_vip("ann@example.com"));
        assert_eq!(settings.vips["ann@example.com"], "Ann Lee");
        assert!(!settings.toggle_vip("ANN@example.com", ""));
        assert!(settings.vips.is_empty());
    }

    #[test]
    fn toolbar_choices_survive_restart_and_old_settings_keep_the_defaults() {
        use crate::toolbar::Slot;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        for toolbar in [
            None,
            Some(vec![]),
            Some(vec![Slot::Print, Slot::Read, Slot::Source]),
        ] {
            let settings = Settings {
                toolbar: toolbar.clone(),
                ..Settings::default()
            };
            settings.save(&path).unwrap();
            assert_eq!(Settings::load(&path).toolbar, toolbar);
        }
        std::fs::write(&path, "threading = true\n").unwrap();
        assert_eq!(Settings::load(&path).toolbar, None);
    }

    #[test]
    fn hidden_addresses_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        let settings = Settings {
            hidden_addresses: vec![mailrs_sync::hidden::HiddenAddress {
                account: "dana@gmail.com".into(),
                address: "dana+kite.fern482@gmail.com".into(),
                note: "Bike shop".into(),
                created: 1_758_000_000_000,
                active: false,
                label_filter: Some("f1".into()),
                trash_filter: Some("f2".into()),
            }],
            ..Settings::default()
        };
        settings.save(&path).unwrap();
        assert_eq!(Settings::load(&path), settings);
    }

    #[test]
    fn hidden_addresses_fill_in_missing_fields() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        std::fs::write(
            &path,
            "[[hidden_addresses]]\naccount = \"a@x.com\"\naddress = \"a+b.c123@x.com\"\ncreated = 5\n",
        )
        .unwrap();
        let loaded = Settings::load(&path);
        let [hidden] = loaded.hidden_addresses.as_slice() else {
            panic!("one address");
        };
        assert!(hidden.active);
        assert_eq!(hidden.note, "");
        assert_eq!(hidden.label_filter, None);
        assert!(Settings::default().hidden_addresses.is_empty());
    }

    #[test]
    fn a_stored_alias_survives_a_save_and_load() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let path = dir.path().join("settings.toml");
        let mut settings = Settings::default();
        settings.send_as.insert(
            "dana@example.com".into(),
            vec![
                crate::compose::SendAsAddress {
                    email: "dana@example.com".into(),
                    name: Some("Dana".into()),
                    signature: "Dana".into(),
                    default: true,
                    ..Default::default()
                },
                crate::compose::SendAsAddress {
                    email: "sales@example.com".into(),
                    name: Some("Sales".into()),
                    signature: "The Sales Desk".into(),
                    default: false,
                    ..Default::default()
                },
            ],
        );
        settings
            .last_sender
            .insert("dana@example.com".into(), "sales@example.com".into());
        settings.save(&path).expect("settings save");
        assert_eq!(Settings::load(&path), settings);
    }

    #[test]
    fn an_account_always_offers_its_own_address_with_gmails_first() {
        let settings = Settings::default();
        let senders = settings.senders("dana@example.com");
        assert_eq!(senders.len(), 1);
        assert_eq!(senders[0].email, "dana@example.com");
        assert!(senders[0].default);
    }

    #[test]
    fn a_written_signature_beats_the_one_gmail_keeps() {
        let mut settings = Settings::default();
        settings.send_as.insert(
            "dana@example.com".into(),
            vec![crate::compose::SendAsAddress {
                email: "sales@example.com".into(),
                signature: "The Sales Desk".into(),
                ..Default::default()
            }],
        );
        assert_eq!(
            settings.signature_for("dana@example.com", "SALES@example.com"),
            "The Sales Desk"
        );
        settings.set_signature("sales@example.com", "Dana, Sales");
        assert_eq!(
            settings.signature_for("dana@example.com", "sales@example.com"),
            "Dana, Sales"
        );
    }

    #[test]
    fn blank_signatures_are_removed() {
        let mut settings = Settings::default();
        settings.set_signature("a@example.com", "Ann");
        settings.set_signature("a@example.com", "   ");
        assert!(settings.signatures.is_empty());
    }

    #[test]
    fn a_demo_keeps_its_preferences_in_its_own_folder() {
        // A demo's preferences must never be the person's own file.
        if std::env::var_os("MAILRS_SETTINGS").is_some() {
            return;
        }
        let folder = tempfile::tempdir().unwrap();
        let path = Settings::path_for(Some(folder.path()));
        assert_eq!(path, folder.path().join("settings.toml"));
        assert_ne!(path, Settings::default_path());
        let settings = Settings {
            software_rendering: true,
            ..Settings::default()
        };
        settings.save(&path).unwrap();
        assert!(Settings::open(&path).settings.software_rendering);
    }

    #[test]
    fn a_view_of_days_survives_a_save_and_a_load() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.toml");
        let mut settings = Settings::default();
        settings.save(&path).unwrap();
        let week = std::fs::read_to_string(&path).unwrap();
        Change::CalendarView(CalendarView::Days(5)).apply(&mut settings);
        settings.save(&path).unwrap();
        let days = std::fs::read_to_string(&path).unwrap();
        // Only the two lines of the view differ, so no other key moved.
        assert_eq!(
            days,
            week.replace("calendar_view = \"week\"", "calendar_view = \"5-days\"")
                .replace("calendar_days = 3", "calendar_days = 5")
        );
        assert_eq!(Settings::load(&path), settings);

        Change::CalendarView(CalendarView::Week).apply(&mut settings);
        settings.save(&path).unwrap();
        assert_eq!(Settings::load(&path).calendar_days, 5);

        std::fs::write(
            &path,
            "calendar_view = \"nonsense\"\ncalendar_days = 7\nshow_declined_events = true\n",
        )
        .unwrap();
        let read = Settings::load(&path);
        assert_eq!(read.calendar_view, CalendarView::Week);
        assert_eq!((read.calendar_days, read.show_declined_events), (7, true));

        for bad in ["6-days", "300-days", "-days"] {
            std::fs::write(&path, format!("calendar_view = \"{bad}\"\n")).unwrap();
            assert_eq!(Settings::load(&path).calendar_view, CalendarView::Days(3));
        }
    }
}
