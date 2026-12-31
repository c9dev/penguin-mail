//! What Preferences says and decides, apart from the toolkit that draws it.
//!
//! The GTK pages and the Mac app's Settings both read their words, their
//! enabled rows and their orderings from here, so neither keeps a copy.

use mailrs_domain::translate::gettext;

use crate::settings::Settings;

pub mod account;
pub mod ai;
pub mod defaults;
pub mod destinations;
pub mod gmail_signature;
pub mod hours;
pub mod keyboard;
pub mod pane;
pub mod privacy;
pub mod protection;
pub mod search;
pub mod space;
pub mod storage;
pub mod typed_servers;

/// The first line of a signature, for the row's subtitle.
pub fn signature_preview(signature: &str) -> String {
    // An HTML signature shows its first line of text, not its first tag.
    let text = match crate::compose::is_html_signature(signature) {
        true => crate::compose::html_to_text(signature),
        false => signature.to_string(),
    };
    text.lines()
        .find(|l| !l.trim().is_empty())
        .map_or_else(|| gettext("No signature"), |l| l.trim().to_string())
}

/// Which of the notification rows can be changed. The rows depend on each
/// other: nothing below the main switch matters while it is off, and the
/// message preview needs the sender and subject line it extends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Notifying {
    /// Show Sender and Subject.
    pub previews: bool,
    /// Show Message Preview.
    pub message_preview: bool,
    /// Bold Subject.
    pub bold_subject: bool,
    /// Message Preview Length.
    pub preview_length: bool,
    /// Only for VIPs.
    pub vips_only: bool,
    /// The Buttons disclosure.
    pub buttons: bool,
}

pub fn notifying(settings: &Settings) -> Notifying {
    let on = settings.notifications;
    let shows = on && settings.notification_previews;
    Notifying {
        previews: on,
        message_preview: shows,
        bold_subject: shows,
        preview_length: shows && settings.notification_message_preview,
        vips_only: on,
        buttons: on,
    }
}

/// The rows that exist on this platform at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rows {
    /// Draw Messages Without the GPU: a WebKitGTK workaround for Linux.
    pub gpu_switch: bool,
    /// Bold Subject: the notification centers of other desktops bold it
    /// themselves.
    pub bold_subject: bool,
}

pub const fn rows() -> Rows {
    Rows {
        gpu_switch: cfg!(target_os = "linux"),
        bold_subject: cfg!(target_os = "macos"),
    }
}

/// One language Never Translate lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NeverRow {
    pub code: String,
    pub name: String,
    pub never: bool,
}

/// Every language the translator knows, by name, with whether the person
/// said never to offer a translation of it.
pub fn never_translate(settings: &Settings) -> Vec<NeverRow> {
    let mut languages: Vec<_> = crate::translation::named_languages().collect();
    languages.sort_by_key(|language| language.name());
    languages
        .into_iter()
        .map(|language| NeverRow {
            code: language.code.to_string(),
            name: language.name(),
            never: settings
                .never_translate
                .iter()
                .any(|never| never == language.code),
        })
        .collect()
}

/// How many recent Inbox messages each account downloads ahead of reading:
/// the value and the words for it.
pub fn prefetch_choices() -> Vec<(i64, String)> {
    vec![
        (0, gettext("Off")),
        (100, gettext("100 messages")),
        (300, gettext("300 messages")),
        (1000, gettext("1,000 messages")),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn message_preview_needs_notifications_and_previews_on() {
        let mut settings = Settings {
            notifications: true,
            notification_previews: true,
            ..Settings::default()
        };
        assert!(notifying(&settings).message_preview);
        settings.notification_previews = false;
        assert!(!notifying(&settings).message_preview);
        assert!(notifying(&settings).previews);
        settings.notifications = false;
        assert!(!notifying(&settings).previews);
        assert!(!notifying(&settings).buttons);
    }

    #[test]
    fn the_preview_length_follows_the_preview_switch() {
        let mut settings = Settings {
            notifications: true,
            notification_previews: true,
            notification_message_preview: false,
            ..Settings::default()
        };
        assert!(!notifying(&settings).preview_length);
        settings.notification_message_preview = true;
        assert!(notifying(&settings).preview_length);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_mac_has_bold_subject_and_no_gpu_switch() {
        assert!(rows().bold_subject);
        assert!(!rows().gpu_switch);
    }

    #[test]
    fn the_downloads_offer_off_and_three_counts() {
        let values: Vec<i64> = prefetch_choices().iter().map(|(v, _)| *v).collect();
        assert_eq!(values, [0, 100, 300, 1000]);
    }

    #[test]
    fn never_translate_sorts_by_name() {
        let rows = never_translate(&Settings::default());
        assert!(!rows.is_empty());
        assert!(rows.windows(2).all(|pair| pair[0].name <= pair[1].name));
    }

    #[test]
    fn never_translate_marks_the_saved_languages() {
        let mut settings = Settings::default();
        let first = never_translate(&settings)[0].code.clone();
        settings.never_translate(&first, true);
        assert!(never_translate(&settings)[0].never);
    }

    #[test]
    fn a_signature_preview_reads_html_as_text_and_skips_blank_lines() {
        assert_eq!(signature_preview("\n\n  Ann \nMore"), "Ann");
        assert_eq!(signature_preview("<p>Ann</p>"), "Ann");
        assert_eq!(signature_preview("  \n"), "No signature");
    }
}
