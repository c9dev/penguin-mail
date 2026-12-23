//! A model's Markdown reply as blocks of styled text, for a window that
//! draws it with its own text widgets. The parse is the one the GTK pane
//! turns into Pango markup; here nothing becomes markup, so no reply can
//! carry a tag, and a link target is kept only when `super::links` finds
//! nothing wrong with it. The site it goes to, or the address of a link that
//! was not kept, follows its words.

use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};

use super::links::reply_link;

/// A run of text with one style.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    pub link: Option<String>,
}

/// One block of a reply, in reading order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    /// `level` is 1 to 6.
    Heading {
        level: u8,
        spans: Vec<Span>,
    },
    Paragraph(Vec<Span>),
    /// One list entry. `number` is `None` for a bullet. `depth` is 0 for
    /// the outer list.
    Item {
        depth: u8,
        number: Option<u64>,
        spans: Vec<Span>,
    },
    Quote(Vec<Span>),
    Code(String),
    Rule,
}

/// The style the events inside a tag add up to.
#[derive(Default)]
struct Style {
    bold: u32,
    italic: u32,
    strike: u32,
}

/// The link now being read.
struct Open {
    address: String,
    words: String,
    /// Its first span, which no text before it joins.
    first: usize,
}

/// Where the text now being read belongs.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Paragraph,
    Heading(u8),
}

