//! What an attachment row does, apart from drawing it: which file a row
//! names, where the bytes of it come from, how a saved file is named, and
//! the words that say how saving went.
//!
//! Both frontends call this. The GTK window shows a picture in a window of
//! its own and the Mac app hands the scratch file to Quick Look, but the
//! routing, the names and the toasts are the same. [`scratch`] keeps the
//! private copies a preview needs, and [`thumbnails`] fetches the small
//! pictures on the rows and leaves the shrinking to the frontend.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use futures::future::LocalBoxFuture;
#[cfg(test)]
use mailrs_domain::Target;
use mailrs_domain::translate::{fill, fill_plural, gettext};
use mailrs_domain::{AccountId, Attachment, MessageBody};

use crate::core::{Core, Sync};
use crate::open_thread::OpenThread;
use crate::open_thread::pictures::{Picture, Recent, gather, thumbnails_wanted};

pub mod scratch;

/// How wide the picture on a row is drawn, in pixels of the stored copy.
/// Twice the 32 the page shows, so it stays sharp on a HiDPI screen.
pub const THUMBNAIL_EDGE: u32 = 64;

/// Bytes of row pictures kept, which is several hundred of them.
const THUMBNAIL_BYTES: usize = 4 * 1024 * 1024;

/// How long a decoder may take over one row's picture. A decoder that
/// runs another process can leave its caller waiting for good, and the
/// row keeps its paperclip then.
pub const SHRINK_WAIT: Duration = Duration::from_secs(10);

/// An attachment name that stays within the chosen folder on every
/// system. The sender picks the name, so anything a path or a Windows
/// file name cannot hold becomes `_`, a reserved device name such as
/// `CON.txt` gets a `_` in front, and trailing dots and spaces go. So does
/// a name that starts with a dot: such a file is hidden where it lands, and
/// some, such as `.zshenv`, are read by programs that find them there.
pub fn attachment_name(name: &str) -> String {
    let clean = sanitized_name(name);
    shortened(match clean.starts_with('.') {
        true => format!("_{clean}"),
        false => clean,
    })
}

/// Longest attachment name kept, in bytes: file systems take 255, and
/// `unique_path` may add " (2)" to it.
const NAME_BYTES: usize = 240;

/// Cuts `name` to [`NAME_BYTES`] at a character boundary of its stem and
/// keeps its extension, so a long name still opens with the right program.
fn shortened(name: String) -> String {
    if name.len() <= NAME_BYTES {
        return name;
    }
    let (stem, ext) = match name.rfind('.') {
        Some(at) if at > 0 && name.len() - at <= 32 => name.split_at(at),
        _ => (name.as_str(), ""),
    };
    let mut end = NAME_BYTES - ext.len();
    while !stem.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{ext}", stem[..end].trim_end_matches([' ', '.']))
}

fn sanitized_name(name: &str) -> String {
    if !cfg!(windows) {
        let clean: String = name
            .chars()
            .map(|c| if c == '/' || c == '\0' { '_' } else { c })
            .collect();
        return if clean.trim().is_empty() || clean == "." || clean == ".." {
            "attachment".into()
        } else {
            clean
        };
    }
    // Windows reads a backslash and a drive colon as path, refuses the
    // other five, drops trailing dots and spaces, and keeps device names.
    let mapped: String = name
        .chars()
        .map(|c| {
            if c.is_control() || "/\\:*?\"<>|".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let clean = mapped.trim_end_matches(['.', ' ']);
    if clean.trim().is_empty() {
        return "attachment".into();
    }
    let stem = clean.split('.').next().unwrap_or_default().trim_end();
    let reserved = matches!(
        stem.to_ascii_uppercase().as_str(),
        "CON" | "PRN" | "AUX" | "NUL"
    ) || matches!(stem.as_bytes(), [a, b, c, b'1'..=b'9']
        if [a, b, c].map(u8::to_ascii_uppercase) == *b"COM"
            || [a, b, c].map(u8::to_ascii_uppercase) == *b"LPT");
    if reserved {
        format!("_{clean}")
    } else {
        clean.to_string()
    }
}

/// `dir/name`, or `dir/name (2).ext` and so on when that exists.
pub fn unique_path(dir: &Path, name: &str) -> PathBuf {
    let clean = attachment_name(name);
    let candidate = dir.join(&clean);
    if !candidate.exists() {
        return candidate;
    }
    let (stem, ext) = match clean.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem.to_string(), format!(".{ext}")),
        _ => (clean.clone(), String::new()),
    };
    (2..)
        .map(|n| dir.join(format!("{stem} ({n}){ext}")))
        .find(|p| !p.exists())
        .expect("some name is free")
}

