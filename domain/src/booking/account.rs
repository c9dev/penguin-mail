//! Account mail read by rules alone: a one-time code, a sign-in alert, a
//! link that confirms or resets, a deadline. These are what phishing
//! imitates, so a code, an alert and a link show only when the mail passed
//! DKIM for the sender's own domain, and a link shows only as `https` on
//! the sender's registrable domain.

use chrono::NaiveDate;

use super::likely::{fold, registrable};
use super::thing::{HttpsUrl, clean};
use super::time::{Zone, Zoned};
use super::{
    AccountLink, Booking, Code, Deadline, Key, Kind, Links, Mail, Purpose, SignIn, Source, State,
};
use crate::EpochMillis;

/// What the rules read of a message besides what `Mail` says.
pub struct Text<'a> {
    pub subject: &'a str,
    /// The message as plain text.
    pub body: &'a str,
    pub sender_name: &'a str,
    /// The mail carries `List-Unsubscribe`: a shop's newsletter or offer,
    /// not mail about an account. Its "code SAVE20" and its "order by the
    /// 18th" are not a code and a deadline.
    pub bulk: bool,
    /// Every link of the HTML part: its address and its words.
    pub links: &'a [(String, String)],
}

const CODE_WORDS: [&str; 8] = [
    "code", "codigo", "codice", "pin", "otp", "passcode", "kod", "senha",
];
/// Words that make the number before them an order, a reference or a price.
const NOT_A_CODE: [&str; 21] = [
    "order",
    "pedido",
    "encomenda",
    "commande",
    "bestellung",
    "ordine",
    "invoice",
    "fatura",
    "reference",
    "ref",
    "tracking",
    "booking",
    "reserva",
    "total",
    "price",
    "amount",
    "eur",
    "usd",
    "gbp",
    "number",
    "no",
];
const EXPIRES: [&str; 12] = [
    "expire", "expires", "expira", "expiram", "valid", "validade", "valido", "valable", "gultig",
    "scade", "lasts", "dura",
];

fn tokens(text: &str) -> Vec<&str> {
    text.split_whitespace().collect()
}

fn bare(token: &str) -> &str {
    token.trim_matches(|c: char| {
        matches!(
            c,
            '.' | ',' | ';' | ':' | '!' | '(' | ')' | '"' | '\'' | '*' | '<' | '>'
        )
    })
}

fn is_date_number(digits: &str) -> bool {
    if digits.len() != 8 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    let n = |r: std::ops::Range<usize>| digits[r].parse::<u32>().unwrap_or(0);
    NaiveDate::from_ymd_opt(n(0..4) as i32, n(4..6), n(6..8)).is_some()
        || NaiveDate::from_ymd_opt(n(4..8) as i32, n(2..4), n(0..2)).is_some()
}

/// A token that is shaped like a code: 4 to 10 digits or capitals with at
/// least one digit, or two groups of 3 or 4 digits joined by a dash.
fn code_shape(token: &str) -> Option<String> {
    let token = bare(token);
    let joined = match token.split_once('-') {
        Some((a, b)) if (3..=4).contains(&a.len()) && a.len() == b.len() => format!("{a}{b}"),
        Some(_) => return None,
        None => token.to_string(),
    };
    let fits = (4..=10).contains(&joined.len())
        && joined
            .bytes()
            .all(|b| b.is_ascii_digit() || b.is_ascii_uppercase())
        && joined.bytes().any(|b| b.is_ascii_digit());
    (fits && !is_date_number(&joined)).then_some(token.to_string())
}

fn words_before(tokens: &[&str], at: usize, count: usize) -> Vec<String> {
    tokens[at.saturating_sub(count)..at]
        .iter()
        .map(|t| fold(bare(t)).trim().to_string())
        .collect()
}

fn is_currency(token: &str) -> bool {
    token.contains(['€', '$', '£', '¥'])
}

