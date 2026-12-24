//! Reads a `text/calendar` part into an [`Invitation`].
//!
//! The `icalendar` crate does the iCalendar grammar: it unfolds continued
//! lines, splits parameters off a property, takes the quotes off a
//! parameter value, and puts escaped commas and newlines back. This module
//! does the parts that grammar leaves open: which time zone a `TZID` names,
//! what an `RRULE` says in English, and which of the many shapes a real
//! invitation arrives in counts as one event.
//!
//! Nothing here fails loudly. A part that is not an invitation, or that is
//! cut off halfway, gives back `None`.

pub mod recurrence;
mod reply;
pub(crate) mod zone;

#[cfg(test)]
mod tests;

use std::collections::BTreeMap;
use std::str::FromStr;

use chrono::{Duration, NaiveDate, NaiveDateTime, TimeZone};
use icalendar::parser::Component as Parsed;
use icalendar::{
    Calendar, CalendarComponent, CalendarDateTime, Component, DatePerhapsTime, Property,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::translate::gettext;
use crate::{Address, EpochMillis, UnknownVariant};

pub use reply::{Scope, counter, reply, reply_with_note};
use zone::Zones;

/// What the sender wants done with the event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    /// An invitation, or a changed one.
    Request,
    /// Somebody else's answer to an invitation.
    Reply,
    /// The event is off.
    Cancel,
    /// A guest's proposal of another time. It changes nothing about the
    /// event until the organizer takes it.
    Counter,
    /// A file that only describes an event: a ticket, a booking, a
    /// published calendar. It asks nothing of the reader, who may keep it.
    /// A file with no `METHOD` at all reads the same way.
    Publish,
}

/// Which card a calendar part gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Card {
    /// Yes, Maybe and No: somebody asks the reader to answer.
    Answer,
    /// A cancellation or somebody's answer: news, with no button.
    News,
    /// Add to Calendar: the event is the reader's to keep.
    Add,
}

/// Yes, No or Maybe: what an attendee said, and what the user sends back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Answer {
    Yes,
    No,
    Maybe,
}

impl Answer {
    pub const ALL: [Answer; 3] = [Answer::Yes, Answer::No, Answer::Maybe];

    /// The stored form, and the one the card's buttons carry.
    pub fn as_str(self) -> &'static str {
        match self {
            Answer::Yes => "yes",
            Answer::No => "no",
            Answer::Maybe => "maybe",
        }
    }

    /// The button label.
    pub fn label(self) -> String {
        match self {
            Answer::Yes => gettext("Yes"),
            Answer::No => gettext("No"),
            Answer::Maybe => gettext("Maybe"),
        }
    }

    /// How the card names an answer somebody already gave.
    pub fn said(self) -> String {
        match self {
            Answer::Yes => gettext("Going"),
            Answer::No => gettext("Not going"),
            Answer::Maybe => gettext("Maybe"),
        }
    }

    /// The iCalendar `PARTSTAT` for this answer, which is what an emailed
    /// reply carries.
    pub fn partstat(self) -> &'static str {
        match self {
            Answer::Yes => "ACCEPTED",
            Answer::No => "DECLINED",
            Answer::Maybe => "TENTATIVE",
        }
    }

    /// Google Calendar's `responseStatus` for this answer.
    pub fn response_status(self) -> &'static str {
        match self {
            Answer::Yes => "accepted",
            Answer::No => "declined",
            Answer::Maybe => "tentative",
        }
    }

    /// The answer an iCalendar `PARTSTAT` stands for. `NEEDS-ACTION` and
    /// anything unrecognized give `None`, meaning nobody has answered yet.
    fn from_partstat(partstat: &str) -> Option<Answer> {
        match partstat.trim().to_ascii_uppercase().as_str() {
            "ACCEPTED" => Some(Answer::Yes),
            "DECLINED" => Some(Answer::No),
            "TENTATIVE" => Some(Answer::Maybe),
            _ => None,
        }
    }

    /// The answer Google Calendar's `responseStatus` stands for.
    /// `needsAction` and anything unrecognized give `None`, meaning nobody
    /// has answered yet.
    pub fn from_response_status(status: &str) -> Option<Answer> {
        match status {
            "accepted" => Some(Answer::Yes),
            "declined" => Some(Answer::No),
            "tentative" => Some(Answer::Maybe),
            _ => None,
        }
    }
}