/// The blocks of `markdown`. Anything the parser knows no block for, such
/// as a table, is read as its text.
pub fn blocks(markdown: &str) -> Vec<Block> {
    let mut out = Vec::new();
    let mut spans: Vec<Span> = Vec::new();
    let mut style = Style::default();
    let mut kind = Kind::Paragraph;
    let mut quotes = 0u32;
    // A stack of list counters: `None` for bullets, `Some(n)` for numbers.
    let mut lists: Vec<Option<u64>> = Vec::new();
    // The marker the item now open still owes its first block.
    let mut owed: Option<(u8, Option<u64>)> = None;
    let mut code: Option<String> = None;
    let mut link: Option<Open> = None;

    let push = |spans: &mut Vec<Span>,
                link: &mut Option<Open>,
                text: &str,
                style: &Style,
                code: bool| {
        let next = Span {
            text: text.to_string(),
            bold: style.bold > 0,
            italic: style.italic > 0,
            strike: style.strike > 0,
            code,
            link: None,
        };
        let mut starts = false;
        if let Some(link) = link {
            link.words.push_str(text);
            starts = spans.len() == link.first;
        }
        match spans.last_mut() {
            Some(last) if !starts && same_style(last, &next) => last.text.push_str(&next.text),
            _ => spans.push(next),
        }
    };
    let flush = |out: &mut Vec<Block>,
                 spans: &mut Vec<Span>,
                 kind: Kind,
                 quotes: u32,
                 owed: &mut Option<(u8, Option<u64>)>| {
        if spans.is_empty() {
            return;
        }
        let spans = std::mem::take(spans);
        out.push(match (kind, owed.take()) {
            (Kind::Heading(level), _) => Block::Heading { level, spans },
            (_, Some((depth, number))) => Block::Item {
                depth,
                number,
                spans,
            },
            (Kind::Paragraph, None) if quotes > 0 => Block::Quote(spans),
            (Kind::Paragraph, None) => Block::Paragraph(spans),
        });
    };

    for event in Parser::new_ext(markdown, Options::ENABLE_STRIKETHROUGH) {
        match event {
            Event::Start(Tag::Strong) => style.bold += 1,
            Event::End(TagEnd::Strong) => style.bold = style.bold.saturating_sub(1),
            Event::Start(Tag::Emphasis) => style.italic += 1,
            Event::End(TagEnd::Emphasis) => style.italic = style.italic.saturating_sub(1),
            Event::Start(Tag::Strikethrough) => style.strike += 1,
            Event::End(TagEnd::Strikethrough) => style.strike = style.strike.saturating_sub(1),
            Event::Start(Tag::Link { dest_url, .. }) => {
                link = Some(Open {
                    address: dest_url.trim().to_string(),
                    words: String::new(),
                    first: spans.len(),
                });
            }
            Event::End(TagEnd::Link) => {
                let Some(read) = link.take() else { continue };
                let shown = reply_link(&read.address, &read.words);
                for span in spans.iter_mut().skip(read.first) {
                    span.link = shown.address.clone();
                }
                if !shown.after.is_empty() {
                    push(&mut spans, &mut link, &shown.after, &style, false);
                }
            }
            Event::Start(Tag::Heading { level, .. }) => {
                flush(&mut out, &mut spans, kind, quotes, &mut owed);
                kind = Kind::Heading(level as u8);
            }
            Event::End(TagEnd::Heading(_)) => {
                flush(&mut out, &mut spans, kind, quotes, &mut owed);
                kind = Kind::Paragraph;
            }
            Event::Start(Tag::BlockQuote(_)) => {
                flush(&mut out, &mut spans, kind, quotes, &mut owed);
                quotes += 1;
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                flush(&mut out, &mut spans, kind, quotes, &mut owed);
                quotes = quotes.saturating_sub(1);
            }
            Event::Start(Tag::List(start)) => {
                flush(&mut out, &mut spans, kind, quotes, &mut owed);
                lists.push(start);
            }
            Event::End(TagEnd::List(_)) => {
                flush(&mut out, &mut spans, kind, quotes, &mut owed);
                lists.pop();
            }
            Event::Start(Tag::Item) => {
                // The text of an outer item before a nested list is its own
                // block, so the nested items follow it.
                flush(&mut out, &mut spans, kind, quotes, &mut owed);
                let depth = lists.len().saturating_sub(1) as u8;
                let number = match lists.last_mut() {
                    Some(Some(n)) => {
                        let now = *n;
                        *n += 1;
                        Some(now)
                    }
                    _ => None,
                };
                owed = Some((depth, number));
            }
            Event::End(TagEnd::Item) => {
                flush(&mut out, &mut spans, kind, quotes, &mut owed);
                owed = None;
            }
            Event::Start(Tag::Paragraph) => {}
            Event::End(TagEnd::Paragraph) => flush(&mut out, &mut spans, kind, quotes, &mut owed),
            Event::Start(Tag::CodeBlock(_)) => {
                flush(&mut out, &mut spans, kind, quotes, &mut owed);
                code = Some(String::new());
            }
            Event::End(TagEnd::CodeBlock) => {
                if let Some(text) = code.take() {
                    out.push(Block::Code(text.trim_end_matches('\n').to_string()));
                }
            }
            Event::Code(text) => push(&mut spans, &mut link, &text, &style, true),
            Event::Text(text) | Event::Html(text) | Event::InlineHtml(text) => match &mut code {
                Some(block) => block.push_str(&text),
                None => push(&mut spans, &mut link, &text, &style, false),
            },
            Event::SoftBreak | Event::HardBreak => push(&mut spans, &mut link, "\n", &style, false),
            Event::Rule => {
                flush(&mut out, &mut spans, kind, quotes, &mut owed);
                out.push(Block::Rule);
            }
            _ => {}
        }
    }
    flush(&mut out, &mut spans, kind, quotes, &mut owed);
    out
}

