//! A contact can supply a formatted number or a tel URI. Only offer actions
//! when the whole value names one destination.

pub fn destination(value: &str) -> Option<String> {
    let value = value.trim();
    let value = match value.split_once(':') {
        Some((scheme, number)) if scheme.eq_ignore_ascii_case("tel") => number,
        Some(_) => return None,
        None => value,
    };
    let mut number = String::new();
    for c in value.chars() {
        match c {
            '+' if number.is_empty() => number.push(c),
            '0'..='9' => number.push(c),
            '.' | '-' | '(' | ')' | ' ' | '\u{a0}' | '\u{202f}' => (),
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
        for text in [
            "+",
            "()",
            "12;ext=34",
            "12,34",
            "*123#",
            "123?body=x",
            "1+2",
            "sms:123",
        ] {
            assert_eq!(destination(text), None, "{text}");
        }
    }
}
