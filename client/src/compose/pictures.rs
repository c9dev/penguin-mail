//! Pictures held aside while Format rewrites the lines around them.
//!
//! Format reads the writer's lines as Markdown and styles them again, and
//! Markdown has no way to read a picture. Each one goes into the lines as
//! the object replacement character, the one a text buffer reports in a
//! picture's place, and the formatted lines name the picture where that
//! character ends up. Markdown keeps the order of the characters it reads,
//! so the first placeholder after the rewrite is the first picture before
//! it, and the buffer keeps each picture in the anchor it already had.

use crate::richtext::{BlockKind, RichBody, Span};
use crate::stray_markdown::Conversion;

/// What stands in for a picture while its lines are rewritten.
pub const HELD: char = '\u{fffc}';

/// Puts a placeholder where each picture in `body` sits, and gives back
/// the pictures in the order they appeared.
pub fn hold(body: &mut RichBody) -> Vec<Span> {
    let mut held = Vec::new();
    for span in body.blocks.iter_mut().flat_map(|b| b.spans.iter_mut()) {
        if span.image.is_some() {
            held.push(std::mem::replace(span, Span::plain(HELD)));
        }
    }
    held
}

/// The content id a picture inserted into the body goes out under.
pub fn new_cid() -> String {
    format!("{}@mailrs", mailrs_gmail::random_token(9))
}

/// The picture type the first bytes of a file say it has, for the formats
/// a mail client shows. `None` for any other file.
pub fn type_of_bytes(bytes: &[u8]) -> Option<&'static str> {
    const SIGNATURES: [(&[u8], &str); 5] = [
        (b"\x89PNG\r\n\x1a\n", "image/png"),
        (b"\xff\xd8\xff", "image/jpeg"),
        (b"GIF87a", "image/gif"),
        (b"GIF89a", "image/gif"),
        (b"II*\0", "image/tiff"),
    ];
    if let Some((_, kind)) = SIGNATURES.iter().find(|(start, _)| bytes.starts_with(start)) {
        return Some(kind);
    }
    if bytes.starts_with(b"MM\0*") {
        return Some("image/tiff");
    }
    // WebP is a RIFF container with its name at byte 8.
    (bytes.len() > 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP").then_some("image/webp")
}

/// The alt text a picture inserted from `file_name` starts with: the name
/// without its extension, and without square brackets, which would end a
/// Markdown picture's alt text early.
pub fn alt_from_file_name(file_name: &str) -> String {
    let stem = std::path::Path::new(file_name)
        .file_stem()
        .map_or_else(|| file_name.into(), |stem| stem.to_string_lossy());
    let alt: String = stem.chars().filter(|c| !matches!(c, '[' | ']')).collect();
    alt.trim().to_string()
}

/// Puts `pictures` back in `body`, one at each placeholder, in order. A
/// placeholder left with no picture to show goes.
pub fn restore(body: &mut RichBody, pictures: &[Span]) {
    let mut pictures = pictures.iter();
    for block in &mut body.blocks {
        if !block.spans.iter().any(|s| s.text.contains(HELD)) {
            continue;
        }
        if block.kind == BlockKind::TableRow {
            block.map_table_cells(|cell| restore_spans(cell, &mut pictures));
        } else {
            restore_spans(&mut block.spans, &mut pictures);
        }
    }
}

/// Puts `pictures` back in `spans`, one at each placeholder, in order.
fn restore_spans(spans: &mut Vec<Span>, pictures: &mut std::slice::Iter<'_, Span>) {
    let mut restored = Vec::with_capacity(spans.len() + 2);
    for span in spans.drain(..) {
        if span.image.is_some() || !span.text.contains(HELD) {
            restored.push(span);
            continue;
        }
        let mut pieces = span.text.split(HELD).peekable();
        while let Some(piece) = pieces.next() {
            if !piece.is_empty() {
                restored.push(Span {
                    text: piece.to_string(),
                    ..span.clone()
                });
            }
            if pieces.peek().is_some()
                && let Some(picture) = pictures.next()
            {
                restored.push(picture.clone());
            }
        }
    }
    *spans = restored;
}

/// The runs of `lines` that `convert` finds, each with its styled lines.
/// A picture goes through as a placeholder, which no Markdown reads as
/// anything, and is back in the styled lines where the placeholder lands.
pub fn converted(
    lines: &RichBody,
    convert: fn(&RichBody) -> Vec<Conversion>,
) -> Vec<Conversion> {
    let mut held_lines = lines.clone();
    hold(&mut held_lines);
    let mut found = convert(&held_lines);
    for conversion in &mut found {
        let mut part = RichBody {
            blocks: lines.blocks[conversion.lines.clone()].to_vec(),
        };
        let held = hold(&mut part);
        restore(&mut conversion.body, &held);
    }
    found
}

