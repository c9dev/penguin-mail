//! Booking and account cards in the page: a stay, a flight, an order, a
//! train, a code and the rest of the fifteen kinds, drawn as the mockups
//! in `docs/superpowers/specs/cards-mockup/` draw them.
//!
//! The card is HTML, as the read receipt card is, so it scrolls with its
//! message, Tab walks its buttons in the page's order, a screen reader
//! meets it where it sits, and light and dark come from the page. A button
//! that stays in the app is a `mailrs:card/...` link the view intercepts;
//! one that leaves it is a plain `https` link. Mail cannot forge either
//! kind: the cleaner keeps only http, https, mailto, cid and data links,
//! and a body's shadow root cannot draw over the card.

use std::fmt::Write;

use chrono::{DateTime, Datelike, NaiveDate, NaiveDateTime};
use mailrs_domain::EpochMillis;
use mailrs_domain::booking::status::{LegStatus, Pill};
use mailrs_domain::booking::{
    Booking, Field, HttpsUrl, Kind, Leg, Money, Parcel, Purpose, Source, State, Step, Zoned,
    duration_minutes,
};
use mailrs_domain::translate::{date_locale, fill, fill_plural, gettext, pgettext};

use super::card_icons::ICONS;
use super::escape;
use crate::booking_words::money_text;
use crate::calendar_words::maps_url;
use crate::clock_format::time_text;

/// What a card needs to know besides the booking: the moment it is read.
#[derive(Debug, Clone, Copy)]
pub struct Ctx {
    pub now: EpochMillis,
    pub today: NaiveDate,
    /// Whether the page may load remote pictures. Until it may, the tile
    /// shows the kind's icon and an item shows an empty square.
    pub images: bool,
}

/// One booking to draw, and the id the store knows it by.
#[derive(Debug, Clone, PartialEq)]
pub struct Card {
    pub id: i64,
    pub booking: Booking,
    /// A boarding pass or ticket the message carries as a file: its
    /// message and the file's place among the attachments.
    pub file: Option<(String, usize)>,
    /// The version of the booking its calendar events were filed from, or
    /// `None` while no event is filed.
    pub synced: Option<i64>,
    /// The connection that read the mail for the assistant, named when it
    /// sends mail off this computer, so the card's footer can say so.
    pub reader: Option<String>,
    /// What later mail from the airline said of each leg, by leg key.
    pub status: Vec<(String, LegStatus)>,
}

impl Card {
    /// The words of the pill a later mail earned `leg`, if one did.
    fn leg_words(&self, leg: &Leg) -> Option<(Tone, String)> {
        let (_, status) = self.status.iter().find(|(key, _)| *key == leg.key())?;
        Some(match status.pill() {
            Pill::OnTime => (Tone::Ok, gettext("On time")),
            Pill::Delayed(minutes) => (
                Tone::Warn,
                fill(
                    &gettext("Delayed {minutes} min"),
                    &[("minutes", &minutes.to_string())],
                ),
            ),
            Pill::GateChanged => (Tone::Warn, gettext("Gate changed")),
        })
    }

    /// A later mail changed the booking since its events were filed.
    fn stale(&self) -> bool {
        let b = &self.booking;
        self.synced
            .is_some_and(|at| !b.before.is_empty() && b.version_at > at)
    }
}

/// What a button of a card asks the window to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    /// Put this text on the clipboard.
    Copy(String),
    /// Hide the card of booking `id`.
    Hide(i64),
    /// Hand the events of booking `id` to the calendar.
    Calendar(i64),
    /// Show the first filed event of booking `id` in the calendar.
    Show(i64),
    /// Take the filed events of booking `id` off the calendar.
    Remove(i64),
    /// Remind the person about booking `id` before its date.
    Remind(i64),
    /// Open the maps handler on the place of booking `id`.
    Directions(i64),
    /// Show the boarding pass code of booking `id`.
    Pass(i64),
    /// Open attachment `index` of a message with the desktop.
    File(String, usize),
    /// Say the assistant got booking `id` wrong.
    Report(i64),
}

/// The action a `mailrs:card/...` link asks for.
pub fn action_of(uri: &str) -> Option<Act> {
    let rest = uri.strip_prefix("mailrs:card/")?;
    let (verb, tail) = rest.split_once('/')?;
    let id = || tail.parse().ok();
    match verb {
        "copy" => Some(Act::Copy(decode(tail)?)),
        "hide" => Some(Act::Hide(id()?)),
        "calendar" => Some(Act::Calendar(id()?)),
        "show" => Some(Act::Show(id()?)),
        "remove" => Some(Act::Remove(id()?)),
        "remind" => Some(Act::Remind(id()?)),
        "directions" => Some(Act::Directions(id()?)),
        "pass" => Some(Act::Pass(id()?)),
        "report" => Some(Act::Report(id()?)),
        "file" => {
            let (index, message) = tail.split_once('/')?;
            Some(Act::File(decode(message)?, index.parse().ok()?))
        }
        _ => None,
    }
}

fn encode(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        match byte.is_ascii_alphanumeric() {
            true => out.push(byte as char),
            false => {
                let _ = write!(out, "%{byte:02X}");
            }
        }
    }
    out
}

fn decode(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' {
            let hex = std::str::from_utf8(bytes.get(at + 1..at + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            at += 3;
        } else {
            out.push(bytes[at]);
            at += 1;
        }
    }
    let text = String::from_utf8(out).ok()?;
    (!text.is_empty() && text.len() <= 256).then_some(text)
}

// ---- small pieces ----

fn svg(name: &str) -> String {
    let d = ICONS
        .iter()
        .find(|(n, _)| *n == name)
        .map_or("", |(_, d)| *d);
    format!("<svg class=\"i\" viewBox=\"0 0 16 16\" aria-hidden=\"true\"><path d=\"{d}\"/></svg>")
}

fn naive(z: &Zoned) -> Option<NaiveDateTime> {
    z.naive()
}

fn date_of(z: &Zoned) -> Option<NaiveDate> {
    naive(z).map(|n| n.date())
}

fn clock(z: &Zoned) -> Option<String> {
    let n = naive(z).filter(|_| !z.date_only)?;
    Some(time_text(n.time()))
}

fn loc(date: NaiveDate, pattern: &str) -> String {
    date.format_localized(pattern, date_locale()).to_string()
}

/// "Thursday 15 October".
fn long_day(date: NaiveDate) -> String {
    loc(date, &gettext("%A %-d %B"))
}

/// "15 Oct", "16" with its month beside it in the stay's blocks.
fn short_day(date: NaiveDate) -> String {
    loc(date, &gettext("%-d %b"))
}

fn weekday(date: NaiveDate) -> String {
    loc(date, "%A")
}

fn month(date: NaiveDate) -> String {
    loc(date, "%B")
}

fn minutes_text(minutes: i64) -> String {
    let (h, m) = (minutes / 60, minutes % 60);
    match (h, m) {
        (0, m) => fill(&gettext("{minutes} min"), &[("minutes", &m.to_string())]),
        (h, 0) => fill(&gettext("{hours} h"), &[("hours", &h.to_string())]),
        (h, m) => fill(
            &gettext("{hours} h {minutes} min"),
            &[("hours", &h.to_string()), ("minutes", &format!("{m:02}"))],
        ),
    }
}

fn plural(one: &str, many: &str, n: usize) -> String {
    fill_plural(one, many, n, &[("count", &n.to_string())])
}

fn days_between(from: NaiveDate, to: NaiveDate) -> i64 {
    (to - from).num_days()
}

// ---- parts of a card ----

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tone {
    Ok,
    Warn,
    Bad,
}

impl Tone {
    fn class(self) -> &'static str {
        match self {
            Tone::Ok => "ok",
            Tone::Warn => "warn",
            Tone::Bad => "bad",
        }
    }
}

fn status(tone: Tone, label: &str) -> String {
    format!(
        "<span class=\"bs {}\" role=\"status\"><i aria-hidden=\"true\"></i>{}</span>",
        tone.class(),
        escape(label)
    )
}

struct Head {
    glyph: &'static str,
    /// A picture for the tile, set only when the page may load it.
    image: Option<String>,
    title: String,
    sub: String,
    right: String,
}

/// A remote picture, which the page's policy loads only when the person
/// allowed it; the caller checks that first. It tells the sender nothing
/// about where it was read.
fn picture(url: &str) -> String {
    format!(
        "<img src=\"{}\" alt=\"\" referrerpolicy=\"no-referrer\" loading=\"lazy\">",
        escape(url)
    )
}

fn head(h: &Head) -> String {
    format!(
        "<div class=\"bh\"><span class=\"bt{}\" aria-hidden=\"true\">{}</span>\
         <div class=\"bw\"><h3 class=\"bti\">{}</h3><p class=\"bsub\">{}</p></div>\
         <div class=\"br\">{}</div></div>",
        if h.image.is_some() { " img" } else { "" },
        h.image.as_deref().map_or_else(
            || svg(h.glyph).replacen(
                "class=\"i\"",
                if h.glyph == "plane" {
                    "class=\"i f\""
                } else {
                    "class=\"i\""
                },
                1
            ),
            picture
        ),
        escape(&h.title),
        h.sub,
        h.right
    )
}

/// The copy button of a value.
fn copy(text: &str, what: &str) -> String {
    format!(
        "<a class=\"bcp\" role=\"button\" href=\"mailrs:card/copy/{}\" aria-label=\"{}\" title=\"{}\">{}</a>",
        encode(text),
        escape(what),
        escape(what),
        svg("copy")
    )
}

/// A cell of the facts strip: a caption, a value, and a copy button.
struct Fact {
    label: String,
    value: String,
    /// Already-escaped HTML for the value, for a changed one.
    html: Option<String>,
    mono: bool,
    copy: Option<String>,
}

fn fact(label: &str, value: impl Into<String>) -> Fact {
    Fact {
        label: label.to_string(),
        value: value.into(),
        html: None,
        mono: false,
        copy: None,
    }
}

impl Fact {
    fn code(mut self, what: String) -> Fact {
        self.mono = true;
        self.copy = Some(what);
        self
    }
}

fn facts(cells: Vec<Fact>) -> String {
    if cells.is_empty() {
        return String::new();
    }
    let mut out = String::from("<dl class=\"bf\">");
    for cell in cells {
        let value = cell.html.unwrap_or_else(|| escape(&cell.value));
        let _ = write!(
            out,
            "<div class=\"bfc\"><dt>{}</dt><dd class=\"{}\">{}{}</dd></div>",
            escape(&cell.label),
            if cell.mono { "num" } else { "" },
            value,
            cell.copy
                .map(|what| copy(&cell.value, &what))
                .unwrap_or_default()
        );
    }
    out.push_str("</dl>");
    out
}

/// A block of the hero row: a caption, a big value and up to two lines.
struct Hero {
    label: String,
    big: String,
    lines: Vec<String>,
}

fn hero(label: &str, big: impl Into<String>, lines: &[&str]) -> Hero {
    Hero {
        label: label.to_string(),
        big: big.into(),
        lines: lines
            .iter()
            .filter(|l| !l.is_empty())
            .map(|l| l.to_string())
            .collect(),
    }
}

fn heroes(cells: Vec<Hero>, small: bool) -> String {
    let mut out = format!(
        "<div class=\"bg n{}{}\">",
        cells.len(),
        if small { " sm" } else { "" }
    );
    for cell in cells {
        let _ = write!(
            out,
            "<div class=\"bx\"><span class=\"bl\">{}</span><span class=\"bn num\">{}</span>",
            escape(&cell.label),
            escape(&cell.big)
        );
        for (at, line) in cell.lines.iter().enumerate() {
            let _ = write!(
                out,
                "<span class=\"{}\">{}</span>",
                if at == 0 { "b1" } else { "b2" },
                escape(line)
            );
        }
        out.push_str("</div>");
    }
    out.push_str("</div>");
    out
}

fn strip(tone: Tone, lead: &str, rest: &str) -> String {
    format!(
        "<p class=\"bst {}\"><b>{}</b> {}</p>",
        tone.class(),
        escape(lead),
        escape(rest)
    )
}

fn place_line(address: &str, link: bool) -> String {
    // A cancelled stay has nowhere left to go, so its map link goes.
    let open = if link {
        format!(
            "<a href=\"{}\">{}</a>",
            escape(&maps_url(address)),
            escape(&gettext("Open Map"))
        )
    } else {
        String::new()
    };
    format!(
        "<div class=\"bpl\">{}<span>{}</span>{open}</div>",
        svg("pin"),
        escape(address)
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Look {
    Primary,
    Plain,
}

/// A pill that stays in the app.
fn app_pill(label: &str, icon: &str, uri: &str, look: Look) -> String {
    format!(
        "<a class=\"bp{}\" role=\"button\" href=\"{}\">{}<span>{}</span></a>",
        if look == Look::Primary { " pr" } else { "" },
        escape(uri),
        svg(icon),
        escape(label)
    )
}

/// The calendar pill of a card: Update Calendar when a later mail changed
/// a booking whose events are filed (always the filled one), Show in
/// Calendar once they are, Add to Calendar before. Update and Add both
/// press `calendar`; the window files under the same UIDs either way.
fn calendar_pill(card: &Card, look: Look) -> String {
    let (label, verb) = match (card.synced, card.stale()) {
        (Some(_), true) => (gettext("Update Calendar"), "calendar"),
        (Some(_), false) => (gettext("Show in Calendar"), "show"),
        (None, _) => (gettext("Add to Calendar"), "calendar"),
    };
    let look = if card.stale() { Look::Primary } else { look };
    app_pill(
        &label,
        "calendar",
        &format!("mailrs:card/{verb}/{}", card.id),
        look,
    )
}

/// A pill that leaves the app, with the arrow after its label and the
/// host it opens as its tooltip, so the reader sees where it goes.
fn out_pill(label: &str, icon: Option<&str>, url: &HttpsUrl, look: Look) -> String {
    format!(
        "<a class=\"bp{}\" role=\"button\" href=\"{}\" title=\"{}\">{}<span>{}</span>{}</a>",
        if look == Look::Primary { " pr" } else { "" },
        escape(url.as_str()),
        escape(url.host()),
        icon.map(svg).unwrap_or_default(),
        escape(label),
        svg("external")
    )
}

fn actions(pills: Vec<String>, note: Option<String>) -> String {
    if pills.is_empty() && note.is_none() {
        return String::new();
    }
    format!(
        "<div class=\"ba\">{}{}</div>",
        pills.concat(),
        note.map(|n| format!("<span class=\"bnote\">{}</span>", escape(&n)))
            .unwrap_or_default()
    )
}

// ---- change marks ----

/// What the field held before the last version, for a part of the booking.
fn was<'a>(b: &'a Booking, part: &str, field: Field) -> Option<&'a str> {
    b.before
        .iter()
        .find(|c| c.part == part && c.field == field)
        .map(|c| c.was.as_str())
}

/// A value with its old one beside it, struck, in the warning colour.
fn changed_value(now: &str, old: Option<&str>, was_word: bool) -> Option<String> {
    let old = old?;
    Some(if was_word {
        format!(
            "<span class=\"chg\">{}</span><span class=\"was\">{}</span>",
            escape(now),
            escape(&fill(&gettext("was {value}"), &[("value", old)]))
        )
    } else {
        format!(
            "<s class=\"old\">{}</s><span class=\"chg\">{}</span>",
            escape(old),
            escape(now)
        )
    })
}

