//! The fixtures are cut from profiles Thunderbird wrote while holding made
//! up mail.

use std::io::{self, BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use super::mbox::{Entry, Reader};
use super::status::{Marks, date, marks, strip};
use super::*;

const INBOX: &[u8] = include_bytes!("fixtures/inbox.mbox");
const TRAVEL: &[u8] = include_bytes!("fixtures/travel.mbox");
const P1: &[u8] = include_bytes!("fixtures/p1.eml");
const P7: &[u8] = include_bytes!("fixtures/p7.eml");
const PREFS: &str = include_str!("fixtures/prefs.js");
const CACHE: &str = include_str!("fixtures/folderCache.json");

fn entries_within(bytes: &[u8], most: usize) -> Vec<Entry> {
    // A small buffer, so lines straddle it.
    let mut reader = Reader::with_ceiling(BufReader::with_capacity(7, bytes), most);
    std::iter::from_fn(|| reader.next().unwrap()).collect()
}

fn entries(bytes: &[u8]) -> Vec<Entry> {
    entries_within(bytes, 1 << 26)
}

fn message_of(bytes: &[u8]) -> Entry {
    Entry::Message(bytes.to_vec())
}

fn write(root: &Path, name: &str, bytes: impl AsRef<[u8]>) -> PathBuf {
    let path = root.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, bytes).unwrap();
    path
}

fn dirs(root: &Path, names: &[&str]) {
    for name in names {
        std::fs::create_dir_all(root.join(name)).unwrap();
    }
}

fn paths(source: &Source) -> Vec<(String, u64)> {
    source
        .folders
        .iter()
        .map(|f| (f.path.join(" > "), f.count))
        .collect()
}

fn folder(source: &Source, path: &str) -> usize {
    source
        .folders
        .iter()
        .position(|f| f.path.join(" > ") == path)
        .unwrap_or_else(|| panic!("no folder {path}: {:?}", paths(source)))
}

fn read(source: &Source, path: &str) -> Vec<Message> {
    source
        .messages(&[folder(source, path)])
        .map(Result::unwrap)
        .collect()
}

#[test]
fn mbox_reads_back_what_export_writes() {
    let sent: [&[u8]; 3] = [
        b"From: a@example.org\nSubject: one\n\nFrom here\n>From there\n>>From x\n\nA: b\nC: d\n",
        b"Received: by mx.example.org\n\tfor <b@example.net>\nSubject: two\n\n\nFrom a blank line\nA: b\nC: d\n\n",
        b"From: c@example.org\r\nSubject: three\r\n\r\nFrom me\r\nTo: you\r\n",
    ];
    let mut file = Vec::new();
    for raw in sent {
        mailrs_sync::export::append(&mut file, raw);
    }
    assert_eq!(entries(&file), sent.map(message_of));
}

#[test]
fn mbox_cannot_give_back_a_missing_final_newline() {
    let mut file = Vec::new();
    mailrs_sync::export::append(&mut file, b"A: b\nC: d\n\nend");
    assert_eq!(entries(&file), [message_of(b"A: b\nC: d\n\nend\n")]);
}

#[test]
fn mbox_splits_only_before_two_header_lines_after_a_blank_one() {
    let body = b"From x\nA: b\nC: d\n\ntext\nFrom x\nA: b\nC: d\n\nFrom x\nA: b\n\nFrom x\nnot: a\nheader here\n\nFrom \n";
    assert_eq!(entries(body), [message_of(&body[7..])]);
}

#[test]
fn mbox_takes_thunderbirds_mixed_line_ends() {
    let found = entries(INBOX);
    assert_eq!(found.len(), 8);
    let Entry::Message(p1) = &found[1] else {
        panic!("{:?}", found[1])
    };
    let mut p1 = p1.clone();
    strip(&mut p1);
    let mut original = P1.to_vec();
    strip(&mut original);
    assert_eq!(p1, original);
    let Entry::Message(p7) = &found[7] else {
        panic!("{:?}", found[7])
    };
    let mut p7 = p7.clone();
    strip(&mut p7);
    let mut original = P7.to_vec();
    strip(&mut original);
    assert_eq!(p7, original);
}

#[test]
fn mbox_passes_over_a_message_over_the_ceiling_and_goes_on() {
    let file = [
        b"From x\nA: b\n\n".as_slice(),
        &vec![b'y'; 500_000],
        b"\n\nFrom x\nA: b\nC: d\n\nok\n",
    ]
    .concat();
    assert_eq!(
        entries_within(&file, 100),
        [Entry::TooLarge, message_of(b"A: b\nC: d\n\nok\n")]
    );
    assert_eq!(
        entries_within(b"From x\nA: b\n\n", 5),
        [message_of(b"A: b\n")]
    );
}

