//! What mail says about a stay, a trip, an order, a bill or an account:
//! one provider-neutral model, the rules that read it out of schema.org
//! markup, `.pkpass` files and plain mail, and the rules that merge several
//! mails about one booking. Nothing here touches the network, the store or
//! GTK, so every rule is a plain function with a test.

use serde::{Deserialize, Serialize};

use crate::EpochMillis;

pub mod account;
pub mod airports;
pub mod calendar;
mod change;
mod likely;
pub mod pass;
mod schema;
pub mod status;
mod thing;
pub mod time;

pub use change::{Change, Field, changes, merge};
pub use likely::{Meta, fold, is_boarding_file, likely, registrable};
pub use pass::Pass;
pub use schema::{Mail, from_pass, from_things, group};
pub use thing::{HttpsUrl, Thing, Value};
pub use time::{Clock, Day, Written, Zone, Zoned, duration_minutes};

/// The kinds of booking, as the store keeps them in `bookings.kind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tag {
    Stay,
    Flight,
    Order,
    Journey,
    RentalCar,
    Ride,
    Table,
    Ticket,
    Appointment,
    Bill,
    Subscription,
    Code,
    SignIn,
    Link,
    Deadline,
}

impl Tag {
    pub const ALL: [Tag; 15] = [
        Tag::Stay,
        Tag::Flight,
        Tag::Order,
        Tag::Journey,
        Tag::RentalCar,
        Tag::Ride,
        Tag::Table,
        Tag::Ticket,
        Tag::Appointment,
        Tag::Bill,
        Tag::Subscription,
        Tag::Code,
        Tag::SignIn,
        Tag::Link,
        Tag::Deadline,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Tag::Stay => "stay",
            Tag::Flight => "flight",
            Tag::Order => "order",
            Tag::Journey => "journey",
            Tag::RentalCar => "rental_car",
            Tag::Ride => "ride",
            Tag::Table => "table",
            Tag::Ticket => "ticket",
            Tag::Appointment => "appointment",
            Tag::Bill => "bill",
            Tag::Subscription => "subscription",
            Tag::Code => "code",
            Tag::SignIn => "sign_in",
            Tag::Link => "link",
            Tag::Deadline => "deadline",
        }
    }

    pub fn parse(text: &str) -> Option<Tag> {
        Tag::ALL.into_iter().find(|tag| tag.as_str() == text)
    }
}

/// What tells one booking from another across mails: the kind, the
/// sender's registrable domain and the reference the sender gave it, or a
/// fingerprint of the facts when it gave none.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Key {
    pub tag: Tag,
    pub sender: String,
    pub reference: String,
}

/// Prefix of a reference made from the facts, not given by the sender.
pub const FINGERPRINT: &str = "fp:";
/// Prefix of the reference of a booking read from mail whose sender could
/// not be verified, so it never merges with a verified one.
pub const UNVERIFIED: &str = "unverified:";

impl Key {
    pub fn new(tag: Tag, sender: &str, reference: Option<&str>, fingerprint: &str) -> Key {
        let reference = match reference.map(str::trim).filter(|r| !r.is_empty()) {
            Some(given) => given.to_string(),
            None => format!("{FINGERPRINT}{fingerprint}"),
        };
        Key {
            tag,
            sender: sender.to_string(),
            reference,
        }
    }

    /// The reference the sender gave, if it gave one.
    pub fn given(&self) -> Option<&str> {
        let bare = self
            .reference
            .strip_prefix(UNVERIFIED)
            .unwrap_or(&self.reference);
        (!bare.starts_with(FINGERPRINT)).then_some(bare)
    }

    pub fn unverified(mut self) -> Key {
        if !self.reference.starts_with(UNVERIFIED) {
            self.reference.insert_str(0, UNVERIFIED);
        }
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Confirmed,
    Pending,
    Cancelled { on: EpochMillis },
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            State::Confirmed => "confirmed",
            State::Pending => "pending",
            State::Cancelled { .. } => "cancelled",
        }
    }

    pub fn cancelled(self) -> bool {
        matches!(self, State::Cancelled { .. })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Markup,
    Rules,
    Pass,
    Assistant,
}

impl Source {
    /// The stored word. `bookings.source` holds `markup` or `assistant`,
    /// and the pass and the rules read the mail without a model, as markup
    /// does.
    pub fn as_str(self) -> &'static str {
        match self {
            Source::Assistant => "assistant",
            _ => "markup",
        }
    }
}

