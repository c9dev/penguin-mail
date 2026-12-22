//! schema.org markup and `.pkpass` files turned into bookings, with the
//! validation of the spec's section 4: a value of the wrong type is
//! dropped, a booking without the fields its card needs is dropped, and a
//! link survives only as `https`, and only when the sender's domain signed
//! the mail.

use chrono_tz::Tz;

use super::airports;
use super::pass::{Pass, Style, Transit};
use super::thing::{Thing, Value, clean};
use super::time::{self, Zoned};
use super::{
    Appointment, Bill, Booking, Hop, Item, Journey, Key, Kind, Leg, Links, Mode, Money, Order,
    Parcel, Place, RentalCar, Ride, Source, State, Stay, Step, Stop, Subscription, Table, Ticket,
    Trip,
};
use crate::EpochMillis;

/// Bookings a mail may hold, however much markup it carries.
const MAX_BOOKINGS: usize = 16;
/// Items read from an order, and items kept.
const ITEMS_READ: usize = 50;
const ITEMS_KEPT: usize = 20;

/// What the markup cannot vouch for: who sent the mail, when, and whether
/// the sender's domain signed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mail {
    /// The From address's registrable domain.
    pub from_domain: String,
    pub date: EpochMillis,
    pub verified: bool,
}

const RENEWAL: [&str; 9] = [
    "renewal",
    "renews",
    "subscription",
    "free trial",
    "trial ends",
    "renovação",
    "assinatura",
    "suscripción",
    "abonnement",
];

fn is_renewal(thing: &Thing) -> bool {
    let words = [
        thing.text(&["name"]),
        thing.text(&["description"]),
        thing.text(&["category"]),
    ];
    words
        .into_iter()
        .flatten()
        .any(|text| RENEWAL.iter().any(|w| text.to_lowercase().contains(w)))
}

fn whole(thing: &Thing, names: &[&str], most: u32) -> Option<u32> {
    let text = thing.text(names)?;
    let n: u32 = text.trim().parse().ok()?;
    (1..=most).contains(&n).then_some(n)
}

fn zoned(thing: &Thing, names: &[&str], zone: Option<Tz>) -> Option<Zoned> {
    Some(Zoned::new(time::parse(&thing.text(names)?)?, zone))
}

fn iata(thing: &Thing) -> Option<String> {
    let code = thing.text(&["iataCode"])?;
    (code.len() == 3 && code.bytes().all(|b| b.is_ascii_alphabetic()))
        .then(|| code.to_ascii_uppercase())
}

/// A postal address on one line, from its parts or from plain text.
fn address(thing: &Thing) -> Option<String> {
    match thing.thing(&["address"]) {
        Some(a) => {
            let parts: Vec<String> = [
                "streetAddress",
                "postalCode",
                "addressLocality",
                "addressCountry",
            ]
            .iter()
            .filter_map(|n| a.text(&[n]))
            .collect();
            (!parts.is_empty()).then(|| parts.join(", "))
        }
        None => thing.text(&["address"]),
    }
}

fn coordinate(text: &str) -> Option<i32> {
    let degrees: f64 = text.trim().parse().ok()?;
    (degrees.abs() <= 180.0).then(|| (degrees * 1e6).round() as i32)
}

fn place(thing: &Thing) -> Place {
    let geo = thing.thing(&["geo"]).and_then(|g| {
        let (lat, lon) = (
            coordinate(&g.text(&["latitude"])?)?,
            coordinate(&g.text(&["longitude"])?)?,
        );
        (lat.abs() <= 90_000_000).then_some((lat, lon))
    });
    Place {
        name: thing.text(&["name"]).unwrap_or_default(),
        address: address(thing),
        geo,
    }
}

fn money(thing: &Thing) -> Option<Money> {
    let spec = thing
        .thing(&["totalPaymentDue", "priceSpecification"])
        .unwrap_or(thing);
    let amount = spec.text(&["price", "value"])?;
    let currency = spec.text(&["priceCurrency", "currency"])?;
    Money::parse(&amount, &currency)
}

fn state(thing: &Thing, mail: &Mail) -> State {
    let status = thing
        .text(&["reservationStatus", "orderStatus"])
        .unwrap_or_default()
        .to_lowercase();
    match status {
        s if s.contains("cancel") => State::Cancelled { on: mail.date },
        s if s.contains("pending") || s.contains("hold") || s.contains("paymentdue") => {
            State::Pending
        }
        _ => State::Confirmed,
    }
}

fn links(thing: &Thing, mail: &Mail) -> Links {
    if !mail.verified {
        return Links::default();
    }
    Links {
        manage: thing.link(&["modifyReservationUrl", "url"]),
        check_in: thing.link(&["checkinUrl"]),
        order: thing.link(&["url"]),
        track: thing.link(&["trackingUrl"]),
        ticket: thing.link(&["ticketDownloadUrl", "url"]),
        pay: thing.link(&["paymentUrl", "url"]),
        action: None,
    }
}

fn finish(
    mail: &Mail,
    kind: Kind,
    reference: Option<String>,
    print: String,
    state: State,
    links: Links,
) -> Booking {
    let mut key = Key::new(
        kind.tag(),
        &mail.from_domain,
        reference.as_deref(),
        &print.to_lowercase(),
    );
    if !mail.verified {
        key = key.unverified();
    }
    Booking {
        key,
        kind,
        state,
        source: Source::Markup,
        verified: mail.verified,
        version_at: mail.date,
        links,
        before: vec![],
    }
}

