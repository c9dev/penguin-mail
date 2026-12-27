//! Picture bytes turned into textures without holding up the GTK thread.
//!
//! GDK decodes PNG, JPEG and TIFF itself, in this process. It hands every
//! other format to gdk-pixbuf, which on GNOME 49 and later passes the work
//! to glycin: a loader in a bubblewrap sandbox that the app talks to over a
//! private D-Bus connection. A synchronous decode of such a picture on the
//! GTK thread waits for that process to start and answer, and nothing in
//! glycin bounds the wait. glycin 2.1, the one Ubuntu 26.04 ships, also
//! deadlocks once GIO's shared thread pool is full of callers waiting on
//! it (its 2.2 notes say so). The app decodes the three formats GDK reads
//! on the spot, and the rest on a thread of its own, for [`WAIT`] at most.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gtk::prelude::*;
use gtk::{gdk, gdk_pixbuf, glib};

/// How long a picture may take to decode before the app gives up on it
/// and leaves its placeholder.
pub const WAIT: Duration = Duration::from_secs(10);

/// Whether GDK decodes `bytes` itself rather than through glycin: PNG,
/// JPEG and TIFF, told apart by their first bytes as GDK does.
pub fn decoded_in_process(bytes: &[u8]) -> bool {
    const SIGNATURES: [&[u8]; 4] = [b"\x89PNG\r\n\x1a\n", b"\xff\xd8", b"II*\0", b"MM\0*"];
    SIGNATURES
        .iter()
        .any(|signature| bytes.starts_with(signature))
}

/// The most pixels a picture may have and still be decoded: 256 MB of
/// memory, or twice that with 16 bits a color. Photos from 48 and 50 megapixel phones pass.
const MOST_PIXELS: u64 = 8192 * 8192;

/// The width and height a PNG, JPEG, TIFF, GIF, BMP, WebP, HEIC or AVIF says it has,
/// read from its header without decoding it. A small file can declare a
/// picture of billions of pixels, which a decoder would try to allocate.
pub fn declared_size(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        // The IHDR chunk comes first, and starts with the two sides.
        if bytes.get(12..16)? != b"IHDR" {
            return None;
        }
        let side = |at: usize| Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
        return Some((side(16)?, side(20)?));
    }
    if bytes.starts_with(b"\xff\xd8") {
        return jpeg_size(bytes);
    }
    if bytes.starts_with(b"II*\0") {
        return tiff_size(bytes, false);
    }
    if bytes.starts_with(b"MM\0*") {
        return tiff_size(bytes, true);
    }
    let short = |at: usize| Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?));
    if bytes.starts_with(b"GIF8") {
        return gif_size(bytes);
    }
    if bytes.starts_with(b"BM") {
        let long = |at: usize| Some(i32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
        // The oldest header has 12 bytes and short sides. In the others a
        // height below zero means the rows run from the top.
        return if long(14)? == 12 {
            Some((short(18)?.into(), short(20)?.into()))
        } else {
            Some((long(18)?.unsigned_abs(), long(22)?.unsigned_abs()))
        };
    }
    if bytes.starts_with(b"RIFF") && bytes.get(8..12)? == b"WEBP" {
        return webp_size(bytes);
    }
    // HEIC and AVIF: the largest of the pictures in the file, each of which
    // states its sides in a box of its own.
    if bytes.get(4..8)? == b"ftyp" {
        let long = |at: usize| Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
        return (8..bytes.len())
            .filter(|&at| bytes[at..].starts_with(b"ispe"))
            .filter_map(|at| Some((long(at + 8)?, long(at + 12)?)))
            .reduce(|a, b| (a.0.max(b.0), a.1.max(b.1)));
    }
    None
}