impl FromStr for Answer {
    type Err = UnknownVariant;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Answer::ALL
            .into_iter()
            .find(|a| a.as_str() == s)
            .ok_or_else(|| UnknownVariant(s.to_string()))
    }
}

/// One person on the invitation, with what they said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Guest {
    pub who: Address,
    /// `None` until this guest answers.
    pub answer: Option<Answer>,
    /// The organizer expects no answer from an optional guest either way;
    /// this only says which list the guest is on.
    pub optional: bool,
}

/// When an event runs. An all-day event has no clock time, so it keeps the
/// dates it covers rather than two instants.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum When {
    /// Start and end as instants, already resolved out of their time zone.
    /// The end is missing when the invitation gave neither `DTEND` nor
    /// `DURATION`.
    At {
        starts_at: EpochMillis,
        ends_at: Option<EpochMillis>,
    },
    /// First and last day the event covers, both included. iCalendar's
    /// `DTEND` for a date stops before the last day; this does not.
    Days { first: NaiveDate, last: NaiveDate },
}

impl When {
    /// The instant the event starts, for sorting and for telling one start
    /// from another. An all-day event answers with local midnight.
    pub fn starts_at(&self) -> Option<EpochMillis> {
        match self {
            When::At { starts_at, .. } => Some(*starts_at),
            When::Days { first, .. } => zone::local_midnight(*first),
        }
    }

    pub fn all_day(&self) -> bool {
        matches!(self, When::Days { .. })
    }
}

/// The one occurrence of a repeating event an invitation is about. An
/// organizer who moves next Tuesday's stand-up sends that occurrence
/// alone, under the series' UID and with a `RECURRENCE-ID` naming which
/// day it means.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Occurrence {
    /// The `RECURRENCE-ID` as the organizer wrote it, from the semicolon
    /// or colon on. An answer copies it back unchanged, because the zone
    /// it names is part of which occurrence it is.
    pub written: String,
    /// The instant it names, read out of its zone the way `DTSTART` is.
    /// `None` when the zone is one this app could not work out.
    pub at: Option<EpochMillis>,
}

/// What one `text/calendar` part says about one event.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invitation {
    /// The organizer's id for the event. Every update to it carries the
    /// same one.
    pub uid: String,
    /// Counts up with each change the organizer sends out.
    pub sequence: i64,
    pub method: Method,
    /// The title. Empty when the organizer left it out.
    pub summary: String,
    pub when: Option<When>,
    pub location: Option<String>,
    pub description: Option<String>,
    pub organizer: Option<Address>,
    pub guests: Vec<Guest>,
    /// How the event repeats, in words: "Every Monday until 30 June".
    pub repeats: Option<String>,
    /// Which occurrence of a repeating event this message is about, when
    /// it is about one rather than the series.
    pub occurrence: Option<Occurrence>,
    /// The IANA name of the zone `DTSTART` is written in, when it names
    /// one this app knows. Adding the event to a calendar sends it so a
    /// repeat keeps its clock hour across a daylight-saving change.
    pub zone: Option<String>,
    /// The `RRULE`, `EXDATE` and `RDATE` lines, whole, as a calendar
    /// provider takes them.
    pub rules: Vec<String>,
}

impl Invitation {
    /// Whether the organizer called the event off, by `METHOD:CANCEL` or by
    /// `STATUS:CANCELLED`.
    pub fn cancelled(&self) -> bool {
        self.method == Method::Cancel
    }

    /// The card this event gets: buttons to answer a request that still
    /// stands, news for a cancellation or a reply, and Add to Calendar for
    /// a file that only describes an event.
    pub fn card(&self) -> Card {
        match self.method {
            _ if self.cancelled() => Card::News,
            Method::Request => Card::Answer,
            Method::Reply | Method::Cancel | Method::Counter => Card::News,
            Method::Publish => Card::Add,
        }
    }