fn day_of(z: &Option<Zoned>) -> i32 {
    z.as_ref().and_then(Zoned::day).map_or(0, |d| d.0)
}

// ---- reading one thing ----

fn stay(t: &Thing, mail: &Mail) -> Option<Booking> {
    let at = t.thing(&["reservationFor"])?;
    let name = at.text(&["name"])?;
    let check_in = zoned(t, &["checkinTime", "checkinDate"], None)?;
    let check_out = zoned(t, &["checkoutTime", "checkoutDate"], None);
    let image = at.link(&["image"]);
    let kind = Stay {
        place: Place {
            name: name.clone(),
            ..place(at)
        },
        image: image.filter(|_| mail.verified),
        check_out,
        adults: whole(t, &["numAdults"], 99).map(|n| n as u8),
        children: whole(t, &["numChildren"], 99).map(|n| n as u8),
        guest: t.thing(&["underName"]).and_then(|u| u.text(&["name"])),
        rooms: t
            .text(&["lodgingUnitDescription", "lodgingUnitType"])
            .into_iter()
            .collect(),
        check_in: Some(check_in.clone()),
    };
    let print = format!("{name}|{}", check_in.day().map_or(0, |d| d.0));
    Some(finish(
        mail,
        Kind::Stay(kind),
        t.text(&["reservationNumber"]),
        print,
        state(t, mail),
        links(t, mail),
    ))
}

fn leg(t: &Thing) -> Option<Leg> {
    let flight = t.thing(&["reservationFor"])?;
    let airline = flight.thing(&["airline"]);
    let code = airline
        .and_then(|a| a.text(&["iataCode"]))
        .filter(|c| c.len() == 2 && c.bytes().all(|b| b.is_ascii_alphanumeric()))
        .map(|c| c.to_ascii_uppercase());
    let raw = flight.text(&["flightNumber"])?;
    // The airline's own code leads the number when the sender repeats it,
    // and may hold a digit of its own, as U2 and W6 do.
    let compact = raw.replace(' ', "").to_ascii_uppercase();
    let numeral = code
        .as_deref()
        .and_then(|code| compact.strip_prefix(code))
        .unwrap_or(&compact);
    let digits: String = numeral.chars().filter(char::is_ascii_digit).collect();
    if digits.is_empty()
        || digits.len() > 4
        || raw.chars().any(|c| !c.is_ascii_alphanumeric() && c != ' ')
    {
        return None;
    }
    let number = match &code {
        Some(code) => format!("{code}{digits}"),
        None => raw.replace(' ', "").to_ascii_uppercase(),
    };
    let (from, to) = (
        flight.thing(&["departureAirport"])?,
        flight.thing(&["arrivalAirport"])?,
    );
    let (from_code, to_code) = (iata(from)?, iata(to)?);
    let (from_port, to_port) = (airports::lookup(&from_code), airports::lookup(&to_code));
    let city = |t: &Thing, port: Option<airports::Airport>| {
        t.thing(&["address"])
            .and_then(|a| a.text(&["addressLocality"]))
            .or_else(|| port.map(|p| p.city.to_string()))
    };
    let departs = zoned(flight, &["departureTime"], from_port.map(|p| p.zone))?;
    let ticket = t.thing(&["reservedTicket"]);
    let seat_thing = ticket.and_then(|k| k.thing(&["ticketedSeat"]));
    Some(Leg {
        airline: airline.and_then(|a| a.text(&["name"])),
        airline_code: code,
        number,
        from: Stop {
            city: city(from, from_port),
            code: from_code,
        },
        to: Stop {
            city: city(to, to_port),
            code: to_code,
        },
        departs,
        arrives: zoned(flight, &["arrivalTime"], to_port.map(|p| p.zone)),
        terminal: flight.text(&["departureTerminal"]),
        gate: flight.text(&["departureGate"]),
        seat: t
            .text(&["airplaneSeat"])
            .or_else(|| seat_thing.and_then(|s| s.text(&["seatNumber"]))),
        cabin: t
            .text(&["airplaneSeatClass"])
            .or_else(|| seat_thing.and_then(|s| s.text(&["seatingType"]))),
        baggage: None,
        pass: ticket.and_then(|k| k.text(&["ticketToken"])),
    })
}

fn flight(t: &Thing, mail: &Mail) -> Option<Booking> {
    let leg = leg(t)?;
    let print = leg.key();
    let trip = Trip {
        passenger: t.thing(&["underName"]).and_then(|u| u.text(&["name"])),
        legs: vec![leg],
    };
    Some(finish(
        mail,
        Kind::Flight(trip),
        t.text(&["reservationNumber"]),
        print,
        state(t, mail),
        links(t, mail),
    ))
}

