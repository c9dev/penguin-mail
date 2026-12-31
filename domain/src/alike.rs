//! How a name or a domain reads at a glance, so that one made to pass for
//! another can be told. The store keeps what these give, and the client
//! judges senders with them.

use icu_normalizer::DecomposingNormalizerBorrowed;

use crate::booking::{fold, registrable};

/// One edit between shorter names joins too many unrelated ones.
pub const ONE_EDIT_LENGTH: usize = 7;

/// A domain name may not be longer than this, and nor is one compared.
const DOMAIN_BYTES: usize = 253;

/// A display name longer than this names nobody.
const NAME_BYTES: usize = 200;

/// A registrable domain, decoded, with how it reads at a glance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Domain {
    name: String,
    /// The bytes of `name` before the public suffix.
    label: usize,
    skeleton_label: String,
    skeleton_suffix: String,
}

impl Domain {
    /// The registrable domain of an address or a bare host.
    pub fn of(address: &str) -> Option<Self> {
        let host = address.rsplit_once('@').map_or(address, |(_, host)| host);
        if host.len() > DOMAIN_BYTES {
            return None;
        }
        // The suffix list is read in punycode, the eye in letters.
        let ascii = idna::domain_to_ascii(host.trim().trim_end_matches('.')).ok()?;
        let (name, _) = idna::domain_to_unicode(&registrable(&ascii)?);
        let label = name.find('.')?;
        Some(Self {
            skeleton_label: as_capitals_show(host).unwrap_or_else(|| skeleton(&name[..label])),
            skeleton_suffix: skeleton(&name[label..]),
            label,
            name,
        })
    }

    /// The registrable domain in its own letters, not in punycode.
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn skeleton_label(&self) -> &str {
        &self.skeleton_label
    }

    pub fn skeleton_suffix(&self) -> &str {
        &self.skeleton_suffix
    }

    /// The characters before the public suffix.
    pub fn label_length(&self) -> usize {
        self.name[..self.label].chars().count()
    }

    /// Whether the two names are different and read alike.
    pub fn reads_like(&self, known: &Self) -> bool {
        // The same name under another suffix is its owner's other domain
        // far more often than a trap.
        self.skeleton_suffix == known.skeleton_suffix
            && self.name[..self.label] != known.name[..known.label]
            && labels_alike(
                &self.skeleton_label,
                &known.skeleton_label,
                known.label_length(),
            )
    }
}

/// Whether a label reading as `skeleton` passes for a known one reading as
/// `known`, `length` characters long as it is written.
pub fn labels_alike(skeleton: &str, known: &str, length: usize) -> bool {
    skeleton == known || length >= ONE_EDIT_LENGTH && one_slip_apart(skeleton, known)
}

/// The skeleton of the label of a host whose capitals pass for Latin ones.
/// Such a letter is lower-cased into one that no longer does, so this reads
/// the host as it was written. The domain's own name stays what it is.
fn as_capitals_show(host: &str) -> Option<String> {
    let shown: String = host.trim().chars().map(latin_capital).collect();
    if !shown.is_ascii() || host.is_ascii() {
        return None;
    }
    let name = registrable(&shown.to_ascii_lowercase())?;
    Some(skeleton(name.split_once('.')?.0))
}

/// The Latin capital a Cyrillic or Greek capital is drawn like.
fn latin_capital(c: char) -> char {
    match c {
        '\u{0410}' | '\u{0391}' => 'A',
        '\u{0412}' | '\u{0392}' => 'B',
        '\u{0421}' => 'C',
        '\u{0415}' | '\u{0395}' => 'E',
        '\u{041d}' | '\u{0397}' | '\u{04ba}' => 'H',
        '\u{0406}' | '\u{0399}' | '\u{04c0}' => 'I',
        '\u{0408}' => 'J',
        '\u{041a}' | '\u{039a}' => 'K',
        '\u{041c}' | '\u{039c}' => 'M',
        '\u{039d}' => 'N',
        '\u{041e}' | '\u{039f}' => 'O',
        '\u{0420}' | '\u{03a1}' => 'P',
        '\u{051a}' => 'Q',
        '\u{0405}' => 'S',
        '\u{0422}' | '\u{03a4}' => 'T',
        '\u{051c}' => 'W',
        '\u{0425}' | '\u{03a7}' => 'X',
        '\u{0423}' | '\u{04ae}' | '\u{03a5}' => 'Y',
        '\u{0396}' => 'Z',
        c => c,
    }
}

