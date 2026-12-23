//! The words over a list of threads: the sort menu, the filter popover, and
//! the banner over All Inboxes that follows up on sent mail.

use mailrs_domain::SortBy;
use mailrs_domain::translate::{fill_plural, gettext};
use mailrs_sync::Mailbox;
use mailrs_sync::mailbox::Standard;

use crate::settings::Settings;

/// The names of the two orders for a field: the usual one, then its
/// reverse.
pub fn order_names(by: SortBy) -> [String; 2] {
    match by {
        SortBy::Date | SortBy::Received => [gettext("Newest on Top"), gettext("Oldest on Top")],
        SortBy::From | SortBy::Subject => [gettext("A to Z"), gettext("Z to A")],
    }
}

/// What the sort menu calls a field.
pub fn field_name(by: SortBy) -> String {
    match by {
        SortBy::Date => gettext("Date"),
        SortBy::Received => gettext("Last Received"),
        SortBy::From => gettext("From"),
        SortBy::Subject => gettext("Subject"),
    }
}

/// Why the sort button is greyed out: a list a server orders ignores the
/// order.
pub fn cannot_sort() -> String {
    gettext("This list can't be sorted")
}

/// The filter popover's words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilterWords {
    pub title: String,
    /// The button's name while any filter is on.
    pub active_title: String,
    pub unread: String,
    pub flagged: String,
    pub attachments: String,
    pub match_all: String,
    pub clear: String,
}

pub fn filter_words() -> FilterWords {
    FilterWords {
        title: gettext("Filter Messages"),
        active_title: gettext("Filter Messages (Active)"),
        unread: gettext("Unread Only"),
        flagged: gettext("Flagged Only"),
        attachments: gettext("With Attachments"),
        match_all: gettext("Match all selected filters"),
        clear: gettext("Clear Filters"),
    }
}

/// The banner over All Inboxes while replies are overdue: its line, or none
/// where it does not show. `count` is how many sent conversations wait on
/// a reply, and `closed` that the person dismissed the banner.
pub fn follow_up_banner(
    mailbox: &Mailbox,
    count: usize,
    closed: bool,
    settings: &Settings,
) -> Option<String> {
    let shows = *mailbox == Mailbox::Unified(Standard::Inbox)
        && count > 0
        && !closed
        && settings.suggest_follow_ups;
    shows.then(|| {
        fill_plural(
            "{count} sent message has had no reply",
            "{count} sent messages have had no reply",
            count,
            &[("count", &count.to_string())],
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use mailrs_domain::SortBy;
    use mailrs_sync::Mailbox;
    use mailrs_sync::mailbox::Standard;

    #[test]
    fn each_field_names_its_two_orders() {
        assert_eq!(
            order_names(SortBy::Date),
            ["Newest on Top", "Oldest on Top"]
        );
        assert_eq!(order_names(SortBy::From), ["A to Z", "Z to A"]);
        assert_eq!(order_names(SortBy::Subject), ["A to Z", "Z to A"]);
        assert_eq!(field_name(SortBy::From), "From");
    }

    #[test]
    fn a_list_that_cannot_be_sorted_says_so() {
        assert_eq!(cannot_sort(), "This list can't be sorted");
    }

    #[test]
    fn the_filter_button_says_when_a_filter_is_on() {
        let words = filter_words();
        assert_eq!(words.title, "Filter Messages");
        assert_eq!(words.active_title, "Filter Messages (Active)");
        assert_eq!(words.unread, "Unread Only");
        assert_eq!(words.flagged, "Flagged Only");
        assert_eq!(words.attachments, "With Attachments");
        assert_eq!(words.match_all, "Match all selected filters");
        assert_eq!(words.clear, "Clear Filters");
    }

    #[test]
    fn the_follow_up_banner_shows_only_over_all_inboxes() {
        let settings = Settings::default();
        let inbox = Mailbox::Unified(Standard::Inbox);
        assert_eq!(
            follow_up_banner(&inbox, 1, false, &settings).as_deref(),
            Some("1 sent message has had no reply")
        );
        assert_eq!(
            follow_up_banner(&inbox, 3, false, &settings).as_deref(),
            Some("3 sent messages have had no reply")
        );
        assert_eq!(follow_up_banner(&inbox, 0, false, &settings), None);
        assert_eq!(
            follow_up_banner(&inbox, 3, true, &settings),
            None,
            "closed by the person"
        );
        assert_eq!(
            follow_up_banner(&Mailbox::Unified(Standard::Sent), 3, false, &settings),
            None
        );
        let off = Settings {
            suggest_follow_ups: false,
            ..Settings::default()
        };
        assert_eq!(follow_up_banner(&inbox, 3, false, &off), None);
    }
}
