//! How large a picture says it is, read from its first bytes, so that no
//! app hands its decoder a small file that takes gigabytes to draw.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD_NO_PAD;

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
/// A picture whose size cannot be read is refused. For an SVG that is the
/// size of the pictures inside it, since each app learns the SVG's own when
/// it draws it.
pub fn small_enough(bytes: &[u8]) -> bool {
    pixels(bytes, 0).is_some_and(|pixels| pixels <= MOST_PIXELS)
}

/// How many pixels a decoder makes room for, as far as `bytes` say, or
/// `None` where they do not. `depth` counts the SVGs around this one.
fn pixels(bytes: &[u8], depth: u8) -> Option<u64> {
    if let Some((width, height)) = declared_size(bytes) {
        return Some(u64::from(width) * u64::from(height));
    }
    let text = bytes
        .strip_prefix(b"\xef\xbb\xbf")
        .unwrap_or(bytes)
        .trim_ascii_start();
    // A letter, `!` or `?` follows, or it may be a TGA of any size.
    let svg = matches!(
        text,
        [b'<', b'a'..=b'z' | b'A'..=b'Z' | b'!' | b'?', ..]
    );
    if !svg || depth > 2 {
        return None;
    }
    embedded_pixels(&String::from_utf8_lossy(text), depth)
}

/// The pixels of all the pictures an SVG holds in its own text. Its header
/// says nothing of them, and drawing it decodes each at its full size.
/// `None` when one of them, or the SVG, cannot be read.
fn embedded_pixels(svg: &str, depth: u8) -> Option<u64> {
    // A DTD can put the picture together from parts, or grow a short file
    // into a very long one. Hardly any SVG declares something there.
    if !reads_as_ascii(svg) || svg.contains("<!ENTITY") || svg.contains("<!ATTLIST") {
        return None;
    }
    let options = roxmltree::ParsingOptions {
        allow_dtd: true,
        ..Default::default()
    };
    let document = roxmltree::Document::parse_with_options(svg, options).ok()?;
    document
        .descendants()
        .flat_map(|node| node.attributes())
        .filter_map(|attribute| data_of(attribute.value()))
        .try_fold(0_u64, |sum, data| {
            sum.checked_add(pixels(&data?, depth + 1)?)
        })
}

/// Whether an XML declaration names an encoding that leaves ASCII as it is,
/// or none. In another, such as UTF-7, `data:` can be spelled in a way that
/// only the decoder reads.
fn reads_as_ascii(xml: &str) -> bool {
    let declaration = xml
        .strip_prefix("<?xml")
        .and_then(|rest| rest.split("?>").next())
        .unwrap_or("")
        .to_ascii_lowercase();
    declaration.split("encoding").skip(1).all(|encoding| {
        let name =
            encoding.trim_start_matches(|c: char| c.is_ascii_whitespace() || "='\"".contains(c));
        ["utf-8", "utf8", "us-ascii", "iso-8859-", "windows-125"]
            .iter()
            .any(|known| name.starts_with(known))
    })
}

/// What a `data:` address holds: `None` for another address, `Some(None)`
/// for data that cannot be read. The type it gives is left out, since a
/// decoder goes by the bytes.
fn data_of(address: &str) -> Option<Option<Vec<u8>>> {
    // An address is read without the tabs and line ends in it.
    let address = address.replace(['\t', '\n', '\r'], "");
    let address = address.trim();
    let scheme = address.get(..5)?;
    if !scheme.eq_ignore_ascii_case("data:") {
        return None;
    }
    let Some((kind, data)) = address[5..].split_once(',') else {
        return Some(None);
    };
    let mut data = percent_decoded(data);
    if !kind.trim_end().to_ascii_lowercase().ends_with("base64") {
        return Some(Some(data));
    }
    data.retain(|byte| !byte.is_ascii_whitespace());
    while data.last() == Some(&b'=') {
        data.pop();
    }
    Some(STANDARD_NO_PAD.decode(data).ok())
}

fn percent_decoded(text: &str) -> Vec<u8> {
    let digit = |byte: Option<&u8>| char::from(*byte?).to_digit(16);
    let bytes = text.as_bytes();
    let (mut out, mut at) = (Vec::with_capacity(bytes.len()), 0);
    while let Some(&byte) = bytes.get(at) {
        match (byte, digit(bytes.get(at + 1)), digit(bytes.get(at + 2))) {
            (b'%', Some(high), Some(low)) => {
                out.push((high * 16 + low) as u8);
                at += 3;
            }
            _ => {
                out.push(byte);
                at += 1;
            }
        }
    }
    out
}