    /// The event as a calendar keeps it, on `calendar`, ready to import.
    /// A time with no zone of its own takes `calendar_zone`. `None` when
    /// the event has no start. An event with no UID gets an id made from
    /// its details, so opening the file again does not add a copy. Guests
    /// and organizer stay out: they belong to somebody else's calendar,
    /// and importing them would send mail on the reader's behalf.
    pub fn to_event(&self, calendar: &str, calendar_zone: &str) -> Option<crate::calendar::Event> {
        const DAY: EpochMillis = 24 * 60 * 60 * 1_000;
        let midnight = |day: NaiveDate| {
            day.and_hms_opt(0, 0, 0)
                .map(|d| d.and_utc().timestamp_millis())
        };
        let (start, end, all_day) = match self.when? {
            When::At { starts_at, ends_at } => (
                starts_at,
                ends_at.unwrap_or(starts_at + 60 * 60 * 1_000),
                false,
            ),
            When::Days { first, last } => (midnight(first)?, midnight(last)? + DAY, true),
        };
        let uid = if self.uid.trim().is_empty() {
            self.made_uid(start, end, all_day)
        } else {
            self.uid.clone()
        };
        Some(crate::calendar::Event {
            calendar: calendar.to_string(),
            uid,
            start,
            end,
            all_day,
            zone: self
                .zone
                .clone()
                .unwrap_or_else(|| calendar_zone.to_string()),
            title: self.summary.clone(),
            place: self.location.clone().unwrap_or_default(),
            description: self.description.clone().unwrap_or_default(),
            busy: true,
            // A changed date of a series is saved against the series it
            // belongs to, and carries no rule of its own.
            original_start: self.occurrence.as_ref().and_then(|o| o.at),
            rules: match self.occurrence {
                Some(_) => Vec::new(),
                None => self.rules.clone(),
            },
            sequence: self.sequence,
            ..crate::calendar::Event::default()
        })
    }

    /// An id for an event whose file names none: a hash of title, times,
    /// place and repeat rules, each part led by its length so parts cannot
    /// run together. The description stays out, since providers change its
    /// text between sends.
    // shortcut: a rescheduled reprint with no UID adds a second event, as nothing ties it to the first; upgrade if providers start sending UIDs or we match on title and day.
    fn made_uid(&self, start: EpochMillis, end: EpochMillis, all_day: bool) -> String {
        let mut hasher = Sha256::new();
        let mut feed = |bytes: &[u8]| {
            hasher.update((bytes.len() as u64).to_le_bytes());
            hasher.update(bytes);
        };
        feed(self.summary.as_bytes());
        feed(&start.to_le_bytes());
        feed(&end.to_le_bytes());
        feed(&[all_day as u8]);
        feed(self.location.as_deref().unwrap_or_default().as_bytes());
        feed(&self.rules.len().to_le_bytes());
        for rule in &self.rules {
            feed(rule.as_bytes());
        }
        let digest = hasher.finalize();
        let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
        format!("pm{hex}")
    }

    /// How the series this occurrence belongs to runs, in words, from the
    /// rule the calendar holds for it and the occurrences it counts still
    /// to come. An invitation to one occurrence carries no rule of its
    /// own, so the card asks the calendar and says this instead. `None`
    /// for a rule this cannot put in words.
    pub fn series_in_words(&self, rule: &str, left: Option<u32>) -> Option<String> {
        recurrence::series_in_words(rule, left, start_year(&self.when))
    }

    /// The guest whose address is one of `me`, if the invitation lists one.
    pub fn me<'a>(&'a self, me: &[String]) -> Option<&'a Guest> {
        self.guests.iter().find(|g| {
            me.iter()
                .any(|mine| mine.eq_ignore_ascii_case(&g.who.email))
        })
    }
}

