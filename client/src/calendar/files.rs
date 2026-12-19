//! The files attached to an event: what an upload became, the words a row
//! shows for a file, and what a screen reader hears. Windows draw the
//! rows; the words are here.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use mailrs_domain::calendar::{Attachment, UploadProblem};
use mailrs_domain::translate::{fill, gettext};
use mailrs_sync::{BackendError, Permitted, SyncError};

use super::draft::Draft;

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

/// A file on its way to Drive while an editor is open.
#[derive(Debug, Clone)]
pub struct Upload {
    pub id: u64,
    /// The file as it waits, with its path.
    pub file: Attachment,
    pub size: u64,
    /// The bytes sent so far, which the upload itself counts.
    pub sent: Arc<AtomicU64>,
}

impl Upload {
    /// How far along it is, from 0 to 1, or none while its size is not
    /// known (an empty file has no length to measure against).
    pub fn fraction(&self) -> Option<f64> {
        (self.size > 0)
            .then(|| (self.sent.load(Ordering::SeqCst) as f64 / self.size as f64).min(1.0))
    }
}

/// What a finished upload did to the editor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Finish {
    /// The file is on Drive and linked to the event.
    Linked,
    /// No network: the file waits in the event for the queue.
    Queued,
    /// The account has not granted Drive: ask for it.
    Ask,
    /// It failed, in words to show under the Attachments heading.
    Said(String),
    /// The upload was canceled or handed to the queue, or the editor is
    /// gone: its answer changes nothing.
    Gone,
}

/// The uploads an editor has running. The answer of one that is no longer
/// listed here changes nothing, so a cancel, a Save and a close each end
/// an upload by taking it off the list.
#[derive(Debug, Default)]
pub struct Uploads {
    next: u64,
    running: Vec<Upload>,
}

impl Uploads {
    /// Lists `file` as uploading and answers its number and the counter
    /// the upload adds to.
    pub fn start(&mut self, file: Attachment, size: u64) -> (u64, Arc<AtomicU64>) {
        let id = self.next;
        self.next += 1;
        let sent = Arc::new(AtomicU64::new(0));
        self.running.push(Upload {
            id,
            file,
            size,
            sent: Arc::clone(&sent),
        });
        (id, sent)
    }

    /// Takes upload `id` off the list and puts what became of it in the
    /// draft.
    pub fn finish(&mut self, id: u64, answer: Uploaded, draft: &mut Draft) -> Finish {
        let Some(at) = self.running.iter().position(|u| u.id == id) else {
            return Finish::Gone;
        };
        let upload = self.running.remove(at);
        match answer {
            Uploaded::Done(done) => {
                draft.attach(done);
                Finish::Linked
            }
            Uploaded::Later => {
                draft.attach(upload.file);
                Finish::Queued
            }
            Uploaded::NeedsPermission => Finish::Ask,
            Uploaded::Failed(reason) => Finish::Said(fill(
                &gettext("Could not attach {file}: {reason}"),
                &[("file", &title(&upload.file)), ("reason", &reason)],
            )),
        }
    }

    /// Takes upload `id` off the list, answering whether it was there.
    pub fn cancel(&mut self, id: u64) -> bool {
        let before = self.running.len();
        self.running.retain(|u| u.id != id);
        self.running.len() != before
    }

    /// Takes every running upload off the list and puts each file in the
    /// draft as waiting, for the queue to upload with the event. Answers
    /// the numbers to stop.
    pub fn hand_to_queue(&mut self, draft: &mut Draft) -> Vec<u64> {
        let handed = std::mem::take(&mut self.running);
        let ids = handed.iter().map(|u| u.id).collect();
        for upload in handed {
            draft.attach(upload.file);
        }
        ids
    }

    pub fn running(&self) -> &[Upload] {
        &self.running
    }
}

/// Where a file in the list stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileState {
    /// On Drive, with a link.
    Attached,
    /// Going up now.
    Uploading,
    /// Waiting for the queue, or for the account to grant Drive.
    Waiting,
    /// The queue could not upload it, and says why.
    Failed,
}

