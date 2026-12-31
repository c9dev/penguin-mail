//! What a stored message says about itself: whether it was read, replied
//! to, starred or deleted, and when it arrived. Also the removal of the
//! headers a mail program added for its own use.

use mailrs_domain::EpochMillis;
use mailrs_mime::head::header_end;
/// A mark changed since the last import must not make a message a new one.
pub use mailrs_mime::head::strip_marks as strip;

/// The marks of one message.
#[derive(Debug, Default, PartialEq, Eq, Clone, Copy)]
pub struct Marks {
    pub read: bool,
    pub replied: bool,
    pub starred: bool,
    /// Deleted and still in the file: it must not come back.
    pub deleted: bool,
}

/// The marks, from the flags of a Maildir file name when it has them, else
/// from `X-Mozilla-Status` when Thunderbird wrote one, else from the
/// `Status` and `X-Status` headers. `maildir` is the file's name and whether
/// it sat in `new/`. A Maildir file is deleted only by its name, since its
/// headers are the sender's to write. A message that says nothing counts as
/// read.
pub fn marks(raw: &[u8], maildir: Option<(&str, bool)>) -> Marks {
    let mozilla =
        header(raw, "X-Mozilla-Status").and_then(|hex| u32::from_str_radix(&hex, 16).ok());
    let deleted = maildir.is_none() && mozilla.is_some_and(|bits| bits & 8 != 0);
    // Windows programs write `;` or `!` where `:` is refused.
    let flags = maildir.and_then(|(name, _)| {
        [":2,", ";2,", "!2,"]
            .iter()
            .find_map(|mark| name.rsplit_once(mark))
            .map(|(_, flags)| flags)
    });
    if let Some(flags) = flags {
        return Marks {
            read: flags.contains('S'),
            replied: flags.contains('R'),
            starred: flags.contains('F'),
            deleted: deleted || flags.contains('T'),
        };
    }
    if let Some(bits) = mozilla {
        return Marks {
            read: bits & 1 != 0,
            replied: bits & 2 != 0,
            starred: bits & 4 != 0,
            deleted,
        };
    }
    if let Some((_, new)) = maildir {
        return Marks {
            read: !new,
            ..Marks::default()
        };
    }
    let status = header(raw, "Status");
    let more = header(raw, "X-Status").unwrap_or_default();
    Marks {
        read: status.is_none_or(|status| status.contains('R')),
        replied: more.contains('A'),
        starred: more.contains('F'),
        deleted: maildir.is_none() && more.contains('D'),
    }
}

/// When the message arrived: the date of its top `Received` header, else
/// its `Date`.
pub fn date(raw: &[u8]) -> Option<EpochMillis> {
    let parse = |text: &str| {
        chrono::DateTime::parse_from_rfc2822(text.trim())
            .ok()
            .map(|date| date.timestamp_millis())
    };
    header(raw, "Received")
        .and_then(|received| parse(received.rsplit_once(';')?.1))
        .or_else(|| parse(&header(raw, "Date")?))
}

/// The first header of that name, its folded lines joined.
fn header(raw: &[u8], name: &str) -> Option<String> {
    let mut value: Option<String> = None;
    for line in raw[..header_end(raw)].split(|b| *b == b'\n') {
        if let Some(held) = value.as_mut() {
            if !matches!(line.first(), Some(b' ' | b'\t')) {
                break;
            }
            held.push(' ');
            held.push_str(String::from_utf8_lossy(line).trim());
        } else if let Some(rest) = line.get(name.len()..)
            && line[..name.len()].eq_ignore_ascii_case(name.as_bytes())
            && rest.first() == Some(&b':')
        {
            value = Some(String::from_utf8_lossy(&rest[1..]).trim().to_string());
        }
    }
    value
}
