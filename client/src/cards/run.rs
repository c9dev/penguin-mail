//! A card's button, worked out without a window: what a pass shows, where
//! directions go, how a report is made and taken back, and how a booking's
//! events are filed on a calendar and the link to them kept.
//!
//! A booking is looked up in the store by its id, so a link in a page
//! never carries the facts.

use mailrs_domain::AccountId;
use mailrs_domain::booking::{Booking, Kind, calendar};
use mailrs_domain::invitation::Invitation;
use mailrs_domain::translate::{fill, fill_plural, gettext};
use mailrs_store::bookings::Filed;
use mailrs_sync::{Permitted, Spot};
use qrcode::QrCode;

use crate::calendar_words::maps_url;
use crate::core::Core;
use crate::invitation::AddTo;

/// The code of one leg of a boarding pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PassLeg {
    /// "BA 117, LHR → JFK".
    pub name: String,
    /// Modules on a side. The code is square.
    pub width: u32,
    /// Dark modules, row by row.
    pub modules: Vec<bool>,
}

/// The quiet zone around a code, in modules, which a scanner needs even in
/// the dark theme.
pub const QUIET_ZONE: u32 = 4;

/// The codes of a flight's boarding pass, one per leg that has one. Empty
/// for another kind of booking and for a flight with no code.
pub fn pass(booking: &Booking) -> Vec<PassLeg> {
    let Kind::Flight(trip) = &booking.kind else {
        return Vec::new();
    };
    trip.legs
        .iter()
        .filter_map(|leg| {
            let code = QrCode::new(leg.qr_data()?.as_bytes()).ok()?;
            let name = format!(
                "{} {}, {} → {}",
                leg.airline.as_deref().unwrap_or_default(),
                leg.number,
                leg.from.code,
                leg.to.code
            );
            Some(PassLeg {
                name: name.trim().to_string(),
                width: code.width() as u32,
                modules: code
                    .to_colors()
                    .into_iter()
                    .map(|c| c == qrcode::Color::Dark)
                    .collect(),
            })
        })
        .collect()
}

/// What a pass says when there is no code to show.
pub fn pass_missing_line() -> String {
    gettext("This boarding pass cannot be shown")
}

/// What a code is called to a screen reader.
pub fn pass_label(name: &str) -> String {
    fill(
        &gettext("Boarding pass code for {flight}"),
        &[("flight", name.trim())],
    )
}

/// Where Directions go: a `geo:` link when the booking knows the
/// coordinates, and the maps page either way, which a missing handler for
/// `geo:` falls back to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Directions {
    pub geo: Option<String>,
    pub map: String,
}

pub fn directions(booking: &Booking) -> Option<Directions> {
    let (text, geo) = calendar::place_of(booking)?;
    Some(Directions {
        geo: geo.map(|(lat, lon)| format!("geo:{lat:.6},{lon:.6}?q={lat:.6},{lon:.6}")),
        map: maps_url(&text),
    })
}

/// What Copy says.
pub fn copied_line() -> String {
    gettext("Copied")
}

/// What a report says once it went, and what failing to say it says.
pub fn reported_line() -> String {
    gettext("Card reported")
}

pub fn report_failed_line() -> String {
    gettext("Could not report the card. Try again.")
}

/// The booking `id` of `account_id`, from the store.
pub async fn booking(core: &Core, account_id: AccountId, id: i64) -> Option<Booking> {
    let sync = core.account(account_id)?;
    core.call_for(account_id, async move { sync.booking(id).await })
        .await
        .ok()
        .flatten()
}

/// Hides booking `id`'s card for good, as the person asked.
pub async fn hide(core: &Core, account_id: AccountId, id: i64) {
    if let Some(sync) = core.account(account_id) {
        let _ = core
            .call_for(account_id, async move { sync.hide_booking(id).await })
            .await;
    }
}

/// Reports the card as wrong: the store keeps the assistant from reading
/// the mail again. Answers whether the booking hid, which taking the
/// report back needs. `None` when it could not be made.
pub async fn report(core: &Core, account_id: AccountId, message: &str, id: i64) -> Option<bool> {
    let sync = core.account(account_id)?;
    let said = message.to_string();
    core.call_for(
        account_id,
        async move { sync.report_booking(&said, id).await },
    )
    .await
    .ok()
}

/// Takes a report back. True when it did.
pub async fn unreport(
    core: &Core,
    account_id: AccountId,
    message: &str,
    id: i64,
    hid: bool,
) -> bool {
    let Some(sync) = core.account(account_id) else {
        return false;
    };
    let said = message.to_string();
    core.call_for(account_id, async move {
        sync.restore_booking(&said, id, hid).await
    })
    .await
    .is_ok()
}

