//! Matching typed text against known correspondents, saying which account
//! each one comes from, and the words of the offer to save new recipients
//! after a message goes out.

pub mod book;
pub mod card;
pub mod commands;
pub mod form;
pub mod keeper;
pub mod lists;
pub mod ops;
pub mod page;
pub mod pairs;
pub mod people;
pub mod phone;
pub mod run;

use mailrs_domain::translate::{fill, fill_plural, gettext};
use mailrs_domain::{AccountId, Address};
use mailrs_store::contacts::Suggestion;

use crate::format::AccountName;

/// The most suggestions a field shows at once.
pub const SHOWN: usize = 6;

/// The most account dots one suggestion shows. The tooltip names them all.
pub const MOST_DOTS: usize = 3;

/// People whose address or any word of whose name starts with `query`,
/// best first, leaving out addresses already in `entered`. The contacts of
/// `from`, the account the message goes out from, come before the rest;
/// each group keeps the list's own order.
pub fn suggest<'a>(
    contacts: &'a [Suggestion],
    query: &str,
    entered: &[String],
    limit: usize,
    from: Option<AccountId>,
) -> Vec<&'a Suggestion> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return Vec::new();
    }
    // One pass over the shared list, holding at most `limit` of each group,
    // so a short query over a large address book copies nothing.
    let mut first = Vec::new();
    let mut rest = Vec::new();
    let found = contacts
        .iter()
        .filter(|c| !entered.iter().any(|e| e.eq_ignore_ascii_case(&c.email)))
        .filter(|c| matches(c, &query));
    for contact in found {
        let theirs = from.is_some_and(|id| contact.accounts.contains(&id));
        match theirs {
            true => first.push(contact),
            false if rest.len() < limit => rest.push(contact),
            false => {}
        }
        if first.len() == limit {
            break;
        }
    }
    first.extend(rest);
    first.truncate(limit);
    first
}

/// Whether `contact` answers `query`, already trimmed and lower case.
fn matches(contact: &Suggestion, query: &str) -> bool {
    let email = contact.email.to_lowercase();
    let name = contact.name.as_deref().unwrap_or_default().to_lowercase();
    email.starts_with(query)
        || name.starts_with(query)
        || name.split_whitespace().any(|w| w.starts_with(query))
        || email
            .split(['.', '_', '-', '@'])
            .any(|part| part.starts_with(query))
}

/// Which of the people `offered` for `typed` Return and Tab take, if any.
/// A whole address the person typed is theirs to keep: it selects its own
/// row when it is listed, and none when it is not, so the key takes what
/// was typed rather than a longer address that starts with it.
pub fn preselected<'a>(typed: &str, offered: impl IntoIterator<Item = &'a str>) -> Option<usize> {
    let typed = typed.trim();
    let mut offered = offered.into_iter();
    match crate::compose::is_address(typed) {
        true => offered.position(|email| email.eq_ignore_ascii_case(typed)),
        false => offered.next().map(|_| 0),
    }
}

/// The part of a recipient field being typed: the text after the last
/// comma or semicolon, trimmed.
pub fn current_token(text: &str) -> (usize, &str) {
    let start = text.rfind([',', ';']).map_or(0, |i| i + 1);
    let token = &text[start..];
    let trimmed = token.trim_start();
    (start + token.len() - trimmed.len(), trimmed.trim_end())
}

/// The field's text once `chosen`, a formatted address, replaces the word
/// being typed in `text`, followed by a comma for the next one.
pub fn picked_text(text: &str, chosen: &str) -> String {
    let (start, _) = current_token(text);
    let head = text[..start].trim_end();
    if head.is_empty() {
        format!("{chosen}, ")
    } else {
        format!("{head} {chosen}, ")
    }
}

/// What a suggestion row shows about where a person comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cue {
    /// The accounts to draw a colour dot for, the From account first.
    pub dots: Vec<AccountId>,
    /// The words beside the dots.
    pub text: String,
    /// Every account's name, when the words name only one of several.
    pub tooltip: Option<String>,
    /// What a screen reader adds to the person's name and address.
    pub spoken: String,
}