/// `text` as the eye might take it: digits and letters that pass for one
/// another made the same.
pub fn skeleton(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        // Cyrillic and Greek letters drawn like Latin ones, then the
        // digits and the dotless i.
        out.push(match c {
            '\u{0430}' | '\u{03b1}' => 'a',
            '\u{0441}' => 'c',
            '\u{0501}' => 'd',
            '\u{0435}' => 'e',
            '\u{04bb}' => 'h',
            '\u{0456}' | '\u{0457}' | '\u{03b9}' | '\u{0131}' | '1' | 'i' => 'l',
            '\u{0458}' => 'j',
            '\u{043a}' | '\u{03ba}' => 'k',
            '\u{04cf}' => 'l',
            '\u{043c}' => 'm',
            '\u{043e}' | '\u{03bf}' | '0' => 'o',
            '\u{0440}' | '\u{03c1}' => 'p',
            '\u{051b}' => 'q',
            '\u{0455}' => 's',
            '\u{0442}' | '\u{03c4}' => 't',
            '\u{03c5}' => 'u',
            '\u{03bd}' => 'v',
            '\u{051d}' => 'w',
            '\u{0445}' | '\u{03c7}' => 'x',
            '\u{0443}' | '\u{03b3}' => 'y',
            c => c,
        });
    }
    out.replace("rn", "m").replace("vv", "w")
}

/// What two display names must share to be one person's: at least two
/// words, without case, accents, extra spaces or "Last, First" order, and
/// read through the same letters as a domain.
pub fn name_key(name: &str) -> Option<String> {
    // Only what draws counts against the limit, so padding neither hides a
    // name nor costs more than the one pass.
    let mut shown = String::new();
    for c in name.chars() {
        // A blank with a width reads as a space.
        if c.is_whitespace()
            || matches!(
                c,
                '\u{115f}' | '\u{1160}' | '\u{2800}' | '\u{3164}' | '\u{ffa0}'
            )
        {
            if !shown.ends_with(' ') {
                shown.push(' ');
            }
        } else if !draws_nothing(c) {
            shown.push(latin_capital(c));
        }
        if shown.len() > NAME_BYTES {
            return None;
        }
    }
    let shown = match shown.split_once(',') {
        Some((last, first)) => format!("{first} {last}"),
        None => shown,
    };
    // Apart from its letter, an accent is a mark that can be dropped.
    let plain: String = DecomposingNormalizerBorrowed::new_nfd()
        .normalize(&shown)
        .chars()
        .filter(|c| !matches!(c, '\u{0300}'..='\u{036f}'))
        .collect();
    let key = skeleton(fold(&plain).trim());
    key.contains(' ').then_some(key)
}

/// Whether a name shows nothing for `c`: [`is_hidden`], and the blanks and
/// selectors that a link or a file name may keep but a name has no use for.
fn draws_nothing(c: char) -> bool {
    is_hidden(c)
        || matches!(c, '\u{034f}' | '\u{17b4}' | '\u{17b5}' | '\u{180b}'..='\u{180f}' | '\u{fe00}'..='\u{fe0f}' | '\u{fff0}'..='\u{fff8}' | '\u{1bca0}'..='\u{1bca3}' | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e0fff}')
}