#[test]
fn mbox_names_what_comes_before_the_first_message() {
    assert_eq!(
        entries(b"junk\n\nFrom x\nA: b\nC: d\n"),
        [Entry::NotMail, message_of(b"A: b\nC: d\n")]
    );
    assert_eq!(entries(b""), []);
    assert_eq!(entries(b"\n\n"), []);
    assert_eq!(entries(b"From x\n"), [Entry::NotMail]);
}

#[test]
fn mbox_ends_after_an_error() {
    struct Broken;
    impl Read for Broken {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::ErrorKind::BrokenPipe.into())
        }
    }
    let mut reader = Reader::new(BufReader::new(Broken));
    assert!(reader.next().is_err());
    assert!(reader.next().unwrap().is_none());
}

#[test]
fn status_comes_from_thunderbird_then_maildir_then_status_headers() {
    let none = Marks::default();
    let read = Marks { read: true, ..none };
    let mozilla = |hex: &str| marks(format!("X-Mozilla-Status: {hex}\n\n").as_bytes(), None);
    assert_eq!(mozilla("0000"), none);
    assert_eq!(mozilla("0001"), read);
    assert_eq!(
        mozilla("1007"),
        Marks {
            replied: true,
            starred: true,
            ..read
        }
    );
    assert!(mozilla("0009").deleted);
    let maildir = |name: &str, new| marks(b"A: b\n\n", Some((name, new)));
    assert_eq!(maildir("1.x:2,", false), none);
    assert_eq!(
        maildir("1.x:2,FRS", false),
        Marks {
            replied: true,
            starred: true,
            ..read
        }
    );
    assert!(maildir("1.x;2,ST", false).deleted);
    assert_eq!(maildir("1.x", true), none);
    assert_eq!(maildir("1.eml", false), read);
    assert_eq!(marks(b"A: b\n\n", None), read);
    assert_eq!(marks(b"Status: O\n\n", None), none);
    assert_eq!(
        marks(b"status: RO\r\nX-Status: AF\r\n\r\n", None),
        Marks {
            replied: true,
            starred: true,
            ..read
        }
    );
    assert!(marks(b"X-Status: D\n\n", None).deleted);
    // A body line says nothing about the message.
    assert_eq!(marks(b"A: b\n\nX-Mozilla-Status: 0008\n", None), read);
}

#[test]
fn strip_takes_only_the_mail_programs_headers() {
    let mut raw = b"X-Mozilla-Status: 0001\r\nX-Mozilla-Keys: a\r\n  more\r\nSubject: s\r\n folded\r\nx-uidl: u\nX-Account-Key: a\nStatus: R\n\nX-UIDL: body\n".to_vec();
    strip(&mut raw);
    assert_eq!(raw, b"Subject: s\r\n folded\r\n\nX-UIDL: body\n");
}

#[test]
fn date_is_the_top_received_then_date() {
    let both = b"Received: by a;\n Tue, 1 Dec 2020 10:00:00 +0000 (UTC)\nReceived: by b; Mon, 30 Nov 2020 10:00:00 +0000\nDate: Sun, 29 Nov 2020 10:00:00 +0000\n\n";
    assert_eq!(date(both), Some(1_606_816_800_000));
    assert_eq!(
        date(b"Received: nonsense\nDate: Tue, 1 Dec 2020 10:00:00 +0000\n\n"),
        Some(1_606_816_800_000)
    );
    assert_eq!(date(b"A: b\n\n"), None);
}

/// The profile `sandboxhome` held, under a made up home folder.
fn profile(home: &Path) -> PathBuf {
    let root = home.join(".thunderbird");
    write(&root, "profiles.ini", include_str!("fixtures/profiles.ini"));
    write(&root, "installs.ini", include_str!("fixtures/installs.ini"));
    // The empty profile that `Default=1` names.
    write(&root, "f6t0vm8w.default/times.json", "{}");
    let dir = root.join("ltn0jkvk.default-esr");
    write(&dir, "prefs.js", PREFS);
    write(&dir, "folderCache.json", CACHE);
    let local = dir.join("Mail/Local Folders");
    write(&local, "Travel", TRAVEL);
    write(&local, "Travel.msf", "index");
    write(&local, "Travel.sbd/Paris", "");
    write(&local, "Trash", "");
    write(&local, "Unsent Messages", "");
    write(&local, "ac11b08ad", "");
    write(&local, "x.sbd", "");
    write(&local, "msgFilterRules.dat", "version");
    write(
        &local,
        "Very long folder name that goes on and on past 3ff3113c",
        "",
    );
    let pop = dir.join("Mail/pop.example.net");
    dirs(&pop, &["Inbox/cur", "Inbox/tmp", "x.sbd/cur", "x.sbd/tmp"]);
    write(&pop, "Inbox/cur/1.host.eml", P1);
    write(&pop, "Inbox/cur/7.host.eml", P7);
    write(&pop, "Travel.sbd/Paris/cur/1.host.eml", P1);
    dirs(&pop, &["Travel.sbd/Paris/tmp"]);
    write(&dir, "ImapMail/imap.example.net/INBOX", INBOX);
    dir
}