/// Puts each conversion's lines in place of the lines it replaces.
pub fn apply(body: &mut RichBody, found: Vec<Conversion>) {
    // From the bottom up, so the line numbers above stay true.
    for conversion in found.into_iter().rev() {
        body.blocks
            .splice(conversion.lines.clone(), conversion.body.blocks);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::richtext::{Block, BlockKind};

    fn picture(cid: &str) -> Span {
        Span::image("image", format!("cid:{cid}"))
    }

    #[test]
    fn a_picture_becomes_a_placeholder_in_its_line() {
        let mut body = RichBody {
            blocks: vec![Block::new(
                BlockKind::Paragraph,
                vec![Span::plain("Look "), picture("a"), Span::plain(" here")],
            )],
        };
        let held = hold(&mut body);
        assert_eq!(held, vec![picture("a")]);
        assert_eq!(body.blocks[0].text(), "Look \u{fffc} here");
        assert!(body.blocks[0].spans.iter().all(|s| s.image.is_none()));
    }

    #[test]
    fn pictures_come_back_in_order_through_markdown() {
        // Markdown typed as plain lines, with a picture after the heading
        // and one at the start of the second item.
        let line = |spans: Vec<Span>| Block::new(BlockKind::Paragraph, spans);
        let mut lines = RichBody {
            blocks: vec![
                line(vec![Span::plain("# Plan"), picture("a")]),
                line(vec![]),
                line(vec![Span::plain("- soup")]),
                line(vec![Span::plain("- "), picture("b"), Span::plain("salad")]),
            ],
        };
        let mut wanted = RichBody::from_markdown("# Plan\n\n- soup\n- salad");
        wanted.blocks[0].spans.push(picture("a"));
        wanted.blocks[3].spans.insert(0, picture("b"));
        let held = hold(&mut lines);
        // Format reads the lines' text as the writer typed it.
        let typed: Vec<String> = lines.blocks.iter().map(Block::text).collect();
        let mut formatted = RichBody::from_markdown(&typed.join("\n"));
        restore(&mut formatted, &held);
        assert_eq!(formatted, wanted, "{}", formatted.to_markdown());
    }

    #[test]
    fn a_picture_in_a_table_cell_keeps_the_rows_shape() {
        let line = |spans: Vec<Span>| Block::new(BlockKind::Paragraph, spans);
        let mut lines = RichBody {
            blocks: vec![
                line(vec![Span::plain("| Day | Note |")]),
                line(vec![Span::plain("| --- | --- |")]),
                line(vec![
                    Span::plain("| "),
                    picture("a"),
                    Span::plain(" | a \\| b |"),
                ]),
            ],
        };
        let held = hold(&mut lines);
        let typed: Vec<String> = lines.blocks.iter().map(Block::text).collect();
        let mut formatted = RichBody::from_markdown(&typed.join("\n"));
        restore(&mut formatted, &held);
        let html = formatted.to_html();
        assert!(html.contains("a | b</td>"), "{html}");
        assert!(!html.contains("<td>b</td>"), "{html}");
    }

    #[test]
    fn a_placeholder_in_styled_words_splits_them() {
        let mut body = RichBody::from_markdown(&format!("**bold {HELD} words**"));
        restore(&mut body, &[picture("a")]);
        let spans = &body.blocks[0].spans;
        assert_eq!(spans.len(), 3, "{spans:?}");
        assert_eq!(spans[0].text, "bold ");
        assert!(spans[0].style.bold);
        assert_eq!(spans[1], picture("a"));
        assert_eq!(spans[2].text, " words");
        assert!(spans[2].style.bold);
    }

    #[test]
    fn a_picture_is_known_by_its_first_bytes() {
        assert_eq!(type_of_bytes(b"\x89PNG\r\n\x1a\nrest"), Some("image/png"));
        assert_eq!(type_of_bytes(b"\xff\xd8\xff\xe0rest"), Some("image/jpeg"));
        assert_eq!(type_of_bytes(b"GIF89a.."), Some("image/gif"));
        assert_eq!(type_of_bytes(b"RIFF\0\0\0\0WEBPVP8 "), Some("image/webp"));
        assert_eq!(type_of_bytes(b"MM\0*\0\0"), Some("image/tiff"));
        assert_eq!(type_of_bytes(b"%PDF-1.7"), None);
        assert_eq!(type_of_bytes(b""), None);
    }

    #[test]
    fn content_ids_differ_and_name_the_app() {
        let (a, b) = (new_cid(), new_cid());
        assert_ne!(a, b);
        assert!(a.ends_with("@mailrs"), "{a}");
    }

    #[test]
    fn a_picture_from_a_file_is_described_by_its_name() {
        assert_eq!(alt_from_file_name("Beach at dusk.jpeg"), "Beach at dusk");
        assert_eq!(alt_from_file_name("plan.v2.png"), "plan.v2");
        assert_eq!(alt_from_file_name("scan"), "scan");
    }

    #[test]
    fn brackets_leave_a_file_name_so_markdown_can_hold_it() {
        assert_eq!(alt_from_file_name("[draft] map.png"), "draft map");
    }

    #[test]
    fn a_placeholder_with_no_picture_goes() {
        let mut body = RichBody::from_markdown(&format!("one {HELD}{HELD} two"));
        restore(&mut body, &[picture("a")]);
        assert_eq!(body.blocks[0].spans[1], picture("a"));
        assert_eq!(body.blocks[0].text(), "one image two");
    }

    #[test]
    fn converted_lines_take_their_pictures_with_them_and_apply_in_place() {
        let line = |spans: Vec<Span>| Block::new(BlockKind::Paragraph, spans);
        let mut body = RichBody {
            blocks: vec![
                line(vec![Span::plain("Hello")]),
                line(vec![Span::plain("## Title"), picture("a")]),
                line(vec![Span::plain("bye")]),
            ],
        };
        let found = converted(&body, crate::stray_markdown::every_conversion);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].lines, 0..3);
        apply(&mut body, found);
        let heading = body
            .blocks
            .iter()
            .find(|b| b.kind == BlockKind::Heading(2))
            .expect("the line is a heading now");
        assert_eq!(heading.spans.last(), Some(&picture("a")));
        let words: Vec<String> = body.blocks.iter().map(Block::text).collect();
        assert!(words.iter().any(|w| w == "Hello") && words.iter().any(|w| w == "bye"));
    }
}
