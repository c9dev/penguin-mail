//! Whole mails, from bytes to bookings: the invented fixtures under
//! `tests/fixtures/bookings`, read the way the sync reads them.

use mailrs_domain::Provider;
use mailrs_domain::booking::{
    self, Booking, Kind, Mail, Meta, State, Tag, account, from_pass, from_things, likely,
    registrable,
};
use mailrs_mime::{markup, pkpass};

fn raw(name: &str) -> Vec<u8> {
    std::fs::read(format!(
        "{}/tests/fixtures/bookings/{name}.eml",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap_or_else(|err| panic!("{name}: {err}"))
}

struct Opened {
    raw: Vec<u8>,
    body: mailrs_domain::MessageBody,
    mail: Mail,
    from: String,
    subject: String,
}

fn gmail() -> booking::Receiver<'static> {
    booking::Receiver {
        provider: Provider::Gmail,
        host: None,
    }
}

fn open(name: &str) -> Opened {
    let raw = raw(name);
    let summary = mailrs_mime::summary(&raw);
    let body = mailrs_mime::read(&raw);
    let from = summary.from.expect("a sender").email;
    let from_domain = registrable(&from).expect("a domain");
    let verified = booking::verified(
        &gmail(),
        body.provenance.authentication.as_ref(),
        &from_domain,
    );
    Opened {
        mail: Mail {
            from_domain,
            date: summary.date.expect("a date"),
            verified,
        },
        subject: summary.subject,
        from,
        body,
        raw,
    }
}

/// What the sync files from the mail: markup, a pass, and the account rules.
fn found(name: &str) -> Vec<Booking> {
    let o = open(name);
    let mut found = Vec::new();
    if let Some(html) = &o.body.html {
        found.extend(from_things(&markup::things(html), &o.mail));
    }
    for (file, bytes) in o.body.attachments.iter().zip(attachment_bytes(&o)) {
        if file.filename.ends_with(".pkpass") {
            found.extend(
                pkpass::read(&bytes)
                    .iter()
                    .flat_map(|pass| from_pass(pass, &o.mail)),
            );
        }
    }
    let links = o
        .body
        .html
        .as_deref()
        .map(markup::links)
        .unwrap_or_default();
    let text = o
        .body
        .text
        .clone()
        .or_else(|| o.body.html.as_deref().map(mailrs_mime::html::html_to_text))
        .unwrap_or_default();
    found.extend(account::read(
        &o.mail,
        &account::Text {
            subject: &o.subject,
            body: &text,
            sender_name: "Example",
            bulk: o.body.list_unsubscribe.is_some(),
            links: &links,
        },
        name,
    ));
    found
}

fn attachment_bytes(o: &Opened) -> Vec<Vec<u8>> {
    o.body
        .attachments
        .iter()
        .map(|a| mailrs_mime::part(&o.raw, &a.part_id).unwrap_or_default())
        .collect()
}

fn only(name: &str) -> Booking {
    let mut all = found(name);
    assert_eq!(all.len(), 1, "{name}: {all:#?}");
    all.remove(0)
}

#[test]
fn every_kind_of_booking_mail_gives_its_booking() {
    let expected = [
        ("stay-jsonld", Tag::Stay),
        ("stay-microdata", Tag::Stay),
        ("flight-oneway", Tag::Flight),
        ("flight-no-offset", Tag::Flight),
        ("order-three-items", Tag::Order),
        ("parcel-only", Tag::Order),
        ("journey-train", Tag::Journey),
        ("rental-car", Tag::RentalCar),
        ("ride", Tag::Ride),
        ("table", Tag::Table),
        ("event-ticket", Tag::Ticket),
        ("appointment", Tag::Appointment),
        ("bill", Tag::Bill),
        ("subscription", Tag::Subscription),
        ("boarding-pass", Tag::Flight),
        ("code-signed", Tag::Code),
        ("sign-in-alert", Tag::SignIn),
        ("reset-own-domain", Tag::Link),
        ("deadline", Tag::Deadline),
    ];
    for (name, tag) in expected {
        let booking = only(name);
        assert_eq!(booking.kind.tag(), tag, "{name}");
        assert!(booking.verified, "{name} is signed by its own domain");
    }
}

#[test]
fn a_stay_in_markup_and_in_json_ld_read_the_same() {
    let (json, micro) = (only("stay-jsonld"), only("stay-microdata"));
    let (Kind::Stay(a), Kind::Stay(b)) = (&json.kind, &micro.kind) else {
        panic!("stays")
    };
    assert_eq!(a.place.name, "Casa do Miradouro");
    assert_eq!(
        (
            a.check_in.as_ref().map(|z| z.text()),
            a.check_out.as_ref().map(|z| z.text())
        ),
        (
            Some("2026-10-16 15:00".into()),
            Some("2026-10-19 11:00".into())
        )
    );
    assert_eq!(
        (a.check_in.clone(), a.check_out.clone(), &a.place.name),
        (b.check_in.clone(), b.check_out.clone(), &b.place.name)
    );
    assert_eq!(json.key, micro.key);
    assert_eq!(json.key.given(), Some("K7QX2M"));
    assert_eq!(a.adults, Some(2));
    assert!(json.links.manage.is_some());
    assert_eq!(
        a.place.address.as_deref(),
        Some("Rua das Flores 12, 4050-262, Porto, PT")
    );
}

#[test]
fn a_return_flight_is_one_trip_in_each_airports_own_time() {
    let booking = only("flight-return");
    let Kind::Flight(trip) = &booking.kind else {
        panic!("a flight")
    };
    assert_eq!(trip.legs.len(), 2);
    let out = &trip.legs[0];
    assert_eq!(
        (
            out.from.code.as_str(),
            out.to.code.as_str(),
            out.number.as_str()
        ),
        ("LIS", "LHR", "LU1352")
    );
    assert_eq!(
        (out.from.city.as_deref(), out.to.city.as_deref()),
        (Some("Lisbon"), Some("London"))
    );
    assert_eq!(out.departs.text(), "2026-10-15 07:05");
    assert_eq!(
        out.arrives.as_ref().map(|a| a.text()),
        Some("2026-10-15 09:45".into())
    );
    assert_eq!(
        booking::duration_minutes(&out.departs, out.arrives.as_ref().unwrap()),
        Some(160),
        "07:05 in Lisbon to 09:45 in London, both at UTC+1 in October"
    );
    assert_eq!(out.pass.as_deref(), Some("qrCode:M1REYES/DANA KQ7M2X"));
    assert!(booking.brief().to_json().len() < 256);
}

#[test]
fn a_flight_with_no_offset_takes_the_airports_clock() {
    let with = only("flight-oneway");
    let without = only("flight-no-offset");
    let (Kind::Flight(a), Kind::Flight(b)) = (&with.kind, &without.kind) else {
        panic!()
    };
    assert_eq!(
        a.legs[0].departs.at, b.legs[0].departs.at,
        "Lisbon is at +01:00 on 15 October"
    );
}

#[test]
fn an_order_has_its_items_total_and_one_or_two_parcels() {
    let Kind::Order(order) = only("order-three-items").kind else {
        panic!("an order")
    };
    assert_eq!(
        (
            order.shop.as_str(),
            order.number.as_deref(),
            order.items.len()
        ),
        ("Pinecone Workshop", Some("4821"), 3)
    );
    assert_eq!(order.total.map(|t| t.amount()), Some("86.40".into()));
    assert_eq!(order.parcels.len(), 1);
    assert_eq!(order.parcels[0].step, booking::Step::OutForDelivery);
    let Kind::Order(two) = only("order-two-parcels").kind else {
        panic!()
    };
    assert_eq!(two.parcels.len(), 2);
    let cancelled = only("order-cancelled");
    assert!(cancelled.state.cancelled());
    let Kind::Order(parcel) = only("parcel-only").kind else {
        panic!()
    };
    assert_eq!(parcel.shop, "CTT Expresso");
}

#[test]
fn a_later_mail_changes_the_one_booking_and_an_earlier_one_does_not() {
    let first = only("flight-oneway");
    let gate = only("flight-gate-change");
    assert_eq!(first.key, gate.key);
    let merged = booking::merge(Some(&first), gate.clone()).expect("newer");
    assert_eq!(merged.before.len(), 1, "{:?}", merged.before);
    assert_eq!(merged.before[0].was, "12");
    assert_eq!(
        booking::merge(Some(&gate), first),
        None,
        "the older mail changes nothing"
    );
    let delay = only("flight-delay");
    let delayed = booking::merge(Some(&merged), delay).unwrap();
    assert!(
        delayed
            .before
            .iter()
            .any(|c| c.field == booking::Field::Start && c.was == "2026-10-15 07:05")
    );
    let cancel = only("stay-cancelled");
    let stay = only("stay-jsonld");
    let merged = booking::merge(Some(&cancel), stay).expect("5 Oct is newer than 2 Oct");
    assert!(
        !merged.state.cancelled(),
        "a confirmation after a cancellation stands"
    );
}

#[test]
fn mail_the_provider_did_not_sign_for_its_domain_has_no_links_and_its_own_key() {
    for name in ["spoofed-sender", "unsigned-booking"] {
        let booking = only(name);
        assert!(!booking.verified, "{name}");
        assert!(booking.links.is_empty(), "{name}");
        assert!(
            booking.key.reference.starts_with(booking::UNVERIFIED),
            "{name}"
        );
    }
    let signed = only("stay-jsonld");
    assert!(!signed.key.reference.starts_with(booking::UNVERIFIED));
    assert_ne!(only("spoofed-sender").key, signed.key);
}

#[test]
fn a_trip_sold_by_a_booking_site_matches_the_airlines_own_mail_by_code_and_leg() {
    let site = only("flight-from-a-booking-site");
    let airline = only("flight-oneway");
    assert_ne!(site.key, airline.key, "two senders, two keys");
    let (Kind::Flight(a), Kind::Flight(b)) = (&site.kind, &airline.kind) else {
        panic!()
    };
    assert_eq!(site.key.given(), airline.key.given());
    assert_eq!(a.legs[0].key(), b.legs[0].key());
}

#[test]
fn two_unrelated_bookings_in_one_mail_stay_two() {
    let all = found("two-unrelated");
    let tags: Vec<_> = all.iter().map(|b| b.kind.tag()).collect();
    assert_eq!(tags, [Tag::Table, Tag::Ride]);
}

#[test]
fn hostile_markup_gives_no_link_and_clean_text() {
    let booking = only("hostile-links");
    assert!(booking.links.is_empty(), "{:?}", booking.links);
    let Kind::Stay(stay) = only("hostile-control-characters").kind else {
        panic!()
    };
    assert_eq!(stay.place.name, "Casa do Miradouro");
}

#[test]
fn a_pass_attached_to_a_mail_gives_the_flight_with_its_token() {
    let booking = only("boarding-pass");
    let Kind::Flight(trip) = &booking.kind else {
        panic!()
    };
    assert_eq!(booking.key.given(), Some("KQ7M2X"));
    assert_eq!(
        (trip.legs[0].gate.as_deref(), trip.legs[0].seat.as_deref()),
        (Some("12"), Some("14C"))
    );
    assert_eq!(
        trip.legs[0].pass.as_deref(),
        Some("qrCode:M1REYES/DANA KQ7M2X")
    );
    assert_eq!(trip.legs[0].departs.text(), "2026-10-15 07:05");
}

#[test]
fn account_mail_needs_a_signature_and_a_link_on_the_senders_domain() {
    let code = only("code-signed");
    let Kind::Code(c) = &code.kind else { panic!() };
    assert_eq!(c.code, "482913");
    assert_eq!(c.expires, Some(open("code-signed").mail.date + 10 * 60_000));
    for name in [
        "code-unsigned",
        "code-spoofed-server",
        "code-forged-below",
        "promo-code",
        "promo-deadline",
        "code-is-a-date",
        "code-is-a-price",
        "code-is-an-order-number",
        "reset-unsigned",
    ] {
        assert!(found(name).is_empty(), "{name}: {:?}", found(name));
    }
    let own = only("reset-own-domain");
    assert_eq!(
        own.links.action.as_ref().map(|u| u.host()),
        Some("accounts.exampleid.example")
    );
    let other = only("reset-other-domain");
    assert!(
        other.links.action.is_none(),
        "a reset link on another domain shows no button"
    );
    let alert = only("sign-in-alert");
    let Kind::SignIn(a) = &alert.kind else {
        panic!()
    };
    assert_eq!(a.device.as_deref(), Some("Firefox on Linux"));
    assert!(alert.links.action.is_some());
}

#[test]
fn likely_mail_is_the_booking_mail_and_ordinary_mail_is_not() {
    let own: Vec<String> = vec!["dana.reyes@gmail.example".into()];
    let is_likely = |name: &str| {
        let o = open(name);
        let files: Vec<&str> = o
            .body
            .attachments
            .iter()
            .map(|a| a.filename.as_str())
            .collect();
        likely(
            &Meta {
                from: &o.from,
                subject: &o.subject,
                own: &own,
                roles: &[],
            },
            &files,
        )
    };
    for name in [
        "stay-jsonld",
        "flight-return",
        "boarding-pass",
        "plain-confirmation",
        "code-signed",
        "sign-in-alert",
        "reset-own-domain",
        "deadline",
        "parcel-only",
        "bill",
        "order-three-items",
    ] {
        assert!(is_likely(name), "{name}");
    }
    for name in ["ordinary-newsletter", "ordinary-personal", "ordinary-work"] {
        assert!(!is_likely(name), "{name}");
        assert!(found(name).is_empty(), "{name}");
    }
}

#[test]
fn plain_mail_with_no_markup_is_likely_and_files_nothing() {
    assert!(found("plain-confirmation").is_empty());
}

#[test]
fn a_cancelled_stay_says_when() {
    let booking = only("stay-cancelled");
    assert!(
        matches!(booking.state, State::Cancelled { on } if on == open("stay-cancelled").mail.date)
    );
}

#[test]
fn a_one_megabyte_block_and_a_deep_one_leave_the_real_markup_readable() {
    let good = String::from_utf8(raw("stay-jsonld")).unwrap();
    let html = good
        .split_once("<html>")
        .map(|(_, h)| format!("<html>{h}"))
        .unwrap();
    let big = format!(
        r#"<script type="application/ld+json">{{"@type":"Order","note":"{}"}}</script>"#,
        "x".repeat(1_000_000)
    );
    let deep = format!(
        r#"<script type="application/ld+json">{}1{}</script>"#,
        r#"{"@type":"A","x":"#.repeat(200),
        "}".repeat(200)
    );
    let props: String = (0..10_000)
        .map(|i| format!(r#"<i itemprop="p{i}">v</i>"#))
        .collect();
    let hostile = format!(
        "{big}{deep}<div itemscope itemtype=\"http://schema.org/Order\">{props}</div>{html}"
    );
    let mail = open("stay-jsonld").mail;
    let found = from_things(&markup::things(&hostile), &mail);
    assert!(
        found.iter().any(|b| b.kind.tag() == Tag::Stay),
        "{found:#?}"
    );
}

#[test]
fn a_mail_about_one_leg_or_one_parcel_keeps_the_rest_of_the_booking() {
    let trip = only("flight-return");
    let merged = booking::merge(Some(&trip), only("flight-gate-change")).expect("newer");
    let Kind::Flight(trip) = &merged.kind else {
        panic!()
    };
    assert_eq!(trip.legs.len(), 2, "the return leg stays");
    assert_eq!(trip.legs[0].gate.as_deref(), Some("14"));
    assert_eq!(trip.legs[1].number, "LU1359");
    let two = only("order-two-parcels");
    let merged = booking::merge(Some(&two), only("order-parcel-update")).expect("newer");
    let Kind::Order(order) = &merged.kind else {
        panic!()
    };
    assert_eq!(order.parcels.len(), 2, "the second parcel stays");
}

#[test]
fn a_forged_header_below_the_providers_own_does_not_verify() {
    let o = open("code-forged-below");
    let auth = o.body.provenance.authentication.as_ref().expect("read");
    assert!(
        auth.dkim.is_empty(),
        "the topmost header says dkim=none: {auth:?}"
    );
    assert!(!o.mail.verified);
}

/// Whether the mail `name` verifies on an account of `provider` that
/// connects to `host`.
fn verifies_on(name: &str, provider: Provider, host: Option<&str>) -> bool {
    let o = open(name);
    booking::verified(
        &booking::Receiver { provider, host },
        o.body.provenance.authentication.as_ref(),
        &o.mail.from_domain,
    )
}

#[test]
fn each_providers_real_header_verifies_on_its_own_account_and_nowhere_else() {
    // Gmail writes no header.d: the signer is the domain of header.i.
    assert!(verifies_on("code-signed", Provider::Gmail, None));
    assert!(!verifies_on(
        "code-signed",
        Provider::Imap,
        Some("imap.example.org")
    ));
    // Exchange Online writes `mx.microsoft.com 1`, as the live Outlook check
    // showed; a header with no authserv-id is accepted on Microsoft hosts too.
    for shape in ["code-microsoft", "code-microsoft-keyless"] {
        assert!(verifies_on(shape, Provider::Microsoft, None), "{shape}");
        let outlook = Some("outlook.office365.com");
        assert!(verifies_on(shape, Provider::Imap, outlook), "{shape}");
        assert!(!verifies_on(shape, Provider::Gmail, None), "{shape}");
        let other = Some("imap.example.org");
        assert!(!verifies_on(shape, Provider::Imap, other), "{shape}");
    }
    // Fastmail's authserv-id is under messagingengine.com.
    assert!(verifies_on(
        "code-fastmail",
        Provider::Imap,
        Some("imap.fastmail.com")
    ));
    assert!(verifies_on(
        "code-fastmail",
        Provider::Jmap,
        Some("api.fastmail.com")
    ));
    assert!(!verifies_on(
        "code-fastmail",
        Provider::Imap,
        Some("imap.example.org")
    ));
    assert!(!verifies_on(
        "code-fastmail",
        Provider::Pop3,
        Some("pop.example.org")
    ));
    // A header from another server, a forged one below the real one, and
    // a signature for another domain.
    assert!(!verifies_on("code-spoofed-server", Provider::Gmail, None));
    assert!(!verifies_on("code-forged-below", Provider::Gmail, None));
    assert!(!verifies_on(
        "code-microsoft-forged-below",
        Provider::Microsoft,
        None
    ));
    assert!(!verifies_on("code-unsigned", Provider::Gmail, None));
}

#[test]
fn a_lookalike_domain_that_signs_for_itself_reads_as_its_own_domain() {
    let booking = only("code-signed");
    let Kind::Code(code) = &booking.kind else {
        panic!("a code")
    };
    assert_eq!(code.service, "exampleid.example");
}

#[test]
fn a_renewal_invoice_named_for_its_plan_gives_a_subscription() {
    let html = "<html><body><p>Your Family plan renews on the date below.</p><script type=\"application/ld+json\">{\"@context\":\"http://schema.org\",\"@type\":\"Invoice\",\"provider\":{\"@type\":\"Organization\",\"name\":\"Dobra Music\"},\"referenceNumber\":\"DM-5521\",\"name\":\"Subscription renewal Family plan\",\"totalPaymentDue\":{\"@type\":\"PriceSpecification\",\"price\":\"17.99\",\"priceCurrency\":\"EUR\"},\"paymentDueDate\":\"2026-12-09\",\"paymentStatus\":\"http://schema.org/PaymentDue\",\"url\":\"https://dobramusic.example/account\",\"paymentUrl\":\"https://dobramusic.example/account\"}</script></body></html>";
    let mail = Mail {
        from_domain: "dobramusic.example".into(),
        date: 1,
        verified: true,
    };
    let mut found = from_things(&markup::things(html), &mail);
    found.extend(account::read(
        &mail,
        &account::Text {
            subject: "Your plan renews on 9 December",
            body: "Your Family plan renews on the date below.",
            sender_name: "Dobra Music",
            bulk: false,
            links: &[],
        },
        "m",
    ));
    let found = booking::group(found);
    let tags: Vec<_> = found.iter().map(|b| b.kind.tag()).collect();
    assert_eq!(tags, [Tag::Subscription]);
}