/// The clock part of a stored change such as `2026-10-15 07:05`.
fn old_clock(text: &str) -> Option<String> {
    let n = NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M").ok()?;
    Some(time_text(n.time()))
}

// ---- routes ----

struct End {
    code: String,
    time: String,
    old_time: Option<String>,
    caption: String,
}

fn route(from: &End, to: &End, middle: &str, note: &str, glyph: &str, size: &str) -> String {
    let end = |e: &End, right: bool| {
        let time = match &e.old_time {
            Some(old) => format!(
                "<span class=\"rtc\"><s class=\"old\">{}</s><span class=\"chg num\">{}</span></span>",
                escape(old),
                escape(&e.time)
            ),
            None => format!("<span class=\"rtm num\">{}</span>", escape(&e.time)),
        };
        format!(
            "<div class=\"re{}\"><b class=\"rc\">{}</b>{}<span class=\"rcy\">{}</span></div>",
            if right { " rr" } else { "" },
            escape(&e.code),
            time,
            escape(&e.caption)
        )
    };
    format!(
        "<div class=\"rt {}\">{}<div class=\"rm\"><span class=\"rd\">{}</span>\
         <div class=\"rl\" aria-hidden=\"true\"><i class=\"o\"></i><u></u>{}<s></s><i class=\"f\"></i></div>\
         <span class=\"rn\">{}</span></div>{}</div>",
        size,
        end(from, false),
        escape(middle),
        svg(glyph),
        escape(note),
        end(to, true)
    )
}

fn city_time(leg_city: &Option<String>, code: &str) -> String {
    match leg_city {
        Some(city) => fill(&gettext("{city} time"), &[("city", city)]),
        None => fill(&gettext("{code} time"), &[("code", code)]),
    }
}

fn leg_route(b: &Booking, leg: &Leg, size: &str) -> String {
    let part = leg.key();
    let old = was(b, &part, Field::Start).and_then(old_clock);
    let old_arrival = was(b, &part, Field::End).and_then(old_clock);
    let from = End {
        code: leg.from.code.clone(),
        time: clock(&leg.departs).unwrap_or_default(),
        old_time: old,
        caption: city_time(&leg.from.city, &leg.from.code),
    };
    let to = End {
        code: leg.to.code.clone(),
        time: leg.arrives.as_ref().and_then(clock).unwrap_or_default(),
        old_time: old_arrival,
        caption: city_time(&leg.to.city, &leg.to.code),
    };
    let duration = leg
        .arrives
        .as_ref()
        .and_then(|a| duration_minutes(&leg.departs, a))
        .map(minutes_text)
        .unwrap_or_default();
    route(&from, &to, &duration, &gettext("Direct"), "plane", size)
}

// ---- the cards ----

fn kind_class(kind: &Kind) -> &'static str {
    match kind {
        Kind::Stay(_) => "stay",
        Kind::Flight(_) => "flight",
        Kind::Order(_) => "order",
        Kind::Journey(_) | Kind::RentalCar(_) | Kind::Ride(_) => "transport",
        Kind::Table(_) => "table",
        Kind::Ticket(_) => "ticket",
        Kind::Appointment(_) => "appointment",
        Kind::Bill(_) | Kind::Subscription(_) => "money",
        Kind::Code(_) | Kind::SignIn(_) | Kind::Link(_) => "security",
        Kind::Deadline(_) => "deadline",
    }
}

fn state_status(b: &Booking) -> String {
    match b.state {
        State::Confirmed => status(Tone::Ok, &gettext("Confirmed")),
        State::Pending => status(Tone::Warn, &gettext("Pending")),
        State::Cancelled { .. } => status(Tone::Bad, &gettext("Cancelled")),
    }
}

fn cancelled_strip(b: &Booking, rest: &str) -> String {
    match b.state {
        State::Cancelled { on } => {
            let date = DateTime::from_timestamp(on / 1000, 0)
                .map(|d| long_day(d.date_naive()))
                .unwrap_or_default();
            strip(
                Tone::Bad,
                &fill(&gettext("Cancelled on {date}."), &[("date", &date)]),
                rest,
            )
        }
        _ => String::new(),
    }
}

fn changed_line(b: &Booking, ctx: &Ctx) -> String {
    let _ = ctx;
    if b.before.is_empty() || b.state.cancelled() {
        return String::new();
    }
    let date = DateTime::from_timestamp(b.version_at / 1000, 0)
        .map(|d| long_day(d.date_naive()))
        .unwrap_or_default();
    format!(
        "<span class=\"chd\">{}</span>",
        escape(&fill(&gettext("Changed on {date}"), &[("date", &date)]))
    )
}

fn reference(b: &Booking) -> Option<&str> {
    b.key.given()
}