fn journey(t: &Thing, mail: &Mail, mode: Mode) -> Option<Booking> {
    let trip = t.thing(&["reservationFor"])?;
    let stop = |names: &[&str]| trip.thing(names).map(place).filter(|p| !p.name.is_empty());
    let (from, to) = match mode {
        Mode::Train => (stop(&["departureStation"])?, stop(&["arrivalStation"])?),
        Mode::Bus => (stop(&["departureBusStop"])?, stop(&["arrivalBusStop"])?),
        Mode::Ferry => (
            stop(&["departureBoatTerminal"])?,
            stop(&["arrivalBoatTerminal"])?,
        ),
    };
    let seat = t
        .thing(&["reservedTicket"])
        .and_then(|k| k.thing(&["ticketedSeat"]));
    let hop = Hop {
        carrier: trip.text(&["provider"]),
        number: trip.text(&[
            "trainNumber",
            "busNumber",
            "boatNumber",
            "trainName",
            "busName",
            "boatName",
        ]),
        departs: zoned(trip, &["departureTime"], None)?,
        arrives: zoned(trip, &["arrivalTime"], None),
        platform: trip.text(&["departurePlatform"]),
        coach: seat.and_then(|s| s.text(&["seatSection"])),
        seat: seat.and_then(|s| s.text(&["seatNumber"])),
        from,
        to,
    };
    let print = format!(
        "{}|{}|{}",
        hop.from.name,
        hop.to.name,
        day_of(&Some(hop.departs.clone()))
    );
    let journey = Journey {
        mode,
        passenger: t.thing(&["underName"]).and_then(|u| u.text(&["name"])),
        hops: vec![hop],
    };
    Some(finish(
        mail,
        Kind::Journey(journey),
        t.text(&["reservationNumber"]),
        print,
        state(t, mail),
        links(t, mail),
    ))
}

fn rental_car(t: &Thing, mail: &Mail) -> Option<Booking> {
    let car = t.thing(&["reservationFor"]);
    let pickup = place(t.thing(&["pickupLocation"])?);
    if pickup.name.is_empty() && pickup.address.is_none() {
        return None;
    }
    let company = t
        .text(&["provider"])
        .or_else(|| {
            car.and_then(|c| c.thing(&["rentalCompany"]))
                .and_then(|c| c.text(&["name"]))
        })
        .or_else(|| {
            car.and_then(|c| c.thing(&["brand"]))
                .and_then(|b| b.text(&["name"]))
        })?;
    let pickup_at = zoned(t, &["pickupTime"], None)?;
    let kind = RentalCar {
        company,
        dropoff: t.thing(&["dropoffLocation"]).map(place),
        dropoff_at: zoned(t, &["dropoffTime"], None),
        car: car.and_then(|c| c.text(&["name", "model"])),
        driver: t.thing(&["underName"]).and_then(|u| u.text(&["name"])),
        pickup: pickup.clone(),
        pickup_at: pickup_at.clone(),
    };
    let print = format!("{}|{}", pickup.name, day_of(&Some(pickup_at)));
    Some(finish(
        mail,
        Kind::RentalCar(kind),
        t.text(&["reservationNumber"]),
        print,
        state(t, mail),
        links(t, mail),
    ))
}

fn ride(t: &Thing, mail: &Mail) -> Option<Booking> {
    let at = zoned(t, &["pickupTime"], None)?;
    let service = t
        .text(&["provider"])
        .or_else(|| t.thing(&["reservationFor"]).and_then(|r| r.text(&["name"])))?;
    let pickup = t.thing(&["pickupLocation"]).map(place).unwrap_or_default();
    let dropoff = t.thing(&["dropoffLocation"]).map(place);
    let print = format!("{service}|{}", at.text());
    Some(finish(
        mail,
        Kind::Ride(Ride {
            service,
            pickup,
            dropoff,
            at,
        }),
        t.text(&["reservationNumber"]),
        print,
        state(t, mail),
        links(t, mail),
    ))
}

fn table(t: &Thing, mail: &Mail) -> Option<Booking> {
    let venue = t.thing(&["reservationFor"])?;
    let name = venue.text(&["name"])?;
    let at = zoned(t, &["startTime"], None)?;
    let print = format!("{name}|{}", at.text());
    let kind = Table {
        place: Place {
            name,
            ..place(venue)
        },
        at,
        party: whole(t, &["partySize"], 999).map(|n| n as u16),
    };
    Some(finish(
        mail,
        Kind::Table(kind),
        t.text(&["reservationNumber"]),
        print,
        state(t, mail),
        links(t, mail),
    ))
}

fn ticket(t: &Thing, mail: &Mail) -> Option<Booking> {
    let event = t.thing(&["reservationFor"])?;
    let name = event.text(&["name"])?;
    let start = zoned(event, &["startDate", "startTime"], None)?;
    let seat = t
        .thing(&["reservedTicket"])
        .and_then(|k| k.thing(&["ticketedSeat"]));
    let kind = Ticket {
        event: name.clone(),
        venue: event
            .thing(&["location"])
            .map(place)
            .filter(|p| !p.name.is_empty() || p.address.is_some()),
        end: zoned(event, &["endDate", "endTime"], None),
        section: seat.and_then(|s| s.text(&["seatSection"])),
        row: seat.and_then(|s| s.text(&["seatRow"])),
        seat: seat.and_then(|s| s.text(&["seatNumber"])),
        count: whole(t, &["numSeats"], 999).map(|n| n as u16),
        start: start.clone(),
    };
    let print = format!("{name}|{}", start.text());
    Some(finish(
        mail,
        Kind::Ticket(kind),
        t.text(&["reservationNumber"]),
        print,
        state(t, mail),
        links(t, mail),
    ))
}

/// A plain `Reservation` with someone to see and a start time.
fn appointment(t: &Thing, mail: &Mail) -> Option<Booking> {
    let at = zoned(t, &["startTime"], None)?;
    let subject = t.thing(&["reservationFor"]);
    let who = t
        .text(&["provider"])
        .or_else(|| subject.and_then(|s| s.text(&["name"])))?;
    let print = format!("{who}|{}", at.text());
    let kind = Appointment {
        what: subject
            .and_then(|s| s.text(&["name"]))
            .filter(|n| *n != who),
        place: subject.and_then(|s| s.thing(&["location"])).map(place),
        who,
        at,
    };
    Some(finish(
        mail,
        Kind::Appointment(kind),
        t.text(&["reservationNumber"]),
        print,
        state(t, mail),
        links(t, mail),
    ))
}

