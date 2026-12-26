//! Templates in the composer: what a placeholder stands for, and filling a
//! saved body in with it.
//!
//! A template is stored as it was written, placeholders and all, and the
//! expansion happens on the way into a message. That way one saved body
//! greets whoever it is sent to, and editing the template later still shows
//! `{{first_name}}` rather than the last person it went to.

use chrono::{DateTime, Local};
use mailrs_domain::Address;
use mailrs_domain::translate::{date_locale, gettext};

use crate::compose::writing::{rich_writing_lines, writing_lines};
use crate::richtext::{Block, BlockKind, RichBody, Span};

/// What the placeholders stand for at the moment a template goes in.
pub struct Filling {
    /// The first recipient, when the message has one.
    pub recipient: Option<Address>,
    pub subject: String,
    /// Today, as [`today`] writes it.
    pub date: String,
}

/// The day `{{date}}` becomes: "9 June 2025", or "9 de junho de 2025"
/// in a Portuguese window. The writer writes a template in the language
/// they read, so the date follows the interface like every other date.
pub fn today(now: DateTime<Local>) -> String {
    now.format_localized(&gettext("%-d %B %Y"), date_locale())
        .to_string()
}

/// Fills every placeholder in `text`. A name that stands for nothing stays
/// as it was written, because a body may hold braces of its own.
pub fn expand(text: &str, filling: &Filling) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("{{") {
        let (before, marked) = rest.split_at(at);
        out.push_str(before);
        let Some(end) = marked.find("}}") else {
            out.push_str(marked);
            return out;
        };
        match value(marked[2..end].trim(), filling) {
            Some(filled) => out.push_str(&filled),
            None => out.push_str(&marked[..end + 2]),
        }
        rest = &marked[end + 2..];
    }
    out.push_str(rest);
    out
}

/// `body` with its placeholders filled, every style left where it was.
pub fn fill(body: &RichBody, filling: &Filling) -> RichBody {
    let blocks = body
        .blocks
        .iter()
        .map(|block| {
            if block.kind == BlockKind::TableRow {
                let mut filled = block.clone();
                filled.map_table_cells(|cell| {
                    for span in cell {
                        span.text = expand(&span.text, filling);
                    }
                });
                return filled;
            }
            Block {
                kind: block.kind,
                quote: block.quote,
                align: block.align,
                spans: block
                    .spans
                    .iter()
                    .map(|span| fill_span(span, filling))
                    .collect(),
                table: block.table.clone(),
            }
        })
        .collect();
    RichBody { blocks }
}

fn fill_span(span: &Span, filling: &Filling) -> Span {
    Span {
        text: expand(&span.text, filling),
        ..span.clone()
    }
}

/// Puts `template` into `body`, its placeholders filled for the message
/// `filling` describes. It goes in under what is written, with an empty
/// line between when something stands there. A template with a subject
/// hands it back, filled, for a message that has none of its own; the
/// body's placeholders then fill with that subject.
pub fn insert(
    body: &mut RichBody,
    template: &mailrs_store::templates::Template,
    filling: &mut Filling,
) -> Option<String> {
    let mut given = None;
    if filling.subject.trim().is_empty() && !template.subject.trim().is_empty() {
        let subject = expand(&template.subject, filling).trim().to_string();
        filling.subject.clone_from(&subject);
        given = Some(subject);
    }
    let filled = fill(&RichBody::from_markdown(&template.markdown), filling);
    if body.is_empty() {
        // Nothing the writer wrote stands in the way, but a quote or a
        // signature below an empty line might.
        let quoted = body.blocks.iter().any(|block| block.quote > 0);
        if !quoted {
            body.blocks = filled.blocks;
            return given;
        }
    }
    if body.blocks.last().is_some_and(|last| !last.is_blank()) {
        body.blocks.push(Block::default());
    }
    body.blocks.extend(filled.blocks);
    given
}

