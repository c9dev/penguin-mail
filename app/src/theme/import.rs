//! Reading theme files: Penguin Mail's own TOML, VS Code colour themes,
//! and the colours of Kitty, Alacritty, Ghostty and foot. Every reader
//! returns a whole theme or says why it cannot; nothing is half applied.

use std::collections::HashMap;

use mailrs_domain::translate::gettext;

use super::color::{BLACK, WHITE, contrast, keep_alpha, mix, normalize};
use super::{Colors, Theme};

fn not_a_theme() -> String {
    gettext("This is not a theme file")
}

fn bad_colour() -> String {
    gettext("A color is not written like #1a2b3c")
}

fn dark_page(view: &str) -> bool {
    contrast(view, WHITE) > contrast(view, BLACK)
}

/// A name from a file name: `my-theme.conf` is "My Theme".
fn name_from(file: &str) -> String {
    let stem = file.rsplit_once('.').map_or(file, |(s, _)| s);
    stem.split(['-', '_', ' '])
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut c = w.chars();
            c.next().map_or_else(String::new, |f| {
                f.to_uppercase().collect::<String>() + c.as_str()
            })
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn clean_name(name: &str) -> String {
    let name: String = name.chars().filter(|c| !c.is_control()).take(60).collect();
    let name = name.trim();
    if name.is_empty() {
        gettext("Imported Theme")
    } else {
        name.to_string()
    }
}

fn theme(name: &str, dark: bool, colors: Colors) -> Theme {
    Theme {
        id: String::new(),
        name: clean_name(name),
        dark,
        tags: Vec::new(),
        colors,
        user: true,
    }
}

/// A theme from a page, text and accent colour, with the others mixed.
fn derived(name: &str, bg: &str, fg: &str, dim: Option<String>, accent: &str) -> Theme {
    let dim = dim.unwrap_or_else(|| mix(fg, bg, 0.35));
    theme(
        name,
        dark_page(bg),
        Colors {
            window_bg: bg.into(),
            sidebar_bg: mix(bg, fg, 0.04),
            view_bg: bg.into(),
            card_bg: mix(bg, fg, 0.08),
            window_fg: fg.into(),
            dim_fg: dim,
            accent_color: accent.into(),
        },
    )
}

/// Penguin Mail's own file: `name`, `style`, optional `tags`, and a
/// `[colors]` table.
pub fn penguin(text: &str) -> Result<Theme, String> {
    #[derive(serde::Deserialize)]
    struct File {
        name: String,
        style: String,
        #[serde(default)]
        tags: Vec<String>,
        colors: Colors,
    }
    let file: File = toml::from_str(text).map_err(|_| not_a_theme())?;
    let colors = Colors {
        window_bg: keep_alpha(&file.colors.window_bg).ok_or_else(bad_colour)?,
        sidebar_bg: keep_alpha(&file.colors.sidebar_bg).ok_or_else(bad_colour)?,
        view_bg: keep_alpha(&file.colors.view_bg).ok_or_else(bad_colour)?,
        card_bg: keep_alpha(&file.colors.card_bg).ok_or_else(bad_colour)?,
        window_fg: keep_alpha(&file.colors.window_fg).ok_or_else(bad_colour)?,
        dim_fg: keep_alpha(&file.colors.dim_fg).ok_or_else(bad_colour)?,
        accent_color: keep_alpha(&file.colors.accent_color).ok_or_else(bad_colour)?,
    };
    let dark = match file.style.as_str() {
        "dark" => true,
        "light" => false,
        _ => return Err(not_a_theme()),
    };
    let mut theme = theme(&file.name, dark, colors);
    theme.tags = file.tags;
    Ok(theme)
}

/// `//` and `/* */` comments and trailing commas out of VS Code's JSON.
fn strip_jsonc(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let (mut i, mut in_string) = (0, false);
    while i < chars.len() {
        let c = chars[i];
        if in_string {
            out.push(c);
            if c == '\\' && i + 1 < chars.len() {
                out.push(chars[i + 1]);
                i += 1;
            } else if c == '"' {
                in_string = false;
            }
        } else if c == '"' {
            in_string = true;
            out.push(c);
        } else if c == '/' && chars.get(i + 1) == Some(&'/') {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            continue;
        } else if c == '/' && chars.get(i + 1) == Some(&'*') {
            i += 2;
            while i + 1 < chars.len() && !(chars[i] == '*' && chars[i + 1] == '/') {
                i += 1;
            }
            i += 2;
            continue;
        } else if matches!(c, '}' | ']') {
            // Only here are the comments after a last comma gone too.
            let kept = out.trim_end();
            out.truncate(kept.strip_suffix(',').unwrap_or(kept).len());
            out.push(c);
        } else {
            out.push(c);
        }
        i += 1;
    }
    out
}

/// A VS Code colour theme: `colors` holds `editor.background`,
/// `sideBar.background`, `editor.foreground`, `descriptionForeground` and
/// `focusBorder` or `button.background`.
pub fn vscode(file: &str, text: &str) -> Result<Theme, String> {
    let json: serde_json::Value =
        serde_json::from_str(&strip_jsonc(text)).map_err(|_| not_a_theme())?;
    let colors = json
        .get("colors")
        .and_then(|c| c.as_object())
        .ok_or_else(not_a_theme)?;
    let get = |key: &str| colors.get(key).and_then(|v| v.as_str()).and_then(normalize);
    let bg = get("editor.background").ok_or_else(not_a_theme)?;
    let fg = get("editor.foreground")
        .or_else(|| get("foreground"))
        .ok_or_else(not_a_theme)?;
    let accent = get("focusBorder")
        .or_else(|| get("button.background"))
        .ok_or_else(not_a_theme)?;
    let name = json
        .get("name")
        .and_then(|n| n.as_str())
        .map_or_else(|| name_from(file), str::to_string);
    let mut t = derived(&name, &bg, &fg, get("descriptionForeground"), &accent);
    if let Some(side) = get("sideBar.background") {
        t.colors.sidebar_bg = side;
    }
    match json.get("type").and_then(|t| t.as_str()) {
        Some("dark" | "hc") => t.dark = true,
        Some("light" | "hcLight") => t.dark = false,
        _ => {}
    }
    Ok(t)
}

/// The five colours a terminal palette gives: background, foreground,
/// colour 4 (blue) or the cursor as accent, and colour 8 as secondary text.
/// Stores a terminal colour. Only the background and foreground must
/// parse; any other value that does not (a cursor named `CellForeground`,
/// `none`) is left out, and the theme falls back on what else it has.
fn put(
    found: &mut HashMap<&'static str, String>,
    slot: &'static str,
    value: &str,
) -> Result<(), String> {
    match normalize(value) {
        Some(colour) => {
            found.insert(slot, colour);
            Ok(())
        }
        None if matches!(slot, "bg" | "fg") => Err(bad_colour()),
        None => Ok(()),
    }
}

fn terminal(file: &str, colours: &HashMap<&str, String>) -> Result<Theme, String> {
    let bg = colours.get("bg").ok_or_else(not_a_theme)?;
    let fg = colours.get("fg").ok_or_else(not_a_theme)?;
    let accent = colours
        .get("c4")
        .or_else(|| colours.get("cursor"))
        .unwrap_or(fg);
    Ok(derived(
        &name_from(file),
        bg,
        fg,
        colours.get("c8").cloned(),
        accent,
    ))
}

/// `key value` lines, as Kitty writes them.
pub fn kitty(file: &str, text: &str) -> Result<Theme, String> {
    let mut found = HashMap::new();
    for line in text.lines() {
        let mut words = line.split_whitespace();
        let (Some(key), Some(value)) = (words.next(), words.next()) else {
            continue;
        };
        let slot = match key {
            "background" => "bg",
            "foreground" => "fg",
            "color4" => "c4",
            "color8" => "c8",
            "cursor" => "cursor",
            _ => continue,
        };
        put(&mut found, slot, value)?;
    }
    terminal(file, &found)
}

/// Alacritty's TOML: `colors.primary`, `colors.normal.blue`,
/// `colors.bright.black` and `colors.cursor.cursor`.
pub fn alacritty(file: &str, text: &str) -> Result<Theme, String> {
    let doc: toml::Table = toml::from_str(text).map_err(|_| not_a_theme())?;
    let at = |path: &[&str]| -> Option<String> {
        let mut node = doc.get("colors");
        for key in path {
            node = node.and_then(|n| n.get(*key));
        }
        node.and_then(|n| n.as_str()).map(str::to_string)
    };
    let mut found = HashMap::new();
    for (slot, path) in [
        ("bg", &["primary", "background"][..]),
        ("fg", &["primary", "foreground"]),
        ("c4", &["normal", "blue"]),
        ("c8", &["bright", "black"]),
        ("cursor", &["cursor", "cursor"]),
    ] {
        if let Some(value) = at(path) {
            put(&mut found, slot, &value)?;
        }
    }
    terminal(file, &found)
}

/// Ghostty: `background = #hex`, `foreground`, `palette = 4=#hex`,
/// `cursor-color`.
pub fn ghostty(file: &str, text: &str) -> Result<Theme, String> {
    let mut found = HashMap::new();
    for line in text.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        let (slot, value) = match key {
            "background" => ("bg", value),
            "foreground" => ("fg", value),
            "cursor-color" => ("cursor", value),
            "palette" => match value.split_once('=') {
                Some(("4", c)) => ("c4", c),
                Some(("8", c)) => ("c8", c),
                _ => continue,
            },
            _ => continue,
        };
        put(&mut found, slot, value)?;
    }
    terminal(file, &found)
}

