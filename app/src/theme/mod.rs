//! Colour themes. A theme is seven colours; Penguin Mail works out the
//! accent fill, the text on it, the link colour and the rest, and pulls
//! any pair that falls under 4.5:1 up to it, marking the theme
//! "Adjusted". Built-in themes ship in `data/themes.toml`; a person's own
//! sit in `~/.config/penguin-mail/themes/*.toml` and win on a clash.

pub(crate) mod color;
pub mod import;

use std::path::{Path, PathBuf};

use color::{AA, BLACK, WHITE, contrast, extreme_for, fix, flatten, mix};
use mailrs_domain::translate::gettext;
use serde::{Deserialize, Serialize};

pub const DEFAULT_LIGHT: &str = "adwaita";
pub const DEFAULT_DARK: &str = "adwaita-dark";

const BUILTIN: &str = include_str!("../../data/themes.toml");

/// The seven colours a theme file holds, each `#rrggbb`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Colors {
    pub window_bg: String,
    pub sidebar_bg: String,
    pub view_bg: String,
    pub card_bg: String,
    pub window_fg: String,
    pub dim_fg: String,
    pub accent_color: String,
}

impl Colors {
    /// The colours by role, for the editor.
    pub fn slots_mut(&mut self) -> [&mut String; 7] {
        [
            &mut self.window_bg,
            &mut self.sidebar_bg,
            &mut self.view_bg,
            &mut self.card_bg,
            &mut self.window_fg,
            &mut self.dim_fg,
            &mut self.accent_color,
        ]
    }

