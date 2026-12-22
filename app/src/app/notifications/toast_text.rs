//! The two strings a Windows toast takes from the app's own text, kept
//! apart from the WinRT calls so a test on any system can read them.

use sha2::{Digest, Sha256};

/// The longest tag WinRT accepts on a toast: 64 characters.
const MOST_TAG: usize = 64;

/// A toast tag for the notification `id`. A reminder's id names the
/// account, calendar, event, start and lead time, which runs past 64
/// characters for a Google or an Outlook calendar, and `SetTag` then
/// fails and the toast never shows. The hash is the same for the same id,
/// so `withdraw` finds the toast again, and 32 hex digits keep two ids
/// apart.
pub(super) fn toast_tag(id: &str) -> String {
    let digest = Sha256::digest(id.as_bytes());
    let tag: String = digest.iter().map(|b| format!("{b:02x}")).take(16).collect();
    debug_assert!(tag.len() <= MOST_TAG);
    tag
}

/// XML text or an attribute value, with its five escapes. XML 1.0 refuses
/// most control characters even escaped, and `LoadXml` then fails and the
/// toast is dropped, so each becomes a space.
pub(super) fn escaped(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '&' => "&amp;".to_string(),
            '<' => "&lt;".to_string(),
            '>' => "&gt;".to_string(),
            '"' => "&quot;".to_string(),
            '\'' => "&apos;".to_string(),
            '\t' | '\n' | '\r' => c.to_string(),
            c if c < ' ' || c == '\u{fffe}' || c == '\u{ffff}' => " ".to_string(),
            c => c.to_string(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_google_reminders_tag_fits_and_differs_from_the_next_one() {
        let id = |minutes| {
            format!(
                "event-reminder/12/family12345678901234567890@group.calendar.google.com/\
                 abcdefghijklmnopqrstuvwxyz0123/1767225600000/{minutes}"
            )
        };
        assert!(id(10).len() > MOST_TAG);
        let (ten, thirty) = (toast_tag(&id(10)), toast_tag(&id(30)));
        assert!(ten.chars().count() <= MOST_TAG);
        assert_ne!(ten, thirty);
        assert_eq!(ten, toast_tag(&id(10)), "withdraw finds the same tag");
    }

    #[test]
    fn a_control_character_in_a_subject_becomes_a_space() {
        let text = escaped("a\u{1}b\u{ffff}c <&>\n");
        assert_eq!(text, "a b c &lt;&amp;&gt;\n");
        assert!(
            text.chars()
                .all(|c| matches!(c, '\t' | '\n' | '\r') || c >= ' ')
        );
    }
}