#[test]
fn thunderbird_offers_the_profile_the_installation_starts() {
    let home = tempfile::tempdir().unwrap();
    let dir = profile(home.path());
    assert_eq!(
        thunderbird::profiles(home.path()),
        [thunderbird::Profile {
            dir,
            name: "default-esr".into()
        }]
    );
    let empty = tempfile::tempdir().unwrap();
    assert!(thunderbird::profiles(empty.path()).is_empty());
}

#[test]
fn thunderbird_brings_local_and_pop_folders_and_names_imap_accounts() {
    let home = tempfile::tempdir().unwrap();
    profile(home.path());
    let source = files::scan(&home.path().join(".thunderbird")).unwrap();
    let long = "Very long folder name that goes on and on past fifty five characters for sure";
    let mut found = paths(&source);
    found.sort();
    let mut expected: Vec<(String, u64)> = [
        ("Local Folders > Travel", 6),
        ("Local Folders > Travel > Paris", 0),
        ("Local Folders > Trash", 0),
        ("Local Folders > Unsent Messages", 0),
        ("Local Folders > a\u{2215}b: c?", 0),
        ("Local Folders > x.sbd", 0),
        ("pop.example.net > Inbox", 2),
        ("pop.example.net > Travel > Paris", 1),
        ("pop.example.net > x.sbd", 0),
    ]
    .map(|(path, count)| (path.to_string(), count))
    .to_vec();
    expected.push((format!("Local Folders > {long}"), 0));
    expected.sort();
    assert_eq!(found, expected);
    assert_eq!(
        source.servers,
        [ServerAccount {
            address: "eve@imap.example.net".into()
        }]
    );
    assert_eq!(source.skipped, []);
    let special = |path| source.folders[folder(&source, path)].special;
    assert_eq!(special("Local Folders > Trash"), Some(Special::Trash));
    assert_eq!(special("pop.example.net > Inbox"), Some(Special::Inbox));
    assert_eq!(special("Local Folders > Travel"), None);

    // The same mail from the mbox and the maildir store is the same bytes.
    let maildir = read(&source, "pop.example.net > Inbox");
    let Entry::Message(mut from_mbox) = entries(INBOX).swap_remove(1) else {
        panic!("p1")
    };
    strip(&mut from_mbox);
    assert!(maildir.iter().any(|m| m.raw == from_mbox));
    assert!(maildir.iter().all(|m| m.date.is_some()));
}

#[test]
fn thunderbird_stays_inside_the_profile() {
    let home = tempfile::tempdir().unwrap();
    write(home.path(), "outside/Secret", TRAVEL);
    let dir = home.path().join("profile");
    let prefs = r#"
user_pref("mail.accountmanager.accounts", "a,a,b");
user_pref("mail.account.a.server", "s");
user_pref("mail.account.b.server", "t");
user_pref("mail.server.s.type", "none");
user_pref("mail.server.s.name", "..");
user_pref("mail.server.s.directory-rel", "[ProfD]../outside");
user_pref("mail.server.t.type", "pop3");
user_pref("mail.server.t.name", "P\u00f3p \ud83d\udc27");
user_pref("mail.server.t.directory-rel", "[ProfD]Mail");
"#;
    write(&dir, "prefs.js", prefs);
    write(&dir, "Mail/Inbox", "");
    let source = thunderbird::read(&dir).unwrap();
    assert_eq!(paths(&source), [("Póp 🐧 > Inbox".to_string(), 0)]);
    assert_eq!(
        source.skipped,
        [Skipped {
            path: vec!["_".into()],
            why: Why::Outside
        }]
    );
}

