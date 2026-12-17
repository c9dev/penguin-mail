//! Contact photos on disk, as every front end finds them: which contacts
//! have a file, and the bytes of one. Drawing them, and shrinking one
//! to a face, are each front end's own.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Contact photo files on disk, by lower-case address.
pub type Files = HashMap<String, PathBuf>;

/// The most pixels a photo may say it has before it is decoded: 4096 on
/// each side, 64 MB once decoded. No address book photo comes near it.
pub const MOST_PIXELS: u64 = 4096 * 4096;

/// The most bytes of a photo file that are read. A contact photo is
/// shrunk to a face before it is drawn, but the file is read whole first.
pub const MOST_BYTES: u64 = 4 * 1024 * 1024;

/// Whether a photo that says it is `width` by `height` is small enough to
/// decode.
pub fn within_limit(width: u32, height: u32) -> bool {
    u64::from(width) * u64::from(height) <= MOST_PIXELS
}

/// Keeps the contacts whose photo file is on disk, by lower-case address.
/// Runs on a blocking thread, since it asks the disk once per contact.
pub fn on_disk(dir: PathBuf, files: Vec<(String, String)>) -> Files {
    files
        .into_iter()
        .filter_map(|(email, name)| {
            let file = dir.join(name);
            file.exists().then(|| (email.to_lowercase(), file))
        })
        .collect()
}

/// A photo's bytes, with the kind of picture they are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Photo {
    pub mime: &'static str,
    pub bytes: Vec<u8>,
}

/// What `bytes` is, by its first bytes, or none for a format a face is
/// not made from.
pub fn mime_of(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        [0x89, b'P', b'N', b'G', ..] => Some("image/png"),
        [0xff, 0xd8, 0xff, ..] => Some("image/jpeg"),
        [b'G', b'I', b'F', b'8', ..] => Some("image/gif"),
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => Some("image/webp"),
        [b'I', b'I', 0x2a, 0x00, ..] | [b'M', b'M', 0x00, 0x2a, ..] => Some("image/tiff"),
        _ => None,
    }
}

/// The photo in `path`: none when the file is missing, larger than
/// [`MOST_BYTES`] or not a picture.
pub fn read(path: &Path) -> Option<Photo> {
    if std::fs::metadata(path).ok()?.len() > MOST_BYTES {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    Some(Photo {
        mime: mime_of(&bytes)?,
        bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_photo_declaring_too_many_pixels_is_refused() {
        assert!(within_limit(4096, 4096));
        assert!(!within_limit(4097, 4096));
        assert!(!within_limit(u32::MAX, u32::MAX));
    }

    #[test]
    fn only_contacts_whose_file_exists_are_kept_in_lower_case() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.png"), b"x").unwrap();
        let files = on_disk(
            dir.path().to_path_buf(),
            vec![
                ("Ann@Example.org".into(), "a.png".into()),
                ("bob@example.org".into(), "missing.png".into()),
            ],
        );
        assert_eq!(files.len(), 1);
        assert_eq!(files["ann@example.org"], dir.path().join("a.png"));
    }

    #[test]
    fn a_photo_file_reads_with_its_kind() {
        let dir = tempfile::tempdir().unwrap();
        let png = dir.path().join("a.png");
        std::fs::write(&png, [0x89, b'P', b'N', b'G', 1, 2, 3]).unwrap();
        let photo = read(&png).unwrap();
        assert_eq!(photo.mime, "image/png");
        assert_eq!(photo.bytes.len(), 7);
        let jpeg = dir.path().join("b.jpg");
        std::fs::write(&jpeg, [0xff, 0xd8, 0xff, 0xe0]).unwrap();
        assert_eq!(read(&jpeg).unwrap().mime, "image/jpeg");
    }

    #[test]
    fn a_file_that_is_not_a_picture_or_is_too_big_is_left_out() {
        let dir = tempfile::tempdir().unwrap();
        let text = dir.path().join("a.png");
        std::fs::write(&text, b"not a picture").unwrap();
        assert_eq!(read(&text), None);
        let big = dir.path().join("big.png");
        let mut bytes = vec![0x89, b'P', b'N', b'G'];
        bytes.resize(usize::try_from(MOST_BYTES).unwrap() + 1, 0);
        std::fs::write(&big, bytes).unwrap();
        assert_eq!(read(&big), None);
        assert_eq!(read(&dir.path().join("none.png")), None);
    }
}