/// The invitation an event on the account's calendar stands for, so a
/// guest can answer it or propose another time from the calendar the way
/// the mail card does. `sequence` is the organizer's latest version as
/// the mail last said it (0 when no mail was read). An occurrence of a
/// series names itself by its original start in UTC, which is how Google
/// writes `RECURRENCE-ID`.
pub fn from_occurrence(found: &crate::calendar::Occurrence, sequence: i64) -> Invitation {
    let event = &found.event;
    let day = |at: EpochMillis| chrono::DateTime::from_timestamp_millis(at).map(|d| d.date_naive());
    let when = match (event.all_day, day(found.start), day(found.end - 1)) {
        (true, Some(first), Some(last)) => When::Days { first, last },
        _ => When::At {
            starts_at: found.start,
            ends_at: Some(found.end),
        },
    };
    let organizer = event
        .guests
        .iter()
        .find(|g| g.organizer)
        .map(|g| Address {
            name: g.name.clone(),
            email: g.email.clone(),
        })
        .or_else(|| {
            event
                .organizer
                .clone()
                .map(|email| Address { name: None, email })
        });
    let occurrence = crate::calendar::series::in_series(event).then(|| {
        let at = event.original_start.unwrap_or(found.start);
        let stamp = chrono::DateTime::from_timestamp_millis(at).unwrap_or_default();
        let written = match event.all_day {
            true => format!(";VALUE=DATE:{}", stamp.format("%Y%m%d")),
            false => format!(":{}", stamp.format("%Y%m%dT%H%M%SZ")),
        };
        Occurrence {
            written,
            at: Some(at),
        }
    });
    Invitation {
        uid: event.uid.clone(),
        sequence,
        method: Method::Request,
        summary: event.title.clone(),
        when: Some(when),
        location: Some(event.place.clone()).filter(|p| !p.is_empty()),
        description: None,
        organizer,
        guests: event
            .guests
            .iter()
            .map(|g| Guest {
                who: Address {
                    name: g.name.clone(),
                    email: g.email.clone(),
                },
                answer: g.answer,
                optional: false,
            })
            .collect(),
        repeats: None,
        occurrence,
        zone: None,
        rules: Vec::new(),
    }
}

/// Reads the first event out of an iCalendar part. `None` means the text
/// held no event this app can show, which covers an empty part, a part cut
/// off mid-property, and a `VTODO` or `VFREEBUSY` that is not an event.
pub fn read(ics: &str) -> Option<Invitation> {
    read_all(ics).into_iter().next()
}

/// Every event in an iCalendar part, in the order the file lists them. A
/// booking with an outbound and a return leg holds two. Empty when the
/// text held none.
pub fn read_all(ics: &str) -> Vec<Invitation> {
    try_read_all(ics).unwrap_or_default()
}

/// [`read_all`] that tells a file the parser refused, with its reason,
/// from a file that parsed and holds no events.
pub fn try_read_all(ics: &str) -> Result<Vec<Invitation>, String> {
    let lines = lines_of(ics);
    let calendar = Calendar::from(blocks_of(&lines)?);
    // Without a METHOD the file is not somebody's request. RFC 5545 has
    // it describe events, which is what PUBLISH says.
    let method = match calendar.property_value("METHOD") {
        Some(value) if value.eq_ignore_ascii_case("REPLY") => Method::Reply,
        Some(value) if value.eq_ignore_ascii_case("CANCEL") => Method::Cancel,
        Some(value) if value.eq_ignore_ascii_case("COUNTER") => Method::Counter,
        Some(value) if value.eq_ignore_ascii_case("PUBLISH") => Method::Publish,
        None => Method::Publish,
        _ => Method::Request,
    };
    let zones = Zones::read(&calendar);
    Ok(calendar
        .components
        .iter()
        .filter_map(event_of)
        .map(|event| invitation_of(&event, method, &zones))
        .collect())
}

fn invitation_of(event: &Block<'_>, method: Method, zones: &Zones) -> Invitation {
    let cancelled = event
        .value("STATUS")
        .is_some_and(|status| status.eq_ignore_ascii_case("CANCELLED"));
    let when = when_of(event, zones);
    let organizer = event.properties.get("ORGANIZER").map(address_of);
    let mut guests: Vec<Guest> = event
        .multi
        .get("ATTENDEE")
        .into_iter()
        .flatten()
        .map(|property| Guest {
            who: address_of(property),
            answer: property
                .params()
                .get("PARTSTAT")
                .and_then(|partstat| Answer::from_partstat(partstat.value())),
            optional: property
                .params()
                .get("ROLE")
                .is_some_and(|role| role.value().eq_ignore_ascii_case("OPT-PARTICIPANT")),
        })
        .collect();
    guests.dedup_by(|a, b| a.who.email.eq_ignore_ascii_case(&b.who.email));
    Invitation {
        uid: event.value("UID").unwrap_or_default().to_string(),
        sequence: event
            .value("SEQUENCE")
            .and_then(|value| value.trim().parse().ok())
            .unwrap_or(0),
        method: if cancelled { Method::Cancel } else { method },
        summary: text_of(event, "SUMMARY").unwrap_or_default(),
        when,
        location: text_of(event, "LOCATION"),
        description: text_of(event, "DESCRIPTION"),
        organizer,
        guests,
        repeats: event
            .value("RRULE")
            .and_then(|rule| recurrence::in_words(rule, start_year(&when))),
        occurrence: event
            .properties
            .get("RECURRENCE-ID")
            .map(|property| occurrence_of(property, zones)),
        zone: event
            .properties
            .get("DTSTART")
            .and_then(|start| zone_of(start, zones)),
        rules: rules_of(event, zones),
    }
}

