//! An event's colour, read from Google's `#rrggbb`.

/// `colour` as red, green and blue, with or without a leading `#`.
/// `None` for anything else, such as an empty string or a named colour
/// like `tomato`, which Google's calendars never send but a hand-edited
/// one could.
pub fn parse_hex(colour: &str) -> Option<(u8, u8, u8)> {
    let hex = colour.strip_prefix('#').unwrap_or(colour);
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let byte = |at: usize| u8::from_str_radix(&hex[at..at + 2], 16).ok();
    Some((byte(0)?, byte(2)?, byte(4)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hex_colour_parses_with_or_without_the_hash() {
        assert_eq!(parse_hex("#3584e4"), Some((0x35, 0x84, 0xe4)));
        assert_eq!(parse_hex("3584E4"), Some((0x35, 0x84, 0xe4)));
    }

    #[test]
    fn a_colour_that_is_not_hex_has_no_rgb() {
        assert_eq!(parse_hex("tomato"), None);
        assert_eq!(parse_hex(""), None);
        assert_eq!(parse_hex("#12345"), None);
    }
}