/// Writes a file into `folder` under `name`, or `name (2)` and so on when
/// that is taken, and returns where it went. It touches the disk, so a
/// frontend calls it off its own thread.
pub fn save_under_free_name(
    folder: &Path,
    name: &str,
    write: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<PathBuf> {
    let path = unique_path(folder, name);
    write(&path)?;
    scratch::mark_from_internet(&path);
    Ok(path)
}

/// An attachment that is a message: `message/rfc822`, or an `.eml` name on
/// a type that says nothing, as a sender's program that did not know the
/// type labels it.
pub fn is_message(attachment: &Attachment) -> bool {
    attachment.mime_type == "message/rfc822"
        || (attachment.mime_type == "application/octet-stream"
            && attachment.filename.to_lowercase().ends_with(".eml"))
}

/// Whether every file in `files` is among the bytes the window holds, so
/// saving or forwarding them needs no account.
pub fn all_held(files: &[(usize, Attachment)], held: &[Vec<u8>]) -> bool {
    files.iter().all(|(index, _)| held.len() > *index)
}

/// The attachment a row stands for, with the account it belongs to.
pub fn attachment_at(
    open: &OpenThread,
    message_id: &str,
    index: usize,
) -> Option<(AccountId, Attachment)> {
    let body = open.bodies.get(message_id)?.as_ref().ok()?;
    Some((open.account_id, body.attachments.get(index)?.clone()))
}

/// The bytes of one file that came out of an encrypted message, or of a
/// loose message's own, when the open thread holds them.
pub fn held_file(open: &OpenThread, message_id: &str, index: usize) -> Option<Vec<u8>> {
    open.opened_files.get(message_id)?.get(index).cloned()
}

/// Where the bytes of a row's file come from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// Out of an encrypted message: already here, and Gmail holds only the
    /// ciphertext, so there is nothing to fetch and nothing to wait for.
    Held(Vec<u8>),
    /// On the server, by Gmail's attachment id.
    Fetch { attachment_id: String },
}

/// A row's file and where to get it, or none when the row is not on
/// screen or names no way to fetch the file.
pub fn source_of(
    open: &OpenThread,
    message_id: &str,
    index: usize,
) -> Option<(AccountId, Attachment, Source)> {
    let (account_id, attachment) = attachment_at(open, message_id, index)?;
    if let Some(data) = held_file(open, message_id, index) {
        return Some((account_id, attachment, Source::Held(data)));
    }
    let attachment_id = attachment.attachment_id.clone()?;
    Some((account_id, attachment, Source::Fetch { attachment_id }))
}

/// The files Save All writes for one message, and the bytes the window
/// already holds for them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveAll {
    pub account_id: AccountId,
    /// Each file with its index in the message's own attachment list,
    /// which `held` is keyed by. Filtering the rows would otherwise shift
    /// it.
    pub files: Vec<(usize, Attachment)>,
    pub held: Vec<Vec<u8>>,
}

/// Every attachment of `message_id` that the row list shows, or none when
/// the message has none or is not loaded. Inline pictures stay out, the
/// way the rows do.
pub fn save_all_of(open: &OpenThread, message_id: &str) -> Option<SaveAll> {
    let held = open
        .opened_files
        .get(message_id)
        .cloned()
        .unwrap_or_default();
    let body = open.bodies.get(message_id)?.as_ref().ok()?;
    let shown = crate::render::shown_images(body);
    // A file that came out of an encrypted message has no attachment id
    // and does not need one; its bytes are in `held` at the same index.
    let files: Vec<(usize, Attachment)> = body
        .attachments
        .iter()
        .enumerate()
        .filter(|(index, a)| a.attachment_id.is_some() || held.len() > *index)
        .filter(|(index, _)| !shown[*index])
        .map(|(index, a)| (index, a.clone()))
        .collect();
    (!files.is_empty()).then_some(SaveAll {
        account_id: open.account_id,
        files,
        held,
    })
}