#[cfg(target_os = "linux")]
#[test]
fn thunderbird_is_open_while_the_lock_is_held() {
    use std::os::fd::AsRawFd;
    let dir = tempfile::tempdir().unwrap();
    assert!(!thunderbird::is_open(dir.path()));
    let path = write(dir.path(), ".parentlock", "");
    assert!(!thunderbird::is_open(dir.path()));
    let held = std::fs::OpenOptions::new().write(true).open(path).unwrap();
    // An open file description lock conflicts with the process lock that
    // `is_open` asks about, even from one process.
    // SAFETY: as in `is_open`.
    let taken = unsafe {
        let mut lock: libc::flock = std::mem::zeroed();
        lock.l_type = libc::F_WRLCK as _;
        lock.l_whence = libc::SEEK_SET as _;
        libc::fcntl(held.as_raw_fd(), libc::F_OFD_SETLK, &lock)
    };
    assert_eq!(taken, 0);
    assert!(thunderbird::is_open(dir.path()));
    drop(held);
    assert!(!thunderbird::is_open(dir.path()));
}

#[test]
fn files_reads_a_folder_of_every_kind() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path().join("Old mail");
    write(&root, "Sent.mbox", TRAVEL);
    write(&root, "note.txt", "hello there");
    write(&root, "one.eml", P1);
    write(
        &root,
        "two.EML",
        [b"From x@y Tue\n".as_slice(), P7].concat(),
    );
    write(&root, "bad.eml", "no headers");
    write(&root, "._one.eml", "resource fork");
    write(&root, "Apple.mbox/mbox", TRAVEL);
    write(&root, "Apple.mbox/Inner.mbox/mbox", TRAVEL);
    // Windows allows no colon in a file name, so mail apps write `;` there.
    let mark = if cfg!(windows) { ';' } else { ':' };
    write(&root, &format!("Maildir/cur/1{mark}2,S"), P1);
    write(&root, "Maildir/new/2", P7);
    write(&root, &format!("Maildir/cur/3{mark}2,T"), P7);
    write(&root, "Maildir/tmp/4", P7);
    write(&root, &format!("Maildir/.Work.2020/cur/5{mark}2,F"), P1);
    write(&root, "Maildir/.Work.2020/maildirfolder", "");
    dirs(&root, &["Maildir/.Work.2020/new"]);
    write(&root, ".hidden/x", TRAVEL);
    let source = files::scan(&root).unwrap();
    assert_eq!(
        paths(&source),
        [
            ("Old mail", 3),
            ("Old mail > Sent", 6),
            ("Old mail > Apple", 6),
            ("Old mail > Apple > Inner", 6),
            ("Old mail > Maildir", 2),
            ("Old mail > Maildir > Work > 2020", 1),
        ]
        .map(|(p, c)| (p.to_string(), c))
    );
    assert_eq!(source.folders[1].special, Some(Special::Sent));
    let emls: Vec<_> = source.messages(&[0]).collect();
    assert!(emls.contains(&Err(Unreadable {
        folder: 0,
        why: Why::NotMail
    })));
    assert_eq!(emls.iter().filter(|m| m.is_ok()).count(), 2);
    let flags: Vec<_> = read(&source, "Old mail > Maildir")
        .iter()
        .map(|m| m.read)
        .collect();
    assert_eq!(flags, [true, false]);
}

#[test]
fn files_reads_one_picked_file() {
    let root = tempfile::tempdir().unwrap();
    for (name, bytes, count) in [("a.eml", P1, 1), ("Archive", TRAVEL, 6), ("saved", P1, 1)] {
        let source = files::scan(&write(root.path(), name, bytes)).unwrap();
        assert_eq!(source.folders[0].count, count, "{name}");
    }
    let source = files::scan(&write(root.path(), "photo", [0u8, 1, 2])).unwrap();
    assert!(source.folders.is_empty());
    assert_eq!(source.skipped[0].why, Why::NotMail);
    let big = write(root.path(), "big.eml", "A: b\n");
    std::fs::File::options()
        .write(true)
        .open(&big)
        .unwrap()
        .set_len(crate::mail_file::MOST_BYTES + 1)
        .unwrap();
    let source = files::scan(&big).unwrap();
    assert_eq!(
        source.messages(&[0]).next(),
        Some(Err(Unreadable {
            folder: 0,
            why: Why::TooLarge
        }))
    );
}