fn step_of(text: &str) -> Option<Step> {
    let text = text.to_lowercase();
    [
        ("delivered", Step::Delivered),
        ("pickup", Step::ReadyForPickup),
        ("outfordelivery", Step::OutForDelivery),
        ("out for delivery", Step::OutForDelivery),
        ("intransit", Step::Shipped),
        ("in transit", Step::Shipped),
        ("shipped", Step::Shipped),
        ("processing", Step::Ordered),
    ]
    .into_iter()
    .find_map(|(word, step)| text.contains(word).then_some(step))
}

fn parcel(t: &Thing, mail: &Mail, fallback: Step) -> Parcel {
    let step = t
        .text(&["deliveryStatus", "orderStatus"])
        .and_then(|s| step_of(&s))
        .unwrap_or(fallback);
    Parcel {
        carrier: t.text(&["provider", "carrier"]),
        tracking: t.text(&["trackingNumber"]),
        from: zoned(t, &["expectedArrivalFrom"], None),
        until: zoned(t, &["expectedArrivalUntil"], None),
        track: t.link(&["trackingUrl"]).filter(|_| mail.verified),
        step,
        steps: vec![(step, mail.date)],
    }
}

fn order(t: &Thing, mail: &Mail) -> Option<Booking> {
    let parcel_only = t.is("ParcelDelivery");
    let base = if parcel_only {
        t.thing(&["partOfOrder"])
    } else {
        Some(t)
    };
    let shop = base
        .and_then(|b| b.text(&["seller", "merchant"]))
        .or_else(|| {
            parcel_only
                .then(|| t.text(&["provider", "carrier"]))
                .flatten()
        })?;
    let number = base.and_then(|b| b.text(&["orderNumber"]));
    let tracking = t.text(&["trackingNumber"]);
    let reference = number
        .clone()
        .or_else(|| tracking.clone().filter(|_| parcel_only));
    reference.as_ref()?;
    let status = base
        .and_then(|b| b.text(&["orderStatus"]))
        .and_then(|s| step_of(&s));
    let mut items = Vec::new();
    let mut read = 0usize;
    if let Some(b) = base {
        let offers = b.things("acceptedOffer").map(|o| {
            (
                o,
                o.thing(&["itemOffered"]),
                o.thing(&["eligibleQuantity"])
                    .and_then(|q| whole(q, &["value"], 999))
                    .or_else(|| whole(o, &["orderQuantity"], 999)),
            )
        });
        let ordered = b.things("orderedItem").map(|o| {
            (
                o,
                o.thing(&["orderedItem"]),
                whole(o, &["orderQuantity"], 999),
            )
        });
        for (offer, thing, quantity) in offers.chain(ordered) {
            read += 1;
            if read > ITEMS_READ {
                break;
            }
            let Some(name) = thing
                .and_then(|i| i.text(&["name"]))
                .or_else(|| offer.text(&["name"]))
            else {
                continue;
            };
            if items.len() < ITEMS_KEPT {
                items.push(Item {
                    name,
                    image: thing
                        .and_then(|i| i.link(&["image"]))
                        .filter(|_| mail.verified),
                    quantity: quantity.unwrap_or(1) as u16,
                    price: money(offer),
                });
            }
        }
    }
    let mut parcels: Vec<Parcel> = Vec::new();
    if parcel_only {
        parcels.push(parcel(t, mail, status.unwrap_or(Step::Shipped)));
    } else if let Some(b) = base {
        parcels.extend(
            b.things("orderDelivery")
                .map(|d| parcel(d, mail, status.unwrap_or(Step::Shipped))),
        );
        if parcels.is_empty() && status.is_some_and(|s| s > Step::Ordered) {
            parcels.push(parcel(b, mail, status.unwrap_or(Step::Shipped)));
        }
    }
    let total = base.and_then(money);
    let state = base.map_or(State::Confirmed, |b| state(b, mail));
    let mut links = links(t, mail);
    if parcel_only {
        links.order = base.and_then(|b| mail.verified.then(|| b.link(&["url"])).flatten());
    }
    links.track = parcels.iter().find_map(|p| p.track.clone());
    if base.is_some_and(is_renewal) && !parcel_only {
        let b = base?;
        let kind = Subscription {
            service: shop,
            amount: total,
            ends: zoned(b, &["paymentDueDate", "endDate"], None),
            trial: [b.text(&["name"]), b.text(&["description"])]
                .into_iter()
                .flatten()
                .any(|t| t.to_lowercase().contains("trial")),
        };
        return Some(finish(
            mail,
            Kind::Subscription(kind),
            reference,
            String::new(),
            state,
            links,
        ));
    }
    let placed = base.and_then(|b| zoned(b, &["orderDate"], None));
    let print = format!("{shop}|{}", day_of(&placed));
    let logo = base
        .and_then(|b| b.thing(&["seller", "merchant"]))
        .and_then(|s| s.link(&["logo", "image"]))
        .filter(|_| mail.verified);
    let kind = Order {
        shop,
        logo,
        number,
        placed,
        total,
        more: read.min(ITEMS_READ).saturating_sub(items.len()) as u32,
        items,
        parcels,
    };
    Some(finish(
        mail,
        Kind::Order(kind),
        reference,
        print,
        state,
        links,
    ))
}