/// What one placeholder stands for, or nothing when the name is not one of
/// ours. A recipient who gave no display name stands in with their address,
/// so a greeting names something they recognize either way.
fn value(name: &str, filling: &Filling) -> Option<String> {
    let recipient = filling.recipient.as_ref();
    Some(match name {
        "first_name" => recipient.map_or_else(String::new, |to| {
            to.display().split_whitespace().next().unwrap_or("").into()
        }),
        "name" => recipient.map_or_else(String::new, |to| to.display().into()),
        "email" => recipient.map_or_else(String::new, |to| to.email.clone()),
        "subject" => filling.subject.clone(),
        "date" => filling.date.clone(),
        _ => return None,
    })
}

/// What a saved template's row says under the name: the subject, or the
/// first line of the body when the template leaves the subject alone.
pub fn summary(template: &mailrs_store::templates::Template) -> String {
    let subject = template.subject.trim();
    if !subject.is_empty() {
        return subject.to_string();
    }
    template
        .markdown
        .lines()
        .find(|line| !line.trim().is_empty())
        .map_or_else(|| gettext("Empty"), |line| line.trim().to_string())
}

/// A template as the editor wrote it, with the name and subject trimmed,
/// or the words that say what is missing.
pub fn checked(
    id: Option<i64>,
    name: &str,
    subject: &str,
    markdown: &str,
) -> Result<mailrs_store::templates::Template, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(gettext("Give the template a name"));
    }
    Ok(mailrs_store::templates::Template {
        id: id.unwrap_or_default(),
        name: name.to_string(),
        subject: subject.trim().to_string(),
        markdown: markdown.to_string(),
    })
}

/// The writer's own words in `body` as Markdown, for a template: nothing
/// from `signature` or the quote below it, and no pictures, whose bytes a
/// template does not keep. The flag says a picture was left out. A
/// signature the writer changed is theirs, and stays.
pub fn words_of(body: &RichBody, signature: &str, separator: bool) -> (String, bool) {
    let end = rich_writing_lines(body, signature, separator)
        .or_else(|_| rich_writing_lines(body, "", separator))
        .unwrap_or(body.blocks.len());
    without_pictures(RichBody {
        blocks: body.blocks[..end].to_vec(),
    })
}

/// [`words_of`] for a body written as Markdown.
pub fn words_of_markdown(markdown: &str, signature: &str, separator: bool) -> (String, bool) {
    let lines: Vec<String> = markdown.split('\n').map(str::to_string).collect();
    let end = writing_lines(&lines, signature, separator)
        .or_else(|_| writing_lines(&lines, "", separator))
        .unwrap_or(lines.len());
    without_markdown_pictures(&lines[..end].join("\n"))
}

/// `body` as Markdown without its pictures and the blank lines at its end,
/// and whether a picture was there.
pub fn without_pictures(mut body: RichBody) -> (String, bool) {
    let mut left = false;
    for block in &mut body.blocks {
        block.spans.retain(|span| {
            left |= span.image.is_some();
            span.image.is_none()
        });
    }
    while body.blocks.last().is_some_and(Block::is_blank) {
        body.blocks.pop();
    }
    (body.to_markdown(), left)
}

/// `markdown` without its `![alt](cid:…)` pictures and the blank lines at
/// its end, and whether a picture was there.
pub fn without_markdown_pictures(markdown: &str) -> (String, bool) {
    let mut out = String::new();
    let mut rest = markdown;
    let mut left = false;
    while let Some(at) = rest.find("![") {
        let picture = rest[at..]
            .find("](cid:")
            .and_then(|mid| rest[at + mid..].find(')').map(|end| at + mid + end + 1));
        match picture {
            Some(end) => {
                out.push_str(&rest[..at]);
                rest = &rest[end..];
                left = true;
            }
            None => {
                out.push_str(&rest[..at + 2]);
                rest = &rest[at + 2..];
            }
        }
    }
    out.push_str(rest);
    (out.trim_end().to_string(), left)
}