    #[cfg(test)]
    fn valid(&self) -> bool {
        [
            &self.window_bg,
            &self.sidebar_bg,
            &self.view_bg,
            &self.card_bg,
            &self.window_fg,
            &self.dim_fg,
            &self.accent_color,
        ]
        .iter()
        .all(|c| color::keep_alpha(c).as_deref() == Some(c.as_str()))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Theme {
    pub id: String,
    pub name: String,
    pub dark: bool,
    pub tags: Vec<String>,
    pub colors: Colors,
    /// Set for a theme read from the themes folder.
    pub user: bool,
}

/// How the four pairs the app promises read, before and after the fix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pair {
    Page,
    Secondary,
    Links,
    Buttons,
    /// Text on the window, the sidebar or the cards: shown only when it needed a fix.
    Window,
    Sidebar,
    Cards,
}

#[derive(Debug, Clone)]
pub struct Check {
    pub pair: Pair,
    pub ratio: f64,
    /// What the colour as the theme gave it reads at.
    pub raw_ratio: f64,
}

impl Check {
    pub fn fixed(&self) -> bool {
        self.raw_ratio < AA
    }
}

/// A theme with everything the app works out from it.
#[derive(Debug, Clone)]
pub struct Resolved {
    pub colors: Colors,
    pub fg: String,
    pub dim: String,
    pub link: String,
    pub fill: String,
    pub on: String,
    pub checks: [Check; 4],
    /// Text against the window, sidebar and cards, for those that needed a fix.
    pub extra: Vec<Check>,
    pub adjusted: bool,
    /// The share of the text colour that makes the secondary text over the page.
    pub dim_alpha: f64,
}

/// `colors` with each translucent colour laid over the one beneath it,
/// as the window shows them: the window over white or black, the sidebar,
/// page and text over the window, and the cards and accent over the page.
/// Contrast is measured on these.
fn flattened(colors: &Colors, dark: bool) -> Colors {
    let window = flatten(&colors.window_bg, if dark { BLACK } else { WHITE });
    let view = flatten(&colors.view_bg, &window);
    Colors {
        sidebar_bg: flatten(&colors.sidebar_bg, &window),
        card_bg: flatten(&colors.card_bg, &view),
        window_fg: flatten(&colors.window_fg, &view),
        dim_fg: flatten(&colors.dim_fg, &view),
        accent_color: flatten(&colors.accent_color, &view),
        window_bg: window,
        view_bg: view,
    }
}

pub fn resolve(colors: &Colors) -> Resolved {
    // A page lighter than middle grey is a light theme, whatever its alpha.
    let dark = contrast(&colors.view_bg[..7], WHITE) > contrast(&colors.view_bg[..7], BLACK);
    let mut c = flattened(colors, dark);
    let extreme = extreme_for(&c.view_bg);
    let (c_fg, c_dim) = (c.window_fg.clone(), c.dim_fg.clone());
    let mut fg = fix(&c.window_fg, &c.view_bg, extreme);
    let mut dim = fix(&c.dim_fg, &c.view_bg, &fg);
    // The text sits on the window, the sidebar and the cards as well, so it
    // is fixed against each of them too.
    let mut extra = Vec::new();
    let view = c.view_bg.clone();
    for pair in [Pair::Window, Pair::Sidebar, Pair::Cards] {
        let region = match pair {
            Pair::Window => &mut c.window_bg,
            Pair::Sidebar => &mut c.sidebar_bg,
            _ => &mut c.card_bg,
        };
        let raw_ratio = contrast(&c_fg, region).min(contrast(&c_dim, region));
        let (fixed_fg, fixed_dim) = {
            let f = fix(&fg, region, extreme_for(region));
            (f.clone(), fix(&dim, region, &f))
        };
        if contrast(&fixed_fg, &view) >= AA {
            (fg, dim) = (fixed_fg, fixed_dim);
        } else {
            // No one text colour reads on both this surface and the page (a
            // red sidebar under dark text), so the surface moves toward the
            // page until the text reads on it.
            let original = region.clone();
            for step in 1..=20 {
                *region = mix(&original, &view, f64::from(step) * 0.05);
                if contrast(&fg, region).min(contrast(&dim, region)) >= AA {
                    break;
                }
            }
        }
        if raw_ratio < AA {
            extra.push(Check {
                pair,
                ratio: contrast(&fg, region).min(contrast(&dim, region)),
                raw_ratio,
            });
        }
    }
    let link = fix(&c.accent_color, &c.view_bg, extreme);
    let mut on = if contrast(WHITE, &c.accent_color) >= contrast(&c.view_bg, &c.accent_color) {
        WHITE.to_string()
    } else {
        c.view_bg.clone()
    };
    let raw_buttons = contrast(&on, &c.accent_color);
    let toward = if contrast(&on, BLACK) > contrast(&on, WHITE) {
        BLACK
    } else {
        WHITE
    };
    let mut fill = c.accent_color.clone();
    for step in 1..=20 {
        if contrast(&on, &fill) >= AA {
            break;
        }
        fill = mix(&c.accent_color, toward, f64::from(step) * 0.05);
    }
    if contrast(&on, &fill) < AA {
        on = extreme_for(&fill).to_string();
    }
    let checks = [
        Check {
            pair: Pair::Page,
            ratio: contrast(&fg, &c.view_bg),
            raw_ratio: contrast(&c.window_fg, &c.view_bg),
        },
        Check {
            pair: Pair::Secondary,
            ratio: contrast(&dim, &c.view_bg),
            raw_ratio: contrast(&c.dim_fg, &c.view_bg),
        },
        Check {
            pair: Pair::Links,
            ratio: contrast(&link, &c.view_bg),
            raw_ratio: contrast(&c.accent_color, &c.view_bg),
        },
        Check {
            pair: Pair::Buttons,
            ratio: contrast(&on, &fill),
            raw_ratio: raw_buttons,
        },
    ];
    let adjusted = checks.iter().any(Check::fixed) || !extra.is_empty();
    let dim_alpha = dim_alpha(&fg, &dim, &c.view_bg);
    Resolved {
        colors: c,
        fg,
        dim,
        link,
        fill,
        on,
        checks,
        extra,
        adjusted,
        dim_alpha,
    }
}

/// The opacity at which `fg` over `bg` draws `dim`, averaged over the
/// channels that differ, kept in a range that still reads as dimmed.
fn dim_alpha(fg: &str, dim: &str, bg: &str) -> f64 {
    let (f, d, b) = (
        color::channels(fg),
        color::channels(dim),
        color::channels(bg),
    );
    let shares: Vec<f64> = (0..3)
        .filter(|&i| (f[i] - b[i]).abs() > 20.0)
        .map(|i| (d[i] - b[i]) / (f[i] - b[i]))
        .collect();
    if shares.is_empty() {
        return 0.7;
    }
    (shares.iter().sum::<f64>() / shares.len() as f64).clamp(0.5, 0.95)
}

/// The stylesheet for `colors`: libadwaita's variables, the app's own
/// `--accent-fill`, and the two named colours the conversation page reads
/// to draw plain mail the way dark mode does. Empty for a built-in
/// default, which is what style.css already draws.
pub fn css(r: &Resolved, dark: bool, use_accent: bool) -> String {
    let c = &r.colors;
    let popover = if dark { &c.card_bg } else { &c.view_bg };
    let mut css = format!(
        "@define-color view_bg_color {view};\n@define-color window_fg_color {fg};\n@define-color penguin_theme_active {fg};\n\
         window.app-surfaces {{\n\
         --window-bg-color: {window}; --window-fg-color: {fg};\n\
         --view-bg-color: {view}; --view-fg-color: {fg};\n\
         --headerbar-bg-color: {window}; --headerbar-fg-color: {fg}; --headerbar-backdrop-color: {window};\n\
         --sidebar-bg-color: {sidebar}; --sidebar-fg-color: {fg}; --sidebar-backdrop-color: {sidebar};\n\
         --card-bg-color: {card}; --card-fg-color: {fg};\n\
         --popover-bg-color: {popover}; --popover-fg-color: {fg};\n\
         --dialog-bg-color: {window}; --dialog-fg-color: {fg};\n\
         --dim-opacity: {alpha:.0}%;\n\
         --pill-bg: {pill}; --line-color: {line}; --line2-color: {line2};\n",
        window = c.window_bg,
        sidebar = c.sidebar_bg,
        view = c.view_bg,
        card = c.card_bg,
        fg = r.fg,
        alpha = r.dim_alpha * 100.0,
        // The stylesheet's capsules and hairlines are this share of the text over the page.
        pill = mix(&c.view_bg, &r.fg, if dark { 0.17 } else { 0.11 }),
        line = mix(&c.view_bg, &r.fg, if dark { 0.08 } else { 0.07 }),
        line2 = mix(&c.view_bg, &r.fg, if dark { 0.15 } else { 0.13 }),
    );
    // Surfaces every banner on the theme, in place of libadwaita's greys.
    let banner = format!(
        "banner > revealer > widget, banner > revealer > widget:backdrop {{\n\
         background-color: color-mix(in srgb, var({tint}) 14%, var(--window-bg-color));\n\
         color: var(--window-fg-color); }}\n",
        tint = if use_accent {
            "--accent-color"
        } else {
            "--window-fg-color"
        },
    );
    if use_accent {
        // The conversation page asks for these two by name.
        css.insert_str(
            0,
            &format!(
                "@define-color penguin_accent {};\n@define-color penguin_accent_text {};\n",
                r.fill, r.link
            ),
        );
        css.push_str(&format!(
            "--accent-bg-color: {fill}; --accent-fg-color: {on}; --accent-color: {link}; --accent-fill: {fill};\n",
            fill = r.fill,
            on = r.on,
            link = r.link,
        ));
    }
    css.push_str("}\n");
    css.push_str(&banner);
    css
}

#[derive(Deserialize)]
struct Entry {
    id: String,
    name: String,
    style: String,
    #[serde(default)]
    tags: Vec<String>,
    #[serde(flatten)]
    colors: Colors,
}

#[derive(Deserialize)]
struct BuiltinFile {
    theme: Vec<Entry>,
}

/// Every built-in theme. Parsed on demand and dropped by the caller, so
/// only the chosen two stay in memory.
pub fn builtin() -> Vec<Theme> {
    let file: BuiltinFile = toml::from_str(BUILTIN).expect("data/themes.toml parses");
    file.theme
        .into_iter()
        .map(|e| Theme {
            id: e.id,
            name: e.name,
            dark: e.style == "dark",
            tags: e.tags,
            colors: e.colors,
            user: false,
        })
        .collect()
}

/// Where a person's own theme files live.
pub fn user_dir() -> PathBuf {
    mailrs_client::folders::config()
        .join("penguin-mail")
        .join("themes")
}

/// Largest theme file read; a bigger one is not a theme.
const MAX_FILE: u64 = 1 << 20;

/// What the gallery lists, and the files that could not be read.
pub struct Library {
    pub themes: Vec<Theme>,
    /// One plain sentence per skipped file.
    pub notes: Vec<String>,
}

/// The built-in themes and the ones in `dir`. A file whose name or id
/// matches a built-in theme replaces it; a file that does not parse is
/// skipped and named in `notes`.
pub fn library(dir: &Path) -> Library {
    let mut themes = builtin();
    let mut notes = Vec::new();
    let mut users = Vec::new();
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "toml"))
        .collect();
    files.sort();
    for path in files {
        let file = path
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        let read = std::fs::metadata(&path)
            .map_err(|e| e.to_string())
            .and_then(|m| {
                if m.len() > MAX_FILE {
                    Err(gettext("The file is too large"))
                } else {
                    std::fs::read_to_string(&path).map_err(|e| e.to_string())
                }
            })
            .and_then(|text| import::penguin(&text));
        match read {
            Ok(mut theme) => {
                theme.id = path
                    .file_stem()
                    .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
                theme.user = true;
                users.push(theme);
            }
            Err(reason) => {
                tracing::warn!(file, reason, "skipping a theme file");
                notes.push(format!("{file}: {reason}"));
            }
        }
    }
    // A file replaces a built-in of its own mode only, so each mode keeps
    // its default whatever the files are called.
    for user in &users {
        themes.retain(|t| {
            t.dark != user.dark || (t.id != user.id && !t.name.eq_ignore_ascii_case(&user.name))
        });
    }
    themes.extend(users);
    Library { themes, notes }
}