/// The zone a `DTSTART` is written in: its `TZID` as an IANA name, or
/// UTC for a time that ends in `Z`.
fn zone_of(start: &Property, zones: &Zones) -> Option<String> {
    match DatePerhapsTime::from_property(start)? {
        DatePerhapsTime::DateTime(CalendarDateTime::Utc(_)) => Some("UTC".to_string()),
        DatePerhapsTime::DateTime(CalendarDateTime::WithTimezone { tzid, .. }) => zones.iana(&tzid),
        _ => None,
    }
}

/// The lines that make an event repeat, each whole with its parameters,
/// which is how Google's `recurrence` holds them. A `TZID` goes through
/// [`Zones::iana`] as the `DTSTART`'s does, so an Outlook `EXDATE` names a
/// zone `rrule` can read.
fn rules_of(event: &Block<'_>, zones: &Zones) -> Vec<String> {
    let mut lines = Vec::new();
    for name in ["RRULE", "RDATE", "EXDATE"] {
        let single = event.properties.get(name).into_iter();
        let many = event.multi.get(name).into_iter().flatten();
        for property in single.chain(many) {
            let mut line = name.to_string();
            for parameter in property.params().values() {
                line.push_str(&format!(
                    ";{}={}",
                    parameter.key().to_ascii_uppercase(),
                    reply::parameter(parameter.value())
                ));
            }
            line.push(':');
            line.push_str(property.value().trim());
            lines.push(crate::calendar::rename_zone(&line, &|tzid| {
                zones.iana(tzid)
            }));
        }
    }
    lines
}

/// The occurrence a `RECURRENCE-ID` names, kept both as the organizer
/// wrote it and as an instant.
fn occurrence_of(property: &Property, zones: &Zones) -> Occurrence {
    let mut written = String::new();
    for parameter in property.params().values() {
        written.push_str(&format!(
            ";{}={}",
            parameter.key().to_ascii_uppercase(),
            reply::parameter(parameter.value())
        ));
    }
    written.push(':');
    written.push_str(property.value().trim());
    let at = match DatePerhapsTime::from_property(property) {
        Some(DatePerhapsTime::DateTime(at)) => zones.instant(&at),
        Some(DatePerhapsTime::Date(day)) => zone::local_midnight(day),
        None => None,
    };
    Occurrence { written, at }
}

/// The year the event starts in, so a repeat that ends in it needs no year.
fn start_year(when: &Option<When>) -> Option<i32> {
    use chrono::Datelike;
    match when.as_ref()? {
        When::Days { first, .. } => Some(first.year()),
        When::At { starts_at, .. } => chrono::DateTime::from_timestamp_millis(*starts_at)
            .map(|at| at.with_timezone(&chrono::Local).year()),
    }
}

/// The properties of one `VEVENT`. `icalendar`'s `Component` trait cannot
/// be a trait object, and the crate types a block as an event or leaves it
/// unknown depending on how the file spelled `BEGIN`, so this holds the two
/// maps both shapes give and the rest of the module reads only these.
struct Block<'a> {
    properties: &'a BTreeMap<String, Property>,
    multi: &'a BTreeMap<String, Vec<Property>>,
}

impl Block<'_> {
    fn of<C: Component>(component: &C) -> Block<'_> {
        Block {
            properties: component.properties(),
            multi: component.multi_properties(),
        }
    }

    fn value(&self, key: &str) -> Option<&str> {
        Some(self.properties.get(key)?.value())
    }
}

/// The `VEVENT` inside a component, whether the crate typed it as an event
/// or left it as an unknown block.
fn event_of(component: &CalendarComponent) -> Option<Block<'_>> {
    match component {
        CalendarComponent::Event(event) => Some(Block::of(event)),
        CalendarComponent::Other(other)
            if other.component_kind().eq_ignore_ascii_case("VEVENT") =>
        {
            Some(Block::of(other))
        }
        _ => None,
    }
}