/// An amount in minor units and an ISO 4217 code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Money {
    pub minor: i64,
    pub currency: String,
}

/// The number of decimals a currency has, 2 unless the table says so.
fn exponent(currency: &str) -> u32 {
    match currency {
        "JPY" | "KRW" | "VND" | "CLP" | "ISK" | "UGX" | "PYG" | "RWF" | "XAF" | "XOF" => 0,
        "BHD" | "KWD" | "OMR" | "JOD" | "TND" => 3,
        _ => 2,
    }
}

impl Money {
    /// Reads `86.40` or `1,234.50` or `86` with a three-letter currency.
    /// A value with a symbol or other text is no price.
    pub fn parse(amount: &str, currency: &str) -> Option<Money> {
        let currency = currency.trim().to_ascii_uppercase();
        if currency.len() != 3 || !currency.bytes().all(|b| b.is_ascii_uppercase()) {
            return None;
        }
        let amount = amount.trim();
        // "86,40" is a decimal comma; "1,234.50" and "1,234" use it to group.
        let decimal_comma = !amount.contains('.')
            && amount.matches(',').count() == 1
            && amount
                .rsplit(',')
                .next()
                .is_some_and(|f| (1..=2).contains(&f.len()));
        let amount = match decimal_comma {
            true => amount.replace(',', "."),
            false => amount.replace(',', ""),
        };
        let (whole, fraction) = amount.split_once('.').unwrap_or((&amount, ""));
        let digits = exponent(&currency) as usize;
        if whole.is_empty()
            || whole.len() > 12
            || fraction.len() > digits.max(2)
            || !whole
                .bytes()
                .chain(fraction.bytes())
                .all(|b| b.is_ascii_digit())
        {
            return None;
        }
        let mut minor: i64 = whole.parse().ok()?;
        let mut fraction = fraction.to_string();
        while fraction.len() < digits {
            fraction.push('0');
        }
        fraction.truncate(digits);
        minor = minor
            .checked_mul(10_i64.pow(digits as u32))?
            .checked_add(fraction.parse().unwrap_or(0))?;
        Some(Money { minor, currency })
    }

    /// The amount as a decimal with its exponent, `86.40`.
    pub fn amount(&self) -> String {
        let digits = exponent(&self.currency);
        if digits == 0 {
            return self.minor.to_string();
        }
        let unit = 10_i64.pow(digits);
        format!(
            "{}.{:0width$}",
            self.minor / unit,
            self.minor % unit,
            width = digits as usize
        )
    }
}

#[cfg(test)]
mod money_tests {
    use super::Money;

    #[test]
    fn a_price_reads_with_a_point_a_decimal_comma_or_grouping() {
        let amount = |text: &str, currency: &str| Money::parse(text, currency).map(|m| m.amount());
        assert_eq!(amount("86.40", "EUR"), Some("86.40".into()));
        assert_eq!(amount("86,40", "EUR"), Some("86.40".into()));
        assert_eq!(amount("1,234.50", "USD"), Some("1234.50".into()));
        assert_eq!(amount("1,234", "USD"), Some("1234.00".into()));
        assert_eq!(amount("5000", "JPY"), Some("5000".into()));
        assert_eq!(amount("€86.40", "EUR"), None);
        assert_eq!(amount("86.40", "EURO"), None);
    }
}

/// A place by name, with the address and coordinates the markup gave.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Place {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    /// Latitude and longitude in millionths of a degree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub geo: Option<(i32, i32)>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stay {
    pub place: Place,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<HttpsUrl>,
    pub check_in: Option<Zoned>,
    pub check_out: Option<Zoned>,
    pub adults: Option<u8>,
    pub children: Option<u8>,
    pub guest: Option<String>,
    pub rooms: Vec<String>,
}

/// One flight of a trip.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Leg {
    pub airline: Option<String>,
    pub airline_code: Option<String>,
    pub number: String,
    pub from: Stop,
    pub to: Stop,
    pub departs: Zoned,
    pub arrives: Option<Zoned>,
    pub terminal: Option<String>,
    pub gate: Option<String>,
    pub seat: Option<String>,
    pub cabin: Option<String>,
    /// What the assistant read; schema.org has no field for baggage.
    pub baggage: Option<String>,
    /// The boarding pass token the markup carried.
    pub pass: Option<String>,
}

/// An airport or a station: its code or name and its city.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stop {
    pub code: String,
    pub city: Option<String>,
}

