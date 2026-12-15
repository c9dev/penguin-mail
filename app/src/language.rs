//! The language the interface is in: where its words come from, what the
//! person may pick, and how a choice reaches gettext.
//!
//! Left alone, gettext follows the desktop, reading `LANGUAGE`,
//! `LC_ALL`, `LC_MESSAGES` and `LANG` in that order. A person who picks a
//! language instead gets `LANGUAGE` set from the preference, which is
//! ahead of all of them. Either way it has to happen before the first word
//! is built, so [`bind`] runs at the top of `main`.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use mailrs_domain::translate::DOMAIN;

include!(concat!(env!("OUT_DIR"), "/languages.rs"));

/// Where to read the translations from, when the usual places are wrong.
const LOCALE_DIR: &str = "PENGUIN_MAIL_LOCALE_DIR";

/// The desktop's own `LANGUAGE`, empty when it set none, as the first copy
/// of the app found it. A copy the app starts again inherits it, and
/// [`environment`] says why that matters.
const DESKTOP_LANGUAGE: &str = "PENGUIN_MAIL_DESKTOP_LANGUAGE";

/// One language the Language preference offers.
pub struct Language {
    /// The locale code, such as `pt_PT`. Empty follows the desktop.
    pub code: String,
    /// The language's name in that language.
    pub name: String,
}

/// The directory holding the compiled translations. An installed copy
/// keeps them under the prefix it was installed into; a copy run from the
/// build tree reads `target/locale`, which `scripts/update-po.sh` fills,
/// so `--demo` speaks the same language as an installed app. `None` when
/// this computer has no catalogue of ours at all, and gettext then keeps
/// the place it names for the platform itself.
pub fn locale_dir() -> Option<PathBuf> {
    if let Some(named) = std::env::var_os(LOCALE_DIR) {
        return Some(PathBuf::from(named));
    }
    // `<prefix>/bin/penguin-mail` once installed, `target/<profile>/
    // penguin-mail` in the build tree: both sit two directories below the
    // one that holds the catalogues.
    let above = mailrs_client::exe::path()
        .ok()
        .and_then(|exe| exe.parent().and_then(Path::parent).map(Path::to_path_buf));
    let ours = above
        .into_iter()
        .flat_map(|above| catalogues(above, has_ours));
    // The system's own, when the app's place holds none. GLib names them
    // for this desktop and this prefix, `/usr/share` being only the first
    // entry it starts from, so a copy installed under `/usr/local` or kept
    // in a Flatpak is found where its own desktop finds it.
    ours.chain(system_catalogues())
        .find(|directory| has_ours(directory))
}

/// The catalogue directories of this desktop: each folder GLib lists for
/// data, under `locale`, which is where a GNU package's words go.
fn system_catalogues() -> impl Iterator<Item = PathBuf> {
    gtk::glib::system_data_dirs()
        .into_iter()
        .map(|share| share.join("locale"))
}

/// The catalogue directories under the prefix `above`, in the order they
/// are worth trying. An installed copy keeps them under `share/locale` and
/// a copy run from the build tree under `locale`.
fn catalogues(above: PathBuf, has_ours: impl Fn(&Path) -> bool) -> impl Iterator<Item = PathBuf> {
    [above.join("share/locale"), above.join("locale")]
        .into_iter()
        .filter(move |directory| has_ours(directory))
}

/// Whether `directory` holds a compiled catalogue of ours in any language.
/// A language directory is what the app looks in, so one is enough to say
/// this is where they all are.
fn has_ours(directory: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return false;
    };
    entries.filter_map(Result::ok).any(|entry| {
        entry
            .path()
            .join("LC_MESSAGES")
            .join(DOMAIN)
            .with_extension("mo")
            .is_file()
    })
}

/// What the environment holds once a start has settled the language: the
/// desktop's own `LANGUAGE`, to hand on to the next copy, and the
/// `LANGUAGE` this copy runs with, `None` for none at all.
#[derive(Debug, PartialEq)]
struct Environment {
    desktop: OsString,
    language: Option<OsString>,
}

