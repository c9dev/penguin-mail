//! The words Swift shows, looked up in the catalogue the app binds.
//!
//! gettext's binding belongs to the whole process, so these tests have a
//! binary of their own: binding Portuguese here changes no other test's
//! words.

use mailrs_ffi::{Pair, fill, tr, tr_plural};

#[test]
fn tr_returns_the_portuguese_text_when_bound() {
    let Some(dir) = catalogues() else {
        eprintln!(
            "skipped: no compiled pt_PT catalogue in target/locale and no msgfmt to build one"
        );
        return;
    };
    // One binary, one test that binds: nothing else here reads the
    // environment while it changes.
    if !has_a_locale() && !borrow_a_locale() {
        eprintln!("skipped: glibc ignores LANGUAGE in the C locale, and there is no other here");
        return;
    }
    unsafe { std::env::set_var("PENGUIN_MAIL_LOCALE_DIR", &dir) };
    mailrs_client::language::bind("pt_PT");
    assert_eq!(tr("Contacts".into()), "Contactos");
    assert_eq!(tr("Preferences".into()), "Preferências");
    assert_eq!(
        tr_plural(
            "{count} unread message".into(),
            "{count} unread messages".into(),
            2
        ),
        "{count} mensagens por ler"
    );
    assert_eq!(
        tr("A sentence no catalogue holds".into()),
        "A sentence no catalogue holds",
        "an unknown msgid comes back as it went in"
    );
}

#[test]
fn fill_names_placeholders() {
    let pairs = vec![
        Pair {
            name: "count".into(),
            value: "3".into(),
        },
        Pair {
            name: "account".into(),
            value: "ana@example.com".into(),
        },
    ];
    assert_eq!(
        fill("{account}, {count} unread messages".into(), pairs.clone()),
        "ana@example.com, 3 unread messages"
    );
    assert_eq!(
        fill("{count} of {total}".into(), pairs),
        "3 of {total}",
        "a name with no value stays, so a mistyped one shows"
    );
}

/// Whether the environment names a locale other than C. gettext follows
/// `LANGUAGE` only then, and a bare container names none.
fn has_a_locale() -> bool {
    let named = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .find_map(|name| std::env::var(name).ok().filter(|value| !value.is_empty()));
    named.is_some_and(|name| name != "POSIX" && name != "C" && !name.starts_with("C."))
}

/// Gives this process a locale gettext takes `LANGUAGE` under, for a bare
/// container as CI runs in: glibc's own C.UTF-8 files under an English
/// name, since glibc goes by the name.
fn borrow_a_locale() -> bool {
    let files = std::path::Path::new("/usr/lib/locale/C.utf8");
    let dir = std::env::temp_dir().join(format!("penguin-mail-locale-{}", std::process::id()));
    if !files.is_dir() || std::fs::create_dir_all(&dir).is_err() {
        return false;
    }
    #[cfg(unix)]
    if std::os::unix::fs::symlink(files, dir.join("en_US.UTF-8")).is_err() {
        return false;
    }
    unsafe {
        std::env::set_var("LOCPATH", &dir);
        std::env::set_var("LC_ALL", "en_US.UTF-8");
    }
    true
}

/// The folder holding `pt_PT/LC_MESSAGES/penguin-mail.mo`: the one
/// `scripts/update-po.sh` fills, or one built here from `po/pt_PT.po`.
fn catalogues() -> Option<std::path::PathBuf> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let built = root.join("target/locale");
    if built.join("pt_PT/LC_MESSAGES/penguin-mail.mo").is_file() {
        return Some(built);
    }
    let dir = std::env::temp_dir().join(format!("penguin-mail-words-{}", std::process::id()));
    let messages = dir.join("pt_PT/LC_MESSAGES");
    std::fs::create_dir_all(&messages).ok()?;
    let compiled = std::process::Command::new("msgfmt")
        .arg("-o")
        .arg(messages.join("penguin-mail.mo"))
        .arg(root.join("po/pt_PT.po"))
        .status()
        .ok()?;
    compiled.success().then_some(dir)
}
