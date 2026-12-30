//! Everything a sender or a server writes goes through a parser here. This
//! feeds each one mangled samples and fails on a panic, on a read that
//! takes too long, and on markup that comes out of the sanitizer alive.
//!
//! `cargo test` tries the same few thousand inputs each time. For a long
//! search:
//!
//! ```sh
//! HOSTILE_SECONDS=3600 HOSTILE_SEED=1 cargo test -p mailrs-client --test hostile_input
//! ```
//!
//! A failure names the parser and leaves its input in the temporary folder.
//! A stack overflow ends the process: in a long search the input is then
//! in the newest `hostile-now-*` file there.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use mailrs_client::richtext::RichBody;
use mailrs_client::{compose, invitation, link_safety, quoted, render, sanitize, trackers};

type Parser = (&'static str, Kind, fn(&[u8]));

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Mail,
    Html,
    Text,
    Calendar,
    Card,
    Xml,
    Sieve,
    Zip,
}

fn text(bytes: &[u8]) -> std::borrow::Cow<'_, str> {
    String::from_utf8_lossy(bytes)
}

fn hide<T>(value: T) {
    std::hint::black_box(value);
}

const PARSERS: &[Parser] = &[
    ("mime::read", Kind::Mail, |b| {
        let body = mailrs_mime::read(b);
        hide(render::shown_images(&body));
    }),
    ("mime::opened", Kind::Mail, |b| hide(mailrs_mime::opened(b))),
    ("mime::outline", Kind::Mail, |b| {
        hide(mailrs_mime::outline(b))
    }),
    ("mime::summary", Kind::Mail, |b| {
        hide(mailrs_mime::summary(b))
    }),
    ("mime::head", Kind::Mail, |b| {
        hide(mailrs_mime::head::head(b));
        hide(mailrs_mime::head::without_header(b, "bcc"));
    }),
    ("import", Kind::Mail, |b| {
        let mut file = mailrs_client::import::mbox::Reader::new(b);
        while let Ok(Some(entry)) = file.next() {
            if let mailrs_client::import::mbox::Entry::Message(mut raw) = entry {
                hide(mailrs_client::import::status::marks(&raw, None));
                hide(mailrs_client::import::status::date(&raw));
                mailrs_client::import::status::strip(&mut raw);
            }
        }
    }),
    ("rules::forwarded", Kind::Mail, |b| {
        hide(
            mailrs_sync::rules::forward::forwarded(b, "me@example.com", "you@example.com", 0)
                .is_ok(),
        );
    }),
    ("address list", Kind::Text, |b| {
        hide(mailrs_mime::address::parse_address_list(&text(b)));
        hide(compose::parse_recipients(&text(b)));
        hide(compose::parse_mailto(&text(b)));
    }),
    ("sanitize", Kind::Html, |b| {
        let clean = sanitize::sanitize_html(&text(b), Some("cid-test:"));
        alive(&clean);
        alive(&sanitize::sanitize_for_reading(&text(b), Some("cid-test:")));
        // What the page parses is not always what the cleaner wrote.
        alive(&sanitize::sanitize_html(&clean, Some("cid-test:")));
    }),
    ("html to text", Kind::Html, |b| {
        hide(mailrs_mime::html::html_to_text(&text(b)))
    }),
    ("markup things", Kind::Html, |b| {
        hide(mailrs_mime::markup::things(&text(b)));
        hide(mailrs_mime::markup::links(&text(b)));
    }),
    ("quoted history", Kind::Html, |b| {
        let html = text(b);
        if let Some(range) = quoted::history_in_html(&html) {
            hide(&html[range]);
        }
    }),
    ("quoted text", Kind::Text, |b| {
        let words = text(b);
        if let Some(at) = quoted::history_in_text(&words) {
            hide(&words[at..]);
        }
    }),
    ("rich text from html", Kind::Html, |b| {
        let body = RichBody::from_html(&text(b));
        hide((body.to_html(), body.to_plain(), body.to_markdown()));
    }),
    ("rich text from markdown", Kind::Text, |b| {
        let body = RichBody::from_markdown(&text(b));
        hide((body.to_html(), body.to_plain(), body.to_markdown()));
    }),
    ("markdown to html", Kind::Text, |b| {
        hide(compose::markdown_to_html(&text(b)))
    }),
    ("render text", Kind::Text, |b| {
        alive(&render::render_text(&text(b)))
    }),
    ("links", Kind::Text, |b| {
        let words = text(b);
        let (href, shown) = words.split_once('\n').unwrap_or((&words, "bank.example"));
        hide(link_safety::inspect(href, shown));
        hide(link_safety::suspicious_html(&words));
        hide(trackers::strip(href));
    }),
    ("invitation", Kind::Calendar, |b| {
        let ics = text(b);
        hide(invitation::events_of(&ics).is_ok());
        for found in mailrs_domain::invitation::read_all(&ics) {
            if let Some(event) = found.to_event("c", "Europe/Lisbon") {
                hide(mailrs_domain::calendar::expand(
                    &event,
                    0,
                    4_000_000_000_000,
                ));
            }
        }
    }),
    ("calendar feed", Kind::Calendar, |b| {
        hide(mailrs_dav::ical::read_feed(&text(b), "c").is_ok());
        hide(mailrs_dav::ical::read_resource(&text(b), "c", "/c/a.ics", "1", &[]).is_ok());
        hide(mailrs_dav::ical::calendar_zone(&text(b)));
    }),
    ("contact card", Kind::Card, |b| {
        hide(mailrs_dav::vcard::read_card(&text(b)).is_ok());
        hide(mailrs_dav::vcard::group_membership(&text(b), "u", true).is_ok());
    }),
    ("multistatus", Kind::Xml, |b| {
        hide(mailrs_dav::xml::parse_multistatus(&text(b)).is_ok());
        hide(mailrs_dav::xml::precondition(&text(b)));
    }),
    ("sieve", Kind::Sieve, |b| {
        hide(mailrs_sieve::script::read(&text(b)))
    }),
    ("wallet pass", Kind::Zip, |b| {
        hide(mailrs_mime::pkpass::read(b))
    }),
    ("booking words", Kind::Text, |b| {
        let day = chrono::NaiveDate::from_ymd_opt(2026, 12, 24).unwrap();
        hide(mailrs_domain::booking::account::find_code(&text(b)));
        hide(mailrs_domain::booking::account::find_date(&text(b), day));
        hide(mailrs_domain::booking::time::parse(&text(b)));
        hide(mailrs_domain::query::parse(&text(b)));
        hide(mailrs_domain::Location::parse(&text(b)));
        hide(mailrs_domain::booking::HttpsUrl::parse(&text(b)));
    }),
    ("folder name", Kind::Text, |b| {
        hide(mailrs_imap::utf7::decode(&text(b)))
    }),
];