/// How deep blocks may sit inside each other. A calendar, its event and
/// the event's alarm make three.
const MAX_DEPTH: usize = 8;

/// One line of a file, whole and with its name in capitals, which is how
/// the rest of this module looks names up.
enum Line {
    Begin(String),
    End(String),
    /// A property in a block of its own, for the parser to read alone.
    Property(String),
    Blank,
    /// A line whose name is not one a calendar should have, for the parser
    /// to judge. What it refuses too makes the file unreadable.
    Other(String),
}

/// What a calendar calls its properties (RFC 5545 section 3.8, 7986, 9073).
const PROPERTIES: &[&str] = &[
    "ATTACH",
    "ATTENDEE",
    "CALSCALE",
    "CATEGORIES",
    "CLASS",
    "COLOR",
    "COMMENT",
    "COMPLETED",
    "CONFERENCE",
    "CONTACT",
    "CREATED",
    "DESCRIPTION",
    "DTEND",
    "DTSTAMP",
    "DTSTART",
    "DUE",
    "DURATION",
    "EXDATE",
    "EXRULE",
    "FREEBUSY",
    "GEO",
    "IMAGE",
    "LAST-MODIFIED",
    "LOCATION",
    "METHOD",
    "NAME",
    "ORGANIZER",
    "PERCENT-COMPLETE",
    "PRIORITY",
    "PRODID",
    "RDATE",
    "RECURRENCE-ID",
    "REFRESH-INTERVAL",
    "RELATED-TO",
    "REPEAT",
    "REQUEST-STATUS",
    "RESOURCES",
    "RRULE",
    "SEQUENCE",
    "SOURCE",
    "STATUS",
    "STYLED-DESCRIPTION",
    "SUMMARY",
    "TRANSP",
    "TRIGGER",
    "TZID",
    "TZNAME",
    "TZOFFSETFROM",
    "TZOFFSETTO",
    "TZURL",
    "UID",
    "URL",
    "VERSION",
];

/// The block a `BEGIN` or `END` line names, whichever `key` asks for. What
/// stands after the name, as in `END:VALARM_`, is no part of it.
fn block_name(line: &str, key: &str) -> Option<String> {
    let (written, value) = line.split_once(':')?;
    let value = value.trim_start();
    let end = value
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
        .unwrap_or(value.len());
    (written.trim().eq_ignore_ascii_case(key) && end > 0).then(|| value[..end].to_ascii_uppercase())
}

/// The blocks a calendar holds (RFC 5545 section 3.6).
const BLOCKS: &[&str] = &[
    "VCALENDAR",
    "VEVENT",
    "VTODO",
    "VJOURNAL",
    "VFREEBUSY",
    "VTIMEZONE",
    "STANDARD",
    "DAYLIGHT",
    "VALARM",
];

/// Whether an indented line begins or ends a block. A fold may well fall
/// before the word in a description that says "End: 10:00", so only a real
/// block's name counts.
fn indented_block(line: &str) -> bool {
    ["BEGIN", "END"]
        .iter()
        .filter_map(|key| block_name(line, key))
        .any(|name| BLOCKS.contains(&name.as_str()))
}

/// Whether `line` can only be the start of a line of its own.
fn starts_a_line(line: &str) -> bool {
    ["BEGIN", "END"]
        .iter()
        .any(|key| block_name(line, key).is_some())
        || property_name(line)
            .is_some_and(|name| name.starts_with("X-") || PROPERTIES.contains(&name.as_str()))
}

/// How far a line has come: whether it has parameters, is inside quotes,
/// and has reached the colon its value starts at.
#[derive(Default)]
struct Reached {
    parameters: bool,
    quoted: bool,
    value: bool,
}

impl Reached {
    fn read(&mut self, more: &str) {
        for c in more.chars() {
            match c {
                _ if self.value => return,
                '"' => self.quoted = !self.quoted,
                ':' if !self.quoted => self.value = true,
                ';' => self.parameters = true,
                _ => {}
            }
        }
    }
}