/// "Saving 3 attachments…", said when the folder is chosen.
pub fn saving_line(count: usize) -> String {
    fill_plural(
        "Saving {count} attachment…",
        "Saving {count} attachments…",
        count,
        &[("count", &count.to_string())],
    )
}

/// How Save All went: how many files, into which folder, and which
/// failed.
pub fn saved_line(saved: usize, failed: &[String], folder: &Path) -> String {
    let where_to = folder
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| folder.to_string_lossy().into_owned());
    if failed.is_empty() {
        fill_plural(
            "Saved {count} attachment to {folder}",
            "Saved {count} attachments to {folder}",
            saved,
            &[("count", &saved.to_string()), ("folder", &where_to)],
        )
    } else {
        fill(
            &gettext("Saved {count} to {folder}. Could not save {files}"),
            &[
                ("count", &saved.to_string()),
                ("folder", &where_to),
                ("files", &failed.join(", ")),
            ],
        )
    }
}

/// `bytes` as a `data:` URI of type `mime`.
pub fn data_uri(mime: &str, bytes: &[u8]) -> String {
    use base64::Engine;
    let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
    format!("data:{mime};base64,{encoded}")
}

/// What the window keeps of the row pictures it made.
pub fn thumbnail_cache() -> RefCell<Recent> {
    RefCell::new(Recent::new(THUMBNAIL_BYTES))
}

/// A picture made small: the row's `data:` URI, and the stored copy the
/// All Attachments page draws.
pub struct Shrunk {
    pub row: String,
    pub tile: Option<Vec<u8>>,
}

/// Shrinks one picture's bytes, or says it cannot.
/// Blocking: it runs on a worker thread, since a large photo takes long
/// enough to decode to hold up everything drawn on the one that asked.
pub type Shrink = Arc<dyn Fn(Vec<u8>) -> Option<Shrunk> + Send + std::marker::Sync>;