/// The first code in `body`: next to a word for code, and never a date,
/// a price or an order number.
pub fn find_code(body: &str) -> Option<String> {
    let all = tokens(body);
    // Two groups of digits split by a space, "482 913", read as one.
    let mut spaced: Vec<String> = all.iter().map(|t| t.to_string()).collect();
    for i in 0..spaced.len().saturating_sub(1) {
        let (a, b) = (
            bare(&spaced[i]).to_string(),
            bare(&spaced[i + 1]).to_string(),
        );
        let group = |s: &str| (3..=4).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_digit());
        if group(&a) && a.len() == b.len() && group(&b) && spaced[i + 1] == b {
            spaced[i] = format!("{a}-{b}");
        }
    }
    for (i, token) in spaced.iter().enumerate() {
        let Some(code) = code_shape(token) else {
            continue;
        };
        if is_currency(token)
            || (i > 0 && is_currency(&spaced[i - 1]))
            || (i + 1 < spaced.len() && is_currency(&spaced[i + 1]))
        {
            continue;
        }
        let refs: Vec<&str> = spaced.iter().map(String::as_str).collect();
        let before = words_before(&refs, i, 6);
        let ordinary = before
            .iter()
            .rev()
            .take(3)
            .any(|w| NOT_A_CODE.contains(&w.as_str()) || w == "#");
        let after = refs.get(i + 1..(i + 4).min(refs.len())).unwrap_or_default();
        let near = before.iter().any(|w| CODE_WORDS.contains(&w.as_str()))
            || after
                .iter()
                .any(|t| CODE_WORDS.contains(&fold(bare(t)).trim()));
        let after_ordinary = after
            .first()
            .is_some_and(|t| t.starts_with('%') || t.starts_with('#'));
        if near && !ordinary && !after_ordinary {
            return Some(code);
        }
    }
    None
}

/// The instant a code or link stops working, from "expires in 10 minutes".
fn find_expiry(body: &str, from: EpochMillis) -> Option<EpochMillis> {
    let all = tokens(body);
    for i in 0..all.len().saturating_sub(1) {
        let Ok(n) = bare(all[i]).parse::<i64>() else {
            continue;
        };
        let unit = fold(bare(all[i + 1]));
        let unit = unit.trim();
        let minutes = match unit {
            u if u.starts_with("min") => n,
            u if u.starts_with("hour")
                || u.starts_with("hora")
                || u.starts_with("heure")
                || u.starts_with("stund")
                || u == "ore"
                || u == "ora"
                || u == "h" =>
            {
                n * 60
            }
            _ => continue,
        };
        let cue = words_before(&all, i, 8)
            .iter()
            .any(|w| EXPIRES.iter().any(|e| w.starts_with(e)));
        if cue && (1..=24 * 60).contains(&minutes) {
            return Some(from + minutes * 60_000);
        }
    }
    None
}

fn service(mail: &Mail, text: &Text) -> String {
    clean(text.sender_name)
        .filter(|name| !name.contains('@'))
        .or_else(|| mail.from_domain.split('.').next().map(str::to_string))
        .unwrap_or_default()
}

fn account_link(mail: &Mail, text: &Text, words: &[&str]) -> Option<HttpsUrl> {
    text.links.iter().find_map(|(href, anchor)| {
        let url = HttpsUrl::parse(href)?;
        let own = registrable(url.host()).is_some_and(|d| d == mail.from_domain);
        let shown = fold(&format!(
            "{anchor} {}",
            url.as_str()
                .replace(['/', '?', '=', '&', '_', '-', '.'], " ")
        ));
        (own && words.iter().any(|w| shown.contains(w))).then_some(url)
    })
}

fn booking(mail: &Mail, kind: Kind, print: String, links: Links) -> Booking {
    let key = Key {
        tag: kind.tag(),
        sender: mail.from_domain.clone(),
        reference: format!("{}{print}", super::FINGERPRINT),
    };
    Booking {
        key: if mail.verified { key } else { key.unverified() },
        kind,
        state: State::Confirmed,
        source: Source::Rules,
        verified: mail.verified,
        version_at: mail.date,
        links,
        before: vec![],
    }
}

const SIGN_IN_SUBJECTS: [&str; 14] = [
    " new sign in ",
    " new login ",
    " new device ",
    " sign in attempt ",
    " security alert ",
    " novo inicio de sessao ",
    " nuevo inicio de sesion ",
    " nouvelle connexion ",
    " nuovo accesso ",
    " neue anmeldung ",
    " alerta de seguranca ",
    " alerta de seguridad ",
    " alerte de securite ",
    " sign in from ",
];

fn labeled(body: &str, labels: &[&str]) -> Option<String> {
    body.lines().find_map(|line| {
        let (label, value) = line.split_once(':')?;
        let label = fold(label);
        labels
            .iter()
            .any(|l| label.trim() == *l)
            .then(|| clean(value))
            .flatten()
    })
}

