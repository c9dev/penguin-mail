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
}
