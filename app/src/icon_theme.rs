//! The app draws its icons for Adwaita by default. Another desktop theme,
//! such as Ubuntu's Yaru, swaps some of the symbolic icons for its own and
//! leaves the rest to Adwaita, so the toolbar mixes two styles. A snap or a
//! Flatpak may not see the desktop's theme at all (Cinnamon names Mint-Y
//! over XSETTINGS, which is not inside the snap), and then every button but
//! GTK's own shows a broken picture.
//!
//! The person picks the style in Preferences. A bundled style is a folder of
//! symbolic SVGs inside the program (`scripts/icon-styles.py` writes them).
//! GTK looks a theme up on disk, and a theme in the resources would lose to
//! Adwaita's own file of the same name, so the chosen style is copied once
//! into a theme folder in the cache and set as the icon theme. The theme
//! inherits Adwaita, so a name the style lacks still draws.

use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Once, OnceLock};

/// The theme the app's icons are drawn for, and the one every package
/// carries.
pub const THEME: &str = "Adwaita";
/// The ids of the two styles that are not a bundled folder.
pub const DEFAULT: &str = "adwaita";
pub const SYSTEM: &str = "system";

const RESOURCES: &str = "/io/github/c9dev/PenguinMail/icon-styles";

/// One bundled icon style, from `data/icon-styles/styles.tsv`.
pub struct Style {
    pub id: &'static str,
    pub label: &'static str,
    pub licence: &'static str,
    /// The copyright line, or for Font Awesome its full credit.
    pub credit: &'static str,
    /// The licence text of the package, in the resources at
    /// `icon-styles/licenses/<this>.txt`.
    pub licence_file: &'static str,
}

/// The licence text of a bundled style, shown in About.
pub fn licence_text(style: &Style) -> String {
    gtk::gio::resources_lookup_data(
        &format!("{RESOURCES}/licenses/{}.txt", style.licence_file),
        gtk::gio::ResourceLookupFlags::NONE,
    )
    .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
    .unwrap_or_default()
}

/// The bundled styles, in the order the table lists them.
pub fn bundled() -> &'static [Style] {
    static STYLES: LazyLock<Vec<Style>> = LazyLock::new(|| {
        include_str!("../data/icon-styles/styles.tsv")
            .lines()
            .filter_map(|line| {
                let mut f = line.split('\t');
                Some(Style {
                    id: f.next()?,
                    label: f.next()?,
                    licence: f.next()?,
                    credit: f.nth(1)?,
                    licence_file: f.next()?,
                })
            })
            .collect()
    });
    &STYLES
}

/// The resource path of one icon of a bundled style.
pub fn resource_of(id: &str, name: &str) -> String {
    format!("resource://{RESOURCES}/{id}/{name}-symbolic.svg")
}

/// The icon theme name the desktop had before the app set its own.
pub fn desktop_theme() -> Option<&'static str> {
    DESKTOP.get().map(String::as_str).filter(|n| !n.is_empty())
}

static DESKTOP: OnceLock<String> = OnceLock::new();

/// Draws the app's icons in the style `id` names. An id that is unknown, or
/// a style that will not load, leaves the default, Adwaita.
pub fn apply(id: &str) {
    let Some(display) = gtk::gdk::Display::default() else {
        return;
    };
    let settings = gtk::Settings::for_display(&display);
    let desktop = DESKTOP.get_or_init(|| {
        settings
            .gtk_icon_theme_name()
            .map(|name| name.to_string())
            .unwrap_or_default()
    });
    let name = theme_for(id, desktop).unwrap_or_else(|error| {
        tracing::warn!(style = id, %error, "icon style not applied, using Adwaita");
        THEME.to_owned()
    });
    static PATH: Once = Once::new();
    PATH.call_once(|| gtk::IconTheme::for_display(&display).add_search_path(cache_dir()));
    settings.set_gtk_icon_theme_name(Some(&name));
}

fn cache_dir() -> PathBuf {
    gtk::glib::user_cache_dir().join("penguin-mail/icons")
}