/// The theme `id` names for light or dark mode, or the default for that
/// mode when no such theme exists or it is for the other mode.
pub fn pick(dir: &Path, id: &str, dark: bool) -> Theme {
    let default = if dark { DEFAULT_DARK } else { DEFAULT_LIGHT };
    let mut themes = library(dir).themes;
    let at = themes.iter().position(|t| t.id == id && t.dark == dark);
    match at {
        Some(at) => themes.swap_remove(at),
        // A file may have taken the default's place, so ask the built-ins.
        None => builtin()
            .into_iter()
            .find(|t| t.id == default)
            .expect("the defaults are built in"),
    }
}

/// Whether the theme is the stylesheet's own colours.
pub fn is_default(id: &str) -> bool {
    id == DEFAULT_LIGHT || id == DEFAULT_DARK
}

/// The text of a theme file.
pub fn to_toml(theme: &Theme) -> String {
    // The serializer escapes a name the way TOML reads it back. Rust's
    // debug format writes an emoji's variation selector as `\u{fe0f}`,
    // which TOML calls an error, and the saved theme vanished.
    #[derive(serde::Serialize)]
    struct Colors<'a> {
        window_bg: &'a str,
        sidebar_bg: &'a str,
        view_bg: &'a str,
        card_bg: &'a str,
        window_fg: &'a str,
        dim_fg: &'a str,
        accent_color: &'a str,
    }
    #[derive(serde::Serialize)]
    struct File<'a> {
        name: &'a str,
        style: &'a str,
        tags: &'a [String],
        colors: Colors<'a>,
    }
    let c = &theme.colors;
    toml::to_string(&File {
        name: &theme.name,
        style: if theme.dark { "dark" } else { "light" },
        tags: &theme.tags,
        colors: Colors {
            window_bg: &c.window_bg,
            sidebar_bg: &c.sidebar_bg,
            view_bg: &c.view_bg,
            card_bg: &c.card_bg,
            window_fg: &c.window_fg,
            dim_fg: &c.dim_fg,
            accent_color: &c.accent_color,
        },
    })
    .expect("a theme is plain strings")
}