/// Whether `c` draws nothing or changes how the text around it is drawn:
/// a control character, a soft hyphen, a zero-width or direction mark. In a
/// link they hide where it goes (`mailrs_client::link_safety`), and in a
/// file name they hide what kind of file it is: `invoice` + U+202E +
/// `fdp.exe` reads as `invoiceexe.pdf`.
pub fn is_hidden(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{00ad}' | '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
}

/// Whether one insertion, deletion, substitution or swap of two
/// neighbours turns `a` into `b`.
pub fn one_slip_apart(a: &str, b: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    if a == b {
        return false;
    }
    let (short, long) = if a.len() <= b.len() {
        (&a, &b)
    } else {
        (&b, &a)
    };
    match long.len() - short.len() {
        0 => {
            let differ: Vec<usize> = (0..a.len()).filter(|&i| a[i] != b[i]).collect();
            match differ[..] {
                [_] => true,
                [i, j] => j == i + 1 && a[i] == b[j] && a[j] == b[i],
                _ => false,
            }
        }
        1 => {
            let at = (0..short.len())
                .find(|&i| short[i] != long[i])
                .unwrap_or(short.len());
            short[at..] == long[at + 1..]
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_domain_too_long_to_be_real_is_not_read() {
        assert_eq!(Domain::of(&format!("a@{}.com", "a".repeat(100_000))), None);
    }

    #[test]
    fn a_name_key_ignores_case_accents_spaces_and_order() {
        let key = name_key("Rita Alves");
        for name in [
            "rita  alves",
            " RITA ALVES ",
            "Alves, Rita",
            "Ríta Álves",
            "Ri\u{301}ta Alves",
            "Ri\u{200b}ta Alves",
            "\"Rita Alves\"",
            // Cyrillic a and e.
            "Rit\u{0430} Alv\u{0435}s",
        ] {
            assert_eq!(name_key(name), key, "{name}");
        }
        assert_ne!(name_key("Rita Alva"), key);
        assert_eq!(name_key("Rita"), None);
        assert_eq!(name_key("  "), None);
        assert_eq!(name_key(&"a b ".repeat(1_000)), None);
    }

    #[test]
    fn a_name_key_is_not_dodged_by_what_nobody_sees() {
        let key = name_key("Rita Alves");
        for name in [
            format!("Rita Alves{}", "\u{200b}".repeat(70)),
            format!("Rita{}Alves", " ".repeat(300)),
            "Ri\u{fe0f}ta Alves".into(),
            "Rita Alves\u{3164}".into(),
            "Rita Alves \u{115f}\u{1160}\u{ffa0}".into(),
            "Rita\u{2800}Alves \u{034f}\u{e0041}".into(),
        ] {
            assert_eq!(name_key(&name), key, "{name:?}");
        }
    }

    #[test]
    fn a_name_key_reads_look_alike_capitals() {
        // Cyrillic Ve and En, then Greek Beta and Eta, capitals that read as
        // Latin ones while their small letters do not.
        for (dressed, plain) in [
            ("\u{0412}ob \u{041d}ill", "Bob Hill"),
            ("\u{0392}ob \u{0397}ill", "Bob Hill"),
            ("\u{041c}ARK \u{0422}ODD", "Mark Todd"),
        ] {
            assert_eq!(name_key(dressed), name_key(plain), "{dressed}");
        }
    }

    #[test]
    fn a_domain_written_in_look_alike_capitals_is_read_as_shown() {
        let shown = Domain::of("a@\u{0412}ank.com").expect("a domain");
        assert!(shown.reads_like(&Domain::of("bank.com").expect("a domain")));
    }

    #[test]
    fn one_edit_is_a_letter_added_dropped_changed_or_swapped() {
        for (a, b) in [
            ("abc", "abxc"),
            ("abc", "ac"),
            ("abc", "abd"),
            ("abc", "acb"),
        ] {
            assert!(one_slip_apart(a, b), "{a} {b}");
        }
        assert!(!one_slip_apart("abc", "abc"));
        assert!(!one_slip_apart("abc", "cab"));
    }
}