fn stay(card: &Card, ctx: &Ctx, s: &mailrs_domain::booking::Stay) -> String {
    let b = &card.booking;
    let cancelled = b.state.cancelled();
    let sub = s
        .place
        .address
        .clone()
        .map(|a| format!("{} · {}", escape(&gettext("Hotel booking")), escape(&a)))
        .unwrap_or_else(|| escape(&gettext("Hotel booking")));
    let mut out = head(&Head {
        glyph: "bed",
        image: s
            .image
            .as_ref()
            .filter(|_| ctx.images)
            .map(|u| u.as_str().to_string()),
        title: s.place.name.clone(),
        sub: format!("{sub}{}", changed_line(b, ctx)),
        right: state_status(b),
    });
    out.push_str(&cancelled_strip(
        b,
        &gettext("The nights below are free again."),
    ));
    let block = |label: String, z: &Option<Zoned>, word: String, field: Field| {
        let Some(z) = z else { return String::new() };
        let Some(d) = date_of(z) else {
            return String::new();
        };
        let when = clock(z)
            .map(|t| fill(&word, &[("time", &t)]))
            .unwrap_or_default();
        let old = was(b, "", field).and_then(|w| {
            NaiveDateTime::parse_from_str(w, "%Y-%m-%d %H:%M")
                .map(|n| n.date())
                .or_else(|_| NaiveDate::parse_from_str(w, "%Y-%m-%d"))
                .ok()
        });
        let old = old
            .filter(|o| *o != d)
            .map(|o| format!("<s class=\"old\">{}</s>", escape(&short_day(o))))
            .unwrap_or_default();
        format!(
            "<div class=\"bd\"><span class=\"bdh\"><span class=\"bl\">{}</span><span class=\"bwh\">{}</span></span>\
             <span class=\"bdn num\">{}</span><span class=\"bdm\"><b>{}</b><em>{}</em>{}</span></div>",
            escape(&label),
            escape(&when),
            d.day(),
            escape(&month(d)),
            escape(&weekday(d)),
            old
        )
    };
    let nights = match (
        s.check_in.as_ref().and_then(date_of),
        s.check_out.as_ref().and_then(date_of),
    ) {
        (Some(a), Some(z)) if z > a => Some(days_between(a, z) as usize),
        _ => None,
    };
    let nights = nights.map_or_else(String::new, |n| {
        plural("{count} night", "{count} nights", n)
    });
    // A long word for nights, as in Greek, leaves the two dates too little
    // room side by side, so they stack sooner.
    let long = if nights.chars().count() > 12 {
        " far"
    } else {
        ""
    };
    let _ = write!(
        out,
        "<div class=\"bds{long}\">{}<span class=\"bnt\">{}{}</span>{}</div>",
        block(
            gettext("Check-in"),
            &s.check_in,
            gettext("from {time}"),
            Field::Start
        ),
        svg("moon"),
        escape(&nights),
        block(
            gettext("Check-out"),
            &s.check_out,
            gettext("until {time}"),
            Field::End
        ),
    );
    if let Some(address) = &s.place.address {
        out.push_str(&place_line(address, !cancelled));
    }
    let mut cells = Vec::new();
    if let Some(code) = reference(b) {
        cells.push(fact(&gettext("Confirmation"), code).code(gettext("Copy confirmation number")));
    }
    let guests = [
        s.adults
            .map(|n| plural("{count} adult", "{count} adults", n.into())),
        s.children
            .map(|n| plural("{count} child", "{count} children", n.into())),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(", ");
    if !guests.is_empty() {
        cells.push(fact(&pgettext("a hotel stay", "Guests"), guests));
    }
    if !s.rooms.is_empty() {
        let value = s.rooms.join(", ");
        let mut room = fact(&gettext("Room"), value.clone());
        room.html = changed_value(&value, was(b, "", Field::Room), true);
        cells.push(room);
    }
    out.push_str(&facts(cells));
    if !cancelled {
        let mut pills = vec![calendar_pill(card, Look::Primary)];
        if s.place.address.is_some() || s.place.geo.is_some() {
            pills.push(app_pill(
                &gettext("Directions"),
                "route",
                &format!("mailrs:card/directions/{}", card.id),
                Look::Plain,
            ));
        }
        if let Some(url) = &b.links.manage {
            pills.push(out_pill(&gettext("Manage Booking"), None, url, Look::Plain));
        }
        out.push_str(&actions(pills, None));
    }
    out
}

fn flight(card: &Card, ctx: &Ctx, trip: &mailrs_domain::booking::Trip) -> String {
    let b = &card.booking;
    let cancelled = b.state.cancelled();
    let Some(first) = trip.legs.first() else {
        return String::new();
    };
    let several = trip.legs.len() > 1;
    let code = reference(b).map(str::to_string);
    let mut out = String::new();
    if several {
        let dates = format!(
            "{} · {}",
            first
                .departs
                .naive()
                .map(|n| short_day(n.date()))
                .unwrap_or_default(),
            trip.legs
                .last()
                .and_then(|l| l.departs.naive())
                .map(|n| short_day(n.date()))
                .unwrap_or_default()
        );
        let sub = [gettext("Trip"), dates].join(" · ");
        let right = match &code {
            Some(code) => format!(
                "<div class=\"bcode\"><span class=\"bl\">{}</span><span class=\"num\">{}</span>{}</div>",
                escape(&gettext("Booking")),
                escape(code),
                copy(code, &gettext("Copy booking code"))
            ),
            None => state_status(b),
        };
        out.push_str(&head(&Head {
            glyph: "plane",
            image: None,
            title: first
                .airline
                .clone()
                .unwrap_or_else(|| first.number.clone()),
            sub: format!("{}{}", escape(&sub), changed_line(b, ctx)),
            right,
        }));
    } else {
        let asked = b.source == Source::Assistant;
        // The assistant's card names the route where the markup's names the
        // cabin, since a mail without markup seldom gives one.
        let route = match (&first.from.city, &first.to.city) {
            (Some(from), Some(to)) if asked => Some(fill(
                &gettext("{from} to {to}"),
                &[("from", from), ("to", to)],
            )),
            _ => None,
        };
        let sub = [
            date_of(&first.departs).map(long_day),
            first.cabin.clone(),
            route,
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
        // "U2 7613", not "U27613": a code that ends in a digit needs its gap.
        let number = match (&first.airline_code, asked) {
            (Some(code), true) => first
                .number
                .strip_prefix(code.as_str())
                .map_or(first.number.clone(), |digits| format!("{code} {digits}")),
            _ => first.number.clone(),
        };
        out.push_str(&head(&Head {
            glyph: "plane",
            image: None,
            title: [first.airline.clone(), Some(number)]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" "),
            sub: format!("{}{}", escape(&sub), changed_line(b, ctx)),
            right: match card.leg_words(first).filter(|_| !cancelled) {
                Some((tone, words)) => status(tone, &words),
                None => state_status(b),
            },
        }));
    }
    out.push_str(&cancelled_strip(b, ""));
    if several {
        for (at, leg) in trip.legs.iter().enumerate() {
            let caption = {
                let place = if at == 0 {
                    gettext("Outbound")
                } else if at + 1 == trip.legs.len() {
                    gettext("Return")
                } else {
                    fill(
                        &gettext("Flight {number}"),
                        &[("number", &(at + 1).to_string())],
                    )
                };
                [
                    place,
                    date_of(&leg.departs).map(long_day).unwrap_or_default(),
                    leg.number.clone(),
                ]
                .join(" · ")
            };
            let part = leg.key();
            let mut details = Vec::new();
            if let Some(t) = &leg.terminal {
                details.push(fill(&gettext("Terminal {terminal}"), &[("terminal", t)]));
            }
            let gate = leg.gate.as_ref().map(|g| {
                let line = fill(&gettext("Gate {gate}"), &[("gate", g)]);
                match was(b, &part, Field::Gate) {
                    Some(old) => format!(
                        "{}<span class=\"chg\">{}</span>,<span class=\"was\">{}</span>",
                        escape(&line.replace(g, "")),
                        escape(g),
                        escape(&fill(&gettext("was {value}"), &[("value", old)]))
                    ),
                    None => escape(&line),
                }
            });
            let mut line: Vec<String> = details.iter().map(|d| escape(d)).collect();
            line.extend(gate);
            if let Some(seat) = &leg.seat {
                line.push(escape(&fill(&gettext("Seat {seat}"), &[("seat", seat)])));
            }
            let pill = match (cancelled, card.leg_words(leg)) {
                (true, _) => status(Tone::Bad, &gettext("Cancelled")),
                (false, Some((tone, words))) => status(tone, &words),
                (false, None) => String::new(),
            };
            let _ = write!(
                out,
                "<section class=\"bleg\"><div class=\"blh\"><p class=\"bl\">{}</p>{pill}</div>{}<p class=\"bdet\">{}</p></section>",
                escape(&caption),
                leg_route(b, leg, "s28"),
                line.join("  ·  ")
            );
        }
    } else {
        out.push_str(&leg_route(b, first, ""));
        let mut cells = Vec::new();
        // The assistant's card leads with the booking code and shows what
        // the mail said of the passenger and the bags, then the rest.
        let asked = b.source == Source::Assistant;
        if asked {
            if let Some(code) = &code {
                cells.push(
                    fact(&gettext("Booking"), code.clone()).code(gettext("Copy booking code")),
                );
            }
            if let Some(name) = &trip.passenger {
                cells.push(fact(&gettext("Passenger"), name.clone()));
            }
        }
        if let Some(t) = &first.terminal {
            cells.push(fact(&gettext("Terminal"), t.clone()));
        }
        if let Some(g) = &first.gate {
            let mut cell = fact(&gettext("Gate"), g.clone());
            cell.html = changed_value(g, was(b, &first.key(), Field::Gate), true);
            cells.push(cell);
        }
        if let Some(s) = &first.seat {
            let mut cell = fact(&gettext("Seat"), s.clone());
            cell.mono = true;
            cells.push(cell);
        }
        if asked {
            if let Some(bags) = &first.baggage {
                cells.push(fact(&gettext("Bags"), bags.clone()));
            }
        } else if let Some(code) = &code {
            cells.push(fact(&gettext("Booking"), code.clone()).code(gettext("Copy booking code")));
        }
        out.push_str(&facts(cells));
    }
    if !cancelled {
        let departed = first.departs.at.is_some_and(|at| at < ctx.now);
        let hours_to = first.departs.at.map(|at| (at - ctx.now) / 3_600_000);
        let open = hours_to.is_some_and(|h| (0..=24).contains(&h));
        let mut pills = Vec::new();
        if let (Some(url), false) = (&b.links.check_in, departed) {
            // The drawing gives Check In no arrow, though it leaves the app.
            let mut pill = out_pill(
                &gettext("Check In"),
                Some("checkin"),
                url,
                if open && !card.stale() {
                    Look::Primary
                } else {
                    Look::Plain
                },
            )
            .replace(&svg("external"), "");
            if !open {
                pill = pill.replacen("class=\"bp\"", "class=\"bp dim\"", 1);
            }
            pills.push(pill);
        }
        let events = calendar_pill(
            card,
            // The calendar pill is the filled one until check-in opens.
            if pills.is_empty() || !open {
                Look::Primary
            } else {
                Look::Plain
            },
        );
        // Update Calendar is the filled pill, so it leads the row.
        match card.stale() {
            true => pills.insert(0, events),
            false => pills.push(events),
        }
        // A code the mail carries opens in the app; a file it attaches
        // opens with the desktop. Once the last flight has left, neither
        // is any use.
        let gone = trip
            .legs
            .last()
            .and_then(|l| l.departs.at)
            .is_some_and(|at| at < ctx.now);
        if !gone {
            let pass = if trip.legs.iter().any(|l| l.qr_data().is_some()) {
                Some(format!("mailrs:card/pass/{}", card.id))
            } else {
                card.file
                    .as_ref()
                    .map(|(message, index)| format!("mailrs:card/file/{index}/{}", encode(message)))
            };
            if let Some(uri) = pass {
                pills.push(app_pill(
                    &gettext("Boarding Pass"),
                    "ticket",
                    &uri,
                    Look::Plain,
                ));
            }
        }
        // The assistant's card offers Manage Booking beside the calendar.
        if let (Some(url), true, false) = (&b.links.manage, b.source == Source::Assistant, gone) {
            pills.push(out_pill(&gettext("Manage Booking"), None, url, Look::Plain));
        }
        // With no check-in link the assistant found, there is no check-in
        // to say anything about.
        let note = if several {
            Some(gettext("Adds both flights"))
        } else if departed || (b.source == Source::Assistant && b.links.check_in.is_none()) {
            None
        } else if open {
            Some(gettext("Check-in is open"))
        } else {
            first.departs.at.and_then(|at| {
                let opens = DateTime::from_timestamp((at - 24 * 3_600_000) / 1000, 0)?;
                let local = opens.with_timezone(&chrono::Local);
                Some(fill(
                    &gettext("Check-in opens by {when}"),
                    &[(
                        "when",
                        &format!(
                            "{} {}",
                            weekday(local.date_naive()),
                            time_text(local.time())
                        ),
                    )],
                ))
            })
        };
        out.push_str(&actions(pills, note));
    }
    out
}

fn money_cell(m: &Money) -> String {
    money_text(m)
}

fn step_name(step: Step) -> String {
    match step {
        Step::Ordered => gettext("Ordered"),
        Step::Shipped => gettext("Shipped"),
        Step::OutForDelivery => gettext("Out for delivery"),
        Step::ReadyForPickup => gettext("Ready for pickup"),
        Step::Delivered => gettext("Delivered"),
    }
}

/// When a step was reached: "Today, 08:40" for today's, else "Tue 13".
fn step_when(ms: i64, ctx: &Ctx) -> String {
    let Some(at) = DateTime::from_timestamp(ms / 1000, 0) else {
        return String::new();
    };
    let local = at.with_timezone(&chrono::Local);
    if local.date_naive() == ctx.today {
        return fill(
            &gettext("Today, {time}"),
            &[("time", &time_text(local.time()))],
        );
    }
    loc(local.date_naive(), &gettext("%a %-d"))
}

fn track(parcel: &Parcel, ctx: &Ctx, placed: Option<NaiveDate>) -> String {
    let steps = [
        Step::Ordered,
        Step::Shipped,
        if parcel.step == Step::ReadyForPickup {
            Step::ReadyForPickup
        } else {
            Step::OutForDelivery
        },
        Step::Delivered,
    ];
    let current = steps.iter().position(|s| *s == parcel.step).unwrap_or(0);
    let lead = match (&parcel.until, parcel.step) {
        (_, Step::Delivered) => gettext("Delivered"),
        (Some(until), _) => {
            let when = match date_of(until) {
                Some(d) if d == ctx.today => gettext("today"),
                Some(d) if days_between(ctx.today, d) == 1 => gettext("tomorrow"),
                Some(d) => long_day(d),
                None => String::new(),
            };
            let by = clock(until)
                .map(|t| format!(" {}", fill(&gettext("by {time}"), &[("time", &t)])))
                .unwrap_or_default();
            format!(
                "<b>{}</b>{}",
                escape(&fill(&gettext("Arrives {when}"), &[("when", &when)])),
                escape(&by)
            )
        }
        _ => String::new(),
    };
    let lead = if lead.starts_with('<') {
        lead
    } else {
        format!("<b>{}</b>", escape(&lead))
    };
    let carrier = [parcel.carrier.clone(), parcel.tracking.clone()]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
    let mut out = format!(
        "<div class=\"btr\"><div class=\"btl\"><span>{lead}</span><span class=\"bdim\">{}{}</span></div><ol class=\"bsteps\" style=\"--done:{current}\">",
        if carrier.is_empty() {
            String::new()
        } else {
            svg("truck")
        },
        escape(&carrier)
    );
    for (at, step) in steps.iter().enumerate() {
        let class = match at.cmp(&current) {
            std::cmp::Ordering::Less => "done",
            std::cmp::Ordering::Equal => "now",
            std::cmp::Ordering::Greater => "",
        };
        let when = parcel
            .steps
            .iter()
            .find(|(s, _)| s == step)
            .map(|(_, ms)| step_when(*ms, ctx))
            // The first step is when the order was placed, even before any
            // parcel was announced.
            .or_else(|| {
                (*step == Step::Ordered)
                    .then(|| placed.map(|d| loc(d, &gettext("%a %-d"))))
                    .flatten()
            })
            .unwrap_or_default();
        let name = step_name(*step);
        let _ = write!(
            out,
            "<li class=\"{class}\" style=\"--k:{at}\" aria-label=\"{}\"><i aria-hidden=\"true\">{}</i><b>{}</b><span class=\"num\">{}</span></li>",
            escape(&if when.is_empty() {
                name.clone()
            } else {
                format!("{name}, {when}")
            }),
            if class == "done" {
                svg("check")
            } else {
                String::new()
            },
            escape(&name),
            escape(&when)
        );
    }
    out.push_str("</ol></div>");
    out
}

/// The order sentence with its number in bold, in whatever place the
/// language puts it. Eight languages write "#{number}" and ten write
/// "n.º {number}" or "Nr. {number}", so the bold takes the `#` along only
/// when the sentence has one.
fn order_number(sentence: &str, number: &str) -> String {
    let bold = |text: String| format!("<b class=\"num\">{text}</b>");
    let said = escape(&fill(sentence, &[("number", "\u{1}")]));
    let number = escape(number);
    match said.contains("#\u{1}") {
        true => said.replace("#\u{1}", &bold(format!("#{number}"))),
        false => said.replace('\u{1}', &bold(number)),
    }
}

fn order(card: &Card, ctx: &Ctx, o: &mailrs_domain::booking::Order) -> String {
    let b = &card.booking;
    let sub = {
        let mut parts = Vec::new();
        if let Some(n) = &o.number {
            parts.push(order_number(&gettext("Order #{number}"), n));
        }
        if let Some(d) = o.placed.as_ref().and_then(date_of) {
            parts.push(escape(&fill(
                &gettext("Placed {date}"),
                &[("date", &long_day(d))],
            )));
        }
        parts.join("  ·  ")
    };
    let items = o.items.len() + o.more as usize;
    let right = format!(
        "<div class=\"btot\"><b class=\"num\">{}</b><span>{}</span></div>",
        escape(&o.total.as_ref().map(money_cell).unwrap_or_default()),
        // A reader that found no items says nothing about them, not "0 items".
        if items == 0 {
            String::new()
        } else {
            escape(&plural("{count} item", "{count} items", items))
        }
    );
    let mut out = head(&Head {
        glyph: "box",
        image: o
            .logo
            .as_ref()
            .filter(|_| ctx.images)
            .map(|u| u.as_str().to_string()),
        title: o.shop.clone(),
        sub: format!("{sub}{}", changed_line(b, ctx)),
        right,
    });
    out.push_str(&cancelled_strip(b, ""));
    // With no picture to show, the rows have no thumbnail at all: an empty
    // box says nothing. Once one row has a picture, the others get a symbol.
    let pictures: Vec<Option<String>> = o
        .items
        .iter()
        .take(3)
        .map(|i| {
            i.image
                .as_ref()
                .filter(|_| ctx.images)
                .map(|u| picture(u.as_str()))
        })
        .collect();
    let thumbs = pictures.iter().any(Option::is_some);
    let _ = write!(out, "<ul class=\"bit{}\">", if thumbs { "" } else { " nt" });
    for (item, picture) in o.items.iter().take(3).zip(pictures) {
        let thumb = match (thumbs, picture) {
            (false, _) => String::new(),
            (true, Some(img)) => format!("<span class=\"bth\" aria-hidden=\"true\">{img}</span>"),
            (true, None) => format!(
                "<span class=\"bth\" aria-hidden=\"true\">{}</span>",
                svg("box")
            ),
        };
        let _ = write!(
            out,
            "<li>{thumb}<span class=\"bin\"><b>{}</b><span>{}</span></span><span class=\"num bip\">{}</span></li>",
            escape(&item.name),
            escape(&fill(
                &gettext("Qty {count}"),
                &[("count", &item.quantity.to_string())]
            )),
            escape(&item.price.as_ref().map(money_cell).unwrap_or_default())
        );
    }
    out.push_str("</ul>");
    let rest = items.saturating_sub(3);
    if rest > 0 {
        let _ = write!(
            out,
            "<p class=\"bmore{}\">{}</p>",
            if thumbs { "" } else { " nt" },
            escape(&plural("and {count} more", "and {count} more", rest))
        );
    }
    let cancelled = b.state.cancelled();
    if !cancelled {
        for parcel in &o.parcels {
            out.push_str(&track(parcel, ctx, o.placed.as_ref().and_then(date_of)));
        }
        if o.parcels.is_empty() {
            out.push_str(&track(
                &Parcel {
                    carrier: None,
                    tracking: None,
                    from: None,
                    until: None,
                    track: None,
                    step: Step::Ordered,
                    steps: vec![],
                },
                ctx,
                o.placed.as_ref().and_then(date_of),
            ));
        }
        let mut pills = Vec::new();
        if let Some(url) = b
            .links
            .track
            .as_ref()
            .or_else(|| o.parcels.iter().find_map(|p| p.track.as_ref()))
        {
            // As drawn, Track Parcel has no arrow.
            pills.push(
                out_pill(&gettext("Track Parcel"), Some("truck"), url, Look::Primary)
                    .replace(&svg("external"), ""),
            );
        }
        if let Some(url) = &b.links.order {
            pills.push(out_pill(
                &gettext("View Order"),
                Some("receipt"),
                url,
                if pills.is_empty() {
                    Look::Primary
                } else {
                    Look::Plain
                },
            ));
        }
        out.push_str(&actions(pills, None));
    }
    out
}

fn transport_title(h: &mailrs_domain::booking::Hop) -> String {
    [h.carrier.clone(), h.number.clone()]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" ")
}

fn hop_route(h: &mailrs_domain::booking::Hop, single: bool) -> String {
    let from = End {
        code: h.from.name.clone(),
        time: clock(&h.departs).unwrap_or_default(),
        old_time: None,
        caption: h
            .platform
            .as_ref()
            .map(|p| fill(&gettext("Platform {platform}"), &[("platform", p)]))
            .unwrap_or_default(),
    };
    let to = End {
        code: h.to.name.clone(),
        time: h.arrives.as_ref().and_then(clock).unwrap_or_default(),
        old_time: None,
        caption: String::new(),
    };
    let duration = h
        .arrives
        .as_ref()
        .and_then(|a| duration_minutes(&h.departs, a))
        .map(minutes_text)
        .unwrap_or_default();
    route(
        &from,
        &to,
        &duration,
        &if single {
            gettext("Direct")
        } else {
            String::new()
        },
        "train",
        if single { "s26" } else { "s24" },
    )
}