#[cfg(unix)]
#[test]
fn files_follows_no_link_and_opens_no_pipe() {
    use std::os::unix::fs::symlink;
    let home = tempfile::tempdir().unwrap();
    write(home.path(), "secret/Inbox", TRAVEL);
    let root = home.path().join("picked");
    dirs(&root, &["sub"]);
    symlink(home.path().join("secret"), root.join("folder")).unwrap();
    symlink(home.path().join("secret/Inbox"), root.join("sub/file.eml")).unwrap();
    let pipe = std::ffi::CString::new(root.join("pipe").to_str().unwrap()).unwrap();
    // SAFETY: a NUL terminated path that lives through the call.
    assert_eq!(unsafe { libc::mkfifo(pipe.as_ptr(), 0o600) }, 0);
    let source = files::scan(&root).unwrap();
    assert!(source.folders.is_empty(), "{:?}", paths(&source));
    let mut links: Vec<_> = source.skipped.iter().map(|s| s.path.join("/")).collect();
    links.sort();
    assert_eq!(links, ["picked/folder", "picked/sub/file"]);
    assert!(files::scan(&root.join("pipe")).is_err());
}

#[test]
fn files_stops_at_the_depth_ceiling() {
    let root = tempfile::tempdir().unwrap();
    let deep = "d/".repeat(MOST_DEPTH + 3);
    write(root.path(), &format!("{deep}Inbox"), TRAVEL);
    let source = files::scan(root.path()).unwrap();
    assert!(source.folders.is_empty());
    assert_eq!(source.skipped[0].why, Why::TooDeep);
}

#[test]
fn a_folder_name_never_climbs() {
    assert_eq!(folder_name(".."), "_");
    assert_eq!(folder_name(" . "), "_");
    assert_eq!(folder_name("../x\\y\n"), "..\u{2215}x\u{29f5}y");
}

#[test]
fn a_file_that_grows_while_read_is_named() {
    let root = tempfile::tempdir().unwrap();
    let path = write(root.path(), "Inbox", TRAVEL);
    let source = files::scan(&path).unwrap();
    let mut messages = source.messages(&[0]);
    messages.next().unwrap().unwrap();
    assert!(messages.changed().is_empty());
    let mut grown = std::fs::File::options().append(true).open(&path).unwrap();
    io::Write::write_all(&mut grown, b"more\n").unwrap();
    messages.by_ref().for_each(drop);
    assert_eq!(messages.changed().iter().collect::<Vec<_>>(), [&0]);
}

#[test]
fn hostile_bytes_end_without_a_panic() {
    const PARTS: [&[u8]; 9] = [
        b"From ",
        b">",
        b"\n",
        b"\r\n",
        b"A:",
        b" x",
        b"\t",
        b"\0\xff",
        b"X-Mozilla-Status: ",
    ];
    let started = Instant::now();
    let mut seed = 0x2545_f491_4f6c_dd1d_u64;
    let mut random = move |below: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % below as u64) as usize
    };
    for _ in 0..4000 {
        let bytes: Vec<u8> = (0..random(200))
            .flat_map(|_| PARTS[random(PARTS.len())])
            .copied()
            .collect();
        let mut total = 0;
        for entry in entries_within(&bytes, 64) {
            if let Entry::Message(mut raw) = entry {
                assert!(raw.len() <= 64);
                total += raw.len();
                marks(&raw, None);
                date(&raw);
                strip(&mut raw);
            }
        }
        assert!(total <= bytes.len());
        if started.elapsed().as_secs() >= 4 {
            break;
        }
    }
}

#[test]
fn time_grows_with_the_size_of_a_file_and_no_faster() {
    let time = |bytes: &[u8]| {
        let started = Instant::now();
        entries(bytes);
        started.elapsed().as_secs_f64()
    };
    for unit in [
        "From x\n",
        "\nFrom x\n",
        "From x\nA: b\nC: d\n\n",
        "\nFrom x\nA: b\n",
        " ",
        ">",
    ] {
        let small = unit.repeat(2_000_000 / unit.len());
        let large = unit.repeat(10_000_000 / unit.len());
        let (small, large) = (time(small.as_bytes()), time(large.as_bytes()));
        // Five times the bytes: quadratic time would be 25 times as long.
        assert!(large < small * 12.0 + 0.2, "{unit:?}: {small} {large}");
    }
}

// ---- What the dialog decides and the copying itself ----

/// A folder of mbox files: `Old/Family` (two), `Old/Trash` (one).
fn picked() -> (tempfile::TempDir, Source) {
    let dir = tempfile::tempdir().unwrap();
    let mbox = |count: usize| {
        (0..count)
            .map(|n| format!("From - x\nSubject: {n}\nMessage-ID: <{n}@x>\n\nbody {n}\n\n"))
            .collect::<String>()
    };
    write(dir.path(), "Old/Family", mbox(2));
    write(dir.path(), "Old/Trash", mbox(1));
    let source = files::scan(dir.path()).unwrap();
    (dir, source)
}