/// A GIF's screen, or its largest frame where that is larger: a decoder
/// makes room for each frame at the size the frame states. `None` for one
/// that breaks the format, where a decoder may find a frame this does not.
fn gif_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let short = |at: usize| Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?));
    // The color table a flags byte announces.
    let table = |flags: u8| match flags & 0x80 {
        0 => 0,
        _ => 3 << ((flags & 7) + 1),
    };
    let mut most = (u32::from(short(6)?), u32::from(short(8)?));
    let mut at = 13 + table(bytes.get(10).copied().unwrap_or(0));
    while let Some(&block) = bytes.get(at) {
        at += match block {
            // An extension: its label, then its data, which a delay or an
            // application's must have.
            0x21 => match (bytes.get(at + 1), bytes.get(at + 2)) {
                (Some(0xf9 | 0xff), Some(0)) => return None,
                _ => 2,
            },
            // A frame: its place, its sides, its flags, its color table and
            // the width of its codes, then its data.
            0x2c => {
                let (Some(width), Some(height), Some(&flags)) =
                    (short(at + 5), short(at + 7), bytes.get(at + 9))
                else {
                    break;
                };
                most = (most.0.max(width.into()), most.1.max(height.into()));
                11 + table(flags)
            }
            // Some encoders leave a zero between blocks.
            0 => {
                at += 1;
                continue;
            }
            0x3b => break,
            _ => return None,
        };
        // The data comes in runs, each after its length, up to an empty one.
        while let Some(&length) = bytes.get(at) {
            at += 1 + usize::from(length);
            if length == 0 {
                break;
            }
        }
    }
    Some(most)
}

/// The sides in a WebP's first chunk, which is one of three kinds.
fn webp_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let long = |at: usize| Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
    match bytes.get(12..16)? {
        // Each side less one, in three bytes.
        b"VP8X" => Some(((long(24)? & 0xff_ffff) + 1, (long(26)? >> 8) + 1)),
        // Each side less one, in 14 bits.
        b"VP8L" => {
            let sides = long(21)?;
            Some(((sides & 0x3fff) + 1, ((sides >> 14) & 0x3fff) + 1))
        }
        b"VP8 " => {
            let sides = long(26)?;
            Some((sides & 0x3fff, (sides >> 16) & 0x3fff))
        }
        _ => None,
    }
}

/// Whether `bytes` are safe to hand to a decoder, which has no memory limit
/// of its own: even one in a sandbox hands the pixels back to this process.
/// A picture whose size cannot be read is refused. An SVG passes, since
/// [`load`] learns its size before it is drawn.
pub fn small_enough(bytes: &[u8]) -> bool {
    match declared_size(bytes) {
        Some((width, height)) => fits(width, height),
        // A letter, `!` or `?` follows, or it may be a TGA of any size.
        None => matches!(
            bytes
                .strip_prefix(b"\xef\xbb\xbf")
                .unwrap_or(bytes)
                .trim_ascii_start(),
            [b'<', b'a'..=b'z' | b'A'..=b'Z' | b'!' | b'?', ..]
        ),
    }
}

fn fits(width: u32, height: u32) -> bool {
    u64::from(width) * u64::from(height) <= MOST_PIXELS
}

/// `bytes` as a texture, or `None` when they are too large a picture to
/// decode or not one. Blocking, and for a format GDK does not decode itself
/// without a limit in time: call it through [`off_thread`].
pub fn load(bytes: &glib::Bytes) -> Option<gdk::Texture> {
    if !small_enough(bytes) {
        return None;
    }
    if decoded_in_process(bytes) {
        return gdk::Texture::from_bytes(bytes).ok();
    }
    // The loader says the size it found before it makes room for it, which
    // is the first anyone hears of an SVG's.
    let loader = gdk_pixbuf::PixbufLoader::new();
    let too_large = Rc::new(Cell::new(false));
    loader.connect_size_prepared({
        let too_large = Rc::clone(&too_large);
        move |loader, width, height| {
            if !fits(width.unsigned_abs(), height.unsigned_abs()) {
                too_large.set(true);
                loader.set_size(1, 1);
            }
        }
    });
    let written = loader.write(bytes);
    // Closed whatever the write said, or the loader warns.
    let closed = loader.close();
    if written.is_err() || closed.is_err() || too_large.get() {
        return None;
    }
    #[allow(deprecated)]
    loader.pixbuf().map(|p| gdk::Texture::for_pixbuf(&p))
}

/// The sides in a JPEG's frame header, the first SOF segment before the
/// scan starts.
fn jpeg_size(bytes: &[u8]) -> Option<(u32, u32)> {
    let mut at = 2;
    loop {
        while *bytes.get(at)? != 0xff {
            at += 1;
        }
        // Any number of 0xff may pad before a marker.
        while *bytes.get(at)? == 0xff {
            at += 1;
        }
        let marker = *bytes.get(at)?;
        at += 1;
        // A zero is no marker, and libjpeg reads on past it.
        if matches!(marker, 0x00 | 0x01 | 0xd0..=0xd8) {
            continue;
        }
        if marker == 0xda || marker == 0xd9 {
            return None;
        }
        let length = usize::from(u16::from_be_bytes(bytes.get(at..at + 2)?.try_into().ok()?));
        if matches!(marker, 0xc0..=0xcf) && !matches!(marker, 0xc4 | 0xc8 | 0xcc) {
            let height = u16::from_be_bytes(bytes.get(at + 3..at + 5)?.try_into().ok()?);
            let width = u16::from_be_bytes(bytes.get(at + 5..at + 7)?.try_into().ok()?);
            return Some((width.into(), height.into()));
        }
        at += length.max(2);
    }
}

