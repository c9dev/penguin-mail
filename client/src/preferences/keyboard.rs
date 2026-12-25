//! The Keyboard pane: the rows, the words around recording a key, and
//! what a recorded key comes to.

use mailrs_domain::translate::{fill, gettext};

use crate::settings::{Change, Choice, Settings, ShortcutOverride};
use crate::shortcuts::edit::{self, Keymap, Plan, Row, Slot};
use crate::shortcuts::mac::{Press, Recording, recording};

/// One action and the keys it answers to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyRow {
    pub title: String,
    /// Each key as a person reads it ("⌘⇧N", "E", "#"), or "Not Set".
    pub labels: Vec<String>,
    pub changed: bool,
    /// What a screen reader says for the row.
    pub help: String,
    /// The heading of the recording sheet.
    pub record_heading: String,
    /// The name of the Restore Default Key button.
    pub restore_name: String,
}

/// A heading and the actions under it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeySection {
    pub title: String,
    pub rows: Vec<KeyRow>,
}

/// The whole pane.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pane {
    pub preset_title: String,
    pub preset_line: String,
    pub preset_labels: Vec<String>,
    pub preset_selected: usize,
    pub sections: Vec<KeySection>,
    pub footer: String,
    pub reset_title: String,
    pub can_reset: bool,
    /// What the recording sheet says before a key is pressed.
    pub record_body: String,
    pub restore_tip: String,
}

/// The rows as the pane numbers them: one list in the pane's order, so a
/// row's number says which action it is.
fn rows(settings: &Settings) -> Vec<Row> {
    edit::rows(&Keymap::of(settings.shortcut_preset, &settings.shortcuts))
}

pub fn pane(settings: &Settings) -> Pane {
    let mut sections: Vec<KeySection> = Vec::new();
    for row in rows(settings) {
        if sections.last().is_none_or(|s| s.title != row.section) {
            sections.push(KeySection {
                title: row.section.clone(),
                rows: Vec::new(),
            });
        }
        let now = row.labels.join(", ");
        let key = KeyRow {
            help: fill(
                &gettext("Press to choose a new key. Now {key}."),
                &[("key", &now)],
            ),
            record_heading: fill(
                &gettext("Press a Key for {action}"),
                &[("action", &row.title)],
            ),
            restore_name: fill(
                &gettext("Restore the default key for {action}"),
                &[("action", &row.title)],
            ),
            title: row.title,
            labels: row.labels,
            changed: row.changed,
        };
        if let Some(section) = sections.last_mut() {
            section.rows.push(key);
        }
    }
    Pane {
        preset_title: gettext("Start From"),
        preset_line: gettext("Gmail uses its single-letter keys where the app has the action"),
        preset_labels: crate::settings::ShortcutPreset::ALL
            .iter()
            .map(|p| p.label())
            .collect(),
        preset_selected: settings.shortcut_preset.index() as usize,
        sections,
        footer: gettext(
            "The composer, the calendar, and the mailbox and flag numbers keep their keys. Keyboard Shortcuts lists every key.",
        ),
        reset_title: gettext("Reset All Keys"),
        can_reset: !settings.shortcuts.is_empty(),
        record_body: gettext(
            "Press the key or combination you want. Escape cancels and Backspace restores the default.",
        ),
        restore_tip: gettext("Restore Default Key"),
    }
}

/// What a recorded key comes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Recorded {
    /// The press records nothing, such as a modifier alone.
    Ignored,
    /// Escape: stop recording.
    Cancel,
    /// The key is set, or Backspace put the default back: this is the
    /// list to save.
    Set(Vec<ShortcutOverride>),
    /// The key would break a rule, in words.
    Refused(String),
    /// Another action has the key, in words. `swap` is the list that
    /// swaps the two keys, when they can be.
    Taken {
        body: String,
        swap: Option<Vec<ShortcutOverride>>,
    },
}