/// The events of booking `id` already on a calendar.
pub async fn filed_events(core: &Core, account_id: AccountId, id: i64) -> Vec<Filed> {
    let Some(sync) = core.account(account_id) else {
        return Vec::new();
    };
    core.call_for(account_id, async move { sync.booking_events(id).await })
        .await
        .unwrap_or_default()
}

/// Where the copy holds each filed event of the booking, found by the id
/// the import gave it: Outlook reads an event back under its own UID, so
/// the booking's would find nothing. An event the person deleted from the
/// calendar is left out.
pub async fn spots_of(core: &Core, account_id: AccountId, filed: &[Filed]) -> Vec<Spot> {
    let mut spots = Vec::new();
    for f in filed.iter().filter(|f| !f.event_id.is_empty()) {
        let id = f.event_id.clone();
        let held = core
            .read(move |c| mailrs_store::calendar::find_event(c, account_id, &id))
            .await;
        if matches!(held, Ok(Some(_))) {
            spots.push(Spot {
                account_id,
                calendar: f.calendar.clone(),
                id: f.event_id.clone(),
                start: f.event_start,
            });
        }
    }
    spots
}

/// Why the calendar shows none of the account's events and takes no change
/// to them, once the person switched it off in Online Accounts. The copy
/// keeps them for when it is back on, so a card says this and keeps its
/// link. In the past tense, since the account may have left Online Accounts.
pub async fn turned_off_line(core: &Core, account_id: AccountId) -> Option<String> {
    let off = core
        .read(move |c| mailrs_store::accounts::calendar_off(c, account_id))
        .await
        .unwrap_or(false);
    // Translators: "Online Accounts" is the name GNOME and Linux Mint show for this window; use the name your desktop shows in your language.
    off.then(|| gettext("Calendar was turned off for this account in Online Accounts."))
}

/// Forgets the link between booking `id` and its events.
pub async fn unfile(core: &Core, account_id: AccountId, id: i64) {
    if let Some(sync) = core.account(account_id) {
        let _ = core
            .call_for(account_id, async move { sync.booking_unfiled(id).await })
            .await;
    }
}

/// Files the events again, as a calendar's Undo brings them back. Answers
/// whether it did: an account removed since leaves nothing to file, and the
/// card must not say otherwise.
pub async fn refile(
    core: &Core,
    account_id: AccountId,
    id: i64,
    at: i64,
    back: Vec<Filed>,
) -> bool {
    let Some(sync) = core.account(account_id) else {
        return false;
    };
    core.call_for(
        account_id,
        async move { sync.booking_filed(id, at, back).await },
    )
    .await
    .is_ok()
}

/// The calendars a booking's events can go on, or that the account
/// withholds the permission to ask.
pub async fn targets(core: &Core, account_id: AccountId) -> Permitted<Vec<AddTo>> {
    let calendars = core.calendar();
    let listed = core
        .call(async move { calendars.calendars(account_id).await })
        .await;
    match listed {
        Ok(Permitted::Done(list)) => {
            Permitted::Done(crate::invitation::card::targets_of(account_id, list, None))
        }
        Ok(Permitted::NeedsPermission) => Permitted::NeedsPermission,
        Err(_) => Permitted::Done(Vec::new()),
    }
}

/// What filing a booking's events did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Filing {
    /// Nothing in the booking has a start time.
    Nothing(String),
    /// The events went on the calendar. The link to them is kept from
    /// version `at` of the booking, or not at all when the account left
    /// meanwhile.
    Done {
        line: String,
        at: Option<i64>,
    },
    NeedsPermission,
}

/// The line a filing leaves: Updated for events filed before, Added for
/// the first time.
pub fn filed_line(update: bool, count: usize, calendar: &str) -> String {
    match (update, count) {
        (true, _) => fill(&gettext("Updated {calendar}"), &[("calendar", calendar)]),
        (false, 1) => fill(&gettext("Added to {calendar}"), &[("calendar", calendar)]),
        (false, _) => fill_plural(
            "Added {count} events to {calendar}",
            "Added {count} events to {calendar}",
            count,
            &[("count", &count.to_string()), ("calendar", calendar)],
        ),
    }
}