/// One row of the Attachments list, in words.
#[derive(Debug, Clone, PartialEq)]
pub struct FileRow {
    pub title: String,
    pub note: Option<String>,
    pub mime: String,
    pub state: FileState,
    /// How far an upload got, from 0 to 1, or -1 while its size is not
    /// known.
    pub sent: f64,
    /// The upload's number, for Cancel.
    pub upload: Option<u64>,
    /// Whether the guests may open it, for a file this app uploaded on an
    /// event with guests. Anything else has no switch.
    pub share: Option<bool>,
    pub share_title: Option<String>,
    pub remove_title: Option<String>,
    pub cancel_title: Option<String>,
    /// For a file waiting on Drive access: what its button says.
    pub grant_title: Option<String>,
    /// Where it opens, once it has a link.
    pub url: Option<String>,
}

/// The rows for the draft's `files` and then the `uploads` still going.
/// A guest, or an account that takes no files, sees them and changes none
/// (`can_attach` false).
pub fn rows(
    files: &[Attachment],
    uploads: &Uploads,
    has_guests: bool,
    can_attach: bool,
) -> Vec<FileRow> {
    let mut rows: Vec<FileRow> = files
        .iter()
        .map(|file| {
            let name = self::title(file);
            let sharing = share_note(file, has_guests).filter(|_| can_attach);
            let state = match (&file.waiting, &file.problem) {
                (None, _) => FileState::Attached,
                (Some(_), Some(UploadProblem::NotFound | UploadProblem::Refused(_))) => {
                    FileState::Failed
                }
                (Some(_), _) => FileState::Waiting,
            };
            FileRow {
                note: match (&sharing, file.waiting.is_none()) {
                    (Some(words), true) => Some(words.clone()),
                    _ => note(file),
                },
                mime: file.mime_type.clone(),
                state,
                sent: 0.0,
                upload: None,
                share: sharing.as_ref().map(|_| file.share == Some(true)),
                share_title: sharing
                    .as_ref()
                    .map(|_| fill(&gettext("Share {file} with the guests"), &[("file", &name)])),
                remove_title: can_attach
                    .then(|| fill(&gettext("Remove {file}"), &[("file", &name)])),
                cancel_title: None,
                grant_title: (file.problem == Some(UploadProblem::NeedsAccess)).then(|| {
                    fill(
                        &gettext("Grant access to upload {file}"),
                        &[("file", &name)],
                    )
                }),
                url: file.link().map(str::to_string),
                title: name,
            }
        })
        .collect();
    rows.extend(uploads.running().iter().map(|upload| {
        let name = title(&upload.file);
        FileRow {
            mime: upload.file.mime_type.clone(),
            state: FileState::Uploading,
            sent: upload.fraction().unwrap_or(-1.0),
            upload: Some(upload.id),
            share: None,
            share_title: None,
            remove_title: None,
            cancel_title: Some(fill(
                &gettext("Cancel upload of {file}"),
                &[("file", &name)],
            )),
            grant_title: None,
            url: None,
            note: None,
            title: name,
        }
    }));
    rows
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

    use crate::calendar::draft::Draft;
    use mailrs_domain::calendar::Calendar;

    fn draft() -> Draft {
        let calendar = Calendar {
            id: "me".into(),
            ..Calendar::default()
        };
        Draft::new(1, &calendar, 0, 3_600_000, chrono_tz::UTC)
    }

    fn waiting(path: &str) -> Attachment {
        Attachment {
            title: "Plan.odp".into(),
            waiting: Some(path.into()),
            share: Some(true),
            ..Attachment::default()
        }
    }

    #[test]
    fn a_canceled_upload_leaves_the_list() {
        let mut uploads = Uploads::default();
        let mut draft = draft();
        let (id, _) = uploads.start(waiting("/home/me/Plan.odp"), 100);
        assert_eq!(uploads.running().len(), 1);
        assert!(uploads.cancel(id));
        assert!(uploads.running().is_empty());
        // The answer that was already on its way changes nothing.
        let late = uploaded(Ok(Permitted::Done(named("Plan.odp", ""))));
        assert_eq!(uploads.finish(id, late, &mut draft), Finish::Gone);
        assert!(draft.attachments.is_empty());
    }

    #[test]
    fn saving_hands_what_still_uploads_to_the_queue() {
        let mut uploads = Uploads::default();
        let mut draft = draft();
        let (id, _) = uploads.start(waiting("/home/me/Plan.odp"), 100);
        assert_eq!(uploads.hand_to_queue(&mut draft), vec![id]);
        assert_eq!(draft.attachments.len(), 1);
        assert_eq!(
            draft.attachments[0].waiting.as_deref(),
            Some("/home/me/Plan.odp")
        );
        assert!(uploads.running().is_empty());
        let late = uploaded(Ok(Permitted::Done(named("Plan.odp", ""))));
        assert_eq!(uploads.finish(id, late, &mut draft), Finish::Gone);
        assert_eq!(draft.attachments.len(), 1, "the file is not linked twice");
    }

    #[test]
    fn an_upload_that_finishes_says_what_it_did() {
        let mut uploads = Uploads::default();
        let mut draft = draft();
        let (done, _) = uploads.start(waiting("/a"), 1);
        let (later, _) = uploads.start(waiting("/b"), 1);
        let (asked, _) = uploads.start(waiting("/c"), 1);
        let (failed, _) = uploads.start(waiting("/d"), 1);
        assert_eq!(
            uploads.finish(done, Uploaded::Done(named("A.pdf", "")), &mut draft),
            Finish::Linked
        );
        assert_eq!(
            uploads.finish(later, Uploaded::Later, &mut draft),
            Finish::Queued
        );
        assert_eq!(
            uploads.finish(asked, Uploaded::NeedsPermission, &mut draft),
            Finish::Ask
        );
        assert_eq!(
            uploads.finish(failed, Uploaded::Failed("too large".into()), &mut draft),
            Finish::Said("Could not attach Plan.odp: too large".into())
        );
        assert_eq!(draft.attachments.len(), 2, "linked, and queued");
    }

    #[test]
    fn a_file_someone_else_attached_has_no_share_switch() {
        let theirs = named("Agenda.pdf", "application/pdf");
        let ours = uploaded_by_us(true);
        let rows = rows(&[theirs, ours], &Uploads::default(), true, true);
        assert_eq!(rows[0].share, None);
        assert_eq!(rows[0].state, FileState::Attached);
        assert_eq!(rows[1].share, Some(true));
        assert_eq!(rows[1].note.as_deref(), Some("Guests can open this file"));
    }

    #[test]
    fn a_guest_sees_the_files_and_changes_none() {
        let rows = rows(&[uploaded_by_us(true)], &Uploads::default(), true, false);
        assert_eq!(rows[0].share, None);
        assert_eq!(rows[0].remove_title, None);
    }

    #[test]
    fn rows_say_where_a_file_stands() {
        let mut uploads = Uploads::default();
        let (id, sent) = uploads.start(waiting("/home/me/Big.odp"), 200);
        sent.store(50, Ordering::SeqCst);
        let files = [
            waiting("/home/me/Plan.odp"),
            stuck(UploadProblem::NotFound),
            stuck(UploadProblem::NeedsAccess),
        ];
        let rows = rows(&files, &uploads, false, true);
        assert_eq!(rows[0].state, FileState::Waiting);
        assert_eq!(rows[1].state, FileState::Failed);
        assert_eq!(rows[2].state, FileState::Waiting);
        assert!(rows[2].grant_title.is_some() && rows[0].grant_title.is_none());
        let going = &rows[3];
        assert_eq!(
            (going.state, going.upload),
            (FileState::Uploading, Some(id))
        );
        assert_eq!(going.sent, 0.25);
        assert_eq!(
            going.cancel_title.as_deref(),
            Some("Cancel upload of Plan.odp")
        );
        let unknown = {
            let mut empty = Uploads::default();
            empty.start(waiting("/x"), 0);
            self::rows(&[], &empty, false, true)
        };
        assert_eq!(
            unknown[0].sent, -1.0,
            "an empty file has no length to measure"
        );
    }
}
