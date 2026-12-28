//! What one row of the thread list says: the person, the date, the lines
//! of preview, what a screen reader reads, and which marks show. Both the
//! GTK list and the Mac app draw from this, and neither decides any of it.

use chrono::{DateTime, Local};
use mailrs_domain::security::Level;
use mailrs_domain::translate::{fill, gettext};
use mailrs_domain::{FlagColor, ThreadSummary};

use super::places::{Folders, Place};
use crate::booking_words;
use crate::format::{account_color_index, account_label, avatar_hue, initials, relative_date};
use crate::security_words::{self, protection_word};
use crate::settings::Settings;

/// What a row's words depend on besides the row.
pub struct RowContext<'a> {
    pub settings: &'a Settings,
    pub now: DateTime<Local>,
    /// More than one account's mail is in the list, so each row says whose.
    pub several_accounts: bool,
    /// The accounts' folders, for a list whose rows say which one the mail
    /// is in ([`mailrs_sync::Mailbox::shows_folders`]).
    pub folders: Option<&'a Folders>,
}

/// A row's face: the hue its initials sit on, the initials, and the
/// address a photo or a logo is looked up by.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Avatar {
    pub hue: usize,
    pub initials: String,
    pub face_email: Option<String>,
    /// DMARC passed on the account's own server for this row's mail, which
    /// is what a sender's logo stands on ([`crate::logos::passed`]).
    pub dmarc_passed: bool,
}

/// A booking's line on a row: its icon, its kind and its facts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookingLine {
    pub icon: &'static str,
    pub kind: String,
    pub fact: String,
    /// What a screen reader says ahead of the row.
    pub spoken: String,
}

/// Everything a row shows or says, decided.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shown {
    /// Whose face the row shows: the recipient on a row named after who it
    /// went to, else the newest sender.
    pub person: String,
    pub person_email: String,
    /// The sender's name as the row's line shows it.
    pub from: String,
    pub date_words: String,
    pub subject: String,
    /// The preview as one paragraph, or the hour a held row goes at.
    pub snippet: String,
    /// The line the server sends a held row by, under the hour.
    pub note: Option<String>,
    /// How many lines of preview the row has; none means no preview.
    pub snippet_lines: u8,
    pub spoken: String,
    /// None while Show Avatars is off.
    pub avatar: Option<Avatar>,
    pub vip: bool,
    /// Which of the account colors the row's dot has, with several accounts.
    pub account_dot: Option<usize>,
    /// Whose account the dot stands for, by the name the sidebar shows.
    pub account_name: Option<String>,
    /// The wrapper's word, while the marks are on.
    pub protection: Option<String>,
    pub shield: Option<(Level, String)>,
    pub booking: Option<BookingLine>,
    /// The flag's color for a flagged row.
    pub flag: Option<FlagColor>,
    /// The folders the row names, all of them.
    pub places: Vec<Place>,
}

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

/// How many lines of preview a row has room for, out of the `wanted` the
/// settings ask for. A booking's facts take one. So does the line that
/// names a folder, where the preview has two to give; a preview of one
/// line or none keeps it and the row grows.
pub fn preview_lines(wanted: i32, booking: bool, folder: bool) -> i32 {
    (wanted - i32::from(booking) - i32::from(folder && wanted == 2)).max(0)
}