impl Leg {
    /// The boarding pass as the data of a QR code, when the markup gave it
    /// as one. Other barcode types draw nothing, and a token past what a
    /// code can hold is no pass.
    pub fn qr_data(&self) -> Option<&str> {
        let data = self.pass.as_deref()?.strip_prefix("qrCode:")?;
        (!data.is_empty() && data.len() <= 1_500).then_some(data)
    }

    /// Airline, number and local departure date: what a later mail about
    /// the same flight has in common with this one.
    pub fn key(&self) -> String {
        let airline = self.airline_code.as_deref().unwrap_or_default();
        let number = self.number.trim_start_matches(airline);
        format!(
            "{airline}{number}@{}",
            self.departs.day().map_or(0, |d| d.0)
        )
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trip {
    pub passenger: Option<String>,
    pub legs: Vec<Leg>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    pub name: String,
    pub image: Option<HttpsUrl>,
    pub quantity: u16,
    pub price: Option<Money>,
}

/// How far a parcel has come.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    Ordered,
    Shipped,
    OutForDelivery,
    ReadyForPickup,
    Delivered,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Parcel {
    pub carrier: Option<String>,
    pub tracking: Option<String>,
    pub from: Option<Zoned>,
    pub until: Option<Zoned>,
    /// Where to follow this parcel, when the sender signed the mail.
    #[serde(default)]
    pub track: Option<HttpsUrl>,
    pub step: Step,
    /// The date of the first mail to report each step.
    pub steps: Vec<(Step, EpochMillis)>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Order {
    pub shop: String,
    /// The shop's logo, when the sender signed the mail.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logo: Option<HttpsUrl>,
    pub number: Option<String>,
    pub placed: Option<Zoned>,
    pub total: Option<Money>,
    pub items: Vec<Item>,
    /// Items read beyond the 20 kept.
    pub more: u32,
    pub parcels: Vec<Parcel>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Train,
    Bus,
    Ferry,
}

/// One ride of a journey by train, bus or ferry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hop {
    pub carrier: Option<String>,
    pub number: Option<String>,
    pub from: Place,
    pub to: Place,
    pub departs: Zoned,
    pub arrives: Option<Zoned>,
    pub platform: Option<String>,
    pub coach: Option<String>,
    pub seat: Option<String>,
}

impl Hop {
    pub fn key(&self) -> String {
        format!(
            "{}{}@{}",
            self.carrier.as_deref().unwrap_or_default(),
            self.number.as_deref().unwrap_or_default(),
            self.departs.day().map_or(0, |d| d.0)
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Journey {
    pub mode: Mode,
    pub passenger: Option<String>,
    pub hops: Vec<Hop>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RentalCar {
    pub company: String,
    pub pickup: Place,
    pub pickup_at: Zoned,
    pub dropoff: Option<Place>,
    pub dropoff_at: Option<Zoned>,
    pub car: Option<String>,
    pub driver: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ride {
    pub service: String,
    pub pickup: Place,
    /// Where the ride ends, when the mail says; the time is only an
    /// estimate, so the card draws it hollow.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dropoff: Option<Place>,
    pub at: Zoned,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Table {
    pub place: Place,
    pub at: Zoned,
    pub party: Option<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ticket {
    pub event: String,
    pub venue: Option<Place>,
    pub start: Zoned,
    pub end: Option<Zoned>,
    pub section: Option<String>,
    pub row: Option<String>,
    pub seat: Option<String>,
    pub count: Option<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Appointment {
    pub who: String,
    pub place: Option<Place>,
    pub at: Zoned,
    pub what: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bill {
    pub biller: String,
    pub amount: Option<Money>,
    pub due: Option<Zoned>,
    pub paid: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Subscription {
    pub service: String,
    pub amount: Option<Money>,
    /// When it renews, or when the trial ends.
    pub ends: Option<Zoned>,
    pub trial: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Code {
    /// The registrable domain the signature vouches for.
    pub service: String,
    /// What the sender calls itself, which anyone can write: shown only
    /// beside the domain.
    #[serde(default)]
    pub name: Option<String>,
    pub code: String,
    /// The instant it stops working, when the mail says how long it lasts.
    pub expires: Option<EpochMillis>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignIn {
    pub service: String,
    #[serde(default)]
    pub name: Option<String>,
    pub device: Option<String>,
    pub place: Option<String>,
    pub when: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Purpose {
    Confirm,
    Reset,
    SignIn,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountLink {
    pub service: String,
    #[serde(default)]
    pub name: Option<String>,
    pub purpose: Purpose,
    pub expires: Option<EpochMillis>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Deadline {
    pub sender: String,
    pub what: String,
    pub due: Zoned,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Kind {
    Stay(Stay),
    Flight(Trip),
    Order(Order),
    Journey(Journey),
    RentalCar(RentalCar),
    Ride(Ride),
    Table(Table),
    Ticket(Ticket),
    Appointment(Appointment),
    Bill(Bill),
    Subscription(Subscription),
    Code(Code),
    SignIn(SignIn),
    Link(AccountLink),
    Deadline(Deadline),
}

impl Kind {
    pub fn tag(&self) -> Tag {
        match self {
            Kind::Stay(_) => Tag::Stay,
            Kind::Flight(_) => Tag::Flight,
            Kind::Order(_) => Tag::Order,
            Kind::Journey(_) => Tag::Journey,
            Kind::RentalCar(_) => Tag::RentalCar,
            Kind::Ride(_) => Tag::Ride,
            Kind::Table(_) => Tag::Table,
            Kind::Ticket(_) => Tag::Ticket,
            Kind::Appointment(_) => Tag::Appointment,
            Kind::Bill(_) => Tag::Bill,
            Kind::Subscription(_) => Tag::Subscription,
            Kind::Code(_) => Tag::Code,
            Kind::SignIn(_) => Tag::SignIn,
            Kind::Link(_) => Tag::Link,
            Kind::Deadline(_) => Tag::Deadline,
        }
    }

    /// The first and last instant of the booking, for pruning and sorting.
    pub fn span(&self) -> (Option<EpochMillis>, Option<EpochMillis>) {
        let at = |z: &Option<Zoned>| z.as_ref().and_then(|z| z.at.or(Some(z.local * 1000)));
        match self {
            Kind::Stay(s) => (at(&s.check_in), at(&s.check_out)),
            Kind::Flight(t) => (
                t.legs.first().and_then(|l| at(&Some(l.departs.clone()))),
                t.legs.last().and_then(|l| at(&l.arrives)),
            ),
            Kind::Order(o) => (
                at(&o.placed),
                o.parcels.iter().filter_map(|p| at(&p.until)).max(),
            ),
            Kind::Journey(j) => (
                j.hops.first().and_then(|h| at(&Some(h.departs.clone()))),
                j.hops.last().and_then(|h| at(&h.arrives)),
            ),
            Kind::RentalCar(c) => (at(&Some(c.pickup_at.clone())), at(&c.dropoff_at)),
            Kind::Ride(r) => (at(&Some(r.at.clone())), None),
            Kind::Table(t) => (at(&Some(t.at.clone())), None),
            Kind::Ticket(t) => (at(&Some(t.start.clone())), at(&t.end)),
            Kind::Appointment(a) => (at(&Some(a.at.clone())), None),
            Kind::Bill(b) => (at(&b.due), at(&b.due)),
            Kind::Subscription(s) => (None, at(&s.ends)),
            Kind::Code(c) => (c.expires, c.expires),
            Kind::SignIn(_) | Kind::Link(_) => (None, None),
            Kind::Deadline(d) => (at(&Some(d.due.clone())), at(&Some(d.due.clone()))),
        }
    }
}

/// Where a card sends the reader. Each link is https or absent.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Links {
    pub manage: Option<HttpsUrl>,
    pub check_in: Option<HttpsUrl>,
    pub order: Option<HttpsUrl>,
    pub track: Option<HttpsUrl>,
    pub ticket: Option<HttpsUrl>,
    pub pay: Option<HttpsUrl>,
    /// The sender's own link for the one button of an account mail.
    pub action: Option<HttpsUrl>,
}

impl Links {
    pub fn is_empty(&self) -> bool {
        *self == Links::default()
    }

    /// Each link of `self`, or the one `older` had where this mail has none.
    pub fn or(self, older: &Links) -> Links {
        Links {
            manage: self.manage.or_else(|| older.manage.clone()),
            check_in: self.check_in.or_else(|| older.check_in.clone()),
            order: self.order.or_else(|| older.order.clone()),
            track: self.track.or_else(|| older.track.clone()),
            ticket: self.ticket.or_else(|| older.ticket.clone()),
            pay: self.pay.or_else(|| older.pay.clone()),
            action: self.action.or_else(|| older.action.clone()),
        }
    }
}

/// One booking: its facts, its state and where they came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Booking {
    pub key: Key,
    pub kind: Kind,
    pub state: State,
    pub source: Source,
    /// The sender's domain signed the mail the facts came from.
    pub verified: bool,
    /// The `Date` of the message the facts were last taken from.
    pub version_at: EpochMillis,
    pub links: Links,
    /// What the last version replaced.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub before: Vec<Change>,
}

/// The most a stored booking may take, in bytes of JSON.
pub const BODY_LIMIT: usize = 16 * 1024;

impl Booking {
    /// The booking's JSON, or `None` when it is over [`BODY_LIMIT`].
    pub fn to_json(&self) -> Option<String> {
        serde_json::to_string(self)
            .ok()
            .filter(|json| json.len() <= BODY_LIMIT)
    }
}

mod brief;
pub use brief::{BRIEF_LIMIT, Brief, Gist};

/// The account's own receiving server, which is whose
/// `Authentication-Results` can be believed.
#[derive(Debug, Clone, Copy)]
pub struct Receiver<'a> {
    pub provider: crate::Provider,
    /// The host of the account's IMAP or POP3 server, or of its JMAP
    /// session, when it has one.
    pub host: Option<&'a str>,
}

/// Hosts whose own mail carries a header with no authserv-id: Microsoft's.
const KEYLESS: [&str; 5] = [
    "office365.com",
    "outlook.com",
    "hotmail.com",
    "live.com",
    "microsoft.com",
];

/// Receiving hosts whose authserv-id sits under another registrable domain:
/// the host the account connects to, and the domains its header may name.
const PAIRS: [(&str, &[&str]); 8] = [
    ("fastmail.com", &["messagingengine.com", "fastmail.com"]),
    ("fastmail.fm", &["messagingengine.com", "fastmail.com"]),
    ("messagingengine.com", &["messagingengine.com"]),
    ("me.com", &["icloud.com", "me.com", "apple.com"]),
    ("icloud.com", &["icloud.com", "me.com", "apple.com"]),
    ("aol.com", &["aol.com", "yahoo.com"]),
    ("gmail.com", &["google.com"]),
    ("googlemail.com", &["google.com"]),
];

/// Whether the sender's own domain signed a mail, by the account's own
/// receiving server's word. Only the topmost `Authentication-Results`
/// header is read (the reader takes the first), since a sender can add
/// lines below the real one, and any server can add lines above it, so the
/// header counts only when it comes from this account's server:
/// - Gmail: `mx.google.com`.
/// - Microsoft, on a Microsoft account or an IMAP host of Microsoft's: the
///   header has no authserv-id, so the lack of one is the sign.
/// - Any other IMAP, POP3 or JMAP account: an authserv-id under the same
///   registrable domain as the host the account connects to, or one the
///   table of known pairs names (Fastmail's `messagingengine.com`, iCloud).
pub fn verified(
    receiver: &Receiver<'_>,
    authentication: Option<&crate::Authentication>,
    from_domain: &str,
) -> bool {
    let Some(auth) = authentication else {
        return false;
    };
    let signed = auth
        .dkim
        .iter()
        .any(|domain| registrable(domain).as_deref() == Some(from_domain));
    signed && trusts(receiver, auth.server.as_deref())
}

/// Whether a server name found in a header is the account's own receiving
/// server, by the rules `verified` lists. `None` is a header with no
/// authserv-id. The same test judges the `by` host of a `Received` line,
/// which the same server wrote.
pub(crate) fn trusts(receiver: &Receiver<'_>, name: Option<&str>) -> bool {
    use crate::Provider;
    let host = receiver.host.and_then(registrable);
    let server = name.and_then(registrable);
    match (receiver.provider, name) {
        (Provider::Gmail, server) => server == Some("mx.google.com"),
        (Provider::Microsoft, None) => true,
        (Provider::Microsoft, Some(_)) => server.as_deref().is_some_and(|s| KEYLESS.contains(&s)),
        (Provider::Imap | Provider::Pop3 | Provider::Jmap | Provider::Ews, None) => {
            host.as_deref().is_some_and(|h| KEYLESS.contains(&h))
        }
        (Provider::Imap | Provider::Pop3 | Provider::Jmap | Provider::Ews, Some(_)) => {
            match (host.as_deref(), server.as_deref()) {
                (Some(host), Some(server)) => {
                    host == server
                        // Microsoft's own servers write `mx.microsoft.com 1`
                        // whatever the host an IMAP account connects to.
                        || (KEYLESS.contains(&host) && KEYLESS.contains(&server))
                        || PAIRS
                            .iter()
                            .any(|(known, names)| *known == host && names.contains(&server))
                }
                _ => false,
            }
        }
        (Provider::CalDav | Provider::Feeds | Provider::Local, _) => false,
    }
}

/// Whether a `Received` line's `by` host is the account's own server at the
/// door mail comes in by. Exchange Online writes a line for every hop inside
/// Microsoft, and those speak TLS to each other whatever the sender did, so
/// only the `...mail.protection.outlook.com` line, where the sender's server
/// connected, tells about the sender's hop.
pub(crate) fn front_door(receiver: &Receiver<'_>, by: &str) -> bool {
    let microsoft = registrable(by).is_some_and(|r| KEYLESS.contains(&r.as_str()));
    trusts(receiver, Some(by)) && (!microsoft || by.contains(".protection."))
}

#[cfg(test)]
mod verified_tests {
    use super::*;
    use crate::{Authentication, Provider};

    fn auth(server: Option<&str>, signer: &str) -> Authentication {
        Authentication {
            server: server.map(str::to_string),
            dkim: vec![signer.to_string()],
            ..Authentication::default()
        }
    }

    fn check(provider: Provider, host: Option<&str>, header: &Authentication, from: &str) -> bool {
        verified(&Receiver { provider, host }, Some(header), from)
    }

    #[test]
    fn each_provider_trusts_its_own_shape_and_nothing_else() {
        let gmail = auth(Some("mx.google.com"), "example.com");
        let keyless = auth(None, "example.com");
        // What Exchange Online writes: `mx.microsoft.com 1; ...`.
        let microsoft = auth(Some("mx.microsoft.com"), "example.com");
        let fastmail = auth(Some("mx6.messagingengine.com"), "example.com");
        let own = auth(Some("mail.example.net"), "example.com");
        let icloud = auth(Some("mx.icloud.com"), "example.com");
        // (provider, host, header, should verify)
        let table: [(Provider, Option<&str>, &Authentication, bool); 20] = [
            (Provider::Gmail, None, &gmail, true),
            (Provider::Gmail, None, &keyless, false),
            (
                Provider::Gmail,
                None,
                &auth(Some("mx.attacker.example"), "example.com"),
                false,
            ),
            (Provider::Microsoft, None, &keyless, true),
            (Provider::Microsoft, None, &microsoft, true),
            (
                Provider::Imap,
                Some("outlook.office365.com"),
                &microsoft,
                true,
            ),
            (
                Provider::Imap,
                Some("outlook.office365.com"),
                &keyless,
                true,
            ),
            (Provider::Imap, Some("imap.example.net"), &keyless, false),
            (Provider::Imap, Some("imap.fastmail.com"), &fastmail, true),
            (Provider::Jmap, Some("api.fastmail.com"), &fastmail, true),
            (Provider::Imap, Some("imap.example.org"), &fastmail, false),
            (Provider::Imap, Some("imap.example.net"), &own, true),
            (Provider::Pop3, Some("pop.example.net"), &own, true),
            (Provider::Pop3, Some("pop.other.org"), &own, false),
            (Provider::Imap, Some("imap.mail.me.com"), &icloud, true),
            (Provider::Imap, Some("imap.example.net"), &icloud, false),
            (Provider::Imap, None, &own, false),
            (Provider::Imap, Some("imap.example.net"), &gmail, false),
            (Provider::Microsoft, None, &gmail, false),
            (Provider::CalDav, Some("example.net"), &own, false),
        ];
        for (at, (provider, host, header, expected)) in table.into_iter().enumerate() {
            assert_eq!(
                check(provider, host, header, "example.com"),
                expected,
                "row {at}"
            );
        }
    }

    #[test]
    fn the_signer_must_share_the_senders_domain_and_a_missing_header_never_verifies() {
        let gmail = auth(Some("mx.google.com"), "other.example");
        assert!(!check(Provider::Gmail, None, &gmail, "example.com"));
        assert!(!verified(
            &Receiver {
                provider: Provider::Gmail,
                host: None
            },
            None,
            "example.com"
        ));
        let sub = auth(Some("mx.google.com"), "mail.example.com");
        assert!(check(Provider::Gmail, None, &sub, "example.com"));
    }
}