/// Settles the language from the desktop's `LANGUAGE` as an earlier copy
/// handed it on (`inherited`), the `LANGUAGE` this copy was started with,
/// and the preference.
///
/// The app restarts itself for a new language, to return memory and after
/// an update, and each new copy inherits the environment of the old one,
/// `LANGUAGE` included. Taken at face value, that would keep a language the
/// person has since switched away from, because Follow System leaves
/// `LANGUAGE` alone. So the first copy notes what the desktop set, and every
/// copy after it starts from that note rather than from what it inherited.
fn environment(inherited: Option<&OsStr>, language: Option<&OsStr>, chosen: &str) -> Environment {
    let desktop = inherited
        .or(language)
        .map(OsStr::to_os_string)
        .unwrap_or_default();
    let language = if !chosen.is_empty() {
        Some(OsString::from(chosen))
    } else if desktop.is_empty() {
        None
    } else {
        Some(desktop.clone())
    };
    Environment { desktop, language }
}

/// Points gettext at the translations, in `chosen` or in whatever the
/// desktop asked for when `chosen` is empty. Nothing a person reads may be
/// built before this runs, or the first words out are English whatever the
/// locale says.
pub fn bind(chosen: &str) {
    // Startup, before any window or worker: nothing else is reading the
    // environment or the locale while these set them.
    unsafe {
        let settled = environment(
            std::env::var_os(DESKTOP_LANGUAGE).as_deref(),
            std::env::var_os("LANGUAGE").as_deref(),
            chosen,
        );
        std::env::set_var(DESKTOP_LANGUAGE, &settled.desktop);
        match &settled.language {
            Some(language) => std::env::set_var("LANGUAGE", language),
            None => std::env::remove_var("LANGUAGE"),
        }
        // Windows has no LC_MESSAGES and its setlocale numbers differ
        // from glibc's, so the calls below stay on Unix; libintl reads
        // LANGUAGE there all the same.
        #[cfg(not(windows))]
        {
            // A locale the system lacks, as a Flatpak runtime lacks most,
            // leaves the bare C one, whose characters are ASCII. Helpers
            // inherit it, and the web engine's flatpak-spawn then cannot
            // read a non-ASCII argument, so no message view starts. Another
            // UTF-8 locale takes its place, and the language the missing
            // one named still reaches gettext through LANGUAGE.
            if gettextrs::setlocale(gettextrs::LocaleCategory::LcAll, "").is_none() {
                if settled.language.is_none()
                    && let Some(language) = locale_language(|name| std::env::var(name).ok())
                {
                    std::env::set_var("LANGUAGE", language);
                }
                if let Some(locale) = utf8_stand_in(gettextrs::LocaleCategory::LcAll) {
                    std::env::set_var("LC_ALL", locale);
                }
            }
            // glibc ignores LANGUAGE while the message locale is the bare
            // C one, so a desktop that sets no locale at all needs
            // telling.
            if !chosen.is_empty() && messages_locale_is_bare() {
                let named = gettextrs::setlocale(
                    gettextrs::LocaleCategory::LcMessages,
                    format!("{chosen}.UTF-8"),
                );
                // A translation ships as a catalogue; the matching locale
                // is a separate thing the system may never have generated.
                // pt_PT is missing from plenty of installs.
                if named.is_none() {
                    utf8_stand_in(gettextrs::LocaleCategory::LcMessages);
                }
            }
        }
    }
    // With no catalogue of ours anywhere, gettext keeps the place it names
    // for the platform, which is the right one for a copy this code does not
    // know how to find.
    if let Some(directory) = locale_dir()
        && gettextrs::bindtextdomain(DOMAIN, directory).is_err()
    {
        return;
    }
    let _ = gettextrs::bind_textdomain_codeset(DOMAIN, "UTF-8");
    let _ = gettextrs::textdomain(DOMAIN);
}

/// Sets `category` to the first UTF-8 locale the system has, for one it
/// lacks, and says which. gettext reads `LANGUAGE` under any locale but C,
/// and glibc counts C.UTF-8 as C since 2.35, so an English one comes first
/// and C.UTF-8, which every system has, only keeps the characters UTF-8.
#[cfg(not(windows))]
fn utf8_stand_in(category: gettextrs::LocaleCategory) -> Option<&'static str> {
    ["en_US.UTF-8", "en_GB.UTF-8", "C.UTF-8"]
        .into_iter()
        // Startup only, from `bind`, before anything else reads the locale.
        .find(|locale| unsafe { gettextrs::setlocale(category, *locale) }.is_some())
}