fn same_style(a: &Span, b: &Span) -> bool {
    (a.bold, a.italic, a.strike, a.code, &a.link) == (b.bold, b.italic, b.strike, b.code, &b.link)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(text: &str) -> Span {
        Span {
            text: text.into(),
            ..Span::default()
        }
    }

    #[test]
    fn headings_keep_their_level() {
        let all = blocks("# One\n\n### Three\n\nBody");
        assert_eq!(
            all,
            [
                Block::Heading {
                    level: 1,
                    spans: vec![plain("One")]
                },
                Block::Heading {
                    level: 3,
                    spans: vec![plain("Three")]
                },
                Block::Paragraph(vec![plain("Body")]),
            ]
        );
    }

    #[test]
    fn bold_italic_and_code_spans_nest() {
        let Block::Paragraph(spans) = &blocks("**a *b* `c`** d")[0] else {
            panic!("a paragraph");
        };
        let styled: Vec<_> = spans
            .iter()
            .map(|s| (s.text.as_str(), s.bold, s.italic, s.code))
            .collect();
        assert_eq!(
            styled,
            [
                ("a ", true, false, false),
                ("b", true, true, false),
                (" ", true, false, false),
                ("c", true, false, true),
                (" d", false, false, false),
            ]
        );
    }

    #[test]
    fn a_list_keeps_numbers_and_depth() {
        let all = blocks("1. a\n2. b\n   - c\n3. d");
        let items: Vec<_> = all
            .iter()
            .map(|b| match b {
                Block::Item {
                    depth,
                    number,
                    spans,
                } => (*depth, *number, spans[0].text.clone()),
                other => panic!("an item, not {other:?}"),
            })
            .collect();
        assert_eq!(
            items,
            [
                (0, Some(1), "a".to_string()),
                (0, Some(2), "b".to_string()),
                (1, None, "c".to_string()),
                (0, Some(3), "d".to_string()),
            ]
        );
    }

    #[test]
    fn a_fenced_block_is_one_code_block_with_its_text() {
        assert_eq!(
            blocks("Run:\n\n```sh\nls -l\ncd ..\n```\n\nDone"),
            [
                Block::Paragraph(vec![plain("Run:")]),
                Block::Code("ls -l\ncd ..".into()),
                Block::Paragraph(vec![plain("Done")]),
            ]
        );
    }

    #[test]
    fn a_quote_is_a_quote_block() {
        assert_eq!(blocks("> said so"), [Block::Quote(vec![plain("said so")])]);
    }

    #[test]
    fn a_rule_is_a_rule() {
        assert_eq!(
            blocks("a\n\n---\n\nb"),
            [
                Block::Paragraph(vec![plain("a")]),
                Block::Rule,
                Block::Paragraph(vec![plain("b")]),
            ]
        );
    }

    #[test]
    fn only_web_and_mail_links_are_links() {
        let link = |markdown: &str| {
            let Block::Paragraph(spans) = &blocks(markdown)[0] else {
                panic!("a paragraph");
            };
            spans[0].link.clone()
        };
        assert_eq!(
            link("[site](https://x.example/?a=1&b=2)").as_deref(),
            Some("https://x.example/?a=1&b=2")
        );
        assert_eq!(
            link("[me](mailto:a@x.example)").as_deref(),
            Some("mailto:a@x.example")
        );
        assert_eq!(link("[bad](javascript:alert(1))"), None);
        assert_eq!(link("[file](file:///etc/passwd)"), None);
        let Block::Paragraph(spans) = &blocks("[bad](javascript:alert(1))")[0] else {
            panic!("a paragraph");
        };
        assert_eq!(
            spans[0].text, "bad (javascript:alert(1))",
            "the words stay, and say where it goes"
        );
    }

    #[test]
    fn a_link_says_its_site_and_one_that_poses_stays_text() {
        let spans = |markdown: &str| match blocks(markdown).swap_remove(0) {
            Block::Paragraph(spans) => spans
                .into_iter()
                .map(|span| (span.text, span.link.is_some()))
                .collect::<Vec<_>>(),
            other => panic!("a paragraph, not {other:?}"),
        };
        let text = |words: &str, link| (words.to_string(), link);
        assert_eq!(
            spans("See [the **full** guide](https://docs.example.com/a) now"),
            [
                text("See ", false),
                text("the ", true),
                text("full", true),
                text(" guide", true),
                text(" (example.com) now", false),
            ]
        );
        assert_eq!(
            spans("Go to [bank.com](https://evil.example/in)"),
            [
                text("Go to ", false),
                text("bank.com (https://evil.example/in)", false),
            ]
        );
    }

    #[test]
    fn raw_html_and_angle_brackets_are_plain_text() {
        assert_eq!(
            blocks("A <b>bold</b> & <things>"),
            [Block::Paragraph(vec![plain("A <b>bold</b> & <things>")])]
        );
    }

    #[test]
    fn an_unfinished_marker_while_streaming_is_text() {
        assert_eq!(
            blocks("It is **half"),
            [Block::Paragraph(vec![plain("It is **half")])]
        );
    }

    #[test]
    fn a_line_break_inside_a_paragraph_stays_a_line_break() {
        assert_eq!(
            blocks("one\ntwo"),
            [Block::Paragraph(vec![plain("one\ntwo")])]
        );
    }

    #[test]
    fn nothing_is_nothing() {
        assert!(blocks("").is_empty());
        assert!(blocks("  \n\n").is_empty());
    }
}
