//! Contact photos on disk, as every front end finds them: which contacts
//! have a file, and the bytes of one. Drawing them, and shrinking one
//! to a face, are each front end's own.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use mailrs_domain::translate::gettext;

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
    if !crate::picture_size::small_enough(&bytes) {
        return None;
    }
    Some(Photo {
        mime: mime_of(&bytes)?,
        bytes,
    })
}

/// The most bytes of a photo file a person may pick: 16 MiB.
pub const MOST_FILE_BYTES: u64 = 16 * 1024 * 1024;

/// The most pixels a picked photo may have once decoded.
pub const MOST_PICTURE_PIXELS: u64 = 32_000_000;

/// Whether a picked photo of `bytes` that is `width` by `height` is small
/// enough to open: not empty, and under both limits.
pub fn readable(width: u32, height: u32, bytes: u64) -> bool {
    bytes <= MOST_FILE_BYTES
        && width > 0
        && height > 0
        && u64::from(width) * u64::from(height) <= MOST_PICTURE_PIXELS
}

/// What a photo that cannot be opened says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub heading: String,
    pub body: String,
    pub close: String,
}

/// The words for a photo that is too big, empty or not a picture.
pub fn refusal() -> Refusal {
    Refusal {
        heading: gettext("Could Not Open Photo"),
        body: gettext("Choose an image smaller than 16 MB with no more than 32 million pixels."),
        close: gettext("Close"),
    }
}

/// The side of a face photo, in pixels.
pub const FACE: usize = 256;

/// The square of a picture a crop keeps, in pixels from its top left.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Square {
    pub left: f64,
    pub top: f64,
    pub side: f64,
}

/// The square a crop keeps: the shorter side over the zoom, placed by `x`
/// and `y`, each from 0 (left or top) to 1 (right or bottom). Zoom is 1 or
/// more.
pub fn square(width: usize, height: usize, zoom: f64, x: f64, y: f64) -> Square {
    let side = (width.min(height) as f64 / zoom).max(1.0);
    Square {
        left: (width as f64 - side) * x,
        top: (height as f64 - side) * y,
        side,
    }
}

/// Cuts the square out of RGBA pixels and scales it to [`FACE`] by
/// [`FACE`], keeping alpha. `stride` is the bytes of one source row.
pub fn crop_rgba(
    bytes: &[u8],
    stride: usize,
    width: usize,
    height: usize,
    zoom: f64,
    x: f64,
    y: f64,
) -> Vec<u8> {
    let Square { left, top, side } = square(width, height, zoom, x, y);
    let mut out = vec![0; FACE * FACE * 4];
    for row in 0..FACE {
        for col in 0..FACE {
            let sx = ((left + (col as f64 + 0.5) * side / FACE as f64) as usize).min(width - 1);
            let sy = ((top + (row as f64 + 0.5) * side / FACE as f64) as usize).min(height - 1);
            let start = sy * stride + sx * 4;
            let dest = (row * FACE + col) * 4;
            out[dest..dest + 4].copy_from_slice(&bytes[start..start + 4]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_photo_that_cannot_be_opened_names_both_limits() {
        let words = refusal();
        assert_eq!(words.heading, "Could Not Open Photo");
        assert!(words.body.contains("16 MB") && words.body.contains("32 million"));
        assert_eq!(words.close, "Close");
    }

    use super::*;

    #[test]
    fn a_photo_declaring_too_many_pixels_is_refused() {
        assert!(within_limit(4096, 4096));
        assert!(!within_limit(4097, 4096));
        assert!(!within_limit(u32::MAX, u32::MAX));
    }

    #[test]
    fn a_photo_file_that_says_it_is_huge_is_not_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.png");
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\x01\0\0\0\x01\0".to_vec();
        std::fs::write(&path, &png).unwrap();
        assert_eq!(read(&path).unwrap().mime, "image/png");
        png[16..20].copy_from_slice(&u32::MAX.to_be_bytes());
        std::fs::write(&path, &png).unwrap();
        assert!(read(&path).is_none());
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
        let header = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x08\0\0\0\x08";
        std::fs::write(&png, header).unwrap();
        let photo = read(&png).unwrap();
        assert_eq!(photo.mime, "image/png");
        assert_eq!(photo.bytes, header);
        let jpeg = dir.path().join("b.jpg");
        std::fs::write(&jpeg, b"\xff\xd8\xff\xc0\0\x11\x08\0\x08\0\x08").unwrap();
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

    #[test]
    fn a_crop_can_reach_both_edges_and_keeps_alpha() {
        let bytes = [1, 2, 3, 255, 4, 5, 6, 128, 7, 8, 9, 64, 10, 11, 12, 0];
        let left = crop_rgba(&bytes, 16, 4, 1, 1.0, 0.0, 0.5);
        let right = crop_rgba(&bytes, 16, 4, 1, 1.0, 1.0, 0.5);
        assert_eq!(&left[..4], &bytes[..4]);
        assert_eq!(&right[..4], &bytes[12..]);
    }

    #[test]
    fn the_square_is_the_shorter_side_over_the_zoom() {
        let whole = square(400, 300, 1.0, 0.5, 0.5);
        assert_eq!(
            whole,
            Square {
                left: 50.0,
                top: 0.0,
                side: 300.0
            }
        );
        let zoomed = square(400, 300, 2.0, 1.0, 0.0);
        assert_eq!(
            zoomed,
            Square {
                left: 250.0,
                top: 0.0,
                side: 150.0
            }
        );
        // A picture of one pixel still has a side.
        assert_eq!(square(1, 1, 4.0, 0.5, 0.5).side, 1.0);
    }

    #[test]
    fn a_picture_over_32_million_pixels_is_not_readable() {
        assert!(readable(8000, 4000, 1024));
        assert!(!readable(8000, 4001, 1024));
        assert!(!readable(0, 100, 1024));
        assert!(readable(100, 100, MOST_FILE_BYTES));
        assert!(!readable(100, 100, MOST_FILE_BYTES + 1));
    }
}
