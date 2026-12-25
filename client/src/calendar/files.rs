//! The files attached to an event: what an upload became, the words a row
//! shows for a file, and what a screen reader hears. Windows draw the
//! rows; the words are here.

use mailrs_domain::calendar::{Attachment, UploadProblem};
use mailrs_domain::translate::{fill, gettext};
use mailrs_sync::{BackendError, Permitted, SyncError};

/// What became of a file the editor tried to upload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Uploaded {
    /// On Drive, linked.
    Done(Attachment),
    /// The account has not granted Drive.
    NeedsPermission,
    /// The network or the rate limit stopped it: the file stays waiting,
    /// and the queue uploads it with the event.
    Later,
    /// Anything else, in words to show.
    Failed(String),
}

/// The editor's reading of an upload's answer.
pub fn uploaded(answer: Result<Permitted<Attachment>, SyncError>) -> Uploaded {
    match answer {
        Ok(Permitted::Done(file)) => Uploaded::Done(file),
        Ok(Permitted::NeedsPermission) | Err(SyncError::Backend(BackendError::NeedsPermission)) => {
            Uploaded::NeedsPermission
        }
        Err(SyncError::Backend(err)) if err.is_transient() => Uploaded::Later,
        Err(err) => Uploaded::Failed(err.to_string()),
    }
}

/// The words a row shows for `file`: its title, or the name of the file it
/// waits to upload, or a stand-in when neither says anything.
pub fn title(file: &Attachment) -> String {
    let title = file.title.trim();
    if !title.is_empty() {
        return title.to_string();
    }
    file.waiting
        .as_deref()
        .and_then(|path| std::path::Path::new(path).file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| gettext("Untitled file"))
}

/// The second line of a row for a file still waiting to upload: when it
/// goes, or why it did not. `None` for a file on Drive.
pub fn note(file: &Attachment) -> Option<String> {
    file.waiting.as_ref()?;
    Some(match &file.problem {
        None => gettext("Uploads when you are back online"),
        Some(UploadProblem::NeedsAccess) => gettext("Waiting for access"),
        Some(UploadProblem::NotFound) => gettext("File not found"),
        Some(UploadProblem::Refused(reason)) => fill(
            &gettext("Could not upload: {reason}"),
            &[("reason", reason)],
        ),
    })
}

/// Whether the event's guests can open `file`, for a file the app uploaded
/// on an event with guests. `None` otherwise.
pub fn share_note(file: &Attachment, has_guests: bool) -> Option<String> {
    match (file.share, has_guests) {
        (Some(true), true) => Some(gettext("Guests can open this file")),
        (Some(false), true) => Some(gettext("Not shared with the guests")),
        _ => None,
    }
}

/// The words a screen reader hears for a row that opens `file`.
pub fn open_words(file: &Attachment) -> String {
    fill(
        &gettext("Open {file} in the browser"),
        &[("file", &title(file))],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(title: &str, mime: &str) -> Attachment {
        Attachment {
            title: title.into(),
            file_url: "https://drive.google.com/file/d/1/view".into(),
            mime_type: mime.into(),
            ..Attachment::default()
        }
    }

    #[test]
    fn a_row_shows_the_files_title() {
        assert_eq!(
            title(&named("  Agenda.pdf ", "application/pdf")),
            "Agenda.pdf"
        );
    }

    #[test]
    fn a_waiting_file_without_a_title_shows_its_file_name() {
        let waiting = Attachment {
            waiting: Some("/home/me/Slides/Plan.odp".into()),
            ..Attachment::default()
        };
        assert_eq!(title(&waiting), "Plan.odp");
    }

    #[test]
    fn a_file_with_no_name_at_all_says_so() {
        assert_eq!(title(&Attachment::default()), "Untitled file");
    }

    #[test]
    fn an_upload_that_went_through_is_linked() {
        let file = named("Agenda.pdf", "application/pdf");
        assert_eq!(
            uploaded(Ok(Permitted::Done(file.clone()))),
            Uploaded::Done(file)
        );
    }

    #[test]
    fn an_upload_without_a_network_waits_for_the_queue() {
        let offline = SyncError::Backend(BackendError::Offline("no route".into()));
        assert_eq!(uploaded(Err(offline)), Uploaded::Later);
        let limited = SyncError::Backend(BackendError::RateLimited(None));
        assert_eq!(uploaded(Err(limited)), Uploaded::Later);
    }

    #[test]
    fn an_upload_without_drive_asks_for_it() {
        assert_eq!(
            uploaded(Ok(Permitted::NeedsPermission)),
            Uploaded::NeedsPermission
        );
    }

    #[test]
    fn a_refused_upload_says_why() {
        let refused = SyncError::Backend(BackendError::Refused("the file is too large".into()));
        assert_eq!(
            uploaded(Err(refused)),
            Uploaded::Failed("refused: the file is too large".into())
        );
    }

    fn stuck(problem: UploadProblem) -> Attachment {
        Attachment {
            waiting: Some("/home/me/Plan.odp".into()),
            problem: Some(problem),
            ..named("Plan.odp", "")
        }
    }

    #[test]
    fn a_file_waiting_for_drive_access_says_so() {
        assert_eq!(
            note(&stuck(UploadProblem::NeedsAccess)).as_deref(),
            Some("Waiting for access")
        );
    }

    #[test]
    fn a_file_that_moved_says_it_is_not_found() {
        assert_eq!(
            note(&stuck(UploadProblem::NotFound)).as_deref(),
            Some("File not found")
        );
    }

    #[test]
    fn a_file_drive_refused_says_why() {
        let refused = stuck(UploadProblem::Refused("the file is too large".into()));
        assert_eq!(
            note(&refused).as_deref(),
            Some("Could not upload: the file is too large")
        );
    }

    fn uploaded_by_us(share: bool) -> Attachment {
        Attachment {
            share: Some(share),
            file_id: "1abc".into(),
            ..named("Plan.odp", "")
        }
    }

    #[test]
    fn a_shared_file_tells_the_organizer_the_guests_can_open_it() {
        assert_eq!(
            share_note(&uploaded_by_us(true), true).as_deref(),
            Some("Guests can open this file")
        );
    }

    #[test]
    fn an_unshared_file_says_the_guests_cannot() {
        assert_eq!(
            share_note(&uploaded_by_us(false), true).as_deref(),
            Some("Not shared with the guests")
        );
    }

    #[test]
    fn sharing_says_nothing_without_guests_or_for_someone_elses_file() {
        assert_eq!(share_note(&uploaded_by_us(true), false), None);
        assert_eq!(share_note(&named("Plan.odp", ""), true), None);
    }

    #[test]
    fn a_file_on_drive_has_no_second_line() {
        assert_eq!(note(&named("Agenda.pdf", "application/pdf")), None);
    }

    #[test]
    fn a_waiting_file_says_when_it_uploads() {
        let waiting = Attachment {
            waiting: Some("/home/me/Plan.odp".into()),
            ..named("Plan.odp", "")
        };
        assert_eq!(
            note(&waiting).as_deref(),
            Some("Uploads when you are back online")
        );
    }

    // ---- Uploads and rows ----

}
