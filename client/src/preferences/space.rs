//! Space on the Server: the words and the gauge a row of it shows.

use mailrs_domain::Provider;
use mailrs_domain::translate::{fill, gettext};
use mailrs_sync::Storage;

/// A size on a server, as `human_size` writes it but keeping the tenth
/// from 10 GB up: on a nearly full account "14.3 GB of 15 GB" says how
/// much room is left, where "14 GB" hides it. A whole number drops it.
pub fn size(bytes: u64) -> String {
    const UNITS: [&str; 3] = ["KB", "MB", "GB"];
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    let tenths = (value * 10.0).round();
    if value >= 10.0 && tenths % 10.0 == 0.0 {
        format!("{} {}", tenths / 10.0, UNITS[unit])
    } else {
        format!("{:.1} {}", tenths / 10.0, UNITS[unit])
    }
}

/// "2.1 GB of 15 GB".
pub fn amount(storage: Storage) -> String {
    fill(
        &gettext("{used} of {limit}"),
        &[
            ("used", &size(storage.used)),
            ("limit", &size(storage.limit)),
        ],
    )
}

/// The row's second line: the amount, and how full once past the warning.
pub fn line(storage: Storage) -> String {
    let amount = amount(storage);
    if storage.full() {
        fill(&gettext("{amount} · Full"), &[("amount", &amount)])
    } else if storage.past_warning() {
        fill(&gettext("{amount} · Nearly full"), &[("amount", &amount)])
    } else {
        amount
    }
}

/// What the row says when the server has reported nothing.
pub fn unavailable(provider: Provider) -> String {
    if provider == Provider::Microsoft {
        gettext("Mailbox storage is not available through this connection.")
    } else {
        gettext("The server has not reported its storage usage.")
    }
}

/// What a row of space draws.
#[derive(Debug, Clone, PartialEq)]
pub struct Gauge {
    /// The second line.
    pub line: String,
    /// How full, from 0 to 1. `None` shows no gauge: a report that is not
    /// there must not read as zero usage.
    pub fraction: Option<f64>,
    /// The word at the gauge's end: "Full" or "42%".
    pub end: Option<String>,
    pub full: bool,
    pub nearly_full: bool,
}

pub fn gauge(storage: Option<Storage>, provider: Provider) -> Gauge {
    let Some(storage) = storage else {
        return Gauge {
            line: unavailable(provider),
            fraction: None,
            end: None,
            full: false,
            nearly_full: false,
        };
    };
    let full = storage.full();
    Gauge {
        line: line(storage),
        fraction: Some((storage.used as f64 / storage.limit as f64).min(1.0)),
        end: Some(if full {
            gettext("Full")
        } else {
            fill(
                &gettext("{percent}%"),
                &[("percent", &storage.percent().to_string())],
            )
        }),
        full,
        nearly_full: !full && storage.past_warning(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIB: u64 = 1 << 30;

    fn space(used: u64, limit: u64) -> Storage {
        Storage::new(used, limit, None).unwrap()
    }

    #[test]
    fn the_amount_reads_used_of_limit() {
        assert_eq!(
            amount(space(2_254_857_830, 16_106_127_360)),
            "2.1 GB of 15 GB"
        );
    }

    #[test]
    fn the_amount_keeps_a_tenth_above_ten_gigabytes() {
        assert_eq!(amount(space(143 * GIB / 10, 15 * GIB)), "14.3 GB of 15 GB");
    }

    #[test]
    fn the_amount_keeps_a_tenth_below_ten_gigabytes() {
        assert_eq!(amount(space(5 * GIB, 5 * GIB)), "5.0 GB of 5.0 GB");
    }

    #[test]
    fn a_row_with_room_says_only_the_amount() {
        assert_eq!(line(space(21 * GIB / 10, 30 * GIB)), "2.1 GB of 30 GB");
    }

    #[test]
    fn a_row_past_the_warning_says_nearly_full() {
        assert_eq!(
            line(space(143 * GIB / 10, 15 * GIB)),
            "14.3 GB of 15 GB · Nearly full"
        );
    }

    #[test]
    fn a_full_row_says_full() {
        assert_eq!(line(space(5 * GIB, 5 * GIB)), "5.0 GB of 5.0 GB · Full");
    }

    #[test]
    fn a_microsoft_account_says_its_storage_is_not_available() {
        let said = unavailable(Provider::Microsoft);
        assert!(said.contains("not available"), "{said}");
        assert_ne!(said, unavailable(Provider::Imap));
    }

    #[test]
    fn a_missing_report_draws_no_gauge() {
        let gauge = gauge(None, Provider::Imap);
        assert_eq!(gauge.fraction, None);
        assert_eq!(gauge.end, None);
    }

    #[test]
    fn a_full_gauge_says_full_and_a_nearly_full_one_its_percent() {
        let full = gauge(Some(space(5 * GIB, 5 * GIB)), Provider::Imap);
        assert!(full.full && !full.nearly_full);
        assert_eq!(full.end.as_deref(), Some("Full"));
        let nearly = gauge(Some(space(143 * GIB / 10, 15 * GIB)), Provider::Imap);
        assert!(nearly.nearly_full && !nearly.full);
        assert_eq!(nearly.end.as_deref(), Some("95%"));
        assert!((nearly.fraction.unwrap() - 0.953).abs() < 0.01);
    }
}