/// foot's INI: a `[colors]` section with `background=`, `foreground=`,
/// `regular4=` and `bright0=`, written without the hash.
pub fn foot(file: &str, text: &str) -> Result<Theme, String> {
    let mut found = HashMap::new();
    let mut in_colors = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_colors = line.starts_with("[colors");
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let (key, value) = (key.trim(), value.split_whitespace().next().unwrap_or(""));
        let slot = match key {
            "background" => "bg",
            "foreground" => "fg",
            "regular4" => "c4",
            "bright0" => "c8",
            _ => continue,
        };
        if in_colors {
            put(&mut found, slot, value)?;
        }
    }
    terminal(file, &found)
}

/// Reads `text` as whichever of the formats `file`'s name and content
/// say it is.
pub fn any(file: &str, text: &str) -> Result<Theme, String> {
    let lower = file.to_lowercase();
    if lower.ends_with(".json") || lower.ends_with(".jsonc") {
        return vscode(file, text);
    }
    if lower.ends_with(".toml") {
        return if text.contains("window_bg") {
            penguin(text)
        } else {
            alacritty(file, text)
        };
    }
    let has_line = |start: &str| text.lines().any(|l| l.trim_start().starts_with(start));
    if text
        .lines()
        .any(|l| l.trim() == "[colors]" || l.trim().starts_with("[colors-"))
    {
        foot(file, text)
    } else if has_line("palette") || has_line("background =") || has_line("background=") {
        ghostty(file, text)
    } else {
        kitty(file, text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PENGUIN: &str = include_str!("fixtures/penguin.toml");
    const VSCODE: &str = include_str!("fixtures/vscode.json");
    const KITTY: &str = include_str!("fixtures/kitty.conf");
    const ALACRITTY: &str = include_str!("fixtures/alacritty.toml");
    const GHOSTTY: &str = include_str!("fixtures/ghostty");
    const FOOT: &str = include_str!("fixtures/foot.ini");

    #[test]
    fn penguin_toml_reads() {
        let t = penguin(PENGUIN).expect("parses");
        assert_eq!(t.name, "Sample");
        assert!(t.dark);
        assert_eq!(t.colors.accent_color, "#88c0d0");
        assert_eq!(t.tags, ["Cool"]);
    }

    #[test]
    fn penguin_toml_with_a_bad_colour_is_refused() {
        let bad = PENGUIN.replace("#88c0d0", "blue");
        assert!(penguin(&bad).is_err());
        assert!(penguin("name = 1").is_err());
    }

    #[test]
    fn vscode_json_reads_with_comments_and_trailing_commas() {
        let t = vscode("x.json", VSCODE).expect("parses");
        assert_eq!(t.name, "Sample Night");
        assert!(t.dark);
        assert_eq!(t.colors.view_bg, "#1e1e2e");
        assert_eq!(t.colors.sidebar_bg, "#181825");
        assert_eq!(t.colors.window_fg, "#cdd6f4");
        assert_eq!(t.colors.dim_fg, "#a6adc8");
        assert_eq!(
            t.colors.accent_color, "#89b4fa",
            "focusBorder without its alpha"
        );
    }

    #[test]
    fn a_comment_after_the_last_comma_goes_with_it() {
        let text = "{\"a\": [1, 2, // two\n ], \"b\": \"x, ]\", /* end */ }";
        let read: serde_json::Value = serde_json::from_str(&strip_jsonc(text)).unwrap();
        assert_eq!(read, serde_json::json!({"a": [1, 2], "b": "x, ]"}));
    }

    #[test]
    fn vscode_json_without_colours_is_refused() {
        assert!(vscode("x.json", "{\"name\": \"x\"}").is_err());
        assert!(vscode("x.json", "nope").is_err());
    }

    fn check_terminal(t: &Theme) {
        assert!(t.dark);
        assert_eq!(t.colors.view_bg, "#282c34");
        assert_eq!(t.colors.window_fg, "#abb2bf");
        assert_eq!(t.colors.accent_color, "#61afef", "colour 4");
        assert_eq!(t.colors.dim_fg, "#5c6370", "colour 8");
        assert_ne!(t.colors.sidebar_bg, t.colors.view_bg);
    }

    #[test]
    fn kitty_reads() {
        let t = kitty("one-dark.conf", KITTY).expect("parses");
        assert_eq!(t.name, "One Dark");
        check_terminal(&t);
    }

    #[test]
    fn alacritty_reads() {
        check_terminal(&alacritty("a.toml", ALACRITTY).expect("parses"));
    }

    #[test]
    fn ghostty_reads() {
        check_terminal(&ghostty("g", GHOSTTY).expect("parses"));
    }

    #[test]
    fn foot_reads() {
        check_terminal(&foot("f.ini", FOOT).expect("parses"));
    }

    #[test]
    fn a_terminal_file_without_colour_four_uses_the_cursor() {
        let t = kitty(
            "x.conf",
            "background #ffffff\nforeground #000000\ncursor #ff0000\n",
        )
        .expect("parses");
        assert_eq!(t.colors.accent_color, "#ff0000");
        assert!(!t.dark);
    }

    #[test]
    fn a_cursor_that_is_not_a_colour_is_skipped_but_a_bad_background_is_not() {
        let t = kitty(
            "x.conf",
            "background #000000\nforeground #ffffff\ncursor none\n",
        )
        .expect("parses");
        assert_eq!(
            t.colors.accent_color, "#ffffff",
            "no colour 4 and no cursor: the text colour"
        );
        assert!(kitty("x.conf", "background none\nforeground #ffffff\n").is_err());
        assert!(
            ghostty(
                "g",
                "background = #000000\nforeground = #ffffff\ncursor-color = cell-foreground\n"
            )
            .is_ok()
        );
    }

    #[test]
    fn any_picks_the_reader_from_the_file() {
        assert!(any("a.json", VSCODE).is_ok());
        assert!(any("a.toml", PENGUIN).is_ok());
        assert!(any("a.toml", ALACRITTY).is_ok());
        assert!(any("foot.ini", FOOT).is_ok());
        assert!(any("ghostty", GHOSTTY).is_ok());
        assert!(any("kitty.conf", KITTY).is_ok());
        assert!(any("junk.conf", "hello world").is_err());
    }
}
