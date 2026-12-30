//! A contact can supply a formatted number or a tel URI. Only offer actions
//! when the whole value names one destination.

use mailrs_domain::translate::{fill, gettext};

use super::page::{Icon, Line};

/// A link for the desktop, named with the number as the person sees it.
#[derive(Clone)]
pub struct Action {
    /// The app name in the message menu. A call has its own button.
    pub menu_item: Option<String>,
    pub uri: String,
    pub label: String,
    pub failure: String,
}

impl Line {
    /// The messaging and calling buttons, in reading order.
    pub fn phone_actions(&self) -> Option<Vec<Action>> {
        if self.icon != Icon::Phone {
            return None;
        }
        let number = destination(&self.text)?;
        let fields = [("number", self.text.as_str())];
        let message = |app: String, uri: String, label: String| Action {
            menu_item: Some(app),
            uri,
            label: fill(&label, &fields),
            failure: gettext("Could not open the messaging app."),
        };
        let mut actions = vec![message(
            gettext("SMS"),
            format!("sms:{number}"),
            gettext("Write an SMS to {number}"),
        )];
        // Chat links take international digits. A local prefix such as 00
        // depends on where the person is, so only trust an explicit plus.
        if let Some(digits) = number.strip_prefix('+')
            && !digits.starts_with('0')
            && (4..=15).contains(&digits.len())
        {
            actions.push(message(
                "Telegram".into(),
                format!("tg://resolve?phone={digits}"),
                gettext("Message {number} on Telegram"),
            ));
            actions.push(message(
                "WhatsApp".into(),
                format!("whatsapp://send?phone={digits}"),
                gettext("Message {number} on WhatsApp"),
            ));
        }
        actions.push(Action {
            menu_item: None,
            uri: format!("tel:{number}"),
            label: fill(&gettext("Call {number}"), &fields),
            failure: gettext("Could not open the calling app."),
        });
        Some(actions)
    }
}

fn destination(value: &str) -> Option<String> {
    let value = value.trim();
    let value = match value.split_once(':') {
        Some((scheme, number)) if scheme.eq_ignore_ascii_case("tel") => number,
        Some(_) => return None,
        None => value,
    };
    // "+44 (0) 20" means the 0 goes when dialled with the country code.
    // Italian numbers keep theirs.
    let start = value.trim_start_matches(|c: char| c != '+' && !c.is_ascii_digit());
    let value = match start.starts_with('+') && !start.starts_with("+39") {
        true => value.replacen("(0)", "", 1),
        false => value.to_string(),
    };
    let mut number = String::new();
    for c in value.chars() {
        match c {
            '+' if number.is_empty() => number.push(c),
            '0'..='9' => number.push(c),
            '.' | '-' | '(' | ')' | ' ' | '\u{a0}' | '\u{2009}' | '\u{202f}' => (),
            // The other hyphens and dashes, and the direction marks that
            // come along with a pasted number. The right-to-left ones are
            // refused: the row would show the digits in another order.
            '\u{2010}'..='\u{2013}' | '\u{200e}' | '\u{202a}' => (),
            '\u{202c}' | '\u{202d}' | '\u{2066}' | '\u{2068}' | '\u{2069}' => (),
            // Keep extensions, service codes and multiple recipients out of
            // both the dialer URI and the text message.
            _ => return None,
        }
    }
    (!number.trim_start_matches('+').is_empty()).then_some(number)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_phone_line_with_one_number_offers_links() {
        let mut line = Line {
            icon: Icon::Phone,
            text: "+1 (202) 555-0101".into(),
            sub: String::new(),
            tip: None,
            link: None,
        };
        let actions = line.phone_actions().unwrap();
        assert_eq!(
            actions.iter().map(|a| a.uri.as_str()).collect::<Vec<_>>(),
            [
                "sms:+12025550101",
                "tg://resolve?phone=12025550101",
                "whatsapp://send?phone=12025550101",
                "tel:+12025550101"
            ]
        );
        assert!(actions.iter().all(|a| a.label.contains(&line.text)));
        assert!(actions[..3].iter().all(|a| a.menu_item.is_some()));
        assert!(actions[3].menu_item.is_none());
        line.icon = Icon::Note;
        assert!(line.phone_actions().is_none());
        line.icon = Icon::Phone;
        line.text.push_str("?body=hello");
        assert!(line.phone_actions().is_none());
    }

    #[test]
    fn chat_links_need_an_explicit_international_number() {
        let mut line = Line {
            icon: Icon::Phone,
            text: "tel:+44 (0)20 7946 0958".into(),
            sub: String::new(),
            tip: None,
            link: None,
        };
        let links = line.phone_actions().unwrap();
        assert_eq!(links[1].uri, "tg://resolve?phone=442079460958");
        assert_eq!(links[2].uri, "whatsapp://send?phone=442079460958");
        for text in [
            "020 7946 0958",
            "0044 20 7946 0958",
            "+01234",
            "+1",
            "+1234567890123456",
        ] {
            line.text = text.into();
            let links = line.phone_actions().unwrap();
            assert_eq!(links.len(), 2, "{text}");
            assert!(links[0].uri.starts_with("sms:"));
            assert!(links[1].uri.starts_with("tel:"));
        }
    }

    #[test]
    fn one_number_keeps_its_prefix_and_drops_display_spacing() {
        assert_eq!(
            destination("TEL:+1 (202) 555-0101").as_deref(),
            Some("+12025550101")
        );
        assert_eq!(destination("01\u{a0}23.45").as_deref(), Some("012345"));
        assert_eq!(
            destination("\u{202a}030\u{2011}12 34\u{202c}").as_deref(),
            Some("0301234")
        );
        for text in [
            "+",
            "()",
            "12;ext=34",
            "12,34",
            "*123#",
            "123?body=x",
            "1+2",
            "sms:123",
            "555-0101/555-0102",
        ] {
            assert_eq!(destination(text), None, "{text}");
        }
    }

    #[test]
    fn a_zero_in_brackets_goes_after_a_country_code() {
        for (text, number) in [
            ("+44 (0) 20 7946 0958", "+442079460958"),
            ("+49 (0)30 1234", "+49301234"),
            ("+39 (0)6 1234", "+39061234"),
            ("(0) 20 1234", "0201234"),
            ("(+44) (0)20 7946 0958", "+442079460958"),
            ("\u{202a}+44 (0) 20 7946 0958\u{202c}", "+442079460958"),
        ] {
            assert_eq!(destination(text).as_deref(), Some(number), "{text}");
        }
    }

    #[test]
    fn a_number_shown_in_another_order_offers_no_buttons() {
        for mark in ['\u{200f}', '\u{202b}', '\u{202e}', '\u{2067}'] {
            let text = format!("{mark}+1 202 555-0101");
            assert_eq!(destination(&text), None, "{}", mark.escape_unicode());
        }
        // Apple's Contacts puts these around a number it copies.
        assert_eq!(
            destination("\u{202d}+1 202 555-0101\u{202c}").as_deref(),
            Some("+12025550101")
        );
    }
}