fn sign_in(mail: &Mail, text: &Text, message: &str) -> Option<Booking> {
    let subject = fold(text.subject);
    SIGN_IN_SUBJECTS
        .iter()
        .any(|p| subject.contains(p))
        .then_some(())?;
    let kind = SignIn {
        service: service(mail, text),
        device: labeled(
            text.body,
            &["device", "dispositivo", "appareil", "gerat", "browser"],
        ),
        place: labeled(
            text.body,
            &[
                "location",
                "localizacao",
                "ubicacion",
                "lieu",
                "ort",
                "posizione",
                "place",
            ],
        ),
        when: labeled(
            text.body,
            &[
                "time", "date", "hora", "data", "heure", "zeit", "ora", "fecha",
            ],
        ),
    };
    let action = account_link(
        mail,
        text,
        &[
            "secure",
            "review",
            "protect",
            "password",
            "activity",
            "seguranca",
            "seguridad",
            "securite",
            "sicher",
            "sicurezza",
        ],
    );
    Some(booking(
        mail,
        Kind::SignIn(kind),
        message.to_string(),
        Links {
            action,
            ..Default::default()
        },
    ))
}

fn link(mail: &Mail, text: &Text, message: &str) -> Option<Booking> {
    let subject = fold(text.subject);
    let has = |phrases: &[&str]| phrases.iter().any(|p| subject.contains(&format!(" {p}")));
    let purpose = if has(&[
        "reset your password",
        "password reset",
        "reset password",
        "redefinir a sua palavra",
        "redefinir senha",
        "redefinir a senha",
        "restablecer tu contrasena",
        "restablecer la contrasena",
        "reinitialiser votre mot de passe",
        "passwort zurucksetzen",
        "reimposta la password",
    ]) {
        Purpose::Reset
    } else if has(&[
        "sign in to",
        "log in to",
        "magic link",
        "sign in link",
        "login link",
        "iniciar sessao",
        "iniciar sesion",
        "connectez vous",
        "anmelden bei",
        "accedi a",
    ]) {
        Purpose::SignIn
    } else if has(&[
        "confirm your email",
        "confirm your e mail",
        "confirm your account",
        "confirm your address",
        "verify your email",
        "verify your e mail",
        "verify your account",
        "verify your identity",
        "activate your account",
        "confirme o seu e mail",
        "confirme seu e mail",
        "confirma tu correo",
        "confirma tu cuenta",
        "confirmez votre adresse",
        "bestatige deine e mail",
        "bestatigen sie ihre e mail",
        "conferma il tuo indirizzo",
        "verifica tu correo",
    ]) {
        Purpose::Confirm
    } else {
        return None;
    };
    let action = account_link(
        mail,
        text,
        &[
            "verify",
            "confirm",
            "reset",
            "sign",
            "log in",
            "login",
            "magic",
            "token",
            "auth",
            "redefin",
            "restablec",
            "confirmar",
            "verificar",
            "bestatig",
            "zurucks",
            "connexion",
            "accedi",
            "conferma",
            "reimposta",
            "ativar",
            "activate",
        ],
    );
    let kind = AccountLink {
        service: service(mail, text),
        purpose,
        expires: find_expiry(text.body, mail.date),
    };
    Some(booking(
        mail,
        Kind::Link(kind),
        message.to_string(),
        Links {
            action,
            ..Default::default()
        },
    ))
}

fn month(word: &str) -> Option<u32> {
    let word = fold(word);
    let word = word.trim();
    if word.len() < 3 || word.len() > 10 || !word.bytes().all(|b| b.is_ascii_lowercase()) {
        return None;
    }
    Some(match &word[..3] {
        "jan" | "ene" | "gen" => 1,
        "feb" | "fev" => 2,
        "mar" => 3,
        "apr" | "abr" | "avr" => 4,
        "may" | "mai" | "mag" => 5,
        "jun" | "giu" | "jui" if word != "juillet" => 6,
        "jul" | "lug" => 7,
        "aug" | "ago" | "aou" => 8,
        "sep" | "set" => 9,
        "oct" | "out" | "okt" | "ott" => 10,
        "nov" => 11,
        "dec" | "dez" | "dic" => 12,
        _ => return None,
    })
}

