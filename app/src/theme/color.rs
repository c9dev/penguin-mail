//! Colour maths on `#rrggbb` strings: WCAG contrast, mixing, and the fix
//! that pulls a failing pair to 4.5:1. `accent_contrast.rs` checks the
//! stylesheet with the same functions.

/// The WCAG AA ratio for body text.
pub(crate) const AA: f64 = 4.5;
pub(crate) const WHITE: &str = "#ffffff";
pub(crate) const BLACK: &str = "#000000";

/// The red, green and blue bytes of `hex`, which must be `#rrggbb`.
pub(crate) fn channels(hex: &str) -> [f64; 3] {
    let hex = hex.trim_start_matches('#');
    let byte = |at: usize| f64::from(u8::from_str_radix(&hex[at..at + 2], 16).expect("hex digits"));
    [byte(0), byte(2), byte(4)]
}

fn luminance(hex: &str) -> f64 {
    let [r, g, b] = channels(hex).map(|c| {
        let c = c / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    });
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

pub(crate) fn contrast(a: &str, b: &str) -> f64 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// `a` moved `t` of the way to `b`.
pub(crate) fn mix(a: &str, b: &str, t: f64) -> String {
    let (a, b) = (channels(a), channels(b));
    let byte = |i: usize| (a[i] + (b[i] - a[i]) * t).round().clamp(0.0, 255.0) as u8;
    format!("#{:02x}{:02x}{:02x}", byte(0), byte(1), byte(2))
}

/// Black or white, whichever reads better on `bg`. One of them always
/// reaches 4.5:1.
pub(crate) fn extreme_for(bg: &str) -> &'static str {
    if contrast(WHITE, bg) >= contrast(BLACK, bg) {
        WHITE
    } else {
        BLACK
    }
}

/// `color` if it holds 4.5:1 on `bg`; otherwise the first step of 5 % of
/// the way to `toward` that does. `toward` must pass on `bg` itself.
pub(crate) fn fix(color: &str, bg: &str, toward: &str) -> String {
    if contrast(color, bg) >= AA {
        return color.to_string();
    }
    (1..=20)
        .map(|step| mix(color, toward, f64::from(step) * 0.05))
        .find(|c| contrast(c, bg) >= AA)
        .unwrap_or_else(|| toward.to_string())
}

/// `#rrggbb` from `#rgb`, `#rrggbb`, `#rrggbbaa` or the same without the
/// hash, in lower case. The alpha is dropped.
pub(crate) fn normalize(text: &str) -> Option<String> {
    keep_alpha(text).map(|c| c[..7].to_string())
}

/// Like [`normalize`], but a colour that is not fully opaque keeps its
/// alpha as `#rrggbbaa`.
pub(crate) fn keep_alpha(text: &str) -> Option<String> {
    let text = text.trim();
    // Alacritty's older files write 0x282c34.
    let hex = text
        .strip_prefix("0x")
        .unwrap_or_else(|| text.trim_start_matches('#'));
    if !hex.is_ascii() || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let hex = hex.to_lowercase();
    match hex.len() {
        3 | 4 => keep_alpha(&hex.chars().flat_map(|c| [c, c]).collect::<String>()),
        6 => Some(format!("#{hex}")),
        8 if hex.ends_with("ff") => Some(format!("#{}", &hex[..6])),
        8 => Some(format!("#{hex}")),
        _ => None,
    }
}

/// Opacity of `#rrggbb` or `#rrggbbaa`, from 0 to 1.
pub(crate) fn alpha(hex: &str) -> f64 {
    hex.get(7..9)
        .and_then(|a| u8::from_str_radix(a, 16).ok())
        .map_or(1.0, |a| f64::from(a) / 255.0)
}

/// `top` laid over the opaque `under`, as `#rrggbb`.
pub(crate) fn flatten(top: &str, under: &str) -> String {
    let a = alpha(top);
    if a >= 1.0 {
        return top[..7].to_string();
    }
    mix(under, &top[..7], a)
}