/// `described` with the folders the row names after it.
pub fn with_places(described: String, places: &[Place]) -> String {
    if places.is_empty() {
        return described;
    }
    let names: Vec<&str> = places.iter().map(|p| p.name.as_str()).collect();
    fill(
        &gettext("{row}, in {folders}"),
        &[("row", &described), ("folders", &names.join(", "))],
    )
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

/// Decides what `thread`'s row shows and says.
pub fn shown(thread: &ThreadSummary, context: &RowContext) -> Shown {
    let settings = context.settings;
    let (name, email) = person(thread);
    let outbox = mailrs_sync::mailbox::outbox_id(&thread.id).is_some();
    let brief = thread
        .booking
        .as_deref()
        .filter(|_| settings.show_booking_cards);
    // Queued rows use the preview's space for send times and failures. A
    // booking's facts take one of the preview's lines and show even when
    // the preview is off.
    let wanted = if thread.scheduled || outbox {
        2
    } else {
        settings.preview_lines.count()
    };
    let places = context
        .folders
        .map(|folders| folders.of(thread))
        .unwrap_or_default();
    let lines = preview_lines(wanted, brief.is_some(), !places.is_empty());
    let lines = if thread.snippet.trim().is_empty() {
        0
    } else {
        lines
    };
    let (snippet, note) = match thread.held {
        true => {
            let (when, server) = held_lines(&thread.snippet);
            (when.to_owned(), server.map(str::to_owned))
        }
        false => (one_line(&thread.snippet), None),
    };
    let sender = if thread.from.is_empty() {
        gettext("Unknown sender")
    } else {
        thread.from.clone()
    };
    let said_snippet = match (thread.held, lines) {
        (_, 0) => String::new(),
        (true, _) => fill(
            &gettext("On the server, {lines}"),
            &[("lines", &one_line(&thread.snippet))],
        ),
        (false, _) => thread.snippet.clone(),
    };
    let described = with_protection(
        spoken(
            thread.unread,
            thread.invitation,
            &thread.from,
            &thread.subject,
            &said_snippet,
        ),
        thread,
        settings.show_protection,
    );
    let today = context.now.date_naive();
    let described = match brief {
        Some(brief) => format!("{}, {described}", booking_words::spoken_lead(brief, today)),
        None => described,
    };
    let described = with_places(described, &places);
    let level = security_words::level(thread).filter(|_| settings.show_protection);
    Shown {
        person: name.to_owned(),
        person_email: email.to_owned(),
        from: sender,
        date_words: relative_date(thread.last_message_at, context.now),
        subject: if thread.subject.trim().is_empty() {
            gettext("(no subject)")
        } else {
            thread.subject.clone()
        },
        snippet,
        note,
        snippet_lines: u8::try_from(lines).unwrap_or(0),
        spoken: described,
        avatar: settings.show_avatars.then(|| Avatar {
            hue: avatar_hue(name, email),
            initials: initials(display_name(thread)),
            face_email: (!email.is_empty()).then(|| email.to_lowercase()),
            // The checks are about the newest message. On a row named after
            // who it went to, that message is ours, and says nothing about
            // the recipient's domain.
            dmarc_passed: thread.recipient.is_none() && crate::logos::passed(thread.security),
        }),
        vip: settings.is_vip(email),
        account_dot: context
            .several_accounts
            .then(|| account_color_index(thread.account_id)),
        account_name: context
            .several_accounts
            .then(|| account_label(thread.account_id).full)
            .filter(|name| !name.is_empty()),
        protection: protection_word(thread.protection).filter(|_| settings.show_protection),
        shield: level.map(|level| (level, security_words::details(thread).unwrap_or_default())),
        booking: brief.map(|brief| BookingLine {
            icon: booking_words::icon(brief.tag),
            kind: booking_words::kind_name(brief.tag),
            fact: booking_words::fact_line(brief, today),
            spoken: booking_words::spoken_lead(brief, today),
        }),
        flag: thread
            .starred
            .then(|| thread.flag_color.unwrap_or(FlagColor::Red)),
        places,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use mailrs_domain::security::{Level, Security};
    use mailrs_domain::{Address, FlagColor, Protection, ThreadSummary};

    use crate::settings::{PreviewLines, Settings};

    fn now() -> DateTime<Local> {
        Local.with_ymd_and_hms(2026, 10, 14, 12, 0, 0).unwrap()
    }

    fn context(settings: &Settings, several_accounts: bool) -> RowContext<'_> {
        RowContext {
            settings,
            now: now(),
            several_accounts,
            folders: None,
        }
    }

    fn received() -> ThreadSummary {
        ThreadSummary {
            from: "Ines Duarte".into(),
            from_email: "Ines@Example.org".into(),
            subject: "Rent".into(),
            snippet: "Due\nFriday".into(),
            last_message_at: now().timestamp_millis(),
            ..Default::default()
        }
    }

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
    fn the_folder_line_takes_the_second_preview_line() {
        assert_eq!(preview_lines(2, false, true), 1);
        assert_eq!(preview_lines(2, false, false), 2);
        // A booking's facts and the folder take both.
        assert_eq!(preview_lines(2, true, true), 0);
        // One line or none keeps what it had, and the folder is added.
        assert_eq!(preview_lines(1, false, true), 1);
        assert_eq!(preview_lines(0, false, true), 0);
        assert_eq!(preview_lines(1, true, true), 0);
    }

    #[test]
    fn a_row_shows_and_says_its_folder_in_a_list_that_mixes_them() {
        let listed = [mailrs_domain::Label {
            role: None,
            account_id: 0,
            id: "L".into(),
            name: "Travel".into(),
            kind: mailrs_domain::LabelKind::User,
            color: None,
        }];
        let folders = Folders::new([(0, listed.as_slice(), true)]);
        let settings = Settings::default();
        let mut row = received();
        row.mailboxes = Box::from(["L".to_string()]);
        let quiet = shown(&row, &context(&settings, false));
        assert_eq!((quiet.places.len(), quiet.snippet_lines), (0, 2));
        let mixed = RowContext {
            folders: Some(&folders),
            ..context(&settings, false)
        };
        let filed = shown(&row, &mixed);
        assert_eq!((filed.places.len(), filed.snippet_lines), (1, 1));
        assert!(filed.spoken.ends_with(", in Travel"), "{}", filed.spoken);
    }

    #[test]
    fn a_preview_shows_as_one_paragraph() {
        assert_eq!(one_line("Hi\r\n\r\nSee you\n  soon"), "Hi See you soon");
        assert_eq!(one_line("  plain "), "plain");
    }

    #[test]
    fn a_row_addressed_to_someone_draws_their_face() {
        let theo = Address {
            name: Some("Theo Brandt".into()),
            email: "theo@example.org".into(),
        };
        let sent = ThreadSummary {
            from: "To Theo Brandt".into(),
            from_email: "me@example.org".into(),
            recipient: Some(Box::new(theo)),
            ..Default::default()
        };
        assert_eq!(person(&sent), ("Theo Brandt", "theo@example.org"));
        assert_eq!(display_name(&sent), "Theo Brandt");
        let shown = shown(&sent, &context(&Settings::default(), false));
        assert_eq!(shown.person, "Theo Brandt");
        assert_eq!(shown.person_email, "theo@example.org");
        assert_eq!(shown.avatar.map(|a| a.initials), Some("TB".to_string()));
        let received = received();
        assert_eq!(person(&received), ("Ines Duarte", "Ines@Example.org"));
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
    fn the_spoken_row_says_unread_flagged_and_protection() {
        let mut settings = Settings {
            show_protection: true,
            ..Settings::default()
        };
        let mut row = received();
        row.snippet = "Due Friday".into();
        row.unread = true;
        row.protection = Some(Protection::Encrypted);
        row.security = Some(Security {
            tls: Some(true),
            dkim: None,
            spf: Some(false),
            dmarc: None,
        });
        let said = shown(&row, &context(&settings, false)).spoken;
        assert_eq!(
            said,
            "Unread, Ines Duarte, Rent, Due Friday, Encrypted, A security check failed"
        );
        settings.show_protection = false;
        let quiet = shown(&row, &context(&settings, false)).spoken;
        assert_eq!(quiet, "Unread, Ines Duarte, Rent, Due Friday");
    }

    #[test]
    fn no_subject_and_no_sender_have_words() {
        let row = ThreadSummary::default();
        let shown = shown(&row, &context(&Settings::default(), false));
        assert_eq!(shown.subject, "(no subject)");
        assert_eq!(shown.from, "Unknown sender");
    }

    #[test]
    fn a_vip_is_found_whatever_the_case() {
        let mut settings = Settings::default();
        settings.toggle_vip("ines@example.org", "Ines");
        let row = received();
        assert!(shown(&row, &context(&settings, false)).vip);
        assert!(!shown(&row, &context(&Settings::default(), false)).vip);
    }

    #[test]
    fn the_account_dot_shows_only_with_several_accounts() {
        let settings = Settings::default();
        let row = received();
        assert_eq!(shown(&row, &context(&settings, false)).account_dot, None);
        assert!(shown(&row, &context(&settings, true)).account_dot.is_some());
    }

    #[test]
    fn the_account_dot_names_its_account_as_the_sidebar_does() {
        let settings = Settings::default();
        let row = received();
        crate::format::set_account_labels(crate::format::account_labels(&[(
            row.account_id,
            "me@cdn.example",
            Some("CDN"),
        )]));
        assert_eq!(shown(&row, &context(&settings, false)).account_name, None);
        assert_eq!(
            shown(&row, &context(&settings, true)).account_name.as_deref(),
            Some("CDN")
        );
    }

    #[test]
    fn an_outbox_row_takes_two_snippet_lines() {
        let mut settings = Settings {
            preview_lines: PreviewLines::One,
            ..Settings::default()
        };
        let mut row = received();
        assert_eq!(shown(&row, &context(&settings, false)).snippet_lines, 1);
        row.id = "outbox:7".into();
        assert_eq!(shown(&row, &context(&settings, false)).snippet_lines, 2);
        row.id = "t".into();
        row.scheduled = true;
        assert_eq!(shown(&row, &context(&settings, false)).snippet_lines, 2);
        settings.preview_lines = PreviewLines::None;
        row.scheduled = false;
        assert_eq!(shown(&row, &context(&settings, false)).snippet_lines, 0);
    }

    #[test]
    fn a_held_row_shows_the_hour_and_the_servers_note() {
        let mut row = received();
        row.held = true;
        row.snippet = "Sends Mon 19 Oct at 08:30.\nThe server sends it.".into();
        let shown = shown(&row, &context(&Settings::default(), false));
        assert_eq!(shown.snippet, "Sends Mon 19 Oct at 08:30.");
        assert_eq!(shown.note.as_deref(), Some("The server sends it."));
        assert!(
            shown
                .spoken
                .contains("On the server, Sends Mon 19 Oct at 08:30. The server sends it.")
        );
    }

    #[test]
    fn the_date_reads_in_words_and_follows_the_clock() {
        let settings = Settings::default();
        let mut row = received();
        row.last_message_at = (now() - chrono::Duration::days(1)).timestamp_millis();
        assert_eq!(
            shown(&row, &context(&settings, false)).date_words,
            "Yesterday"
        );
    }

    #[test]
    fn the_flag_color_defaults_to_red_and_the_row_keeps_the_chosen_one() {
        let settings = Settings::default();
        let mut row = received();
        row.starred = true;
        assert_eq!(
            shown(&row, &context(&settings, false)).flag,
            Some(FlagColor::Red)
        );
        row.flag_color = Some(FlagColor::Blue);
        assert_eq!(
            shown(&row, &context(&settings, false)).flag,
            Some(FlagColor::Blue)
        );
        row.starred = false;
        assert_eq!(shown(&row, &context(&settings, false)).flag, None);
    }

    #[test]
    fn the_shield_and_the_lock_follow_show_protection() {
        let mut settings = Settings::default();
        let mut row = received();
        row.protection = Some(Protection::Signed);
        row.security = Some(Security {
            tls: Some(true),
            dkim: Some(mailrs_domain::security::Dkim::Aligned),
            spf: Some(true),
            dmarc: Some(true),
        });
        let off = shown(&row, &context(&settings, false));
        assert!(off.protection.is_none() && off.shield.is_none());
        settings.show_protection = true;
        let on = shown(&row, &context(&settings, false));
        assert_eq!(on.protection.as_deref(), Some("Signed"));
        let (level, details) = on.shield.expect("a shield");
        assert_eq!(level, Level::Full);
        assert!(details.starts_with("Sender checks passed\nTLS: Encrypted"));
    }

    #[test]
    fn an_avatar_says_whether_dmarc_passed_for_its_logo() {
        let settings = Settings::default();
        let mut row = received();
        let face = |row: &ThreadSummary| shown(row, &context(&settings, false)).avatar.unwrap();
        assert!(!face(&row).dmarc_passed, "nothing is known yet");
        row.security = Some(Security {
            dmarc: Some(true),
            ..Security::default()
        });
        assert!(face(&row).dmarc_passed);
        row.security = Some(Security {
            dmarc: Some(false),
            ..Security::default()
        });
        assert!(!face(&row).dmarc_passed);
    }

    #[test]
    fn a_sent_row_never_vouches_for_the_recipients_logo() {
        let settings = Settings::default();
        let mut row = received();
        row.security = Some(Security {
            dmarc: Some(true),
            ..Security::default()
        });
        row.recipient = Some(Box::new(Address {
            name: Some("Theo Brandt".into()),
            email: "theo@example.org".into(),
        }));
        let face = shown(&row, &context(&settings, false)).avatar.unwrap();
        assert_eq!(face.face_email.as_deref(), Some("theo@example.org"));
        assert!(
            !face.dmarc_passed,
            "the checks are about the message that went to them, not their domain"
        );
    }
}