fn journey(card: &Card, ctx: &Ctx, j: &mailrs_domain::booking::Journey) -> String {
    let b = &card.booking;
    let Some(first) = j.hops.first() else {
        return String::new();
    };
    let several = j.hops.len() > 1;
    let mut out = String::new();
    if several {
        let title = {
            let mut names: Vec<String> = Vec::new();
            for (at, hop) in j.hops.iter().enumerate() {
                // A second train of the same carrier is named by its number.
                let same = at > 0 && hop.carrier == j.hops[at - 1].carrier;
                names.push(match (same, &hop.number) {
                    (true, Some(number)) => number.clone(),
                    _ => transport_title(hop),
                });
            }
            match names.as_slice() {
                [first, second] => fill(
                    &gettext("{first} and {second}"),
                    &[("first", first), ("second", second)],
                ),
                _ => names.join(", "),
            }
        };
        let total = match (
            first.departs.at,
            j.hops
                .last()
                .and_then(|h| h.arrives.as_ref())
                .and_then(|a| a.at),
        ) {
            (Some(a), Some(z)) if z > a => Some(minutes_text((z - a) / 60_000)),
            _ => None,
        };
        let sub = [
            date_of(&first.departs).map(long_day),
            Some(plural(
                "{count} change",
                "{count} changes",
                j.hops.len() - 1,
            )),
            total,
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
        let right = match reference(b) {
            Some(code) => format!(
                "<div class=\"bcode\"><span class=\"bl\">{}</span><span class=\"num\">{}</span>{}</div>",
                escape(&gettext("Ticket")),
                escape(code),
                copy(code, &gettext("Copy ticket code"))
            ),
            None => state_status(b),
        };
        out.push_str(&head(&Head {
            glyph: "train",
            image: None,
            title,
            sub: format!("{}{}", escape(&sub), changed_line(b, ctx)),
            right,
        }));
        for (at, hop) in j.hops.iter().enumerate() {
            let caption = fill(
                &gettext("Leg {number}"),
                &[("number", &(at + 1).to_string())],
            ) + " · "
                + &transport_title(hop);
            let mut line = Vec::new();
            if let Some(c) = &hop.coach {
                line.push(fill(&gettext("Coach {coach}"), &[("coach", c)]));
            }
            if let Some(s) = &hop.seat {
                line.push(fill(&gettext("Seat {seat}"), &[("seat", s)]));
            }
            let _ = write!(
                out,
                "<section class=\"bleg\"><p class=\"bl\">{}</p>{}<p class=\"bdet\">{}</p></section>",
                escape(&caption),
                hop_route(hop, false),
                escape(&line.join("  ·  "))
            );
            if let Some(next) = j.hops.get(at + 1) {
                let gap = match (hop.arrives.as_ref().and_then(|a| a.at), next.departs.at) {
                    (Some(a), Some(d)) if d > a => Some((d - a) / 60_000),
                    _ => None,
                };
                let label = [
                    Some(fill(
                        &gettext("Change at {station}"),
                        &[("station", &hop.to.name)],
                    )),
                    gap.map(minutes_text),
                    match (&hop.platform, &next.platform) {
                        (Some(a), Some(z)) => Some(fill(
                            &gettext("platform {from} to {to}"),
                            &[("from", a), ("to", z)],
                        )),
                        _ => None,
                    },
                ]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join("  ·  ");
                let _ = write!(
                    out,
                    "<div class=\"bchg\"><span>{}{}</span></div>",
                    svg("route"),
                    escape(&label)
                );
            }
        }
    } else {
        let sub = [date_of(&first.departs).map(long_day)]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ");
        out.push_str(&head(&Head {
            glyph: "train",
            image: None,
            title: transport_title(first),
            sub: format!("{}{}", escape(&sub), changed_line(b, ctx)),
            right: state_status(b),
        }));
        out.push_str(&hop_route(first, true));
        let mut cells = Vec::new();
        if let Some(c) = &first.coach {
            cells.push(fact(&gettext("Coach"), c.clone()));
        }
        if let Some(s) = &first.seat {
            cells.push(fact(&gettext("Seat"), s.clone()));
        }
        if let Some(code) = reference(b) {
            cells.push(fact(&gettext("Ticket"), code).code(gettext("Copy ticket code")));
        }
        out.push_str(&facts(cells));
    }
    if !b.state.cancelled() {
        let mut pills = vec![calendar_pill(card, Look::Primary)];
        if let Some(url) = &b.links.ticket {
            // As drawn, this Ticket pill has no arrow.
            pills.push(
                out_pill(&gettext("Ticket"), Some("ticket"), url, Look::Plain)
                    .replace(&svg("external"), ""),
            );
        }
        if let Some(url) = &b.links.manage {
            pills.push(out_pill(&gettext("Manage Booking"), None, url, Look::Plain));
        }
        out.push_str(&actions(
            pills,
            several.then(|| gettext("Adds both trains")),
        ));
    }
    out
}

fn place_hero(label: &str, z: &Zoned, place: &str, first: &str) -> Hero {
    let big = date_of(z)
        .map(|d| loc(d, &gettext("%a %-d %b")))
        .unwrap_or_default();
    let when = clock(z)
        .map(|t| fill(first, &[("time", &t)]))
        .unwrap_or_default();
    hero(label, big, &[&when, place])
}

fn rental(card: &Card, ctx: &Ctx, c: &mailrs_domain::booking::RentalCar) -> String {
    let b = &card.booking;
    let days = match (
        date_of(&c.pickup_at),
        c.dropoff_at.as_ref().and_then(date_of),
    ) {
        (Some(a), Some(z)) if z > a => Some(days_between(a, z) as usize),
        _ => None,
    };
    let sub = [
        Some(gettext("Rental car")),
        days.map(|d| plural("{count} day", "{count} days", d)),
        c.car.clone(),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ");
    let mut out = head(&Head {
        glyph: "car",
        image: None,
        title: c.company.clone(),
        sub: format!("{}{}", escape(&sub), changed_line(b, ctx)),
        right: state_status(b),
    });
    out.push_str(&cancelled_strip(b, ""));
    let pick = place_hero(
        &gettext("Pick-up"),
        &c.pickup_at,
        c.pickup.address.as_deref().unwrap_or(&c.pickup.name),
        &gettext("From {time}"),
    );
    let mut cells = vec![pick];
    if let Some(z) = &c.dropoff_at {
        let place = c
            .dropoff
            .as_ref()
            .map(|p| p.address.clone().unwrap_or_else(|| p.name.clone()))
            .unwrap_or_default();
        cells.push(place_hero(
            &gettext("Drop-off"),
            z,
            &place,
            &gettext("By {time}"),
        ));
    }
    out.push_str(&heroes(cells, false));
    let mut facts_row = Vec::new();
    if let Some(code) = reference(b) {
        facts_row.push(fact(&gettext("Reservation"), code).code(gettext("Copy reservation code")));
    }
    if let Some(car) = &c.car {
        facts_row.push(fact(&gettext("Car"), car.clone()));
    }
    out.push_str(&facts(facts_row));
    if !b.state.cancelled() {
        let mut pills = vec![calendar_pill(card, Look::Primary)];
        pills.push(app_pill(
            &gettext("Directions"),
            "route",
            &format!("mailrs:card/directions/{}", card.id),
            Look::Plain,
        ));
        if let Some(url) = &b.links.manage {
            pills.push(out_pill(&gettext("Manage Booking"), None, url, Look::Plain));
        }
        out.push_str(&actions(pills, None));
    }
    out
}

fn ride(card: &Card, ctx: &Ctx, r: &mailrs_domain::booking::Ride) -> String {
    let b = &card.booking;
    let sub = [Some(gettext("Ride")), date_of(&r.at).map(long_day)]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
    let mut out = head(&Head {
        glyph: "taxi",
        image: None,
        title: r.service.clone(),
        sub: format!("{}{}", escape(&sub), changed_line(b, ctx)),
        right: if b.state == State::Confirmed {
            status(Tone::Ok, &gettext("Booked"))
        } else {
            state_status(b)
        },
    });
    out.push_str(&cancelled_strip(b, ""));
    let name = |p: &mailrs_domain::booking::Place| {
        if p.name.is_empty() {
            p.address.clone().unwrap_or_default()
        } else {
            p.name.clone()
        }
    };
    let stops = match &r.dropoff {
        Some(to) => {
            format!(
                "<p>{}</p><i class=\"o\" aria-hidden=\"true\"></i>",
                escape(&name(&r.pickup))
            ) + &format!(
                "<p>{}</p><i class=\"h\" aria-hidden=\"true\"></i>",
                escape(&name(to))
            )
        }
        None => format!(
            "<p>{}</p><i class=\"o\" aria-hidden=\"true\"></i>",
            escape(&name(&r.pickup))
        ),
    };
    let _ = write!(
        out,
        "<div class=\"bride\"><div class=\"bpk\"><span class=\"bl\">{}</span><span class=\"bn num\">{}</span></div>\
         <div class=\"bstops\">{stops}</div></div>",
        escape(&gettext("Pick-up")),
        escape(&clock(&r.at).unwrap_or_default()),
    );
    out.push_str(&facts(
        reference(b)
            .map(|c| vec![fact(&gettext("Booking"), c).code(gettext("Copy booking code"))])
            .unwrap_or_default(),
    ));
    if !b.state.cancelled() {
        out.push_str(&actions(
            vec![calendar_pill(card, Look::Primary)],
            r.dropoff
                .as_ref()
                .map(|_| gettext("The drop-off time is an estimate")),
        ));
    }
    out
}

fn table(card: &Card, ctx: &Ctx, t: &mailrs_domain::booking::Table) -> String {
    let b = &card.booking;
    let sub = t
        .party
        .map(|n| plural("Table for {count}", "Table for {count}", n.into()))
        .unwrap_or_else(|| gettext("Table"));
    let mut out = head(&Head {
        glyph: "fork",
        image: None,
        title: t.place.name.clone(),
        sub: format!("{}{}", escape(&sub), changed_line(b, ctx)),
        right: state_status(b),
    });
    out.push_str(&cancelled_strip(b, ""));
    let mut cells = vec![
        hero(
            &gettext("Date"),
            date_of(&t.at)
                .map(|d| format!("{} {}", d.day(), loc(d, "%b")))
                .unwrap_or_default(),
            &[&date_of(&t.at).map(weekday).unwrap_or_default()],
        ),
        hero(&gettext("Time"), clock(&t.at).unwrap_or_default(), &[]),
    ];
    if let Some(n) = t.party {
        cells.push(hero(
            &gettext("Party"),
            plural("{count} person", "{count} people", n.into()),
            &[],
        ));
    }
    out.push_str(&heroes(cells, false));
    if let Some(a) = &t.place.address {
        out.push_str(&place_line(a, true));
    }
    out.push_str(&facts(
        reference(b)
            .map(|c| {
                vec![fact(&gettext("Confirmation"), c).code(gettext("Copy confirmation number"))]
            })
            .unwrap_or_default(),
    ));
    out.push_str(&visit_actions(card, !t.place.name.is_empty()));
    out
}

/// Add to Calendar, Directions and Manage Booking, for a visit somewhere.
fn visit_actions(card: &Card, directions: bool) -> String {
    let b = &card.booking;
    if b.state.cancelled() {
        return String::new();
    }
    let mut pills = vec![calendar_pill(card, Look::Primary)];
    if directions {
        pills.push(app_pill(
            &gettext("Directions"),
            "route",
            &format!("mailrs:card/directions/{}", card.id),
            Look::Plain,
        ));
    }
    if let Some(url) = &b.links.manage {
        pills.push(out_pill(&gettext("Manage Booking"), None, url, Look::Plain));
    }
    actions(pills, None)
}

fn ticket(card: &Card, ctx: &Ctx, t: &mailrs_domain::booking::Ticket) -> String {
    let b = &card.booking;
    let mut out = head(&Head {
        glyph: "ticket",
        image: None,
        title: t.event.clone(),
        sub: format!(
            "{}{}",
            escape(t.venue.as_ref().map_or("", |v| v.name.as_str())),
            changed_line(b, ctx)
        ),
        right: state_status(b),
    });
    out.push_str(&cancelled_strip(b, ""));
    let mut cells = vec![
        hero(
            &gettext("Date"),
            date_of(&t.start)
                .map(|d| format!("{} {}", d.day(), loc(d, "%b")))
                .unwrap_or_default(),
            &[&date_of(&t.start).map(weekday).unwrap_or_default()],
        ),
        hero(&gettext("Starts"), clock(&t.start).unwrap_or_default(), &[]),
    ];
    if let Some(n) = t.count {
        cells.push(hero(
            &gettext("Tickets"),
            plural("{count} ticket", "{count} tickets", n.into()),
            &[],
        ));
    }
    out.push_str(&heroes(cells, false));
    // The drawing gives a ticket no address line; Directions does the work.
    let mut row = Vec::new();
    if let Some(s) = &t.section {
        row.push(fact(&gettext("Section"), s.clone()));
    }
    if let Some(s) = &t.row {
        row.push(fact(&gettext("Row"), s.clone()));
    }
    if let Some(s) = &t.seat {
        row.push(fact(&gettext("Seats"), s.clone()));
    }
    if let Some(code) = reference(b) {
        row.push(fact(&pgettext("a purchase", "Order"), code).code(gettext("Copy order number")));
    }
    out.push_str(&facts(row));
    if !b.state.cancelled() {
        let mut pills = vec![calendar_pill(card, Look::Primary)];
        if t.venue.is_some() {
            pills.push(app_pill(
                &gettext("Directions"),
                "route",
                &format!("mailrs:card/directions/{}", card.id),
                Look::Plain,
            ));
        }
        if let Some(url) = &b.links.ticket {
            pills.push(out_pill(
                &gettext("Tickets"),
                Some("ticket"),
                url,
                Look::Plain,
            ));
        }
        out.push_str(&actions(pills, None));
    }
    out
}

fn appointment(card: &Card, ctx: &Ctx, a: &mailrs_domain::booking::Appointment) -> String {
    let b = &card.booking;
    let mut out = head(&Head {
        glyph: "calcheck",
        image: None,
        title: a.who.clone(),
        sub: format!(
            "{}{}",
            escape(a.what.as_deref().unwrap_or("")),
            changed_line(b, ctx)
        ),
        right: state_status(b),
    });
    out.push_str(&cancelled_strip(b, ""));
    out.push_str(&heroes(
        vec![
            hero(
                &gettext("Date"),
                date_of(&a.at)
                    .map(|d| format!("{} {}", d.day(), loc(d, "%b")))
                    .unwrap_or_default(),
                &[&date_of(&a.at).map(weekday).unwrap_or_default()],
            ),
            hero(&gettext("Time"), clock(&a.at).unwrap_or_default(), &[]),
            hero(&gettext("With"), a.who.clone(), &[]),
        ],
        false,
    ));
    if let Some(addr) = a.place.as_ref().and_then(|p| p.address.clone()) {
        out.push_str(&place_line(&addr, true));
    }
    out.push_str(&facts(
        reference(b)
            .map(|c| vec![fact(&gettext("Reference"), c).code(gettext("Copy reference"))])
            .unwrap_or_default(),
    ));
    out.push_str(&visit_actions(card, a.place.is_some()));
    out
}

fn remind_note(days: i64) -> String {
    plural(
        "Reminder {count} day before",
        "Reminder {count} days before",
        days as usize,
    )
}

fn bill(card: &Card, ctx: &Ctx, bill: &mailrs_domain::booking::Bill) -> String {
    let b = &card.booking;
    let due = bill.due.as_ref().and_then(date_of);
    let status_pill = if bill.paid {
        status(Tone::Ok, &gettext("Paid"))
    } else {
        match due.map(|d| days_between(ctx.today, d)) {
            Some(0) => status(Tone::Warn, &gettext("Due today")),
            Some(n) if n > 0 => status(
                Tone::Warn,
                &plural("Due in {count} day", "Due in {count} days", n as usize),
            ),
            Some(_) => status(Tone::Bad, &gettext("Overdue")),
            None => String::new(),
        }
    };
    let sub = reference(b)
        .map(|r| fill(&gettext("Invoice {number}"), &[("number", r)]))
        .unwrap_or_else(|| gettext("Invoice"));
    let mut out = head(&Head {
        glyph: "receipt",
        image: None,
        title: bill.biller.clone(),
        sub: format!("{}{}", escape(&sub), changed_line(b, ctx)),
        right: status_pill,
    });
    if bill.paid {
        out.push_str(&strip(
            Tone::Ok,
            &gettext("Paid."),
            &gettext("Nothing left to do."),
        ));
    }
    let mut cells = vec![hero(
        &gettext("Amount"),
        bill.amount.as_ref().map(money_cell).unwrap_or_default(),
        &[],
    )];
    if let Some(d) = due {
        cells.push(hero(
            &if bill.paid {
                gettext("Paid by")
            } else {
                gettext("Due")
            },
            format!("{} {}", d.day(), loc(d, "%b")),
            &[&weekday(d)],
        ));
    }
    out.push_str(&heroes(cells, false));
    out.push_str(&facts(
        reference(b)
            .map(|r| vec![fact(&gettext("Invoice"), r).code(gettext("Copy invoice number"))])
            .unwrap_or_default(),
    ));
    if !bill.paid {
        let mut pills = Vec::new();
        if let Some(url) = &b.links.pay {
            pills.push(out_pill(&gettext("Pay"), Some("card"), url, Look::Primary));
        }
        pills.push(app_pill(
            &gettext("Remind Me"),
            "bell",
            &format!("mailrs:card/remind/{}", card.id),
            if pills.is_empty() {
                Look::Primary
            } else {
                Look::Plain
            },
        ));
        out.push_str(&actions(pills, Some(remind_note(2))));
    }
    out
}

fn subscription(card: &Card, ctx: &Ctx, s: &mailrs_domain::booking::Subscription) -> String {
    let b = &card.booking;
    let ends = s.ends.as_ref().and_then(date_of);
    let left = ends.map(|d| days_between(ctx.today, d));
    let pill = match (s.trial, left) {
        (true, Some(n)) if n >= 0 => status(
            Tone::Warn,
            &plural(
                "Trial ends in {count} day",
                "Trial ends in {count} days",
                n as usize,
            ),
        ),
        (false, Some(n)) if n >= 0 => status(
            Tone::Ok,
            &plural(
                "Renews in {count} day",
                "Renews in {count} days",
                n as usize,
            ),
        ),
        _ => state_status(b),
    };
    let mut out = head(&Head {
        glyph: "repeat",
        image: None,
        title: s.service.clone(),
        sub: escape(&if s.trial {
            gettext("Subscription · Free trial")
        } else {
            gettext("Subscription")
        }),
        right: pill,
    });
    if s.trial
        && let Some(d) = ends
    {
        out.push_str(&strip(
            Tone::Warn,
            &fill(&gettext("Cancel before {date}"), &[("date", &long_day(d))]),
            &gettext("to avoid the first charge."),
        ));
    }
    let mut cells = Vec::new();
    if let Some(m) = &s.amount {
        cells.push(hero(
            &if s.trial {
                gettext("After the trial")
            } else {
                gettext("Price")
            },
            money_cell(m),
            &[],
        ));
    }
    if let Some(d) = ends {
        cells.push(hero(
            &if s.trial {
                gettext("Trial ends")
            } else {
                gettext("Renews")
            },
            format!("{} {}", d.day(), loc(d, "%b")),
            &[&weekday(d)],
        ));
    }
    out.push_str(&heroes(cells, false));
    let mut pills = Vec::new();
    if let Some(url) = &b.links.manage {
        pills.push(out_pill(
            &gettext("Manage Subscription"),
            Some("repeat"),
            url,
            Look::Primary,
        ));
    }
    pills.push(app_pill(
        &gettext("Remind Me"),
        "bell",
        &format!("mailrs:card/remind/{}", card.id),
        if pills.is_empty() {
            Look::Primary
        } else {
            Look::Plain
        },
    ));
    out.push_str(&actions(
        pills,
        Some(remind_note(if s.trial { 1 } else { 3 })),
    ));
    out
}

fn code(card: &Card, ctx: &Ctx, c: &mailrs_domain::booking::Code) -> String {
    let b = &card.booking;
    let left = c.expires.map(|at| (at - ctx.now) / 60_000);
    let expired = left.is_some_and(|m| m < 0);
    let pill = match left {
        Some(m) if m < 0 => status(Tone::Bad, &gettext("Expired")),
        Some(m) => status(
            Tone::Ok,
            &fill(
                &gettext("Valid for {minutes} min"),
                &[("minutes", &(m + 1).to_string())],
            ),
        ),
        None => String::new(),
    };
    let mut out = head(&Head {
        glyph: "lock",
        image: None,
        title: c.name.clone().unwrap_or_else(|| c.service.clone()),
        sub: escape(&gettext("One-time code")),
        right: pill,
    });
    let expiry = c
        .expires
        .and_then(|at| DateTime::from_timestamp(at / 1000, 0))
        .map(|d| time_text(d.with_timezone(&chrono::Local).time()));
    if expired && let Some(at) = &expiry {
        out.push_str(&strip(
            Tone::Bad,
            &fill(&gettext("Expired at {time}."), &[("time", at)]),
            &fill(
                &gettext("Ask {service} for a new code."),
                &[("service", &c.service)],
            ),
        ));
    }
    let groups: Vec<String> = match c.code.len() {
        6 if c.code.chars().all(|ch| ch.is_ascii_digit()) => {
            vec![c.code[..3].to_string(), c.code[3..].to_string()]
        }
        _ => vec![c.code.clone()],
    };
    let sub = match (&expiry, expired) {
        (Some(at), true) => fill(&gettext("Expired at {time}"), &[("time", at)]),
        (Some(at), false) => fill(
            &gettext("Expires at {time}, in {minutes} min"),
            &[
                ("time", at),
                ("minutes", &(left.unwrap_or(0) + 1).to_string()),
            ],
        ),
        _ => String::new(),
    };
    let _ = write!(
        out,
        "<div class=\"bcb{}\"><span class=\"bl\">{}</span><p class=\"bdg\" aria-label=\"{}\">{}</p><span class=\"bcs\">{}</span></div>",
        if expired { " ex" } else { "" },
        escape(&gettext("Your code")),
        escape(&c.code),
        groups
            .iter()
            .map(|g| format!("<span aria-hidden=\"true\">{}</span>", escape(g)))
            .collect::<String>(),
        escape(&sub)
    );
    let note = format!(
        "{}{}",
        svg("shield"),
        escape(&fill(
            &gettext("Signed by {domain}"),
            &[("domain", &b.key.sender)]
        ))
    );
    let mut out2 = out;
    let _ = write!(
        out2,
        "<div class=\"ba\">{}<span class=\"bnote\">{}</span></div>",
        if expired {
            String::new()
        } else {
            app_pill(
                &gettext("Copy Code"),
                "copy",
                &format!("mailrs:card/copy/{}", encode(&c.code)),
                Look::Primary,
            )
        },
        note
    );
    out2
}

fn alert(card: &Card, ctx: &Ctx, s: &mailrs_domain::booking::SignIn) -> String {
    let b = &card.booking;
    let mut out = head(&Head {
        glyph: "shield",
        image: None,
        title: s.name.clone().unwrap_or_else(|| s.service.clone()),
        sub: escape(&format!(
            "{} · {}",
            gettext("New sign-in"),
            fill(&gettext("Signed by {domain}"), &[("domain", &b.key.sender)])
        )) + &changed_line(b, ctx),
        right: status(Tone::Warn, &gettext("New device")),
    });
    let mut cells = Vec::new();
    if let Some(d) = &s.device {
        cells.push(fact(&gettext("Device"), d.clone()));
    }
    if let Some(p) = &s.place {
        cells.push(fact(&gettext("Place"), p.clone()));
    }
    if let Some(t) = &s.when {
        cells.push(fact(&gettext("Time"), t.clone()));
    }
    out.push_str(&facts(cells));
    let mut pills = Vec::new();
    if let Some(url) = &b.links.action {
        pills.push(out_pill(
            &gettext("Secure Account"),
            Some("shield"),
            url,
            Look::Primary,
        ));
    }
    pills.push(app_pill(
        &gettext("It Was Me"),
        "check",
        &format!("mailrs:card/hide/{}", card.id),
        if pills.is_empty() {
            Look::Primary
        } else {
            Look::Plain
        },
    ));
    out.push_str(&actions(pills, Some(gettext("It Was Me hides this card."))));
    out
}

fn link(card: &Card, ctx: &Ctx, l: &mailrs_domain::booking::AccountLink) -> String {
    let b = &card.booking;
    let (sub, label, ignore) = match l.purpose {
        Purpose::Reset => (
            gettext("Reset your password"),
            gettext("Reset Password"),
            true,
        ),
        Purpose::Confirm => (
            gettext("Confirm your address"),
            gettext("Confirm Address"),
            false,
        ),
        Purpose::SignIn => (gettext("Sign in with a link"), gettext("Sign In"), true),
    };
    let left = l.expires.map(|at| (at - ctx.now) / 60_000);
    let stop = l
        .expires
        .and_then(|at| DateTime::from_timestamp(at / 1000, 0))
        .map(|d| {
            let local = d.with_timezone(&chrono::Local);
            format!(
                "{}, {}",
                long_day(local.date_naive()),
                time_text(local.time())
            )
        });
    let pill = match left {
        Some(m) if m < 0 => status(Tone::Bad, &gettext("Expired")),
        Some(_) => status(Tone::Warn, &gettext("Link valid")),
        None => String::new(),
    };
    let mut out = head(&Head {
        glyph: "link",
        image: None,
        title: l.name.clone().unwrap_or_else(|| l.service.clone()),
        sub: escape(&format!(
            "{sub} · {}",
            fill(&gettext("Signed by {domain}"), &[("domain", &b.key.sender)])
        )),
        right: pill,
    });
    out.push_str(&facts(
        stop.map(|s| vec![fact(&gettext("Link stops working"), s)])
            .unwrap_or_default(),
    ));
    let note = match (&b.links.action, ignore) {
        (Some(url), false) => fill(&gettext("Opens {domain}"), &[("domain", url.host())]),
        _ => gettext("Ignore this mail if it was not you."),
    };
    let pills = match &b.links.action {
        Some(url) => vec![out_pill(&label, Some("link"), url, Look::Primary)],
        None => vec![],
    };
    out.push_str(&actions(pills, Some(note)));
    out
}

fn deadline(card: &Card, ctx: &Ctx, d: &mailrs_domain::booking::Deadline) -> String {
    let b = &card.booking;
    let due = date_of(&d.due);
    let left = due.map(|due| days_between(ctx.today, due));
    let mut out = head(&Head {
        glyph: "alarm",
        image: None,
        title: d.sender.clone(),
        sub: escape(&d.what),
        right: status(Tone::Bad, &gettext("Urgent")),
    });
    out.push_str(&strip(Tone::Bad, &gettext("Urgent mail."), ""));
    let mut cells = Vec::new();
    if let Some(due) = due {
        cells.push(hero(
            &gettext("Due by"),
            format!("{} {}", due.day(), loc(due, "%b")),
            &[&weekday(due)],
        ));
    }
    if let Some(n) = left.filter(|n| *n >= 0) {
        cells.push(hero(
            &gettext("Time left"),
            plural("{count} day", "{count} days", n as usize),
            &[&gettext("From today")],
        ));
    }
    out.push_str(&heroes(cells, true));
    let pills = vec![
        app_pill(
            &gettext("Remind Me"),
            "bell",
            &format!("mailrs:card/remind/{}", card.id),
            Look::Primary,
        ),
        calendar_pill(card, Look::Plain),
    ];
    out.push_str(&actions(pills, Some(remind_note(3))));
    let _ = b;
    out
}

/// One card, with its surface.
pub fn card_html(card: &Card, ctx: &Ctx) -> String {
    let b = &card.booking;
    let body = match &b.kind {
        Kind::Stay(s) => stay(card, ctx, s),
        Kind::Flight(t) => flight(card, ctx, t),
        Kind::Order(o) => order(card, ctx, o),
        Kind::Journey(j) => journey(card, ctx, j),
        Kind::RentalCar(c) => rental(card, ctx, c),
        Kind::Ride(r) => ride(card, ctx, r),
        Kind::Table(t) => table(card, ctx, t),
        Kind::Ticket(t) => ticket(card, ctx, t),
        Kind::Appointment(a) => appointment(card, ctx, a),
        Kind::Bill(x) => bill(card, ctx, x),
        Kind::Subscription(s) => subscription(card, ctx, s),
        Kind::Code(c) => code(card, ctx, c),
        Kind::SignIn(s) => alert(card, ctx, s),
        Kind::Link(l) => link(card, ctx, l),
        Kind::Deadline(d) => deadline(card, ctx, d),
    };
    if body.is_empty() {
        return String::new();
    }
    // A cancelled booking has no other action, and its filed events can go.
    let remove = match (b.state.cancelled(), card.synced) {
        (true, Some(_)) => actions(
            vec![app_pill(
                &gettext("Remove from Calendar"),
                "calendar",
                &format!("mailrs:card/remove/{}", card.id),
                Look::Primary,
            )],
            None,
        ),
        _ => String::new(),
    };
    let unverified = match (b.verified, &b.kind) {
        (false, Kind::Deadline(_)) | (true, _) => String::new(),
        (false, _) => format!(
            "<p class=\"bfoot\">{}</p>",
            escape(&fill(
                &gettext(
                    "Penguin Mail could not confirm this came from {domain}, so the card has no links."
                ),
                &[("domain", &b.key.sender)]
            ))
        ),
    };
    let assisted = b.source == Source::Assistant;
    // A one-flight card says its flight status last, as its pill does.
    let name = match (&b.kind, b.state.cancelled()) {
        (Kind::Flight(trip), false) if trip.legs.len() == 1 => card
            .leg_words(&trip.legs[0])
            .map(|(_, words)| {
                fill(
                    &gettext("{card}, {status}"),
                    &[("card", &spoken(b, ctx)), ("status", &words)],
                )
            })
            .unwrap_or_else(|| spoken(b, ctx)),
        _ => spoken(b, ctx),
    };
    let (body, foot) = match assisted {
        true => (without_status(&body), unverified + &assistant_foot(card)),
        false => (body, unverified),
    };
    format!(
        "<div class=\"bcw\"><section class=\"bc {} {}\" role=\"group\" aria-label=\"{}\">{body}{remove}{foot}</section></div>",
        kind_class(&b.kind),
        match (b.state.cancelled(), assisted) {
            (true, _) => "cancelled",
            (false, true) => "assistant",
            (false, false) => "",
        },
        escape(&name)
    )
}

/// The card of a mail the assistant read draws only what it found, so the
/// status pills, which would claim a state the assistant cannot vouch for,
/// are taken out.
fn without_status(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(at) = rest.find("<span class=\"bs ") {
        out.push_str(&rest[..at]);
        match rest[at..].find("</span>") {
            Some(end) => rest = &rest[at + end + "</span>".len()..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

/// The footer of a card the assistant filled in: who read it, a way to say
/// it is wrong.
fn assistant_foot(card: &Card) -> String {
    let who = match &card.reader {
        Some(name) => fill(
            &gettext("Read by the assistant with {connection}."),
            &[("connection", name)],
        ),
        None => gettext("Read by the assistant."),
    };
    format!(
        "<p class=\"bfoot ai\"><span>{}<b>{}</b> {}</span><a role=\"button\" href=\"mailrs:card/report/{}\">{}<span>{}</span></a></p>",
        svg("sparkle"),
        escape(&who),
        escape(&gettext("Check times and codes against the message.")),
        card.id,
        svg("flag"),
        escape(&gettext("Report a Mistake"))
    )
}

/// What a screen reader says for the card: its kind and the facts that
/// head it, "Flight, TAP Air Portugal TP 1352, Thursday 15 October".
pub fn spoken(b: &Booking, ctx: &Ctx) -> String {
    let brief = b.brief();
    let words = crate::booking_words::spoken_lead(&brief, ctx.today);
    match b.state.cancelled() {
        true => fill(&gettext("Cancelled, {card}"), &[("card", &words)]),
        false => words,
    }
}

/// Every card of a message: up to three, then a line that shows the rest.
pub fn cards_html(cards: &[Card], ctx: &Ctx) -> String {
    let (shown, rest) = cards.split_at(cards.len().min(3));
    let mut out: String = shown.iter().map(|c| card_html(c, ctx)).collect();
    if !rest.is_empty() {
        let _ = write!(
            out,
            "<details class=\"bmorec\"><summary>{}</summary>{}</details>",
            escape(&plural(
                "{count} more booking",
                "{count} more bookings",
                rest.len()
            )),
            rest.iter().map(|c| card_html(c, ctx)).collect::<String>()
        );
    }
    out
}

// ---- the stylesheet ----

/// The rules of the cards, in the geometry of `cards_mock.py`: every size
/// and offset below is a number that script draws, written as CSS.
const RULES: &str = "\
.bcw{container-type:inline-size;margin:20px 0 24px}\
.bc{position:relative;box-sizing:border-box;background:var(--w);border:1px solid var(--l2);border-radius:14px;padding:19px 33px;color:var(--t);font-size:13px;line-height:1.3;font-variant-numeric:tabular-nums}\
.bc::before{content:\"\";position:absolute;left:17px;top:19px;width:4px;height:52px;border-radius:2px;background:var(--k)}\
.bc.stay{--k:#2190a4}.bc.flight{--k:#3584e4}.bc.order{--k:#986a44}.bc.transport{--k:#5560d0}.bc.table{--k:#d6336c}\
.bc.ticket{--k:#a67600}.bc.appointment{--k:#6f8f1c}.bc.money{--k:#5c6b82}.bc.security{--k:#b0307a}.bc.deadline{--k:#e01b24}\
.bc.assistant::before{background:repeating-linear-gradient(var(--k) 0 6px,transparent 6px 10px)}\
.bc.cancelled::before{background:var(--f)}.bc.cancelled .bt{opacity:.45}\
.bc.cancelled .bti,.bc.cancelled .bdn,.bc.cancelled .bnt,.bc.cancelled .bdm b{text-decoration:line-through;color:var(--d)}\
.bc .i{width:16px;height:16px;flex:none;fill:none;stroke:currentColor;stroke-width:1.6;stroke-linecap:round;stroke-linejoin:round}\
.bc a{text-decoration:none;color:inherit}.bc a:focus-visible{outline:2px solid var(--pr);outline-offset:2px}\
.bc .num{font-feature-settings:\"tnum\"}\
.bc>:last-child{margin-bottom:0}\
.bh{display:flex;align-items:flex-start;gap:14px;margin-bottom:24px;min-height:52px}\
.bt{flex:none;width:52px;height:52px;border-radius:12px;display:grid;place-items:center;color:#fff;background:color-mix(in srgb,var(--k) 85%,var(--w))}\
.bt .i{width:26px;height:26px;stroke-width:1.5}.bt .i.f{fill:currentColor;stroke:none}\
.bt.img{background:var(--v);overflow:hidden;border:1px solid var(--l2);box-sizing:border-box}\
.bt img,.bth img{width:100%;height:100%;object-fit:cover;display:block}\
.bw{min-width:0;flex:1}\
.bti{margin:5px 0 0;font-size:18px;line-height:22px;font-weight:800;overflow-wrap:anywhere}\
.bsub{margin:5px 0 0;color:var(--d);font-size:13px;line-height:16px;font-weight:500}\
.br{flex:none;margin-left:auto;padding-top:2px;text-align:right}\
.bs{display:inline-flex;align-items:center;gap:5.5px;height:24px;padding:0 9px 0 8.5px;border-radius:12px;font-size:12px;font-weight:700;white-space:nowrap;color:var(--c);background:color-mix(in srgb,var(--c) var(--tint),var(--w))}\
.bs i{width:7px;height:7px;border-radius:50%;background:var(--c)}\
.bs.ok{--c:var(--ok)}.bs.warn{--c:var(--warn)}.bs.bad{--c:var(--bad)}\
.bst{margin:-4px 0 16px;padding:8px 12px;border-radius:8px;font-size:13px;line-height:18px;font-weight:500;color:var(--t);background:color-mix(in srgb,var(--c) var(--tint),var(--w))}\
.bst b{color:var(--c);font-weight:700}.bst.ok{--c:var(--ok)}.bst.warn{--c:var(--warn)}.bst.bad{--c:var(--bad)}\
.bl{display:block;font-size:10.5px;line-height:13px;font-weight:700;letter-spacing:.06em;text-transform:uppercase;color:var(--d)}\
.bg{display:grid;grid-template-columns:repeat(var(--n,2),minmax(0,1fr));gap:12px;margin-bottom:24px}\
.bg.n1{--n:1}.bg.n2{--n:2}.bg.n3{--n:3}.bg:has(+.bpl){margin-bottom:13px}\
.bx{display:flex;flex-direction:column;box-sizing:border-box;min-height:100px;padding:14px 16px 12px;background:var(--v);border:1px solid var(--l);border-radius:12px;min-width:0}\
.bn{margin-top:10px;font-size:30px;line-height:30px;font-weight:800;overflow-wrap:anywhere}.bg.sm .bn{margin-top:11px;font-size:28px;line-height:28px}\
.b1{margin-top:4px;font-size:13px;line-height:17px;font-weight:600}.bg.sm .b1{margin-top:5px}.b2{margin-top:1px;font-size:12.5px;line-height:17px;font-weight:500;color:var(--d)}\
.bds{position:relative;display:grid;grid-template-columns:minmax(0,236px) minmax(max-content,1fr) minmax(0,236px);column-gap:12px;align-items:center;margin-bottom:26px}\
.bds:has(+.bpl){margin-bottom:13px}\
.bds::before{content:\"\";position:absolute;left:248px;right:248px;top:50%;border-top:1.5px dotted var(--l2)}\
.bd{display:grid;grid-template-columns:minmax(56px,auto) 1fr;grid-template-rows:auto auto;column-gap:10px;align-content:start;align-self:stretch;box-sizing:border-box;min-height:88px;padding:14px 16px 12px;background:var(--v);border:1px solid var(--l);border-radius:12px}\
.bdh{grid-column:1 / -1;display:flex;justify-content:space-between;gap:10px}.bwh{text-align:right;font-size:12.5px;line-height:16px;font-weight:600;color:var(--d);margin-top:-2px}\
.bdn{grid-column:1;grid-row:2;align-self:start;margin-top:7px;font-size:34px;line-height:36px;font-weight:800}\
.bdm{grid-column:2;grid-row:2;align-self:start;display:flex;flex-direction:column;margin-top:6px}\
.bdm b{font-size:14px;line-height:18px;font-weight:700}.bdm em{font-style:normal;font-size:12.5px;line-height:16px;color:var(--d);font-weight:500}\
.old{color:var(--d);font-weight:500;margin-right:6px}\
.bnt{position:relative;z-index:1;justify-self:center;display:inline-flex;align-items:center;gap:8px;height:28px;padding:0 14px 0 12px;border-radius:14px;background:var(--p);font-size:12.5px;font-weight:700;white-space:nowrap}\
.bpl{display:flex;align-items:center;gap:8px;margin:0 0 15px;font-size:13.5px;line-height:16px;font-weight:500}\
.bpl .i{color:var(--d)}.bpl span{flex:1;min-width:0}.bpl a{color:var(--lk);font-size:13px;font-weight:700}\
.bf{display:flex;flex-wrap:wrap;box-sizing:border-box;min-height:58px;margin:0 0 24px;padding:0;background:var(--v);border:1px solid var(--l);border-radius:12px;overflow:hidden}\
.bfc{flex:1 1 140px;position:relative;box-sizing:border-box;min-height:56px;padding:11px 16px 0;display:flex;flex-direction:column;gap:5px;min-width:0}\
.bfc+.bfc::before{content:\"\";position:absolute;left:0;top:11px;bottom:11px;width:1px;background:var(--l2)}\
.bfc dt{font-size:10.5px;line-height:13px;font-weight:700;letter-spacing:.06em;text-transform:uppercase;color:var(--d)}\
.bfc dd{margin:0;font-size:15px;line-height:20px;font-weight:700;overflow-wrap:anywhere}\
.bfc:has(.bcp){padding-right:58px}\
.bcp{position:absolute;right:15px;top:50%;margin-top:-13px;display:grid;place-items:center;width:26px;height:26px;border-radius:8px;background:var(--p);color:var(--t)!important}\
.bsub .chd{display:block;color:var(--d)}.chg{color:var(--warn);font-weight:800}.was{color:var(--d);font-weight:500;font-size:12.5px;margin-left:6px}\
.ba{display:flex;flex-wrap:wrap;align-items:center;gap:8px;min-height:20px}\
.bp{display:inline-flex;align-items:center;gap:8px;height:34px;padding:0 16px;border-radius:10px;background:var(--p);color:var(--t)!important;font-size:13.5px;font-weight:700;white-space:nowrap}\
.bp .i{width:15px;height:15px}.bp .i:last-child:not(:first-child){width:13px;height:13px}\
.bp.pr{background:var(--pr);color:var(--prf)!important}\
.bp:active,.bcp:active{transform:scale(.97)}\
.bnote{margin-left:auto;display:inline-flex;align-items:center;gap:6px;font-size:12.5px;line-height:20px;font-weight:500;color:var(--d)}\
.bfoot{margin:16px 0 0;padding-top:12px;border-top:1px solid var(--l2);color:var(--d);font-size:12.5px}\
.bfoot.ai{display:flex;flex-wrap:wrap;align-items:center;justify-content:space-between;gap:8px 16px;line-height:16px}\
.bfoot.ai a{display:inline-flex;align-items:center;gap:8px;color:var(--lk);font-weight:700}.bfoot.ai b{color:var(--t);font-weight:600}\
.bfoot.ai>span{flex:1 1 280px}.bfoot.ai .i{width:14px;height:14px;flex:none;color:var(--lk)}.bfoot.ai>span .i{display:inline-block;vertical-align:-2px;margin-right:8px}\
.rt{--s:36px;--m:22px;--g:27px;display:grid;grid-template-columns:auto minmax(0,1fr) auto;align-items:start;column-gap:var(--g);margin:calc(-.122 * var(--s) - 4px) 0 19px}\
.rt.s26{--s:26px;--m:15px;--g:22px;margin-bottom:19px}.rt.s28{--s:28px;--m:18px;--g:38px;margin:0 0 11px}.rt.s24{--s:24px;--m:13px;--g:22px;margin:0 0 12px}\
.re{display:flex;flex-direction:column;min-width:0}.re.rr{text-align:right;align-items:flex-end}\
.rc{font-size:var(--s);line-height:var(--s);font-weight:800;letter-spacing:.5px;overflow-wrap:anywhere}\
.rtm,.rtc{margin-top:calc(9.2px - .158 * var(--s));font-size:17px;line-height:22px;font-weight:700}.re .chg{font-weight:800}\
.re .old{font-size:14px}\
.rcy{margin-top:1.5px;font-size:12.5px;line-height:16px;color:var(--d);font-weight:500}\
.rm{display:flex;flex-direction:column;align-items:center;padding-top:calc(var(--m) + .122 * var(--s) - 24.3px);min-width:0}\
.rd{font-size:13px;line-height:16px;font-weight:700}.rn{margin-top:3px;font-size:12.5px;line-height:16px;color:var(--d);font-weight:500;min-height:16px}\
.rl{display:flex;align-items:center;gap:6px;width:100%;height:18px;color:var(--k)}\
.rl .o,.rl .f{flex:none;width:7px;height:7px;box-sizing:border-box;border-radius:50%;border:1.6px solid var(--d)}.rl .f{background:var(--d)}\
.rl u{flex:1;border-top:2px solid var(--l2);border-radius:1px;margin-right:6px}.rl s{flex:1;border-top:2px dotted var(--l2);margin-left:6px}\
.rl .i{width:16px;height:16px;fill:currentColor;stroke:none}\
.rt:not(.s26):not(.s24) .rl .i{width:15px;height:15px}\
.rt.s26 .rl .i,.rt.s24 .rl .i{fill:none;stroke:currentColor;width:16px;height:16px}\
.bleg{box-sizing:border-box;margin-bottom:10px;padding:14px 16px 0;background:var(--v);border:1px solid var(--l);border-radius:12px}\
.blh{display:flex;justify-content:space-between;align-items:flex-start;gap:8px;margin:-5px -4px -6px 0}.blh .bl{margin:5px 0 0}.blh .bs{flex:none}.bleg .rt{margin-top:8px}.bleg .rt.s28{margin-top:10px}\
.bdet{margin:0 -16px;padding:6px 16px 7px;border-top:1px solid var(--l);color:var(--d);font-size:12.5px;line-height:16px;font-weight:500}\
.bchg{position:relative;display:flex;justify-content:center;align-items:center;height:44px;margin:0}\
.bchg::before{content:\"\";position:absolute;left:50%;top:0;bottom:0;border-left:2px dotted var(--l2)}\
.bchg span{position:relative;display:inline-flex;align-items:center;gap:8px;height:28px;padding:0 14px 0 12px;border-radius:14px;background:var(--p);font-size:12.5px;font-weight:700}\
.bcode{display:flex;align-items:center;gap:10px;text-align:right;position:relative}.bcode .bl{position:absolute;right:36px;top:-2px}.bcode .num{font-size:15px;line-height:20px;font-weight:700;margin-right:0;padding-top:16px}\
.bcode .bcp{position:static;margin-top:4px}\
.btot{display:flex;flex-direction:column;align-items:flex-end}.btot b{font-size:20px;line-height:26px;font-weight:800}.btot span{font-size:12.5px;line-height:16px;color:var(--d);font-weight:500}\
.bit{list-style:none;margin:0;padding:0}\
.bit li{position:relative;display:flex;align-items:center;gap:14px;height:54px}\
.bit li::after{content:\"\";position:absolute;left:54px;right:0;bottom:0;border-bottom:1px solid var(--l)}.bit li:last-child::after{display:none}\
.bth{flex:none;width:40px;height:40px;border-radius:8px;overflow:hidden;box-sizing:border-box;background:var(--v);border:1px solid var(--l2)}\
.bin{flex:1;display:flex;flex-direction:column;gap:2px;min-width:0;padding-top:3px}.bin b{font-size:13.5px;line-height:17px;font-weight:700}.bin span{font-size:12.5px;line-height:16px;color:var(--d);font-weight:500}\
.bip{font-size:13.5px;font-weight:600}\
.bth{display:grid;place-items:center}.bth .i{width:20px;height:20px;color:var(--d)}\
.bit.nt li{gap:0}.bit.nt li::after{left:0}.bmore.nt{margin-left:0}\
.bmore{margin:6px 0 18px 54px;color:var(--lk);font-size:13px;line-height:16px;font-weight:700}.bit:last-child{margin-bottom:24px}\
.btr{box-sizing:border-box;margin:0 0 24px;padding:14px 18px 6px;background:var(--v);border:1px solid var(--l);border-radius:12px}\
.bmore+.btr{margin-top:0}.bit+.btr{margin-top:6px}\
.btl{display:flex;flex-wrap:wrap;align-items:center;justify-content:space-between;gap:0 12px;min-height:20px;font-size:15px;line-height:20px}.btl b{font-weight:800}\
.btl .bdim{display:inline-flex;align-items:center;gap:8px;font-size:12.5px;color:var(--d);font-weight:500}\
.bsteps{position:relative;list-style:none;height:50px;margin:26px 26px 0;padding:0}\
.bsteps::before,.bsteps::after{content:\"\";position:absolute;left:0;top:-1.5px;height:0;border-top:3px solid var(--l2);border-radius:2px;width:100%}\
.bsteps::after{border-color:var(--ok);width:calc(var(--done,0) / 3 * 100%)}\
.bsteps li{position:absolute;top:0;left:calc(var(--k) / 3 * 100%);width:0;font-size:12.5px;color:var(--d);font-weight:600}\
.bsteps i{position:absolute;left:-8px;top:-8px;display:grid;place-items:center;width:16px;height:16px;box-sizing:border-box;border-radius:50%;background:var(--v);border:2px solid var(--l2)}\
.bsteps li.done i{background:var(--ok);border-color:var(--ok);color:var(--v)}.bsteps li.done i .i{width:11px;height:11px;stroke-width:2.2}\
.bsteps b,.bsteps span{position:absolute;left:0;white-space:nowrap;transform:translateX(-50%)}\
.bsteps b{top:17.7px;font-size:12.5px;line-height:16px;font-weight:600;color:var(--d)}.bsteps span{top:34.6px;font-size:11.5px;line-height:15px;font-weight:500;color:var(--d)}\
.bsteps li:first-child b,.bsteps li:first-child span{transform:translateX(-8px)}\
.bsteps li:last-child b,.bsteps li:last-child span{transform:translateX(calc(-100% + 8px))}\
.bsteps li.now{color:var(--t)}.bsteps li.now b{font-weight:800;color:var(--t)}\
.bsteps li.now i{left:-8px;border:0;background:var(--pr);box-shadow:0 0 0 5px color-mix(in srgb,var(--pr) 18%,var(--v))}\
.bsteps li.now i::after{content:\"\";width:6px;height:6px;border-radius:50%;background:var(--prf)}\
.bride{display:grid;grid-template-columns:200px minmax(0,1fr);box-sizing:border-box;height:124px;margin-bottom:24px;padding:14px 16px 0;background:var(--v);border:1px solid var(--l);border-radius:12px}\
.bpk .bn{margin-top:14px;font-size:34px;line-height:36px}\
.bstops{position:relative;margin:19px 0 0;padding-left:22px;border-left:2px dotted var(--l2);margin-left:0;height:52px}\
.bstops p{position:absolute;left:20px;margin:0;font-size:14.5px;line-height:18px;font-weight:700}.bstops p:first-child{top:-6px}.bstops p:last-child{top:46px}\
.bstops p span{display:block;font-size:12.5px;line-height:16px;color:var(--d);font-weight:500}\
.bstops i{position:absolute;left:-7px;width:12px;height:12px;border-radius:50%;box-sizing:border-box}\
.bstops i.o{top:-6px;background:var(--k)}.bstops i.h{top:46px;background:var(--v);border:2px solid var(--t)}\
.bcb{box-sizing:border-box;height:136px;margin:0 0 24px;padding:15px 18px 0;background:var(--v);border:1px solid var(--l);border-radius:12px}\
.bdg{display:flex;justify-content:center;gap:34px;margin:0;font:700 60px/76px \"DejaVu Sans Mono\",ui-monospace,monospace;letter-spacing:5px}\
.bcs{display:block;margin-top:0;text-align:center;color:var(--d);font-size:13.5px;line-height:16px;font-weight:500}\
.bcb.ex .bdg{color:var(--d);text-decoration:line-through}\
.bmorec{margin:-8px 0 24px}.bmorec summary{cursor:pointer;color:var(--lk);font-weight:700;font-size:13px;padding:6px 2px}\
@container (max-width:600px){.bds{grid-template-columns:1fr;row-gap:8px}.bds::before{display:none}}\
@container (max-width:680px){.bds.far{grid-template-columns:1fr;row-gap:8px}.bds.far::before{display:none}}\
@container (max-width:560px){\
.bc{padding:15px 15px 15px 23px}.bc::before{left:9px;top:15px}\
.bh{flex-wrap:wrap;margin-bottom:16px}.bw{flex:1 1 calc(100% - 66px)}.br{flex-basis:calc(100% - 66px);margin-left:66px;text-align:left}.bcode .bl{position:static}.bcode .num{padding-top:0}.btot{align-items:flex-start}\
.bg{--n:1!important;grid-template-columns:1fr}\
.rt{grid-template-columns:minmax(0,1fr) minmax(0,1fr);grid-template-rows:auto auto auto auto;column-gap:10px;row-gap:0}.rt .re{display:grid;grid-template-rows:subgrid;grid-row:1 / span 3;align-content:start}.rt .re.rr{justify-items:end}.rt .re:first-child{grid-column:1}.rt .re.rr{grid-column:2}\
.rm{grid-column:1 / -1;grid-row:4;padding-top:10px}.rt.s24 .rm,.rt.s26 .rm{padding-top:8px}\
.rc{font-size:calc(var(--s) * .78);line-height:calc(var(--s) * .86)}\
.bride{grid-template-columns:1fr;gap:14px;height:auto;padding-bottom:16px}.bstops{margin-top:10px}\
.bdg{font-size:44px;line-height:56px;gap:20px}.bcb{height:auto;padding-bottom:12px}\
.bfc{flex-basis:45%;padding-bottom:9px}.bfc dd{position:relative}.bfc .bcp{top:-3px;right:-43px;margin-top:0}.bfc:nth-child(odd)::before{display:none}.bnote{margin-left:0;flex-basis:100%}\
.btr{padding-bottom:8px}.bsteps li:not(.now) b,.bsteps li:not(.now) span{display:none}\
.bstops{height:auto;margin-top:6px}.bstops p{position:static;margin:0 0 12px}.bstops i{display:none}\
}\
@media print{.bcw{display:none}}\
@media (prefers-reduced-motion:no-preference){.bp,.bcp{transition:transform 120ms cubic-bezier(.23,1,.32,1)}}\
@media (forced-colors:active){.bc,.bp,.bx,.bf,.bs{border:1px solid CanvasText}}";

/// The cards' CSS, in the colours of the mockup's light or dark theme.
pub fn css(dark: bool) -> String {
    format!("{}{RULES}", colors(dark))
}

/// The colours the rules read, apart so paper can take the light ones.
pub fn colors(dark: bool) -> String {
    let (
        win,
        view,
        line,
        line2,
        text,
        dim,
        faint,
        pill,
        link,
        primary,
        primary_fg,
        ok,
        warn,
        bad,
        tint,
    ) = if dark {
        (
            "#242428", "#1e1e21", "#2c2c31", "#39393f", "#f4f4f6", "#a6a6af", "#6e6e77", "#3a3a40",
            "#ff7a1a", "#ff7a1a", "#1e1e21", "#57e389", "#f8c65c", "#ff8a8d", "18%",
        )
    } else {
        (
            "#f6f6f7", "#ffffff", "#ececef", "#dedee3", "#1f1f23", "#6e6e76", "#a0a0a8", "#e3e3e7",
            "#ae4c08", "#c1550a", "#ffffff", "#16683f", "#7f4d00", "#a51d2d", "12%",
        )
    };
    format!(
        ".bc{{--k:#2190a4;--w:{win};--v:{view};--l:{line};--l2:{line2};--t:{text};--d:{dim};--f:{faint};--p:{pill};--lk:{link};--pr:{primary};--prf:{primary_fg};--ok:{ok};--warn:{warn};--bad:{bad};--tint:{tint}}}"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_order_number_shows_in_every_languages_sentence() {
        for (sentence, shown) in [
            ("Order #{number}", "Order <b class=\"num\">#A-12</b>"),
            (
                "Encomenda n.º {number}",
                "Encomenda n.º <b class=\"num\">A-12</b>",
            ),
            (
                "Bestellung Nr. {number}",
                "Bestellung Nr. <b class=\"num\">A-12</b>",
            ),
            ("Заказ № {number}", "Заказ № <b class=\"num\">A-12</b>"),
        ] {
            let line = order_number(sentence, "A-12");
            assert_eq!(line, shown);
            assert!(!line.contains('\u{1}'), "{line:?}");
        }
    }
    use mailrs_domain::booking::{Booking, Code, HttpsUrl, Key, Links, Source, State, Zoned, time};

    fn ctx() -> Ctx {
        Ctx {
            now: 1_796_040_000_000,
            today: NaiveDate::from_ymd_opt(2026, 11, 30).unwrap(),
            images: false,
        }
    }

    fn at(text: &str) -> Zoned {
        Zoned::new(time::parse(text).unwrap(), None)
    }

    fn booking(kind: Kind, verified: bool) -> Booking {
        Booking {
            key: Key::new(kind.tag(), "alder-bank.example", Some("R1"), ""),
            kind,
            state: State::Confirmed,
            source: Source::Markup,
            verified,
            version_at: 1_796_040_000_000,
            links: Links::default(),
            before: vec![],
        }
    }

    fn code_card(expires: Option<i64>) -> Card {
        Card {
            id: 7,
            booking: booking(
                Kind::Code(Code {
                    service: "alder-bank.example".into(),
                    name: Some("Alder Bank".into()),
                    code: "482913".into(),
                    expires,
                }),
                true,
            ),
            file: None,
            synced: None,
            reader: None,
            status: vec![],
        }
    }

    #[test]
    fn a_live_code_shows_in_two_groups_with_a_copy_button_and_the_signing_domain() {
        let html = card_html(&code_card(Some(ctx().now + 8 * 60_000)), &ctx());
        assert!(html.contains(
            "<span aria-hidden=\"true\">482</span><span aria-hidden=\"true\">913</span>"
        ));
        assert!(html.contains("href=\"mailrs:card/copy/482913\""));
        assert!(html.contains("Valid for 9 min") || html.contains("Valid for 8 min"));
        assert!(html.contains("Signed by alder-bank.example"));
        assert!(html.contains(", in 9 min") || html.contains(", in 8 min"));
        assert!(
            html.contains("Alder Bank"),
            "the name stands beside the domain"
        );
        assert!(
            html.contains("aria-label=\"482913\""),
            "a screen reader reads the whole code"
        );
    }

    #[test]
    fn an_order_with_no_items_read_shows_no_item_count() {
        let order = |items| mailrs_domain::booking::Order {
            shop: "Amazon.es".into(),
            logo: None,
            number: Some("171-4525429-8169160".into()),
            placed: None,
            total: None,
            items,
            more: 0,
            parcels: vec![],
        };
        let mut card = code_card(None);
        card.booking = booking(Kind::Order(order(vec![])), true);
        let html = card_html(&card, &ctx());
        assert!(!html.contains("0 items"));
        assert!(html.contains("Amazon.es"));
        let item = mailrs_domain::booking::Item {
            name: "Wooden train".into(),
            quantity: 1,
            price: None,
            image: None,
        };
        card.booking = booking(Kind::Order(order(vec![item])), true);
        assert!(card_html(&card, &ctx()).contains("1 item"));
    }

    #[test]
    fn a_card_the_assistant_read_is_dashed_has_no_status_pill_and_says_who_read_it() {
        let mut card = flight_card(None, None);
        let plain = card_html(&card, &ctx());
        assert!(
            plain.contains("role=\"status\""),
            "a markup card has its pill"
        );
        assert!(!plain.contains("Read by the assistant"));
        card.booking.source = Source::Assistant;
        let html = card_html(&card, &ctx());
        assert!(html.contains("class=\"bc flight assistant\""));
        assert!(!html.contains("role=\"status\""));
        assert!(
            html.contains("Read by the assistant.</b> Check times and codes against the message.")
        );
        assert!(html.contains(&format!("mailrs:card/report/{}", card.id)));
        assert!(html.contains("Report a Mistake"));
        card.reader = Some("Claude".into());
        let html = card_html(&card, &ctx());
        assert!(html.contains("Read by the assistant with Claude.</b>"));
    }

    #[test]
    fn a_trip_of_several_flights_makes_no_claim_about_how_many_travel() {
        let mut card = flight_card(None, None);
        if let Kind::Flight(trip) = &mut card.booking.kind {
            let back = trip.legs[0].clone();
            trip.legs.push(back);
        }
        let html = card_html(&card, &ctx());
        assert!(html.contains("Trip"), "this is the trip card");
        assert!(!html.to_lowercase().contains("passenger"), "{html}");
    }

    #[test]
    fn the_assistant_s_flight_card_shows_what_it_found_as_the_mockup_draws_it() {
        let mut card = flight_card(None, None);
        card.booking.source = Source::Assistant;
        card.booking.links.manage = HttpsUrl::parse("https://easyjet.example/manage/K4M9TQX");
        if let Kind::Flight(trip) = &mut card.booking.kind {
            trip.passenger = Some("Dana Reyes".into());
            let leg = &mut trip.legs[0];
            leg.airline = Some("easyJet".into());
            leg.airline_code = Some("U2".into());
            leg.number = "U27613".into();
            leg.baggage = Some("1 cabin bag".into());
            leg.from.city = Some("Lisbon".into());
            leg.to.city = Some("Amsterdam".into());
        }
        let html = card_html(&card, &ctx());
        assert!(html.contains("easyJet U2 7613"));
        assert!(html.contains("Lisbon to Amsterdam"));
        for word in [
            "Passenger",
            "Dana Reyes",
            "Bags",
            "1 cabin bag",
            "Manage Booking",
        ] {
            assert!(html.contains(word), "{word}");
        }
        assert!(!html.contains("Check-in"), "no check-in link was found");
    }

    #[test]
    fn the_report_button_parses_back_and_a_cancelled_assistant_card_stays_cancelled() {
        assert_eq!(action_of("mailrs:card/report/7"), Some(Act::Report(7)));
        assert_eq!(action_of("mailrs:card/report/x"), None);
        let mut card = flight_card(None, None);
        card.booking.source = Source::Assistant;
        card.booking.state = State::Cancelled { on: 0 };
        assert!(card_html(&card, &ctx()).contains("cancelled"));
    }

    #[test]
    fn taking_status_pills_out_leaves_the_rest_of_the_markup() {
        let html = "a<span class=\"bs ok\" role=\"status\"><i></i>Confirmed</span>b<span class=\"x\">c</span>";
        assert_eq!(without_status(html), "ab<span class=\"x\">c</span>");
    }

    #[test]
    fn an_expired_code_is_struck_and_has_no_copy_button() {
        let html = card_html(&code_card(Some(ctx().now - 60_000)), &ctx());
        assert!(html.contains("bcb ex"));
        assert!(html.contains("Expired"));
        assert!(!html.contains("Copy Code"));
    }

    #[test]
    fn a_booking_from_mail_that_was_not_verified_has_a_footer_and_no_link() {
        let stay = Card {
            id: 1,
            booking: booking(
                Kind::Stay(mailrs_domain::booking::Stay {
                    place: mailrs_domain::booking::Place {
                        name: "Casa".into(),
                        address: Some("Rua 1".into()),
                        geo: None,
                    },
                    check_in: Some(at("2026-12-11T15:00:00")),
                    check_out: Some(at("2026-12-14T11:00:00")),
                    ..Default::default()
                }),
                false,
            ),
            file: None,
            synced: None,
            reader: None,
            status: vec![],
        };
        let html = card_html(&stay, &ctx());
        assert!(html.contains("could not confirm this came from alder-bank.example"));
        assert!(!html.contains("Manage Booking"));
        assert!(html.contains("3 nights"));
    }

    #[test]
    fn every_action_the_cards_draw_parses_back() {
        assert_eq!(
            action_of("mailrs:card/copy/482913"),
            Some(Act::Copy("482913".into()))
        );
        assert_eq!(action_of("mailrs:card/hide/4"), Some(Act::Hide(4)));
        assert_eq!(action_of("mailrs:card/calendar/9"), Some(Act::Calendar(9)));
        assert_eq!(action_of("mailrs:card/remind/9"), Some(Act::Remind(9)));
        assert_eq!(
            action_of("mailrs:card/directions/9"),
            Some(Act::Directions(9))
        );
        assert_eq!(action_of("mailrs:card/hide/x"), None);
        assert_eq!(action_of("mailrs:card/other/1"), None);
        assert_eq!(action_of("mailrs:receipt/send/1"), None);
        assert_eq!(
            action_of(&format!("mailrs:card/copy/{}", encode("K7 QX&2M"))),
            Some(Act::Copy("K7 QX&2M".into()))
        );
    }

    #[test]
    fn more_than_three_cards_show_three_and_a_line_for_the_rest() {
        let cards: Vec<Card> = (0..5)
            .map(|i| Card {
                id: i,
                ..code_card(None)
            })
            .collect();
        let html = cards_html(&cards, &ctx());
        assert_eq!(html.matches("class=\"bc ").count(), 5);
        assert!(html.contains("2 more bookings"));
        assert_eq!(
            html[..html.find("<details").unwrap()]
                .matches("class=\"bc ")
                .count(),
            3
        );
    }

    #[test]
    fn every_kind_draws_something_and_the_icons_it_names_exist() {
        use mailrs_domain::booking::*;
        let zoned = at("2026-12-11T15:00:00");
        let kinds = vec![
            Kind::Bill(Bill {
                biller: "Lume".into(),
                amount: Money::parse("64.20", "EUR"),
                due: Some(at("2026-12-04")),
                paid: false,
            }),
            Kind::Subscription(Subscription {
                service: "Dobra".into(),
                amount: Money::parse("9.99", "EUR"),
                ends: Some(at("2026-12-02")),
                trial: true,
            }),
            Kind::SignIn(SignIn {
                service: "vireo.example".into(),
                name: None,
                device: Some("Firefox".into()),
                place: None,
                when: None,
            }),
            Kind::Link(AccountLink {
                service: "vireo.example".into(),
                name: None,
                purpose: Purpose::Reset,
                expires: Some(ctx().now + 3_600_000),
            }),
            Kind::Deadline(Deadline {
                sender: "court.example".into(),
                what: "Reply needed".into(),
                due: at("2026-12-11"),
            }),
            Kind::Ride(Ride {
                service: "Kombi".into(),
                pickup: Place {
                    name: "Rua 1".into(),
                    ..Default::default()
                },
                dropoff: None,
                at: zoned.clone(),
            }),
            Kind::Table(Table {
                place: Place {
                    name: "Taberna".into(),
                    address: Some("Largo 7".into()),
                    geo: None,
                },
                at: zoned.clone(),
                party: Some(4),
            }),
            Kind::Appointment(Appointment {
                who: "Dr Lamas".into(),
                place: None,
                at: zoned.clone(),
                what: None,
            }),
        ];
        for kind in kinds {
            let tag = kind.tag();
            let html = card_html(
                &Card {
                    id: 1,
                    booking: booking(kind, true),
                    file: None,
                    synced: None,
                    reader: None,
                    status: vec![],
                },
                &ctx(),
            );
            assert!(html.contains("class=\"bc "), "{tag:?}");
            for icon in html.split("<svg").skip(1) {
                assert!(icon.contains("d=\"M"), "{tag:?} has an icon with no path");
            }
        }
        let _ = (Tag::Stay, zoned);
    }

    fn flight_card(pass: Option<&str>, file: Option<(String, usize)>) -> Card {
        use mailrs_domain::booking::{Leg, Stop, Trip};
        let leg = Leg {
            airline: Some("TAP Air Portugal".into()),
            airline_code: Some("TP".into()),
            number: "TP 1352".into(),
            from: Stop {
                code: "LIS".into(),
                city: Some("Lisbon".into()),
            },
            to: Stop {
                code: "LHR".into(),
                city: Some("London".into()),
            },
            departs: at("2027-01-15T07:05:00"),
            arrives: Some(at("2027-01-15T09:45:00")),
            terminal: None,
            gate: None,
            seat: None,
            cabin: None,
            baggage: None,
            pass: pass.map(str::to_string),
        };
        Card {
            id: 3,
            booking: booking(
                Kind::Flight(Trip {
                    passenger: None,
                    legs: vec![leg],
                }),
                true,
            ),
            file,
            synced: None,
            reader: None,
            status: vec![],
        }
    }

    #[test]
    fn a_qr_token_gives_a_boarding_pass_button_that_stays_in_the_app() {
        let html = card_html(&flight_card(Some("qrCode:M1REYES"), None), &ctx());
        assert!(html.contains("href=\"mailrs:card/pass/3\""));
        assert_eq!(action_of("mailrs:card/pass/3"), Some(Act::Pass(3)));
    }

    #[test]
    fn another_barcode_type_and_no_file_give_no_boarding_pass_button() {
        let html = card_html(&flight_card(Some("barcode128:ABC"), None), &ctx());
        assert!(!html.contains("Boarding Pass"));
    }

    #[test]
    fn an_attached_pass_file_gives_a_button_that_opens_it() {
        let card = flight_card(None, Some(("m 1".into(), 2)));
        let html = card_html(&card, &ctx());
        assert!(html.contains("href=\"mailrs:card/file/2/m%201\""));
        assert_eq!(
            action_of("mailrs:card/file/2/m%201"),
            Some(Act::File("m 1".into(), 2))
        );
    }

    #[test]
    fn pictures_load_only_when_the_page_may_and_otherwise_the_tile_keeps_its_icon() {
        use mailrs_domain::booking::{HttpsUrl, Place, Stay};
        let stay = Card {
            id: 1,
            booking: booking(
                Kind::Stay(Stay {
                    place: Place {
                        name: "Casa".into(),
                        address: None,
                        geo: None,
                    },
                    image: HttpsUrl::parse("https://casa.example/front.jpg"),
                    check_in: Some(at("2026-12-11T15:00:00")),
                    check_out: Some(at("2026-12-14T11:00:00")),
                    ..Default::default()
                }),
                true,
            ),
            file: None,
            synced: None,
            reader: None,
            status: vec![],
        };
        let shut = card_html(&stay, &ctx());
        assert!(!shut.contains("front.jpg"));
        assert!(shut.contains("<svg"), "the tile keeps its icon");
        let open = card_html(
            &stay,
            &Ctx {
                images: true,
                ..ctx()
            },
        );
        assert!(open.contains("<img src=\"https://casa.example/front.jpg\""));
        assert!(open.contains("referrerpolicy=\"no-referrer\""));
    }

    fn stay_card(synced: Option<i64>, changed: bool, cancelled: bool) -> Card {
        use mailrs_domain::booking::{Place, Stay};
        let mut b = booking(
            Kind::Stay(Stay {
                place: Place {
                    name: "Casa".into(),
                    address: Some("Rua 1".into()),
                    geo: None,
                },
                check_in: Some(at("2026-12-11T15:00:00")),
                check_out: Some(at("2026-12-14T11:00:00")),
                ..Default::default()
            }),
            true,
        );
        if changed {
            b.before = vec![mailrs_domain::booking::Change {
                part: String::new(),
                field: Field::Start,
                was: "2026-12-10".into(),
            }];
        }
        if cancelled {
            b.state = State::Cancelled {
                on: 1_796_000_000_000,
            };
        }
        Card {
            id: 7,
            booking: b,
            file: None,
            synced,
            reader: None,
            status: vec![],
        }
    }

    #[test]
    fn a_booking_not_on_the_calendar_offers_add_to_calendar() {
        let html = card_html(&stay_card(None, false, false), &ctx());
        assert!(html.contains("Add to Calendar"));
        assert!(html.contains("href=\"mailrs:card/calendar/7\""));
        assert!(!html.contains("Show in Calendar"));
    }

    #[test]
    fn a_booking_on_the_calendar_offers_show_in_calendar() {
        let at = ctx().now;
        let html = card_html(&stay_card(Some(at), false, false), &ctx());
        assert!(html.contains("Show in Calendar"));
        assert!(html.contains("href=\"mailrs:card/show/7\""));
        assert_eq!(action_of("mailrs:card/show/7"), Some(Act::Show(7)));
    }

    #[test]
    fn a_changed_booking_with_filed_events_leads_with_update_calendar() {
        let html = card_html(&stay_card(Some(ctx().now - 1), true, false), &ctx());
        assert!(html.contains("Update Calendar"));
        assert!(
            html.contains("<a class=\"bp pr\" role=\"button\" href=\"mailrs:card/calendar/7\"")
        );
        assert_eq!(html.matches("class=\"bp pr\"").count(), 1);
    }

    #[test]
    fn a_changed_booking_already_updated_goes_back_to_show_in_calendar() {
        let html = card_html(&stay_card(Some(ctx().now), true, false), &ctx());
        assert!(html.contains("Show in Calendar"));
        assert!(!html.contains("Update Calendar"));
    }

    #[test]
    fn a_changed_booking_with_no_filed_events_still_offers_add() {
        let html = card_html(&stay_card(None, true, false), &ctx());
        assert!(html.contains("Add to Calendar"));
    }

    #[test]
    fn a_cancelled_booking_with_filed_events_offers_only_remove_from_calendar() {
        let html = card_html(&stay_card(Some(ctx().now), false, true), &ctx());
        assert!(html.contains("Remove from Calendar"));
        assert!(html.contains("href=\"mailrs:card/remove/7\""));
        assert!(!html.contains("Show in Calendar"));
        assert_eq!(action_of("mailrs:card/remove/7"), Some(Act::Remove(7)));
    }

    #[test]
    fn a_cancelled_booking_with_no_filed_events_has_no_action() {
        let html = card_html(&stay_card(None, false, true), &ctx());
        assert!(!html.contains("Calendar"));
    }

    #[test]
    fn update_calendar_leads_a_flight_row_and_check_in_turns_plain() {
        let mut card = flight_card(None, None);
        card.booking.links.check_in =
            mailrs_domain::booking::HttpsUrl::parse("https://tap.example/in");
        card.booking.before = vec![mailrs_domain::booking::Change {
            part: String::new(),
            field: Field::Start,
            was: "x".into(),
        }];
        card.synced = Some(card.booking.version_at - 1);
        let html = card_html(&card, &ctx());
        let (update, check) = (
            html.find("Update Calendar").unwrap(),
            html.find("Check In").unwrap(),
        );
        assert!(update < check);
        assert_eq!(html.matches("class=\"bp pr\"").count(), 1);
    }

    #[test]
    fn before_check_in_opens_the_calendar_pill_is_the_filled_one() {
        let mut card = flight_card(None, None);
        card.booking.links.check_in =
            mailrs_domain::booking::HttpsUrl::parse("https://tap.example/in");
        // 2027-01-15 is far from the test's now: check-in is not open.
        let html = card_html(&card, &ctx());
        assert_eq!(html.matches("class=\"bp pr\"").count(), 1);
        assert!(html.find("Check In").unwrap() < html.find("Add to Calendar").unwrap());
        let filled = html.find("class=\"bp pr\"").unwrap();
        assert!(filled > html.find("Check In").unwrap());
    }

    fn said(mut card: Card, delay: i64, gate_changed: bool) -> Card {
        let Kind::Flight(trip) = &card.booking.kind else {
            panic!("a flight")
        };
        let leg = &trip.legs[0];
        card.status = vec![(
            leg.key(),
            LegStatus {
                planned: leg.departs.clone(),
                delay,
                gate_changed,
            },
        )];
        card
    }

    fn pills(html: &str) -> Vec<String> {
        html.split("<span class=\"bs ")
            .skip(1)
            .map(|p| p.split("</span>").next().unwrap().to_string())
            .collect()
    }

    #[test]
    fn a_flight_no_later_mail_spoke_of_shows_the_booking_state() {
        let html = card_html(&flight_card(None, None), &ctx());
        assert_eq!(pills(&html).len(), 1);
        assert!(pills(&html)[0].contains("Confirmed"));
    }

    #[test]
    fn a_later_mail_turns_the_state_pill_into_the_flight_status() {
        let html = card_html(&said(flight_card(None, None), 0, false), &ctx());
        assert_eq!(pills(&html).len(), 1);
        assert!(
            pills(&html)[0].starts_with("ok\" role=\"status\"><i aria-hidden=\"true\"></i>On time")
        );
        let html = card_html(&said(flight_card(None, None), 25, true), &ctx());
        assert!(pills(&html)[0].starts_with("warn"));
        assert!(pills(&html)[0].ends_with("Delayed 25 min"));
        let html = card_html(&said(flight_card(None, None), 3, true), &ctx());
        assert!(pills(&html)[0].ends_with("Gate changed"));
    }

    #[test]
    fn a_delay_under_five_minutes_draws_no_delay_pill() {
        let html = card_html(&said(flight_card(None, None), 4, false), &ctx());
        assert!(pills(&html)[0].ends_with("On time"));
    }

    #[test]
    fn a_cancelled_flight_keeps_the_cancelled_pill_whatever_was_said() {
        let mut card = said(flight_card(None, None), 25, false);
        card.booking.state = State::Cancelled { on: 0 };
        let html = card_html(&card, &ctx());
        assert_eq!(pills(&html).len(), 1);
        assert!(pills(&html)[0].ends_with("Cancelled"));
    }

    #[test]
    fn the_cards_spoken_name_ends_with_its_flight_status() {
        let html = card_html(&said(flight_card(None, None), 25, false), &ctx());
        assert!(html.contains("aria-label=\"Flight, "));
        assert!(html.contains(", Delayed 25 min\""));
    }

    #[test]
    fn each_leg_of_a_return_trip_carries_its_own_pill() {
        let mut card = said(flight_card(None, None), 25, false);
        let Kind::Flight(trip) = &mut card.booking.kind else {
            panic!()
        };
        let mut back = trip.legs[0].clone();
        back.number = "TP 1363".into();
        back.departs = at("2027-01-18T20:35:00");
        trip.legs.push(back.clone());
        card.status.push((
            back.key(),
            LegStatus {
                planned: back.departs.clone(),
                delay: 0,
                gate_changed: true,
            },
        ));
        let html = card_html(&card, &ctx());
        let found = pills(&html);
        assert_eq!(found.len(), 2);
        assert!(found[0].ends_with("Delayed 25 min"));
        assert!(found[1].ends_with("Gate changed"));
    }

    #[test]
    fn a_return_trip_nobody_wrote_about_draws_no_leg_pill() {
        let mut card = flight_card(None, None);
        let Kind::Flight(trip) = &mut card.booking.kind else {
            panic!()
        };
        let mut back = trip.legs[0].clone();
        back.departs = at("2027-01-18T20:35:00");
        trip.legs.push(back);
        assert!(pills(&card_html(&card, &ctx())).is_empty());
    }
}
