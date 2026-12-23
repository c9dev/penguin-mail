//! Markdown from the model, as Pango markup for GTK labels.

use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd};

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Converts Markdown to Pango markup: emphasis, code, links, headings, and
/// lists. Anything else becomes plain text.
pub fn to_pango(markdown: &str) -> String {
    let mut out = String::new();
    // The open link: its address, where its markup starts in `out`, and
    // the words it shows.
    let mut link: Option<(String, usize, String)> = None;
    // A stack of list counters: `None` for bullets, `Some(n)` for numbers.
    let mut lists: Vec<Option<u64>> = Vec::new();
    for event in Parser::new_ext(markdown, Options::ENABLE_STRIKETHROUGH) {
        match event {
            Event::Start(Tag::Strong) => out.push_str("<b>"),
            Event::End(TagEnd::Strong) => out.push_str("</b>"),
            Event::Start(Tag::Emphasis) => out.push_str("<i>"),
            Event::End(TagEnd::Emphasis) => out.push_str("</i>"),
            Event::Start(Tag::Strikethrough) => out.push_str("<s>"),
            Event::End(TagEnd::Strikethrough) => out.push_str("</s>"),
            Event::Start(Tag::Heading { level, .. }) => out.push_str(match level {
                HeadingLevel::H1 | HeadingLevel::H2 => "<span weight=\"semibold\" size=\"104%\">",
                _ => "<span weight=\"semibold\">",
            }),
            Event::End(TagEnd::Heading(_)) => out.push_str("</span>\n"),
            Event::Start(Tag::Link { dest_url, .. }) => {
                link = Some((dest_url.to_string(), out.len(), String::new()));
            }
            Event::End(TagEnd::Link) => {
                if let Some((address, start, words)) = link.take() {
                    let shown = out.split_off(start);
                    out.push_str(&link_markup(&address, &words, &shown));
                }
            }
            Event::Start(Tag::List(start)) => {
                if !out.is_empty() && !out.ends_with('\n') {
                    out.push('\n');
                }
                lists.push(start);
            }
            Event::End(TagEnd::List(_)) => {
                lists.pop();
                if lists.is_empty() {
                    out.push('\n');
                }
            }
            Event::Start(Tag::Item) => {
                let depth = lists.len().saturating_sub(1);
                out.push_str(&"    ".repeat(depth));
                match lists.last_mut() {
                    Some(Some(n)) => {
                        out.push_str(&format!("{n}. "));
                        *n += 1;
                    }
                    _ => out.push_str("• "),
                }
            }
            Event::End(TagEnd::Item) => {
                if !out.ends_with('\n') {
                    out.push('\n');
                }
            }
            Event::End(TagEnd::Paragraph) => {
                if lists.is_empty() {
                    out.push_str("\n\n");
                }
            }
            Event::Start(Tag::CodeBlock(_)) => out.push_str("<tt>"),
            Event::End(TagEnd::CodeBlock) => out.push_str("</tt>\n"),
            Event::Code(code) => {
                if let Some((_, _, words)) = &mut link {
                    words.push_str(&code);
                }
                out.push_str(&format!("<tt>{}</tt>", escape(&code)))
            }
            Event::Text(text) => {
                if let Some((_, _, words)) = &mut link {
                    words.push_str(&text);
                }
                out.push_str(&escape(&text))
            }
            Event::SoftBreak | Event::HardBreak => out.push('\n'),
            Event::Rule => out.push_str("\n───\n"),
            Event::Html(html) | Event::InlineHtml(html) => out.push_str(&escape(&html)),
            _ => {}
        }
    }
    out.trim_end().to_string()
}

/// A link from the model's words. Only a web or mail address is clickable,
/// and only when the app's link checks find nothing wrong with it; any other
/// address is printed as text, so the person sees where it goes. When the
/// words are not the address, the site follows them, and the tooltip holds
/// the whole address. `shown` is the words as markup.
fn link_markup(address: &str, words: &str, shown: &str) -> String {
    match mailrs_client::link_safety::inspect(address, words) {
        Some(link) if link.concern.is_none() => {
            let plain = words.trim().trim_end_matches('/');
            let same = [address, link.address.as_str()]
                .iter()
                .any(|a| a.trim_end_matches('/').trim_start_matches("mailto:") == plain);
            let site = if same {
                String::new()
            } else {
                format!(" ({})", escape(&link.site))
            };
            format!(
                "<a href=\"{}\" title=\"{}\">{shown}</a>{site}",
                escape(&link.address),
                escape(&link.address)
            )
        }
        Some(link) => format!("{shown} ({})", escape(&link.address)),
        None => format!("{shown} ({})", escape(address)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reply_headings_keep_a_compact_reading_scale() {
        for marker in ["#", "##", "###", "####", "#####", "######"] {
            let markup = to_pango(&format!("{marker} Title\n\nBody"));
            let (attrs, text, _) = gtk::pango::parse_markup(&markup, '\0').unwrap();
            assert_eq!(text.as_str(), "Title\nBody");
            for attr in attrs.iterator().attrs() {
                if let Some(scale) = attr.downcast_ref::<gtk::pango::AttrFloat>() {
                    assert!(
                        scale.value() <= 1.08,
                        "oversized reply heading: {}",
                        scale.value()
                    );
                }
            }
        }
    }

    #[test]
    fn markdown_becomes_escaped_pango() {
        assert_eq!(
            to_pango("**Two** <things> & `code`"),
            "<b>Two</b> &lt;things&gt; &amp; <tt>code</tt>"
        );
        assert_eq!(to_pango("Done:\n\n- one\n- two"), "Done:\n\n• one\n• two");
        assert_eq!(to_pango("1. a\n2. b"), "1. a\n2. b");
        assert_eq!(
            to_pango("[site](https://x.example/?a=1&b=2)"),
            "<a href=\"https://x.example/?a=1&amp;b=2\" title=\"https://x.example/?a=1&amp;b=2\">site</a> (x.example)"
        );
    }

    #[test]
    fn only_web_and_mail_links_are_clickable_and_the_rest_show_their_address() {
        for address in [
            "file:///etc/passwd",
            "smb://evil.example/share",
            "javascript:alert(1)",
        ] {
            let markup = to_pango(&format!("[Open the invoice]({address})"));
            assert!(!markup.contains("<a"), "{markup}");
            assert!(markup.contains(&escape(address)), "{markup}");
        }
        let mail = to_pango("[Write](mailto:ann@example.com)");
        assert!(
            mail.contains("<a href=\"mailto:ann@example.com\""),
            "{mail}"
        );
    }

    #[test]
    fn words_that_are_not_the_address_get_the_site_after_them() {
        let markup = to_pango("[Open the invoice](https://evil.example/?d=secret)");
        assert!(markup.ends_with("</a> (evil.example)"), "{markup}");
        assert!(
            markup.contains("title=\"https://evil.example/?d=secret\""),
            "{markup}"
        );
        let plain = to_pango("[https://x.example/](https://x.example/)");
        assert!(plain.ends_with("</a>"), "{plain}");
    }

    #[test]
    fn a_link_that_poses_as_another_site_is_not_clickable() {
        let markup = to_pango("[https://bank.example](https://evil.example/login)");
        assert!(!markup.contains("<a"), "{markup}");
        assert!(markup.contains("evil.example"), "{markup}");
    }
}