/// Fails when `html` still holds something a browser would run or load
/// without asking.
fn alive(html: &str) {
    mailrs_mime::html::walk(html, |piece| {
        if let mailrs_mime::html::Piece::Tag(tag) = piece {
            let name = tag.name.to_ascii_lowercase();
            assert!(
                ![
                    "script", "iframe", "object", "embed", "base", "meta", "link", "form"
                ]
                .contains(&name.as_str()),
                "<{name}> survived"
            );
            for (key, value) in tag.attributes() {
                let key = key.to_ascii_lowercase();
                assert!(!key.starts_with("on"), "{key} survived on <{name}>");
                let value: String = value
                    .chars()
                    .filter(|c| !c.is_whitespace() && !c.is_control())
                    .collect::<String>()
                    .to_ascii_lowercase();
                assert!(
                    !["href", "src", "action"].contains(&key.as_str())
                        || !(value.starts_with("javascript:") || value.starts_with("vbscript:")),
                    "{key}={value} survived on <{name}>"
                );
            }
        }
    });
}

const HTML: &str = r##"<html><head><style>.a{background:url(https://t.example/a.png)} @import "x";</style></head>
<body bgcolor=red onload=alert(1)><div style="position:fixed;color:red" class=a><p>Hi <b>there</b>
<img src="cid:one@x" onerror=alert(1)><a href="java&#x09;script:alert(1)">bank.example</a></p>
<svg><style><img src=x onerror=alert(1)></style></svg><math><mtext><table><mglyph><style></math>
<table border=1><tr><th>a</th><td colspan=2>b</td></tr></table><ul><li>1<ol start=3><li>2</ol></ul>
<script type="application/ld+json">{"@type":"FlightReservation","reservationId":"A1"}</script>
<blockquote type=cite class=gmail_quote><pre> x </pre><font color="#f00" size=7>q</font></blockquote></div></body></html>"##;