/// The colour `text` names: `#rgb`, `#rrggbb`, `#rrggbbaa`, `rgb(r, g, b)`
/// or `rgba(r, g, b, a)` with `a` from 0 to 1 or as a percentage, as
/// `#rrggbb` or `#rrggbbaa`.
pub(crate) fn parse(text: &str) -> Option<String> {
    let text = text.trim();
    let lower = text.to_lowercase();
    let inner = lower
        .strip_prefix("rgba(")
        .or_else(|| lower.strip_prefix("rgb("))
        .and_then(|rest| rest.strip_suffix(')'));
    let Some(inner) = inner else {
        return keep_alpha(text);
    };
    let parts: Vec<&str> = inner
        .split([',', ' ', '/'])
        .filter(|p| !p.is_empty())
        .collect();
    if parts.len() != 3 && parts.len() != 4 {
        return None;
    }
    let mut bytes = [0u8; 4];
    bytes[3] = 255;
    for (slot, part) in bytes.iter_mut().zip(&parts).take(3) {
        *slot = part
            .parse::<f64>()
            .ok()
            .filter(|v| (0.0..=255.0).contains(v))?
            .round() as u8;
    }
    if let Some(a) = parts.get(3) {
        let share = match a.strip_suffix('%') {
            Some(p) => p.parse::<f64>().ok()? / 100.0,
            None => a.parse::<f64>().ok()?,
        };
        bytes[3] = (share.clamp(0.0, 1.0) * 255.0).round() as u8;
    }
    keep_alpha(&format!(
        "#{:02x}{:02x}{:02x}{:02x}",
        bytes[0], bytes[1], bytes[2], bytes[3]
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn black_on_white_is_21() {
        assert!((contrast(BLACK, WHITE) - 21.0).abs() < 0.01);
    }

    #[test]
    fn a_failing_pair_is_pulled_to_aa() {
        let fixed = fix("#aaaaaa", WHITE, BLACK);
        assert!(contrast(&fixed, WHITE) >= AA, "{fixed}");
        assert_eq!(fix("#222222", WHITE, BLACK), "#222222");
    }

    #[test]
    fn the_extreme_passes_on_a_mid_grey() {
        assert!(contrast(extreme_for("#777777"), "#777777") >= AA);
    }

    #[test]
    fn alpha_is_kept_only_when_below_full() {
        assert_eq!(keep_alpha("#11223380").as_deref(), Some("#11223380"));
        assert_eq!(keep_alpha("#112233ff").as_deref(), Some("#112233"));
        assert!((alpha("#11223380") - 0.5).abs() < 0.01);
        assert_eq!(alpha("#112233"), 1.0);
    }

    #[test]
    fn a_translucent_colour_is_laid_over_the_one_beneath() {
        assert_eq!(flatten("#00000080", "#ffffff"), "#7f7f7f");
        assert_eq!(flatten("#336699", "#ffffff"), "#336699");
    }

    #[test]
    fn parse_reads_hex_and_functional_forms() {
        assert_eq!(parse("#abc").as_deref(), Some("#aabbcc"));
        assert_eq!(parse("#aabbcc80").as_deref(), Some("#aabbcc80"));
        assert_eq!(parse("rgb(255, 0, 128)").as_deref(), Some("#ff0080"));
        assert_eq!(parse("rgba(0, 0, 0, 0.5)").as_deref(), Some("#00000080"));
        assert_eq!(parse("rgba(0 0 0 / 50%)").as_deref(), Some("#00000080"));
        assert_eq!(parse("rgb(300, 0, 0)"), None);
        assert_eq!(parse("rgb(1, 2)"), None);
        assert_eq!(parse("nope"), None);
    }

    #[test]
    fn normalize_reads_the_forms_themes_use() {
        assert_eq!(normalize("#ABC").as_deref(), Some("#aabbcc"));
        assert_eq!(normalize("1F2328").as_deref(), Some("#1f2328"));
        assert_eq!(normalize("#11223344").as_deref(), Some("#112233"));
        assert_eq!(normalize("0x282C34").as_deref(), Some("#282c34"));
        assert_eq!(normalize("#12345"), None);
        assert_eq!(normalize("red"), None);
    }
}