#[test]
fn trash_starts_unticked_and_its_parent_says_some() {
    let (_dir, source) = picked();
    let mut choice = choice::Choice::new(&source);
    let row = |choice: &choice::Choice, name: &str| {
        choice.rows().iter().position(|r| r.name == name).unwrap()
    };
    let (old, trash) = (row(&choice, "Old"), row(&choice, "Trash"));
    assert_eq!(choice.rows()[old].count, 3);
    assert_eq!(choice.tick(old), choice::Tick::Mixed);
    assert_eq!(choice.tick(trash), choice::Tick::Off);
    assert_eq!(choice.total(), 2);
    choice.set(old, true);
    assert_eq!((choice.total(), choice.tick(trash)), (3, choice::Tick::On));
    choice.set(old, false);
    assert!(choice.chosen().is_empty());
}

#[test]
fn counts_group_their_thousands_and_the_button_says_how_many() {
    assert_eq!(choice::grouped(999), "999");
    assert_eq!(choice::grouped(1_234_567), "1,234,567");
    assert_eq!(choice::import_button(1), "Import 1 Message");
    assert_eq!(choice::import_button(8412), "Import 8,412 Messages");
}

#[test]
fn an_empty_folder_holds_nothing() {
    let dir = tempfile::tempdir().unwrap();
    assert!(matches!(
        choice::look(dir.path()).unwrap(),
        choice::Found::Nothing { .. }
    ));
}

fn kept(batch: &[mailrs_sync::Imported]) -> Vec<mailrs_sync::KeptImport> {
    batch.iter().map(|_| mailrs_sync::KeptImport::New).collect()
}

#[tokio::test]
async fn a_job_copies_the_chosen_folders_and_counts_them() {
    let (dir, mut source) = picked();
    let top = source.folders[0].path[0].clone();
    source.local_root = Some(top);
    source.skipped.push(Skipped {
        path: vec!["Old".into(), "Elsewhere".into()],
        why: Why::Link,
    });
    let chosen = choice::Choice::new(&source).chosen();
    let job = job::Job::new(std::sync::Arc::new(source), chosen, dir.path().into());
    let mut folders = Vec::new();
    job::run(std::sync::Arc::clone(&job), |batch| {
        folders.extend(batch.iter().map(|m| m.folder.clone()));
        std::future::ready(Ok(kept(&batch)))
    })
    .await;
    let at = job.progress();
    assert_eq!(at.end, Some(job::End::Done));
    // The root that holds no account's mail is not a folder of the place.
    assert_eq!(
        folders,
        vec![vec!["Old".to_string(), "Family".to_string()]; 2]
    );
    assert_eq!((at.new, at.total, at.done(), at.unreadable), (2, 2, 2, 1));
}

#[tokio::test]
async fn a_job_says_when_the_disk_filled() {
    let (dir, source) = picked();
    let job = job::Job::new(std::sync::Arc::new(source), vec![0], dir.path().into());
    job::run(std::sync::Arc::clone(&job), |_| {
        let full = rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_FULL);
        let store = mailrs_store::StoreError::from(rusqlite::Error::SqliteFailure(full, None));
        std::future::ready(Err(mailrs_sync::SyncError::from(store).into()))
    })
    .await;
    assert_eq!(job.progress().end, Some(job::End::Full));
}

#[tokio::test]
async fn a_stopped_job_keeps_what_is_in_and_a_second_one_finishes() {
    let (dir, source) = picked();
    let job = job::Job::new(std::sync::Arc::new(source), vec![0, 1], dir.path().into());
    let stopper = std::sync::Arc::clone(&job);
    job::run(std::sync::Arc::clone(&job), |batch| {
        stopper.stop();
        std::future::ready(Ok(kept(&batch)))
    })
    .await;
    assert_eq!(job.progress().end, Some(job::End::Stopped));
    let again = job.again();
    assert!(!again.is_stopping());
    job::run(std::sync::Arc::clone(&again), |batch| {
        std::future::ready(Ok(kept(&batch)))
    })
    .await;
    assert_eq!(again.progress().end, Some(job::End::Done));
}

// ---- What a review found ----