/// What the composer says once a template is kept.
pub fn saved_line(left_pictures: bool) -> String {
    match left_pictures {
        true => gettext("Template saved without its pictures"),
        false => gettext("Template saved"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::richtext::{BlockKind, Style};

    fn filling(name: Option<&str>, email: &str) -> Filling {
        Filling {
            recipient: Some(Address {
                name: name.map(str::to_string),
                email: email.into(),
            }),
            subject: "Lunch plans".into(),
            date: "9 June 2025".into(),
        }
    }

    #[test]
    fn a_template_keeps_the_writers_words_and_nothing_below_them() {
        let reply = "Hi {{first_name}},\n\n**Yes**, it is on.\n\n-- \nDana\n\n\
                     On Monday, Ann wrote:\n> Is it on?";
        let words = "Hi {{first_name}},\n\n**Yes**, it is on.";
        assert_eq!(
            words_of_markdown(reply, "Dana", true),
            (words.to_string(), false)
        );
        let rich = RichBody::from_markdown(reply);
        assert_eq!(words_of(&rich, "Dana", true), (words.to_string(), false));
        // A sign-off the writer changed is their own words; the quote is not.
        for (text, left) in [
            words_of_markdown(reply, "Dana Reyes", true),
            words_of(&rich, "Dana Reyes", true),
        ] {
            assert!(text.contains("Dana") && !text.contains("Is it on?"), "{text}");
            assert!(!left);
        }
    }

    #[test]
    fn a_template_leaves_its_pictures_out_and_says_so() {
        let body = "Look:\n\n![a chart](cid:abc@mail)\n\nBye ![web](https://x.example/a.png)";
        let (text, left) = words_of_markdown(body, "", true);
        assert_eq!(text, "Look:\n\n\n\nBye ![web](https://x.example/a.png)");
        assert!(left);
        let (text, left) = words_of(&RichBody::from_markdown(body), "", true);
        assert!(left && !text.contains("chart") && text.contains("Bye"), "{text}");
        assert_eq!(saved_line(left), "Template saved without its pictures");
        assert_eq!(saved_line(false), "Template saved");
    }

    #[test]
    fn the_date_speaks_the_language_of_the_interface() {
        use chrono::TimeZone;
        let now = Local.with_ymd_and_hms(2025, 6, 9, 12, 0, 0).unwrap();
        assert_eq!(today(now), "9 June 2025");
        // Each test runs on its own thread, which keeps the locale here.
        mailrs_domain::translate::set_date_locale("pt_PT");
        assert_eq!(today(now), "9 junho 2025");
    }

    #[test]
    fn every_placeholder_becomes_what_it_stands_for() {
        let filled = expand(
            "Hi {{first_name}}, about {{subject}}. {{name}} <{{email}}>, {{date}}.",
            &filling(Some("Ann Silva"), "ann@example.com"),
        );
        assert_eq!(
            filled,
            "Hi Ann, about Lunch plans. Ann Silva <ann@example.com>, 9 June 2025."
        );
    }

    #[test]
    fn a_recipient_with_no_name_stands_in_with_their_address() {
        let filling = filling(None, "ann.silva@example.com");
        assert_eq!(
            expand("Hi {{first_name}},", &filling),
            "Hi ann.silva@example.com,"
        );
        assert_eq!(
            expand("{{name}} {{email}}", &filling),
            "ann.silva@example.com ann.silva@example.com"
        );
    }

    #[test]
    fn a_name_of_one_word_is_the_first_name_too() {
        let filling = filling(Some("Ann"), "ann@example.com");
        assert_eq!(expand("Hi {{first_name}},", &filling), "Hi Ann,");
        assert_eq!(expand("Hi {{name}},", &filling), "Hi Ann,");
    }

    #[test]
    fn braces_that_name_nothing_stay_as_they_were_written() {
        let filling = filling(Some("Ann"), "ann@example.com");
        let body = "Use {{count}} in {braces}, send {\"a\": 1}, and end on {{";
        assert_eq!(expand(body, &filling), body);
        assert_eq!(
            expand("{{ name }} reads the same as {{name}}", &filling),
            "Ann reads the same as Ann"
        );
    }

    #[test]
    fn a_message_with_no_recipient_yet_drops_the_name() {
        let filling = Filling {
            recipient: None,
            subject: String::new(),
            date: "9 June 2025".into(),
        };
        assert_eq!(expand("Hi {{first_name}}!", &filling), "Hi !");
    }

    #[test]
    fn a_filled_body_keeps_its_styling() {
        let body = RichBody::from_markdown("Hi **{{first_name}}**,\n\n- on {{date}}");
        let filled = fill(&body, &filling(Some("Ann Silva"), "ann@example.com"));
        assert_eq!(filled.blocks[0].text(), "Hi Ann,");
        assert_eq!(
            filled.blocks[0].spans[1].style,
            Style {
                bold: true,
                ..Style::default()
            }
        );
        let last = filled.blocks.last().unwrap();
        assert_eq!(last.kind, BlockKind::Bullet);
        assert_eq!(last.text(), "on 9 June 2025");
    }

    #[test]
    fn a_filled_table_keeps_its_shape() {
        let body =
            RichBody::from_markdown("| Name | Note |\n| --- | --- |\n| {{first_name}} | a \\| b |");
        let filled = fill(&body, &filling(Some("Ann Silva"), "ann@example.com"));
        let html = filled.to_html();
        assert!(html.contains("Ann</td>"), "{html}");
        assert!(html.contains("a | b</td>"), "{html}");
        assert_eq!(
            filled.to_markdown(),
            "| Name | Note |\n| --- | --- |\n| Ann | a \\| b |"
        );
    }

    fn saved(subject: &str, markdown: &str) -> mailrs_store::templates::Template {
        mailrs_store::templates::Template {
            id: 1,
            name: "Thanks".into(),
            subject: subject.into(),
            markdown: markdown.into(),
        }
    }

    #[test]
    fn a_template_summary_falls_back_to_its_first_line() {
        assert_eq!(super::summary(&saved(" Hello ", "Body")), "Hello");
        assert_eq!(super::summary(&saved("", "\n  First \nSecond")), "First");
        assert_eq!(super::summary(&saved("", "  \n")), "Empty");
    }

    #[test]
    fn a_template_without_a_name_is_refused() {
        assert_eq!(
            super::checked(None, "  ", "s", "b").unwrap_err(),
            "Give the template a name"
        );
        let template = super::checked(Some(4), " Thanks ", " Re ", "Body ").unwrap();
        assert_eq!(
            (template.id, template.name.as_str(), template.subject.as_str(), template.markdown.as_str()),
            (4, "Thanks", "Re", "Body ")
        );
    }

    #[test]
    fn a_template_goes_in_at_the_end_of_what_was_written() {
        let template = saved("", "Thanks, {{first_name}}.");
        let mut filling = filling(Some("Ann Silva"), "ann@example.com");
        let mut body = RichBody::from_markdown("Hello there");
        assert_eq!(insert(&mut body, &template, &mut filling), None);
        let lines: Vec<String> = body.blocks.iter().map(Block::text).collect();
        assert_eq!(lines, ["Hello there", "", "Thanks, Ann."]);
        // An empty body takes it as it is.
        let mut empty = RichBody::default();
        insert(&mut empty, &template, &mut filling);
        let lines: Vec<String> = empty.blocks.iter().map(Block::text).collect();
        assert_eq!(lines, ["Thanks, Ann."]);
    }

    #[test]
    fn a_template_subject_goes_to_a_message_with_none() {
        let template = saved("Re: {{subject}} for {{first_name}}", "Body");
        let mut with = filling(Some("Ann Silva"), "ann@example.com");
        // The message has a subject already: it stays.
        let mut body = RichBody::default();
        assert_eq!(insert(&mut body, &template, &mut with), None);
        assert_eq!(with.subject, "Lunch plans");
        // With none, the template's fills in and the body fills with it.
        let mut none = filling(Some("Ann Silva"), "ann@example.com");
        none.subject = String::new();
        let template = saved("Lunch with {{first_name}}", "About {{subject}}");
        let mut body = RichBody::default();
        let given = insert(&mut body, &template, &mut none);
        assert_eq!(given.as_deref(), Some("Lunch with Ann"));
        assert_eq!(body.blocks[0].text(), "About Lunch with Ann");
    }
}
