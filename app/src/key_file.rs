//! Reading the key file a person picked or dropped for their own Google
//! project, through GIO. The setup's steps and words are
//! `mailrs_client::own_project`.

use gtk::{gio, glib, prelude::*};
use mailrs_sync::sign_in::own_client::{FILE_LIMIT, FileProblem, OwnClient, read_file};

/// The client in the key `file` holds. Reads at most one byte past
/// [`FILE_LIMIT`], so a large file is refused without being read whole.
pub async fn read_key_file(file: &gio::File) -> Result<OwnClient, FileProblem> {
    let bytes = read_head(file, FILE_LIMIT + 1).await.map_err(|err| {
        tracing::info!(error = %err, "could not read the key file");
        FileProblem::Unreadable
    })?;
    read_file(&bytes)
}

/// The first `limit` bytes of `file`, or all of a shorter one.
async fn read_head(file: &gio::File, limit: usize) -> Result<Vec<u8>, glib::Error> {
    let stream = file.read_future(glib::Priority::DEFAULT).await?;
    let mut bytes = Vec::new();
    while bytes.len() < limit {
        let chunk = stream
            .read_bytes_future(limit - bytes.len(), glib::Priority::DEFAULT)
            .await?;
        if chunk.is_empty() {
            break;
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use mailrs_client::own_project::{Step, words};

    use super::*;

    const DESKTOP_KEY: &str = r#"{"installed":{"client_id":"123-abc.apps.googleusercontent.com","project_id":"penguin-mail-4711","client_secret":"GOCSPX-abc"}}"#;

    #[test]
    fn a_key_file_reads_into_its_client() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("client_secret.json");
        std::fs::write(&path, DESKTOP_KEY).unwrap();
        let file = gtk::gio::File::for_path(&path);
        let read = gtk::glib::MainContext::new().block_on(read_key_file(&file));
        let Ok(own) = read else {
            panic!("the key file did not read");
        };
        assert_eq!(own.id(), "123-abc.apps.googleusercontent.com");
        assert_eq!(own.project_id(), Some("penguin-mail-4711"));
    }

    #[test]
    fn a_large_file_is_never_read_whole() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("big.json");
        // A valid key followed by spaces past the limit: read whole, it
        // would parse.
        let mut big = DESKTOP_KEY.to_string();
        big.push_str(&" ".repeat(FILE_LIMIT * 2));
        std::fs::write(&path, big).unwrap();
        let file = gtk::gio::File::for_path(&path);
        let head = gtk::glib::MainContext::new().block_on(read_head(&file, FILE_LIMIT + 1));
        assert_eq!(head.map(|bytes| bytes.len()).ok(), Some(FILE_LIMIT + 1));
        let read = gtk::glib::MainContext::new().block_on(read_key_file(&file));
        assert_eq!(read.err(), Some(FileProblem::NotTheFile));
    }

    #[test]
    fn a_file_that_cannot_be_read_says_so() {
        let file = gtk::gio::File::for_path("/nonexistent/penguin/key.json");
        let read = gtk::glib::MainContext::new().block_on(read_key_file(&file));
        assert_eq!(read.err(), Some(FileProblem::Unreadable));
    }

    #[test]
    fn every_checklist_item_is_valid_markup() {
        let all = [
            Step::Intro,
            Step::Project,
            Step::Apis,
            Step::Screen,
            Step::Publish,
            Step::Key,
            Step::File,
            Step::Warning,
        ];
        for step in all {
            for item in words(step).checklist {
                assert!(
                    gtk::pango::parse_markup(&item, '\0').is_ok(),
                    "{step:?}: {item}"
                );
            }
        }
    }
}