fn bill(t: &Thing, mail: &Mail) -> Option<Booking> {
    let biller = t.text(&["provider", "seller"])?;
    let due = zoned(t, &["paymentDueDate", "paymentDue"], None);
    let amount = money(t);
    if due.is_none() && amount.is_none() {
        return None;
    }
    let paid = t.text(&["paymentStatus"]).is_some_and(|s| {
        s.to_lowercase().contains("complete") || s.to_lowercase().contains("paid")
    });
    let reference = t.text(&["referenceNumber", "confirmationNumber", "accountId"]);
    let print = format!("{biller}|{}", day_of(&due));
    let mut found = links(t, mail);
    found.pay = if mail.verified {
        t.link(&["paymentUrl", "url"])
    } else {
        None
    };
    if is_renewal(t) {
        let kind = Subscription {
            trial: t
                .text(&["name", "description"])
                .is_some_and(|s| s.to_lowercase().contains("trial")),
            service: biller,
            amount,
            ends: due,
        };
        return Some(finish(
            mail,
            Kind::Subscription(kind),
            reference,
            print,
            State::Confirmed,
            found,
        ));
    }
    let kind = Bill {
        biller,
        amount,
        due,
        paid,
    };
    Some(finish(
        mail,
        Kind::Bill(kind),
        reference,
        print,
        State::Confirmed,
        found,
    ))
}

fn visit(thing: &Thing, mail: &Mail, out: &mut Vec<Booking>, depth: usize) {
    if out.len() >= MAX_BOOKINGS || depth > 6 {
        return;
    }
    let found = if thing.is("LodgingReservation") {
        stay(thing, mail)
    } else if thing.is("FlightReservation") {
        flight(thing, mail)
    } else if thing.is("TrainReservation") {
        journey(thing, mail, Mode::Train)
    } else if thing.is("BusReservation") {
        journey(thing, mail, Mode::Bus)
    } else if thing.is("BoatReservation") {
        journey(thing, mail, Mode::Ferry)
    } else if thing.is("RentalCarReservation") {
        rental_car(thing, mail)
    } else if thing.is("TaxiReservation") {
        ride(thing, mail)
    } else if thing.is("FoodEstablishmentReservation") {
        table(thing, mail)
    } else if thing.is("EventReservation") {
        ticket(thing, mail)
    } else if thing.is("Reservation") {
        appointment(thing, mail)
    } else if thing.is_any(&["Order", "ParcelDelivery"]) {
        order(thing, mail)
    } else if thing.is("Invoice") {
        bill(thing, mail)
    } else {
        None
    };
    let known = thing.is_any(&[
        "LodgingReservation",
        "FlightReservation",
        "TrainReservation",
        "BusReservation",
        "BoatReservation",
        "RentalCarReservation",
        "TaxiReservation",
        "FoodEstablishmentReservation",
        "EventReservation",
        "Reservation",
        "Order",
        "ParcelDelivery",
        "Invoice",
    ]);
    match found {
        Some(booking) => out.push(booking),
        None if !known => {
            for (_, value) in &thing.props {
                if let Value::Thing(child) = value {
                    visit(child, mail, out, depth + 1);
                }
            }
        }
        None => {}
    }
}

/// Folds bookings that share a key into one: flights into a trip, stays
/// into one stay with its rooms, an order with its parcels, and the same
/// booking read twice (markup and a pass) into one that has what either
/// said. The first has priority.
pub fn group(found: Vec<Booking>) -> Vec<Booking> {
    let mut out: Vec<Booking> = Vec::new();
    for next in found {
        let Some(first) = out.iter_mut().find(|b| b.key == next.key) else {
            out.push(next);
            continue;
        };
        if let (Kind::Stay(a), Kind::Stay(b)) = (&mut first.kind, &next.kind) {
            for room in &b.rooms {
                if !a.rooms.contains(room) {
                    a.rooms.push(room.clone());
                }
            }
        }
        super::change::fill(&mut first.kind, &next.kind);
        first.links = std::mem::take(&mut first.links).or(&next.links);
    }
    out
}

/// The bookings the markup of one mail holds, validated and grouped.
pub fn from_things(things: &[Thing], mail: &Mail) -> Vec<Booking> {
    let mut found = Vec::new();
    for thing in things {
        visit(thing, mail, &mut found, 0);
    }
    group(found)
}

fn flight_number(text: &str) -> Option<String> {
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .find_map(|word| {
            // The carrier is the first two characters, one of which may be
            // a digit (U2, W6).
            let (letters, digits) = word.split_at_checked(2)?;
            let carrier = letters.bytes().any(|b| b.is_ascii_uppercase())
                && letters
                    .bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit());
            // One letter and two digits is a gate or a seat, such as B12.
            let fewest = 1 + usize::from(letters.bytes().any(|b| b.is_ascii_digit()));
            (carrier
                && (fewest..=4).contains(&digits.len())
                && digits.bytes().all(|b| b.is_ascii_digit()))
            .then(|| word.to_string())
        })
}

fn code_of(text: &str) -> Option<String> {
    let code = text.trim();
    (code.len() == 3 && code.bytes().all(|b| b.is_ascii_uppercase())).then(|| code.to_string())
}