/// The language the environment's locale names, as gettext's `LANGUAGE`
/// spells it: `pt_PT` from `pt_PT.UTF-8@euro`. `None` for C and POSIX.
#[cfg(not(windows))]
fn locale_language(var: impl Fn(&str) -> Option<String>) -> Option<String> {
    let locale = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .find_map(|name| var(name).filter(|value| !value.is_empty()))?;
    let language = locale.split(['.', '@']).next()?;
    (!matches!(language, "" | "C" | "POSIX")).then(|| language.to_string())
}

/// Whether the message locale is `C` or `POSIX`, which translate nothing.
#[cfg(not(windows))]
fn messages_locale_is_bare() -> bool {
    let name = unsafe { gettextrs::setlocale(gettextrs::LocaleCategory::LcMessages, "") };
    name.is_none_or(|name| name == b"C" || name == b"POSIX")
}

/// The languages the person may pick, American English first, since the
/// source strings are written in it, then every translation whose
/// catalogue is installed, British English among them. A language is left out until
/// its `.mo` is there, so the list never offers one that would do nothing.
pub fn choices() -> Vec<Language> {
    let mut languages = vec![Language {
        code: "en".into(),
        name: "English (United States)".into(),
    }];
    let Some(dir) = locale_dir() else {
        return languages;
    };
    for (code, name) in TRANSLATED {
        let catalogue = dir
            .join(code)
            .join("LC_MESSAGES")
            .join(format!("{DOMAIN}.mo"));
        if catalogue.is_file() {
            languages.push(Language {
                code: (*code).into(),
                name: (*name).into(),
            });
        }
    }
    languages
}

/// Where `code` sits in [`choices`], counting Follow System as the first
/// row. An unknown code falls back to Follow System.
pub fn row_of(languages: &[Language], code: &str) -> u32 {
    languages
        .iter()
        .position(|language| language.code == code)
        .map_or(0, |at| at as u32 + 1)
}