#[test]
fn mbox_reads_a_file_with_lone_cr_line_ends() {
    let one = |n: usize| format!("From - x\rSubject: {n}\rMessage-ID: <{n}@x>\r\rbody {n}\r\r");
    for count in [3, 20_000] {
        let text: String = (0..count).map(one).collect();
        let mut reader = Reader::new(text.as_bytes());
        let found: Vec<Entry> = std::iter::from_fn(|| reader.next().unwrap()).collect();
        assert_eq!(found.len(), count);
        assert_eq!(
            found[1],
            message_of(b"Subject: 1\nMessage-ID: <1@x>\n\nbody 1\n")
        );
    }
    // A lone CR inside a file with LF line ends stays as it is.
    assert_eq!(
        entries(b"From - x\nA: b\n\none\rtwo\n"),
        [message_of(b"A: b\n\none\rtwo\n")]
    );
}

#[test]
fn a_very_long_line_never_costs_the_message_before_it() {
    let good = "From - x\nFrom: a@b.c\nSubject: good\n\ngood\n\n";
    let after = "From - x\nFrom: a@b.c\nSubject: after\n\nafter\n\n";
    let long = "x".repeat(2 << 20);
    for big in [
        format!("From - x\nX-Long: {long}\nSubject: s\n\nbody\n\n"),
        format!("From - x\nFrom: a@b.c\nX-Long: {long}\n\nbody\n\n"),
        format!("From {long}\nFrom: a@b.c\nSubject: s\n\nbody\n\n"),
    ] {
        let found = entries_within(format!("{good}{big}{after}").as_bytes(), 1 << 20);
        assert_eq!(found.len(), 3, "{}", &big[..20]);
        assert_eq!(
            found[0],
            message_of(b"From: a@b.c\nSubject: good\n\ngood\n")
        );
        assert_eq!(
            found[2],
            message_of(b"From: a@b.c\nSubject: after\n\nafter\n")
        );
    }
}

#[test]
fn only_an_mbox_says_a_message_was_deleted() {
    for header in ["X-Status: D", "X-Mozilla-Status: 0008"] {
        let root = tempfile::tempdir().unwrap();
        let message = format!("{header}\nFrom: a@b.c\nSubject: s\n\nb\n");
        write(root.path(), "own/one.eml", &message);
        write(root.path(), "own/Maildir/cur/1:2,S", &message);
        dirs(root.path(), &["own/Maildir/new"]);
        let source = files::scan(&root.path().join("own")).unwrap();
        assert_eq!(
            paths(&source),
            [("own", 1), ("own > Maildir", 1)].map(|(p, c)| (p.to_string(), c)),
            "{header}"
        );

        let gone = format!("From - x\n{message}\n");
        let kept = "From - x\nFrom: a@b.c\nSubject: k\n\nb\n\n";
        write(root.path(), "boxes/Mixed", format!("{gone}{kept}{gone}"));
        write(root.path(), "boxes/Emptied", &gone);
        let source = Arc::new(files::scan(&root.path().join("boxes")).unwrap());
        let all: Vec<usize> = (0..source.folders.len()).collect();
        let chosen = all
            .into_iter()
            .filter(|f| source.folders[*f].count > 0)
            .collect();
        let job = job::Job::new(Arc::clone(&source), chosen, root.path().to_path_buf());
        assert_eq!(job.progress().deleted, 3, "{header}");
    }
}

#[test]
fn files_takes_mail_under_any_name_and_names_what_it_cannot_read() {
    let root = tempfile::tempdir().unwrap();
    let mail = "From: a@b.c\nSubject: s\n\nb\n";
    write(root.path(), "picked/mh/1", mail);
    write(root.path(), "picked/mh/2", mail);
    write(
        root.path(),
        "picked/blank",
        format!("\n\r\nFrom - x\n{mail}\n"),
    );
    write(root.path(), "picked/old.pst", [0x21u8, 0x42, 0x44, 0x4e]);
    write(root.path(), "picked/1.emlx", format!("120\n{mail}"));
    write(root.path(), "picked/broken.mbox", "not mail at all");
    write(root.path(), "picked/empty.mbox", "");
    write(root.path(), "picked/notes.txt", "dear diary\n");
    write(root.path(), "picked/config.yml", "name: x\nversion: 1\n");
    write(root.path(), "picked/front", "from: here\nto: there\n");
    write(root.path(), "picked/3", "7\n");
    let source = files::scan(&root.path().join("picked")).unwrap();
    assert_eq!(
        paths(&source),
        [("picked > blank", 1), ("picked > mh", 2)].map(|(p, c)| (p.to_string(), c))
    );
    let mut unread: Vec<_> = source.skipped.iter().map(|s| s.path.join("/")).collect();
    unread.sort();
    assert_eq!(unread, ["picked/1.emlx", "picked/broken", "picked/old.pst"]);
    let alone = files::scan(&root.path().join("picked/blank")).unwrap();
    assert_eq!(alone.folders[0].count, 1);
}