/// Deletes the user theme `id` from `dir` and returns its text, so a
/// caller can put it back with [`restore`].
pub fn remove(dir: &Path, id: &str) -> std::io::Result<String> {
    let path = dir.join(format!("{id}.toml"));
    let text = std::fs::read_to_string(&path)?;
    std::fs::remove_file(&path)?;
    Ok(text)
}

/// Writes back what [`remove`] returned.
/// Never replaces a file saved under the same name since: that is an
/// `AlreadyExists` error.
pub fn restore(dir: &Path, id: &str, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    std::fs::create_dir_all(dir)?;
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dir.join(format!("{id}.toml")))?
        .write_all(text.as_bytes())
}

/// A file name for `name`: lower-case letters, digits and dashes.
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let out = out.trim_end_matches('-').to_string();
    if out.is_empty() { "theme".into() } else { out }
}

/// Writes `theme` into `dir` under a name no file has, through a temporary
/// file so a crash leaves no half-written theme. Returns the id it got.
pub fn save(dir: &Path, theme: &Theme) -> std::io::Result<String> {
    std::fs::create_dir_all(dir)?;
    let base = slug(&theme.name);
    let mut id = base.clone();
    let mut n = 2;
    let taken: Vec<String> = builtin().into_iter().map(|t| t.id).collect();
    while dir.join(format!("{id}.toml")).exists() || taken.contains(&id) {
        id = format!("{base}-{n}");
        n += 1;
    }
    let path = dir.join(format!("{id}.toml"));
    let temp = dir.join(format!(".{id}.toml.tmp"));
    std::fs::write(&temp, to_toml(theme))?;
    std::fs::rename(&temp, &path)?;
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_are_at_least_a_hundred_built_in_themes_with_unique_ids() {
        let themes = builtin();
        assert!(themes.len() >= 100, "{}", themes.len());
        let mut ids: Vec<_> = themes.iter().map(|t| &t.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), themes.len());
        assert!(themes.iter().any(|t| t.id == DEFAULT_LIGHT && !t.dark));
        assert!(themes.iter().any(|t| t.id == DEFAULT_DARK && t.dark));
    }

    #[test]
    fn every_built_in_theme_passes_aa_on_all_four_pairs_after_the_fix() {
        for theme in builtin() {
            assert!(theme.colors.valid(), "{} has a bad colour", theme.id);
            let r = resolve(&theme.colors);
            for bg in [&r.colors.window_bg, &r.colors.sidebar_bg, &r.colors.card_bg] {
                for text in [&r.fg, &r.dim] {
                    assert!(contrast(text, bg) >= AA, "{}: {text} on {bg}", theme.id);
                }
            }
            for check in &r.checks {
                assert!(
                    check.ratio >= AA,
                    "{}: {:?} reads {:.2}:1",
                    theme.id,
                    check.pair,
                    check.ratio
                );
            }
        }
    }

    #[test]
    fn a_light_theme_has_a_light_page_and_a_dark_theme_a_dark_one() {
        for theme in builtin() {
            let light_page =
                contrast(&theme.colors.view_bg, WHITE) < contrast(&theme.colors.view_bg, BLACK);
            assert_eq!(light_page, !theme.dark, "{}", theme.id);
        }
    }

    #[test]
    fn the_default_themes_match_the_stylesheets_windows() {
        let themes = builtin();
        let light = themes
            .iter()
            .find(|t| t.id == DEFAULT_LIGHT)
            .expect("light");
        assert_eq!(light.colors.window_bg, "#f6f6f7");
        let dark = themes.iter().find(|t| t.id == DEFAULT_DARK).expect("dark");
        assert_eq!(dark.colors.view_bg, "#1e1e21");
    }

    #[test]
    fn a_failing_theme_is_fixed_and_marked_adjusted() {
        let mut c = builtin().remove(0).colors;
        c.accent_color = "#ffee88".into();
        c.dim_fg = "#cccccc".into();
        let r = resolve(&c);
        assert!(r.adjusted);
        assert!(contrast(&r.link, &c.view_bg) >= AA);
        assert!(contrast(&r.dim, &c.view_bg) >= AA);
        assert!(contrast(&r.on, &r.fill) >= AA);
    }

    #[test]
    fn a_translucent_colour_is_measured_over_the_one_beneath() {
        let mut c = builtin()
            .into_iter()
            .find(|t| t.id == DEFAULT_DARK)
            .expect("dark")
            .colors;
        c.window_fg = "#ffffff10".into();
        let r = resolve(&c);
        assert!(
            r.adjusted,
            "a nearly invisible text colour is not left as it is"
        );
        assert!(contrast(&r.fg, &r.colors.view_bg) >= AA);
        assert!(
            r.colors.window_fg.len() == 7,
            "the stylesheet gets flat colours"
        );
    }

    #[test]
    fn a_translucent_colour_is_written_with_its_alpha() {
        let mut theme = builtin().remove(0);
        theme.colors.accent_color = "#3584e480".into();
        let back = import::penguin(&to_toml(&theme)).expect("parses");
        assert_eq!(back.colors.accent_color, "#3584e480");
    }

    #[test]
    fn the_css_sets_the_accent_only_when_asked() {
        let r = resolve(&builtin().remove(1).colors);
        assert!(css(&r, false, true).contains("--accent-fill"));
        assert!(!css(&r, false, false).contains("--accent"));
        assert!(css(&r, false, false).contains("@define-color view_bg_color"));
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pm-theme-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    #[test]
    fn a_broken_theme_file_is_skipped_and_named() {
        let dir = temp_dir("broken");
        std::fs::write(
            dir.join("bad.toml"),
            "name = \"Bad\"\nstyle = \"dark\"\n[colors]\nwindow_bg = \"nope\"\n",
        )
        .expect("write");
        let theme = pick(&dir, "bad", true);
        let lib = library(&dir);
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(lib.notes.len(), 1);
        assert!(lib.notes[0].starts_with("bad.toml"));
        assert_eq!(theme.id, DEFAULT_DARK, "the default comes back");
        assert!(!lib.themes.iter().any(|t| t.id == "bad"));
    }

    #[test]
    fn a_theme_named_with_an_emoji_or_a_combining_accent_is_listed_after_it_is_saved() {
        let dir = temp_dir("emoji");
        for name in ["Sunny \u{2600}\u{fe0f}", "Cafe\u{301} \"quoted\" \\ slash"] {
            let mut theme = builtin()
                .into_iter()
                .find(|t| t.id == "nord")
                .expect("nord");
            theme.name = name.into();
            save(&dir, &theme).expect("save");
            let lib = library(&dir);
            assert!(lib.notes.is_empty(), "{:?}", lib.notes);
            assert!(
                lib.themes.iter().any(|t| t.user && t.name == name),
                "{name}"
            );
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_saved_theme_loads_and_beats_a_built_in_of_the_same_name() {
        let dir = temp_dir("save");
        let mut theme = builtin()
            .into_iter()
            .find(|t| t.id == "nord")
            .expect("nord");
        theme.colors.accent_color = "#112233".into();
        let id = save(&dir, &theme).expect("save");
        assert_eq!(id, "nord-2", "a built-in id is taken");
        let lib = library(&dir);
        std::fs::remove_dir_all(&dir).ok();
        assert!(lib.notes.is_empty());
        let nords: Vec<_> = lib.themes.iter().filter(|t| t.name == "Nord").collect();
        assert_eq!(nords.len(), 1);
        assert!(nords[0].user);
        assert_eq!(nords[0].colors.accent_color, "#112233");
    }

    #[test]
    fn a_theme_file_round_trips() {
        let theme = builtin().remove(3);
        let back = import::penguin(&to_toml(&theme)).expect("parses");
        assert_eq!(back.colors, theme.colors);
        assert_eq!(back.dark, theme.dark);
        assert_eq!(back.name, theme.name);
    }

    #[test]
    fn text_that_fails_on_the_sidebar_is_fixed_and_counts_as_adjusted() {
        let mut c = builtin()
            .into_iter()
            .find(|t| t.id == DEFAULT_LIGHT)
            .expect("light")
            .colors;
        c.sidebar_bg = "#777777".into();
        let r = resolve(&c);
        assert!(r.adjusted);
        assert!(r.extra.iter().any(|e| e.pair == Pair::Sidebar && e.fixed()));
        assert!(contrast(&r.fg, &r.colors.sidebar_bg) >= AA);
        assert!(contrast(&r.dim, &r.colors.sidebar_bg) >= AA);
    }

    #[test]
    fn a_file_named_like_a_default_of_the_other_mode_cannot_remove_it() {
        let dir = temp_dir("shadow");
        let mut theme = builtin()
            .into_iter()
            .find(|t| t.id == DEFAULT_DARK)
            .expect("dark");
        theme.dark = false;
        theme.id = String::new();
        std::fs::write(dir.join("adwaita-dark.toml"), to_toml(&theme)).expect("write");
        // A light file with the dark default's name and id, and a dark file
        // that replaces the dark default outright.
        let mut replacement = theme.clone();
        replacement.dark = true;
        replacement.name = "Adwaita Dark".into();
        std::fs::write(dir.join("mine.toml"), to_toml(&replacement)).expect("write");
        let dark = pick(&dir, "gone", true);
        let light = pick(&dir, DEFAULT_LIGHT, false);
        let lib = library(&dir);
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(dark.id, DEFAULT_DARK, "no panic, and the built-in default");
        assert_eq!(light.id, DEFAULT_LIGHT);
        assert!(
            lib.themes
                .iter()
                .any(|t| t.user && t.dark && t.id == "mine")
        );
    }

    #[test]
    fn undo_does_not_overwrite_a_theme_saved_since() {
        let dir = temp_dir("undo-clash");
        let id = save(&dir, &builtin().remove(2)).expect("save");
        let text = remove(&dir, &id).expect("remove");
        std::fs::write(dir.join(format!("{id}.toml")), "newer").expect("write");
        let err = restore(&dir, &id, &text).expect_err("refuses");
        let kept = std::fs::read_to_string(dir.join(format!("{id}.toml"))).expect("read");
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(err.kind(), std::io::ErrorKind::AlreadyExists);
        assert_eq!(kept, "newer");
    }

    #[test]
    fn a_deleted_theme_comes_back_with_undo() {
        let dir = temp_dir("undo");
        let id = save(&dir, &builtin().remove(2)).expect("save");
        let text = remove(&dir, &id).expect("remove");
        assert!(!library(&dir).themes.iter().any(|t| t.id == id));
        restore(&dir, &id, &text).expect("restore");
        let back = library(&dir);
        std::fs::remove_dir_all(&dir).ok();
        assert!(back.themes.iter().any(|t| t.id == id && t.user));
        assert!(remove(&dir, "gone").is_err());
    }

    #[test]
    fn slugs_are_file_safe() {
        assert_eq!(slug("Rosé Pine / Moon!"), "ros-pine-moon");
        assert_eq!(slug("///"), "theme");
    }
}