/// The ImageWidth and ImageLength tags of a TIFF's first directory. The
/// first of each counts, as in libtiff, and one written in a type other than
/// SHORT or LONG leaves the size unread.
fn tiff_size(bytes: &[u8], big: bool) -> Option<(u32, u32)> {
    let u16_at = |at: usize| {
        let two: [u8; 2] = bytes.get(at..at + 2)?.try_into().ok()?;
        Some(if big {
            u16::from_be_bytes(two)
        } else {
            u16::from_le_bytes(two)
        })
    };
    let u32_at = |at: usize| {
        let four: [u8; 4] = bytes.get(at..at + 4)?.try_into().ok()?;
        Some(if big {
            u32::from_be_bytes(four)
        } else {
            u32::from_le_bytes(four)
        })
    };
    let directory = usize::try_from(u32_at(4)?).ok()?;
    let entries = usize::from(u16_at(directory)?);
    let (mut width, mut height) = (None, None);
    for entry in 0..entries {
        let at = directory + 2 + entry * 12;
        let side = match u16_at(at)? {
            256 => &mut width,
            257 => &mut height,
            _ => continue,
        };
        let value = match u16_at(at + 2)? {
            3 => u32::from(u16_at(at + 8)?),
            4 => u32_at(at + 8)?,
            _ => return None,
        };
        side.get_or_insert(value);
    }
    Some((width?, height?))
}

/// `bytes` as a texture when GDK decodes them in this process, which takes
/// no other process and no unbounded wait. `None` for any other format,
/// for a picture too large to decode, and for bytes that are not one.
pub fn here(bytes: &glib::Bytes) -> Option<gdk::Texture> {
    decoded_in_process(bytes).then(|| load(bytes)).flatten()
}

/// `bytes` as a texture, decoded on the spot when GDK reads the format
/// itself and otherwise on a thread of its own. `None` when the bytes are
/// not a picture, when it is too large to decode, or when the decode takes
/// longer than [`WAIT`].
pub async fn decode(bytes: glib::Bytes) -> Option<gdk::Texture> {
    if decoded_in_process(&bytes) {
        return load(&bytes);
    }
    off_thread(WAIT, move || load(&bytes)).await.flatten()
}