const MAIL: &str = "From: \"A, B\" <a@example.com>\r\nTo: =?utf-8?B?w6k=?= <b@example.com>, c@example.com\r\nSubject: =?iso-8859-1?Q?caf=E9?=\r\n x\r\nDate: Thu, 24 Dec 2026 10:00:00 +0000\r\nMessage-ID: <1@x>\r\nList-Unsubscribe: <mailto:x@y.example?subject=a>, <https://y.example/u>\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"b\"\r\n\r\n--b\r\nContent-Type: multipart/alternative; boundary=c\r\n\r\n--c\r\nContent-Type: text/plain; charset=utf-8; format=flowed\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\nHi =C3=A9 =\r\n> q\r\n--c\r\nContent-Type: text/html\r\n\r\n<p>Hi</p>\r\n--c--\r\n--b\r\nContent-Type: message/rfc822\r\n\r\nSubject: in\r\n\r\nx\r\n--b\r\nContent-Type: application/ms-tnef; name*=utf-8''a%20b.dat\r\nContent-Disposition: attachment; filename=\"../../a.txt\"\r\nContent-Transfer-Encoding: base64\r\n\r\neJ8+IgEAAAA=\r\n--b--\r\n";

const EVENT: &str = "BEGIN:VCALENDAR\r\nMETHOD:REQUEST\r\nVERSION:2.0\r\nBEGIN:VTIMEZONE\r\nTZID:Lisbon\r\nBEGIN:STANDARD\r\nDTSTART:19701025T020000\r\nRRULE:FREQ=YEARLY;BYMONTH=10;BYDAY=-1SU\r\nTZOFFSETFROM:+0100\r\nTZOFFSETTO:+0000\r\nEND:STANDARD\r\nEND:VTIMEZONE\r\nBEGIN:VEVENT\r\nUID:1@x\r\nDTSTART;TZID=Lisbon:20261224T100000\r\nDURATION:PT1H30M\r\nRRULE:FREQ=MONTHLY;INTERVAL=1;BYDAY=2TU;COUNT=10\r\nEXDATE:20270101T100000Z\r\nSUMMARY:Lunch\\, now\r\nORGANIZER;CN=\"A\":mailto:a@example.com\r\nATTENDEE;PARTSTAT=NEEDS-ACTION;RSVP=TRUE:mailto:b@example.com\r\nBEGIN:VALARM\r\nTRIGGER:-PT10M\r\nEND:VALARM\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

const CARD: &str = "BEGIN:VCARD\r\nVERSION:3.0\r\nN:Doe;Ann;;;\r\nFN:Ann Doe\r\nitem1.EMAIL;type=INTERNET:ann@example.com\r\nitem1.X-ABLabel:_$!<Home>!$_\r\nBDAY:1980-02-29\r\nPHOTO;ENCODING=b;TYPE=JPEG:/9j/4AAQ\r\n TEST=\r\nADR:;;1 St;Town;;1;PT\r\nEND:VCARD\r\n";