/// The lines of a file. Mailers send lone newlines, a byte-order mark and
/// lowercase `begin:vevent`, and fold a long line over several. Some break
/// a line inside its parameters with no fold, which can only go on in the
/// next, and some indent a `BEGIN:VEVENT`, which is no fold.
fn lines_of(ics: &str) -> Vec<Line> {
    let mut whole: Vec<String> = Vec::new();
    // Of the last line, kept as it grows: reading it again for each piece
    // would cost the square of a long one.
    let mut reached = Reached::default();
    for line in ics.trim_start_matches('\u{feff}').split('\n') {
        let line = line.trim_end_matches('\r');
        match (line.strip_prefix([' ', '\t']), whole.last_mut()) {
            (Some(_), _) if indented_block(line) => {
                whole.push(line.trim().to_string());
                reached = Reached::default();
                reached.read(line);
            }
            (Some(rest), Some(last)) => {
                last.push_str(rest);
                reached.read(rest);
            }
            (None, Some(last)) if reached.parameters && !reached.value && !starts_a_line(line) => {
                last.push_str(line);
                reached.read(line);
            }
            _ => {
                whole.push(line.to_string());
                reached = Reached::default();
                reached.read(line);
            }
        }
    }
    whole
        .iter()
        .map(|line| {
            if let Some(name) = block_name(line, "BEGIN") {
                Line::Begin(name)
            } else if let Some(name) = block_name(line, "END") {
                Line::End(name)
            } else if let Some(name) = property_name(line) {
                Line::Property(format!(
                    "BEGIN:X\r\n{name}{}\r\nEND:X\r\n",
                    &line[name.len()..]
                ))
            } else if line.trim().is_empty() {
                Line::Blank
            } else {
                Line::Other(format!("BEGIN:X\r\n{line}\r\nEND:X\r\n"))
            }
        })
        .collect()
}

/// The calendar `lines` hold, or the blocks themselves when no calendar
/// goes around them.
///
/// The parser reads one line at a time and the blocks are put together
/// here. Given the whole file it calls itself for each block in a block,
/// so a file with thousands of them overflowed the stack and ended the
/// app, and a line written to run on into the next could hide that from
/// any count made beforehand.
fn blocks_of(lines: &[Line]) -> Result<icalendar::parser::Calendar<'_>, String> {
    let mut open: Vec<(usize, Parsed<'_>)> = Vec::new();
    let mut done: Vec<Parsed<'_>> = Vec::new();
    for (at, line) in lines.iter().enumerate() {
        if open.len() > MAX_DEPTH {
            return Err(format!("too many blocks inside each other at line {at}"));
        }
        match (line, open.last_mut()) {
            (Line::Begin(name), _) => open.push((
                at + 1,
                Parsed {
                    name: name.clone().into(),
                    properties: Vec::new(),
                    components: Vec::new(),
                },
            )),
            (Line::End(name), Some((began, top))) => {
                if top.name.as_ref() != name {
                    return Err(format!("the block at line {began} has no end"));
                }
                let (_, block) = open.pop().expect("a block is open");
                match open.last_mut() {
                    Some((_, around)) => around.components.push(block),
                    None => done.push(block),
                }
            }
            // One line the parser cannot read costs the event that line.
            (Line::Property(text), Some((_, top))) => {
                let read = icalendar::parser::read_calendar_simple(text).unwrap_or_default();
                top.properties
                    .extend(read.into_iter().flat_map(|x| x.properties));
            }
            (Line::Other(text), Some((began, _)))
                if icalendar::parser::read_calendar_simple(text).is_err() =>
            {
                return Err(format!("text with no name in the block at line {began}"));
            }
            _ => {}
        }
    }
    if let Some((began, _)) = open.first() {
        return Err(format!("the block at line {began} has no end"));
    }
    if done.is_empty() {
        return Err("there is no calendar in the text".to_string());
    }
    // A file may hold several calendars. One asks for one thing, so the
    // first METHOD counts, and a calendar with another stays out: its
    // events would be read as something they are not.
    let method_of = |block: &Parsed<'_>| {
        let method = block.properties.iter().find(|p| p.name == "METHOD")?;
        Some(method.val.as_ref().trim().to_ascii_uppercase())
    };
    let method = done.iter().find_map(method_of);
    let mut calendar = icalendar::parser::Calendar {
        properties: Vec::new(),
        components: Vec::new(),
    };
    for block in done {
        if block.name != "VCALENDAR" {
            calendar.components.push(block);
            continue;
        }
        let own = method_of(&block);
        if own.is_some() && own != method {
            continue;
        }
        if own.is_some() || calendar.properties.is_empty() {
            calendar.properties = block.properties;
        }
        calendar.components.extend(block.components);
    }
    Ok(calendar)
}

