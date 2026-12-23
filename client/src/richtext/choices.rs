//! The looks the composer offers for text, in the words both windows
//! show: the fonts, the sizes, the two palettes, and the Default Text
//! Style rows of the settings. The windows draw them; this says what they
//! are and what a choice changes.

use mailrs_domain::translate::{fill, gettext};

use super::{Font, SIZES, TypeDefaults};

/// The colors a palette offers, with the names a person reads them by.
/// Text colors are dark enough to read on white, yellow and orange as a
/// gold and a burnt orange; highlights are pastels, so the words on them
/// stay readable.
pub fn palette(background: bool) -> [([u8; 3], String); 8] {
    if background {
        return [
            ([0xff, 0xf5, 0x9d], gettext("Yellow")),
            ([0xa5, 0xd6, 0xa7], gettext("Green")),
            ([0x80, 0xcb, 0xc4], gettext("Teal")),
            ([0x90, 0xca, 0xf9], gettext("Blue")),
            ([0xf4, 0x8f, 0xb1], gettext("Pink")),
            ([0xce, 0x93, 0xd8], gettext("Purple")),
            ([0xff, 0xcc, 0x80], gettext("Orange")),
            ([0xe0, 0xe0, 0xe0], gettext("Gray")),
        ];
    }
    [
        ([0x00, 0x00, 0x00], gettext("Black")),
        ([0x80, 0x80, 0x80], gettext("Gray")),
        ([0xff, 0x00, 0x00], gettext("Red")),
        ([0xb8, 0x50, 0x00], gettext("Orange")),
        ([0x8a, 0x6d, 0x00], gettext("Yellow")),
        ([0x00, 0x80, 0x00], gettext("Green")),
        ([0x00, 0x00, 0xff], gettext("Blue")),
        ([0x80, 0x00, 0x80], gettext("Purple")),
    ]
}

/// A size as the pickers read it: "12 pt".
pub fn size_label(points: u8) -> String {
    fill(&gettext("{size} pt"), &[("size", &points.to_string())])
}

/// The words a composer's pickers put first, for taking a style off.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickerWords {
    pub font: String,
    pub default_font: String,
    pub size: String,
    pub default_size: String,
    pub text_color: String,
    pub highlight_color: String,
    pub no_color: String,
    pub underline: String,
    pub alignment: String,
    pub align_left: String,
    pub align_center: String,
    pub align_right: String,
    pub justify: String,
}

pub fn picker_words() -> PickerWords {
    PickerWords {
        font: gettext("Font"),
        default_font: gettext("Default Font"),
        size: gettext("Size"),
        default_size: gettext("Default Size"),
        text_color: gettext("Text Color"),
        highlight_color: gettext("Highlight Color"),
        no_color: gettext("No Color"),
        underline: gettext("Underline"),
        alignment: gettext("Alignment"),
        align_left: gettext("Align Left"),
        align_center: gettext("Align Center"),
        align_right: gettext("Align Right"),
        justify: gettext("Justify"),
    }
}

/// One row of the Default Text Style group: its key, its title, its
/// choices with Default first, and the one chosen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StyleRow {
    pub key: &'static str,
    pub title: String,
    pub labels: Vec<String>,
    pub selected: usize,
}

/// The Default Text Style group's title and what it says under it.
pub fn default_style_heading() -> (String, String) {
    (
        gettext("Default Text Style"),
        gettext(
            "Used for what you type in new messages, replies and forwards. \
             Rich text only; quoted text keeps its own look.",
        ),
    )
}

/// The font, size and color rows for `defaults`.
pub fn default_style_rows(defaults: &TypeDefaults) -> [StyleRow; 3] {
    let default = gettext("Default");
    let with_default =
        |rest: Vec<String>| std::iter::once(default.clone()).chain(rest).collect::<Vec<_>>();
    let at = |found: Option<usize>| found.map_or(0, |index| index + 1);
    let colors = palette(false);
    [
        StyleRow {
            key: "default-font",
            title: gettext("Font"),
            labels: with_default(Font::ALL.iter().map(|f| f.name().to_string()).collect()),
            selected: at(defaults
                .font
                .and_then(|font| Font::ALL.iter().position(|f| *f == font))),
        },
        StyleRow {
            key: "default-size",
            title: gettext("Size"),
            labels: with_default(SIZES.iter().map(|pt| size_label(*pt)).collect()),
            selected: at(defaults
                .size
                .and_then(|size| SIZES.iter().position(|pt| *pt == size))),
        },
        StyleRow {
            key: "default-color",
            title: gettext("Text Color"),
            labels: with_default(colors.iter().map(|(_, name)| name.clone()).collect()),
            selected: at(defaults
                .color
                .and_then(|color| colors.iter().position(|(c, _)| *c == color))),
        },
    ]
}

/// `defaults` with the row `key` set to its choice `index`, where 0 is
/// Default. None for a key or index that names nothing.
pub fn default_style_changed(
    mut defaults: TypeDefaults,
    key: &str,
    index: usize,
) -> Option<TypeDefaults> {
    let chosen = index.checked_sub(1);
    match key {
        "default-font" => {
            defaults.font = match chosen {
                Some(at) => Some(*Font::ALL.get(at)?),
                None => None,
            }
        }
        "default-size" => {
            defaults.size = match chosen {
                Some(at) => Some(*SIZES.get(at)?),
                None => None,
            }
        }
        "default-color" => {
            defaults.color = match chosen {
                Some(at) => Some(palette(false).get(at)?.0),
                None => None,
            }
        }
        _ => return None,
    }
    Some(defaults)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_row_starts_with_default_and_marks_the_choice() {
        let defaults = TypeDefaults {
            font: Some(Font::Georgia),
            size: None,
            color: Some([0x00, 0x00, 0xff]),
        };
        let [font, size, color] = default_style_rows(&defaults);
        assert_eq!(font.labels[0], "Default");
        assert_eq!(font.labels[font.selected], "Georgia");
        assert_eq!(size.selected, 0);
        assert_eq!(size.labels[1], "9 pt");
        assert_eq!(color.labels[color.selected], "Blue");
    }

    #[test]
    fn a_choice_changes_one_field_and_default_takes_it_off() {
        let start = TypeDefaults::default();
        let sized = default_style_changed(start, "default-size", 4).unwrap();
        assert_eq!(sized.size, Some(12));
        assert_eq!(sized.font, None);
        let back = default_style_changed(sized, "default-size", 0).unwrap();
        assert_eq!(back, start);
        assert_eq!(default_style_changed(start, "default-font", 99), None);
        assert_eq!(default_style_changed(start, "nothing", 1), None);
    }
}