#[cfg(unix)]
#[test]
fn a_link_that_is_plainly_not_mail_goes_unmentioned() {
    use std::os::unix::fs::symlink;
    let root = tempfile::tempdir().unwrap();
    for name in ["lock", "notes.pdf", "Inbox", "one.eml", "Old.mbox"] {
        symlink("/nowhere", root.path().join(name)).unwrap();
    }
    let source = files::scan(root.path()).unwrap();
    assert_eq!(source.skipped.len(), 3, "{:?}", source.skipped);
}

/// Export, remove the place, import what was written: same folders, dates
/// and marks.
#[tokio::test]
async fn an_export_comes_back_as_it_was() {
    use mailrs_store::{Db, accounts};
    use mailrs_sync::{AccountServices, AccountSync, make_place};

    async fn place(db: &Db) -> (AccountSync, i64) {
        let id = make_place(db).await.unwrap();
        let (events, rest) = async_channel::unbounded();
        std::mem::forget(rest);
        let services = AccountServices::place(db.clone(), id);
        (AccountSync::new(id, services, db.clone(), events), id)
    }
    async fn held(db: &Db, id: i64) -> Vec<(String, i64, Vec<String>)> {
        db.read(move |c| {
            let mut statement = c.prepare(
                "SELECT b.name, m.date, COALESCE((SELECT group_concat(keyword) FROM \
                 (SELECT keyword FROM message_keywords k WHERE k.account_id = m.account_id \
                 AND k.message_id = m.id ORDER BY keyword)), '') \
                 FROM messages m JOIN message_mailboxes l ON l.account_id = m.account_id \
                 AND l.message_id = m.id JOIN mailboxes b ON b.key = l.mailbox \
                 WHERE m.account_id = ?1 ORDER BY 1, 2, 3",
            )?;
            let rows = statement.query_map([id], |r| {
                let keywords: String = r.get(2)?;
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    keywords.split(',').map(str::to_string).collect(),
                ))
            })?;
            Ok(rows.collect::<Result<_, _>>()?)
        })
        .await
        .unwrap()
    }
    async fn import(sync: &Arc<AccountSync>, source: Source, from: &Path) {
        let all = (0..source.folders.len()).collect();
        let job = job::Job::new(Arc::new(source), all, from.to_path_buf());
        let sync = Arc::clone(sync);
        job::run(Arc::clone(&job), move |batch| {
            let sync = Arc::clone(&sync);
            async move { Ok(sync.keep_imported(batch).await?) }
        })
        .await;
        assert_eq!(job.progress().end, Some(job::End::Done));
    }

    let root = tempfile::tempdir().unwrap();
    let db = Db::open(&root.path().join("mail.db")).unwrap();
    let (first, id) = place(&db).await;
    let message = |n: usize, extra: &str| {
        format!("{extra}From: a@b.c\nSubject: {n}\nMessage-ID: <{n}@x>\n\nFrom here\n").into_bytes()
    };
    let one = |folder: &[&str], raw: Vec<u8>, read: bool, replied: bool, starred: bool| {
        mailrs_sync::Imported {
            folder: folder.iter().map(|f| f.to_string()).collect(),
            raw,
            read,
            replied,
            starred,
            date: Some(1_500_000_000_000),
        }
    };
    let received = "Received: by x; Fri, 14 Jul 2017 02:40:00 +0000\n\
                    Date: Mon, 1 Jan 2001 10:00:00 +0000\n";
    first
        .keep_imported(vec![
            one(&["Family"], message(1, received), false, false, false),
            one(&["Family"], message(2, received), true, true, true),
            one(&["Work", "2019"], message(3, ""), true, false, true),
            one(&["Trash"], message(4, received), false, true, false),
            one(
                &["Archive"],
                message(5, "X-Mozilla-Status: 0008\n"),
                true,
                false,
                false,
            ),
        ])
        .await
        .unwrap();
    let before = held(&db, id).await;
    let out = root.path().join("out");
    std::fs::create_dir(&out).unwrap();
    first.export_folders(&out).await.unwrap();
    db.write(move |c| accounts::delete_account(c, id))
        .await
        .unwrap();

    let (second, id) = place(&db).await;
    let second = Arc::new(second);
    import(&second, files::scan(&out).unwrap(), &out).await;
    assert_eq!(held(&db, id).await, before);
}