/// The theme name that draws style `id`, writing its folder if it is new.
fn theme_for(id: &str, desktop: &str) -> Result<String, String> {
    let root = cache_dir();
    let name = format!("penguin-{id}");
    let keep = match id {
        DEFAULT => None,
        SYSTEM if desktop.is_empty() || desktop == THEME => None,
        SYSTEM => {
            write_theme(
                &root.join(&name),
                &name,
                &format!("{desktop},{THEME}"),
                None,
            )?;
            Some(name.clone())
        }
        _ if bundled().iter().any(|style| style.id == id) => {
            write_theme(&root.join(&name), &name, THEME, Some(id))?;
            Some(name.clone())
        }
        _ => return Err("no such icon style".into()),
    };
    // Only the chosen style stays on disk.
    if let Ok(entries) = std::fs::read_dir(&root) {
        for entry in entries.flatten() {
            let other = entry.file_name();
            let other = other.to_string_lossy();
            if other.starts_with("penguin-") && Some(other.as_ref()) != keep.as_deref() {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
    }
    Ok(keep.unwrap_or_else(|| THEME.to_owned()))
}

/// Writes the theme folder `dir`: its `index.theme`, and the style's icons
/// copied out of the resources. It is built in a folder beside `dir` and
/// renamed into place, so another copy of the app sharing the cache never
/// sees half of it. A stamp, written last, names the app version and the
/// `Inherits=` line, so a change of either builds the folder again.
fn write_theme(dir: &Path, name: &str, inherits: &str, style: Option<&str>) -> Result<(), String> {
    let stamp_text = format!("{}\n{inherits}", env!("CARGO_PKG_VERSION"));
    let stamp_is_current =
        |at: &Path| std::fs::read_to_string(at.join(".version")).is_ok_and(|v| v == stamp_text);
    if stamp_is_current(dir) {
        return Ok(());
    }
    let io = |e: std::io::Error| format!("{}: {e}", dir.display());
    let parent = dir.parent().ok_or("the icon cache has no folder")?;
    let temp = parent.join(format!(".{name}.{}.tmp", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp);
    let built = build_theme(&temp, name, inherits, style, &stamp_text).map_err(|e| e.to_string());
    if let Err(error) = built {
        let _ = std::fs::remove_dir_all(&temp);
        return Err(error);
    }
    let _ = std::fs::remove_dir_all(dir);
    if let Err(error) = std::fs::rename(&temp, dir) {
        // Another copy of the app renamed its own in first; that one is whole.
        let whole = stamp_is_current(dir);
        let _ = std::fs::remove_dir_all(&temp);
        if !whole {
            return Err(io(error));
        }
    }
    Ok(())
}

fn build_theme(
    dir: &Path,
    name: &str,
    inherits: &str,
    style: Option<&str>,
    stamp: &str,
) -> Result<(), String> {
    let io = |e: std::io::Error| format!("{}: {e}", dir.display());
    let icons = dir.join("symbolic");
    std::fs::create_dir_all(&icons).map_err(io)?;
    std::fs::write(
        dir.join("index.theme"),
        format!(
            "[Icon Theme]\nName={name}\nComment=Penguin Mail icon style\nInherits={inherits}\n\
             Directories=symbolic\n\n[symbolic]\nContext=Actions\nSize=16\nMinSize=8\nMaxSize=512\nType=Scalable\n"
        ),
    )
    .map_err(io)?;
    if let Some(id) = style {
        let from = format!("{RESOURCES}/{id}");
        let files =
            gtk::gio::resources_enumerate_children(&from, gtk::gio::ResourceLookupFlags::NONE)
                .map_err(|e| e.to_string())?;
        for file in files {
            let bytes = gtk::gio::resources_lookup_data(
                &format!("{from}/{file}"),
                gtk::gio::ResourceLookupFlags::NONE,
            )
            .map_err(|e| e.to_string())?;
            std::fs::write(icons.join(file.as_str()), &bytes).map_err(io)?;
        }
    }
    std::fs::write(dir.join(".version"), stamp).map_err(io)
}

#[cfg(test)]
mod tests {
    /// Icons GTK carries in its own resources, so they show under every
    /// theme. Adwaita 48, as Debian 13 ships it, dropped the first.
    const GTK_CARRIES: &[&str] = &["emblem-system-symbolic"];

    /// Every `-symbolic` name in the app's code that neither Adwaita, GTK
    /// nor the app's own icons hold. libadwaita draws its own `adw-` icons.
    fn missing_icons(adwaita: &std::path::Path) -> Vec<String> {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut have = std::collections::HashSet::new();
        for dir in [adwaita.to_path_buf(), root.join("data/icons")] {
            collect_svgs(&dir, &mut have);
        }
        let mut names = std::collections::BTreeSet::new();
        collect_names(&root.join("src"), &mut names);
        names
            .into_iter()
            .filter(|name| !name.starts_with("adw-") && !have.contains(name))
            .filter(|name| !GTK_CARRIES.contains(&name.as_str()))
            .collect()
    }

    fn collect_svgs(dir: &std::path::Path, out: &mut std::collections::HashSet<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                collect_svgs(&path, out);
            } else if let Some(name) = path.file_name().and_then(|n| n.to_str())
                && let Some(stem) = name.strip_suffix(".svg")
            {
                out.insert(stem.to_owned());
            }
        }
    }

    /// Quoted names ending in `-symbolic` in every Rust file under `dir`.
    fn collect_names(dir: &std::path::Path, out: &mut std::collections::BTreeSet<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                collect_names(&path, out);
                continue;
            }
            if path.extension().is_none_or(|ext| ext != "rs") {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            for piece in text.split('"').skip(1).step_by(2) {
                // A bare "-symbolic" is a suffix some code checks for.
                let is_name = piece.ends_with("-symbolic")
                    && !piece.starts_with('-')
                    && piece
                        .chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
                if is_name {
                    out.insert(piece.to_owned());
                }
            }
        }
    }

    #[test]
    fn every_icon_the_app_names_is_in_adwaita_or_the_app() {
        let adwaita = std::path::Path::new("/usr/share/icons/Adwaita");
        if !adwaita.join("index.theme").exists() {
            eprintln!("skipping: Adwaita is not installed");
            return;
        }
        assert_eq!(missing_icons(adwaita), Vec::<String>::new());
    }

    fn style_dir(id: &str) -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("data/icon-styles")
            .join(id)
    }

    #[test]
    fn every_style_covers_half_of_the_icons_the_app_names() {
        let mut names = std::collections::BTreeSet::new();
        collect_names(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut names,
        );
        assert!(names.len() > 100, "found only {} icon names", names.len());
        assert!(super::bundled().len() >= 20, "fewer than 20 styles");
        for style in super::bundled() {
            let mut have = std::collections::HashSet::new();
            collect_svgs(&style_dir(style.id), &mut have);
            let covered = names.iter().filter(|n| have.contains(*n)).count();
            let share = covered as f64 / names.len() as f64;
            eprintln!(
                "{}: {covered} of {} ({:.0}%)",
                style.id,
                names.len(),
                share * 100.0
            );
            // A name with no glyph of the same meaning is left to Adwaita, so
            // the floor is low; the script drops a set under the same share.
            assert!(
                share >= 0.5,
                "{} covers only {covered} of {}",
                style.id,
                names.len()
            );
        }
    }

    #[test]
    fn every_style_icon_parses_and_is_only_filled_shapes() {
        for style in super::bundled() {
            for entry in std::fs::read_dir(style_dir(style.id)).unwrap().flatten() {
                let path = entry.path();
                let text = std::fs::read_to_string(&path).unwrap();
                let doc = roxmltree::Document::parse(&text)
                    .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
                for node in doc.descendants().filter(|n| n.is_element()) {
                    let tag = node.tag_name().name();
                    assert!(
                        ["svg", "path", "rect", "circle"].contains(&tag),
                        "{}: <{tag}>",
                        path.display()
                    );
                    assert!(
                        node.attribute("stroke").is_none(),
                        "{}: stroke",
                        path.display()
                    );
                }
            }
        }
    }
}
