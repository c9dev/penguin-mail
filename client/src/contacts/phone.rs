//! A contact can supply a formatted number or a tel URI. Only offer actions
//! when the whole value names one destination.

pub fn destination(value: &str) -> Option<String> {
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
            // come along with a pasted number.
            '\u{2010}'..='\u{2013}' | '\u{200e}' | '\u{200f}' => (),
            '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => (),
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
}