/// What pressing `press` while recording for row `number` does.
pub fn record(settings: &Settings, number: usize, press: &Press) -> Recorded {
    let all = rows(settings);
    let Some(row) = all.get(number) else {
        return Recorded::Ignored;
    };
    let slots: &[Slot] = &row.slots;
    let chord = match recording(press) {
        None => return Recorded::Ignored,
        Some(Recording::Cancel) => return Recorded::Cancel,
        Some(Recording::Restore) => {
            return Recorded::Set(edit::reset(&settings.shortcuts, slots));
        }
        Some(Recording::Chord(chord)) => chord,
    };
    match edit::plan(settings.shortcut_preset, &settings.shortcuts, slots, &chord) {
        None => Recorded::Ignored,
        Some(Plan::Set(list)) => Recorded::Set(list),
        Some(Plan::Refused(reason)) => Recorded::Refused(reason.words()),
        Some(Plan::Taken { by, swap }) => {
            let pair = [("key", chord.label()), ("action", by)];
            let pair: Vec<(&str, &str)> = pair.iter().map(|(k, v)| (*k, v.as_str())).collect();
            Recorded::Taken {
                body: match swap {
                    Some(_) => fill(
                        &gettext("{key} already runs {action}. Swap the two keys?"),
                        &pair,
                    ),
                    None => fill(
                        &gettext("{key} already runs {action}, which cannot take another key."),
                        &pair,
                    ),
                },
                swap,
            }
        }
    }
}

/// The change that puts row `number` back on its default keys.
pub fn restore(settings: &Settings, number: usize) -> Option<Change> {
    let all = rows(settings);
    let row = all.get(number)?;
    Some(Change::Shortcuts(edit::reset(&settings.shortcuts, &row.slots)))
}

/// The change that sets every key back.
pub fn reset_all() -> Change {
    Change::Shortcuts(Vec::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(key_code: u16, characters: &str, command: bool) -> Press {
        Press {
            key_code,
            characters: characters.into(),
            command,
            shift: false,
            option: false,
            control: false,
        }
    }

    fn row_of(settings: &Settings, title: &str) -> usize {
        rows(settings).iter().position(|r| r.title == title).unwrap()
    }

    #[test]
    fn the_pane_groups_rows_under_the_dialogs_sections() {
        let pane = pane(&Settings::default());
        assert!(pane.sections.len() >= 2);
        assert!(pane.sections.iter().all(|s| !s.rows.is_empty()));
        assert!(!pane.can_reset);
        assert_eq!(pane.preset_selected, 0);
    }

    #[test]
    fn recording_a_free_key_sets_it_and_the_default_leaves_the_list() {
        let settings = Settings::default();
        let archive = rows(&settings)
            .iter()
            .position(|r| r.slots.iter().any(|s| s.action == "win.archive"))
            .unwrap();
        let Recorded::Set(list) = record(&settings, archive, &press(16, "y", false)) else {
            panic!("a plain letter sets a letter key");
        };
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].trigger, "y");
    }

    #[test]
    fn plain_escape_cancels_and_plain_backspace_restores() {
        let mut settings = Settings::default();
        let archive = rows(&settings)
            .iter()
            .position(|r| r.slots.iter().any(|s| s.action == "win.archive"))
            .unwrap();
        assert_eq!(record(&settings, archive, &press(53, "\u{1b}", false)), Recorded::Cancel);
        let Recorded::Set(list) = record(&settings, archive, &press(16, "y", false)) else {
            panic!()
        };
        settings.shortcuts = list;
        assert_eq!(
            record(&settings, archive, &press(51, "\u{7f}", false)),
            Recorded::Set(Vec::new())
        );
    }

    #[test]
    fn a_taken_key_names_the_action_and_offers_a_swap_when_it_can() {
        let settings = Settings::default();
        let archive = rows(&settings)
            .iter()
            .position(|r| r.slots.iter().any(|s| s.action == "win.archive"))
            .unwrap();
        // `r` is Reply's key.
        match record(&settings, archive, &press(15, "r", false)) {
            Recorded::Taken { body, swap } => {
                assert!(body.contains("already runs"), "{body}");
                assert!(swap.is_some());
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_key_that_navigates_is_refused_in_words() {
        let settings = Settings::default();
        let archive = row_of(&settings, &rows(&settings)[0].title);
        match record(&settings, archive, &press(125, "\u{f701}", false)) {
            Recorded::Refused(words) => assert!(!words.is_empty()),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_modifier_alone_records_nothing_and_a_missing_row_too() {
        let settings = Settings::default();
        assert_eq!(record(&settings, 0, &press(0, "", false)), Recorded::Ignored);
        assert_eq!(record(&settings, 9999, &press(16, "y", false)), Recorded::Ignored);
    }

    #[test]
    fn restoring_one_row_and_all_rows_make_changes() {
        let settings = Settings::default();
        assert!(restore(&settings, 0).is_some());
        assert!(restore(&settings, 9999).is_none());
        assert!(matches!(reset_all(), Change::Shortcuts(list) if list.is_empty()));
    }
}