/// The first date in `text` that falls from `after` to a year later:
/// `2026-11-30`, `30 November 2026`, `November 30, 2026`, `30/11/2026`
/// (day first). Month names in six languages.
pub fn find_date(text: &str, after: NaiveDate) -> Option<NaiveDate> {
    let all = tokens(text);
    let number = |t: &str| bare(t).parse::<u32>().ok();
    let valid = |d: Option<NaiveDate>| d.filter(|d| *d >= after && (*d - after).num_days() <= 366);
    for i in 0..all.len() {
        let here = bare(all[i]);
        let found = if let Ok(d) = NaiveDate::parse_from_str(here, "%Y-%m-%d") {
            Some(d)
        } else if let Some([d, m, y]) = Some(here.split(['/', '.']).collect::<Vec<_>>())
            .filter(|p| p.len() == 3)
            .and_then(|p| {
                Some([
                    p[0].parse::<u32>().ok()?,
                    p[1].parse().ok()?,
                    p[2].parse().ok()?,
                ])
            })
        {
            NaiveDate::from_ymd_opt(y as i32, m, d)
        } else if let (Some(d), Some(m), Some(y)) = (
            number(here),
            all.get(i + 1).and_then(|t| month(bare(t))),
            all.get(i + 2).and_then(|t| number(t)),
        ) {
            NaiveDate::from_ymd_opt(y as i32, m, d)
        } else if let (Some(m), Some(d), Some(y)) = (
            month(here),
            all.get(i + 1).and_then(|t| number(t)),
            all.get(i + 2).and_then(|t| number(t)),
        ) {
            NaiveDate::from_ymd_opt(y as i32, m, d)
        } else {
            None
        };
        if let Some(date) = valid(found) {
            return Some(date);
        }
    }
    None
}

const DEADLINE_CUES: [&str; 17] = [
    "final notice",
    "deadline",
    "due by",
    "respond by",
    "reply by",
    "court",
    "summons",
    "tax",
    "prazo",
    "tribunal",
    "citacao",
    "intimacao",
    "financas",
    "plazo",
    "delai",
    "frist",
    "scadenza",
];

fn deadline(mail: &Mail, text: &Text, message: &str) -> Option<Booking> {
    let subject = fold(text.subject);
    DEADLINE_CUES
        .iter()
        .any(|c| subject.contains(&format!(" {c} ")))
        .then_some(())?;
    let after = chrono::DateTime::from_timestamp(mail.date / 1000, 0)?.date_naive();
    let due = find_date(text.subject, after).or_else(|| find_date(text.body, after))?;
    let kind = Deadline {
        sender: service(mail, text),
        what: clean(text.subject)?,
        due: Zoned {
            local: due.and_hms_opt(0, 0, 0)?.and_utc().timestamp(),
            at: None,
            zone: Zone::Unknown,
            date_only: true,
        },
    };
    Some(booking(
        mail,
        Kind::Deadline(kind),
        message.to_string(),
        Links::default(),
    ))
}