/// The cue for someone held by `accounts`, named by `label`. The From
/// account leads when it is one of them. The row shows short names; the
/// tooltip and a screen reader get the full ones.
pub fn cue(
    accounts: &[AccountId],
    from: Option<AccountId>,
    label: impl Fn(AccountId) -> AccountName,
) -> Cue {
    if accounts.is_empty() {
        let words = gettext("from mail");
        return Cue {
            dots: Vec::new(),
            text: words.clone(),
            tooltip: None,
            spoken: words,
        };
    }
    let mut ordered = accounts.to_vec();
    if let Some(at) = from.and_then(|id| ordered.iter().position(|a| *a == id)) {
        let lead = ordered.remove(at);
        ordered.insert(0, lead);
    }
    let names: Vec<AccountName> = ordered.iter().map(|id| label(*id)).collect();
    let all = names
        .iter()
        .map(|n| n.full.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let text = match names.len() {
        1 => names[0].short.clone(),
        count => fill_plural(
            "{account} and {count} more",
            "{account} and {count} more",
            count - 1,
            &[
                ("account", &names[0].short),
                ("count", &(count - 1).to_string()),
            ],
        ),
    };
    // A short name that already says everything needs no tooltip.
    let tooltip = (names.len() > 1 || names[0].short != names[0].full).then(|| all.clone());
    ordered.truncate(MOST_DOTS);
    Cue {
        dots: ordered,
        text,
        tooltip,
        spoken: fill(&gettext("contact in {accounts}"), &[("accounts", &all)]),
    }
}

/// Everyone a draft goes to, in the order the fields hold them.
pub fn recipients_of(draft: &crate::compose::Draft) -> Vec<Address> {
    draft
        .to
        .iter()
        .chain(&draft.cc)
        .chain(&draft.bcc)
        .cloned()
        .collect()
}

/// Everyone a message from the outbox goes to, read from the draft the
/// outbox keeps beside its bytes. A draft that does not read gives nobody.
pub fn queued_recipients(message: &mailrs_store::outbox::Queued) -> Vec<Address> {
    serde_json::from_str::<crate::compose::Draft>(&message.composer)
        .map(|draft| recipients_of(&draft))
        .unwrap_or_default()
}

/// The question the sent toast asks about `people`, the new recipients,
/// for the account named `account`.
pub fn offer_title(people: &[Address], account: &str) -> String {
    match people {
        [one] => fill(
            &gettext("Save {name} to contacts in {account}?"),
            &[("name", one.display()), ("account", account)],
        ),
        _ => fill_plural(
            "Save {count} person to contacts in {account}?",
            "Save {count} people to contacts in {account}?",
            people.len(),
            &[("count", &people.len().to_string()), ("account", account)],
        ),
    }
}

/// How long the offer to save new recipients stays, in seconds: longer
/// than a plain toast, since it asks something and the question takes a
/// moment to read.
pub const OFFER_SECONDS: u32 = 10;

/// How long the offer stays after the pointer or the focus leaves it.
pub const AFTER_READING_SECONDS: u32 = 3;

/// How the offer to save new recipients went away.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OfferEnd {
    /// The person pressed Save.
    Saved,
    /// The person closed the toast.
    Closed,
    /// Nobody answered before the toast's time ran out.
    TimedOut,
}

/// Whether the offer's end means the person turned it down, so those
/// people are not offered again on that account.
pub fn declines(end: OfferEnd) -> bool {
    end == OfferEnd::Closed
}

/// What the offer's timer does when its time is up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OfferTimer {
    /// Ends the offer as timed out.
    End,
    /// Looks again later: someone is reading the toast.
    Wait,
}

/// What the offer's timer does once its time is up, given whether the
/// pointer is over the toast and whether the keyboard focus is inside
/// it. libadwaita's own timeout pauses for both; the offer runs its own
/// timer, so it pauses here.
pub fn offer_timer(hovered: bool, focused: bool) -> OfferTimer {
    match hovered || focused {
        true => OfferTimer::Wait,
        false => OfferTimer::End,
    }
}

/// What the window says once Save has made contacts of `people`.
pub fn saved_title(people: &[Address], account: &str) -> String {
    match people {
        [one] => fill(
            &gettext("Saved {name} to contacts in {account}"),
            &[("name", one.display()), ("account", account)],
        ),
        _ => fill_plural(
            "Saved {count} person to contacts in {account}",
            "Saved {count} people to contacts in {account}",
            people.len(),
            &[("count", &people.len().to_string()), ("account", account)],
        ),
    }
}

