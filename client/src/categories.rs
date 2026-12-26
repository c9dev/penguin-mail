//! The inbox's category tabs and Categorize Sender, in the words both
//! windows use: what a tab's badge and spoken name say, which tabs a bar
//! has, and what the toast says once a sender's mail moved.

use std::collections::HashMap;

use mailrs_domain::Category;
use mailrs_domain::translate::{fill, fill_plural, gettext, with_reason};
use mailrs_sync::Permitted;

use crate::offered::InboxBar;

/// The badge on a chip's corner: nothing with nothing unread, the count
/// up to 99, and "99+" past that, since a longer number would spill off
/// the chip.
pub fn badge(unread: i64) -> String {
    match unread {
        ..=0 => String::new(),
        1..=99 => unread.to_string(),
        _ => "99+".to_string(),
    }
}

/// "Primary, 6 unread", or the name alone with nothing unread.
pub fn spoken(category: Category, unread: i64) -> String {
    if unread <= 0 {
        return category.name();
    }
    fill_plural(
        "{name}, {count} unread",
        "{name}, {count} unread",
        unread as usize,
        &[("name", &category.name()), ("count", &unread.to_string())],
    )
}

/// One tab of the switcher over the inbox.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chip {
    pub category: Category,
    pub title: String,
    pub spoken: String,
    pub badge: String,
}

/// The tabs `bar` has, in order, with what each says for `unread`.
pub fn chips(bar: InboxBar, unread: &HashMap<Category, i64>) -> Vec<Chip> {
    let set: &[Category] = match bar {
        InboxBar::Categories => &Category::ALL,
        InboxBar::Focus => &Category::FOCUS,
    };
    set.iter()
        .map(|category| {
            let count = unread.get(category).copied().unwrap_or(0);
            Chip {
                category: *category,
                title: category.name(),
                spoken: spoken(*category, count),
                badge: badge(count),
            }
        })
        .collect()
}

/// What Categorize Sender says once it ran.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Said {
    /// The line for the toast.
    pub line: String,
    /// Moving the sender's stored mail failed, in words, as the first
    /// thing to tell the person.
    pub first_error: Option<String>,
    /// Gmail wants the settings permission before it sorts new mail.
    pub needs_permission: bool,
    /// The rule for new mail was not made, so the line is a warning.
    pub failed: bool,
}

/// The words for a sender whose conversations moved into `category`, and
/// whose rule for new mail ended `sorted`.
pub fn said(
    who: &str,
    category: Category,
    first_error: Option<&str>,
    sorted: &Result<Permitted<()>, impl std::fmt::Display>,
) -> Said {
    let name = category.name();
    let values = [("sender", who), ("category", name.as_str())];
    let first_error = first_error.map(str::to_owned);
    match sorted {
        Ok(Permitted::Done(())) => Said {
            line: fill(
                &gettext("Mail from {sender} now goes to {category}"),
                &values,
            ),
            first_error,
            needs_permission: false,
            failed: false,
        },
        Ok(Permitted::NeedsPermission) => Said {
            line: fill(&gettext("Moved mail from {sender} to {category}"), &values),
            first_error,
            needs_permission: true,
            failed: false,
        },
        Err(err) => Said {
            line: with_reason(
                &gettext(
                    "Moved mail from {sender} to {category}, but could not sort new \
                     mail: {reason}",
                ),
                err,
                &values,
            ),
            first_error,
            needs_permission: false,
            failed: true,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_focused_inbox_slice_reads_with_its_unread_count() {
        assert_eq!(spoken(Category::Focused, 6), "Focused, 6 unread");
        assert_eq!(spoken(Category::Other, 0), "Other");
    }

    #[test]
    fn a_badge_over_ninety_nine_reads_99_plus() {
        assert_eq!(badge(0), "");
        assert_eq!(badge(-3), "");
        assert_eq!(badge(6), "6");
        assert_eq!(badge(99), "99");
        assert_eq!(badge(150), "99+");
    }

    #[test]
    fn a_chip_says_its_name_and_its_unread_mail() {
        assert_eq!(spoken(Category::Primary, 6), "Primary, 6 unread");
        assert_eq!(spoken(Category::Social, 0), "Social");
    }

    #[test]
    fn a_chip_past_the_badge_still_says_the_whole_count() {
        assert_eq!(spoken(Category::Promotions, 150), "Promotions, 150 unread");
    }

    #[test]
    fn gmails_bar_has_five_tabs_and_focused_inbox_two() {
        let unread = HashMap::from([(Category::Primary, 6), (Category::Promotions, 150)]);
        let gmail = chips(InboxBar::Categories, &unread);
        let names: Vec<&str> = gmail.iter().map(|c| c.title.as_str()).collect();
        assert_eq!(names, ["All", "Primary", "Updates", "Promotions", "Social"]);
        assert_eq!(gmail[1].badge, "6");
        assert_eq!(gmail[3].badge, "99+");
        assert_eq!(gmail[3].spoken, "Promotions, 150 unread");
        let focus = chips(InboxBar::Focus, &HashMap::new());
        assert_eq!(focus.len(), 2);
        assert_eq!(focus[0].category, Category::Focused);
    }

    #[test]
    fn categorizing_a_sender_says_what_happened() {
        let done: Result<Permitted<()>, String> = Ok(Permitted::Done(()));
        let said = said("Dana", Category::Promotions, None, &done);
        assert_eq!(said.line, "Mail from Dana now goes to Promotions");
        assert!(!said.needs_permission && !said.failed);
        let waiting: Result<Permitted<()>, String> = Ok(Permitted::NeedsPermission);
        let said = said_of(&waiting);
        assert_eq!(said.line, "Moved mail from Dana to Promotions");
        assert!(said.needs_permission);
        let broke: Result<Permitted<()>, String> = Err("offline".into());
        let said = said_of(&broke);
        assert!(
            said.line
                .starts_with("Moved mail from Dana to Promotions, but could not")
        );
        assert!(said.line.contains("offline") && said.failed);
    }

    fn said_of(sorted: &Result<Permitted<()>, String>) -> Said {
        said("Dana", Category::Promotions, None, sorted)
    }
}