/// Small pictures for the attachment rows of `bodies`, by Gmail's
/// attachment id. They come from the background share of the quota, since
/// the message is already on screen without them.
pub async fn thumbnails(
    core: &Rc<Core>,
    cache: &RefCell<Recent>,
    account_id: AccountId,
    sync: &Arc<Sync>,
    bodies: &[(String, Arc<MessageBody>)],
    shrink: Shrink,
) -> HashMap<String, String> {
    let fetch = |picture: Picture| -> LocalBoxFuture<'static, Option<String>> {
        let (core, sync, shrink) = (Rc::clone(core), Arc::clone(sync), Arc::clone(&shrink));
        let db = core.db.clone();
        Box::pin(async move {
            let made = core
                .call(async move {
                    let (message_id, attachment_id) =
                        (picture.message_id.clone(), picture.attachment_id.clone());
                    let bytes = mailrs_sync::background(async move {
                        sync.attachment(&picture.message_id, &picture.attachment_id)
                            .await
                    })
                    .await?;
                    let shrunk = tokio::time::timeout(
                        SHRINK_WAIT,
                        tokio::task::spawn_blocking(move || shrink(bytes)),
                    )
                    .await??;
                    let Some(Shrunk { row, tile }) = shrunk else {
                        return Ok(None);
                    };
                    if let Some(tile) = tile {
                        let kept = db
                            .write(move |c| {
                                mailrs_store::files::set_thumb(
                                    c,
                                    account_id,
                                    &message_id,
                                    &attachment_id,
                                    &tile,
                                )
                            })
                            .await;
                        // The row has its picture whether or not the page's
                        // was stored.
                        if let Err(err) = kept {
                            tracing::warn!(%err, "could not keep a file's small picture");
                        }
                    }
                    Ok::<_, anyhow::Error>(Some(row))
                })
                .await;
            made.ok().flatten()
        })
    };
    gather(cache, account_id, thumbnails_wanted(bodies), fetch)
        .await
        .into_iter()
        .map(|(picture, uri)| (picture.attachment_id, uri))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(name: &str, id: Option<&str>, cid: Option<&str>) -> Attachment {
        Attachment {
            part_id: "1".into(),
            filename: name.into(),
            mime_type: if cid.is_some() {
                "image/png".into()
            } else {
                "text/plain".into()
            },
            size: 1,
            attachment_id: id.map(Into::into),
            content_id: cid.map(Into::into),
        }
    }

    fn thread_with(message_id: &str, attachments: Vec<Attachment>, html: &str) -> OpenThread {
        let target = Target {
            account_id: 7,
            thread_id: "t1".into(),
            message_id: None,
        };
        let body = MessageBody {
            html: Some(html.into()),
            attachments,
            ..MessageBody::default()
        };
        OpenThread::new(
            &target,
            "Photos".into(),
            Vec::new(),
            HashMap::from([(message_id.to_string(), body)]),
            Vec::new(),
        )
    }

    #[test]
    fn a_long_attachment_name_is_cut_in_its_stem_and_keeps_its_extension() {
        let name = format!("{}.pdf", "文".repeat(100));
        let kept = attachment_name(&name);
        assert!(kept.len() <= 240, "{} bytes", kept.len());
        assert!(kept.ends_with(".pdf"));
        assert!(kept.starts_with('文'));
        assert_eq!(attachment_name("short.pdf"), "short.pdf");
    }

    #[test]
    fn a_sender_cannot_name_a_hidden_file() {
        assert_eq!(attachment_name(".zshenv"), "_.zshenv");
        assert_eq!(attachment_name("..profile"), "_..profile");
        assert_eq!(attachment_name("notes.txt"), "notes.txt");
        let long = attachment_name(&format!(".{}.pdf", "a".repeat(300)));
        assert!(long.starts_with("_.a") && long.ends_with(".pdf"));
        assert!(long.len() <= 240, "{} bytes", long.len());
        let folder = tempfile::tempdir().unwrap();
        let path = unique_path(folder.path(), ".zshenv");
        assert_eq!(path, folder.path().join("_.zshenv"));
    }

    #[cfg(not(windows))]
    #[test]
    fn attachment_names_stay_inside_the_folder_on_unix() {
        for (given, kept) in [
            ("a/b", "a_b"),
            ("..\\x:y?", "_..\\x:y?"),
            (".", "attachment"),
            ("..", "attachment"),
            ("", "attachment"),
        ] {
            assert_eq!(attachment_name(given), kept, "{given}");
        }
    }

    #[cfg(windows)]
    #[test]
    fn attachment_names_stay_inside_the_folder() {
        for (given, kept) in [
            ("..\\..\\x.bat", "_.._.._x.bat"),
            ("C:\\Windows\\x.bat", "C__Windows_x.bat"),
            ("CON.txt", "_CON.txt"),
            ("com1", "_com1"),
            ("Lpt9.tar.gz", "_Lpt9.tar.gz"),
            ("COM0.txt", "COM0.txt"),
            ("abé", "abé"),
            ("Re: Invoice?", "Re_ Invoice_"),
            ("a/b", "a_b"),
            (".", "attachment"),
            ("..", "attachment"),
            ("name. ", "name"),
            ("", "attachment"),
        ] {
            assert_eq!(attachment_name(given), kept, "{given}");
        }
    }

    #[test]
    fn a_message_attachment_is_known_by_type_or_by_its_eml_name() {
        let mut a = file("Fwd.eml", None, None);
        a.mime_type = "message/rfc822".into();
        assert!(is_message(&a));
        a.mime_type = "application/octet-stream".into();
        assert!(is_message(&a));
        a.filename = "report.EML".into();
        assert!(is_message(&a));
        a.filename = "report.pdf".into();
        assert!(!is_message(&a));
    }

    #[test]
    fn files_the_window_holds_need_no_account() {
        let held = vec![b"a".to_vec(), b"b".to_vec()];
        assert!(all_held(
            &[(0, file("a", None, None)), (1, file("b", None, None))],
            &held
        ));
        assert!(!all_held(
            &[(0, file("a", None, None)), (2, file("c", None, None))],
            &held
        ));
        assert!(all_held(&[], &[]));
    }

    #[test]
    fn saving_a_file_twice_keeps_both_copies() {
        let folder = tempfile::tempdir().unwrap();
        let write = |text: &'static str| {
            save_under_free_name(folder.path(), "note.txt", move |path| {
                std::fs::write(path, text)
            })
            .unwrap()
        };
        let first = write("one");
        let second = write("two");
        assert_eq!(first, folder.path().join("note.txt"));
        assert_eq!(second, folder.path().join("note (2).txt"));
        assert_eq!(std::fs::read_to_string(first).unwrap(), "one");
        assert_eq!(std::fs::read_to_string(second).unwrap(), "two");
    }

    #[test]
    fn a_second_file_of_the_same_name_gets_a_free_one() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("a.png"), b"1").unwrap();
        std::fs::write(folder.path().join("a (2).png"), b"2").unwrap();
        assert_eq!(
            unique_path(folder.path(), "a.png"),
            folder.path().join("a (3).png")
        );
        assert_eq!(
            unique_path(folder.path(), "../b"),
            folder.path().join("_.._b")
        );
    }

    #[test]
    fn save_all_skips_the_pictures_shown_in_the_body() {
        let open = thread_with(
            "m1",
            vec![
                file("logo.png", Some("a0"), Some("logo")),
                file("notes.txt", Some("a1"), None),
                file("gone.txt", None, None),
            ],
            "<p><img src=\"cid:logo\"></p>",
        );
        let all = save_all_of(&open, "m1").unwrap();
        let names: Vec<_> = all.files.iter().map(|(i, a)| (*i, &*a.filename)).collect();
        // The index is the message's own, not the row's.
        assert_eq!(names, [(1, "notes.txt")]);
        assert_eq!(all.account_id, 7);
        assert!(save_all_of(&open, "nothing").is_none());
    }

    #[test]
    fn save_all_takes_a_file_out_of_an_encrypted_message_by_its_held_bytes() {
        let mut open = thread_with(
            "m1",
            vec![file("contract.pdf", None, None), file("b.txt", None, None)],
            "",
        );
        open.opened_files.insert("m1".into(), vec![b"pdf".to_vec()]);
        let all = save_all_of(&open, "m1").unwrap();
        assert_eq!(all.files.len(), 1, "the second has neither id nor bytes");
        assert!(all_held(&all.files, &all.held));
        let (_, _, source) = source_of(&open, "m1", 0).unwrap();
        assert_eq!(source, Source::Held(b"pdf".to_vec()));
        assert!(
            source_of(&open, "m1", 1).is_none(),
            "nothing to fetch it by"
        );
    }

    #[test]
    fn a_row_with_a_server_id_is_fetched() {
        let open = thread_with("m1", vec![file("a.txt", Some("a9"), None)], "");
        let (account, attachment, source) = source_of(&open, "m1", 0).unwrap();
        assert_eq!((account, attachment.filename.as_str()), (7, "a.txt"));
        assert_eq!(
            source,
            Source::Fetch {
                attachment_id: "a9".into()
            }
        );
        assert!(source_of(&open, "m1", 4).is_none());
    }

    #[test]
    fn how_saving_went_is_said_in_words() {
        assert_eq!(saving_line(1), "Saving 1 attachment…");
        assert_eq!(saving_line(3), "Saving 3 attachments…");
        let folder = Path::new("/Users/me/Downloads");
        assert_eq!(
            saved_line(1, &[], folder),
            "Saved 1 attachment to Downloads"
        );
        assert_eq!(
            saved_line(2, &[], folder),
            "Saved 2 attachments to Downloads"
        );
        assert_eq!(
            saved_line(1, &["a.txt".into(), "b.txt".into()], folder),
            "Saved 1 to Downloads. Could not save a.txt, b.txt"
        );
    }

    #[test]
    fn a_data_uri_names_its_type() {
        assert_eq!(data_uri("image/png", b"hi"), "data:image/png;base64,aGk=");
    }
}
