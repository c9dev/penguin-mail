//! Reading bytes in the charset a message declares.

/// Text from `bytes`, read in the charset the part declares. The bytes win
/// over a single-byte label (`iso-8859-1`, `windows-1252`, `us-ascii`) when
/// they are valid UTF-8 and hold a character above ASCII: plenty of mailers
/// send UTF-8 under those labels, and obeying the label is what turns
/// "Direção" into "DireÃ§Ã£o". A multi-byte label keeps its say: `谢谢` in
/// GBK is `D0 BB D0 BB`, which is valid UTF-8 for two Cyrillic letters. A
/// part that says UTF-8 but is not falls the other way, to windows-1252,
/// rather than showing a row of replacement characters.
pub fn decode_charset(bytes: &[u8], charset: Option<&str>) -> String {
    let declared = charset
        .and_then(|label| encoding_rs::Encoding::for_label(label.as_bytes()))
        .unwrap_or(encoding_rs::UTF_8);
    if declared.is_single_byte()
        && let Ok(text) = std::str::from_utf8(bytes)
        && !text.is_ascii()
    {
        return text.to_string();
    }
    let (text, _, replaced) = declared.decode(bytes);
    if replaced && declared == encoding_rs::UTF_8 {
        return encoding_rs::WINDOWS_1252.decode(bytes).0.into_owned();
    }
    text.into_owned()
}

/// The `charset` parameter of a `Content-Type` value, without quotes.
pub fn charset_param(content_type: &str) -> Option<&str> {
    param(content_type, "charset")
}

/// One parameter of a header value, without its quotes.
fn param<'a>(value: &'a str, name: &str) -> Option<&'a str> {
    value.split(';').skip(1).find_map(|parameter| {
        let (key, value) = parameter.split_once('=')?;
        key.trim()
            .eq_ignore_ascii_case(name)
            .then(|| value.trim().trim_matches('"'))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_chinese_reply_is_read_in_the_charset_it_declares() {
        for label in ["gb2312", "gb18030", "GBK"] {
            assert_eq!(decode_charset(b"\xD0\xBB\xD0\xBB", Some(label)), "谢谢");
        }
    }

    #[test]
    fn utf8_under_a_single_byte_label_is_still_utf8() {
        let bytes = "Direção".as_bytes();
        for label in ["iso-8859-1", "us-ascii", "windows-1252"] {
            assert_eq!(decode_charset(bytes, Some(label)), "Direção");
        }
    }
}