/// The property name a line opens with, in capitals, or `None` when it
/// holds no name.
fn property_name(line: &str) -> Option<String> {
    let end = line.find([';', ':'])?;
    let name = &line[..end];
    (!name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
        .then(|| name.to_ascii_uppercase())
}

/// A property's value with the control characters taken out. Outlook sends
/// a stray `\u{0}` often enough to be worth guarding, and a label with one
/// in it draws a box in GTK.
fn text_of(event: &Block<'_>, key: &str) -> Option<String> {
    let value: String = event
        .value(key)?
        .chars()
        .filter(|c| !c.is_control() || *c == '\n' || *c == '\t')
        .collect();
    let trimmed = value.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

/// The address in an `ORGANIZER` or `ATTENDEE`, with the `CN` parameter as
/// its name. The value is a `mailto:` URI in every invitation worth
/// showing, but Outlook sometimes sends a bare address.
fn address_of(property: &Property) -> Address {
    let email = property
        .value()
        .trim()
        .trim_start_matches("mailto:")
        .trim_start_matches("MAILTO:")
        .trim()
        .to_string();
    let name = property
        .params()
        .get("CN")
        .map(|cn| cn.value().trim().to_string())
        .filter(|cn| !cn.is_empty() && !cn.eq_ignore_ascii_case(&email));
    Address { name, email }
}

/// When the event runs, read from `DTSTART` with `DTEND` or `DURATION`.
fn when_of(event: &Block<'_>, zones: &Zones) -> Option<When> {
    let start = DatePerhapsTime::from_property(event.properties.get("DTSTART")?)?;
    let end = event
        .properties
        .get("DTEND")
        .and_then(DatePerhapsTime::from_property);
    let length = event.value("DURATION").and_then(recurrence::duration);
    match (&start, &end) {
        // An all-day event ends the day before its exclusive DTEND. One
        // that gives no DTEND covers its single day.
        (DatePerhapsTime::Date(first), Some(DatePerhapsTime::Date(after))) => Some(When::Days {
            first: *first,
            last: after
                .checked_sub_signed(Duration::days(1))
                .map_or(*first, |last| last.max(*first)),
        }),
        (DatePerhapsTime::Date(first), _) => {
            let last = length
                .and_then(|length| length.checked_sub(&Duration::days(1)))
                .and_then(|length| first.checked_add_signed(length))
                .map_or(*first, |last| last.max(*first));
            Some(When::Days {
                first: *first,
                last,
            })
        }
        (DatePerhapsTime::DateTime(start), _) => {
            let starts_at = zones.instant(start)?;
            let ends_at = match end {
                Some(DatePerhapsTime::DateTime(end)) => zones.instant(&end),
                Some(DatePerhapsTime::Date(day)) => zone::local_midnight(day),
                None => length.and_then(|length| starts_at.checked_add(length.num_milliseconds())),
            };
            Some(When::At {
                starts_at,
                ends_at: ends_at.filter(|end| *end >= starts_at),
            })
        }
    }
}

/// A naive time read as if it were in `offset` seconds east of UTC.
pub(crate) fn at_offset(naive: NaiveDateTime, offset: i32) -> Option<EpochMillis> {
    chrono::FixedOffset::east_opt(offset)?
        .from_local_datetime(&naive)
        .earliest()
        .map(|when| when.timestamp_millis())
}

/// The instant a `CalendarDateTime` names, for the forms that carry their
/// own zone. `WithTimezone` needs the calendar's `VTIMEZONE` blocks and
/// goes through [`Zones`] instead.
pub(crate) fn plain_instant(when: &CalendarDateTime) -> Option<EpochMillis> {
    match when {
        CalendarDateTime::Utc(at) => Some(at.timestamp_millis()),
        CalendarDateTime::Floating(naive) => chrono::Local
            .from_local_datetime(naive)
            .earliest()
            .map(|at| at.timestamp_millis()),
        CalendarDateTime::WithTimezone { .. } => None,
    }
}