/// Adds the events of `booking` to the calendar `target` names, and keeps
/// the link to them so the card offers Show and Remove after. `update`
/// says they were filed before. Fails with the provider's reason.
pub async fn file(
    core: &Core,
    id: i64,
    booking: &Booking,
    events: Vec<Invitation>,
    target: AddTo,
    update: bool,
) -> Result<Filing, String> {
    let (calendars, account_id) = (core.calendar(), target.account_id);
    let name = target.label.clone();
    let done = core
        .call(async move {
            calendars
                .import(account_id, Some(&target.calendar), &events)
                .await
        })
        .await
        .map_err(|err| err.to_string())?;
    let added = match done {
        Permitted::NeedsPermission => return Ok(Filing::NeedsPermission),
        Permitted::Done(added) if added.spots.is_empty() => {
            return Ok(Filing::Nothing(gettext(
                "Nothing here can be added, since it has no start time",
            )));
        }
        Permitted::Done(added) => added,
    };
    let parts = calendar::events(booking);
    let filed: Vec<Filed> = added
        .uids
        .iter()
        .zip(&added.spots)
        .filter_map(|(uid, spot)| {
            Some(Filed {
                part: parts.iter().find(|e| e.uid == *uid)?.part.clone(),
                calendar: spot.calendar.clone(),
                uid: uid.clone(),
                event_id: spot.id.clone(),
                event_start: spot.start,
            })
        })
        .collect();
    let at = booking.version_at;
    let kept = refile(core, account_id, id, at, filed).await;
    let calendar = if added.calendar.is_empty() {
        name
    } else {
        added.calendar
    };
    Ok(Filing::Done {
        line: filed_line(update, added.spots.len(), &calendar),
        at: kept.then_some(at),
    })
}

#[cfg(test)]
mod tests {
    use mailrs_domain::booking::{Booking, Kind};

    use super::*;

    fn flight() -> Booking {
        use mailrs_domain::booking::{Key, Leg, Source, State, Stop, Tag, Trip, time};
        let leg = Leg {
            airline: Some("BA".into()),
            airline_code: Some("BA".into()),
            number: "117".into(),
            from: Stop {
                code: "LHR".into(),
                city: None,
            },
            to: Stop {
                code: "JFK".into(),
                city: None,
            },
            departs: mailrs_domain::booking::Zoned::new(
                time::parse("2026-12-11T09:00").unwrap(),
                None,
            ),
            arrives: None,
            terminal: None,
            gate: None,
            seat: None,
            cabin: None,
            baggage: None,
            pass: Some("qrCode:M1DOE/JANE ABC123 LHRJFKBA 0117 345".into()),
        };
        Booking {
            key: Key::new(Tag::Flight, "ba.example", Some("ABC123"), ""),
            kind: Kind::Flight(Trip {
                passenger: None,
                legs: vec![leg],
            }),
            state: State::Confirmed,
            source: Source::Markup,
            verified: true,
            version_at: 1,
            links: Default::default(),
            before: vec![],
        }
    }

    #[test]
    fn a_pass_gives_its_qr_matrix() {
        let booking = flight();
        let legs = pass(&booking);
        let [leg] = legs.as_slice() else {
            panic!("one leg, got {legs:?}");
        };
        assert_eq!(leg.modules.len() as u32, leg.width * leg.width);
        assert!(leg.modules.iter().any(|dark| *dark));
        assert!(
            leg.name.contains("117") && leg.name.contains("LHR → JFK"),
            "{}",
            leg.name
        );
        // Another kind of booking has no code.
        let mut ticketless = booking.clone();
        if let Kind::Flight(trip) = &mut ticketless.kind {
            trip.legs[0].pass = None;
        }
        assert!(pass(&ticketless).is_empty());
    }

    #[test]
    fn directions_open_the_maps_link() {
        use mailrs_domain::booking::{Place, Stay};
        let mut stay = flight();
        stay.kind = Kind::Stay(Stay {
            place: Place {
                name: "Casa do Miradouro".into(),
                address: Some("Rua das Flores 12, Porto".into()),
                geo: Some((41_150_000, -8_610_000)),
            },
            ..Stay::default()
        });
        let said = directions(&stay).expect("a place to go to");
        assert!(said.map.starts_with("https://"), "{}", said.map);
        assert_eq!(
            said.geo.as_deref(),
            Some("geo:41.150000,-8.610000?q=41.150000,-8.610000")
        );
        // A flight has no place of its own to find.
        assert!(directions(&flight()).is_none());
    }

    /// Phase D review M8: an Undo that files the link again says whether it
    /// did, so a card is not redrawn as filed when the account is gone.
    #[test]
    fn refile_with_the_account_gone_files_nothing_and_says_so() {
        let core = Core::open(true).expect("the demo core opens");
        let filed = futures::executor::block_on(refile(&core, 9_999, 1, 5, Vec::new()));
        assert!(!filed, "no such account, nothing filed");
    }

    #[test]
    fn a_filing_says_updated_or_added() {
        assert_eq!(filed_line(true, 2, "Personal"), "Updated Personal");
        assert_eq!(filed_line(false, 1, "Personal"), "Added to Personal");
        assert_eq!(
            filed_line(false, 3, "Personal"),
            "Added 3 events to Personal"
        );
    }
}
