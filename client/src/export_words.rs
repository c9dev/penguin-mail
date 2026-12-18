//! Saving mail out of the app as the files other mail programs read: the
//! name each file gets and what is said about it. The writing is `sync`'s
//! (`MailActions::export_mbox_file`, `export_message`); both frontends ask
//! the person where the file goes and call this for the rest.

use mailrs_domain::translate::{fill, fill_plural, gettext};
use mailrs_domain::{AccountId, EpochMillis};
use mailrs_sync::export::file_name;

use crate::open_thread::OpenThread;

/// A conversation's mbox: `Lunch plans 2026-01-05.mbox`.
pub fn conversation_file(subject: &str, newest: EpochMillis) -> String {
    file_name(subject, newest, "mbox")
}

/// The mbox for several conversations: the one's own name, or its count,
/// dated by the newest.
pub fn selection_file(rows: &[(String, EpochMillis)]) -> String {
    let newest = rows.iter().map(|(_, date)| *date).max().unwrap_or(0);
    match rows {
        [(subject, date)] => file_name(subject, *date, "mbox"),
        _ => {
            let many = fill_plural(
                "{count} conversation",
                "{count} conversations",
                rows.len(),
                &[("count", &rows.len().to_string())],
            );
            file_name(&many, newest, "mbox")
        }
    }
}

/// One message as an `.eml`: its account, its id and the file's name. A
/// message with no subject of its own takes the conversation's.
pub fn message_file(
    open: &OpenThread,
    message_id: Option<&str>,
) -> Option<(AccountId, String, String)> {
    let meta = match message_id {
        Some(id) => open.messages.iter().find(|m| m.id == id)?,
        None => open.messages.last()?,
    };
    let subject = match meta.subject.trim().is_empty() {
        true => open.subject.as_str(),
        false => meta.subject.as_str(),
    };
    Some((
        open.account_id,
        meta.id.clone(),
        file_name(subject, meta.date, "eml"),
    ))
}

/// Said while the file is written.
pub fn exporting_line() -> String {
    gettext("Exporting…")
}

/// Said once the file is written.
pub fn saved_line(file: &str) -> String {
    fill(&gettext("Saved {file}"), &[("file", file)])
}

/// Said when the file could not be written.
pub fn failed_line(reason: &str) -> String {
    fill(
        &gettext("Could not export the mail: {reason}"),
        &[("reason", reason)],
    )
}

/// Said when there is no conversation to export.
pub fn open_first_line() -> String {
    gettext("Open a conversation first")
}

/// Said when an account's mail cannot be reached.
pub fn not_connected_line() -> String {
    gettext("That account is not connected")
}

#[cfg(test)]
mod tests {
    use super::*;
    use mailrs_domain::Target;
    use std::collections::HashMap;

    // 2026-01-05 12:00:00 UTC.
    const DAY: EpochMillis = 1_767_614_400_000;

    #[test]
    fn an_export_of_three_names_its_count_and_date() {
        let rows = [
            ("Lunch".to_string(), DAY),
            ("Dinner".to_string(), DAY + 86_400_000),
            ("Tea".to_string(), DAY - 86_400_000),
        ];
        assert_eq!(selection_file(&rows), "3 conversations 2026-01-06.mbox");
        assert_eq!(selection_file(&rows[..1]), "Lunch 2026-01-05.mbox");
        assert_eq!(
            conversation_file("Lunch plans", DAY),
            "Lunch plans 2026-01-05.mbox"
        );
    }

    fn thread(subjects: &[&str]) -> OpenThread {
        let target = Target {
            account_id: 4,
            thread_id: "t1".into(),
            message_id: None,
        };
        let messages = subjects
            .iter()
            .enumerate()
            .map(|(n, subject)| {
                let mut meta = crate::open_thread::test_meta(&format!("m{n}"));
                meta.subject = (*subject).into();
                meta.date = DAY;
                meta
            })
            .collect();
        OpenThread::new(
            &target,
            "The thread".into(),
            messages,
            HashMap::new(),
            vec![],
        )
    }

    #[test]
    fn a_message_without_a_subject_takes_the_threads() {
        let open = thread(&["Hello", "  "]);
        let (account, id, name) = message_file(&open, None).unwrap();
        assert_eq!((account, id.as_str()), (4, "m1"));
        assert_eq!(name, "The thread 2026-01-05.eml");
        let (_, id, name) = message_file(&open, Some("m0")).unwrap();
        assert_eq!((id.as_str(), name.as_str()), ("m0", "Hello 2026-01-05.eml"));
        assert!(message_file(&open, Some("gone")).is_none());
    }

    #[test]
    fn what_is_said_names_the_file() {
        assert_eq!(saved_line("a.mbox"), "Saved a.mbox");
        assert_eq!(
            failed_line("disk full"),
            "Could not export the mail: disk full"
        );
    }
}
