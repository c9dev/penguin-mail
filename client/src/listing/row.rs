//! What one row of the thread list says: the person, the date, the lines
//! of preview, what a screen reader reads, and which marks show. Both the
//! GTK list and the Mac app draw from this, and neither decides any of it.

use mailrs_domain::translate::{fill, gettext};
use mailrs_domain::ThreadSummary;

use crate::security_words::{self, protection_word};

/// Whose face the row shows, as a name and an address: the recipient on
/// a row named after who its message goes to, else the newest sender.
/// The address keys the colour, the photo and the VIP star.
pub fn person(thread: &ThreadSummary) -> (&str, &str) {
    match thread.recipient.as_deref() {
        Some(to) => (to.display(), &to.email),
        None => (&thread.from, &thread.from_email),
    }
}

/// The name an avatar draws its initials from.
pub fn display_name(thread: &ThreadSummary) -> &str {
    let (name, email) = person(thread);
    if name.trim().is_empty() { email } else { name }
}

/// What the row says out loud. The dot, the bold and the calendar mark
/// are on screen, so the words say them too.
pub fn spoken(
    unread: bool,
    invitation: bool,
    sender: &str,
    subject: &str,
    snippet: &str,
) -> String {
    let pattern = match (unread, invitation) {
        (true, true) => gettext("Unread invitation, {sender}, {subject}, {snippet}"),
        (true, false) => gettext("Unread, {sender}, {subject}, {snippet}"),
        (false, true) => gettext("Invitation, {sender}, {subject}, {snippet}"),
        (false, false) => gettext("{sender}, {subject}, {snippet}"),
    };
    fill(
        &pattern,
        &[
            ("sender", sender),
            ("subject", subject),
            ("snippet", snippet),
        ],
    )
}

/// A held Send Later row's lines: the hour it goes, and under it the line
/// that says the server sends it, when the row has one.
pub fn held_lines(snippet: &str) -> (&str, Option<&str>) {
    match snippet.split_once('\n') {
        Some((when, server)) => (when, Some(server)),
        None => (snippet, None),
    }
}

/// `text` as one paragraph. A label clamps its lines within each
/// paragraph, so a preview that kept the body's line breaks would show
/// every line of it.
pub fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `described` with the wrapper's word and the shield's summary after it
/// while the marks are on.
pub fn with_protection(described: String, thread: &ThreadSummary, on: bool) -> String {
    if !on {
        return described;
    }
    let words = protection_word(thread.protection)
        .into_iter()
        .chain(security_words::level(thread).map(security_words::summary));
    words.fold(described, |text, word| format!("{text}, {word}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_held_row_puts_the_servers_line_under_the_hour() {
        assert_eq!(
            held_lines(
                "Sends Mon 19 Oct at 08:30.\nThe server sends it even if Penguin Mail is closed."
            ),
            (
                "Sends Mon 19 Oct at 08:30.",
                Some("The server sends it even if Penguin Mail is closed.")
            )
        );
        assert_eq!(
            held_lines("The server has not sent this message yet."),
            ("The server has not sent this message yet.", None)
        );
    }

    #[test]
    fn a_preview_shows_as_one_paragraph() {
        assert_eq!(one_line("Hi\r\n\r\nSee you\n  soon"), "Hi See you soon");
        assert_eq!(one_line("  plain "), "plain");
    }

    #[test]
    fn a_row_says_what_its_marks_show() {
        assert_eq!(
            spoken(false, false, "Ann", "Rent", "Due Friday"),
            "Ann, Rent, Due Friday"
        );
        assert_eq!(
            spoken(true, false, "Ann", "Rent", "Due Friday"),
            "Unread, Ann, Rent, Due Friday"
        );
        assert_eq!(
            spoken(false, true, "Priya", "Design review", "Wednesday"),
            "Invitation, Priya, Design review, Wednesday"
        );
        assert_eq!(
            spoken(true, true, "Priya", "Design review", "Wednesday"),
            "Unread invitation, Priya, Design review, Wednesday"
        );
    }

    #[test]
    fn a_row_addressed_to_someone_draws_their_face() {
        let theo = mailrs_domain::Address {
            name: Some("Theo Brandt".into()),
            email: "theo@example.org".into(),
        };
        let sent = mailrs_domain::ThreadSummary {
            from: "To Theo Brandt".into(),
            from_email: "me@example.org".into(),
            recipient: Some(Box::new(theo)),
            ..Default::default()
        };
        assert_eq!(person(&sent), ("Theo Brandt", "theo@example.org"));
        assert_eq!(display_name(&sent), "Theo Brandt");
        let received = mailrs_domain::ThreadSummary {
            from: "Ines Duarte".into(),
            from_email: "ines@example.org".into(),
            ..Default::default()
        };
        assert_eq!(
            person(&received),
            ("Ines Duarte", "ines@example.org")
        );
        assert_eq!(display_name(&received), "Ines Duarte");
    }
}