/// What the window says when the provider would not take `people`.
pub fn failed_title(people: &[Address], account: &str) -> String {
    match people {
        [one] => fill(
            &gettext("Could not save {name} to contacts in {account}"),
            &[("name", one.display()), ("account", account)],
        ),
        _ => fill_plural(
            "Could not save {count} person to contacts in {account}",
            "Could not save {count} people to contacts in {account}",
            people.len(),
            &[("count", &people.len().to_string()), ("account", account)],
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contact(name: Option<&str>, email: &str) -> Suggestion {
        Suggestion {
            name: name.map(str::to_string),
            email: email.into(),
            organization: None,
            photo_file: None,
            accounts: Vec::new(),
            score: 1,
            last_seen: 0,
        }
    }

    fn held(name: &str, email: &str, accounts: &[AccountId]) -> Suggestion {
        Suggestion {
            accounts: accounts.to_vec(),
            ..contact(Some(name), email)
        }
    }

    fn emails(found: Vec<&Suggestion>) -> Vec<String> {
        found.into_iter().map(|c| c.email.clone()).collect()
    }

    #[test]
    fn the_offer_waits_while_the_pointer_or_the_focus_is_on_it() {
        // WCAG 2.2.1: a person reading the question, by pointer or with a
        // screen reader on the toast, must not have it vanish mid-read.
        assert_eq!(offer_timer(false, false), OfferTimer::End);
        assert_eq!(offer_timer(true, false), OfferTimer::Wait);
        assert_eq!(offer_timer(false, true), OfferTimer::Wait);
    }

    #[test]
    fn a_whole_address_is_kept_over_a_longer_one_it_starts() {
        let longer = ["ann@example.com.au", "ann@example.community"];
        assert_eq!(preselected("ann", longer), Some(0));
        assert_eq!(preselected("ann@exam", longer), Some(0));
        assert_eq!(preselected(" ann@example.com ", longer), None);
        assert_eq!(
            preselected("Ann@example.com", ["ann@example.com.au", "ann@example.com"]),
            Some(1),
            "its own row brings the name along"
        );
        assert_eq!(preselected("ann", []), None);
    }

    #[test]
    fn names_and_addresses_match_by_prefix() {
        let all = [
            contact(Some("Ann Lee"), "ann@example.com"),
            contact(Some("Priya Raman"), "priya.raman@work.example"),
            contact(None, "leeroy@example.com"),
        ];
        assert_eq!(
            emails(suggest(&all, "lee", &[], 5, None)),
            ["ann@example.com", "leeroy@example.com"]
        );
        assert_eq!(
            emails(suggest(&all, "RAMAN", &[], 5, None)),
            ["priya.raman@work.example"]
        );
        assert_eq!(
            emails(suggest(&all, "work", &[], 5, None)),
            ["priya.raman@work.example"]
        );
        assert!(suggest(&all, " ", &[], 5, None).is_empty());
        assert_eq!(
            emails(suggest(&all, "lee", &["ANN@example.com".into()], 5, None)),
            ["leeroy@example.com"]
        );
    }

    #[test]
    fn the_from_accounts_contacts_come_first() {
        let (home, work) = (1, 2);
        let all = [
            held("Ana Lima", "ana@home.example", &[home]),
            held("Ana Sousa", "ana.sousa@work.example", &[work]),
            contact(Some("Anabela"), "anabela@example.org"),
            held("Anders", "anders@both.example", &[home, work]),
        ];
        assert_eq!(
            emails(suggest(&all, "an", &[], 5, Some(work))),
            [
                "ana.sousa@work.example",
                "anders@both.example",
                "ana@home.example",
                "anabela@example.org"
            ]
        );
        assert_eq!(
            emails(suggest(&all, "an", &[], 5, Some(home))),
            [
                "ana@home.example",
                "anders@both.example",
                "ana.sousa@work.example",
                "anabela@example.org"
            ]
        );
    }

    #[test]
    fn the_from_accounts_contacts_fill_a_short_list_first() {
        let all = [
            held("Ana Lima", "ana@home.example", &[1]),
            held("Ana Sousa", "ana.sousa@work.example", &[2]),
        ];
        assert_eq!(
            emails(suggest(&all, "an", &[], 1, Some(2))),
            ["ana.sousa@work.example"]
        );
    }

    fn label(id: AccountId) -> AccountName {
        let (short, full) = match id {
            1 => ("Home", "Home"),
            2 => ("Work", "Work"),
            _ => ("Club", "dana@club.example"),
        };
        AccountName {
            short: short.into(),
            full: full.into(),
        }
    }

    #[test]
    fn a_contact_of_one_account_shows_its_dot_and_name() {
        let shown = cue(&[3], Some(1), label);
        assert_eq!(shown.dots, [3]);
        assert_eq!(shown.text, "Club");
        assert_eq!(shown.tooltip.as_deref(), Some("dana@club.example"));
        assert_eq!(shown.spoken, "contact in dana@club.example");
    }

    #[test]
    fn a_contact_of_several_accounts_names_the_from_account_and_counts_the_rest() {
        let shown = cue(&[1, 2, 3], Some(2), label);
        assert_eq!(shown.dots, [2, 1, 3]);
        assert_eq!(shown.text, "Work and 2 more");
        assert_eq!(
            shown.tooltip.as_deref(),
            Some("Work, Home, dana@club.example")
        );
        assert_eq!(shown.spoken, "contact in Work, Home, dana@club.example");
    }

    #[test]
    fn no_more_than_three_dots_show() {
        let shown = cue(&[1, 2, 3, 4], None, label);
        assert_eq!(shown.dots.len(), MOST_DOTS);
        assert_eq!(shown.text, "Home and 3 more");
    }

    #[test]
    fn someone_found_only_in_mail_says_so() {
        let shown = cue(&[], Some(1), label);
        assert!(shown.dots.is_empty());
        assert_eq!(shown.text, "from mail");
        assert_eq!(shown.spoken, "from mail");
    }

    fn address(name: Option<&str>, email: &str) -> Address {
        Address {
            name: name.map(str::to_string),
            email: email.into(),
        }
    }

    #[test]
    fn the_offer_names_one_new_recipient() {
        assert_eq!(
            offer_title(&[address(Some("Ana Lima"), "ana@example.pt")], "Work"),
            "Save Ana Lima to contacts in Work?"
        );
        assert_eq!(
            offer_title(&[address(None, "ana@example.pt")], "Work"),
            "Save ana@example.pt to contacts in Work?"
        );
    }

    #[test]
    fn the_offer_counts_several_new_recipients() {
        let people = [
            address(Some("Ana Lima"), "ana@example.pt"),
            address(None, "rui@example.pt"),
            address(None, "eva@example.pt"),
        ];
        assert_eq!(
            offer_title(&people, "Work"),
            "Save 3 people to contacts in Work?"
        );
    }

    #[test]
    fn saving_says_who_went_where() {
        let ana = address(Some("Ana Lima"), "ana@example.pt");
        let rui = address(None, "rui@example.pt");
        assert_eq!(
            saved_title(std::slice::from_ref(&ana), "Work"),
            "Saved Ana Lima to contacts in Work"
        );
        assert_eq!(
            saved_title(&[ana.clone(), rui.clone()], "Work"),
            "Saved 2 people to contacts in Work"
        );
        assert_eq!(
            failed_title(std::slice::from_ref(&rui), "Work"),
            "Could not save rui@example.pt to contacts in Work"
        );
        assert_eq!(
            failed_title(&[ana, rui], "Work"),
            "Could not save 2 people to contacts in Work"
        );
    }

    #[test]
    fn a_waiting_message_is_offered_to_whoever_its_draft_names() {
        let mut draft = crate::compose::Draft::new(1, address(None, "dana@example.com"));
        draft.to = vec![address(Some("Ana Lima"), "ana@example.pt")];
        draft.bcc = vec![address(None, "eva@example.pt")];
        let queued = mailrs_store::outbox::Queued {
            composer: serde_json::to_string(&draft).unwrap(),
            ..Default::default()
        };
        let all: Vec<String> = queued_recipients(&queued)
            .into_iter()
            .map(|a| a.email)
            .collect();
        assert_eq!(all, ["ana@example.pt", "eva@example.pt"]);
        let unreadable = mailrs_store::outbox::Queued {
            composer: "not a draft".into(),
            ..Default::default()
        };
        assert!(queued_recipients(&unreadable).is_empty());
    }

    #[test]
    fn only_closing_the_offer_turns_it_down() {
        assert!(declines(OfferEnd::Closed));
        assert!(
            !declines(OfferEnd::TimedOut),
            "a person who looked away is asked again"
        );
        assert!(!declines(OfferEnd::Saved));
    }

    #[test]
    fn every_field_of_a_draft_is_offered() {
        let mut draft = crate::compose::Draft::new(1, address(None, "dana@example.com"));
        draft.to = vec![address(Some("Ana Lima"), "ana@example.pt")];
        draft.cc = vec![address(None, "rui@example.pt")];
        draft.bcc = vec![address(None, "eva@example.pt")];
        let all: Vec<String> = recipients_of(&draft).into_iter().map(|a| a.email).collect();
        assert_eq!(all, ["ana@example.pt", "rui@example.pt", "eva@example.pt"]);
    }

    #[test]
    fn the_token_is_whatever_follows_the_last_separator() {
        assert_eq!(current_token("Ann <ann@x.com>, pri"), (17, "pri"));
        assert_eq!(current_token("pri"), (0, "pri"));
        assert_eq!(current_token("a@x.com;  "), (10, ""));
    }
}

#[cfg(test)]
mod picked_tests {
    use super::picked_text;

    #[test]
    fn a_pick_replaces_the_word_being_typed_and_asks_for_the_next() {
        assert_eq!(picked_text("Lo", "Love <l@example.com>"), "Love <l@example.com>, ");
        assert_eq!(
            picked_text("ann@example.com, Lo", "Love <l@example.com>"),
            "ann@example.com, Love <l@example.com>, "
        );
    }
}
