//! The records Settings' panes hand to Swift: plain data, built in `client`.

use mailrs_client::preferences::keyboard as keys;
use mailrs_client::preferences::pane;

/// One row of a pane. Swift draws it and hands its `key` back to change it.
#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum PaneRow {
    Switch {
        key: String,
        title: String,
        line: Option<String>,
        on: bool,
        enabled: bool,
    },
    Choice {
        key: String,
        title: String,
        line: Option<String>,
        labels: Vec<String>,
        selected: u32,
        enabled: bool,
    },
}

/// A heading and the rows under it.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct PaneGroup {
    pub title: Option<String>,
    pub description: Option<String>,
    pub rows: Vec<PaneRow>,
}

impl From<pane::Row> for PaneRow {
    fn from(row: pane::Row) -> PaneRow {
        match row {
            pane::Row::Switch {
                key,
                title,
                line,
                on,
                enabled,
            } => PaneRow::Switch {
                key,
                title,
                line,
                on,
                enabled,
            },
            pane::Row::Choice {
                key,
                title,
                line,
                labels,
                selected,
                enabled,
            } => PaneRow::Choice {
                key,
                title,
                line,
                labels,
                selected: u32::try_from(selected).unwrap_or(0),
                enabled,
            },
        }
    }
}

/// Rows the GTK app has that the Mac app goes without, as
/// docs/macos-native.md decides: a list pulled past its top is a GTK
/// gesture, and a Mac checks for mail from the menu and the toolbar.
pub(crate) const NOT_ON_MAC: &[&str] = &["pull-to-refresh"];

pub(crate) fn groups(groups: Vec<pane::Group>) -> Vec<PaneGroup> {
    groups
        .into_iter()
        .map(|g| PaneGroup {
            title: g.title,
            description: g.description,
            rows: g
                .rows
                .into_iter()
                .filter(|row| !NOT_ON_MAC.contains(&row.key()))
                .map(PaneRow::from)
                .collect(),
        })
        .collect()
}

/// The titles of the rows [`NOT_ON_MAC`] leaves out, which a search must
/// not offer either.
pub(crate) fn titles_not_on_mac(panes: &[Vec<pane::Group>]) -> Vec<String> {
    panes
        .iter()
        .flatten()
        .flat_map(|g| &g.rows)
        .filter(|row| NOT_ON_MAC.contains(&row.key()))
        .map(|row| row.title().to_string())
        .collect()
}

/// One language Never Translate lists.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct NeverRowData {
    pub code: String,
    pub name: String,
    pub never: bool,
}

/// One sender whose images load without asking.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ImageSenderRow {
    pub sender: String,
    pub line: String,
    /// The accessible name of the button that stops loading its images.
    pub remove_name: String,
}

/// The senders who may load images.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ImageSenders {
    pub title: String,
    pub summary: String,
    pub remove_tip: String,
    pub rows: Vec<ImageSenderRow>,
}

/// One hour a day may start or end at.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct HourData {
    pub value: u32,
    pub label: String,
}

/// One weekday toggle.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DayData {
    pub initial: String,
    pub name: String,
    pub on: bool,
}

/// The working day.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct WorkingHoursData {
    pub title: String,
    pub words: String,
    pub start: u32,
    pub end: u32,
    pub starts: Vec<HourData>,
    pub ends: Vec<HourData>,
    pub days: Vec<DayData>,
}

/// A saved template in the list.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TemplateRow {
    pub id: i64,
    pub name: String,
    pub summary: String,
    pub edit_name: String,
    pub delete_name: String,
}

/// A template as the editor holds it. `id` is 0 for a new one.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TemplateData {
    pub id: i64,
    pub name: String,
    pub subject: String,
    pub markdown: String,
}

/// What saving a template came to.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum TemplateSaved {
    Saved,
    Problem { line: String },
}

/// The Writing pane's words around the list of templates.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TemplatesWords {
    pub title: String,
    pub description: String,
    pub add: String,
    pub delete_title: String,
    pub delete_body: String,
    pub delete_confirm: String,
}

/// One action on the Keyboard pane.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct KeyRowData {
    pub title: String,
    pub labels: Vec<String>,
    pub changed: bool,
    pub help: String,
    pub record_heading: String,
    pub restore_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct KeySectionData {
    pub title: String,
    pub rows: Vec<KeyRowData>,
}

/// The Keyboard pane.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct KeyboardPane {
    pub preset_title: String,
    pub preset_line: String,
    pub preset_labels: Vec<String>,
    pub preset_selected: u32,
    pub sections: Vec<KeySectionData>,
    pub footer: String,
    pub reset_title: String,
    pub can_reset: bool,
    pub record_body: String,
    pub restore_tip: String,
}

impl From<keys::Pane> for KeyboardPane {
    fn from(pane: keys::Pane) -> KeyboardPane {
        KeyboardPane {
            preset_title: pane.preset_title,
            preset_line: pane.preset_line,
            preset_labels: pane.preset_labels,
            preset_selected: u32::try_from(pane.preset_selected).unwrap_or(0),
            sections: pane
                .sections
                .into_iter()
                .map(|s| KeySectionData {
                    title: s.title,
                    rows: s
                        .rows
                        .into_iter()
                        .map(|r| KeyRowData {
                            title: r.title,
                            labels: r.labels,
                            changed: r.changed,
                            help: r.help,
                            record_heading: r.record_heading,
                            restore_name: r.restore_name,
                        })
                        .collect(),
                })
                .collect(),
            footer: pane.footer,
            reset_title: pane.reset_title,
            can_reset: pane.can_reset,
            record_body: pane.record_body,
            restore_tip: pane.restore_tip,
        }
    }
}

/// A key press as AppKit reports it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct KeyPressData {
    pub key_code: u16,
    pub characters: String,
    pub command: bool,
    pub shift: bool,
    pub option: bool,
    pub control: bool,
}

/// What a recorded key came to.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum KeyPlanData {
    /// The press records nothing: keep listening.
    Ignored,
    /// Escape: close the sheet.
    Cancel,
    /// The key is set (or put back): close the sheet.
    Set,
    /// The key breaks a rule: show these words in the sheet.
    Refused { body: String },
    /// Another action has it: show these words. `can_swap` offers Swap.
    Taken { body: String, can_swap: bool },
}

/// A pane of the Settings window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum PaneKind {
    Accounts,
    Reading,
    Writing,
    Notifications,
    Calendar,
    Appearance,
    Keyboard,
    Sync,
    Rules,
    Ai,
}

/// A thing Settings has that a search found, and the pane it is in.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct SettingsHit {
    pub pane: PaneKind,
    pub title: String,
    pub line: Option<String>,
}