/// What `work` returns, run on a new thread, or `None` once `wait` has
/// passed without an answer. A thread still stuck after that stays stuck,
/// but the caller goes on.
pub async fn off_thread<T: Send + 'static>(
    wait: Duration,
    work: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    use futures::future::{Either, select};

    let (answer, answered) = futures::channel::oneshot::channel();
    // A thread of its own rather than GIO's pool: glycin 2.1 deadlocks
    // once that pool is full of callers waiting on it.
    let spawned = std::thread::Builder::new()
        .name("decode-picture".into())
        .spawn(move || {
            let _ = answer.send(work());
        });
    if let Err(err) = spawned {
        tracing::warn!(error = %err, "could not start a thread to decode a picture");
        return None;
    }
    match select(answered, glib::timeout_future(wait)).await {
        Either::Left((Ok(value), _)) => Some(value),
        Either::Left((Err(_), _)) => None,
        Either::Right(_) => {
            tracing::warn!(?wait, "a picture took too long to decode");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";
    const JPEG: &[u8] = b"\xff\xd8\xff\xe0\0\x10JFIF";
    const TIFF_LITTLE: &[u8] = b"II*\0\x08\0\0\0";
    const TIFF_BIG: &[u8] = b"MM\0*\0\0\0\x08";
    const GIF: &[u8] = b"GIF89a\x01\0\x01\0";
    const WEBP: &[u8] = b"RIFF\x24\0\0\0WEBPVP8 ";

    #[test]
    fn the_declared_size_is_read_from_the_header_alone() {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.extend_from_slice(&[0, 0, 0x4e, 0x20, 0, 0, 0x27, 0x10]);
        assert_eq!(declared_size(&png), Some((20_000, 10_000)));

        // An APP0 segment, then a baseline frame of 640 by 480.
        let jpeg = b"\xff\xd8\xff\xe0\0\x04ab\xff\xc0\0\x11\x08\x01\xe0\x02\x80\x03";
        assert_eq!(declared_size(jpeg), Some((640, 480)));

        // One IFD of two entries: width as a SHORT, height as a LONG.
        let mut tiff = b"II*\0\x08\0\0\0\x02\0".to_vec();
        tiff.extend_from_slice(&[0, 1, 3, 0, 1, 0, 0, 0, 0x20, 0x03, 0, 0]);
        tiff.extend_from_slice(&[1, 1, 4, 0, 1, 0, 0, 0, 0x58, 0x02, 0, 0]);
        assert_eq!(declared_size(&tiff), Some((800, 600)));
        let mut big = b"MM\0*\0\0\0\x08\0\x02".to_vec();
        big.extend_from_slice(&[1, 0, 0, 3, 0, 0, 0, 1, 0x03, 0x20, 0, 0]);
        big.extend_from_slice(&[1, 1, 0, 4, 0, 0, 0, 1, 0, 0, 0x02, 0x58]);
        assert_eq!(declared_size(&big), Some((800, 600)));

        // A GIF, a BMP whose rows run from the top, and one with the oldest header.
        assert_eq!(declared_size(b"GIF89a\x20\x03\x58\x02"), Some((800, 600)));
        let mut bmp = b"BM\0\0\0\0\0\0\0\0\0\0\0\0\x28\0\0\0".to_vec();
        bmp.extend_from_slice(&800_i32.to_le_bytes());
        bmp.extend_from_slice(&(-600_i32).to_le_bytes());
        assert_eq!(declared_size(&bmp), Some((800, 600)));
        let old = b"BM\0\0\0\0\0\0\0\0\0\0\0\0\x0c\0\0\0\x20\x03\x58\x02";
        assert_eq!(declared_size(old), Some((800, 600)));

        // The three kinds of WebP.
        let webp =
            |kind: &[u8], rest: &[u8]| [b"RIFF\0\0\0\0WEBP", kind, b"\0\0\0\0", rest].concat();
        let wide = webp(b"VP8X", b"\0\0\0\0\x1f\x03\0\x57\x02\0");
        assert_eq!(declared_size(&wide), Some((800, 600)));
        let sides = (799_u32 | (599 << 14)).to_le_bytes();
        let lossless = webp(b"VP8L", &[b"\x2f".as_slice(), &sides].concat());
        assert_eq!(declared_size(&lossless), Some((800, 600)));
        let lossy = webp(b"VP8 ", b"\0\0\0\x9d\x01\x2a\x20\x03\x58\x02");
        assert_eq!(declared_size(&lossy), Some((800, 600)));

        for broken in [
            PNG,
            JPEG,
            TIFF_LITTLE,
            WEBP,
            b"GIF89a",
            b"BM",
            b"".as_slice(),
        ] {
            assert_eq!(declared_size(broken), None, "{broken:?}");
        }
    }

    #[test]
    fn a_header_cannot_say_one_size_here_and_another_to_the_decoder() {
        // libjpeg skips a zero marker, so the frame after it is the real one.
        let jpeg = b"\xff\xd8\xff\0\0\x0d\xff\xc0\0\x11\x08\x01\xe0\x02\x80\x03\0\0\
            \xff\xc0\0\x11\x08\0\x01\0\x01\x03";
        assert_eq!(declared_size(jpeg), Some((640, 480)));

        // libtiff keeps the first of two widths, and reads other types too.
        let tiff = |first: [u8; 12]| {
            let mut bytes = b"II*\0\x08\0\0\0\x03\0".to_vec();
            bytes.extend_from_slice(&first);
            bytes.extend_from_slice(&[0, 1, 3, 0, 1, 0, 0, 0, 1, 0, 0, 0]);
            bytes.extend_from_slice(&[1, 1, 3, 0, 1, 0, 0, 0, 0x58, 0x02, 0, 0]);
            bytes
        };
        let twice = tiff([0, 1, 3, 0, 1, 0, 0, 0, 0x20, 0x03, 0, 0]);
        assert_eq!(declared_size(&twice), Some((800, 600)));
        let signed = tiff([0, 1, 9, 0, 1, 0, 0, 0, 0x20, 0x03, 0, 0]);
        assert_eq!(declared_size(&signed), None);

        // A frame larger than the GIF's screen, after a color table of two
        // colors and an extension.
        let mut gif = b"GIF89a\x01\0\x01\0\x80\0\0".to_vec();
        gif.extend_from_slice(&[0; 6]);
        gif.extend_from_slice(b"\x21\xf9\x04\0\0\0\0\0");
        gif.extend_from_slice(b"\x2c\0\0\0\0\x20\x03\x58\x02\0\x02\x01\0\0\x3b");
        assert_eq!(declared_size(&gif), Some((800, 600)));

        // gdk-pixbuf reads on past a stray byte and past an empty delay.
        let after = |bytes: &[u8]| {
            let mut gif = b"GIF89a\x01\0\x01\0\0\0\0".to_vec();
            gif.extend_from_slice(bytes);
            gif.extend_from_slice(b"\x2c\0\0\0\0\x20\x03\x58\x02\0\x02\0\x3b");
            declared_size(&gif)
        };
        assert_eq!(after(b"\0"), Some((800, 600)));
        assert_eq!(after(b"\x01"), None);
        assert_eq!(after(b"\x21\xf9\0\x01\0\0"), None);
    }

    #[test]
    fn a_picture_that_says_it_is_huge_is_not_decoded() {
        let png = |width: u32, height: u32| {
            let mut bytes = PNG.to_vec();
            bytes.extend_from_slice(&width.to_be_bytes());
            bytes.extend_from_slice(&height.to_be_bytes());
            bytes
        };
        assert!(small_enough(&png(8160, 6120)));
        assert!(!small_enough(&png(12_000, 12_000)));
        assert!(small_enough(GIF));
        assert!(!small_enough(b"GIF89a\xff\xff\xff\xff"));
        let heic = |width: u32| {
            let mut bytes = b"\0\0\0\x18ftypheic\0\0\0\x14ispe\0\0\0\0".to_vec();
            bytes.extend_from_slice(&width.to_be_bytes());
            bytes.extend_from_slice(&6048_u32.to_be_bytes());
            bytes
        };
        assert!(small_enough(&heic(8064)));
        assert!(!small_enough(&heic(80_640)));
        // A size nobody can read is refused, but for an SVG's.
        assert!(!small_enough(PNG));
        assert!(!small_enough(b"\0\0\x01\0\x01\0"));
        assert!(small_enough(b"\xef\xbb\xbf\n<svg"));
        // A TGA whose first byte is the same.
        assert!(!small_enough(b"<\0\x0a\0\0\0\0\0"));
    }

    #[test]
    fn an_svg_that_asks_for_a_huge_size_is_not_drawn() {
        let svg = |side: u32| {
            let text = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="{side}" height="{side}"/>"#
            );
            load(&glib::Bytes::from_owned(text.into_bytes()))
        };
        // Where no loader draws SVG there is nothing to check.
        let Some(small) = svg(24) else { return };
        assert_eq!((small.width(), small.height()), (24, 24));
        assert!(svg(30_000).is_none());
    }

    #[test]
    fn png_jpeg_and_tiff_are_decoded_in_process() {
        for bytes in [PNG, JPEG, TIFF_LITTLE, TIFF_BIG] {
            assert!(decoded_in_process(bytes), "{bytes:?}");
        }
    }

    #[test]
    fn other_formats_go_to_the_sandboxed_loader() {
        for bytes in [
            GIF,
            WEBP,
            b"<svg".as_slice(),
            b"\x89P".as_slice(),
            b"".as_slice(),
        ] {
            assert!(!decoded_in_process(bytes), "{bytes:?}");
        }
    }

    #[test]
    fn off_thread_hands_back_what_the_work_returned() {
        let got = glib::MainContext::new().block_on(off_thread(WAIT, || 6 * 7));
        assert_eq!(got, Some(42));
    }

    #[test]
    fn off_thread_gives_up_on_work_that_never_answers() {
        let (release, stuck) = mpsc::channel::<()>();
        let started = std::time::Instant::now();
        let got = glib::MainContext::new()
            .block_on(off_thread(Duration::from_millis(50), move || {
                stuck.recv().is_ok()
            }));
        assert_eq!(got, None);
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "{:?}",
            started.elapsed()
        );
        // Lets the stuck thread finish rather than outlive the test.
        drop(release);
    }

    #[test]
    fn bytes_that_are_no_picture_decode_to_nothing() {
        let bytes = glib::Bytes::from_static(b"no picture here");
        assert!(here(&bytes).is_none());
    }
}
