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
    let hex = text.trim().trim_start_matches('#');
    if !hex.is_ascii() || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    match hex.len() {
        3 => Some(format!(
            "#{}",
            hex.chars()
                .flat_map(|c| [c, c])
                .collect::<String>()
                .to_lowercase()
        )),
        6 | 8 => Some(format!("#{}", hex[..6].to_lowercase())),
        _ => None,
    }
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
    fn normalize_reads_the_forms_themes_use() {
        assert_eq!(normalize("#ABC").as_deref(), Some("#aabbcc"));
        assert_eq!(normalize("1F2328").as_deref(), Some("#1f2328"));
        assert_eq!(normalize("#11223344").as_deref(), Some("#112233"));
        assert_eq!(normalize("#12345"), None);
        assert_eq!(normalize("red"), None);
    }
}