/// The code the row at `index` picks, counting Follow System as the first
/// row, whose code is empty.
pub fn code_at(languages: &[Language], index: u32) -> String {
    match index.checked_sub(1) {
        Some(at) => languages
            .get(at as usize)
            .map_or_else(String::new, |language| language.code.clone()),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {

    #[cfg(not(windows))]
    #[test]
    fn a_missing_locale_still_names_its_language() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |name: &str| {
                pairs
                    .iter()
                    .find(|(key, _)| *key == name)
                    .map(|(_, value)| value.to_string())
            }
        };
        assert_eq!(
            locale_language(env(&[("LANG", "ru_RU.UTF-8")])).as_deref(),
            Some("ru_RU")
        );
        assert_eq!(
            locale_language(env(&[("LANG", "pt_PT.UTF-8@euro")])).as_deref(),
            Some("pt_PT")
        );
        assert_eq!(
            locale_language(env(&[
                ("LC_ALL", ""),
                ("LC_MESSAGES", "de_DE"),
                ("LANG", "fr_FR.UTF-8")
            ]))
            .as_deref(),
            Some("de_DE"),
            "the first locale variable that is set wins"
        );
        assert_eq!(locale_language(env(&[("LANG", "C.UTF-8")])), None);
        assert_eq!(locale_language(env(&[])), None);
    }

    use super::*;

    fn start(inherited: Option<&str>, language: Option<&str>, chosen: &str) -> Environment {
        environment(inherited.map(OsStr::new), language.map(OsStr::new), chosen)
    }

    /// A first start keeps the desktop's own LANGUAGE for a later restart
    /// and leaves it in force while the preference follows the desktop.
    #[test]
    fn a_first_start_keeps_what_the_desktop_asked_for() {
        let env = start(None, Some("de_DE:de"), "");
        assert_eq!(env.desktop, OsString::from("de_DE:de"));
        assert_eq!(env.language, Some(OsString::from("de_DE:de")));
    }

    #[test]
    fn a_chosen_language_goes_ahead_of_the_desktop() {
        let env = start(None, Some("de_DE:de"), "ru");
        assert_eq!(env.desktop, OsString::from("de_DE:de"));
        assert_eq!(env.language, Some(OsString::from("ru")));
    }

    /// A restart from the app inherits the LANGUAGE the old copy set. Back
    /// on Follow System, the new copy speaks the desktop's language again,
    /// not the one the person just left.
    #[test]
    fn following_the_system_after_a_restart_drops_the_old_choice() {
        let env = start(Some("de_DE:de"), Some("ru"), "");
        assert_eq!(env.language, Some(OsString::from("de_DE:de")));
        assert_eq!(env.desktop, OsString::from("de_DE:de"));
    }

    #[test]
    fn a_desktop_without_language_gets_none_back() {
        let env = start(Some(""), Some("ru"), "");
        assert_eq!(env.language, None);
        assert_eq!(env.desktop, OsString::new());
    }

    #[test]
    fn a_desktop_without_language_stays_without_it() {
        let env = start(None, None, "");
        assert_eq!(env.language, None);
        assert_eq!(env.desktop, OsString::new());
    }

    #[test]
    fn a_new_choice_after_a_restart_still_wins() {
        let env = start(Some(""), Some("ru"), "el_GR");
        assert_eq!(env.language, Some(OsString::from("el_GR")));
        assert_eq!(env.desktop, OsString::new());
    }

    /// The source strings are American English, and British English is a
    /// catalogue beside them, so the list says which English each is.
    #[test]
    fn the_source_language_says_it_is_american_english() {
        let first = &choices()[0];
        assert_eq!(
            (first.code.as_str(), first.name.as_str()),
            ("en", "English (United States)")
        );
    }

    /// A prefix with a `share/locale` holding other programs' words, which
    /// is what a loader in a library prefix makes the app's own place look
    /// like, offers the app nothing, so its search falls through to the
    /// system's catalogues rather than stopping on words it cannot read.
    #[test]
    fn a_prefix_without_our_words_offers_nothing() {
        let prefix = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(prefix.path().join("share/locale/de/LC_MESSAGES")).unwrap();
        std::fs::write(
            prefix.path().join("share/locale/de/LC_MESSAGES/libc.mo"),
            b"",
        )
        .unwrap();

        assert_eq!(
            catalogues(prefix.path().to_path_buf(), has_ours).next(),
            None
        );
    }

    /// The installed tree keeps its catalogues under `share/locale`.
    #[test]
    fn an_installed_prefix_is_found_by_its_catalogues() {
        let prefix = tempfile::tempdir().unwrap();
        let catalogues_here = prefix.path().join("share/locale");
        std::fs::create_dir_all(catalogues_here.join("ru/LC_MESSAGES")).unwrap();
        std::fs::write(
            catalogues_here
                .join("ru/LC_MESSAGES")
                .join(DOMAIN)
                .with_extension("mo"),
            b"",
        )
        .unwrap();

        assert_eq!(
            catalogues(prefix.path().to_path_buf(), has_ours).collect::<Vec<_>>(),
            vec![catalogues_here]
        );
    }

    /// A copy run from the build tree reads `target/locale`, which
    /// `scripts/update-po.sh` fills, and finds it even though `target` has
    /// no `share/locale` at all.
    #[test]
    fn a_build_tree_is_found_under_locale() {
        let target = tempfile::tempdir().unwrap();
        let catalogues_here = target.path().join("locale");
        std::fs::create_dir_all(catalogues_here.join("ru/LC_MESSAGES")).unwrap();
        std::fs::write(
            catalogues_here
                .join("ru/LC_MESSAGES")
                .join(DOMAIN)
                .with_extension("mo"),
            b"",
        )
        .unwrap();

        assert_eq!(
            catalogues(target.path().to_path_buf(), has_ours).collect::<Vec<_>>(),
            vec![catalogues_here]
        );
    }

    /// Nothing beside the program at all, as a bare `cargo run` has, is not
    /// a reason to find no catalogue.
    #[test]
    fn an_empty_prefix_offers_nothing() {
        let prefix = tempfile::tempdir().unwrap();

        assert_eq!(
            catalogues(prefix.path().to_path_buf(), has_ours).next(),
            None
        );
    }

    /// The system's catalogues come from GLib, one under every data folder
    /// the desktop names, so a copy under `/usr/local` or in a Flatpak is
    /// looked for where that desktop keeps it and no path is written down
    /// here.
    #[test]
    fn the_system_catalogues_follow_the_desktop() {
        let expected: Vec<_> = gtk::glib::system_data_dirs()
            .into_iter()
            .map(|share| share.join("locale"))
            .collect();

        assert_eq!(system_catalogues().collect::<Vec<_>>(), expected);
        assert!(
            expected.contains(&PathBuf::from("/usr/share/locale")),
            "the usual prefix is still among them: {expected:?}"
        );
    }
}
