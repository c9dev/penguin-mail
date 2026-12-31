//! Searching Settings: every row a pane lists, and the headings of the
//! panes whose rows are not plain switches and choices, found by what the
//! person types in their own words.

use mailrs_domain::translate::gettext;
use mailrs_sync::config::SyncConfig;

use super::{ai, keyboard, pane};
use crate::settings::Settings;

/// The pane a hit is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Accounts,
    Reading,
    Privacy,
    Writing,
    Notifications,
    Calendar,
    Appearance,
    Keyboard,
    Sync,
    Storage,
    Rules,
    Ai,
}

/// One thing Settings has, and where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub place: Place,
    pub title: String,
    /// The line under it, which a search also reads.
    pub line: Option<String>,
}

fn rows(place: Place, groups: Vec<pane::Group>, out: &mut Vec<Hit>) {
    for group in groups {
        for row in group.rows {
            let (title, line) = match row {
                pane::Row::Switch { title, line, .. } | pane::Row::Choice { title, line, .. } => {
                    (title, line)
                }
            };
            out.push(Hit { place, title, line });
        }
    }
}

fn heading(place: Place, title: String, out: &mut Vec<Hit>) {
    out.push(Hit {
        place,
        title,
        line: None,
    });
}

/// Everything Settings lists, in the panes' order. `engines` is whether this
/// computer has gpg or gpgsm, which is when Signing and Encryption shows.
pub fn index(settings: &Settings, sync: &SyncConfig, engines: bool, updates: bool) -> Vec<Hit> {
    let mut out = Vec::new();
    for title in [
        gettext("Defaults"),
        gettext("Use Default Account for All Tasks"),
        gettext("Signature"),
        gettext("Addresses You Send From"),
        gettext("Calendar, Contacts and Rules Servers"),
        gettext("Contacts"),
        gettext("Space on the Server"),
        gettext("Show Only Subscribed Folders"),
    ] {
        heading(Place::Accounts, title, &mut out);
    }
    rows(Place::Reading, pane::reading(settings), &mut out);
    rows(Place::Privacy, pane::privacy(settings), &mut out);
    heading(
        Place::Privacy,
        gettext("Senders who may load images"),
        &mut out,
    );
    rows(Place::Writing, pane::writing(settings), &mut out);
    heading(Place::Reading, gettext("Message Actions"), &mut out);
    if engines {
        heading(Place::Writing, gettext("Signing and Encryption"), &mut out);
        heading(Place::Writing, gettext("Your OpenPGP Keys"), &mut out);
        heading(Place::Writing, gettext("Your S/MIME Certificates"), &mut out);
        rows(Place::Writing, pane::protection(settings), &mut out);
    }
    heading(Place::Writing, gettext("Templates"), &mut out);
    rows(Place::Notifications, pane::notifications(settings), &mut out);
    rows(Place::Calendar, pane::calendar(settings), &mut out);
    heading(Place::Calendar, gettext("Working Hours"), &mut out);
    rows(Place::Appearance, pane::appearance(settings), &mut out);
    heading(Place::Appearance, gettext("Holidays"), &mut out);
    heading(Place::Appearance, gettext("Never Translate"), &mut out);
    let keys = keyboard::pane(settings);
    heading(Place::Keyboard, keys.preset_title.clone(), &mut out);
    for section in keys.sections {
        for row in section.rows {
            heading(Place::Keyboard, row.title, &mut out);
        }
    }
    rows(Place::Sync, pane::sync(sync), &mut out);
    heading(Place::Sync, gettext("Start at Login"), &mut out);
    rows(Place::Sync, pane::startup(settings, updates), &mut out);
    heading(Place::Storage, gettext("Space used"), &mut out);
    heading(Place::Storage, gettext("Downloaded files"), &mut out);
    rows(Place::Storage, pane::storage(sync), &mut out);
    let ai_page = ai::page(settings);
    for group in [&ai_page.safety, &ai_page.reasoning] {
        if let Some(title) = &group.title {
            heading(Place::Ai, title.clone(), &mut out);
        }
    }
    heading(Place::Ai, ai_page.conversation.title.clone(), &mut out);
    rows(Place::Ai, ai::rows(settings), &mut out);
    heading(Place::Ai, ai_page.language.title, &mut out);
    heading(Place::Ai, ai_page.allowed.title, &mut out);
    heading(Place::Ai, ai_page.conversation.rounds.title, &mut out);
    heading(Place::Rules, gettext("Rules"), &mut out);
    heading(Place::Rules, gettext("New Rule"), &mut out);
    out
}