/// The bookings a pass holds: a boarding pass is a flight or a journey, an
/// event ticket and a generic pass with a date are a ticket.
pub fn from_pass(pass: &Pass, mail: &Mail) -> Vec<Booking> {
    let relevant = pass.relevant.as_deref().and_then(time::parse);
    let reference = pass
        .find(&["pnr", "confirmation", "booking", "record"])
        .map(str::to_string);
    let reference = reference.or_else(|| (!pass.serial.is_empty()).then(|| pass.serial.clone()));
    let org = clean(&pass.organization);
    let found = match (pass.style, pass.transit) {
        (Style::BoardingPass, Transit::Air) => (|| {
            let from = pass.find(&["origin", "from", "depart"]).and_then(code_of)?;
            let to = pass
                .find(&["destination", "to", "arriv"])
                .and_then(code_of)?;
            let number = flight_number(pass.find(&["flight"]).unwrap_or(&pass.description))?;
            let (from_port, to_port) = (airports::lookup(&from), airports::lookup(&to));
            let departs = Zoned::new(relevant?, from_port.map(|p| p.zone));
            let code: String = number.chars().take(2).collect();
            let leg = Leg {
                airline: org.clone(),
                airline_code: Some(code),
                number,
                from: Stop {
                    city: from_port.map(|p| p.city.to_string()),
                    code: from,
                },
                to: Stop {
                    city: to_port.map(|p| p.city.to_string()),
                    code: to,
                },
                departs,
                arrives: None,
                terminal: pass.find(&["terminal"]).and_then(clean),
                gate: pass.find(&["gate"]).and_then(clean),
                seat: pass.find(&["seat"]).and_then(clean),
                cabin: pass.find(&["class", "cabin"]).and_then(clean),
                baggage: None,
                pass: pass.token.clone(),
            };
            let print = leg.key();
            let trip = Trip {
                passenger: pass.find(&["passenger", "name"]).and_then(clean),
                legs: vec![leg],
            };
            Some(finish(
                mail,
                Kind::Flight(trip),
                reference.clone(),
                print,
                State::Confirmed,
                Links::default(),
            ))
        })(),
        (Style::BoardingPass, other) => (|| {
            let from = clean(pass.find(&["origin", "from", "depart"])?)?;
            let to = clean(pass.find(&["destination", "to", "arriv"])?)?;
            let mode = match other {
                Transit::Bus => Mode::Bus,
                Transit::Boat => Mode::Ferry,
                _ => Mode::Train,
            };
            let hop = Hop {
                carrier: org.clone(),
                number: pass.find(&["train", "bus", "number"]).and_then(clean),
                from: Place {
                    name: from.clone(),
                    ..Default::default()
                },
                to: Place {
                    name: to.clone(),
                    ..Default::default()
                },
                departs: Zoned::new(relevant?, None),
                arrives: None,
                platform: pass.find(&["platform"]).and_then(clean),
                coach: pass.find(&["coach", "car"]).and_then(clean),
                seat: pass.find(&["seat"]).and_then(clean),
            };
            let print = format!("{from}|{to}|{}", day_of(&Some(hop.departs.clone())));
            let journey = Journey {
                mode,
                passenger: pass.find(&["passenger", "name"]).and_then(clean),
                hops: vec![hop],
            };
            Some(finish(
                mail,
                Kind::Journey(journey),
                reference.clone(),
                print,
                State::Confirmed,
                Links::default(),
            ))
        })(),
        (Style::EventTicket | Style::Generic, _) => (|| {
            let start = Zoned::new(relevant?, None);
            let event = clean(&pass.description).or(org.clone())?;
            let kind = Ticket {
                venue: None,
                end: None,
                section: pass.find(&["section"]).and_then(clean),
                row: pass.find(&["row"]).and_then(clean),
                seat: pass.find(&["seat"]).and_then(clean),
                count: None,
                event: event.clone(),
                start: start.clone(),
            };
            let print = format!("{event}|{}", start.text());
            Some(finish(
                mail,
                Kind::Ticket(kind),
                reference.clone(),
                print,
                State::Confirmed,
                Links::default(),
            ))
        })(),
    };
    found.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::booking::HttpsUrl;

    fn text(v: &str) -> Value {
        Value::Text(v.into())
    }

    fn thing(types: &[&str], props: Vec<(&str, Value)>) -> Thing {
        Thing {
            types: types.iter().map(|t| t.to_string()).collect(),
            props: props.into_iter().map(|(n, v)| (n.to_string(), v)).collect(),
        }
    }

    fn sub(types: &[&str], props: Vec<(&str, Value)>) -> Value {
        Value::Thing(thing(types, props))
    }

    fn mail(verified: bool) -> Mail {
        Mail {
            from_domain: "tap.pt".into(),
            date: 1_000,
            verified,
        }
    }

    fn flight_thing(number: &str, from: &str, to: &str, dep: &str, reference: &str) -> Thing {
        thing(
            &["FlightReservation"],
            vec![
                ("reservationNumber", text(reference)),
                ("checkinUrl", text("https://www.tap.pt/checkin")),
                (
                    "underName",
                    sub(&["Person"], vec![("name", text("Dana Reyes"))]),
                ),
                (
                    "reservationFor",
                    sub(
                        &["Flight"],
                        vec![
                            ("flightNumber", text(number)),
                            (
                                "airline",
                                sub(
                                    &["Airline"],
                                    vec![
                                        ("name", text("TAP Air Portugal")),
                                        ("iataCode", text("TP")),
                                    ],
                                ),
                            ),
                            (
                                "departureAirport",
                                sub(&["Airport"], vec![("iataCode", text(from))]),
                            ),
                            (
                                "arrivalAirport",
                                sub(&["Airport"], vec![("iataCode", text(to))]),
                            ),
                            ("departureTime", text(dep)),
                            ("arrivalTime", text("2026-10-15T09:45:00+01:00")),
                            ("departureGate", text("12")),
                        ],
                    ),
                ),
            ],
        )
    }

    #[test]
    fn an_airline_code_with_a_digit_is_not_doubled_into_the_number() {
        let leg = |number: &str| {
            let mut thing = flight_thing(number, "LIS", "LHR", "2026-10-15T07:05:00+01:00", "K1");
            let Some((_, Value::Thing(flight))) =
                thing.props.iter_mut().find(|(n, _)| n == "reservationFor")
            else {
                panic!("a flight")
            };
            let Some((_, Value::Thing(airline))) =
                flight.props.iter_mut().find(|(n, _)| n == "airline")
            else {
                panic!("an airline")
            };
            airline.props.retain(|(n, _)| n != "iataCode");
            airline.props.push(("iataCode".into(), text("U2")));
            let Kind::Flight(trip) = from_things(&[thing], &mail(true)).remove(0).kind else {
                panic!("a flight")
            };
            trip.legs[0].number.clone()
        };
        assert_eq!(leg("U2 123"), "U2123");
        assert_eq!(leg("U2 1234"), "U21234");
        assert_eq!(flight_number("U21234").as_deref(), Some("U21234"));
        assert_eq!(flight_number("Gate B12, TP1352").as_deref(), Some("TP1352"));
    }

    #[test]
    fn two_flights_with_one_booking_code_become_one_trip_in_departure_order() {
        let back = flight_thing(
            "TP1359",
            "LHR",
            "LIS",
            "2026-10-18T18:00:00+01:00",
            "ABC123",
        );
        let out = flight_thing("1352", "LIS", "LHR", "2026-10-15T07:05:00+01:00", "ABC123");
        let found = from_things(&[back, out], &mail(true));
        assert_eq!(found.len(), 1);
        let Kind::Flight(trip) = &found[0].kind else {
            panic!("a flight")
        };
        let numbers: Vec<_> = trip.legs.iter().map(|l| l.number.as_str()).collect();
        assert_eq!(numbers, ["TP1352", "TP1359"]);
        assert_eq!(trip.legs[0].from.city.as_deref(), Some("Lisbon"));
        assert_eq!(
            found[0].links.check_in.as_ref().map(HttpsUrl::as_str),
            Some("https://www.tap.pt/checkin")
        );
    }

    #[test]
    fn an_unverified_mail_gets_the_facts_without_links_under_its_own_key() {
        let one = flight_thing(
            "TP1352",
            "LIS",
            "LHR",
            "2026-10-15T07:05:00+01:00",
            "ABC123",
        );
        let found = from_things(&[one], &mail(false));
        assert!(found[0].links.is_empty());
        assert!(found[0].key.reference.starts_with(super::super::UNVERIFIED));
        assert!(!found[0].verified);
    }

    #[test]
    fn a_flight_without_its_airport_codes_is_dropped() {
        let mut bad = flight_thing("TP1352", "LIS", "LHR", "2026-10-15T07:05:00+01:00", "X");
        bad.props.retain(|(n, _)| n != "reservationFor");
        assert!(from_things(&[bad], &mail(true)).is_empty());
        let wrong = flight_thing("TP1352", "LISBON", "LHR", "2026-10-15T07:05:00+01:00", "X");
        assert!(from_things(&[wrong], &mail(true)).is_empty());
        let no_time = flight_thing("TP1352", "LIS", "LHR", "next Thursday", "X");
        assert!(from_things(&[no_time], &mail(true)).is_empty());
    }

    #[test]
    fn a_stay_inside_a_wrapper_is_found_and_a_cancel_status_cancels_it() {
        let stay = thing(
            &["LodgingReservation"],
            vec![
                ("reservationNumber", text("H-77")),
                (
                    "reservationStatus",
                    text("http://schema.org/ReservationCancelled"),
                ),
                ("checkinTime", text("2026-10-16T15:00:00")),
                ("checkoutTime", text("2026-10-19T11:00:00")),
                ("numAdults", text("2")),
                ("numChildren", text("0")),
                (
                    "reservationFor",
                    sub(
                        &["LodgingBusiness"],
                        vec![
                            ("name", text("Hotel Aurora")),
                            (
                                "address",
                                sub(
                                    &["PostalAddress"],
                                    vec![
                                        ("streetAddress", text("Rua Nova 1")),
                                        ("addressLocality", text("Porto")),
                                    ],
                                ),
                            ),
                        ],
                    ),
                ),
            ],
        );
        let wrapper = thing(&["EmailMessage"], vec![("about", Value::Thing(stay))]);
        let found = from_things(&[wrapper], &mail(true));
        assert_eq!(found.len(), 1);
        assert!(found[0].state.cancelled());
        let Kind::Stay(stay) = &found[0].kind else {
            panic!("a stay")
        };
        assert_eq!(stay.adults, Some(2));
        assert_eq!(stay.children, None, "0 is not a quantity from 1 to 999");
        assert_eq!(stay.place.address.as_deref(), Some("Rua Nova 1, Porto"));
    }

    #[test]
    fn an_order_with_a_parcel_gets_its_items_total_and_step() {
        let order = thing(
            &["Order"],
            vec![
                ("orderNumber", text("4821")),
                (
                    "seller",
                    sub(&["Organization"], vec![("name", text("Kraft & Co"))]),
                ),
                ("price", text("86.40")),
                ("priceCurrency", text("EUR")),
                ("orderStatus", text("http://schema.org/OrderInTransit")),
                (
                    "acceptedOffer",
                    sub(
                        &["Offer"],
                        vec![
                            (
                                "itemOffered",
                                sub(&["Product"], vec![("name", text("Teapot"))]),
                            ),
                            ("price", text("40.00")),
                            ("priceCurrency", text("EUR")),
                            (
                                "eligibleQuantity",
                                sub(&["QuantitativeValue"], vec![("value", text("2"))]),
                            ),
                        ],
                    ),
                ),
                (
                    "orderDelivery",
                    sub(
                        &["ParcelDelivery"],
                        vec![
                            ("trackingNumber", text("CT123")),
                            (
                                "provider",
                                sub(&["Organization"], vec![("name", text("CTT Expresso"))]),
                            ),
                            ("expectedArrivalUntil", text("2026-10-14T18:00:00+01:00")),
                            ("trackingUrl", text("https://ctt.pt/t/CT123")),
                        ],
                    ),
                ),
            ],
        );
        let found = from_things(&[order], &mail(true));
        let Kind::Order(o) = &found[0].kind else {
            panic!("an order")
        };
        assert_eq!(
            o.total.as_ref().map(Money::amount).as_deref(),
            Some("86.40")
        );
        assert_eq!((o.items.len(), o.items[0].quantity), (1, 2));
        assert_eq!(
            (o.parcels[0].step, o.parcels[0].carrier.as_deref()),
            (Step::Shipped, Some("CTT Expresso"))
        );
        assert!(found[0].links.track.is_some());
    }

    #[test]
    fn an_order_keeps_twenty_items_and_counts_the_rest() {
        let offers: Vec<_> = (0..60)
            .map(|i| {
                (
                    "acceptedOffer",
                    sub(
                        &["Offer"],
                        vec![(
                            "itemOffered",
                            sub(&["Product"], vec![("name", text(&format!("Item {i}")))]),
                        )],
                    ),
                )
            })
            .collect();
        let mut props = vec![("orderNumber", text("1")), ("seller", text("Shop"))];
        props.extend(offers);
        let found = from_things(&[thing(&["Order"], props)], &mail(true));
        let Kind::Order(o) = &found[0].kind else {
            panic!()
        };
        assert_eq!((o.items.len(), o.more), (20, 30));
    }

    #[test]
    fn a_renewal_invoice_is_a_subscription_and_a_plain_one_a_bill() {
        let invoice = |name: &str| {
            thing(
                &["Invoice"],
                vec![
                    ("provider", text("Cloudbox")),
                    ("name", text(name)),
                    (
                        "totalPaymentDue",
                        sub(
                            &["PriceSpecification"],
                            vec![("price", text("9.99")), ("priceCurrency", text("EUR"))],
                        ),
                    ),
                    ("paymentDueDate", text("2026-11-01")),
                    ("paymentUrl", text("https://cloudbox.example/pay")),
                ],
            )
        };
        let renewal = from_things(&[invoice("Annual subscription renewal")], &mail(true));
        assert!(matches!(renewal[0].kind, Kind::Subscription(_)));
        let plain = from_things(&[invoice("Invoice 2026-11")], &mail(true));
        assert!(matches!(&plain[0].kind, Kind::Bill(b) if !b.paid));
        assert!(plain[0].links.pay.is_some());
    }

    #[test]
    fn a_hotel_with_no_name_or_a_javascript_link_gives_nothing_to_click() {
        let stay = thing(
            &["LodgingReservation"],
            vec![
                ("checkinTime", text("2026-10-16")),
                ("modifyReservationUrl", text("javascript:alert(1)")),
                ("url", text("http://insecure.example/")),
                (
                    "reservationFor",
                    sub(&["LodgingBusiness"], vec![("name", text("Hotel Aurora"))]),
                ),
            ],
        );
        let found = from_things(&[stay], &mail(true));
        assert!(found[0].links.is_empty());
    }

    #[test]
    fn a_boarding_pass_makes_a_flight_with_its_token() {
        use super::super::pass::PassField;
        let field = |key: &str, value: &str| PassField {
            key: key.into(),
            label: key.into(),
            value: value.into(),
        };
        let pass = Pass {
            style: Style::BoardingPass,
            transit: Transit::Air,
            organization: "TAP Air Portugal".into(),
            description: "Boarding pass".into(),
            serial: "S1".into(),
            relevant: Some("2026-10-15T07:05+01:00".into()),
            token: Some("qrCode:M1REYES".into()),
            fields: vec![
                field("origin", "LIS"),
                field("destination", "LHR"),
                field("flight", "TP1352"),
                field("gate", "12"),
                field("seat", "14C"),
                field("pnr", "ABC123"),
            ],
        };
        let found = from_pass(&pass, &mail(true));
        let Kind::Flight(trip) = &found[0].kind else {
            panic!("a flight")
        };
        assert_eq!(found[0].key.reference, "ABC123");
        assert_eq!(
            (trip.legs[0].gate.as_deref(), trip.legs[0].pass.as_deref()),
            (Some("12"), Some("qrCode:M1REYES"))
        );
    }
}
