//! The IATA airports the app knows, each with its city and IANA time
//! zone, compiled in as plain arrays: no heap, and no relocations for the
//! binary loader to fix. `scripts/airports.py` writes the table.

use chrono_tz::Tz;

mod table {
    include!("airports_table.rs");
}

/// An airport the table knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Airport {
    pub city: &'static str,
    pub zone: Tz,
}

/// The airport with this three-letter code, in any case.
pub fn lookup(code: &str) -> Option<Airport> {
    let code: [u8; 3] = code.as_bytes().try_into().ok()?;
    let code = code.map(|b| b.to_ascii_uppercase());
    let at = table::CODES.binary_search(&code).ok()?;
    let (from, to) = (table::CITY_AT[at] as usize, table::CITY_AT[at + 1] as usize);
    Some(Airport {
        city: table::CITIES.get(from..to)?,
        zone: table::ZONES[usize::from(table::ZONE_OF[at])],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_known_code_gives_its_city_and_zone() {
        let lis = lookup("lis").expect("Lisbon");
        assert_eq!(lis.city, "Lisbon");
        assert_eq!(lis.zone, Tz::Europe__Lisbon);
        assert_eq!(lookup("LHR").map(|a| a.zone), Some(Tz::Europe__London));
    }

    #[test]
    fn an_unknown_or_malformed_code_gives_nothing() {
        assert_eq!(lookup("ZZZ"), None);
        assert_eq!(lookup("LISB"), None);
        assert_eq!(lookup(""), None);
    }
}