/// The hits for `query`: every word of it in the title or the line, the
/// ones with it in the title first. Nothing for an empty query.
pub fn find(index: &[Hit], query: &str) -> Vec<Hit> {
    let words: Vec<String> = query
        .split_whitespace()
        .map(str::to_lowercase)
        .collect();
    if words.is_empty() {
        return Vec::new();
    }
    let mut found: Vec<(bool, &Hit)> = index
        .iter()
        .filter_map(|hit| {
            let title = hit.title.to_lowercase();
            let line = hit.line.as_deref().unwrap_or_default().to_lowercase();
            words
                .iter()
                .all(|w| title.contains(w) || line.contains(w))
                .then(|| (words.iter().all(|w| title.contains(w)), hit))
        })
        .collect();
    // Stable, so each group keeps the panes' order.
    found.sort_by_key(|(in_title, _)| !*in_title);
    found.into_iter().map(|(_, hit)| hit.clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> Vec<Hit> {
        index(&Settings::default(), &SyncConfig::default(), false, false)
    }

    #[test]
    fn the_signing_group_is_found_only_where_an_engine_exists() {
        let none = find(&all(), "encrypt when");
        assert!(none.is_empty());
        let with = index(&Settings::default(), &SyncConfig::default(), true, false);
        let hits = find(&with, "encrypt when");
        assert_eq!(hits[0].place, Place::Writing);
        assert_eq!(hits[0].title, "Encrypt When I Can");
        assert_eq!(find(&with, "openpgp keys")[0].title, "Your OpenPGP Keys");
        assert_eq!(find(&with, "signing and")[0].title, "Signing and Encryption");
    }

    #[test]
    fn a_title_is_found_in_its_pane() {
        let hits = find(&all(), "undo send");
        assert_eq!(hits[0].place, Place::Writing);
        assert_eq!(hits[0].title, "Undo Send");
    }

    #[test]
    fn a_word_in_a_line_finds_the_row_after_the_titles() {
        let hits = find(&all(), "touchpad");
        assert!(hits.iter().any(|h| h.title == "Pull to Check for Mail"));
        let mixed = find(&all(), "inbox");
        let first_line_only = mixed
            .iter()
            .position(|h| !h.title.to_lowercase().contains("inbox"));
        let last_title = mixed
            .iter()
            .rposition(|h| h.title.to_lowercase().contains("inbox"));
        if let (Some(line), Some(title)) = (first_line_only, last_title) {
            assert!(title < line, "titles come first");
        }
    }

    #[test]
    fn every_word_must_match_and_case_does_not() {
        let lower = find(&all(), "bold");
        assert!(!lower.is_empty());
        assert_eq!(find(&all(), "BOLD"), lower);
        // "Always Bold Senders" is the only bold row that says "always"; the
        // Mac's "Bold Subject" row is not on Linux, so "senders" alone would
        // match every bold row there.
        assert!(find(&all(), "bold always").len() < lower.len());
        assert!(find(&all(), "zzzz nothing").is_empty());
        assert!(find(&all(), "   ").is_empty());
        assert!(find(&all(), "").is_empty());
    }

    #[test]
    fn settings_search_finds_ask_before_acting() {
        let hits = find(&all(), "ask before acting");
        assert_eq!(hits[0].place, Place::Ai);
        assert_eq!(hits[0].title, "Ask Before Acting");
        assert_eq!(find(&all(), "reasoning")[0].place, Place::Ai);
        assert_eq!(find(&all(), "ai language")[0].title, "AI Language");
        assert_eq!(find(&all(), "always allowed")[0].title, "Always Allowed");
        assert_eq!(find(&all(), "requests per answer")[0].place, Place::Ai);
    }

    #[test]
    fn the_keyboard_rules_and_accounts_panes_are_searchable() {
        let hits = find(&all(), "archive");
        assert!(hits.iter().any(|h| h.place == Place::Keyboard));
        assert!(find(&all(), "signature").iter().any(|h| h.place == Place::Accounts));
        assert!(find(&all(), "new rule").iter().any(|h| h.place == Place::Rules));
        assert!(find(&all(), "templates").iter().any(|h| h.place == Place::Writing));
    }
}