/// The account mail one message holds. `message` is the message's own id,
/// so each mail is its own card.
pub fn read(mail: &Mail, text: &Text, message: &str) -> Vec<Booking> {
    let mut found = Vec::new();
    if text.bulk {
        return found;
    }
    if mail.verified {
        if let Some(alert) = sign_in(mail, text, message) {
            found.push(alert);
        } else if let Some(code) = find_code(text.body) {
            found.push(booking(
                mail,
                Kind::Code(Code {
                    service: service(mail, text),
                    code,
                    expires: find_expiry(text.body, mail.date),
                }),
                message.to_string(),
                Links::default(),
            ));
        } else if let Some(link) = link(mail, text, message) {
            found.push(link);
        }
    }
    found.extend(deadline(mail, text, message));
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mail(verified: bool) -> Mail {
        // 2026-11-30 12:00 UTC.
        Mail {
            from_domain: "example.com".into(),
            date: 1_796_040_000_000,
            verified,
        }
    }

    fn text<'a>(subject: &'a str, body: &'a str, links: &'a [(String, String)]) -> Text<'a> {
        Text {
            subject,
            body,
            sender_name: "Example",
            bulk: false,
            links,
        }
    }

    #[test]
    fn a_code_next_to_the_word_code_is_found() {
        assert_eq!(
            find_code("Your verification code is 482913. It expires in 10 minutes."),
            Some("482913".into())
        );
        assert_eq!(
            find_code("Use código: 4829 para entrar"),
            Some("4829".into())
        );
        assert_eq!(find_code("Your code is 482 913"), Some("482-913".into()));
        assert_eq!(find_code("Code: A7K9Q2"), Some("A7K9Q2".into()));
        assert_eq!(find_code("482913 is your PIN"), Some("482913".into()));
    }

    #[test]
    fn a_date_a_price_an_order_number_or_a_bare_number_is_no_code() {
        assert_eq!(find_code("Enter the code by 20261130 to claim it"), None);
        assert_eq!(find_code("Use the code 30112026 before it ends"), None);
        assert_eq!(find_code("Your code costs €123456 today"), None);
        assert_eq!(
            find_code("Your order number 482913 is confirmed, use this code to check it"),
            None
        );
        assert_eq!(
            find_code("Call 482913 now"),
            None,
            "no word for code near it"
        );
        assert_eq!(find_code("code ABCDEF"), None, "a code needs a digit");
    }

    #[test]
    fn a_code_mail_needs_a_verified_sender() {
        let body = "Your verification code is 482913. It expires in 10 minutes.";
        let signed = read(
            &mail(true),
            &text("Your verification code", body, &[]),
            "m1",
        );
        let Kind::Code(code) = &signed[0].kind else {
            panic!("a code")
        };
        assert_eq!(
            (code.code.as_str(), code.expires),
            ("482913", Some(mail(true).date + 600_000))
        );
        assert!(
            read(
                &mail(false),
                &text("Your verification code", body, &[]),
                "m1"
            )
            .is_empty()
        );
    }

    #[test]
    fn a_reset_link_must_sit_on_the_senders_domain() {
        let links = vec![
            (
                "https://evil.example/reset?t=1".to_string(),
                "Reset password".to_string(),
            ),
            (
                "https://accounts.example.com/reset?t=2".to_string(),
                "Reset password".to_string(),
            ),
        ];
        let found = read(
            &mail(true),
            &text(
                "Reset your password",
                "This link expires in 2 hours.",
                &links,
            ),
            "m2",
        );
        assert_eq!(
            found[0].links.action.as_ref().map(HttpsUrl::host),
            Some("accounts.example.com")
        );
        let only_evil = &links[..1];
        let found = read(
            &mail(true),
            &text("Reset your password", "", only_evil),
            "m3",
        );
        assert!(matches!(found[0].kind, Kind::Link(_)));
        assert_eq!(found[0].links.action, None);
        assert!(read(&mail(false), &text("Reset your password", "", &links), "m4").is_empty());
    }

    #[test]
    fn a_sign_in_alert_names_the_device_and_the_place() {
        let body = "We noticed a new sign-in.\nDevice: Firefox on Linux\nLocation: Lisbon, Portugal\nTime: 30 Nov 2026, 11:58";
        let links = vec![(
            "https://example.com/security".to_string(),
            "Secure your account".to_string(),
        )];
        let found = read(
            &mail(true),
            &text("New sign-in to your account", body, &links),
            "m5",
        );
        let Kind::SignIn(alert) = &found[0].kind else {
            panic!("an alert")
        };
        assert_eq!(
            (alert.device.as_deref(), alert.place.as_deref()),
            (Some("Firefox on Linux"), Some("Lisbon, Portugal"))
        );
        assert!(found[0].links.action.is_some());
    }

    #[test]
    fn a_deadline_needs_a_cue_in_the_subject_and_a_date_ahead() {
        let found = read(
            &mail(true),
            &text("Final notice: respond by 15 December 2026", "", &[]),
            "m6",
        );
        let Kind::Deadline(d) = &found[0].kind else {
            panic!("a deadline")
        };
        assert_eq!(d.due.text(), "2026-12-15");
        assert!(
            read(
                &mail(true),
                &text("Final notice: respond by 15 December 2025", "", &[]),
                "m7"
            )
            .is_empty(),
            "a date in the past"
        );
        assert!(
            read(
                &mail(true),
                &text("Lunch on 15 December 2026", "", &[]),
                "m8"
            )
            .is_empty(),
            "no cue"
        );
        let unsigned = read(
            &mail(false),
            &text("Final notice: respond by 15 December 2026", "", &[]),
            "m9",
        );
        assert!(!unsigned[0].verified && unsigned[0].links.is_empty());
    }

    #[test]
    fn a_shops_offer_with_an_unsubscribe_header_is_no_account_mail() {
        let offer = Text {
            bulk: true,
            ..text(
                "Use code SAVE20 at checkout",
                "Use code SAVE20 at checkout today.",
                &[],
            )
        };
        assert!(read(&mail(true), &offer, "m").is_empty());
        let notice = Text {
            bulk: true,
            ..text("Deadline: order by 18 December 2026", "", &[])
        };
        assert!(read(&mail(true), &notice, "m").is_empty());
    }

    #[test]
    fn dates_read_in_six_languages_and_day_first() {
        let from = NaiveDate::from_ymd_opt(2026, 11, 30).unwrap();
        let want = NaiveDate::from_ymd_opt(2026, 12, 15);
        for text in [
            "2026-12-15",
            "15 December 2026",
            "December 15, 2026",
            "15/12/2026",
            "15 dezembro 2026",
            "15 diciembre 2026",
            "15 décembre 2026",
            "15 Dezember 2026",
            "15 dicembre 2026",
        ] {
            assert_eq!(find_date(text, from), want, "{text}");
        }
        assert_eq!(find_date("on 1 December 2030", from), None);
    }
}