const STATUS: &str = "<?xml version=\"1.0\"?><d:multistatus xmlns:d=\"DAV:\" xmlns:c=\"urn:ietf:params:xml:ns:caldav\"><d:response><d:href>/a/%20b.ics</d:href><d:propstat><d:prop><d:getetag>\"1\"</d:getetag><c:calendar-data><![CDATA[BEGIN:VCALENDAR]]></c:calendar-data></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response><d:sync-token>t&amp;1</d:sync-token></d:multistatus>";

const SCRIPT: &str = "require [\"fileinto\", \"imap4flags\"];\n# rule:[A]\nif anyof (header :contains \"subject\" [\"a\", \"b\\\"c\"], not address :is \"from\" \"x@y\") { fileinto \"A/B\"; addflag \"\\\\Seen\"; stop; }\nvacation :days 7 text:\nHi\n.\n;\n";

const WORDS: &str = "On Thu, 24 Dec 2026 at 10:00, Ann <ann@example.com> wrote:\n> # Title\n> | a | b |\n> |---|---|\n> | 1 | 2 |\n\n1. one\n   - two **bold** [x](https://e.example/?utm_source=a \"t\")\nYour code is 482913, valid until 3 January 2027 14:05.\nfrom:ann has:attachment \"exact words\" older_than:2y\nmailto:a@b.example?cc=c%40d&body=x\n&AOk-Entw&APw-rfe\n";

const TOKENS: &[&str] = &[
    "<",
    ">",
    "\"",
    "'",
    "&",
    "=",
    ";",
    ":",
    ",",
    "\r\n",
    "\n",
    "\0",
    "\t",
    " ",
    "\\",
    "/",
    "--b",
    "--b--",
    "--c",
    "<!--",
    "-->",
    "<![CDATA[",
    "]]>",
    "<svg>",
    "<math>",
    "<style>",
    "</style>",
    "<table>",
    "<td>",
    "<div>",
    "<blockquote>",
    "<template>",
    "<noscript>",
    "<title>",
    "<textarea>",
    "<xmp>",
    "<plaintext>",
    "&#x0;",
    "&#1114112;",
    "&lt;",
    "javascript:",
    " onclick=x ",
    "\u{202e}",
    "\u{200b}",
    "\u{feff}",
    "é",
    "漢",
    "🇵🇹",
    "\u{0301}",
    "İ",
    "ß",
    "=?utf-8?B?",
    "?=",
    "=E9",
    "%00",
    "%zz",
    "0",
    "-1",
    "99999999999999999999",
    "2147483648",
    "9223372036854775807",
    "-9223372036854775808",
    "00000101T000000Z",
    "99991231T235959Z",
    "P99999999999W",
    "FREQ=SECONDLY",
    "INTERVAL=0",
    "COUNT=4294967295",
    "BYDAY=-53MO",
    "BYSETPOS=-366",
    "UNTIL=1",
    "BEGIN:VEVENT",
    "END:VEVENT",
    "</sty",
    "le>",
    "@media (prefers-color-scheme:dark){x}",
    "color-scheme:x;",
    "<meta>",
    "<form>",
    "-- \n",
    "| ",
    "|---",
    "> ",
    "* ",
    "```",
    "[",
    "](",
    "![",
    "**",
    "_",
    "{",
    "}",
    "(",
    ")",
    "text:\n",
    "\u{a0}",
];

/// What each worker tries in a short run.
const INPUTS: u32 = 4_000;

struct Dice(u64);