/// Whether a picture of these sides is within [`MOST_PIXELS`].
pub fn fits(width: u32, height: u32) -> bool {
    u64::from(width) * u64::from(height) <= MOST_PIXELS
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

#[cfg(test)]
mod tests {
    use base64::engine::general_purpose::STANDARD;

    use super::*;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";
    const JPEG: &[u8] = b"\xff\xd8\xff\xe0\0\x10JFIF";
    const TIFF_LITTLE: &[u8] = b"II*\0\x08\0\0\0";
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
        assert!(small_enough(b"\xef\xbb\xbf\n<svg/>"));
        // A TGA whose first byte is the same.
        assert!(!small_enough(b"<\0\x0a\0\0\0\0\0"));
    }

    #[test]
    fn the_pictures_inside_an_svg_count() {
        let png = |side: u32| [PNG, &side.to_be_bytes(), &side.to_be_bytes()].concat();
        let data = |bytes: &[u8]| format!("data:image/png;base64,{}", STANDARD.encode(bytes));
        let svg = |inside: &str| {
            format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:x="http://www.w3.org/1999/xlink">{inside}</svg>"#
            )
        };
        let image = |address: &str| svg(&format!(r#"<image href="{address}"/>"#));
        let passes = |svg: String| small_enough(svg.as_bytes());
        let (small, huge) = (data(&png(100)), data(&png(20_000)));

        assert!(passes(svg("<rect/>")));
        assert!(passes(image(&small)));
        assert!(passes(image("#a")));
        assert!(passes(image("https://example.org/a.png")));
        assert!(!passes(image(&huge)));

        // Each way macOS was seen to draw the picture all the same.
        assert!(!passes(svg(&format!(r#"<image x:href="{huge}"/>"#))));
        assert!(!passes(image(&huge.replace("image/png", "text/plain"))));
        assert!(!passes(image(&huge.replace("image/png", ""))));
        assert!(!passes(image(&huge.replace("base64,", "base64, \n"))));
        let percent: String = png(20_000).iter().map(|b| format!("%{b:02X}")).collect();
        assert!(!passes(image(&format!("data:image/png,{percent}"))));
        assert!(!passes(image(&data(image(&huge).as_bytes()))), "an SVG in an SVG");
        assert!(passes(image(&data(image(&small).as_bytes()))));
        assert!(!passes(image(&huge.replace("data:", "da&#10;ta:"))));
        assert!(!passes(image(&format!("&#9;{huge}"))));
        assert!(!passes(svg(&format!(r#"<image HREF="{huge}"/>"#))));
        let entity = format!(r#"<!DOCTYPE svg [<!ENTITY a "{huge}">]>{}"#, image("&a;"));
        assert!(!passes(entity));
        assert!(!passes(format!(
            r#"<?xml version="1.0" encoding="UTF-7"?>{}"#,
            image("+AGQ-ata:image/png;base64,")
        )));
        assert!(!passes(format!(
            r#"<?xml version="1.0 encoding=utf-8" encoding="UTF-7"?>{}"#,
            image("#a")
        )));

        // Twelve that would each pass.
        let large = format!(r#"<image href="{}"/>"#, data(&png(8000)));
        assert!(passes(svg(&large)));
        assert!(!passes(svg(&large.repeat(12))));

        // What cannot be read is refused, and what other programs write is not.
        assert!(!passes(image("data:image/png;base64,!!")));
        assert!(!passes(image("data:image/png")));
        assert!(!passes(image(&huge.replace(',', ",iVBORw==="))));
        assert!(!passes("<svg><g>".into()));
        let mut around = image(&small);
        for _ in 0..4 {
            around = image(&data(around.as_bytes()));
        }
        assert!(!passes(around), "too many SVGs in one another");
        let latin = [
            br#"<?xml version="1.0" encoding="ISO-8859-1"?>
<!DOCTYPE svg PUBLIC "-//W3C//DTD SVG 1.1//EN" "http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd">
<svg><title>caf"#
                .as_slice(),
            b"\xe9</title></svg>",
        ];
        assert!(small_enough(&latin.concat()));
    }
}