impl Dice {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

fn samples() -> Vec<(Kind, Vec<u8>)> {
    let mut all: Vec<(Kind, Vec<u8>)> = [
        (Kind::Mail, MAIL),
        (Kind::Html, HTML),
        (Kind::Text, WORDS),
        (Kind::Calendar, EVENT),
        (Kind::Card, CARD),
        (Kind::Xml, STATUS),
        (Kind::Sieve, SCRIPT),
        (Kind::Zip, "PK\u{3}\u{4}"),
        // What once got through, for the mangling to start from.
        (Kind::Html, "<p a b=\">\" c='d'e/f g=h><!-- <p a=\" -->x"),
        (
            Kind::Html,
            "<p><b style=\"color:red;aaaaaaaaaaaaaaaaaaaa\"><p>x<p>x<p>x&a&a&a",
        ),
        (
            Kind::Html,
            "<style>a{}</sty@media (prefers-color-scheme:dark){x}le><form></style>",
        ),
        (
            Kind::Html,
            "<style>a{}</stcolor-scheme:x;yle><meta></style>",
        ),
        (
            Kind::Calendar,
            "BEGIN:VCALENDAR\r\nBEGIN:A\r\nEND:ABEGIN:A\r\nEND:A\r\nEND:VCALENDAR\r\n",
        ),
    ]
    .into_iter()
    .map(|(kind, sample)| (kind, sample.as_bytes().to_vec()))
    .collect();
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    for (folder, ending, kind) in [
        ("mime/tests/fixtures/bookings", "eml", Kind::Mail),
        ("mime/tests/fixtures/security", "eml", Kind::Mail),
        ("dav/tests/fixtures", "ics", Kind::Calendar),
        ("dav/tests/fixtures", "vcf", Kind::Card),
        ("dav/tests/fixtures", "xml", Kind::Xml),
    ] {
        let mut files: Vec<_> = std::fs::read_dir(root.join(folder))
            .expect(folder)
            .flatten()
            .collect();
        // A folder lists its files in no fixed order, and the inputs follow it.
        files.sort_by_key(|file| file.path());
        for file in files {
            if file.path().extension().is_some_and(|e| e == ending) {
                let read = std::fs::read(file.path()).expect("a sample");
                if let (Kind::Mail, Some(html)) = (kind, mailrs_mime::read(&read).html) {
                    all.push((Kind::Html, html.into_bytes()));
                }
                all.push((kind, read));
            }
        }
    }
    all
}

/// Mangles one sample: cuts, copies, tokens, flipped bits, and now and then
/// one piece repeated many times, which is what finds slow and deep reads.
fn mangled(dice: &mut Dice, samples: &[(Kind, Vec<u8>)], kind: Kind) -> Vec<u8> {
    let fit: Vec<_> = samples.iter().filter(|(k, _)| *k == kind).collect();
    let mut out = fit[dice.below(fit.len())].1.clone();
    for _ in 0..1 + dice.below(8) {
        let at = dice.below(out.len() + 1);
        let end = (at + dice.below(60)).min(out.len());
        match dice.below(9) {
            0 => drop(out.drain(at..end)),
            1 => {
                let piece = out[at..end].to_vec();
                let to = dice.below(out.len() + 1);
                out.splice(to..to, piece);
            }
            2..=4 => {
                let token = TOKENS[dice.below(TOKENS.len())].bytes();
                out.splice(at..at, token);
            }
            5 if at < out.len() => out[at] ^= 1 << dice.below(8),
            6 => out.truncate(at),
            7 => {
                let other = &fit[dice.below(fit.len())].1;
                let from = dice.below(other.len() + 1);
                let to = (from + dice.below(400)).min(other.len());
                out.splice(at..end, other[from..to].iter().copied());
            }
            _ if dice.below(12) == 0 => {
                let piece = match dice.below(2) {
                    0 => out[at..end].to_vec(),
                    _ => TOKENS[dice.below(TOKENS.len())].as_bytes().to_vec(),
                };
                let times = (100_000 / piece.len().max(1)).min(20_000);
                out.splice(at..at, piece.repeat(times));
            }
            _ => {}
        }
    }
    out.truncate(400_000);
    out
}

/// Runs one kept input again: `HOSTILE_FILE` names it.
#[test]
#[ignore = "runs one file by hand"]
fn one_kept_input() {
    let kept = std::fs::read(std::env::var("HOSTILE_FILE").expect("HOSTILE_FILE")).expect("a file");
    let end = kept
        .iter()
        .position(|b| *b == b'\n')
        .expect("a parser's name");
    let (name, _, parse) = PARSERS
        .iter()
        .find(|p| p.0.as_bytes() == &kept[..end])
        .expect("a parser");
    let input = kept[end + 1..].to_vec();
    let start = Instant::now();
    std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(move || parse(&input))
        .expect("a thread")
        .join()
        .expect("no panic");
    println!("{name}: {:?}", start.elapsed());
}

#[test]
fn no_mangled_input_stops_or_stalls_a_parser() {
    let from_env = |name: &str| std::env::var(name).ok().and_then(|v| v.parse::<u64>().ok());
    let long = from_env("HOSTILE_SECONDS");
    let until = long.map(|seconds| Instant::now() + Duration::from_secs(seconds));
    let seed = from_env("HOSTILE_SEED").unwrap_or(20_261_224);
    let slow = Duration::from_secs(from_env("HOSTILE_SLOW").unwrap_or(20));
    let only = std::env::var("HOSTILE_ONLY").ok();
    let samples = samples();
    // Each sample as it is, before any mangling.
    for (kind, sample) in &samples {
        for (_, _, parse) in PARSERS.iter().filter(|(_, takes, _)| takes == kind) {
            parse(sample);
        }
    }
    let folder = std::env::temp_dir();
    let (runs, found) = (
        AtomicU64::new(0),
        Mutex::new(std::collections::BTreeMap::new()),
    );
    std::panic::set_hook(Box::new(|_| {}));
    std::thread::scope(|scope| {
        for worker in 0..from_env("HOSTILE_THREADS").unwrap_or(4) {
            let (samples, runs, found, folder, only) = (&samples, &runs, &found, &folder, &only);
            // A tokio worker's stack, which is where the app parses mail.
            let stack = std::thread::Builder::new().stack_size(2 * 1024 * 1024);
            let work = move || {
                let mut dice = Dice((seed + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (worker + 1));
                let now = folder.join(format!("hostile-now-{}-{worker}", std::process::id()));
                let mut left = INPUTS;
                while until.map_or(left > 0, |until| Instant::now() < until) {
                    left = left.saturating_sub(1);
                    let (name, kind, parse) = PARSERS[dice.below(PARSERS.len())];
                    if only.as_ref().is_some_and(|only| only != name) {
                        continue;
                    }
                    let input = mangled(&mut dice, samples, kind);
                    if long.is_some() {
                        let _ = std::fs::write(&now, [name.as_bytes(), b"\n", &input].concat());
                    }
                    let start = Instant::now();
                    let result = catch_unwind(AssertUnwindSafe(|| parse(&input)));
                    let took = start.elapsed();
                    runs.fetch_add(1, Ordering::Relaxed);
                    let problem = match result {
                        Err(panic) => panic
                            .downcast_ref::<String>()
                            .cloned()
                            .or(panic.downcast_ref::<&str>().map(|s| s.to_string()))
                            .unwrap_or_default(),
                        // A busy CI machine is slow on its own account.
                        Ok(()) if long.is_some() && took > slow => "slow".to_string(),
                        Ok(()) => continue,
                    };
                    let key = format!("{name}: {}", problem.chars().take(90).collect::<String>());
                    let mut found = found.lock().unwrap();
                    let best = found.entry(key).or_insert((usize::MAX, took, 0));
                    best.2 += 1;
                    if input.len() < best.0 {
                        (best.0, best.1) = (input.len(), took);
                        let file: String = problem
                            .chars()
                            .filter(char::is_ascii_alphanumeric)
                            .take(30)
                            .collect();
                        let file = format!("hostile-{}-{file}", name.replace([' ', ':'], "-"));
                        let kept = [name.as_bytes(), b"\n", &input].concat();
                        let _ = std::fs::write(folder.join(file), kept);
                    }
                }
                let _ = std::fs::remove_file(&now);
            };
            stack.spawn_scoped(scope, work).expect("a thread");
        }
    });
    let _ = std::panic::take_hook();
    let found = found.into_inner().unwrap();
    println!("{} inputs, seed {seed}", runs.load(Ordering::Relaxed));
    assert!(
        found.is_empty(),
        "inputs in {}:\n{found:#?}",
        folder.display()
    );
}
